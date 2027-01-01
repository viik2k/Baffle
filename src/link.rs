//! Talking to Baffle on another device in the same network. No Tauri in here, so it can be tested
//! on its own.
//!
//! One device is the host and listens. The other one connects, compares and does the asking, so
//! only the host needs an open port. Everything after the first few bytes is encrypted with keys
//! that both devices keep (the Noise protocol, pattern XX). Pairing shows the same code on both:
//! each side commits to its half before it sees the other's, so someone in the middle gets one
//! guess in a million.

mod plugins;

pub use plugins::Pending;

use crate::mods::game::{self, Parcel};
use crate::mods::sync::{self, Base, Hashes, STOPPED, Staging, Step, Unit, Units, hex};
use crate::mods::{R, busy};
use crate::sets::{self, Sets};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use snow::TransportState;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, ErrorKind, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// TCP for the sync itself, UDP for finding the host.
pub const PORT: u16 = 47829;
const NOISE: &str = "Noise_XX_25519_ChaChaPoly_SHA256";
/// Sent first, in the clear. The last byte goes up when the messages change.
const HELLO: [u8; 8] = *b"baffle\0\x02";
const PROBE: &[u8] = b"baffle?";
/// The most a Noise message can carry.
const CHUNK: usize = 65535 - 16;
/// How long the other side may stay silent.
const SOON: Duration = Duration::from_secs(10);
const WORKING: Duration = Duration::from_secs(120);
/// The other device lists its own mods first, which takes long the first time.
const LISTING: Duration = Duration::from_secs(30 * 60);
const ANSWER: Duration = Duration::from_secs(120);
const SMALL: usize = 4 << 10;
const LARGE: usize = 256 << 20;

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Keys {
    pub secret: String,
    /// Also what other devices know this one by.
    pub public: String,
}
impl Keys {
    pub fn new() -> R<Keys> {
        let pair = snow::Builder::new(NOISE.parse().unwrap()).generate_keypair().map_err(|e| format!("Couldn't make a key: {e}"))?;
        Ok(Keys { secret: hex(&pair.private), public: hex(&pair.public) })
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Peer {
    pub key: String,
    pub name: String,
    /// Where it was last, with the port. Empty for devices that connect to us.
    pub addr: String,
}

/// What this module needs from the app.
pub trait Device: Send + Sync {
    fn keys(&self) -> Keys;
    fn name(&self) -> String;
    /// Shows a pairing code and asks whether the other device shows the same.
    fn ask(&self, who: &str, code: &str) -> Receiver<bool>;
    /// The question is settled, whoever answered it.
    fn asked(&self);
    /// A device that may sync with this host.
    fn client(&self, key: &str) -> Option<Peer>;
    fn add_client(&self, peer: Peer);
    fn games(&self) -> Vec<&'static str>;
    fn folder(&self, game: &str) -> R<PathBuf>;
    /// Whether the mods in the game's own folder sync too.
    fn plugins(&self) -> bool;
    /// The folder a game is installed in.
    fn game_folder(&self, game: &str) -> R<PathBuf>;
    /// Where to keep hashes and what was synced.
    fn store(&self) -> PathBuf;
    /// Held during a sync, so there is one at a time.
    fn syncing(&self) -> &Mutex<()>;
    /// A client has finished with this host.
    fn served(&self, who: &str, served: Served);
}

#[derive(Serialize, Default, Clone, Debug)]
pub struct Served {
    pub got: Vec<String>,
    pub sent: Vec<String>,
    pub removed: Vec<String>,
    /// Mod sets changed here.
    pub sets: bool,
    pub notes: Vec<String>,
    /// What Steam's launch options have to say, for a plugin that arrived here.
    pub launch: Option<String>,
    /// The files of the plugins that arrived.
    #[serde(skip)]
    placed: Vec<String>,
}

#[derive(Serialize, Deserialize)]
enum Msg {
    // Pairing. The client commits to a number, the host sends its own, then the client reveals.
    Pair { name: String, commit: String },
    Number { name: String, number: String },
    Reveal { number: String },
    Answer(bool),
    // Syncing. The client asks, the host answers.
    Open,
    Games(Vec<String>),
    List { game: String },
    Working { done: u64, total: u64 },
    Units { folder: String, units: Vec<Unit> },
    /// Answered with Ok and then the files' bytes, one after the other.
    Get { game: String, key: String },
    /// Followed by the files' bytes.
    Put { game: String, unit: Unit },
    Drop { game: String, key: String },
    /// The client's mod sets, and what both had last time. Answered with what both have now.
    Sets { game: String, sets: Sets, base: Sets },
    SetsAre(Sets),
    /// The mods in the game's own folder. Answered with them, or with why they don't sync.
    Plugins { game: String },
    PluginList { folder: String, units: Vec<Unit> },
    /// Answered with the parcel and then the files' bytes.
    GetPlugin { game: String, key: String },
    Parcel(Parcel),
    /// Followed by the files' bytes.
    PutPlugin { game: String, parcel: Parcel },
    DropPlugin { game: String, key: String },
    Ok,
    Err(String),
}

// ---------------------------------------------------------------- an encrypted connection

struct Wire {
    stream: TcpStream,
    noise: TransportState,
    /// Decrypted bytes nobody has read yet, from `at` on.
    input: Vec<u8>,
    at: usize,
    output: Vec<u8>,
    frame: Vec<u8>,
}

fn bad(what: impl ToString) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, what.to_string())
}

