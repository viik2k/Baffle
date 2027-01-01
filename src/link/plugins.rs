//! Syncing the mods in the game's own folder. Plugins are programs that run with the game, so this
//! only happens when it's switched on on both devices, and the one that asks copies and deletes
//! nothing there that it hasn't been told to.

use super::*;

/// A change that waits for a yes. `id` stands for exactly this change, from and to exactly these
/// versions.
#[derive(Serialize, Debug, Clone)]
pub struct Pending {
    pub id: String,
    pub name: String,
    pub step: Step,
    pub size: u64,
}

/// What both devices had after their last sync, and in which two game folders.
#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(default)]
pub(super) struct Remembered {
    here: String,
    there: String,
    units: Base,
}

// ---------------------------------------------------------------- the client's side

/// One game's folder on both devices, compared.
pub(super) struct Compared {
    game: String,
    stock: PathBuf,
    here: Units,
    there: Units,
    folders: (String, String),
    base: Base,
    steps: Vec<(String, Step)>,
    /// The steps that were approved and worked.
    done: BTreeSet<String>,
}

impl Compared {
    /// Asks the host what it has. The inner error says why plugins stay as they are.
    pub fn new(wire: &mut Wire, dev: &dyn Device, game: &str, last: &Remembered) -> io::Result<R<Compared>> {
        let stock = match dev.game_folder(game) {
            Ok(stock) => stock,
            Err(e) => return Ok(Err(e)),
        };
        wire.send(&Msg::Plugins { game: game.into() })?;
        let (there_id, listed) = match wire.recv(LARGE)? {
            Msg::PluginList { folder, units } => (folder, units),
            Msg::Err(e) => return Ok(Err(e)),
            _ => return Err(bad("Unexpected answer")),
        };
        let there: Units = listed.into_iter().map(|u| (u.rel.to_lowercase(), u)).collect();
        let (here, here_id) = { let _lock = busy(); (game::units(&stock), game::folder_id(&stock)) };
        let folders = (here_id, there_id);
        let base = if (&last.here, &last.there) == (&folders.0, &folders.1) { last.units.clone() } else { Base::new() };
        let mut steps = sync::plan(&here, &there, Some(&base));
        // Deletions first: under a new name, a plugin lands on the files of the old one.
        steps.sort_by_key(|(_, step)| !matches!(step, Step::DropHere | Step::DropThere));
        Ok(Ok(Compared { game: game.into(), stock, here, there, folders, base, steps, done: BTreeSet::new() }))
    }

    /// The mod a step is about, from the side it comes from.
    fn unit(&self, key: &str, step: Step) -> &Unit {
        if matches!(step, Step::Get | Step::DropThere) { &self.there[key] } else { &self.here[key] }
    }

    fn pending(&self, key: &str, step: Step) -> Pending {
        let unit = self.unit(key, step);
        let version = |side: &Units| side.get(key).map(Unit::digest).unwrap_or_default();
        let id = format!("{}/{key}/{step:?}/{}/{}", self.game, version(&self.here), version(&self.there));
        Pending { id, name: unit.rel.clone(), step, size: unit.size() }
    }

    /// What hasn't been approved.
    pub fn waiting(&self, approved: &[String]) -> Vec<Pending> {
        self.steps.iter().map(|(key, step)| self.pending(key, *step)).filter(|p| !approved.contains(&p.id)).collect()
    }

    /// The bytes that the approved steps copy.
    pub fn bytes(&self, approved: &[String]) -> u64 {
        let copies = |p: &Pending| matches!(p.step, Step::Get | Step::Send) && approved.contains(&p.id);
        self.steps.iter().map(|(key, step)| self.pending(key, *step)).filter(copies).map(|p| p.size).sum()
    }

