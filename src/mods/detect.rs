//! Works out what is in an archive and where each file goes: the mods folder, or the folder the
//! game is installed in. Nothing in here changes a file.

use super::*;

pub const ARCHIVES: [&str; 3] = ["zip", "rar", "7z"];
/// Folders the games only read next to their .exe, not in the mods folder.
const GAME_DIRS: [&str; 5] = ["plugins", "ui", "effects", "series", "controllers"];
/// Folders that say what's in them, for archives that leave out the `rider` or `misc` around them.
const GROUPS: [(&str, &str); 7] = [
    ("helmets", "rider/helmets"), ("boots", "rider/boots"), ("protections", "rider/protections"), ("riders", "rider/riders"),
    ("helmetcams", "rider/helmetcams"), ("dashes", "misc/dashes"), ("stands", "misc/stands"),
];
/// Files that are always called the same, whatever the mod is called.
const SIGNATURES: [(&str, &str); 12] = [
    ("helmet.edf", "rider/helmets"), ("helmet.hrc", "rider/helmets"), ("boots.edf", "rider/boots"), ("left_boot.hrc", "rider/boots"),
    ("armour.hrc", "rider/protections"), ("neckbrace.hrc", "rider/protections"), ("rider.edf", "rider/riders"), ("rider.hrc", "rider/riders"),
    ("camera.hrc", "rider/helmetcams"), ("paddockstand.edf", "misc/stands"), ("rider_stand.anm", "rider/animations"), ("hud.cfg", "misc/dashes"),
];
/// Libraries a game picks up from its own folder before the system's. ReShade and the like use that.
const PROXIES: [&str; 9] = ["opengl32", "dxgi", "d3d9", "d3d11", "dinput8", "winmm", "version", "winhttp", "dsound"];
const PLUGIN: [&str; 2] = ["dlo", "dli"];
/// File types that hardly turn up outside these games' mods.
const OURS: [&str; 24] = [
    "pkz", "pnt", "edf", "hrc", "trh", "tyre", "engn", "geom", "map", "trp", "wss", "scl", "anm", "fnt", "frm", "amb", "lyt", "rdf", "tsc", "mnu",
    "tga", "wav", "dlo", "dli",
];
const OTHER_GAMES: [&str; 6] = ["pak", "ucas", "utoc", "unitypackage", "vpk", "bsa"];
/// Where files can go that nothing is known about. "game:" is the game's own folder.
const PLACES: [&str; 11] = [
    "game:plugins", "game:", "bikes", "tracks", "tyres", "rider/helmets", "rider/boots", "rider/protections", "rider/riders", "rider/animations", "misc",
];

#[derive(Default)]
pub struct Plan {
    /// (unpacked file, path below the mods folder)
    pub files: Vec<(PathBuf, PathBuf)>,
    /// (unpacked file, path below the game's own folder)
    pub game: Vec<(PathBuf, PathBuf)>,
    /// Track folders, which replace the old version whole.
    pub tracks: Vec<PathBuf>,
    pub ask: Option<Ask>,
    /// Files that nothing was done with.
    pub left: Vec<PathBuf>,
}

impl Plan {
    /// Sends what was going to `from`, a track's folder or .pkz, to `to`.
    pub fn move_track(&mut self, from: &Path, to: &Path) {
        let paths = self.files.iter_mut().map(|(_, dest)| dest).chain(&mut self.tracks);
        for path in paths {
            let Ok(rest) = path.strip_prefix(from) else { continue };
            // Joining nothing would add a slash.
            *path = if rest.as_os_str().is_empty() { to.to_path_buf() } else { to.join(rest) };
        }
    }
}

pub fn any_ext(p: &Path, exts: &[&str]) -> bool {
    exts.iter().any(|e| has_ext(p, e))
}
fn is_named(p: &Path, name: &str) -> bool {
    p.file_name().is_some_and(|n| n.eq_ignore_ascii_case(name))
}
fn is_ours(p: &Path) -> bool {
    any_ext(p, &OURS)
}
/// Something to read, not something the game loads.
fn is_paper(p: &Path) -> bool {
    is_doc(p) || (p.extension().is_none() && ["license", "licence", "readme", "changelog", "credits"].iter().any(|n| is_named(p, n)))
}
fn is_proxy(p: &Path) -> bool {
    has_ext(p, "dll") && PROXIES.iter().any(|n| stem(p).eq_ignore_ascii_case(n))
}