fn read_frame<'a>(mut s: &TcpStream, buf: &'a mut Vec<u8>) -> io::Result<&'a [u8]> {
    let mut len = [0; 2];
    s.read_exact(&mut len)?;
    buf.resize(u16::from_be_bytes(len) as usize, 0);
    s.read_exact(buf)?;
    Ok(buf)
}

fn write_frame(mut s: &TcpStream, bytes: &[u8]) -> io::Result<()> {
    let mut all = Vec::with_capacity(bytes.len() + 2);
    all.extend((bytes.len() as u16).to_be_bytes());
    all.extend(bytes);
    s.write_all(&all)
}

impl Wire {
    /// Shakes hands. Also returns the other device's public key and the hash of the handshake,
    /// which is different on both ends if someone sits in between.
    fn new(stream: TcpStream, keys: &Keys, first: bool) -> io::Result<(Wire, String, Vec<u8>)> {
        stream.set_nodelay(true)?;
        stream.set_read_timeout(Some(SOON))?;
        stream.set_write_timeout(Some(WORKING))?;
        let mut hello = [0; 8];
        if first {
            (&stream).write_all(&HELLO)?;
            (&stream).read_exact(&mut hello)?;
        } else {
            (&stream).read_exact(&mut hello)?;
            if hello[..7] == HELLO[..7] {
                (&stream).write_all(&HELLO)?;
            }
        }
        if hello[..7] != HELLO[..7] {
            return Err(bad("That isn't Baffle"));
        }
        if hello != HELLO {
            return Err(bad("The two devices have different versions of Baffle. Update both."));
        }

        let secret = unhex(&keys.secret).ok_or_else(|| bad("This device's key is damaged"))?;
        let builder = snow::Builder::new(NOISE.parse().unwrap()).prologue(&HELLO).and_then(|b| b.local_private_key(&secret)).map_err(bad)?;
        let mut noise = if first { builder.build_initiator() } else { builder.build_responder() }.map_err(bad)?;
        let (mut buf, mut out) = (vec![], vec![0; 1024]);
        while !noise.is_handshake_finished() {
            if noise.is_my_turn() {
                let n = noise.write_message(&[], &mut out).map_err(bad)?;
                write_frame(&stream, &out[..n])?;
            } else {
                noise.read_message(read_frame(&stream, &mut buf)?, &mut out).map_err(bad)?;
            }
        }
        let hash = noise.get_handshake_hash().to_vec();
        let key = hex(noise.get_remote_static().ok_or_else(|| bad("No key"))?);
        let noise = noise.into_transport_mode().map_err(bad)?;
        Ok((Wire { stream, noise, input: vec![], at: 0, output: vec![], frame: vec![] }, key, hash))
    }

    fn patience(&self, t: Duration) -> io::Result<()> {
        self.stream.set_read_timeout(Some(t))
    }

    fn send(&mut self, msg: &Msg) -> io::Result<()> {
        let json = serde_json::to_vec(msg)?;
        self.write_all(&(json.len() as u32).to_be_bytes())?;
        self.write_all(&json)?;
        self.flush()
    }

    fn recv(&mut self, most: usize) -> io::Result<Msg> {
        let mut len = [0; 4];
        self.read_exact(&mut len)?;
        let len = u32::from_be_bytes(len) as usize;
        if len > most {
            return Err(bad("The message is too long"));
        }
        // Grows as bytes arrive, so a false length costs nothing.
        let mut json = vec![];
        self.take(len as u64).read_to_end(&mut json)?;
        serde_json::from_slice(&json).map_err(bad)
    }

    /// Whether something has arrived. Fails when the other side has hung up.
    fn waiting(&self) -> io::Result<bool> {
        if self.at < self.input.len() {
            return Ok(true);
        }
        self.stream.set_nonblocking(true)?;
        let got = self.stream.peek(&mut [0]);
        self.stream.set_nonblocking(false)?;
        match got {
            Ok(0) => Err(ErrorKind::UnexpectedEof.into()),
            Ok(_) => Ok(true),
            Err(e) if e.kind() == ErrorKind::WouldBlock => Ok(false),
            Err(e) => Err(e),
        }
    }
}

