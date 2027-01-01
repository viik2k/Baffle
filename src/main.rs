#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod devices;
mod link;
mod mods;
mod sets;
#[cfg(target_os = "linux")]
mod shortcuts;

use mods::doubles::Doubles;
use mods::import::{self, Found, Imported, Target};
use mods::{Answers, Candidate, Item, Outcome, R, busy, ini_get};
use serde::Serialize;
use sets::{Set, Sets};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::http::{Response, header};
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, WebviewWindow, Window};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;
use tauri_plugin_updater::{Update, UpdaterExt};

struct Game {
    id: &'static str,
    name: &'static str,
    /// Name of the .exe and of the .ini beside it.
    exe: &'static str,
    appid: &'static str,
    site: &'static str,
}

const GAMES: [Game; 2] = [
    Game { id: "gp", name: "GP Bikes", exe: "gpbikes", appid: "848050", site: "https://gpb-mods.com" },
    Game { id: "mx", name: "MX Bikes", exe: "mxbikes", appid: "655500", site: "https://mxb-mods.com" },
];

fn game(id: &str) -> R<&'static Game> {
    GAMES.iter().find(|g| g.id == id).ok_or_else(|| format!("Unknown game {id}"))
}

// ---------------------------------------------------------------- finding things

fn steam_roots(app: &AppHandle) -> Vec<PathBuf> {
    let home = app.path().home_dir().unwrap_or_default();
    let linux = [".local/share/Steam", ".steam/steam", ".var/app/com.valvesoftware.Steam/.local/share/Steam", "snap/steam/common/.local/share/Steam"];
    registered_steam()
        .into_iter()
        .chain([PathBuf::from(r"C:\Program Files (x86)\Steam")])
        .chain(linux.iter().map(|p| home.join(p)))
        .filter(|p| p.join("steamapps").is_dir())
        .collect()
}

/// Where Windows says Steam is, for when it isn't in Program Files.
#[cfg(windows)]
fn registered_steam() -> Vec<PathBuf> {
    use windows_registry::{CURRENT_USER, LOCAL_MACHINE};
    // Steam keeps the first one up to date, the installer wrote the second.
    let user = CURRENT_USER.open(r"Software\Valve\Steam").and_then(|k| k.get_string("SteamPath"));
    let machine = LOCAL_MACHINE.open(r"SOFTWARE\WOW6432Node\Valve\Steam").and_then(|k| k.get_string("InstallPath"));
    // SteamPath has forward slashes, which Explorer doesn't take.
    [user, machine].into_iter().flatten().map(|p| PathBuf::from(p.replace('/', "\\"))).collect()
}
#[cfg(not(windows))]
fn registered_steam() -> Vec<PathBuf> {
    vec![]
}

