use super::super::tests::tree;
use super::*;

/// MX Bikes with the mods folder that `tree` makes, and GP Bikes without one.
fn targets(t: &TempDir) -> [Target; 2] {
    [
        Target { id: "gp", name: "GP Bikes", exe: "gpbikes", mods: None, stock: None },
        Target { id: "mx", name: "MX Bikes", exe: "mxbikes", mods: Some(t.0.join("mods")), stock: Some(t.0.join("game")) },
    ]
}
fn files(t: &TempDir, below: &[&str]) -> Vec<String> {
    let all = files_under(&t.0).into_iter().map(|f| slashes(f.strip_prefix(&t.0).unwrap()));
    all.filter(|f| below.iter().any(|b| f.starts_with(b))).collect()
}
fn bring(t: &TempDir, from: &[&str]) -> Imported {
    bring_until(t, from, &|_, _, _| true)
}
/// One at a time: the app refuses a second import, and tests run side by side.
fn bring_until(t: &TempDir, from: &[&str], tell: &dyn Fn(&str, u64, u64) -> bool) -> Imported {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    let from: Vec<_> = from.iter().map(|f| t.0.join(f)).collect();
    run(&t.0.join("mods"), &from, tell).unwrap()
}
fn finds(t: &TempDir) -> Vec<(&'static str, String, usize, bool, bool)> {
    find(&targets(t), &t.0.join("home"), &[t.0.join("steam")], &[t.0.join("disk")]).into_iter().map(|f| (f.game, f.label, f.mods, f.moves, f.likely)).collect()
}

#[test]
fn names_others_give_what_is_off() {
    assert_eq!(plain("bikes/KTM.disabled/paints/a.pnt").as_deref(), Some("bikes/KTM/paints/a.pnt"));
    assert_eq!(plain("bikes/KTM.pkz.DISABLED").as_deref(), Some("bikes/KTM.pkz"));
    for same in ["bikes/KTM.pkz", "bikes/.disabled", "bikes/été", "bikes/disabled"] { assert_eq!(plain(same), None, "{same}"); }
    for off in ["mods_disabled (MX Bikes Manager)", "Disabled mods", "mods.off", "Unused"] { assert!(says_off(Path::new(off)), "{off}"); }
    for on in ["mods", "Offroad", "off road pack", "mods backup"] { assert!(!says_off(Path::new(on)), "{on}"); }
}

#[test]
fn mods_that_were_renamed_move_and_stay_off() {
    // How MX Bikes Mod Manager for Linux does it, and people by hand.
    let t = tree(&[
        "mods/bikes/KTM.pkz.disabled", "mods/bikes/KTM.disabled/paints/red.pnt", "mods/bikes/Honda.pkz", "mods/tracks/mx/Farm.disabled/Farm.map",
        "mods/tracks/mx/Farm.disabled/Farm.ini", "mods/tracks/mx/Hill.pkz.disabled", "mods/tracks/mx/Hill.pkz", "mods/rider/helmets/Fox.off/helmet.edf",
    ]);
    assert_eq!(finds(&t), [("mx", "Switched off by renaming".into(), 4, true, true)]);
    let out = bring(&t, &["mods"]);
    assert_eq!((out.got, out.had + out.kept.len(), out.errors), (4, 1, vec![]));
    assert_eq!(files(&t, &["mods"]), [
        "mods/bikes/Honda.pkz", "mods/tracks/mx/Hill.pkz", "mods/tracks/mx/Hill.pkz.disabled", // Hill is on, so the old one stays where it was
        "mods.disabled/bikes/KTM/paints/red.pnt", "mods.disabled/bikes/KTM.pkz", "mods.disabled/rider/helmets/Fox/helmet.edf",
        "mods.disabled/tracks/mx/Farm/Farm.ini", "mods.disabled/tracks/mx/Farm/Farm.map",
    ].to_vec().sorted_like(&t));
    assert!(!t.0.join("mods/bikes/KTM.disabled").exists() && t.0.join("mods/rider").exists());
    assert_eq!(finds(&t), []);
}

