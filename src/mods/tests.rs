use super::*;
use std::sync::atomic::{AtomicU32, Ordering};

static N: AtomicU32 = AtomicU32::new(0);

/// A scratch folder holding `files`, each containing its own path.
pub fn tree(files: &[&str]) -> TempDir {
    let n = N.fetch_add(1, Ordering::Relaxed);
    let t = TempDir(std::env::temp_dir().join(format!("baffle-test-{}-{n}", std::process::id())));
    add(&t.0, files, "");
    fs::create_dir_all(t.0.join("mods")).unwrap();
    t
}
fn add(base: &Path, files: &[&str], suffix: &str) {
    for f in files {
        let p = base.join(f);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, format!("{f}{suffix}")).unwrap();
    }
}
/// Zips `files` as `name` and returns its path.
fn archive(t: &TempDir, name: &str, files: &[&str]) -> PathBuf {
    let from = tree(files);
    let _ = fs::remove_dir(from.0.join("mods"));
    let zip = t.0.join(name);
    bsdtar(&["-a".as_ref(), "-cf".as_ref(), zip.as_os_str(), "-C".as_ref(), from.0.as_os_str(), ".".as_ref()]).unwrap();
    zip
}
fn all(t: &TempDir) -> Vec<String> {
    files_under(&t.0).iter().map(|f| slashes(f.strip_prefix(&t.0).unwrap()))
        .filter(|f| f.starts_with("mods")).collect()
}
/// Locked like in the app: all installs share what's kept unpacked for a question.
fn put(t: &TempDir, src: &Path, a: Answers) -> R<Outcome> {
    let _lock = busy();
    install(&t.0.join("mods"), None, src, &a)
}
fn rels(t: &TempDir) -> Vec<(String, &'static str, bool)> {
    let mut v: Vec<_> = list(&t.0.join("mods")).into_iter().map(|i| (i.rel, i.category, i.enabled)).collect();
    v.sort();
    v
}

#[test]
fn lists_mods_not_the_folders_that_group_them() {
    let t = tree(&[
        "mods/tracks/JS7/a.map", "mods/tracks/JS7/a.ini", "mods/tracks/JS7/SXN/SXN.ini", // one track, two layouts
        "mods/tracks/motocross/farm14.pkz", "mods/tracks/motocross/readme.txt",
        "mods/bikes/KTM.pkz", "mods/bikes/KTM/paints/red.pnt",
        "mods/bikes/Loose/chassis.hrc", "mods/bikes/Loose/paints/blue.pnt",
        "mods/rider/helmets/Fox/helmet.edf", "mods/rider/riders/default_mx/paints/kit.pnt",
        "mods.disabled/bikes/Off.pkz",
    ]);
    let got = rels(&t);
    let want = [
        ("bikes/KTM.pkz", "bikes", true), ("bikes/KTM/paints/red.pnt", "paints", true),
        ("bikes/Loose", "bikes", true), ("bikes/Loose/paints/blue.pnt", "paints", true),
        ("bikes/Off.pkz", "bikes", false),
        ("rider/helmets/Fox", "rider", true), ("rider/riders/default_mx/paints/kit.pnt", "paints", true),
        ("tracks/JS7", "tracks", true), ("tracks/motocross/farm14.pkz", "tracks", true),
    ].map(|(a, b, c)| (a.to_owned(), b, c));
    assert_eq!(got, want);
}

#[test]
fn toggling_moves_out_and_back() {
    let t = tree(&["mods/bikes/A/x.hrc", "mods/bikes/A/paints/p.pnt", "mods/bikes/A/paints/q.pnt"]);
    let (mods, before) = (t.0.join("mods"), all(&t));
    // The paint goes first, so the bike has to merge into a folder that is already there.
    set_enabled(&mods, "bikes/A/paints/p.pnt", false).unwrap();
    set_enabled(&mods, "bikes/A", false).unwrap();
    assert!(all(&t).iter().all(|f| f.starts_with("mods.disabled/")));
    set_enabled(&mods, "bikes/A", true).unwrap();
    assert_eq!(all(&t), before);
    assert!(!disabled_root(&mods).exists());
}

#[test]
fn a_failed_move_puts_everything_back() {
    let t = tree(&["mods/tracks/T/a.map", "mods/tracks/T/b.ini", "mods.disabled/tracks/T/b.ini"]);
    let before = all(&t);
    assert!(set_enabled(&t.0.join("mods"), "tracks/T", false).unwrap_err().contains("already exists"));
    assert_eq!(all(&t), before);
}

#[test]
fn paths_from_the_ui_stay_inside() {
    let t = tree(&["secret/file", "mods/bikes/A.pkz"]);
    for rel in ["../secret/file", "bikes/../../secret/file", "/etc/passwd", "bikes", ""] {
        assert!(remove(&t.0.join("mods"), rel, true).is_err(), "{rel}");
    }
    assert!(t.0.join("secret/file").exists() && t.0.join("mods/bikes/A.pkz").exists());
}

