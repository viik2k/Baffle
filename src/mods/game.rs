//! Mods in the folder the game is installed in: plugins, ReShade, replaced menus and sounds.
//!
//! Those lie between the game's own files, so Baffle writes down what it put there, in `.baffle` in
//! that folder. Files of the game that a mod replaces are kept there too, and go back when the mod
//! is switched off or removed.

use super::*;
use serde::Deserialize;

/// Where paths that belong here start, for the UI.
pub const PREFIX: &str = "game:";
const DIR: &str = ".baffle";
const OWN_PLUGINS: [&str; 4] = ["proxy64.dlo", "proxy_udp64.dlo", "telemetry64.dlo", "xinput64.dli"];

/// What one mod put into the game's folder.
#[derive(Serialize, Deserialize, Clone, Debug)]
struct Receipt {
    name: String,
    added: u64,
    files: Vec<Placed>,
    /// Folders that weren't there before. What the mod writes in them later goes with it.
    #[serde(default)]
    dirs: Vec<String>,
    /// Copied into the game by hand, and given a receipt when it was switched off.
    #[serde(default)]
    by_hand: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
struct Placed {
    /// Path below the game's folder, with forward slashes.
    rel: String,
    size: u64,
    /// Nanoseconds since 1970.
    modified: u64,
    /// SHA-256 as it was installed. A sync compares this, so settings that a plugin rewrites don't
    /// make it another version. Empty for what an older Baffle installed, until a sync fills it in.
    #[serde(default)]
    hash: String,
}

struct Mod {
    receipt: Receipt,
    enabled: bool,
    /// False for a plugin that someone copied in by hand.
    saved: bool,
}

impl Mod {
    fn id(&self) -> String {
        if self.saved { self.receipt.name.clone() } else { self.receipt.files[0].rel.clone() }
    }
    fn has(&self, rel: &str) -> bool {
        self.receipt.files.iter().any(|f| f.rel.eq_ignore_ascii_case(rel))
    }
    fn at(&self, stock: &Path, rel: &str) -> PathBuf {
        if self.enabled { resolve(stock, Path::new(rel)) } else { off(stock, &self.receipt.name).join(rel) }
    }
}

fn off(stock: &Path, name: &str) -> PathBuf {
    stock.join(DIR).join("off").join(name)
}
fn original(stock: &Path, rel: &str) -> PathBuf {
    stock.join(DIR).join("originals").join(rel.to_lowercase())
}
fn receipt_file(stock: &Path, name: &str) -> PathBuf {
    stock.join(DIR).join(format!("{name}.json"))
}
fn placed(rel: &str, path: &Path) -> Placed {
    let (size, modified) = sync::stamp(path).unwrap_or_default();
    Placed { rel: rel.to_owned(), size, modified, hash: String::new() }
}

/// Whether a file that's in the way came with the game.
pub fn is_stock(rel: &str) -> bool {
    match rel.to_lowercase().strip_prefix("plugins/") {
        Some(name) => OWN_PLUGINS.contains(&name),
        None => true,
    }
}

/// "ProjectGPB2_cam64.dlo" and "ProjectGPB2_core64.dlo" are ProjectGPB2. The same name for every
/// version, so a new one replaces the old one. Without a plugin it's what the archive is called.
pub fn name_of<'a>(files: impl Iterator<Item = &'a Path>, archive: &str) -> String {
    let stems: Vec<_> = files.filter(|f| detect::any_ext(f, &["dlo", "dli"])).map(stem).collect();
    let Some(first) = stems.first() else { return archive.to_owned() };
    let mut name = first.trim_end_matches("64").to_owned();
    for s in &stems {
        while !s.starts_with(&name) { name.pop(); }
    }
    // "_cam64" and "_core64" both start with a c, which isn't part of the name.
    let halfway = stems.iter().any(|s| s[name.len()..].starts_with(char::is_alphanumeric) && !s[name.len()..].starts_with("64"));
    if halfway && let Some(at) = name.rfind(['_', '-', '.', ' ']) { name.truncate(at) }
    let name = name.trim_end_matches(['_', '-', '.', ' ']);
    if name.chars().count() >= 3 { name.to_owned() } else { archive.to_owned() }
}

