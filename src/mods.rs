//! Everything that touches mod files. No Tauri in here, so it can be tested on its own.
//!
//! Enabled mods live in the game's `mods` folder. Disabled ones keep the same relative path in a
//! sibling `mods.disabled` folder, which the game never reads. Every change is a list of renames
//! that either all happen or are undone.

use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, UNIX_EPOCH};
use zip::ZipArchive;

mod detect;
pub mod doubles;
pub mod game;
pub mod import;
pub mod sync;

pub type R<T> = Result<T, String>;

const CATEGORIES: [&str; 5] = ["tracks", "bikes", "rider", "tyres", "misc"];
/// Where a package can go when nothing in it says what it is.
const PACKAGE_TARGETS: [&str; 8] = [
    "bikes", "tracks", "tyres", "rider/helmets", "rider/boots", "rider/protections", "rider/riders", "misc",
];
const DOCS: [&str; 10] = ["txt", "md", "url", "pdf", "nfo", "jpg", "jpeg", "png", "db", "html"];
const MAX_READ: u64 = 128 << 20;

/// Changes to mod files happen one at a time, also when a second Baffle is open.
pub fn busy() -> Busy {
    static BUSY: Mutex<()> = Mutex::new(());
    let here = BUSY.lock().unwrap_or_else(PoisonError::into_inner);
    // Without the file it still works, just not across two of them.
    let file = File::options().read(true).create(true).append(true).open(lock_file()).ok().filter(|f| f.lock().is_ok());
    Busy(file, here)
}
/// Closing the file unlocks it.
pub struct Busy(#[allow(dead_code)] Option<File>, #[allow(dead_code)] MutexGuard<'static, ()>);

fn lock_file() -> PathBuf {
    let user = std::env::var("USER").unwrap_or_default().replace(['/', '\\'], "_");
    std::env::temp_dir().join(format!("baffle-{user}.lock"))
}

#[derive(Serialize)]
pub struct Item {
    /// Path below the mods folder, always with forward slashes.
    pub rel: String,
    pub category: &'static str,
    /// File or folder name without .pkz / .pnt.
    pub name: String,
    /// For paints: the bike, helmet or rider it belongs to.
    pub target: Option<String>,
    pub enabled: bool,
    pub size: u64,
    /// Seconds since 1970.
    pub added: u64,
    #[serde(flatten)]
    pub meta: Meta,
    /// For mods in the game's own folder: their files, and what Steam's launch options have to say.
    pub path: Option<String>,
    pub launch: Option<String>,
}

#[derive(Serialize, Default)]
pub struct Meta {
    pub title: Option<String>,
    pub author: Option<String>,
    pub length: Option<String>,
    pub location: Option<String>,
    pub pic: Option<String>,
}

pub fn disabled_root(mods: &Path) -> PathBuf {
    let mut name = mods.file_name().unwrap_or(OsStr::new("mods")).to_os_string();
    name.push(".disabled");
    mods.with_file_name(name)
}

fn root(mods: &Path, enabled: bool) -> PathBuf {
    if enabled { mods.to_path_buf() } else { disabled_root(mods) }
}

/// `rel` comes from the web view, so it must stay below the mods folder.
pub fn locate(mods: &Path, rel: &str, enabled: bool) -> R<PathBuf> {
    let rel = Path::new(rel);
    let inside = rel.components().count() >= 2 && rel.components().all(|c| matches!(c, Component::Normal(_)));
    let mut path = root(mods, enabled);
    if inside {
        for part in rel.iter().map(OsStr::to_string_lossy) {
            let exact = path.join(&*part);
            // On Linux a name can hold bytes that aren't text, and the web view only knows it as "Monta\u{fffd}a".
            let garbled = part.contains(char::REPLACEMENT_CHARACTER) && exact.symlink_metadata().is_err();
            let mut same = if garbled { children(&path) } else { vec![] }.into_iter().filter(|p| file_name(p) == part);
            path = match (same.next(), same.next()) { (Some(only), None) => only, _ => exact };
        }
    }
    if !inside || path.symlink_metadata().is_err() {
        return Err(format!("{} is no longer there", rel.display()));
    }
    Ok(path)
}

/// The mods folder someone meant: they may have chosen the one it's in, or one of those inside it.
pub fn meant(dir: &Path) -> PathBuf {
    let named = |d: &Path| d.file_name().is_some_and(|n| n.eq_ignore_ascii_case("mods"));
    if let Some(up) = dir.parent().filter(|up| named(up) && dir.file_name().and_then(category).is_some()) {
        return up.to_path_buf();
    }
    let inside = resolve(dir, Path::new("mods"));
    let holds_mods = children(dir).iter().any(|p| p.file_name().and_then(category).is_some());
    if !named(dir) && !holds_mods && inside.is_dir() { inside } else { dir.to_path_buf() }
}

// ---------------------------------------------------------------- listing

pub fn list(mods: &Path) -> Vec<Item> {
    let mut out = vec![];
    for enabled in [true, false] {
        let base = root(mods, enabled);
        for cat in CATEGORIES {
            scan(&base, &resolve(&base, Path::new(cat)), cat, 0, enabled, &mut out);
        }
    }
    out
}

fn scan(base: &Path, dir: &Path, cat: &'static str, depth: usize, enabled: bool, out: &mut Vec<Item>) {
    // rider/helmets, misc/fonts and so on only group mods, they are never mods themselves.
    let groups = matches!(cat, "rider" | "misc");
    for path in children(dir) {
        if path.is_dir() {
            let is_mod = !(groups && depth == 0) && is_mod_dir(&path, cat);
            if is_mod {
                out.push(item(base, &path, cat, enabled));
                if cat != "tracks" {
                    paints(base, &path, enabled, out);
                }
            } else if depth < 5 {
                scan(base, &path, cat, depth + 1, enabled, out);
            }
        } else if has_ext(&path, "pnt") {
            out.push(item(base, &path, "paints", enabled));
        } else if has_ext(&path, "pkz") || (groups && depth == 1 && !is_doc(&path) && !import::is_parked(&path)) {
            out.push(item(base, &path, cat, enabled));
        }
    }
}

fn paints(base: &Path, dir: &Path, enabled: bool, out: &mut Vec<Item>) {
    for f in files_under(dir).iter().filter(|f| has_ext(f, "pnt")) {
        out.push(item(base, f, "paints", enabled));
    }
}

/// A folder is a mod when the game's own files sit directly in it, otherwise it only groups mods.
fn is_mod_dir(dir: &Path, cat: &str) -> bool {
    // One that another manager switched off, "Foo.pkz.disabled", says nothing about its folder.
    children(dir).iter().filter(|p| !p.is_dir() && !import::is_parked(p)).any(|p| match cat {
        "tracks" => has_ext(p, "map"),
        _ => !has_ext(p, "pkz") && !has_ext(p, "pnt") && !is_doc(p),
    })
}

fn is_doc(p: &Path) -> bool {
    DOCS.iter().any(|e| has_ext(p, e)) || p.file_name() == Some(OsStr::new("desktop.ini"))
}

fn item(base: &Path, path: &Path, category: &'static str, enabled: bool) -> Item {
    let rel = path.strip_prefix(base).unwrap_or(path);
    let parts: Vec<_> = rel.iter().map(|c| c.to_string_lossy().into_owned()).collect();
    let files = files_under(path);
    Item {
        category,
        name: if path.is_dir() { parts.last().cloned().unwrap_or_default() } else { stem(path) },
        target: (category == "paints" && parts.len() >= 3).then(|| parts[parts.len() - 3].clone()),
        enabled,
        size: files.iter().filter_map(|f| f.metadata().ok()).map(|m| m.len()).sum(),
        // Not the folder's own: switching a mod off and on makes a new folder.
        added: files.iter().map(|f| since(f)).min().unwrap_or_else(|| since(path)),
        path: None,
        launch: None,
        meta: if category == "paints" { Meta::default() } else { Source::open(path).map(|mut s| s.meta()).unwrap_or_default() },
        rel: parts.join("/"),
    }
}

/// When it got here, in seconds since 1970.
fn since(path: &Path) -> u64 {
    path.metadata().ok()
        .and_then(|m| m.created().or(m.modified()).ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs())
}

// ---------------------------------------------------------------- names and pictures

/// A mod's own files: a folder, or a .pkz that is a plain zip. Many .pkz files are encrypted, and
/// those have no `Source`.
enum Source {
    Dir(PathBuf),
    Zip(Box<ZipArchive<File>>),
}

impl Source {
    fn open(path: &Path) -> Option<Source> {
        if path.is_dir() {
            return Some(Source::Dir(path.to_path_buf()));
        }
        has_ext(path, "pkz").then(|| ZipArchive::new(File::open(path).ok()?).ok())?.map(|z| Source::Zip(Box::new(z)))
    }

    fn names(&self) -> Vec<String> {
        match self {
            Source::Dir(d) => children(d).iter().filter_map(|p| Some(p.file_name()?.to_str()?.to_owned())).collect(),
            Source::Zip(z) => z.file_names().filter_map(|n| Some(n.ok()?.into_owned())).collect(),
        }
    }

    fn read(&mut self, name: &str) -> Option<Vec<u8>> {
        // The game runs on Windows, so the case in an .ini often doesn't match the file.
        let name = self.names().into_iter().find(|n| n.eq_ignore_ascii_case(name))?;
        let mut buf = vec![];
        match self {
            Source::Dir(d) => File::open(d.join(name)).ok()?.take(MAX_READ).read_to_end(&mut buf),
            Source::Zip(z) => z.by_name(&name).ok()?.take(MAX_READ).read_to_end(&mut buf),
        }
        .ok()?;
        Some(buf)
    }

    /// The .ini with an [info] section, nearest the top. A track with several layouts has more
    /// further down.
    fn meta(&mut self) -> Meta {
        let mut inis: Vec<_> = self.names().into_iter().filter(|n| has_ext(Path::new(n), "ini")).collect();
        inis.sort_by_key(|n| (n.matches('/').count(), n.len()));
        for ini in inis.iter().take(8) {
            let Some(bytes) = self.read(ini) else { continue };
            let text = text(&bytes);
            let Some(title) = ini_get(&text, "info", "name") else { continue };
            let folder = ini.rfind('/').map_or("", |i| &ini[..=i]);
            return Meta {
                title: Some(title),
                author: ini_get(&text, "ui", "author"),
                length: ini_get(&text, "info", "length"),
                location: ini_get(&text, "ui", "location"),
                pic: ini_get(&text, "ui", "pic").map(|p| format!("{folder}{p}")),
            };
        }
        Meta::default()
    }
}

pub fn thumbnail(mods: &Path, rel: &str, enabled: bool) -> Option<Vec<u8>> {
    let mut src = Source::open(&locate(mods, rel, enabled).ok()?)?;
    let pic = src.meta().pic?;
    let format = image::ImageFormat::from_path(&pic).ok()?;
    let img = image::load_from_memory_with_format(&src.read(&pic)?, format).ok()?;
    let mut out = std::io::Cursor::new(vec![]);
    img.thumbnail(720, 720).to_rgb8().write_to(&mut out, image::ImageFormat::Jpeg).ok()?;
    Some(out.into_inner())
}

/// The text of an .ini. Older Windows programs save it one byte to a letter, in the code page of
/// that PC: Cyrillic (1251) or Western European (1252). The file doesn't say which.
pub fn text(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    if let Ok(utf8) = std::str::from_utf8(bytes) {
        return utf8.to_owned();
    }
    // From 0xC0 up are accented letters in one and the alphabet in the other. Accents hardly ever
    // come three in a row, Cyrillic words nearly always do.
    let cyrillic = bytes.windows(3).any(|w| w.iter().all(|b| *b >= 0xc0));
    bytes.iter().map(|&b| if cyrillic { windows_1251(b) } else { windows_1252(b) }).collect()
}

fn windows_1251(byte: u8) -> char {
    // 0x80 to 0xBF
    const SYMBOLS: &str = "ЂЃ‚ѓ„…†‡€‰Љ‹ЊЌЋЏђ‘’“”•–—\u{98}™љ›њќћџ\u{a0}ЎўЈ¤Ґ¦§Ё©Є«¬\u{ad}®Ї°±Ііґµ¶·ё№є»јЅѕї";
    match byte {
        0x00..0x80 => byte as char,
        0x80..0xc0 => SYMBOLS.chars().nth(usize::from(byte - 0x80)).unwrap_or(char::REPLACEMENT_CHARACTER),
        // А to я, in order.
        0xc0.. => char::from_u32(0x410 + u32::from(byte - 0xc0)).unwrap_or(char::REPLACEMENT_CHARACTER),
    }
}

/// Latin-1, except for the quotes, dashes and such that Windows put between 0x80 and 0x9F.
fn windows_1252(byte: u8) -> char {
    const SYMBOLS: &str = "€\u{81}‚ƒ„…†‡ˆ‰Š‹Œ\u{8d}Ž\u{8f}\u{90}‘’“”•–—˜™š›œ\u{9d}žŸ";
    match byte {
        0x80..0xa0 => SYMBOLS.chars().nth(usize::from(byte - 0x80)).unwrap_or(char::REPLACEMENT_CHARACTER),
        _ => byte as char,
    }
}

pub fn ini_get(text: &str, section: &str, key: &str) -> Option<String> {
    let mut here = false;
    for line in text.lines().map(str::trim) {
        if let Some(s) = line.strip_prefix('[') {
            here = s.trim_end_matches(']').trim().eq_ignore_ascii_case(section);
        } else if here && let Some((k, v)) = line.split_once('=') {
            let v = v.split(" ;").next().unwrap_or("").trim();
            if k.trim().eq_ignore_ascii_case(key) && !v.is_empty() {
                return Some(v.to_owned());
            }
        }
    }
    None
}

// ---------------------------------------------------------------- changing things

/// Renames every pair, or puts back what it did and returns the error.
fn commit(moves: &[(PathBuf, PathBuf)]) -> R<()> {
    for (i, (from, to)) in moves.iter().enumerate() {
        // rename() replaces an existing file without asking, so check first.
        let step = if to.symlink_metadata().is_ok() {
            Err(format!("{} already exists", to.display()))
        } else {
            fs::create_dir_all(to.parent().unwrap_or(to))
                .and_then(|_| shift(from, to))
                .map_err(|e| format!("Couldn't move {}: {e}", from.display()))
        };
        if let Err(e) = step {
            for (from, to) in moves[..i].iter().rev() {
                let _ = shift(to, from);
            }
            return Err(e);
        }
    }
    Ok(())
}

/// A rename, or a copy when `to` is on another drive: a mods folder can be a link to one.
fn shift(from: &Path, to: &Path) -> std::io::Result<()> {
    match fs::rename(from, to) {
        Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices && from.symlink_metadata()?.is_file() => {}
        done => return done,
    }
    let (mut old, mut new) = (File::open(from)?, File::create_new(to)?);
    let mut copy = || {
        let about = old.metadata()?;
        std::io::copy(&mut old, &mut new)?;
        // Syncing and the game's folder know a file by its time.
        new.set_modified(about.modified()?)?;
        new.sync_all()?;
        fs::set_permissions(to, about.permissions())?;
        fs::remove_file(from)
    };
    copy().inspect_err(|_| { let _ = fs::remove_file(to); })
}

pub fn set_enabled(mods: &Path, rel: &str, enable: bool) -> R<()> {
    let from = locate(mods, rel, !enable)?;
    let (from_root, to_root) = (root(mods, !enable), root(mods, enable));
    let moves: Vec<_> = files_under(&from)
        .into_iter()
        .map(|f| {
            let to = resolve(&to_root, f.strip_prefix(&from_root).unwrap_or(&f));
            (f, to)
        })
        .collect();
    commit(&moves)?;
    remove_empty(&from);
    if enable {
        remove_empty(&from_root);
    }
    Ok(())
}

/// Switches many mods, and goes on when one can't. Returns what went wrong.
pub fn set_all<'a>(mods: &Path, rels: impl Iterator<Item = &'a str>, enable: bool) -> Vec<String> {
    // A bike takes the paints in its folder along, so they may be there already.
    let there = |rel| locate(mods, rel, !enable).is_err() && locate(mods, rel, enable).is_ok();
    rels.filter(|rel| !there(rel)).filter_map(|rel| set_enabled(mods, rel, enable).err()).collect()
}