#[test]
fn installs_every_common_layout() {
    for (name, files, want) in [
        ("laid-out.zip", &["Pack/Mods/Tracks/Foo/a.map", "Pack/Mods/bikes/B.pkz", "Pack/readme.txt"][..],
            &["mods/bikes/B.pkz", "mods/tracks/Foo/a.map"][..]),
        ("No Top.zip", &["a.map", "a.ini", "Nat/b.ini"], &["mods/tracks/a/Nat/b.ini", "mods/tracks/a/a.ini", "mods/tracks/a/a.map"]),
        ("two.zip", &["One/One.map", "One/One.ini", "Two v1.2/Two.map", "Two v1.2/Two.ini"],
            &["mods/tracks/One/One.ini", "mods/tracks/One/One.map", "mods/tracks/Two/Two.ini", "mods/tracks/Two/Two.map"]),
        ("bike.zip", &["RC16/chassis.hrc", "RC16/v4.engn", "RC16/paints/x.pnt"],
            &["mods/bikes/RC16/chassis.hrc", "mods/bikes/RC16/paints/x.pnt", "mods/bikes/RC16/v4.engn"]),
    ] {
        let t = tree(&[]);
        let zip = archive(&t, name, files);
        let out = put(&t, &zip, Answers::default()).unwrap();
        assert!(out.ask.is_none() && out.conflicts.is_empty(), "{name}: {out:?}");
        assert_eq!(all(&t), want, "{name}");
    }
}

#[test]
fn replacing_a_track_leaves_no_old_files() {
    let t = tree(&["mods.disabled/tracks/foo/foo.map", "mods.disabled/tracks/foo/foo.ini", "mods.disabled/tracks/foo/stale.edf"]);
    let before = all(&t);
    let zip = archive(&t, "v2.zip", &["Foo/Foo.map", "Foo/Foo.ini"]);
    assert_eq!(put(&t, &zip, Answers::default()).unwrap().conflicts, ["tracks/Foo"]);
    assert_eq!(all(&t), before);
    put(&t, &zip, Answers { replace: true, ..Default::default() }).unwrap();
    assert_eq!(all(&t), ["mods/tracks/Foo/Foo.ini", "mods/tracks/Foo/Foo.map"]);
    assert_eq!(children(&t.0).len(), 2, "staging and backup folders are gone: {:?}", children(&t.0));
}

#[test]
fn replacing_a_laid_out_track_only_touches_that_track() {
    let t = tree(&["mods/tracks/motocross/Foo/a.map", "mods/tracks/motocross/Foo/a.ini", "mods/tracks/motocross/Foo/stale.edf", "mods/tracks/motocross/Bar/b.map"]);
    let zip = archive(&t, "v2.zip", &["mods/tracks/motocross/Foo/a.map", "mods/tracks/motocross/Foo/a.ini"]);
    assert_eq!(put(&t, &zip, Answers::default()).unwrap().conflicts, ["tracks/motocross/Foo"]);
    put(&t, &zip, Answers { replace: true, ..Default::default() }).unwrap();
    assert_eq!(all(&t), ["mods/tracks/motocross/Bar/b.map", "mods/tracks/motocross/Foo/a.ini", "mods/tracks/motocross/Foo/a.map"]);
}

#[test]
fn a_track_in_another_folder_is_asked_about() {
    let files = ["mods/tracks/PineRidge/PineRidge.map", "mods/tracks/PineRidge/PineRidge.ini", "mods/tracks/PineRidge/stale.edf"];
    let new = ["mods/tracks/motocross/PineRidge/PineRidge.map", "mods/tracks/motocross/PineRidge/PineRidge.ini"];

    let t = tree(&files);
    let zip = archive(&t, "v2.zip", &new);
    let before = all(&t);
    let out = put(&t, &zip, Answers::default()).unwrap();
    assert_eq!((out.conflicts, out.twins), (vec!["tracks/PineRidge".to_owned()], vec!["tracks/PineRidge".to_owned()]));
    assert_eq!(all(&t), before);

    // Replacing keeps it where you had it.
    let out = put(&t, &zip, Answers { replace: true, ..Default::default() }).unwrap();
    assert_eq!(all(&t), ["mods/tracks/PineRidge/PineRidge.ini", "mods/tracks/PineRidge/PineRidge.map"]);
    assert_eq!(out.installed, ["tracks/PineRidge/PineRidge.ini", "tracks/PineRidge/PineRidge.map"]);

    // Or it's another track, which gets its own place.
    let t = tree(&files);
    let zip = archive(&t, "other.zip", &new);
    put(&t, &zip, Answers { keep_both: true, ..Default::default() }).unwrap();
    assert_eq!(all(&t).len(), 5);
}

#[test]
fn a_packed_track_is_the_same_as_its_folder() {
    let t = tree(&["mods.disabled/tracks/sx/farm.pkz"]);
    let zip = archive(&t, "farm.zip", &["farm/farm.map", "farm/farm.ini"]);
    assert_eq!(put(&t, &zip, Answers::default()).unwrap().twins, ["tracks/sx/farm.pkz"]);
    put(&t, &zip, Answers { replace: true, ..Default::default() }).unwrap();
    assert_eq!(all(&t), ["mods/tracks/sx/farm/farm.ini", "mods/tracks/sx/farm/farm.map"]);
    assert!(!t.0.join("mods.disabled").exists());

    let t = tree(&["mods/tracks/sx/farm/farm.map", "mods/tracks/sx/farm/farm.ini"]);
    let zip = archive(&t, "packed.zip", &["tracks/farm.pkz"]);
    assert_eq!(put(&t, &zip, Answers::default()).unwrap().twins, ["tracks/sx/farm"]);
    put(&t, &zip, Answers { replace: true, ..Default::default() }).unwrap();
    assert_eq!(all(&t), ["mods/tracks/sx/farm.pkz"]);
}