fn all(stock: &Path) -> Vec<Mod> {
    let mut out: Vec<Mod> = children(&stock.join(DIR)).iter().filter(|p| has_ext(p, "json")).filter_map(|p| {
        let receipt: Receipt = serde_json::from_slice(&fs::read(p).ok()?).ok()?;
        // It's a file anyone can write to, and what's in it is used as a path.
        let inside = |p: &str| !p.is_empty() && Path::new(p).components().all(|c| matches!(c, Component::Normal(_)));
        let ok = receipt.name == stem(p) && receipt.files.iter().map(|f| &f.rel).chain(&receipt.dirs).all(|p| inside(p));
        ok.then(|| Mod { enabled: !off(stock, &receipt.name).exists(), receipt, saved: true })
    }).filter(|m| m.receipt.files.iter().any(|f| m.at(stock, &f.rel).exists())).collect();

    let plugins = resolve(stock, Path::new("plugins"));
    let rel = |p: &Path| format!("plugins/{}", file_name(p));
    let by_hand = children(&plugins).into_iter()
        .filter(|p| detect::any_ext(p, &["dlo", "dli"]) && !is_stock(&rel(p)) && !out.iter().any(|m| m.enabled && m.has(&rel(p))))
        .map(|p| {
            let taken = |n: &str| out.iter().any(|m| m.receipt.name.eq_ignore_ascii_case(n));
            let name = Some(name_of(std::iter::once(p.as_path()), &stem(&p))).filter(|n| !taken(n)).unwrap_or_else(|| file_name(&p));
            let receipt = Receipt { name, added: since(&p), files: vec![placed(&rel(&p), &p)], dirs: vec![], by_hand: true };
            Mod { receipt, enabled: true, saved: false }
        }).collect::<Vec<_>>();
    out.extend(by_hand);
    out
}

/// By name, or by one of its files: a plugin copied in by hand has no name until it's switched off.
fn find(stock: &Path, id: &str) -> R<Mod> {
    all(stock).into_iter().find(|m| m.id() == id || m.has(id)).ok_or_else(|| format!("{id} is no longer there"))
}

pub fn list(stock: &Path) -> Vec<Item> {
    all(stock).into_iter().map(|m| {
        let main = main_file(&m);
        Item {
            rel: format!("{PREFIX}{}", m.id()),
            category: "plugins",
            target: None,
            enabled: m.enabled,
            size: m.receipt.files.iter().map(|f| f.size).sum(),
            added: m.receipt.added,
            meta: Meta::default(),
            launch: cfg!(target_os = "linux").then(|| launch_options(m.receipt.files.iter().map(|f| f.rel.as_str()))).flatten(),
            path: Some(match m.receipt.files.len() { 1 => main, n => format!("{main} and {} more", n - 1) }),
            name: m.receipt.name,
        }
    }).collect()
}

fn main_file(m: &Mod) -> String {
    let files = &m.receipt.files;
    files.iter().find(|f| detect::any_ext(Path::new(&f.rel), &["dlo", "dli", "dll"])).unwrap_or(&files[0]).rel.clone()
}

pub fn locate(stock: &Path, id: &str) -> R<PathBuf> {
    let m = find(stock, id)?;
    let files = std::iter::once(main_file(&m)).chain(m.receipt.files.iter().map(|f| f.rel.clone()));
    files.map(|f| m.at(stock, &f)).find(|p| p.exists()).ok_or_else(|| format!("{id} is no longer there"))
}

/// Proton uses its own copy of these libraries unless it's told to take the one in the game's folder.
pub fn launch_options<'a>(files: impl Iterator<Item = &'a str>) -> Option<String> {
    let dlls: Vec<_> = files.filter(|f| !f.contains('/') && has_ext(Path::new(f), "dll"))
        .map(|f| format!("{}=n,b", stem(Path::new(f)).to_lowercase())).collect();
    (!dlls.is_empty()).then(|| format!("WINEDLLOVERRIDES=\"{}\" %command%", dlls.join(";")))
}

