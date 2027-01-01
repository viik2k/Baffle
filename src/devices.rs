//! Syncing with another device: what's remembered about it, and the commands the UI calls.

use crate::link::{self, Device, Found, Keys, Peer, Progress, Served, Synced};
use crate::mods::R;
use crate::{GAMES, need_game, need_mods};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use std::{fs, io};
use tauri::ipc::Channel;
use tauri::{AppHandle, Emitter, Manager};

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(default)]
struct Config {
    keys: Keys,
    /// Others may connect to this device.
    hosting: bool,
    clients: Vec<Peer>,
    /// The device this one connects to.
    host: Option<Peer>,
    /// Don't sync with it until asked to.
    by_hand: bool,
    /// Plugins and other mods in the game's folder sync too. Off until someone turns it on.
    plugins: bool,
}

pub struct Devices {
    config: Mutex<Config>,
    listening: Mutex<Option<link::Host>>,
    syncing: Mutex<()>,
    stop: AtomicBool,
    answer: Mutex<Option<Sender<bool>>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn file(app: &AppHandle) -> R<PathBuf> {
    app.path().app_config_dir().map(|d| d.join("devices.json")).map_err(|e| e.to_string())
}

/// Changes what is remembered. When it can't be saved, nothing changes.
fn change(app: &AppHandle, how: impl FnOnce(&mut Config)) -> R<()> {
    let state = app.state::<Devices>();
    let mut config = lock(&state.config);
    let mut new = config.clone();
    how(&mut new);
    link::save(&file(app)?, &new).map_err(|e| format!("Couldn't save that: {e}"))?;
    *config = new;
    Ok(())
}

/// Reads what is remembered, and starts listening if this device is the host.
pub fn start(app: &AppHandle) -> R<()> {
    let read = match fs::read(file(app)?) {
        Ok(b) => serde_json::from_slice(&b).unwrap_or_default(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Config::default(),
        Err(e) => return Err(e.to_string()),
    };
    let (fresh, hosting) = (read.keys.secret.is_empty(), read.hosting);
    *lock(&app.state::<Devices>().config) = read;
    if fresh {
        let keys = Keys::new()?;
        change(app, |c| c.keys = keys)?;
    }
    if hosting { listen(app, true) } else { Ok(()) }
}

pub fn state() -> Devices {
    Devices { config: Default::default(), listening: Mutex::new(None), syncing: Mutex::new(()), stop: AtomicBool::new(false), answer: Mutex::new(None) }
}

fn listen(app: &AppHandle, on: bool) -> R<()> {
    let state = app.state::<Devices>();
    let mut listening = lock(&state.listening);
    if !on {
        *listening = None;
    } else if listening.is_none() {
        *listening = Some(link::Host::start(Arc::new(App(app.clone())), link::PORT)?);
    }
    Ok(())
}

struct App(AppHandle);

impl App {
    fn state(&self) -> tauri::State<'_, Devices> {
        self.0.state()
    }
}

#[derive(Serialize, Clone)]
struct Question<'a> { who: &'a str, code: &'a str }

impl Device for App {
    fn keys(&self) -> Keys {
        lock(&self.state().config).keys.clone()
    }
    fn name(&self) -> String {
        name()
    }
    fn ask(&self, who: &str, code: &str) -> Receiver<bool> {
        let (tx, rx) = channel();
        *lock(&self.state().answer) = Some(tx);
        let _ = self.0.emit("pair", Question { who, code });
        rx
    }
    fn asked(&self) {
        *lock(&self.state().answer) = None;
        let _ = self.0.emit("paired", ());
    }
    fn client(&self, key: &str) -> Option<Peer> {
        lock(&self.state().config).clients.iter().find(|p| p.key == key).cloned()
    }
    fn add_client(&self, peer: Peer) {
        let done = change(&self.0, |c| {
            c.clients.retain(|p| p.key != peer.key);
            c.clients.push(peer);
        });
        if let Err(e) = done { eprintln!("{e}") }
        let _ = self.0.emit("devices", ());
    }
    fn games(&self) -> Vec<&'static str> {
        GAMES.iter().map(|g| g.id).collect()
    }
    fn folder(&self, game: &str) -> R<PathBuf> {
        need_mods(&self.0, game)
    }
    fn plugins(&self) -> bool {
        lock(&self.state().config).plugins
    }
    fn game_folder(&self, game: &str) -> R<PathBuf> {
        need_game(&self.0, game)
    }
    fn store(&self) -> PathBuf {
        crate::store(&self.0)
    }
    fn syncing(&self) -> &Mutex<()> {
        &self.0.state::<Devices>().inner().syncing
    }
    fn served(&self, who: &str, served: Served) {
        #[derive(Serialize, Clone)]
        struct By<'a> { who: &'a str, #[serde(flatten)] served: Served }
        let _ = self.0.emit("served", By { who, served });
    }
}

// ---------------------------------------------------------------- the Steam Deck

#[cfg(target_os = "linux")]
fn dmi(what: &str) -> String {
    fs::read_to_string(format!("/sys/devices/virtual/dmi/id/{what}")).unwrap_or_default().trim().to_owned()
}
/// Jupiter is the LCD model, Galileo the OLED one.
pub fn is_deck() -> bool {
    #[cfg(target_os = "linux")]
    return dmi("sys_vendor") == "Valve" && matches!(dmi("product_name").as_str(), "Jupiter" | "Galileo");
    #[cfg(not(target_os = "linux"))]
    false
}
/// Steam's full-screen interface, on a Deck or anything else that runs it.
pub fn game_mode() -> bool {
    cfg!(target_os = "linux") && std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.eq_ignore_ascii_case("gamescope"))
}