impl Read for Wire {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.at == self.input.len() {
            read_frame(&self.stream, &mut self.frame)?;
            self.input.resize(self.frame.len(), 0);
            let n = self.noise.read_message(&self.frame, &mut self.input).map_err(bad)?;
            self.input.truncate(n);
            self.at = 0;
        }
        let n = buf.len().min(self.input.len() - self.at);
        buf[..n].copy_from_slice(&self.input[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

impl Write for Wire {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = buf.len().min(CHUNK - self.output.len());
        self.output.extend(&buf[..n]);
        if self.output.len() == CHUNK {
            self.flush()?;
        }
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        if !self.output.is_empty() {
            self.frame.resize(self.output.len() + 16, 0);
            let n = self.noise.write_message(&self.output, &mut self.frame).map_err(bad)?;
            write_frame(&self.stream, &self.frame[..n])?;
            self.output.clear();
        }
        Ok(())
    }
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.is_ascii() || s.len() % 2 != 0 { return None }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

/// A name from another device, fit to show.
fn clean(name: &str) -> String {
    let name: String = name.chars().filter(|c| !c.is_control()).take(40).collect();
    if name.trim().is_empty() { "Unnamed device".into() } else { name.trim().into() }
}

// ---------------------------------------------------------------- pairing

fn random() -> io::Result<String> {
    let mut b = [0; 32];
    getrandom::fill(&mut b).map_err(bad)?;
    Ok(hex(&b))
}
fn commitment(number: &str) -> String {
    hex(&Sha256::digest(format!("baffle commit {number}")))
}
/// Six digits both devices only agree on when they share one connection.
fn code(handshake: &[u8], client: &str, host: &str) -> String {
    let sum = Sha256::digest(format!("baffle code {} {client} {host}", hex(handshake)));
    let n = u64::from_be_bytes(sum[..8].try_into().unwrap()) % 1_000_000;
    format!("{:03} {:03}", n / 1000, n % 1000)
}

/// Asks on both devices at once. The first no, or either one leaving, settles it.
fn agree(wire: &mut Wire, dev: &dyn Device, who: &str, code: &str) -> io::Result<bool> {
    let answer = dev.ask(who, code);
    let end = Instant::now() + ANSWER;
    let (mut mine, mut theirs) = (None, None);
    let result = loop {
        if mine.is_none() {
            match answer.recv_timeout(Duration::from_millis(150)) {
                Ok(a) => mine = Some(a),
                Err(RecvTimeoutError::Disconnected) => mine = Some(false),
                Err(RecvTimeoutError::Timeout) => {}
            }
            if let Some(a) = mine && let Err(e) = wire.send(&Msg::Answer(a)) { break Err(e) }
        } else {
            thread::sleep(Duration::from_millis(100));
        }
        if theirs.is_none() {
            match wire.waiting().and_then(|w| if w { wire.recv(SMALL).map(Some) } else { Ok(None) }) {
                Ok(Some(Msg::Answer(a))) => theirs = Some(a),
                Ok(None) => {}
                Ok(_) => break Err(bad("Unexpected message")),
                Err(e) => break Err(e),
            }
        }
        match (mine, theirs) {
            (Some(true), Some(true)) => break Ok(true),
            (Some(false), _) | (_, Some(false)) => break Ok(false),
            _ if Instant::now() > end => break Ok(false),
            _ => {}
        }
    };
    dev.asked();
    result
}

/// Pairs this device with the host at `addr`.
pub fn pair(dev: &dyn Device, addr: &str) -> R<Peer> {
    let (mut wire, key, hash, addr) = connect(dev, addr)?;
    let go = || -> io::Result<R<Peer>> {
        let number = random()?;
        wire.send(&Msg::Pair { name: dev.name(), commit: commitment(&number) })?;
        let (name, theirs) = match wire.recv(SMALL)? {
            Msg::Number { name, number } => (clean(&name), number),
            Msg::Err(e) => return Ok(Err(e)),
            _ => return Err(bad("Unexpected message")),
        };
        wire.send(&Msg::Reveal { number: number.clone() })?;
        let yes = agree(&mut wire, dev, &name, &code(&hash, &number, &theirs))?;
        if !yes {
            return Ok(Err("The devices weren't connected".into()));
        }
        // The first sync follows at once, so wait until the host has written this device down.
        Ok(match wire.recv(SMALL)? {
            Msg::Ok => Ok(Peer { key, name, addr }),
            Msg::Err(e) => Err(e),
            _ => return Err(bad("Unexpected message")),
        })
    };
    go().unwrap_or_else(|e| Err(lost(&e)))
}

fn host_pair(wire: &mut Wire, dev: &dyn Device, asking: &Mutex<()>, key: String, hash: &[u8], name: &str, commit: &str) -> io::Result<()> {
    let Ok(_one) = asking.try_lock() else {
        return wire.send(&Msg::Err(format!("{} is already connecting to another device", dev.name())));
    };
    let (name, number) = (clean(name), random()?);
    wire.send(&Msg::Number { name: dev.name(), number: number.clone() })?;
    let Msg::Reveal { number: theirs } = wire.recv(SMALL)? else { return Err(bad("Unexpected message")) };
    if commitment(&theirs) != commit {
        return Err(bad("The number doesn't match"));
    }
    if agree(wire, dev, &name, &code(hash, &theirs, &number))? {
        dev.add_client(Peer { key: key.clone(), name, addr: String::new() });
        let saved = dev.client(&key).is_some();
        wire.send(&if saved { Msg::Ok } else { Msg::Err(format!("{} couldn't save the connection", dev.name())) })?;
    }
    Ok(())
}

// ---------------------------------------------------------------- finding each other

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Found {
    pub name: String,
    pub key: String,
    #[serde(default)]
    pub addr: String,
}

/// Hosts that answer in this network.
pub fn find(own: &str) -> Vec<Found> {
    probe((Ipv4Addr::BROADCAST, PORT).into(), own, Duration::from_millis(1200)).unwrap_or_default()
}

fn probe(to: SocketAddr, own: &str, time: Duration) -> io::Result<Vec<Found>> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    socket.set_broadcast(true)?;
    socket.set_read_timeout(Some(time / 4))?;
    let (end, mut buf) = (Instant::now() + time, [0; 512]);
    let mut found: BTreeMap<String, Found> = BTreeMap::new();
    let mut sent = None;
    while Instant::now() < end {
        // Again and again, because WiFi drops broadcasts.
        if sent.is_none_or(|t: Instant| t.elapsed() > time / 4) {
            socket.send_to(PROBE, to)?;
            sent = Some(Instant::now());
        }
        let Ok((n, from)) = socket.recv_from(&mut buf) else { continue };
        if let Ok(f) = serde_json::from_slice::<Found>(&buf[..n]) && f.key != own {
            found.insert(f.key.clone(), Found { name: clean(&f.name), addr: from.to_string(), key: f.key });
        }
    }
    Ok(found.into_values().collect())
}

/// This device's address in the local network. Nothing is sent to find out.
pub fn local_address() -> Option<String> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    socket.local_addr().ok().map(|a| a.ip().to_string())
}

fn connect(dev: &dyn Device, addr: &str) -> R<(Wire, String, Vec<u8>, String)> {
    let addr = addr.trim();
    let full = if addr.contains(':') { addr.to_owned() } else { format!("{addr}:{PORT}") };
    let unreachable = |_| format!("Nothing answers at {addr}. Is Baffle open there, and set as the host?");
    let to = full.to_socket_addrs().ok().and_then(|mut a| a.find(|a| a.is_ipv4())).ok_or_else(|| format!("{addr} isn't an address"))?;
    let stream = TcpStream::connect_timeout(&to, Duration::from_secs(3)).map_err(unreachable)?;
    let (wire, key, hash) = Wire::new(stream, &dev.keys(), true).map_err(|e| lost(&e))?;
    Ok((wire, key, hash, to.to_string()))
}

/// Connects to a paired host, looking for it if it isn't where it was.
fn reach(dev: &dyn Device, host: &mut Peer) -> R<Wire> {
    if let Ok((wire, key, ..)) = connect(dev, &host.addr) && key == host.key {
        return Ok(wire);
    }
    for f in find(&dev.keys().public).into_iter().filter(|f| f.key == host.key) {
        let (wire, key, _, addr) = connect(dev, &f.addr)?;
        if key == host.key {
            host.addr = addr;
            return Ok(wire);
        }
    }
    Err(format!("Can't find {}. Is Baffle open there, on the same network?", host.name))
}

fn lost(e: &io::Error) -> String {
    match e.kind() {
        ErrorKind::InvalidData | ErrorKind::Interrupted => e.to_string(),
        ErrorKind::TimedOut | ErrorKind::WouldBlock => "The other device stopped answering".into(),
        _ => "The connection was lost".into(),
    }
}

// ---------------------------------------------------------------- files

/// Called with the bytes just copied. False stops the sync.
type Tick<'a> = &'a dyn Fn(u64) -> bool;

fn stopped() -> io::Error {
    io::Error::new(ErrorKind::Interrupted, STOPPED)
}

/// Sends exactly as many bytes as were announced. If a file has changed since, its hash won't match
/// and the other side drops it, which is simpler than a way to call it off.
fn send_files(wire: &mut Wire, unit: &Unit, tick: Tick) -> io::Result<()> {
    let mut buf = vec![0; CHUNK];
    for f in &unit.files {
        let (mut file, mut left) = (File::open(&f.path).ok(), f.size);
        while left > 0 {
            let want = buf.len().min(left as usize);
            let n = match file.as_mut().map_or(0, |file| file.read(&mut buf[..want]).unwrap_or(0)) {
                0 => { file = None; buf[..want].fill(0); want }
                n => n,
            };
            wire.write_all(&buf[..n])?;
            left -= n as u64;
            if !tick(n as u64) { return Err(stopped()) }
        }
    }
    wire.flush()
}

/// Reads a unit's files into the staging folder and checks them. The outer error means the
/// connection is gone, the inner one that only this unit failed.
fn recv_files(wire: &mut Wire, unit: &Unit, stage: &Staging, tick: Tick) -> io::Result<R<()>> {
    let (mut buf, mut result) = (vec![0; CHUNK], Ok(()));
    for (i, f) in unit.files.iter().enumerate() {
        // After a problem here, a full disk say, the rest still has to be read.
        let mut file = if result.is_ok() { File::create(stage.file(i)).map_err(|e| result = Err(format!("Couldn't save {}: {e}", unit.name()))).ok() } else { None };
        let (mut sha, mut left) = (Sha256::new(), f.size);
        while left > 0 {
            let want = buf.len().min(left as usize);
            let n = wire.read(&mut buf[..want])?;
            if n == 0 { return Err(ErrorKind::UnexpectedEof.into()) }
            if let Some(Err(e)) = file.as_mut().map(|file| file.write_all(&buf[..n])) {
                (file, result) = (None, Err(format!("Couldn't save {}: {e}", unit.name())));
            }
            sha.update(&buf[..n]);
            left -= n as u64;
            if !tick(n as u64) { return Err(stopped()) }
        }
        if result.is_ok() && hex(&sha.finalize()) != f.hash {
            result = Err(format!("{} changed while it was copied. The next sync picks it up.", unit.name()));
        }
    }
    Ok(result)
}

fn load<T: DeserializeOwned>(file: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(file).ok()?).ok()
}
/// Written beside it first, so it's never half a file.
pub fn save<T: Serialize>(file: &Path, what: &T) -> io::Result<()> {
    let new = file.with_extension("new");
    fs::create_dir_all(file.parent().unwrap_or(file))?;
    let mut options = File::options();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(&new)?.write_all(&serde_json::to_vec(what)?)?;
    fs::rename(new, file)
}