// ---------------------------------------------------------------- changing things

/// Everything one change does, to be done in one go together with the mods folder's part.
pub struct Change {
    pub moves: Vec<(PathBuf, PathBuf)>,
    /// Where what's replaced goes on its way to the trash.
    pub bin: PathBuf,
    /// Files of the game that make way.
    pub originals: Vec<String>,
    fresh: TempDir,
    count: usize,
}

impl Change {
    fn new(stock: &Path, label: &str) -> R<Change> {
        let fresh = TempDir(stock.join(DIR).join("new"));
        let _ = fs::remove_dir_all(&fresh.0);
        fs::create_dir_all(&fresh.0).map_err(|e| format!("Can't write to the game's folder, {}: {e}", stock.display()))?;
        Ok(Change { moves: vec![], bin: bin(stock, label), originals: vec![], fresh, count: 0 })
    }
    fn toss(&mut self, from: PathBuf, rel: &str) {
        // Two versions of one file can end up here.
        self.count += 1;
        let to = Some(self.bin.join(rel)).filter(|t| !self.moves.iter().any(|(_, m)| m == t));
        self.moves.push((from, to.unwrap_or_else(|| self.bin.join(self.count.to_string()).join(rel))));
    }
    /// Makes room for a file of a mod.
    fn clear(&mut self, stock: &Path, rel: &str, at: PathBuf) {
        if !is_stock(rel) {
            return self.toss(at, rel);
        }
        let keep = original(stock, rel);
        if keep.exists() { self.toss(keep.clone(), rel) }
        self.moves.push((at, keep));
        self.originals.push(rel.to_owned());
    }
    fn save(&mut self, stock: &Path, r: &Receipt) -> R<()> {
        self.count += 1;
        let tmp = self.fresh.0.join(format!("receipt{}", self.count));
        fs::write(&tmp, serde_json::to_vec_pretty(r).unwrap()).map_err(|e| format!("Can't write to the game's folder: {e}"))?;
        self.moves.push((tmp, receipt_file(stock, &r.name)));
        Ok(())
    }
    /// Takes a file of a mod out, and brings back the game's own. If an update of the game has put
    /// a new one there, that one stays.
    fn take_out(&mut self, stock: &Path, f: &Placed, to: Option<PathBuf>) {
        let (at, keep) = (resolve(stock, Path::new(&f.rel)), original(stock, &f.rel));
        let ours = sync::stamp(&at).is_ok_and(|s| s == (f.size, f.modified));
        if keep.exists() && at.exists() && !ours {
            return self.toss(keep, &f.rel);
        }
        if at.exists() {
            match to { Some(to) => self.moves.push((at.clone(), to)), None => self.toss(at.clone(), &f.rel) }
        }
        if keep.exists() { self.moves.push((keep, at)) }
    }
}

/// What an install would land on, as the UI knows it.
pub fn conflicts(stock: &Path, name: &str, files: &[(PathBuf, PathBuf)]) -> Vec<String> {
    let all = all(stock);
    let mut out = BTreeSet::new();
    out.extend(all.iter().filter(|m| m.saved && m.receipt.name.eq_ignore_ascii_case(name)).map(|m| format!("{PREFIX}{}", m.id())));
    for (_, to) in files {
        let rel = slashes(to);
        if let Some(m) = all.iter().find(|m| m.enabled && m.has(&rel)) {
            out.insert(format!("{PREFIX}{}", m.id()));
        } else if !is_stock(&rel) && resolve(stock, to).exists() && !in_dirs(&all, name, &rel) {
            out.insert(rel);
        }
    }
    out.into_iter().collect()
}

