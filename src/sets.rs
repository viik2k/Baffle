//! Mod sets: which mods were on and which off, under a name. Kept in a file for each game, so a
//! sync can read them. No Tauri in here.

use crate::mods::{R, busy};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// On or off, by the key the UI knows a mod by.
pub type Set = BTreeMap<String, bool>;
/// By name.
pub type Sets = BTreeMap<String, Set>;

/// `store` is where Baffle keeps its own files.
pub fn file(store: &Path, game: &str) -> PathBuf {
    store.join(format!("sets-{game}.json"))
}

/// A file that can't be read is an error. Taken for empty, a sync would delete the sets on the
/// other device.
pub fn read(file: &Path) -> R<Sets> {
    let failed = |e: String| format!("Couldn't read the mod sets: {e}");
    match fs::read(file) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| failed(e.to_string())),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Sets::new()),
        Err(e) => Err(failed(e.to_string())),
    }
}

/// Reads, changes and saves them in one go. Returns whether anything changed.
pub fn update(file: &Path, change: impl FnOnce(&mut Sets)) -> R<bool> {
    let _lock = busy();
    let old = read(file)?;
    let mut new = old.clone();
    change(&mut new);
    if new == old {
        return Ok(false);
    }
    crate::link::save(file, &new).map_err(|e| format!("Couldn't save the mod sets: {e}"))?;
    Ok(true)
}

/// What both devices should have, by the same rules as for mods. `base` is what they had after
/// their last sync: a set that's gone from one and unchanged on the other was deleted. One that
/// changed on both is taken from the host.
pub fn merge(here: &Sets, host: &Sets, base: &Sets) -> Sets {
    let names: BTreeSet<_> = here.keys().chain(host.keys()).collect();
    names.into_iter().filter_map(|name| {
        let was = base.get(name);
        let keep = match (here.get(name), host.get(name)) {
            (Some(a), None) => (was != Some(a)).then_some(a),
            (None, Some(b)) => (was != Some(b)).then_some(b),
            (Some(a), Some(b)) => Some(if was == Some(b) { a } else { b }),
            (None, None) => None,
        };
        keep.map(|set| (name.clone(), set.clone()))
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each set holds one mod, called like the text, so two with other texts differ.
    fn sets(of: &[(&str, &str)]) -> Sets {
        of.iter().map(|(name, holds)| (name.to_string(), Set::from([(holds.to_string(), true)]))).collect()
    }

    #[test]
    fn merging() {
        let base = sets(&[("same", "1"), ("changed here", "1"), ("changed there", "1"), ("both", "1"), ("gone here", "1"), ("gone there", "1"), ("saved again", "1")]);
        let here = sets(&[("same", "1"), ("changed here", "2"), ("changed there", "1"), ("both", "2"), ("gone there", "1"), ("saved again", "2"), ("new here", "1")]);
        let host = sets(&[("same", "1"), ("changed here", "1"), ("changed there", "3"), ("both", "3"), ("gone here", "1"), ("new there", "1")]);
        let want = sets(&[("same", "1"), ("changed here", "2"), ("changed there", "3"), ("both", "3"), ("saved again", "2"), ("new here", "1"), ("new there", "1")]);
        assert_eq!(merge(&here, &host, &base), want);
        // Without a sync before, nothing counts as deleted.
        assert_eq!(merge(&sets(&[("a", "1")]), &sets(&[("b", "1")]), &Sets::new()), sets(&[("a", "1"), ("b", "1")]));
    }
}
