//! Brings in mods from somewhere else: another copy of the game, another mod manager, an old
//! Windows, a backup. Finds them, and puts the ones that are missing in the game's mods folder.
//!
//! What another manager switched off in the game's own folder moves to where Baffle keeps such
//! mods. Everything else is copied, so the old place stays how it was. A mod that's here already
//! is never replaced.

use super::sync::{self, Hashes, Unit, Units};
use super::*;
use std::io::ErrorKind;
use std::sync::TryLockError;

/// A game to import into.
pub struct Target {
    pub id: &'static str,
    pub name: &'static str,
    pub exe: &'static str,
    pub mods: Option<PathBuf>,
    /// The folder it's installed in.
    pub stock: Option<PathBuf>,
}

/// A place with mods in it.
#[derive(Serialize, Default, Debug)]
pub struct Found {
    pub game: &'static str,
    pub label: String,
    /// Mods folders, or with `loose` downloads and unpacked mods to install one by one.
    pub paths: Vec<PathBuf>,
    pub loose: bool,
    /// How many aren't here yet, their size, and how many are.
    pub mods: usize,
    pub size: u64,
    pub had: usize,
    /// They move instead of being copied.
    pub moves: bool,
    /// Not just a backup, so worth choosing from the start.
    pub likely: bool,
}

#[derive(Serialize, Default, Debug)]
pub struct Imported {
    pub got: usize,
    /// Here already, the same.
    pub had: usize,
    /// Here already in another version, which stayed.
    pub kept: Vec<String>,
    pub errors: Vec<String>,
    pub stopped: bool,
}

// ---------------------------------------------------------------- what others call switched off

/// What people and other managers put behind the name: "Foo.pkz.disabled".
const PARKED: [&str; 2] = [".disabled", ".off"];
/// CoreMX, by the name it had before.
const CORE_MX: &str = "mods_disabled (MX Bikes Manager)";

fn unparked(name: &str) -> Option<&str> {
    PARKED.iter().find_map(|end| {
        let at = name.len().checked_sub(end.len()).filter(|at| *at > 0)?;
        name.get(at..)?.eq_ignore_ascii_case(end).then(|| &name[..at])
    })
}
pub fn is_parked(p: &Path) -> bool {
    p.file_name().and_then(OsStr::to_str).and_then(unparked).is_some()
}
/// The path without those, if there are any.
fn plain(rel: &str) -> Option<String> {
    let parts: Vec<_> = rel.split('/').map(|p| unparked(p).unwrap_or(p)).collect();
    Some(parts.join("/")).filter(|p| p != rel)
}
/// Whether a folder is for mods that were switched off, like "mods_disabled".
fn says_off(dir: &Path) -> bool {
    let name = file_name(dir).to_lowercase();
    ["disabled", "inactive", "unused"].iter().any(|w| name.contains(w)) || name.split(|c: char| !c.is_alphanumeric()).next_back() == Some("off")
}