/// "1794501261-projectgpb2-v2" is how gpb-mods.com names a download. The number means nothing.
pub fn clean(name: &str) -> &str {
    match name.split_once(['-', '_']) {
        Some((n, rest)) if n.len() >= 9 && n.bytes().all(|b| b.is_ascii_digit()) && !rest.is_empty() => rest,
        _ => name,
    }
}

/// Whether a list of files is worth offering as a mod.
pub fn looks_like_mod(names: &str) -> bool {
    names.lines().map(Path::new).any(|p| any_ext(p, &ARCHIVES) || is_mod_file(p) || is_proxy(p))
}
/// A file that only these games' mods have.
pub fn is_mod_file(p: &Path) -> bool {
    is_ours(p) && !any_ext(p, &["wav", "tga", "map"])
}
/// Whether a folder is one mod, by the files directly in it. With downloads among them it isn't.
pub fn is_mod(dir: &Path) -> bool {
    let files: Vec<_> = children(dir).into_iter().filter(|p| p.is_file()).collect();
    content(dir, &files.iter().collect::<Vec<_>>()).is_some() && !files.iter().any(|f| any_ext(f, &ARCHIVES) || has_ext(f, "pkz"))
}

enum Root { Mods, Game }

/// What a folder is by its name, and where it goes.
fn layout(d: &Path, files: &[PathBuf], dirs: &[PathBuf]) -> Option<(Root, String)> {
    let name = d.file_name()?.to_str()?.to_ascii_lowercase();
    let holds = |test: &dyn Fn(&Path) -> bool| files.iter().any(|f| f.starts_with(d) && test(f));
    let config = |f: &Path| is_ours(f) || any_ext(f, &["ini", "cfg"]);
    if name == "plugins" {
        return holds(&|f| any_ext(f, &PLUGIN)).then(|| (Root::Game, name));
    }
    if GAME_DIRS.contains(&name.as_str()) {
        let ok = if matches!(name.as_str(), "series" | "controllers") { holds(&config) } else { holds(&is_ours) };
        return ok.then_some((Root::Game, name));
    }
    let cat = category(OsStr::new(&name))?;
    if cat != "misc" {
        return holds(&config).then(|| (Root::Mods, cat.into()));
    }
    // `misc` next to `ui` is a pack for the game's own folder. Next to bikes and such it's a mod.
    let beside = |n: &str| dirs.iter().any(|s| s.parent() == d.parent() && is_named(s, n));
    let game = beside("ui") && !["bikes", "tracks", "tyres", "rider"].iter().any(|n| beside(n)) && !d.parent().is_some_and(|p| is_named(p, "mods"));
    holds(&is_ours).then(|| (if game { Root::Game } else { Root::Mods }, name))
}

/// What a folder is by the files in it.
fn content(d: &Path, own: &[&PathBuf]) -> Option<(Root, String)> {
    let has = |ext: &str| own.iter().any(|f| has_ext(f, ext));
    let mods = |cat: &str| Some((Root::Mods, cat.to_owned()));
    if own.iter().any(|f| any_ext(f, &PLUGIN)) { return Some((Root::Game, "plugins".into())) }
    if own.iter().any(|f| is_proxy(f)) { return Some((Root::Game, String::new())) }
    if is_named(d, "reshade-shaders") { return Some((Root::Game, "reshade-shaders".into())) }
    if has("map") && (has("ini") || has("trp")) { return mods("tracks") }
    if has("hrc") && has("engn") { return mods("bikes") }
    if has("tyre") { return mods("tyres") }
    if let Some((_, cat)) = SIGNATURES.iter().find(|(n, _)| own.iter().any(|f| is_named(f, n))) { return mods(cat) }
    let group = d.parent().and_then(group)?;
    own.iter().any(|f| is_ours(f) && !any_ext(f, &["pkz", "pnt"])).then(|| (Root::Mods, group.to_owned()))
}

fn group(d: &Path) -> Option<&'static str> {
    GROUPS.iter().find(|(n, _)| is_named(d, n)).map(|(_, g)| *g)
}

/// The game looks for "Foo/Foo.map" and "Foo/Foo.ini", so a folder that got another name on the way
/// goes back to the one its files have.
fn own_name(folder: String, cat: &str, own: &[&PathBuf]) -> String {
    let ext = match cat { "tracks" => "map", "misc/dashes" | "rider/animations" => return folder, _ => "ini" };
    let mut names: Vec<_> = own.iter().filter(|f| has_ext(f, ext)).map(|f| stem(f)).collect();
    if names.len() == 1 && !names[0].eq_ignore_ascii_case(&folder) { names.remove(0) } else { folder }
}

