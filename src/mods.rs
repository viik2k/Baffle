//! Everything that touches mod files. No Tauri in here, so it can be tested on its own.
//!
//! Enabled mods live in the game's `mods` folder. Disabled ones keep the same relative path in a
//! sibling `mods.disabled` folder, which the game never reads. Every change is a list of renames
//! that either all happen or are undone.

use serde::Serialize;
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::UNIX_EPOCH;
use zip::ZipArchive;

pub mod sync;

pub type R<T> = Result<T, String>;

const CATEGORIES: [&str; 5] = ["tracks", "bikes", "rider", "tyres", "misc"];
/// Where a package can go when nothing in it says what it is.
const PACKAGE_TARGETS: [&str; 8] = [
    "bikes", "tracks", "tyres", "rider/helmets", "rider/boots", "rider/protections", "rider/riders", "misc",
];
const DOCS: [&str; 10] = ["txt", "md", "url", "pdf", "nfo", "jpg", "jpeg", "png", "db", "html"];
const MAX_READ: u64 = 128 << 20;

/// Changes to mod files happen one at a time.
pub fn busy() -> MutexGuard<'static, ()> {
    static BUSY: Mutex<()> = Mutex::new(());
    BUSY.lock().unwrap_or_else(PoisonError::into_inner)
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
    let path = root(mods, enabled).join(rel);
    if !inside || path.symlink_metadata().is_err() {
        return Err(format!("{} is no longer there", rel.display()));
    }
    Ok(path)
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
        } else if has_ext(&path, "pkz") || (groups && depth == 1 && !is_doc(&path)) {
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
    children(dir).iter().filter(|p| !p.is_dir()).any(|p| match cat {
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
    let info = path.metadata().ok();
    Item {
        category,
        name: if path.is_dir() { parts.last().cloned().unwrap_or_default() } else { stem(path) },
        target: (category == "paints" && parts.len() >= 3).then(|| parts[parts.len() - 3].clone()),
        enabled,
        size: files_under(path).iter().filter_map(|f| f.metadata().ok()).map(|m| m.len()).sum(),
        added: info
            .and_then(|m| m.created().or(m.modified()).ok())
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs()),
        meta: if category == "paints" { Meta::default() } else { Source::open(path).map(|mut s| s.meta()).unwrap_or_default() },
        rel: parts.join("/"),
    }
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
            let text = String::from_utf8_lossy(&bytes);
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
                .and_then(|_| fs::rename(from, to))
                .map_err(|e| format!("Couldn't move {}: {e}", from.display()))
        };
        if let Err(e) = step {
            for (from, to) in moves[..i].iter().rev() {
                let _ = fs::rename(to, from);
            }
            return Err(e);
        }
    }
    Ok(())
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

pub fn remove(mods: &Path, rel: &str, enabled: bool) -> R<()> {
    to_trash(&locate(mods, rel, enabled)?).map_err(|e| format!("Couldn't move it to the trash: {e}"))
}

fn to_trash(path: &Path) -> Result<(), trash::Error> {
    if cfg!(test) {
        let _ = fs::remove_dir_all(path).or_else(|_| fs::remove_file(path));
        return Ok(());
    }
    trash::delete(path)
}

// ---------------------------------------------------------------- installing

#[derive(Serialize, Default, Debug)]
pub struct Outcome {
    /// Files now in place, as paths below the mods folder.
    pub installed: Vec<String>,
    /// Already there. Nothing was changed; install again with `replace`.
    pub conflicts: Vec<String>,
    /// The files don't say where they go. Nothing was changed; install again with an answer.
    pub ask: Option<Ask>,
    pub note: Option<String>,
}

#[derive(Serialize, Debug)]
pub struct Ask {
    /// "paint" or "package"
    pub kind: &'static str,
    pub files: Vec<String>,
    pub options: Vec<String>,
}

#[derive(serde::Deserialize, Default)]
#[serde(default)]
pub struct Answers {
    pub paint: Option<String>,
    pub package: Option<String>,
    pub replace: bool,
}