/// The mods of one game on this device.
struct Shelf {
    mods: PathBuf,
    units: Units,
    hashes: Hashes,
    file: PathBuf,
    /// Tells this folder from one chosen later.
    id: String,
}

fn shelf(dev: &dyn Device, game: &str, tell: &dyn Fn(u64, u64) -> bool) -> R<Shelf> {
    let mods = dev.folder(game)?;
    let file = dev.store().join(format!("hashes-{game}.json"));
    let mut units = { let _lock = busy(); sync::units(&mods)? };
    let mut hashes = load(&file).unwrap_or_default();
    let done = sync::hash(&mut units, &mut hashes, tell);
    let _ = save(&file, &hashes); // also what a stopped one got done
    done?;
    let id = hex(&Sha256::digest(mods.to_string_lossy().as_bytes()));
    Ok(Shelf { mods, units, hashes, file, id })
}

// ---------------------------------------------------------------- the client's side

#[derive(Serialize, Clone, Debug)]
pub struct Progress {
    /// Comparing, not copying yet.
    pub checking: bool,
    pub game: String,
    /// The mod being copied.
    pub name: String,
    pub done: u64,
    pub total: u64,
}

#[derive(Serialize, Default, Debug)]
pub struct Report {
    pub game: String,
    pub got: Vec<String>,
    pub sent: Vec<String>,
    pub removed_here: Vec<String>,
    pub removed_there: Vec<String>,
    /// Mod sets changed on this device.
    pub sets: bool,
    /// Bytes to copy.
    pub bytes: u64,
    pub errors: Vec<String>,
    pub notes: Vec<String>,
    /// Plugins that are waiting to be approved.
    pub plugins: Vec<Pending>,
    /// Why plugins stayed as they are, when they're meant to sync.
    pub plugins_off: Option<String>,
}

