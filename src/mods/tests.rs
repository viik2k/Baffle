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
fn put(t: &TempDir, src: &Path, a: Answers) -> R<Outcome> {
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
        ("No Top.zip", &["a.map", "a.ini", "Nat/b.ini"], &["mods/tracks/No Top/Nat/b.ini", "mods/tracks/No Top/a.ini", "mods/tracks/No Top/a.map"]),
        ("two.zip", &["One/a.map", "One/a.ini", "Two/b.map", "Two/b.ini"],
            &["mods/tracks/One/a.ini", "mods/tracks/One/a.map", "mods/tracks/Two/b.ini", "mods/tracks/Two/b.map"]),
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
    let t = tree(&["mods.disabled/tracks/foo/a.map", "mods.disabled/tracks/foo/a.ini", "mods.disabled/tracks/foo/stale.edf"]);
    let before = all(&t);
    let zip = archive(&t, "v2.zip", &["Foo/a.map", "Foo/a.ini"]);
    assert_eq!(put(&t, &zip, Answers::default()).unwrap().conflicts, ["tracks/Foo"]);
    assert_eq!(all(&t), before);
    put(&t, &zip, Answers { replace: true, ..Default::default() }).unwrap();
    assert_eq!(all(&t), ["mods/tracks/Foo/a.ini", "mods/tracks/Foo/a.map"]);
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
fn unrelated_archives_are_refused() {
    let t = tree(&[]);
    let zip = archive(&t, "site.zip", &["dist/app.js", "dist/app.js.map"]);
    assert!(put(&t, &zip, Answers::default()).is_err());
    let nested = archive(&t, "outer.zip", &["inner.rar"]);
    assert!(put(&t, &nested, Answers::default()).unwrap_err().contains("inner.rar"));
    add(&t.0, &["notes.txt"], "");
    assert!(put(&t, &t.0.join("notes.txt"), Answers::default()).unwrap_err().contains("isn't a mod"));
    assert!(all(&t).is_empty());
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