/// Something the mod itself wrote earlier.
fn in_dirs(all: &[Mod], name: &str, rel: &str) -> bool {
    all.iter().filter(|m| m.receipt.name.eq_ignore_ascii_case(name)).flat_map(|m| &m.receipt.dirs).any(|d| Path::new(rel).starts_with(d))
}

/// Puts `files` in, in place of what `conflicts` found.
pub fn install(stock: &Path, name: &str, files: &[(PathBuf, PathBuf)], label: &str) -> R<Change> {
    let mut c = Change::new(stock, label)?;
    let mut all = all(stock);
    let files: Vec<_> = files.iter().map(|(from, to)| (from, slashes(resolve(stock, to).strip_prefix(stock).unwrap_or(to)))).collect();
    let new = |rel: &str| files.iter().any(|(_, r)| r.eq_ignore_ascii_case(rel));
    let mut r = Receipt { name: name.to_owned(), added: now(), files: vec![], dirs: vec![], by_hand: false };

    // The version that's here now.
    if let Some(i) = all.iter().position(|m| m.saved && m.receipt.name.eq_ignore_ascii_case(name)) {
        let old = all.remove(i);
        r.name = old.receipt.name.clone();
        r.dirs = old.receipt.dirs.clone();
        for f in &old.receipt.files {
            let at = old.at(stock, &f.rel);
            if old.enabled && !new(&f.rel) { c.take_out(stock, f, None) } else if at.exists() { c.toss(at, &f.rel) }
        }
        c.moves.push((receipt_file(stock, &r.name), c.bin.join("receipt.json")));
    }
    let gone: BTreeSet<_> = c.moves.iter().map(|(from, _)| from.clone()).collect();
    for (_, rel) in &files {
        let at = resolve(stock, Path::new(rel));
        if at.is_dir() {
            return Err(format!("{rel} is a folder in the game, and a file in this mod"));
        }
        if !at.exists() || gone.contains(&at) {
            continue;
        }
        // It's this mod's from now on, so the other one must not take it along when it goes.
        match all.iter_mut().find(|m| m.saved && m.enabled && m.has(rel)) {
            Some(other) => {
                c.toss(at, rel);
                other.receipt.files.retain(|f| !f.rel.eq_ignore_ascii_case(rel));
                let r = other.receipt.clone();
                let file = receipt_file(stock, &r.name);
                c.moves.retain(|(from, to)| from != &file && to != &file);
                c.toss(file, &format!("{}.json", r.name));
                if !r.files.is_empty() { c.save(stock, &r)? }
            }
            None => c.clear(stock, rel, at),
        }
    }
    for (n, (from, rel)) in files.iter().enumerate() {
        // Often another drive than the one it was unpacked on.
        let here = c.fresh.0.join(n.to_string());
        fs::rename(from, &here).or_else(|_| fs::copy(from, &here).map(|_| ())).map_err(|e| format!("Couldn't copy {rel} to the game's folder: {e}"))?;
        r.files.push(Placed { hash: sync::hash_file(&here).unwrap_or_default(), ..placed(rel, &here) });
        let top = Path::new(rel).ancestors().skip(1).filter(|a| !a.as_os_str().is_empty() && !stock.join(a).exists()).last();
        if let Some(top) = top.map(slashes) && !r.dirs.contains(&top) { r.dirs.push(top) }
        c.moves.push((here, stock.join(rel)));
    }
    let receipt = r.clone();
    c.save(stock, &receipt)?;
    Ok(c)
}

impl Change {
    /// Does it. Returns a note when what it replaced couldn't go to the trash.
    pub fn done(self, stock: &Path, also: Vec<(PathBuf, PathBuf)>, bins: Vec<PathBuf>) -> R<Option<String>> {
        let Change { mut moves, bin, fresh, .. } = self;
        moves.extend(also);
        let note = finish(&moves, bins.into_iter().chain([bin]).collect());
        drop(fresh);
        remove_empty(&stock.join(DIR));
        note
    }
}