#[test]
fn a_plugin_from_another_device_stays_in_the_game_folder() {
    let parcel = |name: &str, files: &[&str]| game::Parcel {
        unit: sync::Unit {
            rel: name.into(),
            enabled: true,
            files: files.iter().map(|f| sync::Entry::new(f.to_string(), 1, String::new(), PathBuf::new())).collect(),
        },
        installed: vec![String::new(); files.len()],
    };
    assert!(parcel("Cam", &["plugins/Cam64.dlo", "dxgi.dll"]).check().is_ok());
    for bad in ["../x.dll", "plugins/../../x.dll", "/x.dll", "C:/x.dll", "plugins\\x.dll", ".baffle/Other.json", ".Baffle/x", "con.dll", ""] {
        assert!(parcel("Cam", &[bad]).check().is_err(), "{bad}");
    }
    for bad in ["../Cam", "a/b", ".hidden", ""] {
        assert!(parcel(bad, &["x.dll"]).check().is_err(), "{bad}");
    }
    assert!(parcel("Cam", &[]).check().is_err());
    assert!(parcel("Cam", &["a.dll", "A.dll"]).check().is_err());
}

#[test]
fn asks_where_paints_and_locked_packages_go() {
    let t = tree(&["mods/bikes/KTM.pkz"]);
    let zip = archive(&t, "paint.zip", &["red.pnt", "preview.jpg"]);
    let ask = put(&t, &zip, Answers::default()).unwrap().ask.unwrap();
    assert_eq!((ask.kind, ask.options), ("paint", vec!["bikes/KTM/paints".to_owned()]));
    for bad in ["../../x", "/etc", "elsewhere/x"] {
        assert!(put(&t, &zip, Answers { paint: Some(bad.into()), ..Default::default() }).is_err(), "{bad}");
    }
    put(&t, &zip, Answers { paint: Some("bikes/KTM/paints".into()), ..Default::default() }).unwrap();
    // Names its own bike, in the wrong case.
    put(&t, &archive(&t, "own.zip", &["ktm/Paints/blue.pnt"]), Answers::default()).unwrap();
    assert_eq!(all(&t), ["mods/bikes/KTM/paints/blue.pnt", "mods/bikes/KTM/paints/red.pnt", "mods/bikes/KTM.pkz"]);

    add(&t.0, &["locked.pkz"], "");
    assert_eq!(put(&t, &t.0.join("locked.pkz"), Answers::default()).unwrap().ask.unwrap().kind, "package");
    let out = put(&t, &t.0.join("locked.pkz"), Answers { package: Some("tyres".into()), ..Default::default() }).unwrap();
    assert_eq!(out.installed, ["tyres/locked.pkz"]);
    assert!(t.0.join("locked.pkz").exists(), "the download itself is left alone");
}

#[test]
fn asks_about_what_it_doesnt_know() {
    let t = tree(&[]);
    let zip = archive(&t, "site.zip", &["dist/app.js", "dist/js/app.js.map"]);
    let ask = put(&t, &zip, Answers::default()).unwrap().ask.unwrap();
    assert_eq!((ask.kind, ask.files), ("place", vec!["app.js".to_owned(), "app.js.map".into()]));
    for bad in ["../x", "game:../x", "game:elsewhere", "elsewhere"] {
        assert!(put(&t, &zip, Answers { place: Some(bad.into()), ..Default::default() }).is_err(), "{bad}");
    }
    put(&t, &zip, Answers { place: Some("misc".into()), ..Default::default() }).unwrap();
    assert_eq!(all(&t), ["mods/misc/dist/app.js", "mods/misc/dist/js/app.js.map"]);

    add(&t.0, &["notes.txt", "x/sponsors.pak"], "");
    assert!(put(&t, &t.0.join("notes.txt"), Answers::default()).unwrap_err().contains("only things to read"));
    assert!(put(&t, &t.0.join("x"), Answers::default()).unwrap_err().contains("different game"));
    let _lock = busy();
    forget_unpacked();
}

/// Zips the archives as `name`, in a folder called `dir`.
fn pack(t: &TempDir, name: &str, dir: &str, archives: &[(&str, &[&str])]) -> PathBuf {
    let from = tree(&[]);
    fs::remove_dir(from.0.join("mods")).unwrap();
    fs::create_dir_all(from.0.join(dir)).unwrap();
    for (name, files) in archives { archive(&from, &format!("{dir}/{name}"), files); }
    let zip = t.0.join(name);
    bsdtar(&["-a".as_ref(), "-cf".as_ref(), zip.as_os_str(), "-C".as_ref(), from.0.as_os_str(), ".".as_ref()]).unwrap();
    zip
}

#[test]
fn installs_archives_inside_an_archive() {
    let t = tree(&[]);
    let zip = pack(&t, "helmets.zip", "helmets", &[
        ("Airoh 2026.zip", &["Airoh 2026/helmet.edf", "Airoh 2026/Airoh 2026.ini", "Airoh 2026/paints/red.pnt"]),
        ("AGV.zip", &["helmet.edf", "AGV.ini"]),
        ("Locked.zip", &["Shoei.pkz"]),
    ]);
    let out = put(&t, &zip, Answers::default()).unwrap();
    assert!(out.ask.is_none() && out.note.is_none(), "{out:?}");
    assert_eq!(all(&t), [
        "mods/rider/helmets/AGV/AGV.ini", "mods/rider/helmets/AGV/helmet.edf",
        "mods/rider/helmets/Airoh 2026/Airoh 2026.ini", "mods/rider/helmets/Airoh 2026/helmet.edf", "mods/rider/helmets/Airoh 2026/paints/red.pnt",
        "mods/rider/helmets/Shoei.pkz",
    ]);
    // An archive that belongs to a mod stays what it is, and one that won't open is mentioned.
    let bike = archive(&t, "bike.zip", &["B/chassis.hrc", "B/v4.engn", "B/template.zip", "broken.rar"]);
    let out = put(&t, &bike, Answers::default()).unwrap();
    assert!(t.0.join("mods/bikes/B/template.zip").is_file());
    assert!(out.note.unwrap().contains("broken.rar"));
}