#[derive(Default)]
struct Plan {
    /// (staged file, path below the mods folder)
    files: Vec<(PathBuf, PathBuf)>,
    /// Track folders, which replace the old version whole.
    tracks: Vec<PathBuf>,
    ask: Option<Ask>,
}

/// `stock` is the folder the game is installed in, if it is.
pub fn install(mods: &Path, stock: Option<&Path>, src: &Path, answers: &Answers) -> R<Outcome> {
    let name = if src.is_dir() { file_name(src) } else { stem(src) };
    let home = mods.parent().ok_or("The mods folder can't be a drive root")?;
    // Staged next to the mods folder, so moving into place is a rename and never half a copy.
    // ponytail: answering a question unpacks the archive again. Keep the staging folder between
    // calls if that gets slow on multi-GB packs.
    let stage = TempDir(home.join(format!(".baffle-staging-{}", std::process::id())));
    let _ = fs::remove_dir_all(&stage.0);
    let unpacked = stage.0.join("new");
    fs::create_dir_all(&unpacked).map_err(|e| format!("Can't write to {}: {e}", home.display()))?;
    if src.is_dir() {
        copy_tree(src, &unpacked).map_err(|e| format!("Couldn't copy {name}: {e}"))?;
    } else if has_ext(src, "pkz") || has_ext(src, "pnt") {
        fs::copy(src, unpacked.join(file_name(src))).map_err(|e| format!("Couldn't copy {name}: {e}"))?;
    } else if !["zip", "rar", "7z"].iter().any(|e| has_ext(src, e)) {
        return Err(format!("{} isn't a mod. Use a zip, rar, 7z, pkz, pnt or a folder.", file_name(src)));
    } else {
        // bsdtar refuses absolute paths and `..` by default, so a hostile archive stays in here.
        bsdtar(&["-xf".as_ref(), src.as_os_str(), "-C".as_ref(), unpacked.as_os_str()])
            .map_err(|e| format!("Couldn't unpack {}: {e}", file_name(src)))?;
    }

    let mut plan = plan(&unpacked, &name, answers, || paint_targets(mods, stock))?;
    if plan.ask.is_some() {
        return Ok(Outcome { ask: plan.ask, ..Default::default() });
    }
    for (_, to) in &mut plan.files {
        *to = resolve(mods, to).strip_prefix(mods).map(Path::to_path_buf).unwrap_or(to.clone());
    }

    // What the new files would land on, in either folder.
    let mut old = BTreeSet::new();
    let mut conflicts = BTreeSet::new();
    for enabled in [true, false] {
        let base = root(mods, enabled);
        for t in &plan.tracks {
            let there = files_under(&resolve(&base, t));
            if !there.is_empty() {
                conflicts.insert(slashes(t));
                old.extend(there);
            }
        }
        for (_, to) in &plan.files {
            let there = base.join(to);
            if there.is_file() {
                conflicts.insert(plan.tracks.iter().find(|t| to.starts_with(t)).map_or_else(|| unit(to), |t| slashes(t)));
                old.insert(there);
            }
        }
    }
    if !conflicts.is_empty() && !answers.replace {
        return Ok(Outcome { conflicts: conflicts.into_iter().collect(), ..Default::default() });
    }

    let new = plan.files.iter().map(|(from, to)| (from.clone(), mods.join(to))).collect();
    let note = swap(mods, old, new, &format!("Replaced by {name}"))?;
    Ok(Outcome { installed: plan.files.iter().map(|(_, to)| slashes(to)).collect(), note, ..Default::default() })
}

/// Puts the `new` files in place of the `old` ones. Those go to the trash together, in a folder
/// called `label`. Returns a note when they had to stay out of it.
fn swap(mods: &Path, old: BTreeSet<PathBuf>, new: Vec<(PathBuf, PathBuf)>, label: &str) -> R<Option<String>> {
    let home = mods.parent().ok_or("The mods folder can't be a drive root")?;
    let backup = (1..)
        .map(|n| home.join(format!("{label}{}", if n > 1 { format!(" ({n})") } else { String::new() })))
        .find(|p| !p.exists())
        .unwrap();
    let mut moves: Vec<_> =
        old.into_iter().map(|f| { let to = backup.join(f.strip_prefix(home).unwrap_or(&f)); (f, to) }).collect();
    moves.extend(new);
    if let Err(e) = commit(&moves) {
        remove_empty(&backup);
        return Err(e);
    }
    remove_empty(&disabled_root(mods));
    Ok((backup.exists() && to_trash(&backup).is_err()).then(|| format!("The old version is in {}", backup.display())))
}

