use super::*;

fn unit(rel: &str, files: &[(&str, &str)]) -> (String, Unit) {
    let files = files.iter().map(|(r, h)| Entry { rel: (*r).into(), size: 1, hash: (*h).into(), path: PathBuf::new(), modified: 0 }).collect();
    (rel.to_lowercase(), Unit { rel: rel.into(), enabled: true, files })
}
fn one(hash: &str) -> Units {
    if hash.is_empty() { Units::new() } else { [unit("bikes/A.pkz", &[("bikes/A.pkz", hash)])].into() }
}

#[test]
fn every_case_of_who_changed_what() {
    use Step::*;
    // here, host, after the last sync ("-" for never synced), what to do
    for (here, host, was, want) in [
        ("1", "1", "-", None), ("1", "", "-", Some(Send)), ("", "1", "-", Some(Get)), ("1", "2", "-", Some(Get)),
        ("1", "", "1", Some(DropHere)), ("", "1", "1", Some(DropThere)),
        ("2", "1", "1", Some(Send)), ("1", "2", "1", Some(Get)), ("2", "3", "1", Some(Get)),
        ("2", "", "1", Some(Send)), ("", "2", "1", Some(Get)), // changed beats deleted
        ("1", "", "", Some(Send)), ("1", "1", "", None),
    ] {
        let (a, b) = (one(here), one(host));
        let base = (was != "-").then(|| super::base(&one(was), &Units::new(), &[], &BTreeSet::new(), None));
        let steps = plan(&a, &b, base.as_ref());
        assert_eq!(steps.first().map(|s| s.1), want, "{here:?} {host:?} {was:?}");
        // Once done, there's nothing left to do.
        let after = super::base(&a, &b, &steps, &BTreeSet::new(), base.as_ref());
        let both = match want { Some(Get | DropHere) => &b, _ => &a };
        assert!(plan(both, both, Some(&after)).is_empty());
        assert_eq!(after.len(), both.len());
        // And if it failed, the same again.
        let failed = steps.iter().map(|s| s.0.clone()).collect();
        let after = super::base(&a, &b, &steps, &failed, base.as_ref());
        assert_eq!(plan(&a, &b, Some(&after)), steps, "{here:?} {host:?} {was:?}");
    }
}

#[test]
fn paths_from_elsewhere_stay_inside() {
    for bad in ["../x", "bikes/../../x", "/etc/passwd", "bikes", "bikes//x", "other/x", r"bikes\..\x", "bikes/C:x", "bikes/nul.pkz", "bikes/x ", "bikes/a\nb", ""] {
        assert!(unit(bad, &[(bad, "1")]).1.check().is_err(), "{bad:?}");
    }
    let ok = |files: &[(&str, &str)]| unit("tracks/Foo", files).1.check().is_ok();
    assert!(ok(&[("tracks/Foo/a.map", "1"), ("tracks/Foo/Nat/b.ini", "1")]));
    assert!(!ok(&[("tracks/Foobar/a.map", "1")]) && !ok(&[("tracks/Foo/a", "1"), ("tracks/foo/A", "1")]) && !ok(&[]));
}

#[test]
fn units_are_mods() {
    let t = super::super::tests::tree(&[
        "mods/tracks/motocross/Foo/a.map", "mods/tracks/motocross/Foo/Nat/b.ini", "mods/tracks/motocross/farm.pkz",
        "mods/bikes/KTM/chassis.hrc", "mods/bikes/KTM/paints/red.pnt", "mods.disabled/bikes/ktm/paints/blue.pnt",
        "mods.disabled/rider/helmets/Fox/helmet.edf", "mods.disabled/tracks/motocross/farm.pkz", "mods/stray.txt",
    ]);
    let got = units(&t.0.join("mods")).unwrap();
    let got: Vec<_> = got.iter().map(|(k, u)| (k.as_str(), u.enabled, u.files.len())).collect();
    assert_eq!(got, [
        ("bikes/ktm", true, 1), ("bikes/ktm/paints/blue.pnt", false, 1), ("bikes/ktm/paints/red.pnt", true, 1),
        ("rider/helmets/fox", false, 1), ("tracks/motocross/farm.pkz", true, 1), ("tracks/motocross/foo", true, 2),
    ]);
}

#[test]
fn unchanged_files_arent_read_again() {
    let t = super::super::tests::tree(&["mods/bikes/A.pkz"]);
    let (mods, mut known) = (t.0.join("mods"), Hashes::new());
    let read = |known: &mut Hashes| {
        let (mut u, n) = (units(&mods).unwrap(), std::cell::Cell::new(0));
        hash(&mut u, known, &|done, _| { n.set(done); true }).unwrap();
        (n.get(), u["bikes/a.pkz"].files[0].hash.clone())
    };
    let first = read(&mut known);
    assert!(first.0 > 0);
    set_enabled(&mods, "bikes/A.pkz", false).unwrap();
    assert_eq!(read(&mut known), (0, first.1));
}

#[cfg(unix)]
#[test]
fn a_missing_drive_isnt_an_empty_folder() {
    let t = super::super::tests::tree(&["mods/bikes/A.pkz", "elsewhere/T/a.map"]);
    let link = t.0.join("mods/tracks");
    std::os::unix::fs::symlink(t.0.join("elsewhere"), &link).unwrap();
    std::os::unix::fs::symlink(".", t.0.join("elsewhere/T/loop")).unwrap();
    assert!(units(&t.0.join("mods")).unwrap().contains_key("tracks/t"));
    fs::rename(t.0.join("elsewhere"), t.0.join("gone")).unwrap();
    assert!(units(&t.0.join("mods")).unwrap_err().contains("tracks"));
}