/// Files whose place is clear from the folders they're in.
fn sort(root: &Path, name: &str) -> Plan {
    // No links: a hostile archive could point one at your own files.
    let files: Vec<_> = files_under(root).into_iter().filter(|f| f.symlink_metadata().is_ok_and(|m| m.is_file())).collect();
    let mut dirs: Vec<PathBuf> = vec![root.to_path_buf()];
    dirs.extend(files.iter().flat_map(|f| f.ancestors().skip(1).take_while(|a| *a != root)).map(Path::to_path_buf));
    dirs.sort_by_key(|d| (d.components().count(), d.clone()));
    dirs.dedup();

    let mut plan = Plan::default();
    // Folders that are dealt with, and the ones in them that aren't.
    let mut taken: Vec<(&PathBuf, Vec<&PathBuf>)> = vec![];
    let mut claimed = BTreeSet::new();
    for d in &dirs {
        if taken.iter().any(|(t, except)| d.starts_with(t) && !except.iter().any(|e| d.starts_with(e))) {
            continue;
        }
        let by_name = if d == root { None } else { layout(d, &files, &dirs) };
        let named = by_name.is_some();
        let own: Vec<_> = files.iter().filter(|f| f.parent() == Some(d)).collect();
        let Some((to, place)) = by_name.or_else(|| content(d, &own)) else { continue };
        let folder = if d == root { clean(name).to_owned() } else { file_name(d) };
        // A plugin's folder can hold more than the plugin: a mods folder beside it, for one.
        let loose = !named && matches!(to, Root::Game);
        let except: Vec<_> = if !loose { vec![] } else {
            dirs.iter().filter(|c| c.parent() == Some(d) && (is_named(c, "mods") || layout(c, &files, &dirs).is_some())).collect()
        };
        let dest = match to {
            Root::Mods if !named => Path::new(&place).join(own_name(folder, &place, &own)),
            _ => PathBuf::from(&place),
        };
        for f in files.iter().filter(|f| f.starts_with(d) && !except.iter().any(|e| f.starts_with(e))) {
            claimed.insert(f.clone());
            if (named || loose) && f.parent() == Some(d) && is_paper(f) {
                continue;
            }
            let to_file = (f.clone(), dest.join(f.strip_prefix(d).unwrap()));
            match to { Root::Mods => plan.files.push(to_file), Root::Game => plan.game.push(to_file) }
        }
        if place == "tracks" && matches!(to, Root::Mods) {
            // Laid out like the mods folder, the tracks are somewhere below.
            let tracks = dirs.iter().filter(|t| t.starts_with(d) && (!named || t != &d)).filter(|t| {
                let has = |ext| files.iter().any(|f| f.parent() == Some(t) && has_ext(f, ext));
                has("map") && has("ini")
            });
            for t in tracks {
                let t = dest.join(t.strip_prefix(d).unwrap());
                if !plan.tracks.iter().any(|p| t.starts_with(p)) { plan.tracks.push(t) }
            }
        }
        taken.push((d, except));
    }
    plan.left = files.into_iter().filter(|f| !claimed.contains(f)).collect();
    plan
}

/// Archives inside this one that aren't part of a mod, so they are mods themselves.
pub fn nested(root: &Path, name: &str) -> Vec<PathBuf> {
    sort(root, name).left.into_iter().filter(|f| any_ext(f, &ARCHIVES)).collect()
}

