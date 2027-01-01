use super::*;
use std::sync::mpsc::channel;

/// A device with its own mods folder. Its user answers pairing questions with `says`.
struct Fake { dir: PathBuf, keys: Keys, says: bool, clients: Mutex<Vec<Peer>>, codes: Mutex<Vec<String>>, lock: Mutex<()>, served: Mutex<Vec<Served>> }

impl Device for Fake {
    fn keys(&self) -> Keys { self.keys.clone() }
    fn name(&self) -> String { self.dir.file_name().unwrap().to_string_lossy().into() }
    fn ask(&self, _: &str, code: &str) -> Receiver<bool> {
        self.codes.lock().unwrap().push(code.into());
        let (tx, rx) = channel();
        tx.send(self.says).unwrap();
        rx
    }
    fn asked(&self) {}
    fn client(&self, key: &str) -> Option<Peer> { self.clients.lock().unwrap().iter().find(|p| p.key == key).cloned() }
    fn add_client(&self, peer: Peer) { self.clients.lock().unwrap().push(peer) }
    fn games(&self) -> Vec<&'static str> { vec!["gp", "mx"] }
    fn folder(&self, game: &str) -> R<PathBuf> {
        let dir = self.dir.join(game);
        if dir.is_dir() { Ok(dir.join("mods")) } else { Err("none".into()) }
    }
    fn store(&self) -> PathBuf { self.dir.join("store") }
    fn syncing(&self) -> &Mutex<()> { &self.lock }
    fn served(&self, _: &str, served: Served) { self.served.lock().unwrap().push(served) }
}

struct Pair { root: PathBuf, pc: Arc<Fake>, deck: Arc<Fake>, host: Host }
impl Drop for Pair {
    fn drop(&mut self) { let _ = fs::remove_dir_all(&self.root); }
}

fn two(name: &str, pc_says: bool, deck_says: bool) -> Pair {
    let root = std::env::temp_dir().join(format!("baffle-link-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let fake = |n: &str, says| {
        fs::create_dir_all(root.join(n).join("gp")).unwrap();
        Arc::new(Fake { dir: root.join(n), keys: Keys::new().unwrap(), says, clients: Default::default(), codes: Default::default(), lock: Default::default(), served: Default::default() })
    };
    let (pc, deck) = (fake("pc", pc_says), fake("deck", deck_says));
    let host = Host::start(pc.clone(), 0).unwrap();
    Pair { pc, deck, host, root }
}

impl Pair {
    fn connect(&self) -> R<Peer> { pair(&*self.deck, &format!("127.0.0.1:{}", self.host.port)) }
    fn sync(&self, peer: &mut Peer) -> Synced {
        let out = sync(&*self.deck, peer, true, &|_| true).unwrap();
        // The host lets go of its lock a moment after we hang up.
        while self.pc.lock.try_lock().is_err() { thread::sleep(Duration::from_millis(5)) }
        out
    }
}
fn write(d: &Fake, file: &str, text: &str) {
    let f = d.dir.join("gp").join(file);
    fs::create_dir_all(f.parent().unwrap()).unwrap();
    fs::write(f, text).unwrap();
}
fn all(d: &Fake) -> Vec<String> {
    fn walk(dir: &Path, base: &Path, out: &mut Vec<String>) {
        for e in fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() { walk(&p, base, out) } else {
                let rel = p.strip_prefix(base).unwrap().display().to_string().replace('\\', "/"); // Windows
                out.push(format!("{rel}={}", fs::read_to_string(&p).unwrap()));
            }
        }
    }
    let (mut out, base) = (vec![], d.dir.join("gp"));
    walk(&base, &base, &mut out);
    out.sort();
    out
}

