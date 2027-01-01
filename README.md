<img src="icons/128x128.png" width="72" align="right" alt="">

# Baffle

Mod manager for GP Bikes and MX Bikes, on Linux (Steam/Proton), Steam Deck and Windows.

![GP Bikes mods in Baffle](docs/gp-bikes.png)

- **Install** any mod: drop it on the window, or press Add mods. Bikes, tracks, paints, gear, plugins, ReShade, menus and sounds, zipped or not, and packs of several archives in one. Baffle works out what it is, and asks when it can't tell.
- **Import** the mods you have already, from other mod managers, another copy of the game, a Windows disk or a backup. See [below](#coming-from-somewhere-else).
- **Switch mods off** without deleting them. Their files move to `mods.disabled`, next to `mods`, which the game doesn't read. Plugins and other mods in the game's own folder can be switched off too, and the game's own files they replaced come back.
- **Switch many at once.** Filter or search, then press ⋯ and switch off everything in the list. Undo puts each mod back how it was.
- **Mod sets.** Save what's on as "Race night" or "MX practice", then switch between them from the ⋯ menu. Mods you add later stay how they are.
- **Find doubles.** In the ⋯ menu: mods that are there twice, and paints for bikes you've removed, with the space they use.
- **Undo is the trash.** Replaced and removed mods go there, and the message after removing one has an Undo button.
- **Syncs with your other device.** Install a mod on the PC and it's on the Steam Deck too, straight over your own network.
- **Updates itself.** When there's a new release, a button shows up in the title bar.

![MX Bikes mods in Baffle](docs/mx-bikes.png)

## Download

Get it from [Releases](https://github.com/viik2k/Baffle/releases/latest).

- **Steam Deck:** `Baffle-Steam-Deck-Installer.desktop`. See [below](#steam-deck).
- **Linux:** the `.AppImage`. Put it where you want to keep it, make it executable and run it. The first start adds Baffle to the app menu and the desktop. If you move the file, start it once from its new place and the icons follow. It needs `bsdtar` (Debian and Ubuntu: `libarchive-tools`; Arch: `libarchive`).
- **Windows:** the `-setup.exe`. It isn't code-signed, so SmartScreen will warn you. Windows is new and has had little testing.

On start, Baffle asks GitHub whether there is a newer release. Apart from syncing with a device you connected, it makes no other connections of its own.

Keys: `/` search, `Ctrl+1` GP Bikes, `Ctrl+2` MX Bikes, arrows to move around.

## Steam Deck

1. In Desktop Mode, download [Baffle-Steam-Deck-Installer.desktop](https://github.com/viik2k/Baffle/releases/latest/download/Baffle-Steam-Deck-Installer.desktop).
2. Double-click it in your Downloads folder, and choose to run it if you're asked.

It downloads Baffle to `~/Applications`, adds it to Steam and starts it. Running it again updates or repairs it. It needs no password.

Chrome saves the file with `.download` at the end; rename it to end in `.desktop`. Or skip the file and paste this in Konsole:

    curl -fsSL https://github.com/viik2k/Baffle/releases/latest/download/install-steam-deck.sh | bash

In Game Mode Baffle fills the screen and works with the controller: A opens, B goes back, X switches a mod on or off, Y searches, LB and RB change the game, LT and RT the filter, the View button adds mods. Add mods lists what's in Downloads, on the desktop and on the SD card, and installs everything new at once. Start each game once first, so it can make its mods folder.

## Coming from somewhere else

Mods in the game's own mods folder are in the list right away, whoever put them there. For the rest, Baffle looks around the first time it starts, and later when you choose *Import mods* in the ⋯ menu. You choose what comes along. It finds:

- What other mod managers switched off: CoreMX's own folder, and mods renamed to `.disabled` or `.off`, which MX Bikes Mod Manager for Linux does and people do by hand. Plugins too. These move to where Baffle keeps them, and stay off.
- Other folders with mods, in or next to the mods folder.
- Other copies of the game: in Steam, Heroic, Lutris, Bottles, Faugus, PlayOnLinux, CrossOver or plain Wine, in another Documents folder or OneDrive, and on other drives, like the Windows you came from.

For anything else, choose the folder. It can be a backup, a USB stick, a mod manager that keeps a folder for each mod, or a pile of downloads.

- Mods from elsewhere are copied, so the old place stays how it was. They're on or off like they were there.
- A mod you have already is left alone, also when the other one is a different version.
- Plugins in another copy of the game don't come along, because some need more than their own file. Install those again.

## Sync two devices

1. On the PC, press ⇄ and turn on *Make this PC the host*.
2. On the Deck, press ⇄ and choose the PC.
3. Both show a code. If it's the same, say yes on both.

The Deck then shows what would be copied, and copies it when you agree. After that it syncs by itself while Baffle is open on both: at start, after a change on the Deck, and every minute while its window is in front.

- New and changed mods go both ways. If a mod changed on both, the host's version wins.
- A mod deleted on one is deleted on the other. Deleted and replaced mods go to the trash there.
- If a mods folder turns up empty or somewhere else, nothing is deleted. Baffle asks first, as if it was the first time.
- Plugins and other mods in the game's own folder sync only if you turn on *Sync plugins too* on both devices. See below.
- Switching mods on and off stays separate, so the Deck can run fewer of them.
- Mod sets go both ways too. Deleting one deletes it on both, and if a set changed on both, the host's version wins.

### Plugins

Plugins are programs that run with the game, so *Sync plugins too* starts off. Turn it on for a device you trust.

- Only what Baffle installed is synced. Plugins copied in by hand stay where they are.
- The device that connects lists each copy and deletion, and does the ones you tick. It doesn't do any by itself.
- The host takes what that device sends while its switch is on.
- A new version of a plugin brings its own settings files. The old ones go to the trash.
- A reinstalled game folder deletes nothing on the other device.

Both devices need the same version of the sync, so update both when Baffle says they differ.

It works between any two devices, not only with a Deck. Everything is encrypted, and only devices you said yes to get in.

If the host isn't found: both have to be on the same network, and the host's firewall has to let port 47829 in, TCP and UDP. Windows asks about that the first time; allow it on private networks. You can also enter the address the host shows.

## Which mods folder

The one you chose in the menu (choosing the game's folder in Documents works too), else `folder=` under `[mods]` in the game's .ini, else `Documents/PiBoSo/<game>/mods`.
It can be a link to another drive.
On Linux that is looked for inside the game's Proton prefix first, then in your own Documents.

Plugins (`.dlo`), ReShade and changed menus go in the folder the game is installed in. Baffle finds that through Steam, or you choose it in the menu. What it put there is written down in `.baffle` in that folder. Under Proton a mod with its own `.dll` also needs a launch option in Steam, which Baffle shows you.

## Build

    cargo run --release
    cargo test

Needs Rust and `bsdtar`. On Linux also the WebKitGTK 4.1 development package. A copy built this way doesn't update itself.

- `src/mods.rs`: finds, installs, moves and removes mods. No UI code.
- `src/mods/detect.rs`: works out what's in an archive and where it goes.
- `src/mods/game.rs`: plugins and other mods in the game's own folder.
- `src/mods/doubles.rs`: finds what's there twice.
- `src/main.rs`: finds the games, updates, and the commands the UI calls.
- `src/mods/import.rs`: finds mods in other places and brings them in.
- `src/mods/sync.rs`: compares the mods of two devices and puts what arrives in place.
- `src/sets.rs`: saves mod sets, and merges those of two devices.
- `src/link.rs`: finding, pairing with and talking to the other device.
- `src/link/plugins.rs`: the part of a sync for the game's own folder.
- `src/devices.rs`: remembers devices, spots a Steam Deck, and the commands for both.
- `src/shortcuts.rs`: the menu entry and desktop icon on Linux.
- `steam-deck/`: the Steam Deck installer, which every release includes.
- `ui/`: the interface. Plain HTML, CSS and JS, no build step.

## Release

Changes collect on `staging`, so one release ships them together. `main` is what's released.

1. On `staging`, raise `version` in `Cargo.toml`, run `cargo build`, commit.
2. `git switch main && git merge staging && git tag v0.3.0 && git push origin main v0.3.0`. GitHub builds and signs a draft release.
3. Try the draft, then publish it. Every installed copy offers it from then on.

Updates are signed with the `TAURI_SIGNING_PRIVATE_KEY` repository secret. If that key is lost, installed copies can't be updated any more.

## Credits

GPL-3.0-or-later. The install rules started out in [mxb-mods](https://github.com/viik2k/mxb-mods).
Fonts: Inter (SIL Open Font License) and TeX Gyre Heros Condensed (GUST Font License, based on LPPL 1.3c).
Built with Claude Code.

A fan project, not affiliated with PiBoSo. GP Bikes and MX Bikes belong to PiBoSo. The header art is loaded from your own Steam library, not shipped with the app.
