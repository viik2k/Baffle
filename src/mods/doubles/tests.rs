use super::*;
use crate::mods::tests::tree;

fn rels(entries: &[Entry]) -> Vec<(&str, bool)> {
    entries.iter().map(|e| (e.rel.as_str(), e.enabled)).collect()
}

#[test]
fn finds_mods_that_are_there_twice() {
    let t = tree(&[
        "mods/tracks/Farm/Farm.map", "mods/tracks/mx/farm.pkz", "mods/tracks/Other.pkz",
        "mods/bikes/KTM.pkz", "mods.disabled/bikes/KTM.pkz",
        // Another engine for a packed bike, which isn't a copy of it.
        "mods/bikes/Honda.pkz", "mods/bikes/Honda/v4.engn",
        // The whole bike again, unpacked.
        "mods/bikes/RC.pkz", "mods/bikes/RC/model.edf", "mods/bikes/RC/chassis.hrc", "mods/bikes/RC/v4.engn",
    ]);
    let found = find(&t.0.join("mods"), None);
    let twice: Vec<_> = found.twice.iter().map(|c| rels(c)).collect();
    assert_eq!(twice, [
        vec![("bikes/KTM.pkz", true), ("bikes/KTM.pkz", false)],
        vec![("bikes/RC", true), ("bikes/RC.pkz", true)],
        vec![("tracks/Farm", true), ("tracks/mx/farm.pkz", true)],
    ]);
    assert!(found.orphans.is_empty() && !found.unsure);
}

#[test]
fn finds_paints_for_bikes_that_have_gone() {
    let t = tree(&[
        "mods/bikes/Here/paints/a.pnt", "mods.disabled/bikes/here.pkz",
        "mods/bikes/Gone/paints/b.pnt", "mods/bikes/Stock/paints/c.pnt",
        "mods/rider/helmets/Gone/paints/d.pnt",
    ]);
    let mods = t.0.join("mods");
    // Without the game's own list, its bikes look like they're gone too.
    let found = find(&mods, None);
    assert_eq!(rels(&found.orphans), [("bikes/Gone/paints/b.pnt", true), ("bikes/Stock/paints/c.pnt", true)]);
    assert!(found.unsure);

    let src = tree(&["bikes/Stock/model.edf"]);
    let game = t.0.join("game");
    fs::create_dir_all(&game).unwrap();
    bsdtar(&["--format".as_ref(), "zip".as_ref(), "-cf".as_ref(), game.join("bikes.pkz").as_os_str(), "-C".as_ref(), src.0.as_os_str(), "bikes".as_ref()]).unwrap();
    let found = find(&mods, Some(&game));
    assert_eq!(rels(&found.orphans), [("bikes/Gone/paints/b.pnt", true)]);
    assert!(!found.unsure);
}
