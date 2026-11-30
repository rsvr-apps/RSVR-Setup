//! Installs of the apps somewhere else (an unzipped release, a Steam
//! copy, a build from source): found from what the app itself leaves
//! behind, so they can be offered "leave it alone".

use crate::apps::App;
use crate::steamvr::{manifest_binary, same_path};
use std::path::{Path, PathBuf};

/// How an install elsewhere was noticed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Found {
    /// The app's own `.vrmanifest` (in `%APPDATA%\<App>\steamvr`) starts
    /// that exe with SteamVR.
    Manifest,
    /// That exe is running right now.
    Running,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Existing {
    pub exe: PathBuf,
    pub found: Found,
}

/// Installs of `app` other than `ours`. `manifest`: the text of the app's
/// own `.vrmanifest` if there is one; `running`: full paths of running
/// processes; `exists`: does a file exist (a manifest of a deleted copy
/// is stale and ignored).
pub fn find(
    app: &App,
    ours: &Path,
    manifest: Option<&str>,
    running: &[PathBuf],
    exists: &dyn Fn(&Path) -> bool,
) -> Vec<Existing> {
    let ours_s = ours.to_string_lossy();
    let mut out: Vec<Existing> = Vec::new();
    let mut add = |exe: PathBuf, found: Found| {
        let s = exe.to_string_lossy();
        if !same_path(&s, &ours_s) && !out.iter().any(|e| same_path(&e.exe.to_string_lossy(), &s)) {
            out.push(Existing { exe, found });
        }
    };
    for p in running {
        let is_app = p
            .file_name()
            .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(app.exe));
        if is_app {
            add(p.clone(), Found::Running);
        }
    }
    if let Some(exe) = manifest.and_then(manifest_binary) {
        if exists(&exe) {
            add(exe, Found::Manifest);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::{OVERLAY, PLAYSPACE};
    use crate::steamvr::manifest_json;

    const OURS: &str = r"C:\Users\me\AppData\Local\Programs\rsvr-apps\RSOverlay\rsoverlay.exe";

    fn manifest_at(exe: &str) -> String {
        manifest_json(&OVERLAY, Path::new(exe), Path::new(r"C:\a\steamvr"), false)
    }

    #[test]
    fn our_own_install_is_not_foreign() {
        let m = manifest_at(&OURS.to_lowercase().replace('\\', "/"));
        let r = find(
            &OVERLAY,
            Path::new(OURS),
            Some(&m),
            &[PathBuf::from(OURS)],
            &|_| true,
        );
        assert!(r.is_empty());
    }

    #[test]
    fn another_exe_in_the_manifest_is_found_if_it_still_exists() {
        let m = manifest_at(r"D:\tools\RSOverlay\rsoverlay.exe");
        let r = find(&OVERLAY, Path::new(OURS), Some(&m), &[], &|_| true);
        assert_eq!(
            r,
            vec![Existing {
                exe: PathBuf::from(r"D:\tools\RSOverlay\rsoverlay.exe"),
                found: Found::Manifest
            }]
        );
        assert!(find(&OVERLAY, Path::new(OURS), Some(&m), &[], &|_| false).is_empty());
        assert!(find(&OVERLAY, Path::new(OURS), None, &[], &|_| true).is_empty());
        assert!(find(&OVERLAY, Path::new(OURS), Some("garbage"), &[], &|_| true).is_empty());
    }

    #[test]
    fn a_running_copy_elsewhere_counts_once() {
        let m = manifest_at(r"D:\tools\RSOverlay\rsoverlay.exe");
        let running = [
            PathBuf::from(r"D:\tools\RSOverlay\RSOverlay.exe"),
            PathBuf::from(r"C:\Windows\explorer.exe"),
            PathBuf::from(r"E:\x\rsplayspace.exe"),
        ];
        let r = find(&OVERLAY, Path::new(OURS), Some(&m), &running, &|_| true);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].found, Found::Running);
        // The same exe name under another app is that app's business.
        let r = find(
            &PLAYSPACE,
            Path::new(r"C:\p\rsplayspace.exe"),
            None,
            &running,
            &|_| true,
        );
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].exe, PathBuf::from(r"E:\x\rsplayspace.exe"));
    }
}