/// What went to the trash since the start, by where it was.
static TRASHED: Mutex<BTreeMap<PathBuf, wastebin::Item>> = Mutex::new(BTreeMap::new());

fn trashed() -> MutexGuard<'static, BTreeMap<PathBuf, wastebin::Item>> {
    TRASHED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Sends `path` to the trash. Returns whether `bring_back` can get it out again.
fn discard(path: &Path) -> Result<bool, trash::Error> {
    let item = wastebin::put(path)?;
    let known = item.is_some();
    let mut trashed = trashed();
    trashed.remove(path);
    trashed.extend(item.map(|item| (path.to_path_buf(), item)));
    Ok(known)
}

/// Puts what `discard` sent away back where it was. None if it doesn't know about it.
fn bring_back(path: &Path) -> Option<R<()>> {
    let item = trashed().remove(path)?;
    let put = || {
        fs::create_dir_all(path.parent().unwrap_or(path)).map_err(|e| e.to_string())?;
        wastebin::take(item).map_err(|e| format!("Couldn't bring it back: {e}"))
    };
    Some(put())
}

/// Returns whether `restore` can bring it back.
pub fn remove(mods: &Path, rel: &str, enabled: bool) -> R<bool> {
    let path = locate(mods, rel, enabled)?;
    discard(&path).map_err(|e| format!("Couldn't move it to the trash: {e}"))
}