/// In the order the files are listed in, which isn't the order of the text.
trait Listed { fn sorted_like(self, t: &TempDir) -> Vec<String>; }
impl Listed for Vec<&str> {
    fn sorted_like(self, t: &TempDir) -> Vec<String> {
        let mut paths: Vec<_> = self.iter().map(|f| t.0.join(f)).collect();
        paths.sort();
        paths.iter().map(|p| slashes(p.strip_prefix(&t.0).unwrap())).collect()
    }
}

#[test]
fn what_coremx_switched_off_moves_too() {
    let store = "mods_disabled (MX Bikes Manager)";
    let t = tree(&[
        "mods/bikes/Honda.pkz", &format!("{store}/bikes/KTM.pkz"), &format!("{store}/tracks/Farm/Farm.map"),
        "game/mxbikes.exe", "game/plugins/proxy64.dlo", "game/plugins/hud.dlo.disabled", "game/plugins_disabled (CoreMX)/map64.dlo",
    ]);
    assert_eq!(finds(&t), [("mx", "Switched off in CoreMX".into(), 2, true, true), ("mx", "Plugins that are switched off".into(), 2, true, true)]);
    assert_eq!(bring(&t, &[store]).got, 2);
    assert_eq!(files(&t, &["mods"]), ["mods/bikes/Honda.pkz", "mods.disabled/bikes/KTM.pkz", "mods.disabled/tracks/Farm/Farm.map"]);
    assert!(!t.0.join(store).exists());

    let stock = t.0.join("game");
    assert_eq!(plugins(&stock).got, 2);
    let mut now: Vec<_> = game::list(&stock).into_iter().map(|p| (p.name, p.enabled)).collect();
    now.sort();
    assert_eq!(now, [("hud".to_owned(), false), ("map".to_owned(), false)]);
    assert!(!stock.join("plugins_disabled (CoreMX)").exists() && finds(&t).is_empty());
    game::set_enabled(&stock, "hud", true).unwrap();
    assert!(stock.join("plugins/hud.dlo").exists());
}

#[test]
fn other_copies_of_the_game_are_found_and_stay_how_they_are() {
    let docs = "Documents/PiBoSo/MX Bikes";
    let t = tree(&[
        "mods/bikes/Honda.pkz",
        &format!("home/Games/Heroic/Prefixes/default/MX/pfx/drive_c/users/steamuser/{docs}/mods/bikes/A.pkz"),
        &format!("home/.wine/drive_c/users/me/{docs}/mods/tracks/B.pkz"),
        &format!("home/{docs}/mods/tracks/C.pkz"),
        &format!("steam/steamapps/compatdata/3141592/pfx/drive_c/users/steamuser/{docs}/mods/bikes/D.pkz"),
        &format!("disk/Users/Me/OneDrive - Work/{docs}/mods/bikes/E.pkz"), &format!("disk/Users/Me/OneDrive - Work/{docs}/mods.disabled/bikes/F.pkz"),
        "disk/Users/Me/Documents/PiBoSo/GP Bikes/mods/bikes/G.pkz", "game/mxbikes.exe", "game/mods/bikes/H.pkz",
    ]);
    let windows = if cfg!(windows) { "From another Documents folder" } else { "From Windows" };
    let got = finds(&t);
    let want = [
        ("gp", windows, 1), ("mx", "From the folder the game is installed in", 1), ("mx", "From another Documents folder", 1), ("mx", "From Wine", 1),
        ("mx", "From Heroic", 1), ("mx", "From Steam", 1),
    ];
    for (game, label, n) in want { assert!(got.contains(&(game, label.into(), n, false, true)), "{label}: {got:?}"); }
    assert!(got.contains(&("mx", windows.into(), 2, false, true)), "{got:?}");

    let before = files(&t, &["disk"]);
    let out = bring(&t, &[&format!("disk/Users/Me/OneDrive - Work/{docs}/mods")]);
    assert_eq!((out.got, out.errors), (2, vec![]));
    assert_eq!(files(&t, &["mods"]), ["mods/bikes/E.pkz", "mods/bikes/Honda.pkz", "mods.disabled/bikes/F.pkz"]); // off there, off here
    assert_eq!(files(&t, &["disk"]), before);
}