#[test]
fn asks_which_version_when_only_one_fits() {
    let t = tree(&[]);
    let zip = pack(&t, "v.zip", "Foo", &[
        ("HD.zip", &["HD.map", "mods/bikes/B.pkz", "mods/misc/a.tga"]), ("Low.zip", &["Low.map", "mods/bikes/B.pkz"]),
    ]);
    // Both hold the same B.pkz, so there's nothing to choose.
    assert!(put(&t, &zip, Answers::default()).unwrap().ask.is_none());

    let src = tree(&["Pack/Part 1/mods/bikes/A.pkz"]);
    add(&src.0, &["Pack/HD/mods/bikes/B.pkz", "Pack/Low/mods/bikes/B.pkz"], "");
    let src = src.0.join("Pack");
    assert_eq!(put(&t, &src, Answers::default()).unwrap().ask.unwrap().options, ["HD", "Low"]);
    put(&t, &src, Answers { variants: vec!["Low".into()], replace: true, ..Default::default() }).unwrap();
    assert!(t.0.join("mods/bikes/A.pkz").is_file());
    assert!(fs::read_to_string(t.0.join("mods/bikes/B.pkz")).unwrap().contains("Low"));
}

// ---------------------------------------------------------------- the game's own folder

/// A game folder beside the mods folder, with what the game ships.
fn with_game() -> (TempDir, PathBuf) {
    let t = tree(&["game/gpbikes.exe", "game/core.ini", "game/ui.pkz", "game/plugins/proxy64.dlo"]);
    let game = t.0.join("game");
    (t, game)
}
fn put_both(t: &TempDir, src: &Path, a: Answers) -> R<Outcome> {
    let _lock = busy();
    install(&t.0.join("mods"), Some(&t.0.join("game")), src, &a)
}
fn game_files(t: &TempDir) -> Vec<String> {
    let game = t.0.join("game");
    files_under(&game).iter().map(|f| slashes(f.strip_prefix(&game).unwrap())).filter(|f| !f.starts_with(".baffle")).collect()
}
const STOCK: [&str; 4] = ["core.ini", "gpbikes.exe", "plugins/proxy64.dlo", "ui.pkz"];
const PROJECT: [&str; 6] = [
    "README.txt", "gpbikes/plugins/ProjectGPB2_cam64.dlo", "gpbikes/plugins/ProjectGPB2_core64.dlo", "gpbikes/plugins/ProjGPB2/shaders/a.frag",
    "gpbikes/plugins/ProjGPB2/sounds/CREDITS.txt", "gpbikes/plugins/presets/GPB 1.ini",
];

#[test]
fn a_plugin_installs_switches_off_and_goes_without_a_trace() {
    let (t, game) = with_game();
    let zip = archive(&t, "1794501261-projectgpb2-v2.zip", &PROJECT);
    assert_eq!(put(&t, &zip, Answers::default()).unwrap().ask.unwrap().kind, "game");
    let out = put_both(&t, &zip, Answers::default()).unwrap();
    assert_eq!(out.installed, ["game:ProjectGPB2"]);
    assert!(out.note.is_none(), "{out:?}");
    let on = game_files(&t);
    assert_eq!(on.len(), STOCK.len() + 5);
    assert!(all(&t).is_empty());
    let item = &game::list(&game)[0];
    assert_eq!((item.rel.as_str(), item.name.as_str(), item.category, item.enabled), ("game:ProjectGPB2", "ProjectGPB2", "plugins", true));

    // It writes its settings next to its own files. They stay when it's off, and through an update.
    add(&game, &["plugins/ProjGPB2/ProjGPB2.ini"], "");
    game::set_enabled(&game, "ProjectGPB2", false).unwrap();
    assert_eq!(game_files(&t).len(), STOCK.len() + 1);
    assert!(!game::list(&game)[0].enabled);
    game::set_enabled(&game, "ProjectGPB2", true).unwrap();
    assert_eq!(game_files(&t).len(), on.len() + 1);
    let v3 = archive(&t, "projectgpb2-v3.zip", &PROJECT[..4]);
    assert_eq!(put_both(&t, &v3, Answers::default()).unwrap().conflicts, ["game:ProjectGPB2"]);
    put_both(&t, &v3, Answers { replace: true, ..Default::default() }).unwrap();
    assert_eq!(game::list(&game).len(), 1);
    assert_eq!(game_files(&t).len(), STOCK.len() + 3 + 1);

    game::remove(&game, "ProjectGPB2").unwrap();
    assert_eq!(game_files(&t), STOCK);
    assert!(!game.join(".baffle").exists() && !game.join("plugins/ProjGPB2").exists());
    assert_eq!(children(&t.0).iter().filter(|p| p.is_dir()).count(), 2, "nothing is left next to them");
}

/// A trash that keeps things, for as long as this is held.
fn keep_trash() -> TempDir {
    let can = tree(&[]);
    wastebin::CAN.set(Some(can.0.clone()));
    can
}