/// Brings back what `remove` put in the trash.
pub fn restore(mods: &Path, rel: &str, enabled: bool) -> R<()> {
    let path = root(mods, enabled).join(rel);
    if path.symlink_metadata().is_ok() {
        return Err(format!("There's a new {rel} now, so the old one stays in the trash"));
    }
    bring_back(&path).unwrap_or_else(|| Err(format!("{rel} is no longer in the trash")))
}

/// The system's trash.
#[cfg(not(test))]
mod wastebin {
    use std::collections::BTreeSet;
    use std::path::Path;

    pub type Item = trash::TrashItem;

    /// Returns what it is in the trash now, when that can be told.
    pub fn put(path: &Path) -> Result<Option<Item>, trash::Error> {
        let listed = || trash::os_limited::list().ok();
        let before: Option<BTreeSet<_>> = listed().map(|l| l.into_iter().map(|i| i.id).collect());
        trash::delete(path)?;
        // Not by its name or time: systems disagree on those.
        let mut new: Vec<_> = before.zip(listed()).map(|(b, l)| l.into_iter().filter(|i| !b.contains(&i.id)).collect()).unwrap_or_default();
        Ok((new.len() == 1).then(|| new.remove(0)))
    }

    pub fn take(item: Item) -> Result<(), trash::Error> {
        trash::os_limited::restore_all([item])
    }
}