/// Work out where each file goes. Order matters: an archive already laid out like the mods folder
/// wins, then track, bike and tyre folders, then loose .pkz and .pnt files.
fn plan(root: &Path, name: &str, answers: &Answers, targets: impl Fn() -> Vec<String>) -> R<Plan> {
    // No links: a hostile archive could point one at your own files.
    let files: Vec<_> = files_under(root).into_iter().filter(|f| f.symlink_metadata().is_ok_and(|m| m.is_file())).collect();
    let mut dirs: Vec<PathBuf> = vec![root.to_path_buf()];
    dirs.extend(files.iter().flat_map(|f| f.ancestors().skip(1).take_while(|a| *a != root)).map(Path::to_path_buf));
    dirs.sort_by_key(|d| (d.components().count(), d.clone()));
    dirs.dedup();
    let mut plan = Plan::default();

    // 1. mods/tracks/..., bikes/..., Rider/...: copy as laid out, category in lowercase.
    //    ponytail: an archive with several variants ("Option A/mods", "Option B/mods") installs
    //    the first. Ask which one if that turns up.
    let holds = |d: &Path, ext: &str| files.iter().any(|f| f.parent() == Some(d) && has_ext(f, ext));
    let is_track = |d: &Path| holds(d, "map") && holds(d, "ini");
    let is_cat = |d: &Path| d.file_name().and_then(category).is_some();
    if let Some(base) = dirs.iter().find(|b| dirs.iter().any(|d| d.parent() == Some(b) && is_cat(d))) {
        for f in &files {
            let Ok(rel) = f.strip_prefix(base) else { continue };
            let mut parts = rel.components();
            let Some(cat) = parts.next().and_then(|c| category(c.as_os_str())) else { continue };
            if parts.as_path() != Path::new("") && !(parts.as_path().components().count() == 1 && is_doc(f)) {
                plan.files.push((f.clone(), Path::new(cat).join(parts.as_path())));
            }
        }
        for d in dirs.iter().filter(|d| is_track(d)) {
            let Ok(rel) = d.strip_prefix(base) else { continue };
            let mut parts = rel.components();
            if parts.next().and_then(|c| category(c.as_os_str())) == Some("tracks") && parts.next().is_some() {
                let dest = Path::new("tracks").join(rel.components().skip(1).collect::<PathBuf>());
                if !plan.tracks.iter().any(|t| dest.starts_with(t)) {
                    plan.tracks.push(dest);
                }
            }
        }
        return if plan.files.is_empty() { Err("The folders in it are empty".into()) } else { Ok(plan) };
    }

    // 2. Whole folders. A track's layout subfolders reuse its .map and sky files, so the folder
    //    stays together. An archive with no top folder gives the folder its name.
    let mut taken: Vec<&PathBuf> = vec![];
    for d in &dirs {
        let cat = if is_track(d) { "tracks" }
            else if holds(d, "hrc") && holds(d, "engn") { "bikes" }
            else if holds(d, "tyre") { "tyres" }
            else { continue };
        if taken.iter().any(|t| d.starts_with(t)) {
            continue;
        }
        taken.push(d);
        let dest = Path::new(cat).join(if d == root { OsStr::new(name) } else { d.file_name().unwrap() });
        for f in files.iter().filter(|f| f.starts_with(d)) {
            plan.files.push((f.clone(), dest.join(f.strip_prefix(d).unwrap())));
        }
        if cat == "tracks" {
            plan.tracks.push(dest);
        }
    }

    // 3. Loose packages and paints.
    let (mut unknown_paints, mut unknown_packages) = (vec![], vec![]);
    let mut known = None;
    for f in files.iter().filter(|f| !taken.iter().any(|t| f.starts_with(t))) {
        let dest = if has_ext(f, "pkz") {
            let dest = package_kind(f).or(answers.package.as_deref());
            if dest.is_none() { unknown_packages.push(file_name(f)) }
            dest.map(PathBuf::from)
        } else if has_ext(f, "pnt") {
            // "<bike>/paints/foo.pnt" names its target when that bike is installed.
            let owner = f.parent().filter(|p| p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("paints")))
                .and_then(|p| p.parent()).and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
            let known = known.get_or_insert_with(&targets);
            let dest = owner
                .and_then(|o| known.iter().find(|t| t.split('/').nth_back(1).is_some_and(|n| n.eq_ignore_ascii_case(&o))).cloned())
                .or(answers.paint.clone());
            if dest.is_none() { unknown_paints.push(file_name(f)) }
            dest.map(PathBuf::from)
        } else {
            continue;
        };
        if let Some(dest) = dest {
            let ok = dest.components().all(|c| matches!(c, Component::Normal(_)))
                && dest.iter().next().and_then(category).is_some();
            if !ok { return Err("That isn't a place mods can go".into()); }
            plan.files.push((f.clone(), dest.join(f.file_name().unwrap())));
        }
    }
    if !unknown_packages.is_empty() {
        let options = PACKAGE_TARGETS.map(String::from).to_vec();
        plan.ask = Some(Ask { kind: "package", files: unknown_packages, options });
    } else if !unknown_paints.is_empty() {
        plan.ask = Some(Ask { kind: "paint", files: unknown_paints, options: known.unwrap_or_default() });
    } else if plan.files.is_empty() {
        let nested = files.iter().find(|f| ["zip", "rar", "7z"].iter().any(|e| has_ext(f, e)));
        return Err(match nested {
            Some(f) => format!("There's another archive inside ({}). Unpack this one and drop that in.", file_name(f)),
            None => "No bikes, tracks, paints or gear found in it".into(),
        });
    }
    Ok(plan)
}