#[test]
fn pairing_needs_a_yes_from_both() {
    let p = two("yes", true, true);
    let peer = p.connect().unwrap();
    assert_eq!((peer.name.as_str(), &peer.key), ("pc", &p.pc.keys.public));
    assert_eq!(*p.pc.codes.lock().unwrap(), *p.deck.codes.lock().unwrap());
    assert!(p.pc.client(&p.deck.keys.public).is_some(), "the host knows it by the time pairing is done");

    for (name, pc, deck) in [("no-pc", false, true), ("no-deck", true, false)] {
        let p = two(name, pc, deck);
        assert!(p.connect().is_err(), "{name}");
        thread::sleep(Duration::from_millis(300));
        assert!(p.pc.clients.lock().unwrap().is_empty(), "{name}");
    }
}

#[test]
fn strangers_get_nothing() {
    let p = two("stranger", true, true);
    write(&p.pc, "mods/bikes/A.pkz", "a");
    let mut peer = Peer { key: p.pc.keys.public.clone(), name: "pc".into(), addr: format!("127.0.0.1:{}", p.host.port) };
    let e = sync(&*p.deck, &mut peer, true, &|_| true).unwrap_err();
    assert!(e.contains("doesn't know this device"), "{e}");
    // Something else at the address we know isn't taken for the host.
    peer.key = p.deck.keys.public.clone();
    assert!(sync(&*p.deck, &mut peer, true, &|_| true).unwrap_err().contains("Can't find"));
}

#[test]
fn both_end_up_the_same_and_stay_so() {
    let p = two("same", true, true);
    let mut peer = p.connect().unwrap();
    let big = "x".repeat(300_000); // more than one frame
    write(&p.pc, "mods/tracks/Assen/a.map", &big);
    write(&p.pc, "mods/tracks/Assen/a.ini", "pc");
    write(&p.pc, "mods.disabled/bikes/Off.pkz", "off");
    write(&p.pc, "mods/bikes/Empty.pkz", "");
    write(&p.deck, "mods/bikes/KTM/chassis.hrc", "deck");
    write(&p.deck, "mods/bikes/KTM/paints/red.pnt", "red");

    // The first time it only says what it would do.
    let out = sync(&*p.deck, &mut peer, false, &|_| true).unwrap();
    assert!(out.ask && out.games[0].got.len() == 3 && out.games[0].sent.len() == 2, "{out:?}");
    assert_eq!(all(&p.deck).len(), 2);
    while p.pc.lock.try_lock().is_err() { thread::sleep(Duration::from_millis(5)) }

    let out = p.sync(&mut peer);
    assert!(out.games[0].errors.is_empty(), "{out:?}");
    assert_eq!(all(&p.pc), all(&p.deck));
    assert_eq!(all(&p.deck).len(), 6, "{:?}", all(&p.deck));
    assert!(all(&p.deck).contains(&"mods.disabled/bikes/Off.pkz=off".into()));
    assert_eq!(p.pc.served.lock().unwrap()[0].got.len(), 2);

    // Deleted here, deleted there, changed here, and switched off, which is nobody else's business.
    fs::remove_dir_all(p.deck.dir.join("gp/mods/tracks/Assen")).unwrap();
    fs::remove_file(p.pc.dir.join("gp/mods/bikes/KTM/paints/red.pnt")).unwrap();
    write(&p.deck, "mods/bikes/KTM/chassis.hrc", "newer");
    crate::mods::set_enabled(&p.deck.dir.join("gp/mods"), "bikes/Empty.pkz", false).unwrap();
    let out = sync(&*p.deck, &mut peer, false, &|_| true).unwrap();
    assert!(!out.ask);
    let r = &out.games[0];
    assert_eq!((r.got.len(), &r.sent[..], &r.removed_here[..], &r.removed_there[..]), (0, &["KTM".into()][..], &["red".into()][..], &["Assen".into()][..]));
    assert_eq!(all(&p.pc), ["mods.disabled/bikes/Off.pkz=off", "mods/bikes/Empty.pkz=", "mods/bikes/KTM/chassis.hrc=newer"]);
    assert_eq!(all(&p.deck), ["mods.disabled/bikes/Empty.pkz=", "mods.disabled/bikes/Off.pkz=off", "mods/bikes/KTM/chassis.hrc=newer"]);
}