/// Tests leave your trash alone. What they remove is gone, unless they set a folder to keep it in.
#[cfg(test)]
mod wastebin {
    use std::cell::RefCell;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU32, Ordering};

    thread_local!(pub static CAN: RefCell<Option<PathBuf>> = const { RefCell::new(None) });
    /// Where it is now, and where it was.
    pub type Item = (PathBuf, PathBuf);

    pub fn put(path: &Path) -> Result<Option<Item>, trash::Error> {
        static N: AtomicU32 = AtomicU32::new(0);
        let Some(can) = CAN.with_borrow(Clone::clone) else {
            let _ = fs::remove_dir_all(path).or_else(|_| fs::remove_file(path));
            return Ok(None);
        };
        let to = can.join(N.fetch_add(1, Ordering::Relaxed).to_string());
        fs::rename(path, &to).unwrap();
        Ok(Some((to, path.to_path_buf())))
    }

    pub fn take((from, to): Item) -> Result<(), std::io::Error> {
        fs::rename(from, to)
    }
}

// ---------------------------------------------------------------- installing

#[derive(Serialize, Default, Debug)]
pub struct Outcome {
    /// Files now in place, as paths below the mods folder, and "game:" with the name of a mod in
    /// the game's own folder.
    pub installed: Vec<String>,
    /// Already there. Nothing was changed; install again with `replace`.
    pub conflicts: Vec<String>,
    /// Those of the conflicts that are a track of the same name in another folder. It may be a
    /// different track: install again with `replace`, or `keep_both` to leave it be.
    pub twins: Vec<String>,
    /// The files don't say where they go. Nothing was changed; install again with an answer.
    pub ask: Option<Ask>,
    pub note: Option<String>,
    /// What Steam's launch options have to say for this to work.
    pub launch: Option<String>,
}

#[derive(Serialize, Debug)]
pub struct Ask {
    /// "paint", "package", "place", "variant", or "game" when the game's own folder isn't known.
    pub kind: &'static str,
    pub files: Vec<String>,
    pub options: Vec<String>,
    /// The rest can be installed without these.
    pub skip: bool,
}

#[derive(serde::Deserialize, Default)]
#[serde(default)]
pub struct Answers {
    pub paint: Option<String>,
    pub package: Option<String>,
    pub place: Option<String>,
    pub variants: Vec<String>,
    pub replace: bool,
    pub keep_both: bool,
}

/// What was unpacked for a question, so the answer doesn't have to unpack it again.
struct Unpacked {
    src: PathBuf,
    stamp: (u64, u64),
    stage: TempDir,
    /// Archives inside it that wouldn't open, and why.
    failed: BTreeMap<PathBuf, String>,
}
static UNPACKED: Mutex<Option<Unpacked>> = Mutex::new(None);

fn unpacked() -> MutexGuard<'static, Option<Unpacked>> {
    UNPACKED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The question was cancelled, so what was unpacked for it can go.
pub fn forget_unpacked() {
    *unpacked() = None;
}

/// Unpacks `src` next to the mods folder, so moving into place is a rename and never half a copy.
fn unpack(home: &Path, src: &Path, name: &str) -> R<Unpacked> {
    let stamp = sync::stamp(src).unwrap_or_default();
    let mut last = unpacked().take();
    if let Some(u) = last.take_if(|u| !src.is_dir() && u.src == src && u.stamp == stamp && u.stage.0.parent() == Some(home)) {
        return Ok(u);
    }
    drop(last);
    sweep(home, STAGING);
    let stage = TempDir(home.join(format!("{STAGING}{}", std::process::id())));
    let _ = fs::remove_dir_all(&stage.0);
    let new = stage.0.join("new");
    fs::create_dir_all(&new).map_err(|e| format!("Can't write to {}: {e}", home.display()))?;
    if src.is_dir() {
        copy_tree(src, &new).map_err(|e| format!("Couldn't copy {name}: {e}"))?;
    } else if detect::any_ext(src, &detect::ARCHIVES) {
        extract(src, &new).map_err(|e| format!("Couldn't unpack {}: {e}", file_name(src)))?;
    } else {
        fs::copy(src, new.join(src.file_name().unwrap_or_default())).map_err(|e| format!("Couldn't copy {name}: {e}"))?;
    }
    fix_names(&new);

    // A pack of archives. Three deep is enough for real ones, and ends for a hostile one.
    let mut failed = BTreeMap::new();
    for _ in 0..3 {
        let inner: Vec<_> = detect::nested(&new, name).into_iter().filter(|a| !failed.contains_key(a)).collect();
        if inner.is_empty() { break }
        for a in inner {
            let to = (1..).map(|n| a.with_file_name(if n > 1 { format!("{} ({n})", stem(&a)) } else { stem(&a) })).find(|p| !p.exists()).unwrap();
            match fs::create_dir(&to).map_err(|e| e.to_string()).and_then(|_| extract(&a, &to)) {
                Ok(()) => { let _ = fs::remove_file(&a); fix_names(&to); }
                Err(e) => {
                    let _ = fs::remove_dir_all(&to);
                    failed.insert(a, e);
                }
            }
        }
    }
    Ok(Unpacked { src: src.to_path_buf(), stamp, stage, failed })
}
const STAGING: &str = ".baffle-staging-";