fn same(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

// ---------------------------------------------------------------- what's missing here

#[derive(Default)]
struct Haul {
    /// What to bring in, and whether it moves.
    todo: Vec<(Unit, bool)>,
    had: usize,
    kept: Vec<String>,
}

fn gather(mods: Option<&Path>, from: &[PathBuf]) -> R<Haul> {
    let mut have = mods.map(sync::units).transpose()?.unwrap_or_default();
    have.retain(|_, u| plain(&u.rel).is_none());
    let (mut haul, mut seen) = (Haul::default(), BTreeSet::new());
    for dir in from {
        let own = mods.is_some_and(|m| same(m, dir));
        let (off, moves) = (says_off(dir), own || mods.is_some_and(|m| is_ours(m, dir)));
        let mut units: Vec<_> = sync::units(dir)?.into_values().collect();
        // Next to "Foo.pkz", "Foo.pkz.disabled" is the old one.
        units.sort_by_key(|u| plain(&u.rel).is_some());
        for mut u in units {
            match plain(&u.rel) {
                Some(rel) => { rename(&mut u, rel); u.enabled = false }
                None if own => continue,
                None => u.enabled &= !off,
            }
            if u.files.iter().all(|f| is_doc(&f.path) || detect::any_ext(&f.path, &detect::ARCHIVES)) {
                continue;
            }
            match known(&have, &u) {
                Some(old) if old.files.len() == u.files.len() && old.size() == u.size() => haul.had += 1,
                Some(_) => haul.kept.push(u.name()),
                None if seen.insert(u.rel.to_lowercase()) => haul.todo.push((u, moves)),
                None => {}
            }
        }
    }
    Ok(haul)
}

/// A folder in the game's mods folder, or one beside it for what's switched off.
fn is_ours(mods: &Path, dir: &Path) -> bool {
    let within = |a: Option<&Path>| dir.canonicalize().ok().zip(a).is_some_and(|(d, a)| d.parent().is_some_and(|up| same(up, a)));
    within(Some(mods)) || (says_off(dir) && within(mods.parent()))
}

fn rename(u: &mut Unit, rel: String) {
    let depth = u.rel.split('/').count();
    for f in &mut u.files {
        f.rel = std::iter::once(rel.as_str()).chain(f.rel.split('/').skip(depth)).collect::<Vec<_>>().join("/");
    }
    u.rel = rel;
}

/// The same mod among the ones that are here, also when it's packed there and a folder here.
fn known<'a>(have: &'a Units, u: &Unit) -> Option<&'a Unit> {
    let key = u.rel.to_lowercase();
    let (cat, name) = (key.split('/').next()?, key.rsplit('/').next()?);
    let whole = |u: &Unit| cat == "tracks" || (cat == "bikes" && is_whole_bike(&u.files.iter().map(|f| PathBuf::from(&f.rel)).collect::<Vec<_>>()));
    let twin = || match key.strip_suffix(".pkz") {
        Some(dir) => have.get(dir).filter(|d| whole(d)),
        None => have.get(&format!("{key}.pkz")).filter(|_| whole(u)),
    };
    // Tracks can be sorted into folders of any name.
    let moved = || have.iter().find(|(k, h)| k.starts_with("tracks/") && k.rsplit('/').next() == Some(name) && h.size() == u.size()).map(|(_, h)| h);
    have.get(&key).or_else(twin).or_else(|| if cat == "tracks" { moved() } else { None })
}

// ---------------------------------------------------------------- bringing them in

/// Brings in what's missing. `tell` gets the mod's name, the bytes done and all there are, and
/// stops it by returning false.
pub fn run(mods: &Path, from: &[PathBuf], tell: &dyn Fn(&str, u64, u64) -> bool) -> R<Imported> {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = match ONE.try_lock() {
        Err(TryLockError::WouldBlock) => return Err("Baffle is importing already".into()),
        Err(TryLockError::Poisoned(e)) => e.into_inner(),
        Ok(one) => one,
    };
    let Haul { todo, had, kept } = { let _lock = busy(); gather(Some(mods), from)? };
    let mut out = Imported { had, kept, ..Default::default() };
    let (mut done, total): (u64, u64) = (0, todo.iter().map(|(u, _)| u.size()).sum());
    let stage = sync::stage(mods, ".baffle-import")?;
    for (u, moves) in &todo {
        let name = u.name();
        let mut tick = |n: u64| { done += n; tell(&name, done, total) };
        let result = if tick(0) { if *moves { shift_here(mods, u) } else { copy(mods, u, &stage, &mut tick) } } else { Err(Stop::Asked) };
        match result {
            Ok(()) => out.got += 1,
            Err(Stop::Asked) => { out.stopped = true; break }
            Err(Stop::Full) => { out.errors.push("There's no room left on the drive".into()); break }
            Err(Stop::Failed(e)) => out.errors.push(format!("{name}: {e}")),
        }
        if *moves { done += u.size() }
    }
    for dir in from.iter().filter(|d| is_ours(mods, d)) {
        remove_empty(dir);
    }
    Ok(out)
}

enum Stop { Asked, Full, Failed(String) }