fn name() -> String {
    let host = if cfg!(windows) { std::env::var("COMPUTERNAME").ok() } else { fs::read_to_string("/proc/sys/kernel/hostname").ok() };
    let host = host.map(|h| h.trim().to_owned()).filter(|h| !h.is_empty() && h != "localhost");
    match host {
        Some(h) if !(is_deck() && h == "steamdeck") => h,
        _ if is_deck() => "Steam Deck".into(),
        _ => "PC".into(),
    }
}

/// SteamOS has a script that adds a program to the library, the same one its file manager uses.
#[cfg(target_os = "linux")]
const ADD_TO_STEAM: &str = "/usr/bin/steamos-add-to-steam";

#[cfg(target_os = "linux")]
fn can_add(app: &AppHandle) -> bool {
    app.env().appimage.is_some() && !game_mode() && std::path::Path::new(ADD_TO_STEAM).is_file()
}
#[cfg(not(target_os = "linux"))]
fn can_add(_app: &AppHandle) -> bool {
    false
}

#[tauri::command(async)]
pub fn add_to_steam(app: AppHandle) -> R<()> {
    #[cfg(target_os = "linux")]
    if let Some(image) = app.env().appimage {
        let mut child = crate::mods::system_command(std::path::Path::new(ADD_TO_STEAM)).arg(image).spawn()
            .map_err(|e| format!("Couldn't add Baffle to Steam: {e}"))?;
        std::thread::spawn(move || child.wait()); // may start Steam and stay as long as it does
        return Ok(());
    }
    let _ = app;
    Err("Only the AppImage can be added to Steam".into())
}

// ---------------------------------------------------------------- commands

#[derive(Serialize)]
pub struct Overview {
    name: String,
    deck: bool,
    game_mode: bool,
    can_add_to_steam: bool,
    /// Whether it really listens, not just whether it should.
    hosting: bool,
    address: Option<String>,
    clients: Vec<Peer>,
    host: Option<Peer>,
    by_hand: bool,
    plugins: bool,
}

#[tauri::command(async)]
pub fn devices(app: AppHandle) -> Overview {
    let state = app.state::<Devices>();
    let hosting = lock(&state.listening).is_some();
    let c = lock(&state.config).clone();
    Overview {
        name: name(), deck: is_deck(), game_mode: game_mode(), can_add_to_steam: can_add(&app),
        hosting, address: hosting.then(link::local_address).flatten(), clients: c.clients, host: c.host, by_hand: c.by_hand, plugins: c.plugins,
    }
}

#[tauri::command(async)]
pub fn set_hosting(app: AppHandle, on: bool) -> R<()> {
    listen(&app, on)?;
    change(&app, |c| c.hosting = on)
}

#[tauri::command(async)]
pub fn set_by_hand(app: AppHandle, on: bool) -> R<()> {
    change(&app, |c| c.by_hand = on)
}

#[tauri::command(async)]
pub fn set_plugins(app: AppHandle, on: bool) -> R<()> {
    change(&app, |c| c.plugins = on)
}

/// Forgets a device, whichever way round it was connected.
#[tauri::command(async)]
pub fn forget(app: AppHandle, key: &str) -> R<()> {
    change(&app, |c| {
        c.clients.retain(|p| p.key != key);
        c.host = c.host.take().filter(|h| h.key != key);
    })
}

#[tauri::command(async)]
pub fn find_hosts(app: AppHandle) -> Vec<Found> {
    link::find(&App(app).keys().public)
}

/// Connects to a host, which becomes the one this device syncs with.
#[tauri::command(async)]
pub fn pair(app: AppHandle, addr: &str) -> R<()> {
    let host = link::pair(&App(app.clone()), addr)?;
    change(&app, |c| c.host = Some(host))
}

#[tauri::command(async)]
pub fn pair_answer(app: AppHandle, yes: bool) {
    if let Some(tx) = lock(&app.state::<Devices>().answer).take() {
        let _ = tx.send(yes);
    }
}

#[tauri::command(async)]
pub fn sync(app: AppHandle, sure: bool, approved: Vec<String>, progress: Channel<Progress>) -> R<Synced> {
    let state = app.state::<Devices>();
    let mut host = lock(&state.config).host.clone().ok_or("There's no host to sync with")?;
    state.stop.store(false, Ordering::Relaxed);
    let addr = host.addr.clone();
    let last = Mutex::new((None::<Instant>, String::new()));
    let tell = |p: Progress| {
        let mut last = lock(&last);
        if last.1 != p.name || last.0.is_none_or(|t| t.elapsed() > Duration::from_millis(100)) {
            *last = (Some(Instant::now()), p.name.clone());
            let _ = progress.send(p);
        }
        !state.stop.load(Ordering::Relaxed)
    };
    let result = link::sync(&App(app.clone()), &mut host, sure, &approved, &tell);
    if host.addr != addr {
        change(&app, |c| if let Some(h) = c.host.as_mut().filter(|h| h.key == host.key) { h.addr = host.addr })?;
    }
    result
}

#[tauri::command(async)]
pub fn stop_sync(app: AppHandle) {
    app.state::<Devices>().stop.store(true, Ordering::Relaxed);
}
