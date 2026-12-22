<img src="icons/128x128.png" width="72" align="right" alt="">

# Baffle

Mod manager for GP Bikes and MX Bikes, on Linux (Steam/Proton) and Windows.

![GP Bikes mods in Baffle](docs/gp-bikes.png)

- **Install** a zip, rar, 7z, pkz, pnt or folder: drop it on the window, or press Add mods. If a file doesn't say where it goes, Baffle asks.
- **Switch mods off** without deleting them. Their files move to `mods.disabled`, next to `mods`, which the game doesn't read.
- **Undo is the trash.** Replaced and removed mods go there.
- **Updates itself.** When there's a new release, a button shows up in the title bar.

![MX Bikes mods in Baffle](docs/mx-bikes.png)

## Download

Get it from [Releases](https://github.com/viik2k/Baffle/releases/latest).

- **Linux:** the `.AppImage`. Put it where you want to keep it, make it executable and run it. The first start adds Baffle to the app menu and the desktop. If you move the file, start it once from its new place and the icons follow. It needs `bsdtar` (Debian and Ubuntu: `libarchive-tools`; Arch: `libarchive`).
- **Windows:** the `-setup.exe`. It isn't code-signed, so SmartScreen will warn you. Windows is new and has had little testing.

On start, Baffle asks GitHub whether there is a newer release. It makes no other connections of its own.

Keys: `/` search, `Ctrl+1` GP Bikes, `Ctrl+2` MX Bikes.

## Which mods folder

The one you chose in the menu, else `folder=` under `[mods]` in the game's .ini, else `Documents/PiBoSo/<game>/mods`.
On Linux that is looked for inside the game's Proton prefix first, then in your own Documents.

## Build

    cargo run --release
    cargo test

Needs Rust and `bsdtar`. On Linux also the WebKitGTK 4.1 development package. A copy built this way doesn't update itself.

- `src/mods.rs`: finds, installs, moves and removes mods. No UI code.
- `src/main.rs`: finds the games, updates, and the commands the UI calls.
- `src/shortcuts.rs`: the menu entry and desktop icon on Linux.
- `ui/`: the interface. Plain HTML, CSS and JS, no build step.

## Release

Changes collect on `staging`, so one release ships them together. `main` is what's released.

1. On `staging`, raise `version` in `Cargo.toml`, run `cargo build`, commit.
2. `git switch main && git merge staging && git tag v0.2.0 && git push origin main v0.2.0`. GitHub builds and signs a draft release.
3. Try the draft, then publish it. Every installed copy offers it from then on.

Updates are signed with the `TAURI_SIGNING_PRIVATE_KEY` repository secret. If that key is lost, installed copies can't be updated any more.

## Credits

GPL-3.0-or-later. The install rules started out in [mxb-mods](https://github.com/viik2k/mxb-mods).
Fonts: Inter (SIL Open Font License) and TeX Gyre Heros Condensed (GUST Font License, based on LPPL 1.3c).
Built with Claude Code.

A fan project, not affiliated with PiBoSo. GP Bikes and MX Bikes belong to PiBoSo. The header art is loaded from your own Steam library, not shipped with the app.