#[test]
fn a_removed_mod_comes_back() {
    let _can = keep_trash();
    let t = tree(&["mods.disabled/bikes/A/x.hrc", "mods.disabled/bikes/A/paints/p.pnt"]);
    let mods = t.0.join("mods");
    assert!(remove(&mods, "bikes/A", false).unwrap());
    restore(&mods, "bikes/A", false).unwrap();
    assert_eq!(all(&t).len(), 2);
    assert!(restore(&mods, "bikes/A", false).is_err());
}

#[test]
fn a_removed_plugin_comes_back() {
    let _can = keep_trash();
    let (t, game) = with_game();
    let read = |f: &str| fs::read_to_string(game.join(f)).unwrap();
    let from = tree(&["Menu/ui/logo.tga", "Menu/plugins/menu64.dlo"]);
    fs::write(from.0.join("Menu/ui.pkz"), "new menu").unwrap();
    put_both(&t, &from.0.join("Menu"), Answers::default()).unwrap();
    let id = game::list(&game)[0].name.clone();

    for on in [true, false] {
        game::set_enabled(&game, &id, on).unwrap();
        let before = (game_files(&t), read("ui.pkz"));
        assert!(game::remove(&game, &id).unwrap());
        assert_eq!((game_files(&t), read("ui.pkz")), (STOCK.map(String::from).to_vec(), "game/ui.pkz".into()));
        game::restore(&game, &id).unwrap();
        assert_eq!((game_files(&t), read("ui.pkz")), before, "enabled: {on}");
        assert_eq!(game::list(&game)[0].enabled, on);
    }
    // The game's own file is still safe for when it's switched off again.
    game::set_enabled(&game, &id, true).unwrap();
    game::set_enabled(&game, &id, false).unwrap();
    assert_eq!(read("ui.pkz"), "game/ui.pkz");

    // Installed again in the meantime: that one stays.
    game::set_enabled(&game, &id, true).unwrap();
    game::remove(&game, &id).unwrap();
    put_both(&t, &from.0.join("Menu"), Answers::default()).unwrap();
    assert!(game::restore(&game, &id).unwrap_err().contains("new"));
    assert_eq!(read("ui.pkz"), "new menu");
}

#[test]
fn the_games_own_files_come_back() {
    let (t, game) = with_game();
    let read = |f: &str| fs::read_to_string(game.join(f)).unwrap();
    let zip = archive(&t, "Menu.zip", &["ui.pkz", "ui/logo.tga", "misc/hud.tga"]);
    let out = put_both(&t, &zip, Answers::default()).unwrap();
    assert!(out.note.unwrap().contains("game's own files"));
    assert_eq!(game_files(&t).len(), STOCK.len() + 2);
    fs::write(game.join("ui.pkz"), "mod").unwrap(); // as if an update of the game put a new one there
    game::set_enabled(&game, "Menu", false).unwrap();
    assert_eq!((game_files(&t), read("ui.pkz")), (STOCK.map(String::from).to_vec(), "mod".into()));

    let (t, game) = with_game();
    let read = |f: &str| fs::read_to_string(game.join(f)).unwrap();
    let from = tree(&["Menu/ui/logo.tga"]);
    fs::write(from.0.join("Menu/ui.pkz"), "new menu").unwrap();
    put_both(&t, &from.0.join("Menu"), Answers::default()).unwrap();
    assert_eq!(read("ui.pkz"), "new menu");
    game::set_enabled(&game, "Menu", false).unwrap();
    assert_eq!(read("ui.pkz"), "game/ui.pkz");
    game::set_enabled(&game, "Menu", true).unwrap();
    assert_eq!(read("ui.pkz"), "new menu");
    game::remove(&game, "Menu").unwrap();
    assert_eq!((game_files(&t), read("ui.pkz")), (STOCK.map(String::from).to_vec(), "game/ui.pkz".into()));

    let exe = archive(&t, "crack.zip", &["plugins/a64.dlo", "gpbikes.exe"]);
    let out = put_both(&t, &exe, Answers::default()).unwrap();
    assert!(out.note.unwrap().contains("gpbikes.exe"));
    assert_eq!(read("gpbikes.exe"), "game/gpbikes.exe");
}

#[test]
fn plugins_copied_in_by_hand_are_there_too() {
    let (t, game) = with_game();
    add(&game, &["plugins/mxbmrp3.dlo", "plugins/mxbmrp3_data/a.fnt"], "");
    let names = |on: bool| game::list(&game).iter().filter(|i| i.enabled == on).map(|i| i.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(true), ["mxbmrp3"]);
    let rel = game::list(&game)[0].rel[game::PREFIX.len()..].to_owned();
    game::set_enabled(&game, &rel, false).unwrap();
    assert!(!game.join("plugins/mxbmrp3.dlo").exists() && names(false) == ["mxbmrp3"]);
    game::set_enabled(&game, &rel, true).unwrap(); // the UI may still know it by its file
    // A new version, as the plugin and its folder with nothing around them.
    let zip = archive(&t, "mxbmrp3-v2.zip", &["mxbmrp3.dlo", "mxbmrp3_data/a.fnt", "mxbmrp3_data/b.tga", "LICENSE"]);
    assert!(!put_both(&t, &zip, Answers::default()).unwrap().conflicts.is_empty());
    put_both(&t, &zip, Answers { replace: true, ..Default::default() }).unwrap();
    assert_eq!(names(true), ["mxbmrp3"]);
    assert!(game.join("plugins/mxbmrp3_data/b.tga").is_file() && !game.join("plugins/LICENSE").exists());
    for id in ["../mods", "", "proxy64.dlo", "plugins/proxy64.dlo"] {
        assert!(game::remove(&game, id).is_err(), "{id}");
    }
}