/// Removes what a Baffle that was killed halfway left. A newer one may be in use by another copy.
fn sweep(home: &Path, prefix: &str) {
    for old in children(home).iter().filter(|p| file_name(p).starts_with(prefix)) {
        let age = old.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        if age.is_some_and(|a| a > Duration::from_secs(24 * 3600)) { let _ = fs::remove_dir_all(old); }
    }
}

/// Old zip programs save accents as one byte, and on Linux those end up in the file names. The game
/// can't open such files, so they get the names that were meant.
fn fix_names(dir: &Path) {
    #[cfg(unix)]
    for path in children(dir) {
        use std::os::unix::ffi::OsStrExt;
        // Links aren't followed: a hostile archive could point one at your own files.
        if path.symlink_metadata().is_ok_and(|m| m.is_dir()) { fix_names(&path) }
        let Some(name) = path.file_name().filter(|n| n.to_str().is_none()) else { continue };
        let to = path.with_file_name(dos_text(name.as_bytes()));
        if to.symlink_metadata().is_err() { let _ = fs::rename(&path, to); }
    }
    #[cfg(not(unix))]
    let _ = dir;
}

/// Zip programs used the DOS code page, others the Windows one. Their accented letters hardly
/// overlap: what is a letter in DOS is mostly punctuation in Windows.
#[cfg(unix)]
fn dos_text(bytes: &[u8]) -> String {
    const DOS: &str = "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜø£Ø×ƒáíóúñÑ"; // code page 850 from 0x80
    bytes.iter().map(|b| DOS.chars().nth(b.wrapping_sub(0x80) as usize).unwrap_or(*b as char)).collect()
}

/// bsdtar refuses absolute paths and `..` by default, so a hostile archive stays in there.
fn extract(archive: &Path, to: &Path) -> R<()> {
    bsdtar(&["-xf".as_ref(), archive.as_os_str(), "-C".as_ref(), to.as_os_str()]).map(|_| ())
}