/// The value of a `"key"  "value"` line in Steam's .vdf and .acf files.
fn vdf<'a>(text: &'a str, key: &'a str) -> impl Iterator<Item = String> + 'a {
    text.lines().filter_map(move |l| {
        let mut quoted = l.split('"').skip(1).step_by(2);
        (quoted.next()? == key).then(|| quoted.next().map(|v| v.replace(r"\\", r"\")))?
    })
}

fn libraries(app: &AppHandle) -> Vec<PathBuf> {
    let mut all = steam_roots(app);
    for root in all.clone() {
        let text = fs::read_to_string(root.join("steamapps/libraryfolders.vdf")).unwrap_or_default();
        all.extend(vdf(&text, "path").map(PathBuf::from));
    }
    all
}

/// What the game's own folder is called among the picked folders.
fn own_folder(g: &Game) -> String {
    format!("{}:game", g.id)
}

/// Where Baffle keeps its own files.
fn store(app: &AppHandle) -> PathBuf {
    app.path().app_data_dir().unwrap_or_default()
}

/// Where the game is installed: the folder the user picked, or Steam's.
fn install_dir(app: &AppHandle, g: &Game) -> Option<PathBuf> {
    let is_game = |dir: &Path| dir.join(format!("{}.exe", g.exe)).is_file();
    if let Some(p) = picked_folders(app).remove(&own_folder(g)).filter(|p| is_game(p)) {
        return Some(p);
    }
    libraries(app).into_iter().find_map(|lib| {
        let text = fs::read_to_string(lib.join(format!("steamapps/appmanifest_{}.acf", g.appid))).ok()?;
        let dir = lib.join("steamapps/common").join(vdf(&text, "installdir").next()?);
        is_game(&dir).then_some(dir)
    })
}

/// Linux only knows these folders when xdg-user-dirs is set up.
fn user_dir(app: &AppHandle, found: tauri::Result<PathBuf>, name: &str) -> PathBuf {
    found.unwrap_or_else(|_| app.path().home_dir().unwrap_or_default().join(name))
}

fn folders_file(app: &AppHandle) -> R<PathBuf> {
    app.path().app_config_dir().map(|d| d.join("folders.json")).map_err(|e| e.to_string())
}

/// Mods folders the user picked by hand, by game id.
fn picked_folders(app: &AppHandle) -> BTreeMap<String, PathBuf> {
    folders_file(app).ok().and_then(|f| fs::read(f).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// The mods folder the game reads. None until the game has run once and made its documents folder.
fn mods_dir(app: &AppHandle, g: &Game) -> Option<PathBuf> {
    if let Some(p) = picked_folders(app).remove(g.id) {
        return Some(mods::meant(&p));
    }
    let docs = Path::new("PiBoSo").join(g.name);
    // Under Proton the game has its own Documents folder, inside its prefix.
    let drives = libraries(app).into_iter().map(|l| l.join("steamapps/compatdata").join(g.appid).join("pfx/drive_c"));
    let mut homes: Vec<(PathBuf, Option<PathBuf>)> =
        drives.map(|c| (c.join("users/steamuser/Documents").join(&docs), Some(c))).collect();
    homes.push((user_dir(app, app.path().document_dir(), "Documents").join(&docs), None));
    let (home, drive_c) = homes.into_iter().find(|(h, _)| h.is_dir())?;

    // `folder=` under [mods] moves the mods folder, in the user's global.ini or the game's own .ini.
    let inis = [Some(home.join("global.ini")), install_dir(app, g).map(|d| d.join(format!("{}.ini", g.exe)))];
    let moved = inis.into_iter().flatten().find_map(|f| ini_get(&mods::text(&fs::read(f).ok()?), "mods", "folder"));
    Some(match moved {
        Some(p) => native_path(&p, drive_c.as_deref()),
        None => home.join("mods"),
    })
}

/// Turns a path the game sees under Proton into one that works here.
fn native_path(p: &str, drive_c: Option<&Path>) -> PathBuf {
    let (Some(c), Some((drive, rest))) = (drive_c, p.split_once(':')) else { return PathBuf::from(p) };
    let rest = rest.replace('\\', "/");
    let rest = rest.trim_start_matches('/');
    // Wine keeps its drives as links next to drive_c.
    let link = c.with_file_name("dosdevices").join(format!("{}:", drive.to_ascii_lowercase()));
    if cfg!(unix) && link.symlink_metadata().is_ok() {
        return link.canonicalize().unwrap_or(link).join(rest);
    }
    if drive.eq_ignore_ascii_case("z") { Path::new("/").join(rest) } else { c.join(rest) }
}

fn need_game(app: &AppHandle, id: &str) -> R<PathBuf> {
    let g = game(id)?;
    install_dir(app, g).ok_or_else(|| format!("Baffle can't find where {} is installed", g.name))
}

fn need_mods(app: &AppHandle, id: &str) -> R<PathBuf> {
    let g = game(id)?;
    mods_dir(app, g).ok_or_else(|| format!("{} has no mods folder yet. Start the game once so it can make one.", g.name))
}

// ---------------------------------------------------------------- commands
// `async` here means "not on the main thread".

#[derive(Serialize)]
struct Status {
    id: &'static str,
    name: &'static str,
    installed: bool,
    folder: Option<PathBuf>,
    picked: bool,
    site: &'static str,
    mods: Vec<Item>,
    sets: Sets,
}

#[tauri::command(async)]
fn status(app: AppHandle) -> Vec<Status> {
    let _lock = busy();
    let picked = picked_folders(&app);
    GAMES
        .iter()
        .map(|g| {
            let folder = mods_dir(&app, g);
            let own = install_dir(&app, g);
            let mut mods = folder.as_deref().map(mods::list).unwrap_or_default();
            mods.extend(own.as_deref().map(mods::game::list).unwrap_or_default());
            Status {
                id: g.id,
                name: g.name,
                installed: own.is_some(),
                mods,
                sets: sets::read(&sets::file(&store(&app), g.id)).unwrap_or_default(),
                folder,
                picked: picked.contains_key(g.id),
                site: g.site,
            }
        })
        .collect()
}

#[tauri::command(async)]
fn set_enabled(app: AppHandle, game: &str, rel: &str, enable: bool) -> R<()> {
    let _lock = busy();
    if let Some(id) = rel.strip_prefix(mods::game::PREFIX) {
        return mods::game::set_enabled(&need_game(&app, game)?, id, enable);
    }
    mods::set_enabled(&need_mods(&app, game)?, rel, enable)
}

/// Saves a mod set under `name`, or deletes it when there are no `mods`.
#[tauri::command(async)]
fn save_set(app: AppHandle, game: &str, name: String, mods: Option<Set>) -> R<()> {
    let file = sets::file(&store(&app), self::game(game)?.id);
    sets::update(&file, |sets| match mods {
        Some(mods) => { sets.insert(name, mods); }
        None => { sets.remove(&name); }
    })?;
    Ok(())
}

/// What's there twice, and paints left behind by bikes.
#[tauri::command(async)]
fn doubles(app: AppHandle, game: &str) -> R<Doubles> {
    let _lock = busy();
    Ok(mods::doubles::find(&need_mods(&app, game)?, install_dir(&app, self::game(game)?).as_deref()))
}

/// Switches many mods at once. Returns what went wrong; the others are switched.
#[tauri::command(async)]
fn set_all(app: AppHandle, game: &str, rels: Vec<String>, enable: bool) -> R<Vec<String>> {
    let _lock = busy();
    let (own, rels): (Vec<_>, Vec<_>) = rels.iter().map(String::as_str).partition(|r| r.starts_with(mods::game::PREFIX));
    let mut errors = vec![];
    if !rels.is_empty() {
        errors = mods::set_all(&need_mods(&app, game)?, rels.into_iter(), enable);
    }
    if !own.is_empty() {
        let stock = need_game(&app, game)?;
        errors.extend(own.iter().filter_map(|r| mods::game::set_enabled(&stock, &r[mods::game::PREFIX.len()..], enable).err()));
    }
    Ok(errors)
}

#[tauri::command(async)]
fn remove(app: AppHandle, game: &str, rel: &str, enabled: bool) -> R<bool> {
    let _lock = busy();
    if let Some(id) = rel.strip_prefix(mods::game::PREFIX) {
        return mods::game::remove(&need_game(&app, game)?, id);
    }
    mods::remove(&need_mods(&app, game)?, rel, enabled)
}

/// Undoes `remove`, when that said it can be.
#[tauri::command(async)]
fn restore(app: AppHandle, game: &str, rel: &str, enabled: bool) -> R<()> {
    let _lock = busy();
    if let Some(id) = rel.strip_prefix(mods::game::PREFIX) {
        return mods::game::restore(&need_game(&app, game)?, id);
    }
    mods::restore(&need_mods(&app, game)?, rel, enabled)
}

#[tauri::command(async)]
fn install(app: AppHandle, game: &str, path: PathBuf, answers: Answers) -> R<Outcome> {
    let _lock = busy();
    let folder = need_mods(&app, game)?;
    mods::install(&folder, install_dir(&app, self::game(game)?).as_deref(), &path, &answers)
}

/// A question about an install was cancelled.
#[tauri::command(async)]
fn forget_unpacked() {
    let _lock = busy();
    mods::forget_unpacked();
}

/// Mods waiting in Downloads and on the desktop, and on a Steam Deck also on its SD card.
#[tauri::command(async)]
fn downloads(app: AppHandle) -> Vec<Candidate> {
    let mut folders = vec![user_dir(&app, app.path().download_dir(), "Downloads"), user_dir(&app, app.path().desktop_dir(), "Desktop")];
    if devices::is_deck() {
        folders.extend(cards(Path::new("/run/media")));
    }
    mods::candidates(&folders)
}

/// SteamOS puts a card at /run/media/<label>, or with the user's name in between.
fn cards(media: &Path) -> Vec<PathBuf> {
    let below = |d: &Path| fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect::<Vec<_>>();
    let tops = below(media);
    tops.iter().flat_map(|t| below(t)).chain(tops.iter().cloned()).flat_map(|d| [d.join("Downloads"), d]).filter(|d| d.is_dir()).collect()
}

/// Disks other than the one everything is on, where they get mounted.
fn drives() -> Vec<PathBuf> {
    if cfg!(windows) {
        return ('C'..='Z').map(|c| PathBuf::from(format!("{c}:\\"))).filter(|d| d.is_dir()).collect();
    }
    let below = |d: &PathBuf| fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect::<Vec<_>>();
    let media: Vec<_> = ["/mnt", "/media", "/run/media"].map(PathBuf::from).into();
    let tops: Vec<_> = media.iter().flat_map(below).collect();
    media.into_iter().chain(tops.iter().flat_map(below)).chain(tops.iter().cloned()).collect()
}

fn targets(app: &AppHandle) -> Vec<Target> {
    GAMES.iter().map(|g| Target { id: g.id, name: g.name, exe: g.exe, mods: mods_dir(app, g), stock: install_dir(app, g) }).collect()
}

/// Mods in other places on this computer.
#[tauri::command(async)]
fn find_imports(app: AppHandle) -> Vec<Found> {
    import::find(&targets(&app), &app.path().home_dir().unwrap_or_default(), &libraries(&app), &drives())
}

/// Mods in a folder the user chooses. None if they cancelled.
#[tauri::command(async)]
fn pick_import(window: Window, game: &str) -> R<Option<Vec<Found>>> {
    let Some(dir) = window.dialog().file().set_parent(&window).blocking_pick_folder() else { return Ok(None) };
    import::look(&targets(window.app_handle()), game, &dir.into_path().map_err(|e| e.to_string())?).map(Some)
}

static STOP_IMPORT: AtomicBool = AtomicBool::new(false);

#[tauri::command(async)]
fn stop_import() {
    STOP_IMPORT.store(true, Ordering::Relaxed);
}

#[derive(Serialize)]
struct Copying { name: String, done: u64, total: u64 }

/// Brings in what `find_imports` or `pick_import` found in `paths`.
#[tauri::command(async)]
fn import_mods(app: AppHandle, game: &str, paths: Vec<PathBuf>, progress: Channel<Copying>) -> R<Imported> {
    let stock = install_dir(&app, self::game(game)?);
    if let Some(stock) = stock.filter(|s| paths == [s.join("plugins")]) {
        let _lock = busy();
        return Ok(import::plugins(&stock));
    }
    STOP_IMPORT.store(false, Ordering::Relaxed);
    import::run(&need_mods(&app, game)?, &paths, &|name, done, total| {
        let _ = progress.send(Copying { name: name.to_owned(), done, total });
        !STOP_IMPORT.load(Ordering::Relaxed)
    })
}

#[tauri::command(async)]
fn pick_files(window: Window) -> Vec<PathBuf> {
    let files = window.dialog().file().set_parent(&window)
        .add_filter("Mods", &["zip", "rar", "7z", "pkz", "pnt", "dlo", "dli"])
        .add_filter("All files", &["*"])
        .blocking_pick_files();
    files.unwrap_or_default().into_iter().filter_map(|f| f.into_path().ok()).collect()
}

/// Lets the user choose the mods folder, or the one the game is installed in with `own`, or goes
/// back to finding it. False if they cancelled.
#[tauri::command(async)]
fn pick_folder(window: Window, game: &str, reset: bool, own: bool) -> R<bool> {
    let app = window.app_handle();
    let g = self::game(game)?;
    let key = if own { own_folder(g) } else { g.id.into() };
    let mut picked = picked_folders(app);
    if reset {
        picked.remove(&key);
    } else {
        let Some(dir) = window.dialog().file().set_parent(&window).blocking_pick_folder() else { return Ok(false) };
        let dir = dir.into_path().map_err(|e| e.to_string())?;
        if own && !dir.join(format!("{}.exe", g.exe)).is_file() {
            return Err(format!("{}.exe isn't in that folder. Choose the one {} is installed in.", g.exe, g.name));
        }
        picked.insert(key, dir);
    }
    let file = folders_file(app)?;
    fs::create_dir_all(file.parent().unwrap())
        .and_then(|_| fs::write(&file, serde_json::to_vec_pretty(&picked).unwrap()))
        .map_err(|e| format!("Couldn't save that: {e}"))?;
    Ok(true)
}

/// `what` is "play", "store", "site", "folder", "game folder", "keyboard" (Steam's, on the screen), or a mod to show in the file manager.
#[tauri::command(async)]
fn open(app: AppHandle, game: &str, what: &str, enabled: bool) -> R<()> {
    let g = self::game(game)?;
    match what {
        "play" => launch(&app, &format!("steam://rungameid/{}", g.appid)),
        "store" => launch(&app, &format!("steam://install/{}", g.appid)),
        "site" => launch(&app, g.site),
        "keyboard" => launch(&app, "steam://open/keyboard"),
        "folder" => {
            let dir = need_mods(&app, game)?;
            fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            launch(&app, &dir.to_string_lossy())
        }
        "game folder" => launch(&app, &need_game(&app, game)?.to_string_lossy()),
        rel if rel.starts_with(mods::game::PREFIX) => {
            let path = mods::game::locate(&need_game(&app, game)?, &rel[mods::game::PREFIX.len()..])?;
            app.opener().reveal_item_in_dir(path).map_err(|e| e.to_string())
        }
        rel => {
            let path = mods::locate(&need_mods(&app, game)?, rel, enabled)?;
            app.opener().reveal_item_in_dir(path).map_err(|e| e.to_string())
        }
    }
}

/// Opens a link or folder with whatever the system uses for it.
#[cfg(target_os = "linux")]
fn launch(_app: &AppHandle, target: &str) -> R<()> {
    // Not the opener plugin: it would pass the AppImage's environment on.
    let mut child = mods::system_command(Path::new("xdg-open")).arg(target).spawn().map_err(|e| format!("Couldn't run xdg-open: {e}"))?;
    // This lasts as long as Steam does, if this is what started it.
    std::thread::spawn(move || child.wait());
    Ok(())
}
#[cfg(not(target_os = "linux"))]
fn launch(app: &AppHandle, target: &str) -> R<()> {
    if target.contains("://") { app.opener().open_url(target, None::<&str>) } else { app.opener().open_path(target, None::<&str>) }
        .map_err(|e| e.to_string())
}

// ---------------------------------------------------------------- updates

/// A newer release on GitHub. The plugin only accepts files signed with our key.
async fn newer(app: &AppHandle) -> R<Option<Update>> {
    // A plain `cargo build` binary can't replace itself, so it doesn't look.
    if tauri::utils::platform::bundle_type().is_none() {
        return Ok(None);
    }
    app.updater().map_err(|e| e.to_string())?.check().await.map_err(|e| format!("Couldn't check for updates: {e}"))
}

#[tauri::command]
async fn find_update(app: AppHandle) -> R<Option<String>> {
    Ok(newer(&app).await?.map(|u| u.version))
}

/// Downloads the update, puts it in place and restarts. Sends the percentage as it goes.
#[tauri::command]
async fn install_update(app: AppHandle, progress: Channel<u64>) -> R<()> {
    let update = newer(&app).await?.ok_or("This is already the newest version")?;
    let (mut got, mut last) = (0, 0);
    let on_chunk = |n: usize, total: Option<u64>| {
        got += n as u64;
        let percent = got * 100 / total.unwrap_or(u64::MAX).max(1);
        if percent != last {
            last = percent;
            let _ = progress.send(percent);
        }
    };
    let bytes = update.download(on_chunk, || {}).await.map_err(|e| format!("Couldn't download the update: {e}"))?;
    let _lock = busy(); // never restart while mods are being moved
    update.install(bytes).map_err(|e| format!("Couldn't install the update: {e}"))?;
    app.restart()
}

// ---------------------------------------------------------------- pictures

/// art://localhost/hero/gp or /thumb/gp/1/tracks/Foo (1 = enabled).
fn art(app: &AppHandle, path: &str) -> Option<(Vec<u8>, &'static str)> {
    let mut parts = path.trim_start_matches('/').splitn(4, '/');
    let (kind, g) = (parts.next()?, game(parts.next()?).ok()?);
    // Steam keeps the store art of every game in the library, installed or not.
    let steam = |file: &str| {
        steam_roots(app).iter().find_map(|r| fs::read(r.join("appcache/librarycache").join(g.appid).join(file)).ok())
    };
    match kind {
        "hero" => Some((steam("library_hero.jpg")?, "image/jpeg")),
        "thumb" => {
            let enabled = parts.next()? == "1";
            Some((mods::thumbnail(&mods_dir(app, g)?, parts.next()?, enabled)?, "image/jpeg"))
        }
        _ => None,
    }
}

/// Makes the window fit a small screen like the Steam Deck's, 1280 by 800.
fn fit(window: &WebviewWindow) {
    if devices::game_mode() {
        let _ = window.set_fullscreen(true);
        // Everything is meant for a desk. On a Deck that's read from further away, on 7 inches.
        if devices::is_deck() {
            let _ = window.set_zoom(1.25);
        }
    } else if let (Ok(Some(screen)), Ok(size)) = (window.current_monitor(), window.outer_size())
        && (screen.size().width <= size.width || screen.size().height <= size.height)
    {
        let _ = window.maximize();
    }
}

fn main() {
    // WebKit on NVIDIA under Wayland dies at startup with "Error 71 (Protocol error)" unless the
    // driver's explicit sync is off. Other drivers ignore this, and it keeps GPU rendering.
    #[cfg(target_os = "linux")]
    if std::env::var_os("__NV_DISABLE_EXPLICIT_SYNC").is_none() {
        // SAFETY: nothing else is running yet.
        unsafe { std::env::set_var("__NV_DISABLE_EXPLICIT_SYNC", "1") };
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .register_asynchronous_uri_scheme_protocol("art", |ctx, request, responder| {
            let app = ctx.app_handle().clone();
            tauri::async_runtime::spawn_blocking(move || {
                let path = percent_encoding::percent_decode_str(request.uri().path()).decode_utf8_lossy().into_owned();
                responder.respond(match art(&app, &path) {
                    Some((bytes, mime)) => Response::builder().header(header::CONTENT_TYPE, mime).body(bytes).unwrap(),
                    None => Response::builder().status(404).body(vec![]).unwrap(),
                });
            });
        })
        .manage(devices::state())
        .setup(|app| {
            if let Err(e) = devices::start(app.handle()) {
                eprintln!("Couldn't start syncing: {e}");
            }
            if let Some(window) = app.get_webview_window("main") {
                fit(&window);
            }
            #[cfg(target_os = "linux")]
            {
                let app = app.handle().clone();
                std::thread::spawn(move || {
                    if let Err(e) = shortcuts::refresh(&app) {
                        eprintln!("Couldn't update the menu entry: {e}");
                    }
                });
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            status, set_enabled, set_all, remove, restore, doubles, save_set, install, forget_unpacked, downloads, find_imports, pick_import, import_mods, stop_import, pick_files, pick_folder, open, find_update, install_update,
            devices::devices, devices::set_hosting, devices::set_by_hand, devices::set_plugins, devices::forget, devices::find_hosts, devices::pair,
            devices::pair_answer, devices::sync, devices::stop_sync, devices::add_to_steam
        ])
        .build(tauri::generate_context!())
        .expect("couldn't start Baffle")
        .run(|_, event| if matches!(event, tauri::RunEvent::Exit) { mods::forget_unpacked() });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steam_files() {
        let text = "\"0\"\n{\n\t\"path\"\t\t\"D:\\\\Games\"\n}\n\"1\"\n{\n\"path\" \"/mnt/games\"\n\"label\" \"\"\n}";
        assert_eq!(vdf(text, "path").collect::<Vec<_>>(), [r"D:\Games", "/mnt/games"]);
    }

    #[test]
    fn proton_paths() {
        let c = Some(Path::new("/pfx/drive_c"));
        assert_eq!(native_path(r"Z:\home\me\mods", c), Path::new("/home/me/mods"));
        assert_eq!(native_path(r"C:\mods", c), Path::new("/pfx/drive_c/mods"));
        assert_eq!(native_path(r"D:\mods", None), Path::new(r"D:\mods"));
    }

    #[cfg(unix)]
    #[test]
    fn proton_drives() {
        let pfx = std::env::temp_dir().canonicalize().unwrap().join(format!("baffle-pfx-{}", std::process::id()));
        for d in ["dosdevices", "drive_c", "games"] { fs::create_dir_all(pfx.join(d)).unwrap() }
        std::os::unix::fs::symlink(pfx.join("games"), pfx.join("dosdevices/d:")).unwrap();
        std::os::unix::fs::symlink("../drive_c", pfx.join("dosdevices/c:")).unwrap();
        let c = pfx.join("drive_c");
        assert_eq!(native_path(r"D:\My\mods", Some(&c)), pfx.join("games/My/mods"));
        assert_eq!(native_path(r"C:\mods", Some(&c)), c.join("mods"));
        fs::remove_dir_all(&pfx).unwrap();
    }
}