#[test]
fn two_mods_share_a_folder_of_the_game() {
    let (t, game) = with_game();
    put_both(&t, &archive(&t, "a.zip", &["plugins/Alpha64.dlo", "plugins/presets/one.ini", "plugins/presets/both.ini"]), Answers::default()).unwrap();
    let b = archive(&t, "b.zip", &["plugins/Bravo64.dlo", "plugins/presets/two.ini", "plugins/presets/both.ini", "mods/bikes/B.pkz"]);
    assert_eq!(put_both(&t, &b, Answers::default()).unwrap().conflicts, ["game:Alpha"]);
    let out = put_both(&t, &b, Answers { replace: true, ..Default::default() }).unwrap();
    assert_eq!(out.installed, ["bikes/B.pkz", "game:Bravo"]);
    game::remove(&game, "Alpha").unwrap();
    let mut want = vec!["core.ini", "gpbikes.exe", "plugins/Bravo64.dlo", "plugins/presets/both.ini", "plugins/presets/two.ini", "plugins/proxy64.dlo", "ui.pkz"];
    want.sort();
    let mut got = game_files(&t);
    got.sort();
    assert_eq!(got, want);
}

#[test]
fn proton_is_told_about_libraries() {
    let files = ["opengl32.dll", "reshade-shaders/x.dll", "ReShade.ini", "dxgi.dll"];
    assert_eq!(game::launch_options(files.into_iter()).unwrap(), "WINEDLLOVERRIDES=\"opengl32=n,b;dxgi=n,b\" %command%");
    assert_eq!(game::launch_options(["plugins/a64.dlo"].into_iter()), None);
}

#[test]
fn downloads_that_are_mods() {
    let t = tree(&["d/loose.pnt", "d/notes.txt"]);
    let d = t.0.join("d");
    let _ = (archive(&t, "d/plugin.zip", &PROJECT), archive(&t, "d/pack.zip", &["helmets/a.rar"]), archive(&t, "d/site.zip", &["js/app.js.map", "a.wav"]));
    for _ in 0..2 {
        let mut names: Vec<_> = candidates(&[d.clone(), d.clone()]).into_iter().map(|c| c.name).collect();
        names.sort();
        assert_eq!(names, ["loose.pnt", "pack.zip", "plugin.zip"]);
    }
}

#[test]
fn system_programs_dont_see_the_appimage() {
    let dir = "/tmp/.mount_x";
    assert_eq!(outside("/tmp/.mount_x/usr/bin/:/usr/bin::/bin", dir).as_deref(), Some("/usr/bin:/bin"));
    assert_eq!(outside("/tmp/.mount_x/usr/", dir), None);
}

#[test]
fn ini() {
    let text = "[a]\nname=no\n[Info]\nname = Assen ; note\n[ui]\npic=x.tga";
    assert_eq!(ini_get(text, "info", "name").as_deref(), Some("Assen"));
    assert_eq!(ini_get(text, "ui", "name"), None);
}

/// A folder on another filesystem, or None where there isn't one to test with.
#[cfg(target_os = "linux")]
fn other_drive() -> Option<TempDir> {
    use std::os::unix::fs::MetadataExt;
    let n = N.fetch_add(1, Ordering::Relaxed);
    let dir = TempDir(PathBuf::from(format!("/dev/shm/baffle-test-{}-{n}", std::process::id())));
    fs::create_dir_all(&dir.0).ok()?;
    (dir.0.metadata().ok()?.dev() != std::env::temp_dir().metadata().ok()?.dev()).then_some(dir)
}

#[cfg(target_os = "linux")]
#[test]
fn a_mods_folder_linked_to_another_drive() {
    let Some(far) = other_drive() else { return };
    let t = tree(&[]);
    let mods = t.0.join("mods");
    fs::remove_dir(&mods).unwrap();
    std::os::unix::fs::symlink(&far.0, &mods).unwrap();
    let zip = archive(&t, "v1.zip", &["Foo/Foo.map", "Foo/Foo.ini"]);
    put(&t, &zip, Answers::default()).unwrap();
    let on = far.0.join("tracks/Foo/Foo.map");
    let mut locked = on.metadata().unwrap().permissions();
    locked.set_readonly(true);
    fs::set_permissions(&on, locked).unwrap();
    let time = on.metadata().unwrap().modified().unwrap();
    set_enabled(&mods, "tracks/Foo", false).unwrap();
    assert!(!on.exists() && t.0.join("mods.disabled/tracks/Foo/Foo.map").is_file());
    set_enabled(&mods, "tracks/Foo", true).unwrap();
    assert_eq!(on.metadata().unwrap().modified().unwrap(), time, "or every sync reads it again");
    put(&t, &zip, Answers { replace: true, ..Default::default() }).unwrap();
    assert_eq!(files_under(&far.0).len(), 2);

    // One that can't go puts back the ones that went, across drives too.
    add(&t.0, &["mods.disabled/tracks/Foo/Foo.map"], "");
    let before = files_under(&far.0);
    assert!(set_enabled(&mods, "tracks/Foo", false).is_err());
    assert_eq!(files_under(&far.0), before);
    assert_eq!(files_under(&t.0.join("mods.disabled")).len(), 1);
}

