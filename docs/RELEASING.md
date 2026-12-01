# Releasing RSVR Setup

1. Set the version in the root `Cargo.toml` (`[workspace.package] version`).
2. Write the notes in `docs/releases/<tag>.md` (what's new, known issues).
   Visual changes get screenshots (`rsvr-setup --screenshot docs/store`),
   linked pinned to the tag.
3. Tag and push. **Pushing the tag publishes the release straight away.**

   ```sh
   git tag v0.1.0-beta.1 && git push origin v0.1.0-beta.1   # pre-release
   git tag v0.1.0        && git push origin v0.1.0           # stable
   ```

The workflow (`.github/workflows/release.yml`, repository
`rsvr-apps/RSVR-Setup`) checks the tag against the Cargo version, runs tests
and clippy, builds with `RSVR_VERSION` / `RSVR_COMMIT` stamped in, and
publishes `RSVR-Setup-<tag>-windows-x64.exe` plus its `.sha256`. Two Linux
jobs then join the same release: `RSVR-Setup-<tag>-linux-x64` and
`-linux-arm64` (the Steam Frame; built on GitHub's `ubuntu-24.04-arm`
runner), each as a bare program (what the in-app update check downloads)
and a `.tar.gz`, with `.sha256` files.

## Updates

Local builds (no `RSVR_VERSION`) never check. A release build asks
`api.github.com/repos/rsvr-apps/RSVR-Setup/releases` when the window opens
and shows a banner if a newer version exists (pre-releases only with
*Include test builds*). *Update now* downloads the `.exe`, checks its
SHA-256, renames the running exe aside, writes the new one and restarts.