fn copy(mods: &Path, u: &Unit, stage: &sync::Staging, tick: &mut dyn FnMut(u64) -> bool) -> Result<(), Stop> {
    for (n, f) in u.files.iter().enumerate() {
        let to = stage.file(n);
        let _ = fs::remove_file(&to);
        let size = fs::copy(&f.path, &to).map_err(|e| match e.kind() {
            ErrorKind::StorageFull | ErrorKind::QuotaExceeded => Stop::Full,
            _ => Stop::Failed(format!("couldn't copy {}: {e}", f.path.display())),
        })?;
        if size != f.size {
            return Err(Stop::Failed(format!("{} changed while it was copied", f.path.display())));
        }
        if !tick(size) { return Err(Stop::Asked) }
    }
    sync::put(mods, None, u, stage, &mut Hashes::new()).map(|_| ()).map_err(Stop::Failed)
}

fn shift_here(mods: &Path, u: &Unit) -> Result<(), Stop> {
    u.check().map_err(Stop::Failed)?;
    let _lock = busy();
    let base = root(mods, u.enabled);
    let moves: Vec<_> = u.files.iter().map(|f| (f.path.clone(), resolve(&base, Path::new(&f.rel)))).collect();
    commit(&moves).map_err(Stop::Failed)?;
    // The folders it was in, but not the game's own, like mods/bikes.
    for (from, _) in &moves {
        for d in from.ancestors().skip(1).take_while(|d| d.parent() != Some(mods)) {
            if fs::remove_dir(d).is_err() { break }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- plugins

/// Plugins that were renamed, or moved out of the plugins folder, and where they'd be.
fn parked_plugins(stock: &Path) -> Vec<(PathBuf, String)> {
    let is_plugin = |name: &str| detect::any_ext(Path::new(name), &["dlo", "dli"]);
    let mut out = vec![];
    for dir in children(stock).into_iter().filter(|d| d.is_dir() && file_name(d).to_lowercase().starts_with("plugins")) {
        let off = says_off(&dir);
        for f in children(&dir).into_iter().filter(|f| f.is_file()) {
            let name = file_name(&f);
            let to = unparked(&name).or(off.then_some(name.as_str())).filter(|n| is_plugin(n));
            if let Some(to) = to { out.push((f.clone(), format!("plugins/{to}"))) }
        }
    }
    out
}

/// Makes those switched-off plugins of Baffle's.
pub fn plugins(stock: &Path) -> Imported {
    let mut out = Imported::default();
    for (from, rel) in parked_plugins(stock) {
        let at = resolve(stock, Path::new(&rel));
        if at.exists() { out.kept.push(file_name(&at)); continue }
        let moved = commit(&[(from.clone(), at.clone())]).and_then(|_| game::set_enabled(stock, &rel, false).inspect_err(|_| { let _ = shift(&at, &from); }));
        match moved {
            Ok(()) => out.got += 1,
            Err(e) => out.errors.push(format!("{}: {e}", file_name(&at))),
        }
        if let Some(dir) = from.parent().filter(|d| says_off(d)) { remove_empty(dir) }
    }
    out
}

// ---------------------------------------------------------------- finding them

/// Below a drive.
const ON_DRIVE: [&str; 4] = ["PiBoSo", "*/PiBoSo", "Users/*/*/PiBoSo", "Users/*/OneDrive*/*/PiBoSo"];
/// Below a home folder: what made a Windows of its own there, and where.
const PREFIXES: [(&str, &str); 14] = [
    ("Wine", ".wine"), ("Wine", ".local/share/wineprefixes/*"), ("PlayOnLinux", ".PlayOnLinux/wineprefix/*"), ("CrossOver", ".cxoffice/*"),
    ("Heroic", "Games/Heroic/Prefixes/*"), ("Heroic", "Games/Heroic/Prefixes/default/*"), ("Lutris", "Games/*"), ("Faugus", "Faugus/*"),
    ("Bottles", ".local/share/bottles/bottles/*"), ("Bottles", ".var/app/com.usebottles.bottles/data/bottles/bottles/*"),
    ("Steam", ".local/share/Steam/steamapps/compatdata/*"), ("Steam", ".steam/steam/steamapps/compatdata/*"),
    ("Steam", ".var/app/com.valvesoftware.Steam/.local/share/Steam/steamapps/compatdata/*"), ("Steam", "snap/steam/common/.local/share/Steam/steamapps/compatdata/*"),
];

/// Folders below `dir`, by a path in which a part can hold one `*`. Case doesn't matter in the others.
fn below(dir: &Path, pattern: &str) -> Vec<PathBuf> {
    let mut at = vec![dir.to_path_buf()];
    for part in pattern.split('/') {
        at = at.iter().flat_map(|d| match part.split_once('*') {
            Some((start, end)) => children(d).into_iter().filter(|p| { let n = file_name(p); n.starts_with(start) && n.ends_with(end) }).collect(),
            None => vec![resolve(d, Path::new(part))],
        }).filter(|p| p.is_dir()).collect();
    }
    at
}

/// The PiBoSo folders of a Windows that Wine or Proton made.
fn in_prefix(prefix: &Path) -> Vec<PathBuf> {
    ["drive_c/users/*/*/PiBoSo", "pfx/drive_c/users/*/*/PiBoSo"].iter().flat_map(|p| below(prefix, p)).collect()
}

fn in_home(home: &Path) -> Vec<(String, PathBuf)> {
    let own = below(home, "*/PiBoSo").into_iter().chain(below(home, "OneDrive*/*/PiBoSo")).map(|p| ("From another Documents folder".into(), p));
    own.chain(PREFIXES.iter().flat_map(|(who, at)| below(home, at).into_iter().flat_map(|p| in_prefix(&p)).map(move |p| (format!("From {who}"), p)))).collect()
}

fn on_drive(drive: &Path) -> Vec<(String, PathBuf)> {
    let mut out: Vec<_> = ON_DRIVE.iter().flat_map(|p| {
        let label = if !p.starts_with("Users") { "From another drive" } else if cfg!(windows) { "From another Documents folder" } else { "From Windows" };
        below(drive, p).into_iter().map(move |p| (label.to_owned(), p))
    }).collect();
    for library in ["steamapps/compatdata/*", "SteamLibrary/steamapps/compatdata/*"] {
        out.extend(below(drive, library).iter().flat_map(|p| in_prefix(p)).map(|p| ("From Steam on another drive".to_owned(), p)));
    }
    // Another Linux.
    for home in ["home/*", "@home/*"].iter().flat_map(|p| below(drive, p)) { out.extend(in_home(&home)) }
    out
}

/// The mods folders of a game in a PiBoSo folder. An .ini can say it's somewhere else.
fn mods_of(piboso: &Path, name: &str) -> Vec<PathBuf> {
    let home = resolve(piboso, Path::new(name));
    let drive_c = home.ancestors().find(|a| a.file_name() == Some(OsStr::new("drive_c")));
    let moved = fs::read(home.join("global.ini")).ok().and_then(|b| ini_get(&text(&b), "mods", "folder")).map(|p| crate::native_path(&p, drive_c));
    moved.into_iter().chain([resolve(&home, Path::new("mods"))]).filter(|p| p.is_absolute() && p.is_dir()).collect()
}

/// Whether it's laid out like a mods folder, with mods in it.
fn holds_mods(dir: &Path) -> bool {
    let ours = |rel: &str| {
        let rel = plain(rel).unwrap_or(rel.to_owned());
        detect::is_mod_file(Path::new(&rel)) || (has_ext(Path::new(&rel), "map") && rel.to_lowercase().starts_with("tracks/"))
    };
    children(dir).iter().any(|p| p.is_dir() && p.file_name().and_then(category).is_some())
        && sync::units(dir).is_ok_and(|all| all.values().flat_map(|u| &u.files).any(|f| ours(&f.rel)))
}

/// Folders in and next to a mods folder with more mods in them. Other managers make those, and
/// people do.
fn stores(mods: &Path) -> Vec<(String, bool, PathBuf)> {
    let own = |p: &PathBuf| p.is_dir() && !file_name(p).starts_with('.') && !same(p, mods) && !same(p, &disabled_root(mods));
    let inside = children(mods).into_iter().filter(|p| p.file_name().and_then(category).is_none()).map(|p| (true, p));
    let beside = mods.parent().map(children).unwrap_or_default().into_iter().map(|p| (false, p));
    inside.chain(beside).filter(|(_, p)| own(p) && holds_mods(p)).map(|(inside, p)| {
        let name = file_name(&p);
        let label = if name == CORE_MX { "Switched off in CoreMX".into() }
            else if says_off(&p) { format!("Switched off, in {name}") }
            else if inside { format!("In mods/{name}, where the game doesn't look") }
            else { format!("From {name}") };
        (label, inside || says_off(&p), p)
    }).collect()
}

fn found(t: &Target, label: String, paths: Vec<PathBuf>, likely: bool) -> R<Found> {
    let haul = gather(t.mods.as_deref(), &paths)?;
    Ok(Found {
        game: t.id, label, paths, likely, loose: false,
        mods: haul.todo.len(), size: haul.todo.iter().map(|(u, _)| u.size()).sum(), had: haul.had + haul.kept.len(),
        moves: haul.todo.iter().all(|(_, moves)| *moves),
    })
}

/// Everything there is to import on this computer. `steam` holds the Steam libraries.
pub fn find(targets: &[Target], home: &Path, steam: &[PathBuf], drives: &[PathBuf]) -> Vec<Found> {
    let mut all = in_home(home);
    all.extend(steam.iter().flat_map(|l| below(l, "steamapps/compatdata/*")).flat_map(|p| in_prefix(&p)).map(|p| ("From Steam".to_owned(), p)));
    all.extend(drives.iter().flat_map(|d| on_drive(d)));

    let real = |p: &Path| p.canonicalize().unwrap_or(p.to_path_buf());
    // One game's mods folder can lie beside the other's.
    let mut seen: BTreeSet<_> = targets.iter().filter_map(|t| t.mods.as_deref()).flat_map(|m| [real(m), real(&disabled_root(m))]).collect();
    let mut out = vec![];
    for t in targets {
        let mut places = vec![];
        if let Some(mods) = &t.mods {
            places.push(("Switched off by renaming".to_owned(), true, mods.clone()));
            places.extend(stores(mods).into_iter().filter(|(_, _, p)| seen.insert(real(p))));
        }
        let installed = t.stock.iter().map(|s| ("From the folder the game is installed in".to_owned(), resolve(s, Path::new("mods")))).filter(|(_, p)| p.is_dir());
        let others = installed.chain(all.iter().flat_map(|(label, p)| mods_of(p, t.name).into_iter().map(move |m| (label.clone(), m))));
        for (label, mods) in others {
            if !seen.insert(real(&mods)) { continue }
            seen.insert(real(&disabled_root(&mods)));
            places.push((label.clone(), true, mods.clone()));
            places.extend(stores(&mods).into_iter().filter(|(_, _, p)| seen.insert(real(p))).map(|(l, likely, p)| (format!("{label}. {l}"), likely, p)));
        }
        out.extend(places.into_iter().filter_map(|(label, likely, p)| found(t, label, vec![p], likely).ok()).filter(|f| f.mods > 0));
        if let Some(stock) = &t.stock {
            let files = parked_plugins(stock);
            let size = files.iter().filter_map(|(f, _)| f.metadata().ok()).map(|m| m.len()).sum();
            if !files.is_empty() {
                out.push(Found { game: t.id, label: "Plugins that are switched off".into(), paths: vec![stock.join("plugins")], mods: files.len(), size, moves: true, likely: true, ..Default::default() });
            }
        }
    }
    out
}

/// What's in a folder someone chose. `game` is what it's for, when the folder doesn't say.
pub fn look(targets: &[Target], game: &str, dir: &Path) -> R<Vec<Found>> {
    // The tracks folder of a backup: the others are beside it.
    let up = dir.parent().filter(|up| dir.file_name().and_then(category).is_some() && holds_mods(up));
    let dir = up.unwrap_or(dir);
    let mut all = vec![];
    layouts(dir, targets, 4, &mut all);
    let known = on_drive(dir).into_iter().chain(in_home(dir)).map(|(_, p)| p).chain(in_prefix(dir));
    all.extend(known.flat_map(|p| targets.iter().flat_map(move |t| mods_of(&p, t.name))));
    let mut seen = BTreeSet::new();
    all.retain(|p| seen.insert(p.canonicalize().unwrap_or(p.clone())));
    // Those come along with the mods folder they belong to.
    let off: Vec<_> = all.iter().map(|p| disabled_root(p)).collect();
    all.retain(|p| !off.contains(p));

    let named = |p: &Path| targets.iter().find(|t| p.iter().any(|n| n.eq_ignore_ascii_case(t.name) || n.eq_ignore_ascii_case(t.exe))).map(|t| t.id);
    let label = format!("From {}", if dir.file_name().is_some() { file_name(dir) } else { dir.display().to_string() });
    let mut out = vec![];
    for t in targets {
        let paths: Vec<_> = all.iter().filter(|p| named(p).unwrap_or(game) == t.id).cloned().collect();
        if paths.is_empty() { continue }
        let found = found(t, label.clone(), paths, true)?;
        // Only the game's own mods folder, with nothing in it to do.
        if found.mods + found.had > 0 { out.push(found) }
    }
    let loose = pile(dir, 2, targets, &[&all[..], &off].concat());
    if !loose.is_empty() {
        let size = loose.iter().flat_map(|p| files_under(p)).filter_map(|f| f.metadata().ok()).map(|m| m.len()).sum();
        let id = targets.iter().map(|t| t.id).find(|id| *id == named(dir).unwrap_or(game)).ok_or("Unknown game")?;
        out.push(Found { game: id, label, mods: loose.len(), size, likely: all.is_empty(), paths: loose, loose: true, ..Default::default() });
    }
    if out.is_empty() && is_game(dir, targets) {
        return Err("That's a folder of the game itself. Install its plugins again: some need more than their own file.".into());
    }
    if out.is_empty() {
        let own = targets.iter().find(|t| t.mods.as_ref().is_some_and(|m| all.iter().any(|p| same(p, m))));
        return Err(own.map_or("There are no mods for these games in that folder".into(), |t| format!("That's the folder {} uses already, so its mods are in the list", t.name)));
    }
    Ok(out)
}

/// Whether it's the folder a game is installed in, or its plugins folder. The bikes, tracks and
/// plugins in there came with the game.
fn is_game(dir: &Path, targets: &[Target]) -> bool {
    let own = |f: &PathBuf| detect::any_ext(f, &["dlo", "dli"]) && game::is_stock(&format!("plugins/{}", file_name(f)));
    targets.iter().any(|t| resolve(dir, Path::new(&format!("{}.exe", t.exe))).is_file()) || children(dir).iter().any(own)
}

/// Mods folders at and below `dir`.
fn layouts(dir: &Path, targets: &[Target], depth: usize, out: &mut Vec<PathBuf>) {
    let game = is_game(dir, targets);
    if !game && holds_mods(dir) {
        return out.push(dir.to_path_buf());
    }
    if depth == 0 { return }
    for d in children(dir).into_iter().filter(|d| d.is_dir()) {
        let name = file_name(&d).to_lowercase();
        // Links can lead anywhere: Wine has one to the whole computer.
        if name.starts_with('.') || (name != "mods" && (game || d.is_symlink())) { continue }
        layouts(&d, targets, depth - 1, out);
    }
}

/// Downloads and unpacked mods in a folder, each one to be installed by itself.
fn pile(dir: &Path, depth: usize, targets: &[Target], skip: &[PathBuf]) -> Vec<PathBuf> {
    if skip.iter().any(|s| s == dir) || is_game(dir, targets) { return vec![] }
    if detect::is_mod(dir) { return vec![dir.to_path_buf()] }
    children(dir).into_iter().filter(|p| !p.is_symlink() && !file_name(p).starts_with('.')).flat_map(|p| {
        if !p.is_dir() { return if is_download(&p) { vec![p] } else { vec![] } }
        if depth > 0 { pile(&p, depth - 1, targets, skip) } else { vec![] }
    }).collect()
}

#[cfg(test)]
mod tests;