#[test]
fn switching_doesnt_make_a_mod_new() {
    let t = tree(&["mods/tracks/T/a.map", "mods/tracks/T/b.ini"]);
    let mods = t.0.join("mods");
    let added = list(&mods)[0].added;
    std::thread::sleep(Duration::from_millis(1100));
    set_enabled(&mods, "tracks/T", false).unwrap();
    set_enabled(&mods, "tracks/T", true).unwrap();
    assert_eq!(list(&mods)[0].added, added);
}

#[test]
fn a_track_named_like_a_group_leaves_the_group_alone() {
    let t = tree(&["mods/tracks/supercross/A/a.map", "mods/tracks/supercross/b.pkz"]);
    let zip = archive(&t, "x.zip", &["Supercross/supercross.map", "Supercross/supercross.ini"]);
    let out = put(&t, &zip, Answers { replace: true, ..Default::default() }).unwrap();
    assert!(out.conflicts.is_empty());
    for f in ["mods/tracks/supercross/A/a.map", "mods/tracks/supercross/b.pkz"] { assert!(t.0.join(f).exists(), "{f}") }
}

#[test]
fn removing_a_plugin_keeps_what_another_wrote() {
    let t = tree(&["game/mxbikes.exe"]); // no plugins folder yet, so the first mod brings it
    let game = t.0.join("game");
    put_both(&t, &archive(&t, "a.zip", &["plugins/Alpha64.dlo"]), Answers::default()).unwrap();
    put_both(&t, &archive(&t, "b.zip", &["plugins/Bravo64.dlo", "plugins/Bravo/b.fnt"]), Answers::default()).unwrap();
    add(&game, &["plugins/Bravo/settings.ini"], "");
    game::remove(&game, "Alpha").unwrap();
    assert_eq!(game_files(&t), ["mxbikes.exe", "plugins/Bravo/b.fnt", "plugins/Bravo/settings.ini", "plugins/Bravo64.dlo"]);
}

#[test]
fn text_from_old_windows_programs() {
    let t = tree(&["mods/tracks/T/T.map", "mods/tracks/U/U.map"]);
    fs::write(t.0.join("mods/tracks/T/T.ini"), b"[info]\r\nname=Aut\xf3dromo\r\n").unwrap();
    fs::write(t.0.join("mods/tracks/U/U.ini"), "\u{feff}[info]\nname=Le Mans \u{e9}").unwrap();
    let names: Vec<_> = list(&t.0.join("mods")).into_iter().filter_map(|i| i.meta.title).collect();
    assert_eq!(names, ["Aut\u{f3}dromo", "Le Mans \u{e9}"]);
}

#[test]
fn text_in_the_code_pages_of_old_windows() {
    // Western European: curly quotes, and accents next to each other.
    assert_eq!(text(b"The \x93Big\x94 one, cr\xe9\xe9e \x96 G\xe4\xdfchen"), "The \u{201c}Big\u{201d} one, cr\u{e9}\u{e9}e \u{2013} G\u{e4}\u{df}chen");
    // Cyrillic: "name=<track> <yo> <number sign>"
    assert_eq!(text(b"name=\xd2\xf0\xe0\xf1\xf1\xe0 \xb8 \xb9"), "name=\u{422}\u{440}\u{430}\u{441}\u{441}\u{430} \u{451} \u{2116}");
    // The ends of both tables.
    assert_eq!((windows_1251(0x80), windows_1251(0xbf), windows_1251(0xff)), ('\u{402}', '\u{457}', '\u{44f}'));
    assert_eq!((windows_1252(0x80), windows_1252(0x9f), windows_1252(0xff)), ('\u{20ac}', '\u{178}', '\u{ff}'));
}

#[test]
fn switching_many_at_once() {
    let t = tree(&[
        "mods/bikes/A/x.hrc", "mods/bikes/A/paints/p.pnt", "mods/tracks/T/a.map", "mods/tracks/U.pkz",
        "mods.disabled/tracks/U.pkz", // on and off at once, so this one can't
    ]);
    let mods = t.0.join("mods");
    let errors = set_all(&mods, ["bikes/A", "bikes/A/paints/p.pnt", "tracks/U.pkz", "tracks/T"].into_iter(), false);
    assert!(errors.len() == 1 && errors[0].contains("U.pkz"), "{errors:?}");
    assert_eq!(all(&t), ["mods/tracks/U.pkz", "mods.disabled/bikes/A/paints/p.pnt", "mods.disabled/bikes/A/x.hrc", "mods.disabled/tracks/T/a.map", "mods.disabled/tracks/U.pkz"]);
    assert!(set_all(&mods, ["bikes/A", "bikes/A/paints/p.pnt", "tracks/T"].into_iter(), true).is_empty());
    assert!(!t.0.join("mods.disabled/bikes").exists());
    assert_eq!(set_all(&mods, ["bikes/Gone.pkz", "../x"].into_iter(), true).len(), 2);
}

const BIKE: [&str; 3] = ["KTM/model.edf", "KTM/chassis.hrc", "KTM/v4.engn"];