pub fn set_enabled(stock: &Path, id: &str, enable: bool) -> R<()> {
    let m = find(stock, id)?;
    if m.enabled == enable {
        return Ok(());
    }
    let (name, away) = (&m.receipt.name, off(stock, &m.receipt.name));
    let mut c = Change::new(stock, &format!("Replaced by {name}"))?;
    if enable {
        let others: Vec<_> = all(stock).into_iter().filter(|o| o.saved && o.enabled).collect();
        for from in files_under(&away) {
            let rel = slashes(from.strip_prefix(&away).unwrap());
            if let Some(o) = others.iter().find(|o| o.has(&rel)) {
                return Err(format!("{} uses the same files. Switch that off first.", o.receipt.name));
            }
            let at = resolve(stock, Path::new(&rel));
            if at.exists() { c.clear(stock, &rel, at.clone()) }
            c.moves.push((from, at));
        }
    } else {
        for f in &m.receipt.files {
            c.take_out(stock, f, Some(away.join(&f.rel)));
        }
        if !m.saved { c.save(stock, &m.receipt)? }
    }
    c.done(stock, vec![], vec![])?;
    remove_empty(&away);
    tidy(stock, &m);
    Ok(())
}

/// What `remove` took out of a game's folder since the start, by game folder and mod.
static REMOVED: Mutex<BTreeMap<(PathBuf, String), Removal>> = Mutex::new(BTreeMap::new());

struct Removal {
    /// The folder with what was taken out, on its way to the trash.
    bin: PathBuf,
    /// Everything that was moved, the game's own files going back included.
    moves: Moves,
}

fn removed() -> MutexGuard<'static, BTreeMap<(PathBuf, String), Removal>> {
    REMOVED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Returns whether `restore` can bring it back.
pub fn remove(stock: &Path, id: &str) -> R<bool> {
    let m = find(stock, id)?;
    let mut c = Change::new(stock, &m.receipt.name)?;
    for f in &m.receipt.files {
        if m.enabled { c.take_out(stock, f, None) } else {
            let at = m.at(stock, &f.rel);
            if at.exists() { c.toss(at, &f.rel) }
        }
    }
    if m.saved {
        let file = receipt_file(stock, &m.receipt.name);
        c.toss(file, "receipt.json");
    }
    // Settings and logs the mod wrote, but nothing that another mod put in the same folder.
    let others: Vec<_> = all(stock).into_iter().filter(|o| o.id() != m.id()).collect();
    for f in m.receipt.dirs.iter().flat_map(|d| files_under(&resolve(stock, Path::new(d)))) {
        let rel = slashes(f.strip_prefix(stock).unwrap_or(&f));
        let theirs = |o: &Mod| o.enabled && (o.has(&rel) || o.receipt.dirs.iter().any(|d| !m.receipt.dirs.contains(d) && Path::new(&rel).starts_with(d)));
        if !others.iter().any(theirs) && !c.moves.iter().any(|(from, _)| *from == f) { c.toss(f, &rel) }
    }
    let Change { moves, bin, fresh, .. } = c;
    commit(&moves)?;
    drop(fresh);
    remove_empty(&off(stock, &m.receipt.name));
    tidy(stock, &m);
    remove_empty(&stock.join(DIR));
    // When the trash won't have it, it stays in the folder, and comes back from there.
    let restorable = discard(&bin).unwrap_or(true);
    removed().insert((stock.to_path_buf(), id.to_owned()), Removal { bin, moves });
    Ok(restorable)
}

/// Undoes `remove`.
pub fn restore(stock: &Path, id: &str) -> R<()> {
    let key = (stock.to_path_buf(), id.to_owned());
    let removal = removed().remove(&key).ok_or_else(|| format!("{id} is no longer in the trash"))?;
    // Another install may have taken its place. A file of the game that went back there is expected.
    let went_back = |p: &PathBuf| removal.moves.iter().any(|(_, to)| to == p);
    if removal.moves.iter().any(|(from, _)| from.symlink_metadata().is_ok() && !went_back(from)) {
        return Err(format!("There's a new {id} now, so the old one stays in the trash"));
    }
    if !removal.bin.exists() {
        bring_back(&removal.bin).unwrap_or_else(|| Err(format!("{id} is no longer in the trash")))?;
    }
    let back: Moves = removal.moves.iter().rev().map(|(from, to)| (to.clone(), from.clone())).collect();
    // Nothing moved if this fails, so what was taken out goes to the trash again, not left lying here.
    commit(&back).inspect_err(|_| { let _ = discard(&removal.bin); })?;
    remove_empty(&removal.bin);
    Ok(())
}