#[test]
fn mod_sets_go_both_ways() {
    let p = two("sets", true, true);
    let mut peer = p.connect().unwrap();
    write(&p.pc, "mods/bikes/A.pkz", "a");
    let file = |d: &Fake| crate::sets::file(&d.store(), "gp");
    let save = |d: &Fake, name: &str, on: bool| {
        crate::sets::update(&file(d), |s| { s.insert(name.into(), [("bikes/A.pkz".to_owned(), on)].into()); }).unwrap();
    };
    let names = |d: &Fake| crate::sets::read(&file(d)).unwrap().into_keys().collect::<Vec<_>>();

    save(&p.pc, "Race night", true);
    save(&p.deck, "Practice", false);
    let out = p.sync(&mut peer);
    assert!(out.games[0].sets && out.games[0].errors.is_empty(), "{out:?}");
    assert_eq!((names(&p.pc), names(&p.deck)), (vec!["Practice".into(), "Race night".into()], vec!["Practice".to_owned(), "Race night".to_owned()]));
    assert!(p.pc.served.lock().unwrap()[0].sets);

    // Deleted on one, changed on the other: both follow.
    crate::sets::update(&file(&p.deck), |s| { s.remove("Race night"); }).unwrap();
    save(&p.pc, "Practice", true);
    let out = p.sync(&mut peer);
    assert!(out.games[0].sets, "{out:?}");
    assert_eq!(names(&p.pc), ["Practice"]);
    assert_eq!(crate::sets::read(&file(&p.pc)).unwrap(), crate::sets::read(&file(&p.deck)).unwrap());
    assert!(!p.sync(&mut peer).games[0].sets);

    // A file that can't be read doesn't delete anything on the other one.
    fs::write(file(&p.deck), "half a fi").unwrap();
    let out = p.sync(&mut peer);
    assert!(out.games[0].errors[0].contains("mod sets"), "{out:?}");
    assert_eq!(names(&p.pc), ["Practice"]);
}

#[test]
fn an_empty_folder_deletes_nothing() {
    let p = two("empty", true, true);
    let mut peer = p.connect().unwrap();
    write(&p.pc, "mods/bikes/A.pkz", "a");
    p.sync(&mut peer);
    fs::remove_dir_all(p.pc.dir.join("gp/mods")).unwrap();
    assert!(sync(&*p.deck, &mut peer, false, &|_| true).unwrap().ask);
    while p.pc.lock.try_lock().is_err() { thread::sleep(Duration::from_millis(5)) }
    p.sync(&mut peer);
    assert_eq!(all(&p.pc), ["mods/bikes/A.pkz=a"]);
}

#[test]
fn stopping_halfway_leaves_no_half_mods() {
    let p = two("stop", true, true);
    let mut peer = p.connect().unwrap();
    write(&p.pc, "mods/bikes/A.pkz", "a");
    write(&p.pc, "mods/tracks/T/t.map", &"t".repeat(500_000));
    let stop = |g: Progress| g.checking || g.done < 200_000;
    assert_eq!(sync(&*p.deck, &mut peer, true, &stop).unwrap_err(), STOPPED);
    assert_eq!(all(&p.deck), ["mods/bikes/A.pkz=a"]);
    while p.pc.lock.try_lock().is_err() { thread::sleep(Duration::from_millis(5)) }
    p.sync(&mut peer);
    assert_eq!(all(&p.pc), all(&p.deck));
}

#[test]
fn a_host_is_found() {
    let p = two("find", true, true);
    let found = probe((Ipv4Addr::LOCALHOST, p.host.port).into(), "me", Duration::from_millis(400)).unwrap();
    assert_eq!((found.len(), &found[0].name, &found[0].key), (1, &"pc".to_string(), &p.pc.keys.public));
    assert!(found[0].addr.ends_with(&p.host.port.to_string()));
}
