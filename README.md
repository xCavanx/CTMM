<p align="center">
  <img src="assets/icon.png" width="96" alt="CTMM icon">
</p>

<h1 align="center">CTMM — Cavan Tushonka Mod Manager</h1>

<p align="center">
  A desktop mod manager for <b>SPT (Single Player Tarkov)</b> on <b>Windows</b> and <b>Linux</b>.<br>
  One program, no installer, no Python — download it and double-click.
</p>

![CTMM's Mods page](docs/screenshot-mods.png)

## Contents

- [Download](#download)
- [Features](#features)
- [Getting started](#getting-started)
- [Running SPT on Linux](#running-spt-on-linux)
- [Where things are stored](#where-things-are-stored)
- [Coming from Cavan's SPT Mod Manager](#coming-from-cavans-spt-mod-manager)
- [Building from source](#building-from-source)
- [Troubleshooting](#troubleshooting)
- [Credits](#credits)
- [License](#license)

## Download

Get the latest version from the [**Releases**](../../releases) page:

| System | File | How to start |
|---|---|---|
| Windows 10 / 11 | `CTMM.exe` | Double-click it. |
| Linux (CachyOS, Arch, Ubuntu 22.04+, …) | `CTMM-linux-x86_64` | Allow it to run once (see below), then double-click it. |

Windows may show a SmartScreen warning because the program isn't signed: click
*More info → Run anyway*.

**Linux:** a file downloaded from GitHub isn't allowed to run yet. Once, right-click it →
*Properties* → *Permissions* → tick **Is executable** (or run `chmod +x CTMM-linux-x86_64`). Put it
where you want to keep it, then double-click it. For an **app-menu entry and a desktop icon**, open
**Settings → Add CTMM to the app menu** (or run `./CTMM-linux-x86_64 --install`); **Remove** /
`--uninstall` takes them away again.

## Features

### Mods
- **Install** `.zip`, `.7z`, `.rar` and `.tar.*` archives, single `.dll` files or extracted
  folders — pick several at once, or **drag them onto the window**.
- **Knows where files go**: `BepInEx/...` → client plugins, `user/mods/...` (SPT 3.x) or
  `SPT/user/mods/...` (SPT 4.x, also `SPT_Runtime/`) → server mods. Wrapper folders
  (`MyMod-1.2.3/BepInEx/...`) and wrong upper/lower case are fixed. Unusual archives are guessed
  (from `package.json`, a bare `plugins/` folder, or what the DLLs are built against) and shown to
  you before anything is installed.
- **Updates** replace the old version and can **keep your config files**.
- **Enable / disable** without deleting anything (click the ● dot, double-click, or press Space).
  **Enable / disable all** works on everything or only on what the search/filter shows.
- **Uninstall** removes exactly the files a mod installed; files shared with other mods stay.
- **Add-ons** (e.g. ORBIT's presets, Fika add-ons) install next to their main mod, are listed under
  it (↳) and follow it when it's turned on or off. If an add-on overwrites some of the main mod's
  files, the originals come back when you remove the add-on.
- **Combine** entries that belong together (e.g. a hand-installed mod that shows up twice).
- Mods you **installed by hand are detected** and can be managed too. SPT's own files (SPT, AKI
  and Tushonka builds) are recognised and never listed as mods.

### Profiles
Named sets of enabled mods (*Hardcore*, *Vanilla+*, …). Switch in the **Profile** box; **+ New**
saves the current set. Switching never deletes anything. Auto-save keeps the active profile up to
date (or turn it off and use **Save now**, Ctrl+S).

### Browse the Forge
![Browse the Forge](docs/screenshot-forge.png)

- Search [sp-mod.com](https://sp-mod.com) from inside the app and install any version with one
  click. Pick which **SPT version** to show mods for — your own (the default), any version, or a
  specific one from the Forge's list — and optionally only Fika-compatible mods.
- Missing **dependencies** are offered too (e.g. SAIN → Waypoints + BigBrain), and a mod's
  **add-ons** are listed with their own Install button.
- **Check for updates** finds newer versions of your installed mods — hand-installed ones are
  matched by name — and updates them all.
- Downloads of up to 10 GB, with a free-space check, progress and Cancel. Mods hosted elsewhere
  (Mega, Google Drive, …) open in your browser.
- Uses the Forge's public API; no account or key needed.

### Share & Backup
- **Mod list** — a tiny `.json` with names, versions and Forge links. A friend imports it and CTMM
  downloads everything (✓ installed / ⬇ download / ✗ not found), including dependencies and
  add-ons, and can save it as a profile.
- **Mod pack** — a `.zip` with the mods themselves, laid out like an SPT folder (with a
  `README.txt`). Unzip it into SPT, or import it in CTMM to restore versions, on/off state and
  profiles. Works offline and for mods that aren't on the Forge.
- **Profile backup** of your SPT characters, **copy mod list as text** (for Discord or bug
  reports), and one-click access to the **BepInEx / server / launch logs** and mod folders.

### Playing
- **▶ PLAY** starts the SPT server, waits until it answers, then opens the launcher.
- The server runs in its own window (a terminal on Linux — Konsole, GNOME Terminal, kitty, … — or
  a console on Windows) so you can watch it. **Stop** and **Restart** work even for a server
  started outside CTMM, and a second server is never started by accident.

### Everything else
- Works with **SPT 3.x and 4.x** and shows the detected SPT version.
- Dark interface with a sidebar (**Mods**, **Browse Forge**, **Share & Backup** — Ctrl+1/2/3), an
  activity log that opens by itself on errors, and **UI scaling** for 4K screens.
- **Knows its own version:** shown under the CTMM name (click it for *About*). On start CTMM checks
  GitHub for a newer release and shows a "⬆ vX available" badge with the release notes and a
  download link (can be turned off in Settings).

## Getting started

1. Start CTMM. It looks for SPT in the usual places (`C:\SPT`, `~/Games/*`, Wine/Proton prefixes,
   Bottles, …).
2. If it didn't find it, click **Change folder** (bottom left) and pick the folder that contains
   `BepInEx` and `EscapeFromTarkov.exe`.
3. Add mods with **+ Add mods**, by dragging archives onto the window, or from **Browse Forge**.
4. Press **▶ PLAY**.

If the SPT version shows as *unknown*, enter it under **Settings → SPT version** (it's used to
show compatible mods on the Forge).

## Running SPT on Linux

If your SPT install has `server.sh` / `launcher.sh` (in the SPT folder, `SPT/` or `SPT_Runtime/`),
CTMM uses them. Otherwise it runs SPT's `.exe` files through Wine. In **Settings** you can set:

- **Wine / Proton runner** — `wine` (default), `umu-run`, or the full path to a Proton `wine`
  binary — and the **WINEPREFIX** SPT lives in, or
- **Custom server / launcher commands**, e.g. `lutris lutris:rungameid/3`. Placeholders:
  `{exe}`, `{game_dir}`, `{server_dir}`.

Notes:
- File pickers use **kdialog** (KDE) or **zenity** (GNOME) when installed, otherwise the desktop
  portal. You can always drag files onto the window instead.
- `.rar` archives need 7-Zip (`sudo pacman -S 7zip`) or `bsdtar`. `.zip`, `.7z` and `.tar.*` are
  handled by CTMM itself.
- On Wayland the window runs through XWayland so that drag & drop works. Start CTMM with
  `CTMM_WAYLAND=1` to use Wayland directly.

## Where things are stored

| What | Where |
|---|---|
| CTMM's settings | Windows: `%APPDATA%\CTMM\settings.json` · Linux: `~/.config/ctmm/settings.json` |
| Installed mods and profiles | `<SPT folder>/CTMM/manifest.json` |
| Disabled mods | `<SPT folder>/CTMM/disabled/` |
| Profile backups | `<SPT folder>/CTMM/backups/` |
| Server/launcher output (without a terminal) | `<SPT folder>/CTMM/logs/` |
| Downloads while installing | `<SPT folder>/CTMM/tmp/` (cleaned up automatically) |

## Coming from Cavan's SPT Mod Manager

CTMM is the new name of *Cavan's SPT Mod Manager*. Your setup carries over by itself:

- Settings from the old location (`%APPDATA%\CavanSPTModManager` / `~/.config/cavan-spt-mod-manager`)
  are read the first time CTMM starts.
- The `CavanModManager` folder inside your SPT folder is renamed to `CTMM` on first start, with
  your mods, disabled mods, profiles and backups.
- Mod packs and mod lists made by either version open in the other.
- On Linux, **Settings → Add CTMM to the app menu** replaces the old menu entry with the new one.

See [CHANGELOG.md](CHANGELOG.md) for what changed in each version.

## Building from source

CTMM is written in [Rust](https://www.rust-lang.org/) with the [egui](https://github.com/emilk/egui)
interface toolkit. Install Rust from <https://rustup.rs>
(CachyOS/Arch: `sudo pacman -S rustup && rustup default stable`).

```bash
./build-linux.sh            # → dist/CTMM
```

The Windows program can be built on Linux as well (one-time setup:
`sudo pacman -S mingw-w64-gcc && rustup target add x86_64-pc-windows-gnu`):

```bash
./build-linux.sh --windows  # → dist/CTMM and dist/CTMM.exe
```

On Windows, double-click `build-windows.bat` (needs Rust with the Visual Studio build tools)
→ `dist\CTMM.exe`.

Run the tests (they use fake SPT installs and a local web server; nothing is downloaded from the
Forge):

```bash
cargo test
```

### Releasing a new version

Builds and releases are done by GitHub Actions (`.github/workflows/build.yml`). Every push builds
both programs and runs the tests.

1. Set the new version in `Cargo.toml` (e.g. `version = "2.2.0"`) and add a `## 2.2.0 — <date>`
   section at the top of `CHANGELOG.md`.
2. Commit and push to the main branch.
3. Because there's no release `v2.2.0` yet, the workflow creates the tag, builds `CTMM.exe` and
   `CTMM-linux-x86_64`, and publishes the release with the notes from that `CHANGELOG.md` section.

Pushing a tag yourself (`git tag v2.2.0 && git push origin v2.2.0`) works too; the tag must match
the version in `Cargo.toml`. To rebuild the release of an existing tag, use
*Actions → Build → Run workflow* and enter the tag.

### Project layout

```
src/main.rs        Start-up, command-line options, window
src/gui/           Interface: sidebar & background jobs (mod.rs), Mods page, Browse Forge page,
                   Share & Backup page, dialogs, theme, native file pickers
src/manager.rs     Installed mods: install/update, enable/disable, add-ons, profiles, combine
src/spt.rs         Finding SPT, its layout (3.x / 4.x) and version
src/archive.rs     Unpacking .zip / .7z / .tar / .rar safely
src/forge.rs       Forge (sp-mod.com) API: search, versions, add-ons, updates, downloads
src/modpack.rs     Mod packs (.zip laid out like the SPT folder)
src/modlist.rs     Shareable mod lists: what to download from the Forge
src/runner.rs      Start / detect / stop the server and launcher
src/config.rs      Settings
tests/             Tests with fake SPT installs
assets/            Icon and fonts
docs/              Screenshots
```

## Troubleshooting

- **What does CTMM see in my SPT folder?**
  `CTMM --spt-info /path/to/SPT` prints the detected layout, server folder, SPT version and
  launch scripts.
- **Can CTMM reach the Forge?** `CTMM --check-forge`
- **Something failed:** click **Activity** at the bottom right for the full log, or open the
  BepInEx / server logs from **Share & Backup → Logs & folders**.
- **The window doesn't open on Windows:** CTMM needs OpenGL 2 or newer; update your graphics
  driver.

## Credits

- Mod data from the [SPT Forge](https://sp-mod.com) public API.
- Fonts: [Inter](https://rsms.me/inter/) and [DejaVu Sans](https://dejavu-fonts.github.io/), both
  under open font licences (see `assets/fonts/`).
- Not affiliated with SPT, the SPT Forge or Battlestate Games.

## License

CTMM is released under the [MIT License](LICENSE). The bundled fonts keep their own licences
(see `assets/fonts/`).