/// Folders the mod brought that are empty now.
fn tidy(stock: &Path, m: &Mod) {
    for d in &m.receipt.dirs {
        remove_empty(&resolve(stock, Path::new(d)));
    }
}

// ---------------------------------------------------------------- syncing

/// Tells this game folder from a reinstalled one. A sync only takes a missing mod as deleted when
/// the folder is still the one it saw last time.
pub fn folder_id(stock: &Path) -> String {
    let file = stock.join(DIR).join("id");
    fs::read_to_string(&file).ok().filter(|id| !id.is_empty()).unwrap_or_else(|| {
        let made = std::time::SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        let id = format!("{made:x}");
        let _ = fs::create_dir_all(stock.join(DIR));
        let _ = fs::write(&file, &id);
        id
    })
}

/// A mod on its way to another device. `unit` has each file as it is now, `installed` the hash
/// each had when it was installed, which is what versions are compared by.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Parcel {
    pub unit: sync::Unit,
    pub installed: Vec<String>,
}

impl Parcel {
    /// The same as the digest of this mod in `units`.
    pub fn version(&self) -> String {
        let mut unit = self.unit.clone();
        unit.files.iter_mut().zip(&self.installed).for_each(|(f, hash)| f.hash = hash.clone());
        unit.digest()
    }

    /// What another device sends is checked before any of it is used as a path.
    pub fn check(&self) -> R<()> {
        let mut seen = BTreeSet::new();
        let place = |rel: &str| {
            let parts: Vec<_> = rel.split('/').collect();
            parts.iter().all(|p| sync::portable_name(p)) && !parts[0].eq_ignore_ascii_case(DIR)
        };
        let ok = sync::portable_name(&self.unit.rel) && !self.unit.rel.starts_with('.')
            && !self.unit.files.is_empty() && self.unit.files.len() == self.installed.len()
            && self.unit.files.iter().all(|f| place(&f.rel) && seen.insert(f.rel.to_lowercase()));
        ok.then_some(()).ok_or_else(|| format!("{:?} isn't a mod Baffle can take", self.unit.rel))
    }
}

/// The mods Baffle put in the game's folder, by lowercase name. Plugins copied in by hand stay
/// where they are, even once switching one off has given it a receipt.
pub fn units(stock: &Path) -> sync::Units {
    all(stock).into_iter().filter(|m| m.saved && !m.receipt.by_hand).map(|mut m| {
        let paths: Vec<_> = m.receipt.files.iter().map(|f| m.at(stock, &f.rel)).collect();
        let mut learned = false;
        for (f, path) in m.receipt.files.iter_mut().zip(&paths).filter(|(f, _)| f.hash.is_empty()) {
            let Ok(hash) = sync::hash_file(path) else { continue };
            f.hash = hash;
            learned = true;
        }
        if learned {
            let _ = write_receipt(stock, &m.receipt);
        }
        let files = m.receipt.files.iter().zip(paths).map(|(f, path)| sync::Entry::new(f.rel.clone(), f.size, f.hash.clone(), path)).collect();
        (m.receipt.name.to_lowercase(), sync::Unit { rel: m.receipt.name, enabled: m.enabled, files })
    }).collect()
}

fn write_receipt(stock: &Path, r: &Receipt) -> std::io::Result<()> {
    let file = receipt_file(stock, &r.name);
    let new = file.with_extension("new");
    fs::write(&new, serde_json::to_vec_pretty(r)?)?;
    fs::rename(new, file)
}