#[derive(Serialize, Default, Debug)]
pub struct Synced {
    /// Nothing was changed yet: these two folders haven't been synced before. The reports say what
    /// would happen; sync again with `sure`.
    pub ask: bool,
    pub games: Vec<Report>,
    /// Games only one of the devices has a mods folder for.
    pub skipped: Vec<String>,
    /// What Steam's launch options have to say, for a plugin that arrived.
    pub launch: Option<String>,
}

#[derive(Serialize, Deserialize, Default)]
struct Last {
    host: String,
    here: String,
    there: String,
    units: Base,
    #[serde(default)]
    sets: Sets,
    #[serde(default)]
    plugins: plugins::Remembered,
}

struct Job {
    game: String,
    shelf: Shelf,
    host: Units,
    there: String,
    last: Option<Base>,
    sets: Sets,
    steps: Vec<(String, Step)>,
    file: PathBuf,
    /// None when plugins don't sync this time, and then what was remembered is kept.
    plugins: Option<plugins::Compared>,
    remembered: plugins::Remembered,
    plugins_off: Option<String>,
}

/// Makes the mods of this device and the host the same. `approved` holds the plugin changes that
/// may be made, by the ids an earlier sync gave them.
pub fn sync(dev: &dyn Device, host: &mut Peer, sure: bool, approved: &[String], tell: &dyn Fn(Progress) -> bool) -> R<Synced> {
    let Ok(_one) = dev.syncing().try_lock() else { return Err("A sync is already running".into()) };
    let mut wire = reach(dev, host)?;
    let gone = |e: io::Error| if e.kind() == ErrorKind::Interrupted { STOPPED.to_owned() } else { format!("{} ({})", lost(&e), host.name) };
    wire.send(&Msg::Open).map_err(gone)?;
    let theirs = match wire.recv(SMALL).map_err(gone)? {
        Msg::Games(g) => g,
        Msg::Err(e) => return Err(e),
        _ => return Err("Unexpected answer".into()),
    };
    wire.patience(WORKING).map_err(gone)?;

    let mut out = Synced::default();
    let checking = |game: &str, done, total| tell(Progress { checking: true, game: game.into(), name: String::new(), done, total });
    // Our own first, so the host isn't kept waiting halfway.
    let mut shelves = vec![];
    for game in dev.games() {
        match (dev.folder(game).is_ok(), theirs.iter().any(|g| g == game)) {
            (true, true) => shelves.push((game, shelf(dev, game, &|done, total| checking(game, done, total))?)),
            (false, false) => {}
            _ => out.skipped.push(game.into()),
        }
    }
    let mut jobs = vec![];
    for (game, shelf) in shelves {
        wire.send(&Msg::List { game: game.into() }).map_err(gone)?;
        let (there, host_units) = loop {
            match wire.recv(LARGE).map_err(gone)? {
                Msg::Working { done, total } => if !checking(game, done, total) { return Err(STOPPED.into()) },
                Msg::Units { folder, units } => break (folder, units),
                Msg::Err(e) => return Err(format!("{}: {e}", host.name)),
                _ => return Err("Unexpected answer".into()),
            }
        };
        let mut units = Units::new();
        for u in host_units {
            u.check()?;
            units.insert(u.rel.to_lowercase(), u);
        }
        let file = dev.store().join(format!("synced-{game}.json"));
        // What was synced before only counts for the same two folders. An empty one is more often
        // a fresh install or a missing drive than someone deleting everything, so then nothing
        // gets deleted on the other device either.
        let previous = load::<Last>(&file).filter(|l| l.host == host.key).unwrap_or_default();
        let same = (&previous.here, &previous.there) == (&shelf.id, &there) && !shelf.units.is_empty() && !units.is_empty();
        let (last, sets) = if same { (Some(previous.units), previous.sets) } else { Default::default() };
        let steps = sync::plan(&shelf.units, &units, last.as_ref());
        out.ask |= last.is_none() && !steps.is_empty() && !sure;
        let (mut compared, mut plugins_off) = (None, None);
        if dev.plugins() {
            match plugins::Compared::new(&mut wire, dev, game, &previous.plugins).map_err(gone)? {
                Ok(c) => compared = Some(c),
                Err(why) => plugins_off = Some(why),
            }
        }
        jobs.push(Job { game: game.into(), shelf, host: units, there, last, sets, steps, file, plugins: compared, remembered: previous.plugins, plugins_off });
    }

    let mut total = 0;
    for j in &jobs {
        let mut r = Report { game: j.game.clone(), ..Default::default() };
        for (key, step) in &j.steps {
            let from = if matches!(step, Step::Get | Step::DropThere) { &j.host } else { &j.shelf.units };
            let u = &from[key];
            r.bytes += if matches!(step, Step::Get | Step::Send) { u.size() } else { 0 };
            if out.ask {
                match step { Step::Get => &mut r.got, Step::Send => &mut r.sent, Step::DropHere => &mut r.removed_here, Step::DropThere => &mut r.removed_there }.push(u.name());
            }
        }
        if let Some(p) = &j.plugins {
            r.plugins = p.waiting(approved);
            total += p.bytes(approved);
        }
        r.plugins_off = j.plugins_off.clone();
        total += r.bytes;
        out.games.push(r);
    }
    if out.ask {
        return Ok(out);
    }

    let done = Cell::new(0);
    let mut placed = vec![];
    for (mut j, r) in jobs.into_iter().zip(&mut out.games) {
        // Until it's done, a step counts as failed.
        let mut failed: BTreeSet<_> = j.steps.iter().map(|s| s.0.clone()).collect();
        let game = j.game.clone();
        let progress = |name: &str, n| {
            done.set(done.get() + n);
            tell(Progress { checking: false, game: game.clone(), name: name.into(), done: done.get(), total })
        };
        let result = run(&mut wire, &mut j, r, &mut failed, &progress);
        let units = sync::base(&j.shelf.units, &j.host, &j.steps, &failed, j.last.as_ref());
        // The sets after the mods, and not at all when the connection is gone.
        let mut agreed = None;
        let result = result.and_then(|_| {
            agreed = sync_sets(&mut wire, &sets::file(&dev.store(), &j.game), &j.game, &j.sets, r)?;
            Ok(())
        });
        let sets = agreed.unwrap_or(j.sets);
        let result = result.and_then(|_| {
            let Some(p) = &mut j.plugins else { return Ok(()) };
            match sync::staging(&j.shelf.mods) {
                Ok(stage) => p.run(&mut wire, approved, &stage, r, &mut placed, &progress),
                Err(e) => { r.errors.push(e); Ok(()) }
            }
        });
        let plugins = j.plugins.map_or(j.remembered, |p| p.remember());
        let saved = save(&j.shelf.file, &j.shelf.hashes)
            .and_then(|_| save(&j.file, &Last { host: host.key.clone(), here: j.shelf.id, there: j.there, units, sets, plugins }));
        result.map_err(gone)?;
        saved.map_err(|e| format!("Couldn't remember what was synced: {e}"))?;
    }
    out.launch = launch(&placed);
    Ok(out)
}

