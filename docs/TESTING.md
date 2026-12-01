# Testing

Nothing here touches your real Steam config, registry, Start menu or
`%LOCALAPPDATA%\Programs`: tests use temp folders, fakes and injected paths.

```sh
cargo test --workspace                 # everything below
cargo test --workspace -- --ignored    # + one real request to GitHub
cargo clippy --workspace --all-targets -- -D warnings
cargo deny check
```

## Harnesses

| What | Where | How |
|---|---|---|
| **Release list and allow-list** | `rsvr-core/src/release.rs` | Sample `/releases` JSON, no network: newest wins, test builds on / off, drafts and releases without a package skipped, zip preferred over bare exe, other owners / repos / hosts / `..` rejected, checksum files parsed. |
| **Versions** | `rsvr-core/src/version.rs` | semver order with `-beta.N`; the version an app prints (RSOverlay's lossy clap line is not trusted). |
| **SteamVR files** | `rsvr-core/src/steamvr.rs` | The manifest per app (keys, args, image / actions only where the app has them), `appconfig.json` edited in a temp Steam: other entries and unknown keys kept, no duplicates under other slashes / case, backup byte-identical, atomic write, a broken file is never overwritten, auto-launch not flipped back, removal leaves other apps. |
| **Install / remove** | `rsvr-core/src/install.rs` | Real zips built in memory: unpack, licences kept, path traversal refused, update keeps the user's files, a failed swap restores the old exe, a running exe (held open) blocks install and removal with nothing changed, SteamVR running leaves its files alone, no Steam, settings kept unless asked. |
| **Linux / Steam Frame** | `rsvr-core/src/{apps,release,steamvr,install,xdg}.rs`, `rsvr-app/src/ops.rs` | The platform is a value, so these run on Windows too: which app is offered on which CPU and the asset picked (tarball, else bare program; none -> not offered), the manifest key per CPU (`binary_path_linux_arm` on the Frame), `openvrpaths.vrpath` and XDG folders, `vrserver` detection, stale same-app-key registrations replaced and never doubled, tarballs unpacked safely (no links or `..`, program executable), desktop entry quoting, a whole fake install / remove on x64 and arm64. Only the `/proc`, flock and window code is Linux-only (built and tested by the Linux CI jobs). |
| **Other installs** | `rsvr-core/src/existing.rs` | A manifest or running exe elsewhere is found; our own is not. |
| **Whole flow** | `rsvr-app/src/ops.rs` | A fake GitHub (release JSON, zips, checksums) and a fake `System` (processes, shortcut, registry): install all three, a SHA mismatch installs nothing, foreign URLs never reach the network, SteamVR running then Register, remove with SteamVR running refused, a copy elsewhere noticed. |
| **Window** | `rsvr-app/src/ui.rs` | Real egui frames with pointer clicks at each control's drawn spot: first-scan ticks, Install, Remove asks first, Cancel, the test-builds switch, Register only with SteamVR closed, the uninstall window. |
| **Updater** | `rsvr-app/src/update.rs` | The swap, a locked exe left untouched, local builds never asking GitHub. |
| **Images** | `rsvr-setup --screenshot DIR` | Headless renders of the window states (`docs/store`). Look at them to check layout. |
| **Real run, sandboxed** | `rsvr-setup --sandbox DIR --install all` | The real exe, real GitHub, real zips, real shortcuts and registry writes, all redirected into DIR and `HKCU\Software\RSVR-Setup-Sandbox` (delete both afterwards). Then `--uninstall <App> --quiet` from the installed copy. |

## Still needs a person with SteamVR

- That SteamVR accepts the edited `appconfig.json` / `vrappconfig` and lists
  the apps under *Startup*, and starts them with the right arguments.
- What SteamVR does with a manifest whose `actions.json` isn't written yet
  (it is left out of the manifest until the app has run once).