#[test]
fn a_mod_that_comes_as_a_package_and_as_a_folder() {
    let yes = || Answers { replace: true, ..Default::default() };
    // A folder over a package, one that's switched off too.
    for off in ["mods", "mods.disabled"] {
        let t = tree(&[&format!("{off}/tracks/Foo.pkz"), "mods/tracks/Foo v1.pkz"]);
        let zip = archive(&t, "v2.zip", &["Foo/Foo.map", "Foo/Foo.ini"]);
        assert_eq!(put(&t, &zip, Answers::default()).unwrap().conflicts, ["tracks/Foo.pkz"]);
        put(&t, &zip, yes()).unwrap();
        assert_eq!(all(&t), ["mods/tracks/Foo/Foo.ini", "mods/tracks/Foo/Foo.map", "mods/tracks/Foo v1.pkz"]);
    }
    // And a package over a folder. The bike's paints stay, and work with either.
    let t = tree(&["mods/tracks/Foo/Foo.map", "mods/tracks/Foo/Foo.ini", "mods/bikes/KTM/paints/red.pnt"]);
    for f in BIKE { add(&t.0, &[&format!("mods/bikes/{f}")], "") }
    let zip = archive(&t, "v2.zip", &["mods/tracks/Foo.pkz", "mods/bikes/KTM.pkz"]);
    assert_eq!(put(&t, &zip, Answers::default()).unwrap().conflicts, ["bikes/KTM", "tracks/Foo"]);
    put(&t, &zip, yes()).unwrap();
    assert_eq!(all(&t), ["mods/bikes/KTM/paints/red.pnt", "mods/bikes/KTM.pkz", "mods/tracks/Foo.pkz"]);
    assert!(!t.0.join("mods/tracks/Foo").exists());

    // A folder with a few files for a packaged bike, like other sounds, isn't the bike.
    let t = tree(&["mods/bikes/KTM.pkz"]);
    put(&t, &archive(&t, "s.zip", &["mods/bikes/KTM/engine.scl"]), Answers::default()).unwrap();
    assert!(put(&t, &archive(&t, "KTM.zip", &["mods/bikes/KTM.pkz"]), yes()).is_ok());
    assert_eq!(all(&t), ["mods/bikes/KTM/engine.scl", "mods/bikes/KTM.pkz"]);
}

#[test]
fn a_new_version_of_a_bike_leaves_no_old_files() {
    let t = tree(&["mods/bikes/KTM/old.edf", "mods/bikes/KTM/sub/old.tga", "mods/bikes/KTM/paints/red.pnt"]);
    for f in BIKE { add(&t.0, &[&format!("mods/bikes/{f}")], "") }
    // Another engine goes over the bike. The rest of it stays.
    put(&t, &archive(&t, "e.zip", &["mods/bikes/KTM/v4.engn", "mods/bikes/KTM/chassis.hrc"]), Answers { replace: true, ..Default::default() }).unwrap();
    assert_eq!(all(&t).len(), 6);
    put(&t, &archive(&t, "v2.zip", &BIKE), Answers { replace: true, ..Default::default() }).unwrap();
    assert_eq!(all(&t), ["mods/bikes/KTM/chassis.hrc", "mods/bikes/KTM/model.edf", "mods/bikes/KTM/paints/red.pnt", "mods/bikes/KTM/v4.engn"]);
    assert!(!t.0.join("mods/bikes/KTM/sub").exists());
}

#[test]
fn the_folder_someone_meant() {
    let t = tree(&["GP Bikes/global.ini", "GP Bikes/mods/tracks/a.pkz", "Other/tracks/b.pkz", "Other/mods/x"]);
    let at = |p: &str| slashes(meant(&t.0.join(p)).strip_prefix(&t.0).unwrap());
    for (chosen, want) in [("GP Bikes", "GP Bikes/mods"), ("GP Bikes/mods", "GP Bikes/mods"), ("GP Bikes/mods/tracks", "GP Bikes/mods"), ("Other", "Other"), ("Gone", "Gone")] {
        assert_eq!(at(chosen), want);
    }
}

#[test]
fn a_second_baffle_waits() {
    let mine = busy();
    let other = File::options().read(true).append(true).open(lock_file()).unwrap();
    assert!(other.try_lock().is_err());
    drop(mine);
    other.lock().unwrap(); // or this never ends
}

#[cfg(target_os = "linux")]
#[test]
fn file_names_from_old_zip_programs() {
    use std::os::unix::ffi::OsStrExt;
    let (t, from) = (tree(&[]), tree(&[]));
    // "Montaña" in the DOS code page, then in the Windows one.
    for (n, name) in [&b"Monta\xa4a"[..], b"Monta\xf1a"].into_iter().enumerate() {
        let raw = |ext: &[u8]| OsStr::from_bytes(&[name, ext].concat()).to_owned();
        let src = from.0.join(n.to_string());
        fs::create_dir_all(src.join(raw(b""))).unwrap();
        for ext in [&b".map"[..], b".ini"] { fs::write(src.join(raw(b"")).join(raw(ext)), "x").unwrap() }
        put(&t, &src, Answers { replace: true, ..Default::default() }).unwrap();
        assert_eq!(all(&t), ["mods/tracks/Montaña/Montaña.ini", "mods/tracks/Montaña/Montaña.map"]);
    }
    // Copied in by hand, it can still be switched and removed.
    let mods = t.0.join("mods");
    fs::write(mods.join("tracks").join(OsStr::from_bytes(b"N\xfcrburg.pkz")), "x").unwrap();
    let rel = list(&mods).into_iter().find(|i| i.rel.ends_with(".pkz")).unwrap().rel;
    set_enabled(&mods, &rel, false).unwrap();
    set_enabled(&mods, &rel, true).unwrap();
    remove(&mods, &rel, true).unwrap();
    assert_eq!(all(&t).len(), 2);
}