#[test]
fn a_moved_mods_folder_is_followed() {
    let t = tree(&["home/.wine/drive_c/users/me/Documents/PiBoSo/MX Bikes/global.ini", "home/.wine/drive_c/my mods/bikes/A.pkz"]);
    fs::write(t.0.join("home/.wine/drive_c/users/me/Documents/PiBoSo/MX Bikes/global.ini"), "[mods]\nfolder=C:\\my mods\n").unwrap();
    let drive_c = t.0.join("home/.wine/drive_c");
    if cfg!(unix) { assert_eq!(mods_of(&drive_c.join("users/me/Documents/PiBoSo"), "MX Bikes"), [drive_c.join("my mods")]); }
}

#[test]
fn what_is_here_already_stays() {
    let t = tree(&[
        "mods/bikes/Same.pkz", "mods/tracks/sorted/Farm.pkz", "mods/tracks/Hill/Hill.map", "mods/tracks/Hill/Hill.ini", "mods/bikes/KTM/paints/red.pnt",
        "old/mods/bikes/same.pkz", "old/mods/tracks/Hill.pkz", "old/mods/bikes/KTM.pkz", "old/mods/bikes/KTM/paints/red.pnt", "old/mods/bikes/KTM/paints/blue.pnt",
        "old/mods/tracks/readme.txt", "old/mods/tracks/Zipped.zip", "old/mods/tracks/sort/Farm.pkz",
    ]);
    fs::write(t.0.join("old/mods/bikes/same.pkz"), fs::read(t.0.join("mods/bikes/Same.pkz")).unwrap()).unwrap();
    fs::write(t.0.join("old/mods/tracks/sort/Farm.pkz"), fs::read(t.0.join("mods/tracks/sorted/Farm.pkz")).unwrap()).unwrap();
    fs::write(t.0.join("old/mods/bikes/KTM/paints/red.pnt"), "another red").unwrap();
    let out = bring(&t, &["old/mods"]);
    assert_eq!((out.got, out.had, out.kept, out.errors), (2, 2, vec!["red".to_owned(), "Hill".into()], vec![]));
    assert_eq!(files(&t, &["mods/bikes"]), ["mods/bikes/KTM/paints/blue.pnt", "mods/bikes/KTM/paints/red.pnt", "mods/bikes/KTM.pkz", "mods/bikes/Same.pkz"].to_vec().sorted_like(&t));
    assert_eq!(fs::read_to_string(t.0.join("mods/bikes/KTM/paints/red.pnt")).unwrap(), "mods/bikes/KTM/paints/red.pnt");
    // A second time there's nothing left to do.
    assert_eq!(bring(&t, &["old/mods"]).got, 0);
    assert!(!children(&t.0).iter().any(|p| file_name(p).starts_with(".baffle")));
}

#[test]
fn stopping_leaves_whole_mods() {
    let t = tree(&["old/mods/tracks/A/A.map", "old/mods/tracks/A/A.ini", "old/mods/tracks/B/B.ini", "old/mods/tracks/B/B.map"]);
    let calls = std::cell::Cell::new(0);
    let tell = |_: &str, done, total| { assert!(done <= total); calls.set(calls.get() + 1); calls.get() < 5 }; // in the middle of B
    let out = bring_until(&t, &["old/mods"], &tell);
    assert_eq!((out.got, out.stopped), (1, true));
    assert_eq!(files(&t, &["mods"]), ["mods/tracks/A/A.ini", "mods/tracks/A/A.map"]);
}