fn run(wire: &mut Wire, j: &mut Job, r: &mut Report, failed: &mut BTreeSet<String>, tell: &dyn Fn(&str, u64) -> bool) -> io::Result<()> {
    let game = || j.game.clone();
    let stage = match sync::staging(&j.shelf.mods) {
        Ok(s) => s,
        Err(e) => { r.errors.push(e); return Ok(()) }
    };
    for (key, step) in &j.steps {
        let (here, there) = (j.shelf.units.get(key), j.host.get(key));
        let Some(unit) = (if matches!(step, Step::Get | Step::DropThere) { there } else { here }) else { continue };
        let name = unit.name();
        let tick = |n| tell(&name, n);
        if !tick(0) { return Err(stopped()) }
        let result = match step {
            Step::Get => {
                wire.send(&Msg::Get { game: game(), key: key.clone() })?;
                match answer(wire)? {
                    Ok(_) => recv_files(wire, unit, &stage, &tick)?.and_then(|_| sync::put(&j.shelf.mods, here, unit, &stage, &mut j.shelf.hashes)),
                    e => e,
                }
            }
            Step::Send => {
                wire.send(&Msg::Put { game: game(), unit: unit.clone() })?;
                send_files(wire, unit, &tick)?;
                answer(wire)?
            }
            Step::DropHere => sync::delete(&j.shelf.mods, unit),
            Step::DropThere => {
                wire.send(&Msg::Drop { game: game(), key: key.clone() })?;
                answer(wire)?
            }
        };
        match result {
            Ok(note) => {
                failed.remove(key);
                r.notes.extend(note);
                match step { Step::Get => &mut r.got, Step::Send => &mut r.sent, Step::DropHere => &mut r.removed_here, Step::DropThere => &mut r.removed_there }.push(name);
            }
            Err(e) => r.errors.push(e),
        }
    }
    Ok(())
}

