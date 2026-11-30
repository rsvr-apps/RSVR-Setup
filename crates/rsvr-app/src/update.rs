//! RSVR Setup's own updates: one anonymous request asks GitHub whether a
//! newer release of `rsvr-apps/RSVR-Setup` exists; the window then offers
//! it. Same pattern as the apps' updaters: checksum first, the exe swapped
//! in by renaming the running one aside. Local builds never check.

use crate::net::{sha256, Net};
use anyhow::{ensure, Context, Result};
use rsvr_core::release::{self, Package, Release};
use rsvr_core::version::Version;
use std::path::Path;

/// This program's repository.
pub const REPO: &str = "RSVR-Setup";

/// This build's version: the release tag it was made from (stamped by the
/// release workflow), else the Cargo version with "-dev".
pub const CURRENT: &str = match option_env!("RSVR_VERSION") {
    Some(v) => v,
    None => concat!(env!("CARGO_PKG_VERSION"), "-dev"),
};

/// Short commit a release was built from (none for local builds).
pub const COMMIT: Option<&str> = option_env!("RSVR_COMMIT");

/// A build compiled locally (not by the release workflow): it never checks
/// for or installs updates.
pub fn is_dev_build() -> bool {
    option_env!("RSVR_VERSION").is_none()
}

/// "RSVR Setup 0.1.0-beta.1 (d8843e6)".
pub fn version_line() -> String {
    match COMMIT {
        Some(c) => format!("RSVR Setup {CURRENT} ({c})"),
        None => format!("RSVR Setup {CURRENT}"),
    }
}

/// The newest release newer than `current`, if any (`None` also when
/// GitHub can't be reached: a missed check isn't worth a message).
pub fn check(net: &dyn Net, current: &str, include_test: bool) -> Option<Release> {
    if is_dev_build() {
        return None;
    }
    let body = net.api(&release::api_path(REPO), 2 << 20).ok()?;
    let r = release::newest_from_json(REPO, &String::from_utf8(body).ok()?, include_test)?;
    (r.version > Version::parse(current)?).then_some(r)
}

/// Download `r`'s exe, check it, swap it for the running exe.
pub fn apply(net: &dyn Net, r: &Release, progress: &mut dyn FnMut(Option<f32>)) -> Result<()> {
    let Package::Exe { url, sha_url } = &r.package else {
        anyhow::bail!("this release has no program to download");
    };
    for u in [url, sha_url] {
        ensure!(
            release::is_download(REPO, u),
            "refusing to download from {u}"
        );
    }
    let sha = String::from_utf8(net.download(sha_url, 4096, &mut |_, _| {})?)?;
    let want = release::parse_sha256(&sha).context("the checksum file is unreadable")?;
    let bytes = net.download(url, 64 << 20, &mut |g, t| {
        progress(t.map(|t| g as f32 / t.max(1) as f32))
    })?;
    ensure!(
        sha256(&bytes)? == want,
        "the download is damaged (checksum doesn't match)"
    );
    ensure!(
        bytes.starts_with(b"MZ"),
        "the download isn't a Windows program"
    );
    swap_in(&std::env::current_exe()?, &bytes)
}

/// Put `bytes` where `exe` is: the current file is renamed aside (Windows
/// allows renaming a running exe) and put back on any failure.
pub fn swap_in(exe: &Path, bytes: &[u8]) -> Result<()> {
    let old = exe.with_extension("old.exe");
    let tmp = exe.with_extension("new.exe");
    std::fs::write(&tmp, bytes)
        .map_err(|e| anyhow::anyhow!("can't write next to {}: {e}", exe.display()))?;
    let _ = std::fs::remove_file(&old);
    if let Err(e) = std::fs::rename(exe, &old) {
        let _ = std::fs::remove_file(&tmp);
        anyhow::bail!("can't replace {}: {e}", exe.display());
    }
    if let Err(e) = std::fs::rename(&tmp, exe) {
        let _ = std::fs::rename(&old, exe);
        let _ = std::fs::remove_file(&tmp);
        anyhow::bail!("can't install the new version: {e}");
    }
    Ok(())
}

/// Remove what the last update left behind (at start).
pub fn cleanup() {
    if let Ok(exe) = std::env::current_exe() {
        for f in [exe.with_extension("old.exe"), exe.with_extension("new.exe")] {
            let _ = std::fs::remove_file(f);
        }
    }
}

/// Start the new exe and let this one exit.
pub fn restart() -> Result<()> {
    std::process::Command::new(std::env::current_exe()?)
        .args(std::env::args().skip(1))
        .spawn()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swap_replaces_the_exe_and_keeps_the_old_one_aside() {
        let tmp = tempfile::tempdir().unwrap();
        let exe = tmp.path().join("rsvr-setup.exe");
        std::fs::write(&exe, b"MZold").unwrap();
        swap_in(&exe, b"MZnew").unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"MZnew");
        assert_eq!(
            std::fs::read(exe.with_extension("old.exe")).unwrap(),
            b"MZold"
        );
        assert!(!exe.with_extension("new.exe").exists());
    }

    #[test]
    fn a_locked_exe_is_left_untouched() {
        use std::os::windows::fs::OpenOptionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let exe = tmp.path().join("rsvr-setup.exe");
        std::fs::write(&exe, b"MZold").unwrap();
        // Open without FILE_SHARE_DELETE: not even a rename gets through.
        let _held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&exe)
            .unwrap();
        assert!(swap_in(&exe, b"MZnew").is_err());
        assert_eq!(std::fs::read(&exe).unwrap(), b"MZold");
        assert!(!exe.with_extension("new.exe").exists());
    }

    #[test]
    fn local_builds_never_check() {
        struct Never;
        impl Net for Never {
            fn api(&self, _: &str, _: usize) -> Result<Vec<u8>> {
                panic!("a local build asked GitHub");
            }
            fn download(
                &self,
                _: &str,
                _: usize,
                _: &mut dyn FnMut(u64, Option<u64>),
            ) -> Result<Vec<u8>> {
                panic!("a local build downloaded");
            }
        }
        assert!(is_dev_build());
        assert!(check(&Never, "0.0.1", true).is_none());
    }
}