/// The files of a mod as they are now, ready to send.
pub fn parcel(stock: &Path, key: &str) -> R<Parcel> {
    let mut unit = units(stock).remove(key).ok_or_else(|| format!("{key} is no longer there"))?;
    let installed = unit.files.iter().map(|f| f.hash.clone()).collect();
    for f in &mut unit.files {
        let missing = |_| format!("{} is missing {}. Install it again.", unit.rel, f.rel);
        f.size = sync::stamp(&f.path).map_err(missing)?.0;
        f.hash = sync::hash_file(&f.path).map_err(missing)?;
    }
    Ok(Parcel { unit, installed })
}

/// Puts a mod from another device in place, from files in `stage` that are complete and checked.
/// `was` is the version that was here when the two were compared. Returns what the user should
/// know about it.
pub fn receive(stock: &Path, parcel: &Parcel, stage: &sync::Staging, was: Option<&str>) -> R<Option<String>> {
    parcel.check()?;
    let _lock = busy();
    let name = &parcel.unit.rel;
    let old = units(stock).remove(&name.to_lowercase());
    if old.as_ref().map(sync::Unit::digest).as_deref() != was {
        return Err(format!("{name} was changed during the sync. The next one picks it up."));
    }
    let files: Vec<_> = parcel.unit.files.iter().enumerate().map(|(n, f)| (stage.file(n), PathBuf::from(&f.rel))).collect();
    let ours = |rel: &str| old.iter().flat_map(|o| &o.files).any(|f| f.rel.eq_ignore_ascii_case(rel));
    if let Some(rel) = files.iter().map(|(_, to)| slashes(to)).find(|rel| has_ext(Path::new(rel), "exe") && !ours(rel) && resolve(stock, Path::new(rel)).exists()) {
        return Err(format!("{name} wants to replace {rel}, which Baffle doesn't do"));
    }
    // Only the version it replaces may be in the way. Anything else is for the user to sort out.
    let own = old.as_ref().map(|o| format!("{PREFIX}{}", o.rel));
    if let Some(other) = conflicts(stock, name, &files).into_iter().find(|c| !own.as_ref().is_some_and(|own| c.eq_ignore_ascii_case(own))) {
        let other = other.strip_prefix(PREFIX).unwrap_or(&other);
        return Err(format!("{name} clashes with {other}, which is already here. Install it by hand."));
    }
    // On or off is up to this device. A mod that's new here starts the way it is on the other one.
    let enabled = old.as_ref().map_or(parcel.unit.enabled, |o| o.enabled);
    let change = install(stock, name, &files, &format!("Replaced by sync, {name}"))?;
    let mut notes = vec![];
    if !change.originals.is_empty() {
        notes.push(format!("{name} replaces {} of the game's own files. Switch it off to get them back.", change.originals.len()));
    }
    notes.extend(change.done(stock, vec![], vec![])?);

    // Remember what the other device compares by, not what the files are today.
    let mut m = find(stock, old.as_ref().map_or(name, |o| &o.rel))?;
    for (f, hash) in parcel.unit.files.iter().zip(&parcel.installed) {
        if let Some(placed) = m.receipt.files.iter_mut().find(|p| p.rel.eq_ignore_ascii_case(&f.rel)) {
            placed.hash = hash.clone();
        }
    }
    write_receipt(stock, &m.receipt).map_err(|e| format!("Can't write to the game's folder: {e}"))?;
    if !enabled {
        set_enabled(stock, &m.receipt.name, false)?;
    }
    Ok((!notes.is_empty()).then(|| notes.join("\n")))
}

/// Takes out a mod that was deleted on the other device, if it's still the version it was.
pub fn delete(stock: &Path, key: &str, was: &str) -> R<()> {
    let _lock = busy();
    let unit = units(stock).remove(key).ok_or_else(|| format!("{key} is no longer there"))?;
    if unit.digest() != was {
        return Err(format!("{} was changed during the sync. The next one picks it up.", unit.rel));
    }
    remove(stock, &unit.rel).map(|_| ())
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}