fn category(name: &OsStr) -> Option<&'static str> {
    CATEGORIES.into_iter().find(|c| name.eq_ignore_ascii_case(c))
}

/// What a .pkz holds, or None if it is encrypted or nothing in it is recognised.
fn package_kind(pkz: &Path) -> Option<&'static str> {
    let names = Source::open(pkz)?.names();
    let any = |ext: &str| names.iter().any(|n| has_ext(Path::new(n), ext));
    if any("map") { Some("tracks") } else if any("engn") { Some("bikes") } else if any("tyre") { Some("tyres") }
    else if names.iter().any(|n| n.to_ascii_lowercase().ends_with("helmet.edf")) { Some("rider/helmets") }
    else { None }
}

/// Every place a paint can go: installed mods, the game's own bikes and gear, and paint folders
/// that already exist.
fn paint_targets(mods: &Path, stock: Option<&Path>) -> Vec<String> {
    let mut out = BTreeSet::new();
    let mut add = |owner: &str| {
        out.insert(format!("{owner}/paints"));
        if owner.starts_with("rider/riders/") {
            out.insert(format!("{owner}/gloves"));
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

/// Archives in the downloads folder (and one folder down) that hold PiBoSo files, newest first.
pub fn candidates(downloads: &Path) -> Vec<Candidate> {
    let tops = children(downloads);
    let mut out: Vec<_> = tops.iter().filter(|p| p.is_dir()).flat_map(|d| children(d)).chain(tops.iter().cloned())
        .filter(|p| p.is_file())
        .filter(|p| {
            has_ext(p, "pkz") || has_ext(p, "pnt") || ["zip", "rar", "7z"].iter().any(|e| has_ext(p, e))
                && bsdtar(&["-tf".as_ref(), p.as_os_str()]).is_ok_and(|names| {
                    names.lines().any(|n| ["pkz", "pnt", "edf", "hrc", "trh", "tyre"].iter().any(|e| has_ext(Path::new(n), e)))
                })
        })
        .filter_map(|p| {
            let m = p.metadata().ok()?;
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