/// `stock` is the folder the game is installed in, if it is.
pub fn install(mods: &Path, stock: Option<&Path>, src: &Path, answers: &Answers) -> R<Outcome> {
    let name = if src.is_dir() { file_name(src) } else { stem(src) };
    let home = mods.parent().ok_or("The mods folder can't be a drive root")?;
    let up = unpack(home, src, &name)?;
    let root = up.stage.0.join("new");
    let mut plan = detect::plan(&root, &name, answers, stock, || paint_targets(mods, stock))
        .map_err(|e| up.failed.iter().next().map_or(e, |(a, why)| format!("Couldn't unpack {}: {why}", file_name(a))))?;
    // Keeps it unpacked for the answer.
    let later = |up: Unpacked, out: Outcome| { *unpacked() = Some(up); Ok(out) };
    if plan.ask.is_some() {
        return later(up, Outcome { ask: plan.ask, ..Default::default() });
    }
    if !plan.game.is_empty() && stock.is_none() {
        let files = plan.game.iter().map(|(f, _)| file_name(f)).collect();
        return later(up, Outcome { ask: Some(Ask { kind: "game", files, options: vec![], skip: false }), ..Default::default() });
    }
    let twins = if answers.keep_both { vec![] } else { twin_tracks(mods, &plan) };

    // Replacing puts the new one where the old one was, so it stays sorted the way you had it.
    if answers.replace {
        for twin in &twins {
            plan.move_track(&twin.new, &twin.new_home());
        }
    }
    for (_, to) in &mut plan.files {
        *to = resolve(mods, to).strip_prefix(mods).map(Path::to_path_buf).unwrap_or(to.clone());
    }

    // What the new files would land on, in either folder.
    // By lowercase path on Windows, where Foo.ini and foo.ini are one file.
    let mut old = BTreeMap::new();
    let key = |p: &Path| if cfg!(windows) { p.to_string_lossy().to_lowercase() } else { p.to_string_lossy().into_owned() };
    let mut conflicts = BTreeSet::new();
    let bikes = whole_bikes(&plan.files);
    let mut emptied = vec![];
    // Every copy of a twin goes, also one that isn't where the new one will be.
    for old_track in twins.iter().flat_map(|t| &t.old) {
        conflicts.insert(slashes(&old_track.rel));
        old.extend(files_under(&old_track.path).into_iter().map(|f| (key(&f), f)));
        emptied.push(old_track.path.clone());
    }
    for enabled in [true, false] {
        let base = self::root(mods, enabled);
        // The same mod can come as Foo.pkz and as a folder Foo, and a new version of a bike must not
        // keep files of the old one. Its paints are mods of their own, so those stay.
        let folders = plan.files.iter().filter(|(_, to)| has_ext(to, "pkz")).map(|(_, to)| to.with_extension("")).chain(bikes.iter().cloned());
        for d in folders {
            let dir = resolve(&base, &d);
            let there = match d.iter().next().and_then(category) {
                Some("tracks") if is_mod_dir(&dir, "tracks") => files_under(&dir),
                Some("bikes") if is_whole_bike(&children(&dir)) => files_under(&dir).into_iter().filter(|f| !is_paint(f, &dir)).collect(),
                _ => continue,
            };
            conflicts.insert(slashes(dir.strip_prefix(&base).unwrap_or(&d)));
            old.extend(there.into_iter().map(|f| (key(&f), f)));
            emptied.push(dir);
        }
        for d in plan.tracks.iter().chain(&bikes) {
            let there = resolve(&base, &d.with_file_name(format!("{}.pkz", file_name(d))));
            if there.is_file() {
                conflicts.insert(slashes(there.strip_prefix(&base).unwrap_or(d)));
                old.insert(key(&there), there);
            }
        }
        for t in &plan.tracks {
            let dir = resolve(&base, t);
            // "tracks/supercross" can also be a folder with other tracks in it. Those stay.
            let there = if is_mod_dir(&dir, "tracks") { files_under(&dir) } else { vec![] };
            if !there.is_empty() {
                conflicts.insert(slashes(t));
                old.extend(there.into_iter().map(|f| (key(&f), f)));
            }
        }
        for (_, to) in &plan.files {
            let there = resolve(&base, to);
            if there.is_file() {
                conflicts.insert(plan.tracks.iter().find(|t| to.starts_with(t)).map_or_else(|| unit(to), |t| slashes(t)));
                old.entry(key(&there)).or_insert(there);
            }
        }
    }
    let game = stock.filter(|_| !plan.game.is_empty()).map(|s| (s, game::name_of(plan.game.iter().map(|(_, to)| to.as_path()), detect::clean(&name))));
    if let Some((stock, name)) = &game {
        conflicts.extend(game::conflicts(stock, name, &plan.game));
    }
    if !conflicts.is_empty() && !answers.replace {
        let twins = twins.iter().flat_map(|t| &t.old).map(|t| slashes(&t.rel)).collect();
        return later(up, Outcome { conflicts: conflicts.into_iter().collect(), twins, ..Default::default() });
    }

    let old = old.into_values().collect();
    let label = format!("Replaced by {name}");
    let new: Vec<_> = plan.files.iter().map(|(from, to)| (from.clone(), mods.join(to))).collect();
    let mut installed: Vec<_> = plan.files.iter().map(|(_, to)| slashes(to)).collect();
    let mut notes = vec![];
    let mut launch = None;
    if let Some((stock, name)) = game {
        // Both folders in one go, so a mod is never half there.
        let (bin, mut moves) = clear(mods, old, &label)?;
        moves.extend(new);
        let change = game::install(stock, &name, &plan.game, &label)?;
        if !change.originals.is_empty() {
            notes.push(format!("It replaces {} of the game's own files. Switch it off to get them back.", change.originals.len()));
        }
        notes.extend(change.done(stock, moves, vec![bin])?);
        installed.push(format!("{}{name}", game::PREFIX));
        if cfg!(target_os = "linux") {
            let files: Vec<_> = plan.game.iter().map(|(_, to)| slashes(to)).collect();
            launch = game::launch_options(files.iter().map(String::as_str));
        }
    } else {
        notes.extend(swap(mods, old, new, &label)?);
    }
    emptied.iter().for_each(|d| remove_empty(d));
    remove_empty(&disabled_root(mods));
    notes.extend(up.failed.iter().map(|(a, why)| format!("Couldn't unpack {}: {why}", file_name(a))));
    let left: Vec<_> = plan.left.iter().filter(|f| !up.failed.contains_key(*f)).map(|f| file_name(f)).collect();
    if let [first, rest @ ..] = &left[..] {
        notes.push(format!("Left out {first}{}, which the game doesn't use", if rest.is_empty() { String::new() } else { format!(" and {} more", rest.len()) }));
    }
    Ok(Outcome { installed, note: (!notes.is_empty()).then(|| notes.join("\n")), launch, ..Default::default() })
}

/// A track that is installed already, in another folder than the new one would go to.
struct Twin {
    /// Where the new one would go, below the mods folder: a folder, or a .pkz.
    new: PathBuf,
    old: Vec<Installed>,
}
struct Installed {
    rel: PathBuf,
    path: PathBuf,
}

impl Twin {
    /// Beside the old one, which can be a folder where the new one is a .pkz, or the other way.
    fn new_home(&self) -> PathBuf {
        self.old[0].rel.with_file_name(self.new.file_name().unwrap_or_default())
    }
}

/// The tracks in the plan that you have in another folder. Without one of that name where it would
/// go, installing would add it a second time.
fn twin_tracks(mods: &Path, plan: &detect::Plan) -> Vec<Twin> {
    let track = |p: &Path| p.iter().next().and_then(category) == Some("tracks");
    let packed = plan.files.iter().map(|(_, to)| to).filter(|to| track(to) && has_ext(to, "pkz"));
    let new: Vec<_> = plan.tracks.iter().filter(|t| track(t)).chain(packed).collect();
    if new.is_empty() {
        return vec![];
    }
    let mut have = vec![];
    for enabled in [true, false] {
        let base = root(mods, enabled);
        for path in tracks_in(&resolve(&base, Path::new("tracks")), 0) {
            let rel = path.strip_prefix(&base).unwrap_or(&path).to_path_buf();
            have.push(Installed { rel, path });
        }
    }
    let name = |p: &Path| if has_ext(p, "pkz") { stem(p).to_lowercase() } else { file_name(p).to_lowercase() };
    let folder = |p: &Path| p.parent().map(|d| slashes(d).to_lowercase());
    new.into_iter().filter_map(|new| {
        let (same, other): (Vec<_>, Vec<_>) = have.iter().filter(|h| name(&h.rel) == name(new)).partition(|h| folder(&h.rel) == folder(new));
        // With one in the same place, that one is being replaced, and the others are left alone.
        if !same.is_empty() || other.is_empty() {
            return None;
        }
        let old = other.into_iter().map(|h| Installed { rel: h.rel.clone(), path: h.path.clone() }).collect();
        Some(Twin { new: new.clone(), old })
    }).collect()
}