pub fn plan(root: &Path, name: &str, answers: &Answers, stock: Option<&Path>, targets: impl Fn() -> Vec<String>) -> R<Plan> {
    let mut plan = sort(root, name);

    // Loose files: packages, paints, ReShade presets, and files the game has in its own folder.
    let (mut unknown_paints, mut unknown_packages, mut left) = (vec![], vec![], vec![]);
    let mut known = None;
    for f in std::mem::take(&mut plan.left) {
        let hint = f.ancestors().skip(1).take_while(|a| *a != root).find_map(group);
        let own = f.file_name().unwrap();
        let ours = stock.is_some_and(|s| s.join(own).is_file()) && any_ext(&f, &["pkz", "ini", "cfg"]);
        let preset = has_ext(&f, "ini") && fs::read(&f).is_ok_and(|b| String::from_utf8_lossy(&b).lines().any(|l| l.starts_with("Techniques=")));
        if ours || preset {
            plan.game.push((f.clone(), own.into()));
            continue;
        }
        let (answer, unknown) = if has_ext(&f, "pkz") {
            match package_kind(&f).or(hint) {
                Some(kind) => (Some(kind.to_owned()), &mut unknown_packages),
                None => (answers.package.clone(), &mut unknown_packages),
            }
        } else if has_ext(&f, "pnt") {
            // "<bike>/paints/foo.pnt" names its target when that bike is installed.
            let kind = f.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_lowercase());
            let owner = f.parent().and_then(|p| p.parent()).filter(|p| p.starts_with(root)).map(file_name);
            let known: &Vec<String> = known.get_or_insert_with(&targets);
            let to = owner.zip(kind).and_then(|(o, k)| known.iter().find(|t| {
                let mut parts = t.rsplit('/');
                parts.next() == Some(&k) && parts.next().is_some_and(|n| n.eq_ignore_ascii_case(&o))
            }).cloned());
            (to.or(answers.paint.clone()), &mut unknown_paints)
        } else {
            left.push(f);
            continue;
        };
        match answer {
            None => unknown.push(f),
            Some(to) if to.is_empty() => left.push(f), // they chose to leave it out
            Some(to) => plan.files.push((f.clone(), in_mods(&to)?.join(own))),
        }
    }
    let found = !plan.files.is_empty() || !plan.game.is_empty();
    let names = |files: &[PathBuf]| files.iter().map(|f| file_name(f)).collect();
    if !unknown_packages.is_empty() {
        let options = PACKAGE_TARGETS.map(String::from).to_vec();
        plan.ask = Some(Ask { kind: "package", files: names(&unknown_packages), options, skip: found });
        return Ok(plan);
    }
    if !unknown_paints.is_empty() {
        let mut options = known.unwrap_or_default();
        // All for helmets, or all for bikes: then only those are worth showing.
        let kinds: BTreeSet<_> = unknown_paints.iter().map(|f| paint_kind(f)).collect();
        if let (1, Some(Some(kind))) = (kinds.len(), kinds.first()) && options.iter().any(|o| o.starts_with(kind)) {
            options.retain(|o| o.starts_with(kind));
        }
        plan.ask = Some(Ask { kind: "paint", files: names(&unknown_paints), options, skip: found });
        return Ok(plan);
    }

    if !found {
        left.retain(|f| !is_paper(f));
        if left.is_empty() {
            return Err("There's no mod in it, only things to read".into());
        }
        if left.iter().any(|f| any_ext(f, &OTHER_GAMES)) {
            return Err("This is a mod for a different game".into());
        }
        let Some(place) = &answers.place else {
            plan.ask = Some(Ask { kind: "place", files: names(&left), options: PLACES.map(String::from).to_vec(), skip: false });
            return Ok(plan);
        };
        put_as_is(&mut plan, root, clean(name), std::mem::take(&mut left), place)?;
    }
    if let Some(ask) = variants(&mut plan, root, &answers.variants)? {
        plan.ask = Some(ask);
    }
    plan.left = left;
    plan.left.retain(|f| !is_paper(f));
    let exe = plan.game.iter().find(|(_, to)| has_ext(to, "exe") && stock.is_some_and(|s| resolve(s, to).is_file()));
    if let Some((_, to)) = exe {
        return Err(format!("It wants to replace {}, which Baffle doesn't do", slashes(to)));
    }
    Ok(plan)
}

fn in_mods(place: &str) -> R<PathBuf> {
    let to = PathBuf::from(place);
    let ok = to.components().all(|c| matches!(c, Component::Normal(_))) && to.iter().next().and_then(category).is_some();
    ok.then_some(to).ok_or_else(|| "That isn't a place mods can go".into())
}