/// Makes the mod sets of a game the same on both. Returns what both have, unless it went wrong.
fn sync_sets(wire: &mut Wire, file: &Path, game: &str, base: &Sets, r: &mut Report) -> io::Result<Option<Sets>> {
    let mine = match sets::read(file) {
        Ok(mine) => mine,
        Err(e) => { r.errors.push(e); return Ok(None) }
    };
    wire.send(&Msg::Sets { game: game.into(), sets: mine.clone(), base: base.clone() })?;
    let both = match wire.recv(LARGE)? {
        Msg::SetsAre(both) => both,
        Msg::Err(e) => { r.errors.push(e); return Ok(None) }
        _ => return Err(bad("Unexpected answer")),
    };
    // One saved or deleted here while we waited stays that way, and goes over next time.
    match sets::update(file, |now| *now = sets::merge(now, &both, &mine)) {
        Ok(changed) => r.sets = changed,
        Err(e) => { r.errors.push(e); return Ok(None) }
    }
    Ok(Some(both))
}

/// What the other side made of a file or a deletion.
fn answer(wire: &mut Wire) -> io::Result<R<Option<String>>> {
    match wire.recv(SMALL)? {
        Msg::Ok => Ok(Ok(None)),
        Msg::Err(e) => Ok(Err(e)),
        _ => Err(bad("Unexpected answer")),
    }
}

/// Only Proton needs to be told about a library that a plugin brings.
fn launch(files: &[String]) -> Option<String> {
    cfg!(target_os = "linux").then(|| game::launch_options(files.iter().map(String::as_str))).flatten()
}

// ---------------------------------------------------------------- the host's side

/// Listens until it's dropped.
pub struct Host {
    pub port: u16,
    stop: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
}

impl Host {
    pub fn start(dev: Arc<dyn Device>, port: u16) -> R<Host> {
        let failed = |e| format!("Couldn't open port {port}: {e}. Is another Baffle running?");
        let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).map_err(failed)?;
        let port = listener.local_addr().map_err(failed)?.port();
        let finder = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port)).map_err(failed)?;
        let stop = Arc::new(AtomicBool::new(false));

        let (d, s) = (dev.clone(), stop.clone());
        let answers = thread::spawn(move || {
            let mut buf = [0; 64];
            while !s.load(Ordering::Relaxed) {
                match finder.recv_from(&mut buf) {
                    Ok((n, from)) if &buf[..n] == PROBE => {
                        let me = Found { name: d.name(), key: d.keys().public, addr: String::new() };
                        let _ = finder.send_to(&serde_json::to_vec(&me).unwrap_or_default(), from);
                    }
                    Ok(_) => {}
                    // Windows reports a client that has closed its port here.
                    Err(_) => thread::sleep(Duration::from_millis(100)),
                }
            }
        });
        let s = stop.clone();
        let accepts = thread::spawn(move || {
            let (asking, open) = (Arc::new(Mutex::new(())), Arc::new(AtomicUsize::new(0)));
            for stream in listener.incoming() {
                if s.load(Ordering::Relaxed) { break }
                let Ok(stream) = stream else { thread::sleep(Duration::from_millis(100)); continue };
                // Strangers can connect too, but not without end.
                if open.load(Ordering::Relaxed) >= 16 { continue }
                open.fetch_add(1, Ordering::Relaxed);
                let (dev, stop, asking, open) = (dev.clone(), s.clone(), asking.clone(), open.clone());
                thread::spawn(move || {
                    if let Err(e) = serve(&*dev, stream, &stop, &asking) {
                        eprintln!("Sync connection ended: {e}");
                    }
                    open.fetch_sub(1, Ordering::Relaxed);
                });
            }
        });
        Ok(Host { port, stop, threads: vec![answers, accepts] })
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Both threads are waiting for someone, so be someone.
        let me = (Ipv4Addr::LOCALHOST, self.port);
        let _ = TcpStream::connect(me);
        let _ = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).and_then(|s| s.send_to(b"", me));
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

fn serve(dev: &dyn Device, stream: TcpStream, stop: &AtomicBool, asking: &Mutex<()>) -> io::Result<()> {
    let (mut wire, key, hash) = Wire::new(stream, &dev.keys(), false)?;
    match wire.recv(SMALL)? {
        Msg::Pair { name, commit } => host_pair(&mut wire, dev, asking, key, &hash, &name, &commit),
        Msg::Open => {
            let Some(peer) = dev.client(&key) else {
                return wire.send(&Msg::Err(format!("{} doesn't know this device any more. Disconnect, then connect again.", dev.name())));
            };
            let mut served = Served::default();
            let result = serve_mods(&mut wire, dev, &peer, stop, &mut served);
            if !(served.got.is_empty() && served.sent.is_empty() && served.removed.is_empty()) || served.sets {
                served.launch = launch(&served.placed);
                dev.served(&peer.name, served);
            }
            match result {
                Err(e) if e.kind() == ErrorKind::UnexpectedEof => Ok(()), // that's how it ends
                r => r,
            }
        }
        _ => Err(bad("Unexpected message")),
    }
}