/// Every track below `dir`, however they're sorted into folders.
fn tracks_in(dir: &Path, depth: usize) -> Vec<PathBuf> {
    children(dir).into_iter().flat_map(|p| {
        if p.is_dir() && !is_mod_dir(&p, "tracks") {
            if depth < 5 { tracks_in(&p, depth + 1) } else { vec![] }
        } else if p.is_dir() || has_ext(&p, "pkz") {
            vec![p]
        } else {
            vec![]
        }
    }).collect()
}

/// Folders in the plan with a complete bike in them. A package can also hold a few files to put over
/// a bike you have, like another engine.
fn whole_bikes(files: &[(PathBuf, PathBuf)]) -> BTreeSet<PathBuf> {
    let mut dirs: BTreeMap<&Path, Vec<PathBuf>> = BTreeMap::new();
    for (_, to) in files.iter().filter(|(_, to)| to.iter().next().and_then(category) == Some("bikes")) {
        dirs.entry(to.parent().unwrap_or(to)).or_default().push(to.clone());
    }
    dirs.into_iter().filter(|(_, own)| is_whole_bike(own)).map(|(d, _)| d.to_path_buf()).collect()
}
/// Its model, how it's put together, and an engine.
fn is_whole_bike(own: &[PathBuf]) -> bool {
    ["edf", "hrc", "engn"].iter().all(|e| own.iter().any(|f| has_ext(f, e)))
}
fn is_paint(file: &Path, bike: &Path) -> bool {
    has_ext(file, "pnt") || file.strip_prefix(bike).is_ok_and(|r| r.iter().next().is_some_and(|d| d.eq_ignore_ascii_case("paints")))
}

/// A new folder in `home` for what gets replaced, on its way to the trash.
fn bin(home: &Path, label: &str) -> PathBuf {
    (1..)
        .map(|n| home.join(format!("{label}{}", if n > 1 { format!(" ({n})") } else { String::new() })))
        .find(|p| !p.exists())
        .unwrap()
}

type Moves = Vec<(PathBuf, PathBuf)>;

/// The moves that take the `old` files away, and where to.
fn clear(mods: &Path, old: BTreeSet<PathBuf>, label: &str) -> R<(PathBuf, Moves)> {
    let home = mods.parent().ok_or("The mods folder can't be a drive root")?;
    let bin = bin(home, label);
    let moves = old.into_iter().map(|f| { let to = bin.join(f.strip_prefix(home).unwrap_or(&f)); (f, to) }).collect();
    Ok((bin, moves))
}

/// Does all of the moves or none, and sends the bins to the trash. Returns a note when they had to
/// stay out of it.
fn finish(moves: &[(PathBuf, PathBuf)], bins: Vec<PathBuf>) -> R<Option<String>> {
    if let Err(e) = commit(moves) {
        bins.iter().for_each(|b| remove_empty(b));
        return Err(e);
    }
    let kept: Vec<_> = bins.iter().filter(|b| b.exists() && wastebin::put(b).is_err()).map(|b| b.display().to_string()).collect();
    Ok((!kept.is_empty()).then(|| format!("The old version is in {}", kept.join(" and "))))
}

/// Puts the `new` files in place of the `old` ones. Those go to the trash together, in a folder
/// called `label`. Returns a note when they had to stay out of it.
fn swap(mods: &Path, old: BTreeSet<PathBuf>, new: Vec<(PathBuf, PathBuf)>, label: &str) -> R<Option<String>> {
    let (bin, mut moves) = clear(mods, old, label)?;
    moves.extend(new);
    let note = finish(&moves, vec![bin])?;
    remove_empty(&disabled_root(mods));
    Ok(note)
}

fn category(name: &OsStr) -> Option<&'static str> {
    CATEGORIES.into_iter().find(|c| name.eq_ignore_ascii_case(c))
}

/// Every place a paint can go: installed mods, the game's own bikes and gear, and paint folders
/// that already exist.
fn paint_targets(mods: &Path, stock: Option<&Path>) -> Vec<String> {
    let mut out = BTreeSet::new();
    let mut add = |owner: &str| {
        out.insert(format!("{owner}/paints"));
        for (gear, more) in [("rider/riders/", "gloves"), ("rider/helmets/", "goggles")] {
            if owner.starts_with(gear) { out.insert(format!("{owner}/{more}")); }
        }
    };
    for i in list(mods) {
        match i.category {
            "bikes" => add(&format!("bikes/{}", i.name)),
            "rider" if !i.rel.starts_with("rider/animations") => {
                add(&i.rel.rsplit_once('/').map_or(i.name.clone(), |(dir, _)| format!("{dir}/{}", i.name)))
            }
            "paints" => add(i.rel.rsplitn(3, '/').nth(2).unwrap_or("bikes")),
            _ => {}
        }
    }
    for (pkz, depth) in [("bikes.pkz", 2), ("rider.pkz", 3)] {
        let Some(src) = stock.and_then(|s| Source::open(&s.join(pkz))) else { continue };
        for n in src.names() {
            let parts: Vec<_> = n.split('/').collect();
            if parts.len() > depth && !parts[depth - 1].is_empty() && parts[1] != "animations" {
                add(&parts[..depth].join("/"));
            }
        }
    }
    out.into_iter().collect()
}

#[derive(Serialize)]
pub struct Candidate { pub path: PathBuf, pub name: String, pub size: u64, pub added: u64 }

/// Whether it's a file to install: a package, a paint, a plugin, or an archive with those in it.
fn is_download(p: &Path) -> bool {
    /// What was in an archive the last time, by path, size and time. Reading a long list of big
    /// ones takes a while.
    static SEEN: Mutex<BTreeMap<(PathBuf, (u64, u64)), bool>> = Mutex::new(BTreeMap::new());
    if !detect::any_ext(p, &detect::ARCHIVES) {
        return detect::any_ext(p, &["pkz", "pnt", "dlo", "dli"]);
    }
    let Ok(stamp) = sync::stamp(p) else { return false };
    let key = (p.to_path_buf(), stamp);
    let seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner).get(&key).copied();
    seen.unwrap_or_else(|| {
        let ok = bsdtar(&["-tf".as_ref(), p.as_os_str()]).is_ok_and(|names| detect::looks_like_mod(&names));
        SEEN.lock().unwrap_or_else(PoisonError::into_inner).insert(key, ok);
        ok
    })
}