    /// Does the approved steps. `placed` gets the files that arrived here.
    pub fn run(&mut self, wire: &mut Wire, approved: &[String], stage: &Staging, r: &mut Report, placed: &mut Vec<String>, tell: &dyn Fn(&str, u64) -> bool) -> io::Result<()> {
        for (key, step) in self.steps.clone() {
            if !approved.contains(&self.pending(&key, step).id) {
                continue;
            }
            let unit = self.unit(&key, step).clone();
            let tick = |n| tell(&unit.rel, n);
            if !tick(0) { return Err(stopped()) }
            let game = self.game.clone();
            let result = match step {
                Step::Get => {
                    wire.send(&Msg::GetPlugin { game, key: key.clone() })?;
                    match wire.recv(LARGE)? {
                        Msg::Parcel(parcel) => {
                            let arrived = recv_files(wire, &parcel.unit, stage, &tick)?;
                            arrived.and_then(|_| {
                                // Only what was approved, not what it has turned into since.
                                if parcel.unit.rel.to_lowercase() != key || parcel.version() != unit.digest() {
                                    return Err(format!("{} was changed during the sync. The next one picks it up.", unit.rel));
                                }
                                let was = self.here.get(&key).map(Unit::digest);
                                let note = game::receive(&self.stock, &parcel, stage, was.as_deref())?;
                                placed.extend(parcel.unit.files.iter().map(|f| f.rel.clone()));
                                Ok(note)
                            })
                        }
                        Msg::Err(e) => Err(e),
                        _ => return Err(bad("Unexpected answer")),
                    }
                }
                Step::Send => {
                    let parcel = { let _lock = busy(); game::parcel(&self.stock, &key) };
                    match parcel {
                        Ok(parcel) => {
                            wire.send(&Msg::PutPlugin { game, parcel: parcel.clone() })?;
                            send_files(wire, &parcel.unit, &tick)?;
                            answer(wire)?
                        }
                        Err(e) => Err(e),
                    }
                }
                Step::DropHere => game::delete(&self.stock, &key, &unit.digest()).map(|_| None),
                Step::DropThere => {
                    wire.send(&Msg::DropPlugin { game, key: key.clone() })?;
                    answer(wire)?
                }
            };
            match result {
                Ok(note) => {
                    self.done.insert(key);
                    r.notes.extend(note);
                    match step { Step::Get => &mut r.got, Step::Send => &mut r.sent, Step::DropHere => &mut r.removed_here, Step::DropThere => &mut r.removed_there }.push(unit.rel);
                }
                Err(e) => r.errors.push(e),
            }
        }
        Ok(())
    }

    /// What to remember for next time. Steps that weren't done are asked about again.
    pub fn remember(&self) -> Remembered {
        let left = self.steps.iter().map(|(key, _)| key.clone()).filter(|key| !self.done.contains(key)).collect();
        let units = sync::base(&self.here, &self.there, &self.steps, &left, Some(&self.base));
        Remembered { here: self.folders.0.clone(), there: self.folders.1.clone(), units }
    }
}

// ---------------------------------------------------------------- the host's side

/// The game folders a client has been told about, and what was in them.
pub(super) type Listed = BTreeMap<String, (PathBuf, Units)>;

/// Answers a message about plugins. Whether they may sync is checked for each one, so switching it
/// off works at once.
pub(super) fn serve(wire: &mut Wire, dev: &dyn Device, msg: Msg, listed: &mut Listed, mods: &BTreeMap<String, Shelf>, served: &mut Served) -> io::Result<()> {
    let off = || format!("Turn on Sync plugins on {} too", dev.name());
    let result = match msg {
        Msg::Plugins { game } => {
            if !dev.plugins() {
                return wire.send(&Msg::Err(off()));
            }
            match dev.game_folder(&game) {
                Ok(stock) => {
                    let (units, folder) = { let _lock = busy(); (game::units(&stock), game::folder_id(&stock)) };
                    let list = Msg::PluginList { folder, units: units.values().cloned().collect() };
                    listed.insert(game, (stock, units));
                    return wire.send(&list);
                }
                Err(e) => Err(format!("{}: {e}", dev.name())),
            }
        }
        Msg::GetPlugin { game, key } => {
            let parcel = match listed.get(&game) {
                Some((stock, _)) if dev.plugins() => { let _lock = busy(); game::parcel(stock, &key) }
                _ => Err(off()),
            };
            match parcel {
                Ok(parcel) => {
                    wire.send(&Msg::Parcel(parcel.clone()))?;
                    send_files(wire, &parcel.unit, &|_| true)?;
                    served.sent.push(parcel.unit.rel);
                    return Ok(());
                }
                Err(e) => Err(e),
            }
        }
        Msg::PutPlugin { game, parcel } => {
            // The files are on their way already, so when they can't be taken there's no going on.
            let (Some((stock, units)), Some(shelf), true) = (listed.get(&game), mods.get(&game), dev.plugins()) else { return Err(bad(off())) };
            parcel.check().map_err(bad)?;
            let stage = sync::staging(&shelf.mods).map_err(bad)?;
            let was = units.get(&parcel.unit.rel.to_lowercase()).map(Unit::digest);
            recv_files(wire, &parcel.unit, &stage, &|_| true)?.and_then(|_| {
                served.notes.extend(game::receive(stock, &parcel, &stage, was.as_deref())?);
                served.placed.extend(parcel.unit.files.iter().map(|f| f.rel.clone()));
                served.got.push(parcel.unit.rel.clone());
                Ok(())
            })
        }
        Msg::DropPlugin { game, key } => match listed.get(&game) {
            Some((stock, units)) if dev.plugins() => match units.get(&key) {
                Some(unit) => game::delete(stock, &key, &unit.digest()).map(|_| served.removed.push(unit.rel.clone())),
                None => Err(UNLISTED.into()),
            },
            _ => Err(off()),
        },
        _ => return Err(bad("Unexpected message")),
    };
    wire.send(&result.map_or_else(Msg::Err, |_| Msg::Ok))
}
