//! Finds what's there twice, and paints for bikes that have gone, so they can be cleared out.
//! Only looks: removing is up to the user.

use super::*;

/// One mod, as the UI knows it.
#[derive(Serialize, Debug, PartialEq)]
pub struct Entry {
    pub rel: String,
    pub enabled: bool,
}

#[derive(Serialize, Default)]
pub struct Doubles {
    /// The copies of each mod that's there more than once.
    pub twice: Vec<Vec<Entry>>,
    /// Paints for bikes that aren't installed.
    pub orphans: Vec<Entry>,
    /// The game's own bikes couldn't be read, so some of those paints may be for one of them.
    pub unsure: bool,
}

pub fn find(mods: &Path, stock: Option<&Path>) -> Doubles {
    let all = list(mods);
    let entry = |i: &Item| Entry { rel: i.rel.clone(), enabled: i.enabled };

    let mut copies: BTreeMap<String, Vec<Entry>> = BTreeMap::new();
    for i in all.iter().filter(|i| !changes_a_bike(mods, i)) {
        // Tracks can be sorted into folders of any name. And Foo.pkz is the same mod as a folder Foo.
        let key = if i.category == "tracks" { format!("tracks/{}", i.name) } else { i.rel.clone() };
        let key = key.to_lowercase();
        copies.entry(key.strip_suffix(".pkz").unwrap_or(&key).to_owned()).or_default().push(entry(i));
    }
    let twice = copies.into_values().filter(|c| c.len() > 1).collect();

    let installed: BTreeSet<_> = all.iter().filter(|i| i.category == "bikes").map(|i| i.name.to_lowercase()).collect();
    let own = stock.and_then(stock_bikes);
    let gone = |bike: &String| !installed.contains(bike) && !own.as_ref().is_some_and(|own| own.contains(bike));
    let orphans: Vec<_> = all.iter()
        .filter(|i| i.category == "paints" && i.rel.to_lowercase().starts_with("bikes/"))
        .filter(|i| i.target.as_ref().is_some_and(|bike| gone(&bike.to_lowercase())))
        .map(entry)
        .collect();
    let unsure = own.is_none() && !orphans.is_empty();
    Doubles { twice, orphans, unsure }
}

/// A folder with a few files to put over a packed bike, like another engine, isn't a second copy.
fn changes_a_bike(mods: &Path, i: &Item) -> bool {
    let path = root(mods, i.enabled).join(&i.rel);
    i.category == "bikes" && path.is_dir() && !is_whole_bike(&children(&path))
}

/// The bikes that came with the game, or None when its bikes.pkz can't be read.
fn stock_bikes(stock: &Path) -> Option<BTreeSet<String>> {
    let names = Source::open(&resolve(stock, Path::new("bikes.pkz")))?.names();
    // "bikes/<name>/<file>"
    let bikes = names.iter().filter_map(|n| {
        let parts: Vec<_> = n.split('/').collect();
        (parts.len() > 2).then(|| parts[1].to_lowercase())
    });
    Some(bikes.collect())
}

#[cfg(test)]
mod tests;