/// Nobody knows what it is, but the user knows where it goes.
fn put_as_is(plan: &mut Plan, root: &Path, name: &str, files: Vec<PathBuf>, place: &str) -> R<()> {
    // A folder around everything is only wrapping.
    let mut base = root.to_path_buf();
    while let [only] = &children(&base)[..] && only.is_dir() {
        base = only.clone();
    }
    let rel = |f: &PathBuf| f.strip_prefix(&base).unwrap_or(f).to_path_buf();
    if let Some(dir) = place.strip_prefix("game:") {
        if !PLACES.contains(&place) {
            return Err("That isn't a place mods can go".into());
        }
        plan.game = files.iter().map(|f| (f.clone(), Path::new(dir).join(rel(f)))).collect();
        return Ok(());
    }
    let mut to = in_mods(place)?;
    if files.len() > 1 {
        to.push(if base == root { name.to_owned() } else { file_name(&base) });
    }
    plan.files = files.iter().map(|f| (f.clone(), to.join(rel(f)))).collect();
    Ok(())
}

/// "HD/Foo" and "Low/Foo" can't both be installed. Drops the ones that weren't chosen, or asks.
fn variants(plan: &mut Plan, root: &Path, chosen: &[String]) -> R<Option<Ask>> {
    let rel = |p: &Path| slashes(p.strip_prefix(root).unwrap_or(p));
    loop {
        let mut seen = BTreeMap::new();
        let (mut twin, mut same) = (None, BTreeSet::new());
        for (game, (from, to)) in plan.files.iter().map(|f| (false, f)).chain(plan.game.iter().map(|f| (true, f))) {
            let first = seen.entry((game, slashes(to).to_lowercase())).or_insert(from);
            if *first == from {
                continue;
            }
            if equal(first, from) { same.insert(from.clone()); } else { twin = Some(((*first).clone(), from.clone())); break }
        }
        plan.files.retain(|(f, _)| !same.contains(f));
        plan.game.retain(|(f, _)| !same.contains(f));
        let Some((a, b)) = twin else { return Ok(None) };
        let common = a.ancestors().find(|p| b.starts_with(p)).unwrap_or(root).to_path_buf();
        let branch = |f: &Path| f.strip_prefix(&common).ok()?.iter().next().map(|n| common.join(n));
        let (a, b) = (branch(&a), branch(&b));
        // The others beside them that hold a version of the same thing.
        let all: Vec<_> = plan.files.iter().chain(&plan.game).collect();
        let places = |dir: &PathBuf| -> BTreeSet<_> { all.iter().filter(|(f, _)| f.starts_with(dir)).map(|(_, to)| slashes(to).to_lowercase()).collect() };
        let twins: BTreeSet<_> = [&a, &b].into_iter().flatten().flat_map(&places).collect();
        let options: BTreeSet<_> = all.iter().filter_map(|(f, _)| branch(f)).filter(|d| !places(d).is_disjoint(&twins)).collect();
        let Some(keep) = options.iter().find(|o| chosen.contains(&rel(o))) else {
            return Ok(Some(Ask { kind: "variant", files: vec![], options: options.iter().map(|o| rel(o)).collect(), skip: false }));
        };
        let drop = |f: &Path| options.iter().any(|o| o != keep && f.starts_with(o));
        plan.files.retain(|(f, _)| !drop(f));
        plan.game.retain(|(f, _)| !drop(f));
    }
}

fn equal(a: &Path, b: &Path) -> bool {
    let size = |p: &Path| p.metadata().map(|m| m.len()).ok();
    size(a) == size(b) && matches!((fs::read(a), fs::read(b)), (Ok(a), Ok(b)) if a == b)
}

/// What a .pkz holds, or None if it is encrypted or nothing in it is recognised.
fn package_kind(pkz: &Path) -> Option<&'static str> {
    let names = Source::open(pkz)?.names();
    let any = |ext: &str| names.iter().any(|n| has_ext(Path::new(n), ext));
    if any("map") { return Some("tracks") }
    if any("engn") { return Some("bikes") }
    if any("tyre") { return Some("tyres") }
    SIGNATURES.iter().find(|(s, _)| names.iter().any(|n| is_named(Path::new(n), s))).map(|(_, cat)| *cat)
}

/// A .pnt is locked, but the name of its first texture isn't.
fn paint_kind(pnt: &Path) -> Option<&'static str> {
    let mut head = vec![];
    File::open(pnt).ok()?.take(140).read_to_end(&mut head).ok()?;
    if !head.starts_with(b"PNT\0") { return None }
    let head = String::from_utf8_lossy(head.get(104..)?).to_lowercase();
    if head.contains("helmet") { return Some("rider/helmets/") }
    ["livery", "cockpit", "glass", "frim", "rrim"].iter().any(|n| head.contains(n)).then_some("bikes/")
}
