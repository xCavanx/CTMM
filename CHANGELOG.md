# Changelog

All notable changes to CTMM (Cavan Tushonka Mod Manager) are listed here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/).

## 2.2.0 — 2026-12-22

### Added
- **Version shown in the app**, under the CTMM name in the sidebar. Click it for **About CTMM**
  (version, where it was built from, links to the releases).
- **Update check for CTMM itself:** on start, CTMM looks for a newer release on GitHub. If there is
  one, a "⬆ vX available" badge appears in the sidebar with the release notes and a Download
  button. Can be turned off in Settings. (Only in programs built by GitHub; a copy built on your
  own PC doesn't know where to look.)
- **Single-file Linux download** (`CTMM-linux-x86_64`), like `CTMM.exe` on Windows, instead of a
  `.tar.gz`. The program adds its own app-menu entry and desktop icon:
  **Settings → Add CTMM to the app menu**, or `CTMM --install` (`--uninstall` removes it).
  `install-linux.sh` now just runs that.
- `--help` lists the command-line options; `--version` also says which repository the program was
  built from.

## 2.1.0 — 2026-12-22

### Changed
- **New name: CTMM — Cavan Tushonka Mod Manager** (was *Cavan's SPT Mod Manager*). The programs
  are now `CTMM` (Linux) and `CTMM.exe` (Windows), and the window, sidebar and menu entry use the
  new name.
- Settings now live in `%APPDATA%\CTMM` (Windows) and `~/.config/ctmm` (Linux). Settings from the
  old location are read automatically the first time.
- The data folder inside SPT is now `<SPT>/CTMM`. The old `CavanModManager` folder is renamed on
  first start, keeping installed mods, disabled mods, profiles and backups. If it can't be renamed
  (e.g. a file is in use), the old folder keeps being used.
- The app-menu entry is now `ctmm.desktop`; adding it removes the old `cavan-spt-mod-manager`
  entry.
- The setting to use Wayland directly is now `CTMM_WAYLAND=1` (`CAVANMM_WAYLAND=1` still works).
- Mod packs and mod lists keep their file format, so packs and lists made by 2.0 open in 2.1 and
  the other way round.

### Added
- **SPT version picker** on Browse Forge: search mods for your own SPT version (the default), any
  version, or a specific one from the Forge's list (with how many mods each version has).
- MIT license.
- Releases are built by GitHub Actions: every push runs the tests and builds the Windows and Linux
  programs; a push with a new version in `Cargo.toml` (or a pushed version tag) also creates the tag
  and publishes the release with notes from this changelog.

### Fixed
- Add-ons installed from an imported mod list are now placed under their main mod even when the
  main mod was installed by hand or found by name. The main mod also gets linked to the Forge, so
  it's included in update checks.
- The mod-list import window lists each add-on directly under its main mod (and installs them in
  that order), instead of all add-ons at the end.
- Installing an add-on from **Browse Forge** no longer switches to the Mods page; the download
  shows in the status bar.
- Windows: turning a mod off could also remove an SPT folder such as `user/mods` once it was empty,
  because Windows paths mix `\` and `/`. Those folders are now always kept.
- Windows: files from an archive whose folder names differ in case (e.g. `bepinex/Plugins`) are
  recorded under the real folder names (`BepInEx/plugins`).
- SPT's own files are no longer listed as a mod when they use the Tushonka name (e.g.
  "SPTushonka"), or when SPT's client modules sit in a folder with another name. An entry like that
  from an earlier version is removed from the list by itself; if it had been turned off, SPT's
  files are put back in place first.

## 2.0.0 — 2026-11-10

Rewritten in Rust. One self-contained program for Windows and Linux: no Python, Tk or installer
needed. Reads and writes the same settings, manifest, profiles, mod packs and mod lists as 1.x.

### Added
- Drag & drop of mod archives, mod packs and mod lists onto the window.
- **Logs & folders** card on Share & Backup: BepInEx log, server logs, launch logs, SPT, server-mod
  and plugin folders in one click.
- `.zip`, `.7z` and `.tar.*` archives are unpacked by the app itself (7-Zip is only needed for
  `.rar`).
- UI scale changes apply immediately, without a restart.
- Clear message when no file picker can be shown on Linux (install kdialog or zenity, or drag
  files onto the window).
- `--version`, `--spt-info` and `--check-forge` command-line options.

### Changed
- New interface toolkit (egui) with the same sidebar layout, colours and pages as 1.x.
- On Wayland the window runs through XWayland so drag & drop works.
- New profiles are named in a small dialog (**+ New**).

### Fixed
- The interface stays dark when Windows is set to light mode.

## 1.x — 2026-11-03 to 2026-11-08 (Python)

The first versions, written in Python with a Tk interface and released as
*Cavan's SPT Mod Manager*. Features were added in roughly this order:

- Install, enable, disable and uninstall mods from archives; detection of hand-installed mods;
  SPT 3.x and 4.x folder layouts; double-click start on Windows and Linux.
- SPT folders without the `.exe` files (Linux installs with `SPT_Runtime`), and server mods
  in `SPT_Runtime/user/mods` handled correctly.
- Profiles: save the enabled mods under a name and switch between them.
- Mods that ship both client (`BepInEx`) and server parts (e.g. ORBIT) installed completely.
- **Browse the Forge**: search sp-mod.com and install mods with their dependencies.
- Server shown in a terminal window, using `server.sh` / `launcher.sh`; **Stop server**, and no
  second server by accident.
- Downloads up to 10 GB, installing without confirming each mod, quicker profile saving.
- **Combine** several entries into one mod.
- Right-click menus close when clicking elsewhere.
- **Enable all / Disable all**.
- SPT version detection from the server, launcher and `spt-core` files.
- **Mod packs**: zip the mods to keep or share them, laid out like the SPT folder so a friend can
  unzip them straight into their install.
- **Add-ons** (e.g. ORBIT presets, Fika add-ons) install next to their main mod instead of
  replacing it.
- Mods with similar names no longer all show as installed on the Forge page.
- **Mod lists**: export a small list and download everything from the Forge on import.
- Redesigned interface with a sidebar (Mods, Browse Forge, Share & Backup).

