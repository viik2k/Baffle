//! Which mods differ between two devices, and putting the ones that arrive in place.
//! The network part is in link.rs.
//!
//! Mods are compared as whole units: a track folder, a bike without its paints, one paint, one
//! .pkz. Both devices are compared with what they had after their last sync, which is how a mod
//! deleted on one of them is told apart from a mod added on the other.

use super::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// By lowercase path, because Windows and the games don't tell "Paints" from "paints".
pub type Units = BTreeMap<String, Unit>;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Unit {
    /// Path below the mods folder of the file or folder this is.
    pub rel: String,
    pub enabled: bool,
    pub files: Vec<Entry>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Entry {
    pub rel: String,
    pub size: u64,
    /// SHA-256 in hex.
    pub hash: String,
    #[serde(skip)]
    pub path: PathBuf,
    #[serde(skip)]
    modified: u64,
}

impl Entry {
    pub fn new(rel: String, size: u64, hash: String, path: PathBuf) -> Entry {
        Entry { rel, size, hash, path, modified: 0 }
    }
}

impl Unit {
    pub fn size(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }
    pub fn name(&self) -> String {
        stem_if_file(&self.rel)
    }
    /// The same on both devices when the contents are, wherever they're switched on or off.
    pub fn digest(&self) -> String {
        let mut lines: Vec<_> = self.files.iter().map(|f| format!("{}\n{}\n", f.rel.to_lowercase(), f.hash)).collect();
        lines.sort();
        hex(&Sha256::digest(lines.concat()))
    }
    /// Nobody touched these files since they were listed.
    fn untouched(&self) -> bool {
        self.files.iter().all(|f| stamp(&f.path).is_ok_and(|s| s == (f.size, f.modified)))
    }
    /// What the other device sends is checked before any of it is used as a path.
    pub fn check(&self) -> R<()> {
        let (unit, mut seen) = (self.rel.to_lowercase(), BTreeSet::new());
        let inside = |rel: &str| rel.strip_prefix(&unit).is_some_and(|r| r.is_empty() || r.starts_with('/'));
        let ok = !self.files.is_empty() && portable(&self.rel) && self.files.iter().all(|f| {
            let rel = f.rel.to_lowercase();
            portable(&f.rel) && inside(&rel) && seen.insert(rel)
        });
        ok.then_some(()).ok_or_else(|| format!("{:?} isn't a place mods can go", self.rel))
    }
}

fn stem_if_file(rel: &str) -> String {
    let last = Path::new(rel);
    if has_ext(last, "pkz") || has_ext(last, "pnt") { stem(last) } else { file_name(last) }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A path below the mods folder that is safe to write, and that exists on Windows and Linux alike.
fn portable(rel: &str) -> bool {
    let parts: Vec<_> = rel.split('/').collect();
    parts.len() >= 2 && category(OsStr::new(parts[0])).is_some() && parts.iter().all(|p| portable_name(p))
}

/// One part of such a path: a file or folder name, which can't lead anywhere else.
pub fn portable_name(name: &str) -> bool {
    let device = || {
        let stem = name.split('.').next().unwrap_or(name).trim_end().to_ascii_lowercase();
        matches!(stem.as_str(), "con" | "prn" | "aux" | "nul")
            || (stem.len() == 4 && (stem.starts_with("com") || stem.starts_with("lpt")) && stem.ends_with(|c: char| c.is_ascii_digit()))
    };
    !name.is_empty() && !name.ends_with(['.', ' ']) && !device()
        && !name.contains(|c: char| c.is_control() || r#"<>:"/|?*\"#.contains(c))
}

// ---------------------------------------------------------------- what is here

/// Every mod in the folder. Fails rather than leaves something out, because a mod that is missing
/// here gets deleted on the other device.
pub fn units(mods: &Path) -> R<Units> {
    let mut out = Units::new();
    for enabled in [true, false] {
        let (base, mut found) = (root(mods, enabled), Units::new());
        for cat in CATEGORIES {
            let dir = resolve(&base, Path::new(cat));
            if dir.symlink_metadata().is_ok() {
                walk(&base, &dir, cat, 0, None, enabled, &mut found)?;
            }
        }
        // Switched on and off at once, if files were copied in by hand: the one that's on counts.
        for (key, unit) in found {
            out.entry(key).or_insert(unit);
        }
    }
    Ok(out)
}

/// Sorts files into units the way `scan` tells mods from the folders that group them.
fn walk(base: &Path, dir: &Path, cat: &'static str, depth: usize, unit: Option<&str>, enabled: bool, out: &mut Units) -> R<()> {
    let failed = |p: &Path, e: std::io::Error| format!("Couldn't read {}: {e}", p.display());
    let mut paths: Vec<_> = fs::read_dir(dir).and_then(|d| d.map(|e| Ok(e?.path())).collect::<Result<_, _>>()).map_err(|e| failed(dir, e))?;
    paths.sort();
    for path in paths {
        let rel = slashes(path.strip_prefix(base).unwrap_or(&path));
        if !portable(&rel) {
            continue;
        }
        if path.metadata().map_err(|e| failed(&path, e))?.is_dir() {
            // A link to a folder is followed, unless it leads back to where we are.
            if path.is_symlink() && let (Ok(to), Ok(here)) = (path.canonicalize(), dir.canonicalize()) && here.starts_with(to) {
                continue;
            }
            let groups = matches!(cat, "rider" | "misc") && depth == 0;
            let own = unit.or_else(|| (!groups && is_mod_dir(&path, cat)).then_some(&rel));
            walk(base, &path, cat, depth + 1, own, enabled, out)?;
        } else {
            let (size, modified) = stamp(&path).map_err(|e| failed(&path, e))?;
            // Paints come and go on their own, a track's files never do.
            let unit = unit.filter(|_| cat == "tracks" || !has_ext(&path, "pnt")).unwrap_or(&rel);
            let unit = out.entry(unit.to_lowercase()).or_insert_with(|| Unit { rel: unit.to_owned(), enabled, files: vec![] });
            if !unit.files.iter().any(|f| f.rel.to_lowercase() == rel.to_lowercase()) {
                unit.files.push(Entry { rel, size, hash: String::new(), path, modified });
            }
        }
    }
    Ok(())
}

/// SHA-256 of a file, in hex.
pub fn hash_file(path: &Path) -> std::io::Result<String> {
    let (mut file, mut sha, mut buf) = (File::open(path)?, Sha256::new(), vec![0; 1 << 16]);
    loop {
        match file.read(&mut buf)? {
            0 => return Ok(hex(&sha.finalize())),
            n => sha.update(&buf[..n]),
        }
    }
}

/// Size and time of the last change, in nanoseconds since 1970.
pub fn stamp(path: &Path) -> std::io::Result<(u64, u64)> {
    let m = path.metadata()?;
    let at = m.modified()?.duration_since(UNIX_EPOCH).unwrap_or_default();
    Ok((m.len(), at.as_nanos() as u64))
}

/// Hashes from earlier syncs, by lowercase path: size, time and hash. Switching a mod on or off
/// keeps all three.
pub type Hashes = BTreeMap<String, (u64, u64, String)>;

/// Fills in the hashes, reading only files that changed. `tell` gets the bytes done and all there
/// are, and stops it by returning false.
pub fn hash(units: &mut Units, known: &mut Hashes, tell: &dyn Fn(u64, u64) -> bool) -> R<()> {
    let old = std::mem::take(known);
    let mut todo = vec![];
    for f in units.values_mut().flat_map(|u| &mut u.files) {
        let key = f.rel.to_lowercase();
        match old.get(&key) {
            Some(k) if (k.0, k.1) == (f.size, f.modified) => {
                f.hash = k.2.clone();
                known.insert(key, k.clone());
            }
            _ => todo.push((key, f)),
        }
    }
    let total = todo.iter().map(|(_, f)| f.size).sum();
    let (mut done, mut buf) = (0, vec![0; 1 << 20]);
    for (key, f) in todo {
        let mut sha = Sha256::new();
        let failed = |e| format!("Couldn't read {}: {e}", f.path.display());
        let mut file = File::open(&f.path).map_err(failed)?;
        loop {
            let n = file.read(&mut buf).map_err(failed)?;
            if n == 0 { break }
            sha.update(&buf[..n]);
            done += n as u64;
            if !tell(done, total) { return Err(STOPPED.into()) }
        }
        f.hash = hex(&sha.finalize());
        known.insert(key, (f.size, f.modified, f.hash.clone()));
    }
    Ok(())
}
pub const STOPPED: &str = "Stopped";

// ---------------------------------------------------------------- what to do

/// What both devices had after their last sync: digests by unit.
pub type Base = BTreeMap<String, String>;

#[derive(Serialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Step {
    /// Copy from the host to this device.
    Get,
    /// Copy from this device to the host.
    Send,
    /// It was deleted on the host, so delete it here.
    DropHere,
    /// It was deleted here, so delete it on the host.
    DropThere,
}

/// Steps that make both devices the same, by unit. Without a `base` nothing is deleted. A mod
/// changed on both is taken from the host, and one that was changed beats one that was deleted.
pub fn plan(here: &Units, host: &Units, base: Option<&Base>) -> Vec<(String, Step)> {
    let keys: BTreeSet<_> = here.keys().chain(host.keys()).collect();
    keys.into_iter().filter_map(|key| {
        let (a, b) = (here.get(key).map(Unit::digest), host.get(key).map(Unit::digest));
        let was = base.and_then(|b| b.get(key));
        let step = match (&a, &b) {
            _ if a == b => return None,
            (Some(a), None) => if was == Some(a) { Step::DropHere } else { Step::Send },
            (None, Some(b)) => if was == Some(b) { Step::DropThere } else { Step::Get },
            (_, b) => if was.is_some() && was == b.as_ref() { Step::Send } else { Step::Get },
        };
        Some((key.clone(), step))
    }).collect()
}

/// What to remember for next time. Units in `failed` keep what was remembered before.
pub fn base(here: &Units, host: &Units, steps: &[(String, Step)], failed: &BTreeSet<String>, old: Option<&Base>) -> Base {
    let mut new: Base = here.iter().map(|(k, u)| (k.clone(), u.digest())).collect();
    for (key, step) in steps {
        let now = if failed.contains(key) { old.and_then(|b| b.get(key)).cloned() } else {
            match step {
                Step::Get => host.get(key).map(Unit::digest),
                Step::Send => here.get(key).map(Unit::digest),
                Step::DropHere | Step::DropThere => None,
            }
        };
        match now {
            Some(d) => new.insert(key.clone(), d),
            None => new.remove(key),
        };
    }
    new
}

// ---------------------------------------------------------------- doing it

/// Where files wait until a unit is complete. Next to the mods folder, so putting them in place is
/// a rename. A second Baffle can be syncing too, so each has its own.
pub fn staging(mods: &Path) -> R<Staging> {
    stage(mods, ".baffle-sync")
}
/// With a name of its own for each kind of work, so an import and a sync don't mix up their files.
pub fn stage(mods: &Path, prefix: &str) -> R<Staging> {
    let home = mods.parent().ok_or("The mods folder can't be a drive root")?;
    sweep(home, prefix);
    let dir = Staging(home.join(format!("{prefix}-{}", std::process::id())));
    let _ = fs::remove_dir_all(&dir.0);
    fs::create_dir_all(&dir.0).map_err(|e| format!("Can't write to {}: {e}", dir.0.display()))?;
    Ok(dir)
}
pub struct Staging(PathBuf);
impl Staging {
    /// The n-th file of the unit that's arriving. Numbered, so names from elsewhere don't matter yet.
    pub fn file(&self, n: usize) -> PathBuf {
        self.0.join(n.to_string())
    }
}
impl Drop for Staging {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Puts a unit in place of `old`, from files that are complete and checked. On or off is up to
/// this device; a mod that's new here starts the way it is on the other one.
pub fn put(mods: &Path, old: Option<&Unit>, new: &Unit, stage: &Staging, known: &mut Hashes) -> R<Option<String>> {
    new.check()?;
    let _lock = busy();
    if !old.is_none_or(Unit::untouched) {
        return Err(changed(new));
    }
    let base = root(mods, old.map_or(new.enabled, |u| u.enabled));
    let mut gone: BTreeSet<_> = old.iter().flat_map(|u| &u.files).map(|f| f.path.clone()).collect();
    let mut moves = vec![];
    for (n, f) in new.files.iter().enumerate() {
        let to = resolve(&base, Path::new(&f.rel));
        if to.is_file() {
            gone.insert(to.clone()); // a stray file that isn't part of the old version
        }
        if let Ok((size, modified)) = stamp(&stage.file(n)) {
            known.insert(f.rel.to_lowercase(), (size, modified, f.hash.clone()));
        }
        moves.push((stage.file(n), to));
    }
    let note = swap(mods, gone, moves, &format!("Replaced by sync, {}", new.name()))?;
    if let Some(u) = old {
        remove_empty(&base.join(&u.rel));
    }
    Ok(note)
}

pub fn delete(mods: &Path, unit: &Unit) -> R<Option<String>> {
    let _lock = busy();
    if !unit.untouched() {
        return Err(changed(unit));
    }
    let note = swap(mods, unit.files.iter().map(|f| f.path.clone()).collect(), vec![], &format!("Removed by sync, {}", unit.name()))?;
    remove_empty(&root(mods, unit.enabled).join(&unit.rel));
    Ok(note)
}

fn changed(u: &Unit) -> String {
    format!("{} was changed during the sync. The next one picks it up.", u.name())
}

#[cfg(test)]
mod tests;