#[test]
fn folders_people_choose() {
    let t = tree(&[
        "mods/bikes/Honda.pkz",
        "backup/PiBoSo/MX Bikes/mods/bikes/A.pkz", "backup/PiBoSo/GP Bikes/mods/tracks/B.pkz", "backup/PiBoSo/MX Bikes/profiles/me/profile.ini",
        "usb/tracks/C.pkz", "usb/bikes/D.pkz",
        "store/Farm v2/mods/tracks/Farm/Farm.map", "store/Hill/Hill.map", "store/Hill/Hill.ini", "store/red.pnt", "store/notes.txt", // a folder for each mod, like JSGME's
        "one/One.map", "one/One.ini", "holiday/me.jpg", "holiday/misc/letters/mum.txt",
        "game/mxbikes.exe", "game/bikes.pkz", "game/bikes/stock.hrc", "game/plugins/proxy64.dlo", "game/plugins/hud64.dlo",
    ]);
    let pick = |dir: &str| look(&targets(&t), "mx", &t.0.join(dir)).map(|all| all.into_iter().map(|f| {
        let paths: Vec<_> = f.paths.iter().map(|p| slashes(p.strip_prefix(t.0.join(dir)).unwrap_or(p))).collect();
        (f.game, f.mods, f.loose, paths.join(" "))
    }).collect::<Vec<_>>());
    let (gp, mx) = (("gp", 1, false, "PiBoSo/GP Bikes/mods".to_owned()), ("mx", 1, false, "PiBoSo/MX Bikes/mods".to_owned()));
    assert_eq!(pick("backup").unwrap(), [gp, mx]);
    assert_eq!(pick("usb").unwrap(), [("mx", 2, false, String::new())]);
    assert_eq!(look(&targets(&t), "mx", &t.0.join("usb/tracks")).unwrap()[0].paths, [t.0.join("usb")]);
    assert_eq!(pick("store").unwrap(), [("mx", 1, false, "Farm v2/mods".to_owned()), ("mx", 2, true, "Hill red.pnt".to_owned())]);
    assert_eq!(pick("one").unwrap(), [("mx", 1, true, String::new())]);
    assert!(pick("holiday").unwrap_err().contains("no mods"));
    for own in ["game", "game/plugins"] { assert!(pick(own).unwrap_err().contains("the game itself"), "what came with the game isn't a mod"); }
    assert!(pick("mods").unwrap_err().contains("uses already"));
}

#[test]
fn folders_in_and_next_to_the_mods_folder() {
    let t = tree(&["mods/bikes/Honda.pkz", "mods/mods/tracks/A.pkz", "mods backup/bikes/B.pkz", "Disabled/bikes/C.pkz"]);
    let mut got = finds(&t);
    got.sort();
    assert_eq!(got, [
        ("mx", "From mods backup".into(), 1, false, false), ("mx", "In mods/mods, where the game doesn't look".into(), 1, true, true),
        ("mx", "Switched off, in Disabled".into(), 1, true, true),
    ]);
    assert_eq!(bring(&t, &["mods/mods", "Disabled", "mods backup"]).got, 3);
    assert_eq!(files(&t, &["mods"]), ["mods/bikes/B.pkz", "mods/bikes/Honda.pkz", "mods/tracks/A.pkz", "mods backup/bikes/B.pkz", "mods.disabled/bikes/C.pkz"].to_vec().sorted_like(&t));
}

#[test]
fn without_a_mods_folder_it_still_says_what_there_is() {
    let t = tree(&["old/PiBoSo/GP Bikes/mods/bikes/A.pkz", "old/PiBoSo/GP Bikes/mods/bikes/B.pkz.disabled"]);
    let found = look(&targets(&t), "mx", &t.0.join("old")).unwrap();
    assert_eq!((found[0].game, found[0].mods, found[0].moves), ("gp", 2, false));
}
