<p align="center"><img src="docs/brand/rsvr-setup-logo-1024.png" width="96" alt=""></p>

# RSVR Setup

**[Download the latest RSVR Setup](https://github.com/rsvr-apps/RSVR-Setup/releases)**, run it, tick the apps, press Install.

One small installer for the three [rsvr-apps](https://github.com/rsvr-apps):
**RSOverlay**, **RSPlayspace** and **RSFaceTracking**. Tick what you want,
press Install. Written in Rust, MIT OR Apache-2.0.

![RSVR Setup: three apps, one update waiting](docs/store/setup-main.png)

| | |
|---|---|
| ![A fresh PC: all three ticked](docs/store/setup-fresh.png) | ![Installing: download, check, unpack, register](docs/store/setup-installing.png) |
| ![SteamVR running: registration waits until it's closed](docs/store/setup-steamvr-running.png) | ![Remove: settings kept unless you tick it](docs/store/setup-remove.png) |

## Why RSVR Setup

Installing three VR apps by hand means three downloads, three folders, running each once with SteamVR and remembering where they went. RSVR Setup does it in one go: tick the apps, press Install, no administrator needed, and they start with SteamVR from then on.


## What it does

- Lists the three apps with the installed and the latest version. Tick
  some, press **Install** (or **Update**); **Remove...** takes them off again.
- Installs **for your user only**, no administrator: each app goes to
  `%LOCALAPPDATA%\Programs\rsvr-apps\<App>\` with the README and licences
  from its release zip.
- **Registers each app with SteamVR** the way the app does itself, without
  starting SteamVR: its `.vrmanifest` (in `%APPDATA%\<App>\steamvr`, where
  the app writes the same file), its path in Steam's `config\appconfig.json`
  and auto-launch in `config\vrappconfig\<app key>.vrappconfig`. Existing
  entries are kept, the file is backed up (`appconfig.json.rsvr-setup.bak`)
  and written atomically. If SteamVR is running its files are not touched:
  close it and press **Register with SteamVR** (or just start the app with
  SteamVR: it adds itself).
- Adds **Start menu** shortcuts (`rsvr-apps\<App>`) and an **Apps &
  features** entry per app (Publisher rsvr-apps; Uninstall works).
- **Remove** closes nothing: if the app is running it asks you to close it.
  It removes the files, shortcut, Apps & features entry and the SteamVR
  entries (SteamVR closed), and leaves the app's own settings in `%APPDATA%`
  unless you tick *Also remove its settings*.
- Notices a copy installed somewhere else (an unzipped release, a running
  exe) and leaves it alone unless you tick the app anyway.
- **Include test builds** (on while the apps are in beta) also offers
  pre-releases.

The apps update themselves afterwards; RSVR Setup doesn't run in the
background. It checks for a newer RSVR Setup when it opens and offers it in a
banner.

Command line: `rsvr-setup --install all [--stable]`, `--uninstall <App>
[--remove-settings] [--quiet]`, `--sandbox <folder>` (do everything inside
that folder, with a fake Steam and a separate registry key),
`--screenshot <folder>`, `--version`.

## Privacy: exactly what goes online

Anonymous HTTPS GETs to GitHub with a generic User-Agent (`RSVR-Setup`) and
nothing about you or your PC:

1. `api.github.com/repos/rsvr-apps/<App>/releases` for each app, and for
   `RSVR-Setup` itself: when the window opens and when you flip *Include
   test builds*.
2. On Install / Update: the app's `.zip.sha256` and `.zip` from
   `github.com/rsvr-apps/<App>/releases/download/...` (GitHub redirects to
   its download CDN).

Pages and downloads from any other owner or repository are refused, every
download is checked against its SHA-256 file before anything is unpacked, and
zip entries that would leave the install folder are rejected. A log stays on
your PC in `%APPDATA%\RSVR-Setup\rsvr-setup.log`.

## Build

```sh
cargo build --release -p rsvr-app        # target\release\rsvr-setup.exe
cargo test --workspace
```

See [docs/TESTING.md](docs/TESTING.md) and [docs/RELEASING.md](docs/RELEASING.md).

## Credits

Inter (OFL), Tabler Icons (MIT), egui, wgpu, winit. The zip reader is the
[`zip`](https://crates.io/crates/zip) crate (MIT).

Licensed under either of [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE).
