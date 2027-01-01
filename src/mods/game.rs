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
}

#[derive(Serialize, Deserialize, Clone, Debug)]
struct Placed {
    /// Path below the game's folder, with forward slashes.
    rel: String,
    size: u64,
    /// Nanoseconds since 1970.
    modified: u64,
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
    Placed { rel: rel.to_owned(), size, modified }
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
            let receipt = Receipt { name, added: since(&p), files: vec![placed(&rel(&p), &p)], dirs: vec![] };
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
    let mut r = Receipt { name: name.to_owned(), added: now(), files: vec![], dirs: vec![] };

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
        r.files.push(placed(rel, &here));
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

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}