/// Archives in these folders (and one folder down) that hold files for these games, newest first.
pub fn candidates(folders: &[PathBuf]) -> Vec<Candidate> {
    let mut paths = BTreeSet::new();
    for folder in folders {
        let tops = children(folder);
        paths.extend(tops.iter().filter(|p| p.is_dir() && !p.is_symlink()).flat_map(|d| children(d)));
        paths.extend(tops);
    }
    let mut out: Vec<_> = paths.into_iter()
        .filter_map(|p| {
            let m = p.metadata().ok().filter(|m| m.is_file() && is_download(&p))?;
            let added = m.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_secs();
            Some(Candidate { name: file_name(&p), size: m.len(), added, path: p })
        })
        .collect();
    out.sort_by_key(|c| std::cmp::Reverse(c.added));
    out
}

// ---------------------------------------------------------------- files

fn children(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<_> = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    v.sort();
    v
}

/// Every file at or below `path`. Links count as files and aren't followed.
fn files_under(path: &Path) -> Vec<PathBuf> {
    match path.symlink_metadata() {
        Ok(m) if m.is_dir() => children(path).iter().flat_map(|p| files_under(p)).collect(),
        Ok(_) => vec![path.to_path_buf()],
        Err(_) => vec![],
    }
}

/// Removes empty folders at and below `path`. remove_dir never deletes a folder with files in it.
fn remove_empty(path: &Path) {
    if path.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        children(path).iter().for_each(|p| remove_empty(p));
        let _ = fs::remove_dir(path);
    }
}

/// Joins `rel` onto `base`, reusing folders that differ only in case. The game sees Windows paths,
/// where "Paints" and "paints" are the same folder.
fn resolve(base: &Path, rel: &Path) -> PathBuf {
    let mut at = base.to_path_buf();
    for part in rel {
        let exact = at.join(part);
        at = if exact.symlink_metadata().is_ok() { exact } else {
            children(&at).into_iter().find(|p| p.file_name().is_some_and(|n| n.eq_ignore_ascii_case(part))).unwrap_or(exact)
        };
    }
    at
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    for f in files_under(from).iter().filter(|f| f.symlink_metadata().is_ok_and(|m| m.is_file())) {
        let dest = to.join(f.strip_prefix(from).unwrap());
        fs::create_dir_all(dest.parent().unwrap())?;
        fs::copy(f, dest)?;
    }
    Ok(())
}

fn slashes(rel: &Path) -> String {
    rel.iter().map(|c| c.to_string_lossy()).collect::<Vec<_>>().join("/")
}

/// The mod a file belongs to: "tyres/Foo", "bikes/Foo.pkz", "rider/helmets/Foo", or a paint.
fn unit(rel: &Path) -> String {
    let parts: Vec<_> = rel.iter().map(|c| c.to_string_lossy()).collect();
    let depth = if has_ext(rel, "pnt") || has_ext(rel, "pkz") { parts.len() }
        else if matches!(parts[0].as_ref(), "rider" | "misc") { 3 } else { 2 };
    parts[..depth.min(parts.len())].join("/")
}

/// A program of the system's own. An AppImage points LD_LIBRARY_PATH, PYTHONHOME and more into
/// itself, which breaks other programs: Steam started that way passes it on to Proton.
pub fn system_command(exe: &Path) -> Command {
    let mut cmd = Command::new(exe);
    if let Some(appdir) = std::env::var("APPDIR").ok().filter(|_| cfg!(target_os = "linux")) {
        for (key, value) in std::env::vars_os() {
            let Some(value) = value.to_str().filter(|v| v.contains(&appdir)) else { continue };
            match outside(value, &appdir) {
                Some(rest) => cmd.env(key, rest),
                None => cmd.env_remove(key),
            };
        }
        for key in ["APPDIR", "APPIMAGE", "ARGV0", "OWD", "GTK_THEME"] {
            cmd.env_remove(key);
        }
        cmd.current_dir("/"); // not inside the image, which goes away when we quit
    }
    cmd.env_remove("__NV_DISABLE_EXPLICIT_SYNC"); // ours, see main()
    cmd
}

/// The parts of a `:` separated list that aren't in `dir`.
fn outside(list: &str, dir: &str) -> Option<String> {
    let rest: Vec<_> = list.split(':').filter(|p| !p.is_empty() && !p.starts_with(dir)).collect();
    (!rest.is_empty()).then(|| rest.join(":"))
}

/// Reads zip, rar and 7z. Plain GNU tar can't. Windows ships bsdtar as System32\tar.exe.
fn bsdtar(args: &[&OsStr]) -> R<String> {
    let exe = if cfg!(windows) {
        PathBuf::from(std::env::var_os("SystemRoot").unwrap_or("C:\\Windows".into())).join(r"System32\tar.exe")
    } else {
        PathBuf::from("bsdtar")
    };
    let mut cmd = system_command(&exe);
    // A passphrase that is always wrong stops it from asking for one on the terminal.
    cmd.args(["--passphrase", "-"]).args(args).stdin(Stdio::null());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0000); // no console window
    let out = cmd.output().map_err(|e| format!("can't run {} ({e})", exe.display()))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let line = err.lines().next().unwrap_or("unknown error"); // "bsdtar: Error opening archive: the reason"
        return Err(line.split_once(": ").map_or(line, |(_, l)| l).trim_start_matches("Error opening archive: ").to_owned());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn has_ext(p: &Path, ext: &str) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext))
}
fn stem(p: &Path) -> String {
    p.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}
fn file_name(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

struct TempDir(PathBuf);
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests;