fn serve_mods(wire: &mut Wire, dev: &dyn Device, peer: &Peer, stop: &AtomicBool, served: &mut Served) -> io::Result<()> {
    let games = dev.games().into_iter().filter(|g| dev.folder(g).is_ok()).map(String::from).collect();
    wire.send(&Msg::Games(games))?;
    let mut shelves: BTreeMap<String, Shelf> = BTreeMap::new();
    let mut listed = plugins::Listed::new();
    let mut one = None;
    wire.patience(LISTING)?;
    let result = loop {
        let msg = match wire.recv(LARGE) { Ok(m) => m, Err(e) => break Err(e) };
        // Checked every time, so turning the host off or forgetting a device works at once.
        if stop.load(Ordering::Relaxed) || dev.client(&peer.key).is_none() {
            break wire.send(&Msg::Err(format!("{} stopped syncing", dev.name())));
        }
        if one.is_none() {
            one = dev.syncing().try_lock().ok();
            if one.is_none() {
                break wire.send(&Msg::Err("Busy with another sync. Try again in a moment.".into()));
            }
            wire.patience(WORKING)?;
        }
        let answered = match msg {
            Msg::Plugins { .. } | Msg::GetPlugin { .. } | Msg::PutPlugin { .. } | Msg::DropPlugin { .. } => {
                plugins::serve(wire, dev, msg, &mut listed, &shelves, served)
            }
            msg => serve_one(wire, dev, msg, &mut shelves, served),
        };
        if let Err(e) = answered { break Err(e) }
    };
    for s in shelves.values() {
        let _ = save(&s.file, &s.hashes);
    }
    result
}

const UNLISTED: &str = "It isn't in the list any more";

fn serve_one(wire: &mut Wire, dev: &dyn Device, msg: Msg, shelves: &mut BTreeMap<String, Shelf>, served: &mut Served) -> io::Result<()> {
    let result = match msg {
        Msg::List { game } => {
            let Some(id) = dev.games().into_iter().find(|g| *g == game) else { return wire.send(&Msg::Err("Unknown game".into())) };
            // Says it's still at it, so the client keeps waiting.
            let (out, last) = (RefCell::new(&mut *wire), Cell::new(Instant::now()));
            let shelf = shelf(dev, id, &|done, total| {
                if last.get().elapsed() < Duration::from_millis(300) { return true }
                last.set(Instant::now());
                out.borrow_mut().send(&Msg::Working { done, total }).is_ok()
            });
            match shelf {
                Ok(s) => {
                    let list = Msg::Units { folder: s.id.clone(), units: s.units.values().cloned().collect() };
                    shelves.insert(game, s);
                    return wire.send(&list);
                }
                Err(e) => Err(e),
            }
        }
        Msg::Get { game, key } => match shelves.get(&game).and_then(|s| s.units.get(&key)) {
            Some(unit) => {
                wire.send(&Msg::Ok)?;
                send_files(wire, unit, &|_| true)?;
                served.sent.push(unit.name());
                return Ok(());
            }
            None => Err(UNLISTED.into()),
        },
        Msg::Put { game, unit } => {
            // The files are on their way already, so without a place for them there's no going on.
            let s = shelves.get_mut(&game).ok_or_else(|| bad("Unexpected message"))?;
            unit.check().map_err(bad)?;
            match sync::staging(&s.mods) {
                Ok(stage) => recv_files(wire, &unit, &stage, &|_| true)?.and_then(|_| {
                    let old = s.units.get(&unit.rel.to_lowercase());
                    let note = sync::put(&s.mods, old, &unit, &stage, &mut s.hashes)?;
                    served.got.push(unit.name());
                    served.notes.extend(note);
                    Ok(())
                }),
                Err(e) => return Err(bad(e)),
            }
        }
        Msg::Drop { game, key } => match shelves.get(&game).and_then(|s| Some((s, s.units.get(&key)?))) {
            Some((s, unit)) => sync::delete(&s.mods, unit).map(|note| {
                served.removed.push(unit.name());
                served.notes.extend(note);
            }),
            None => Err(UNLISTED.into()),
        },
        Msg::Sets { game, sets: theirs, base } => {
            let Some(id) = dev.games().into_iter().find(|g| *g == game) else { return wire.send(&Msg::Err("Unknown game".into())) };
            let mut both = Sets::new();
            let merged = sets::update(&sets::file(&dev.store(), id), |mine| {
                *mine = sets::merge(&theirs, mine, &base);
                both = mine.clone();
            });
            match merged {
                Ok(changed) => {
                    served.sets |= changed;
                    return wire.send(&Msg::SetsAre(both));
                }
                Err(e) => Err(e),
            }
        }
        _ => return Err(bad("Unexpected message")),
    };
    wire.send(&result.map_or_else(Msg::Err, |_| Msg::Ok))
}

#[cfg(test)]
mod tests;
