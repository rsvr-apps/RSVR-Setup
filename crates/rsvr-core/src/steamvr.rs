//! Registering the apps with SteamVR without starting it: the app's
//! `.vrmanifest`, its path in Steam's `config\appconfig.json`
//! (`manifest_paths`) and its auto-launch flag in
//! `config\vrappconfig\<app key>.vrappconfig`. These are the files
//! SteamVR itself keeps when an app calls `AddApplicationManifest` /
//! `SetApplicationAutoLaunch`.
//!
//! Nothing here touches SteamVR's files while it runs (the caller checks
//! [`steamvr_running`]); existing entries are never dropped, the file is
//! backed up before it's written and written atomically.

use crate::apps::{App, Arch, Os, Platform};
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// SteamVR's server process: its presence is "SteamVR is running".
pub const SERVER_EXE: &str = "vrserver.exe";
/// The same process on Linux (what `/proc/<pid>/comm` says).
pub const SERVER_LINUX: &str = "vrserver";

/// Is SteamVR running, given the running processes' names (exe names on
/// Windows, `comm` on Linux)?
pub fn steamvr_running<'a>(processes: impl IntoIterator<Item = &'a str>) -> bool {
    processes
        .into_iter()
        .any(|p| p.eq_ignore_ascii_case(SERVER_EXE) || p == SERVER_LINUX)
}

/// The manifest key that holds the program's path on `p`. SteamVR on
/// ARM Linux (the Steam Frame) reads `binary_path_linux_arm`, not
/// `binary_path_linux` (as in its own `runtime.vrmanifest`): with the
/// wrong key auto-launch fails with error 104 (unknown application).
pub fn binary_key(p: Platform) -> &'static str {
    match (p.os, p.arch) {
        (Os::Windows, _) => "binary_path_windows",
        (Os::Linux, Arch::Arm64) => "binary_path_linux_arm",
        (Os::Linux, Arch::X64) => "binary_path_linux",
    }
}

const BINARY_KEYS: [&str; 3] = [
    "binary_path_windows",
    "binary_path_linux",
    "binary_path_linux_arm",
];

/// The app's `.vrmanifest`, the same content the app writes at its own
/// start: started with SteamVR, shown in the dashboard. `dir` is the
/// folder the manifest lives in (`%APPDATA%\<App>\steamvr`); `actions`:
/// whether the app's `actions.json` is there yet (it writes it itself at
/// its first start; until then the manifest leaves it out).
pub fn manifest_json(
    app: &App,
    platform: Platform,
    exe: &Path,
    dir: &Path,
    actions: bool,
) -> String {
    let mut entry = json!({
        "app_key": app.app_key,
        "launch_type": "binary",
        "arguments": app.vr_args,
        "is_dashboard_overlay": true,
        "strings": { "en_us": {
            "name": app.name,
            "description": app.manifest_description
        } }
    });
    entry[binary_key(platform)] = json!(exe.to_string_lossy());
    if app.manifest_icon {
        entry["image_path"] = json!(dir.join("icon.png").to_string_lossy());
    }
    if app.manifest_actions && actions {
        entry["action_manifest_path"] = json!(dir.join("actions.json").to_string_lossy());
    }
    let doc = json!({ "source": "builtin", "applications": [entry] });
    serde_json::to_string_pretty(&doc).unwrap_or_default()
}

/// Where the exe a manifest starts is: its first application's binary
/// path (under whichever OS key the app wrote it).
pub fn manifest_binary(text: &str) -> Option<PathBuf> {
    let v: Value = serde_json::from_str(text).ok()?;
    let app = v.get("applications")?.as_array()?.first()?;
    BINARY_KEYS
        .iter()
        .find_map(|k| app.get(k)?.as_str())
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
}

/// The app keys a manifest declares.
pub fn manifest_app_keys(text: &str) -> Vec<String> {
    serde_json::from_str::<Value>(text)
        .ok()
        .and_then(|v| {
            Some(
                v.get("applications")?
                    .as_array()?
                    .iter()
                    .filter_map(|a| a.get("app_key")?.as_str().map(str::to_string))
                    .collect(),
            )
        })
        .unwrap_or_default()
}

/// Steam's `config` folder: the one OpenVR's `openvrpaths.vrpath` lists
/// (`"config"`), else `<SteamPath>\config`. `None` when neither is known.
pub fn config_dir(vrpath_json: Option<&str>, steam_path: Option<&Path>) -> Option<PathBuf> {
    let from_vrpath = vrpath_json
        .and_then(|t| serde_json::from_str::<Value>(t).ok())
        .and_then(|v| {
            v.get("config")?
                .as_array()?
                .iter()
                .filter_map(|c| c.as_str())
                .find(|c| !c.trim().is_empty())
                .map(PathBuf::from)
        });
    from_vrpath.or_else(|| steam_path.map(|p| p.join("config")))
}

/// The config folders OpenVR's `openvrpaths.vrpath` lists (`"config"`),
/// in order, then `<steam>/config` of each Steam folder given. On a Steam
/// Frame the file lists `~/.config/openvr/config` first and Steam's own
/// `~/.local/share/Steam/config` after it.
pub fn config_candidates(vrpath_json: Option<&str>, steam_paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = vrpath_json
        .and_then(|t| serde_json::from_str::<Value>(t).ok())
        .and_then(|v| {
            Some(
                v.get("config")?
                    .as_array()?
                    .iter()
                    .filter_map(|c| c.as_str())
                    .filter(|c| !c.trim().is_empty())
                    .map(PathBuf::from)
                    .collect::<Vec<_>>(),
            )
        })
        .unwrap_or_default();
    for s in steam_paths {
        let c = s.join("config");
        if !out.contains(&c) {
            out.push(c);
        }
    }
    out
}

/// The config folder to edit out of [`config_candidates`]: SteamVR writes
/// to the first one it lists, so that's the first that exists as a folder;
/// failing that the first whose parent exists (SteamVR hasn't made it
/// yet). `None` if there's no such folder.
pub fn choose_config(candidates: &[PathBuf], is_dir: &dyn Fn(&Path) -> bool) -> Option<PathBuf> {
    candidates
        .iter()
        .find(|c| is_dir(c))
        .or_else(|| candidates.iter().find(|c| c.parent().is_some_and(is_dir)))
        .cloned()
}

/// Same file, whatever the slashes or case (Windows paths).
pub fn same_path(a: &str, b: &str) -> bool {
    same_path_on(Os::Windows, a, b)
}

/// Same file on `os`: Windows ignores slash direction and case; Linux
/// paths are exact (trailing slashes aside).
pub fn same_path_on(os: Os, a: &str, b: &str) -> bool {
    match os {
        Os::Windows => {
            let norm = |s: &str| s.trim().replace('\\', "/").to_lowercase();
            norm(a) == norm(b)
        }
        Os::Linux => a.trim().trim_end_matches('/') == b.trim().trim_end_matches('/'),
    }
}

/// The path as SteamVR writes it into `appconfig.json`.
fn config_form(os: Os, p: &Path) -> String {
    let s = p.to_string_lossy();
    match os {
        Os::Windows => s.replace('\\', "/"),
        Os::Linux => s.into_owned(),
    }
}

/// Is `entry` (a path from `manifest_paths`) a leftover registration of
/// `app` at another place than `manifest`? SteamVR keeps registrations in
/// memory and writes `appconfig.json` from there, so the same app key
/// listed from two manifests leaves one of them stale (broken icons,
/// bindings and auto-launch). The entry's manifest is read (`read`) and
/// compared by app key; one that can't be read counts only if it has the
/// app's manifest file name (a deleted copy of ours).
pub fn is_stale_entry(
    os: Os,
    app: &App,
    manifest: &Path,
    entry: &str,
    read: &dyn Fn(&str) -> Option<String>,
) -> bool {
    if same_path_on(os, entry, &manifest.to_string_lossy()) {
        return false;
    }
    match read(entry) {
        Some(text) => manifest_app_keys(&text).iter().any(|k| k == app.app_key),
        None => {
            let name = entry.rsplit(['/', '\\']).next().unwrap_or("");
            match os {
                Os::Windows => name.eq_ignore_ascii_case(app.manifest_file),
                Os::Linux => name == app.manifest_file,
            }
        }
    }
}

/// Decides which `manifest_paths` entries (other than the one being
/// registered) are stale leftovers to drop.
pub type StaleCheck<'a> = &'a dyn Fn(&str) -> bool;

/// An edited `appconfig.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edited {
    pub text: String,
    /// The manifest was added.
    pub added: bool,
    /// Stale entries of the same app taken out.
    pub removed: usize,
}

fn parse_object(text: &str, what: &str) -> Result<serde_json::Map<String, Value>> {
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(m)) => Ok(m),
        Ok(_) => bail!("{what} isn't a JSON object; leaving it alone"),
        Err(e) => bail!("{what} isn't valid JSON ({e}); leaving it alone"),
    }
}

fn pretty(m: serde_json::Map<String, Value>) -> String {
    serde_json::to_string_pretty(&Value::Object(m)).unwrap_or_default()
}

/// Is `manifest` listed in this `appconfig.json` text?
pub fn has_manifest_path(os: Os, appconfig: &str, manifest: &Path) -> bool {
    let want = manifest.to_string_lossy();
    serde_json::from_str::<Value>(appconfig)
        .ok()
        .and_then(|v| {
            v.get("manifest_paths")?.as_array().map(|a| {
                a.iter()
                    .any(|p| p.as_str().is_some_and(|p| same_path_on(os, p, &want)))
            })
        })
        .unwrap_or(false)
}

/// `appconfig.json` with `manifest` added to `manifest_paths` (everything
/// else kept as it was) and the entries `stale` picks out taken out of it
/// (a leftover registration of the same app from another place). `existing`:
/// the file's text, `None` if there's no file. `Ok(None)`: already listed
/// and nothing stale, nothing to write. An existing file that isn't a JSON
/// object, or whose `manifest_paths` isn't a list, is an error: it's left
/// alone.
pub fn with_manifest_path(
    os: Os,
    existing: Option<&str>,
    manifest: &Path,
    stale: StaleCheck,
) -> Result<Option<Edited>> {
    let mut doc = match existing {
        Some(t) => parse_object(t, "appconfig.json")?,
        None => serde_json::Map::new(),
    };
    let want = manifest.to_string_lossy();
    let list = doc
        .entry("manifest_paths")
        .or_insert_with(|| Value::Array(Vec::new()));
    let Value::Array(list) = list else {
        bail!("appconfig.json's manifest_paths isn't a list; leaving it alone");
    };
    let before = list.len();
    list.retain(|p| {
        p.as_str()
            .is_none_or(|p| same_path_on(os, p, &want) || !stale(p))
    });
    let removed = before - list.len();
    let listed = list
        .iter()
        .any(|p| p.as_str().is_some_and(|p| same_path_on(os, p, &want)));
    if listed && removed == 0 {
        return Ok(None);
    }
    if !listed {
        list.push(Value::String(config_form(os, manifest)));
    }
    doc.entry("version").or_insert_with(|| json!(1));
    Ok(Some(Edited {
        text: pretty(doc),
        added: !listed,
        removed,
    }))
}

/// `appconfig.json` without `manifest` (and the entries `stale` picks
/// out) in `manifest_paths`. `Ok(None)`: none of them was listed.
pub fn without_manifest_path(
    os: Os,
    existing: &str,
    manifest: &Path,
    stale: StaleCheck,
) -> Result<Option<Edited>> {
    let mut doc = parse_object(existing, "appconfig.json")?;
    let want = manifest.to_string_lossy();
    let Some(Value::Array(list)) = doc.get_mut("manifest_paths") else {
        return Ok(None);
    };
    let before = list.len();
    let mut ours = false;
    list.retain(|p| match p.as_str() {
        Some(p) if same_path_on(os, p, &want) => {
            ours = true;
            false
        }
        Some(p) => !stale(p),
        None => true,
    });
    if list.len() == before {
        return Ok(None);
    }
    let removed = before - list.len() - usize::from(ours);
    Ok(Some(Edited {
        text: pretty(doc),
        added: false,
        removed,
    }))
}

/// `<config>\vrappconfig\<app key>.vrappconfig`.
pub fn vrappconfig_path(config: &Path, app: &App) -> PathBuf {
    config
        .join("vrappconfig")
        .join(format!("{}.vrappconfig", app.app_key))
}

/// The `.vrappconfig` with auto-launch on, for an app being installed.
/// A file that already says one way or the other is the user's choice and
/// stays (`Ok(None)`), like the apps do ("never flip it back").
pub fn with_autolaunch(existing: Option<&str>) -> Result<Option<String>> {
    let mut doc = match existing {
        Some(t) => parse_object(t, "the app's vrappconfig")?,
        None => serde_json::Map::new(),
    };
    if doc.get("autolaunch").is_some_and(Value::is_boolean) {
        return Ok(None);
    }
    doc.insert("autolaunch".into(), Value::Bool(true));
    Ok(Some(pretty(doc)))
}

/// Write `bytes` next to `path` and rename it over: a reader sees the old
/// file or the new one, never half of one.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path.parent().context("no folder")?;
    std::fs::create_dir_all(dir)?;
    let name = path.file_name().context("no file name")?.to_string_lossy();
    let tmp = dir.join(format!("{name}.rsvr-setup.tmp"));
    std::fs::write(&tmp, bytes).with_context(|| format!("writing {}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        anyhow::anyhow!("replacing {}: {e}", path.display())
    })
}

/// [`write_atomic`] after copying the current file to `<name>.rsvr-setup.bak`.
fn backup_and_write(path: &Path, text: &str) -> Result<()> {
    if path.is_file() {
        let name = path.file_name().context("no file name")?.to_string_lossy();
        let bak = path.with_file_name(format!("{name}.rsvr-setup.bak"));
        std::fs::copy(path, &bak).with_context(|| format!("backing up {}", path.display()))?;
    }
    write_atomic(path, text.as_bytes())
}

fn read_opt(path: &Path) -> Result<Option<String>> {
    match std::fs::read_to_string(path) {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

/// What registering changed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Registered {
    /// The manifest path was added to `appconfig.json`.
    pub listed: bool,
    /// Auto-launch was switched on (it wasn't set yet).
    pub autolaunch: bool,
    /// Stale registrations of the same app (another manifest path, same
    /// app key) taken out of `appconfig.json`.
    pub stale_removed: usize,
}

/// Steam's `config` folder, edited in place. Callers make sure SteamVR is
/// not running first.
pub struct SteamVrConfig {
    pub dir: PathBuf,
    /// Whose path rules apply (and, on Linux, whether stale registrations
    /// of the same app are cleaned up: see [`is_stale_entry`]).
    pub os: Os,
}

impl SteamVrConfig {
    pub fn appconfig_path(&self) -> PathBuf {
        self.dir.join("appconfig.json")
    }

    /// Reads a listed manifest's text, for [`is_stale_entry`].
    fn read_manifest(entry: &str) -> Option<String> {
        std::fs::read_to_string(entry).ok()
    }

    /// Is the app's manifest listed?
    pub fn is_registered(&self, manifest: &Path) -> bool {
        read_opt(&self.appconfig_path())
            .ok()
            .flatten()
            .is_some_and(|t| has_manifest_path(self.os, &t, manifest))
    }

    /// Does `appconfig.json` list anything of this app that removing it
    /// would take out: its manifest, or (Linux) a stale one of the same
    /// app key?
    pub fn lists_app(&self, app: &App, manifest: &Path) -> bool {
        read_opt(&self.appconfig_path())
            .ok()
            .flatten()
            .is_some_and(|t| {
                without_manifest_path(self.os, &t, manifest, &|e| self.stale(app, manifest, e))
                    .ok()
                    .flatten()
                    .is_some()
            })
    }

    /// Is `entry` a stale registration of `app`? Only cleaned up on
    /// Linux, where SteamVR was seen keeping the second registration of
    /// an app key in memory and writing it back.
    fn stale(&self, app: &App, manifest: &Path, entry: &str) -> bool {
        self.os == Os::Linux && is_stale_entry(self.os, app, manifest, entry, &Self::read_manifest)
    }

    /// List `manifest` and switch auto-launch on (unless the user already
    /// chose). Both files are backed up and written atomically, and nothing
    /// is written when it's all there already. If `appconfig.json` is
    /// unreadable as JSON nothing at all is written. A registration of the
    /// same app from another manifest path is taken out (Linux), so the
    /// app is never listed twice.
    pub fn register(&self, app: &App, manifest: &Path) -> Result<Registered> {
        let mut out = Registered::default();
        let path = self.appconfig_path();
        let existing = read_opt(&path)?;
        if let Some(new) = with_manifest_path(self.os, existing.as_deref(), manifest, &|e| {
            self.stale(app, manifest, e)
        })? {
            backup_and_write(&path, &new.text)?;
            out.listed = new.added;
            out.stale_removed = new.removed;
        }
        let vpath = vrappconfig_path(&self.dir, app);
        let vexisting = read_opt(&vpath)?;
        if let Some(new) = with_autolaunch(vexisting.as_deref())? {
            backup_and_write(&vpath, &new)?;
            out.autolaunch = true;
        }
        Ok(out)
    }

    /// Take `manifest` (and stale registrations of the app, Linux) out of
    /// `appconfig.json` and delete the app's vrappconfig. Returns whether
    /// anything was removed.
    pub fn unregister(&self, app: &App, manifest: &Path) -> Result<bool> {
        let mut changed = false;
        let path = self.appconfig_path();
        if let Some(existing) = read_opt(&path)? {
            if let Some(new) = without_manifest_path(self.os, &existing, manifest, &|e| {
                self.stale(app, manifest, e)
            })? {
                backup_and_write(&path, &new.text)?;
                changed = true;
            }
        }
        let vpath = vrappconfig_path(&self.dir, app);
        if vpath.is_file() {
            std::fs::remove_file(&vpath)
                .with_context(|| format!("removing {}", vpath.display()))?;
            changed = true;
        }
        Ok(changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::{FACE_TRACKING, OVERLAY, PLAYSPACE};

    const W: Os = Os::Windows;

    fn v(s: &str) -> Value {
        serde_json::from_str(s).unwrap()
    }

    fn never(_: &str) -> bool {
        false
    }

    /// `with_manifest_path` with nothing stale, as just the new text.
    fn add(existing: Option<&str>, m: &Path) -> Result<Option<String>> {
        with_manifest_path(W, existing, m, &never).map(|o| o.map(|e| e.text))
    }

    fn del(existing: &str, m: &Path) -> Result<Option<String>> {
        without_manifest_path(W, existing, m, &never).map(|o| o.map(|e| e.text))
    }

    #[test]
    fn manifests_match_what_the_apps_write() {
        let exe =
            Path::new(r"C:\Users\me\AppData\Local\Programs\rsvr-apps\RSOverlay\rsoverlay.exe");
        let dir = Path::new(r"C:\Users\me\AppData\Roaming\RSOverlay\steamvr");
        let m = v(&manifest_json(
            &OVERLAY,
            Platform::WINDOWS_X64,
            exe,
            dir,
            true,
        ));
        let a = &m["applications"][0];
        assert_eq!(m["source"], "builtin");
        assert_eq!(a["app_key"], "rsoverlay.overlay");
        assert_eq!(a["launch_type"], "binary");
        assert_eq!(a["arguments"], "--vr");
        assert_eq!(a["is_dashboard_overlay"], true);
        assert_eq!(a["binary_path_windows"], exe.to_string_lossy().as_ref());
        assert!(a.get("image_path").is_none(), "RSOverlay's has no image");
        assert!(a["action_manifest_path"]
            .as_str()
            .unwrap()
            .ends_with("actions.json"));
        assert_eq!(
            a["strings"]["en_us"]["description"],
            "Open-source desktop, window and widget overlay for SteamVR"
        );

        let p = v(&manifest_json(
            &PLAYSPACE,
            Platform::WINDOWS_X64,
            exe,
            dir,
            true,
        ));
        let a = &p["applications"][0];
        assert_eq!(a["arguments"], "");
        assert_eq!(a["app_key"], "rsplayspace.overlay");
        assert!(a["image_path"].as_str().unwrap().ends_with("icon.png"));
        assert!(a["action_manifest_path"].is_string());

        let f = v(&manifest_json(
            &FACE_TRACKING,
            Platform::WINDOWS_X64,
            exe,
            dir,
            true,
        ));
        let a = &f["applications"][0];
        assert_eq!(a["app_key"], "rsfacetracking.overlay");
        assert!(
            a.get("action_manifest_path").is_none(),
            "RSFaceTracking has no actions"
        );
        assert!(a["image_path"].is_string());
    }

    #[test]
    fn the_actions_are_left_out_until_the_app_has_written_them() {
        let m = v(&manifest_json(
            &OVERLAY,
            Platform::WINDOWS_X64,
            Path::new("C:/a.exe"),
            Path::new("C:/d"),
            false,
        ));
        assert!(m["applications"][0].get("action_manifest_path").is_none());
    }

    #[test]
    fn reads_the_exe_a_manifest_starts() {
        let t = manifest_json(
            &PLAYSPACE,
            Platform::WINDOWS_X64,
            Path::new(r"D:\x\rsplayspace.exe"),
            Path::new("D:/d"),
            false,
        );
        assert_eq!(
            manifest_binary(&t),
            Some(PathBuf::from(r"D:\x\rsplayspace.exe"))
        );
        assert_eq!(manifest_binary("{}"), None);
        assert_eq!(manifest_binary("garbage"), None);
    }

    #[test]
    fn finds_the_config_folder() {
        let vrpath = r#"{"config":["D:\\Steam\\config"],"runtime":["D:\\Steam\\steamapps\\common\\SteamVR"]}"#;
        assert_eq!(
            config_dir(Some(vrpath), Some(Path::new(r"C:\Steam"))),
            Some(PathBuf::from(r"D:\Steam\config"))
        );
        assert_eq!(
            config_dir(None, Some(Path::new(r"C:\Steam"))),
            Some(Path::new(r"C:\Steam").join("config"))
        );
        assert_eq!(
            config_dir(Some("{}"), Some(Path::new(r"C:\Steam"))),
            Some(Path::new(r"C:\Steam").join("config"))
        );
        assert_eq!(config_dir(Some("junk"), None), None);
    }

    #[test]
    fn steamvr_running_means_vrserver() {
        assert!(steamvr_running(["explorer.exe", "VRServer.exe"]));
        assert!(!steamvr_running([
            "explorer.exe",
            "vrmonitor.exe",
            "steam.exe"
        ]));
        assert!(!steamvr_running([]));
    }

    #[test]
    fn adding_a_manifest_keeps_everything_else() {
        let existing = r#"{
            "manifest_paths": ["C:/other/app.vrmanifest", "D:\\x\\y.vrmanifest"],
            "version": 1,
            "something_new": {"a": [1, 2]}
        }"#;
        let m = Path::new(r"C:\Users\me\AppData\Roaming\RSOverlay\steamvr\rsoverlay.vrmanifest");
        let out = add(Some(existing), m).unwrap().unwrap();
        let o = v(&out);
        let paths: Vec<&str> = o["manifest_paths"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p.as_str().unwrap())
            .collect();
        assert_eq!(paths.len(), 3);
        assert_eq!(
            &paths[..2],
            ["C:/other/app.vrmanifest", r"D:\x\y.vrmanifest"]
        );
        assert_eq!(
            paths[2],
            "C:/Users/me/AppData/Roaming/RSOverlay/steamvr/rsoverlay.vrmanifest"
        );
        assert_eq!(o["something_new"], v(r#"{"a":[1,2]}"#));
        assert_eq!(o["version"], 1);
        // Key order is the file's.
        assert!(out.find("manifest_paths").unwrap() < out.find("something_new").unwrap());
        // Adding it again (any slashes, any case) changes nothing.
        assert_eq!(add(Some(&out), m).unwrap(), None);
        let other_form =
            Path::new(r"c:/users/ME/appdata/roaming/rsoverlay/steamvr/RSOverlay.vrmanifest");
        assert_eq!(add(Some(&out), other_form).unwrap(), None);
        assert!(has_manifest_path(W, &out, m));
        assert!(!has_manifest_path(W, existing, m));
    }

    #[test]
    fn a_missing_or_empty_appconfig_gets_a_fresh_one() {
        let m = Path::new("C:/a/b.vrmanifest");
        let o = v(&add(None, m).unwrap().unwrap());
        assert_eq!(o["manifest_paths"], v(r#"["C:/a/b.vrmanifest"]"#));
        assert_eq!(o["version"], 1);
        let o = v(&add(Some("{}"), m).unwrap().unwrap());
        assert_eq!(o["manifest_paths"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn a_broken_appconfig_is_never_overwritten() {
        let m = Path::new("C:/a/b.vrmanifest");
        assert!(add(Some("{ not json"), m).is_err());
        assert!(add(Some("[1,2]"), m).is_err());
        assert!(add(Some(r#"{"manifest_paths": "x"}"#), m).is_err());
        assert!(del("{ not json", m).is_err());
    }

    #[test]
    fn removing_a_manifest_leaves_the_others() {
        let existing = r#"{"manifest_paths":["C:/keep/one.vrmanifest","C:/a/b.vrmanifest","C:/keep/two.vrmanifest"],"version":1}"#;
        let out = del(existing, Path::new(r"C:\A\b.vrmanifest"))
            .unwrap()
            .unwrap();
        assert_eq!(
            v(&out)["manifest_paths"],
            v(r#"["C:/keep/one.vrmanifest","C:/keep/two.vrmanifest"]"#)
        );
        assert_eq!(del(&out, Path::new("C:/a/b.vrmanifest")).unwrap(), None);
        assert_eq!(del("{}", Path::new("C:/a/b.vrmanifest")).unwrap(), None);
    }

    #[test]
    fn autolaunch_is_only_set_when_the_user_hasnt_chosen() {
        let on = v(&with_autolaunch(None).unwrap().unwrap());
        assert_eq!(on["autolaunch"], true);
        let kept = v(&with_autolaunch(Some(r#"{"last_launch_time":"123"}"#))
            .unwrap()
            .unwrap());
        assert_eq!(kept["autolaunch"], true);
        assert_eq!(kept["last_launch_time"], "123");
        // The user switched it off: stays off.
        assert_eq!(
            with_autolaunch(Some(r#"{"autolaunch": false}"#)).unwrap(),
            None
        );
        assert_eq!(
            with_autolaunch(Some(r#"{"autolaunch": true}"#)).unwrap(),
            None
        );
        assert!(with_autolaunch(Some("nope")).is_err());
    }

    #[test]
    fn registering_edits_the_files_safely() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = SteamVrConfig {
            dir: tmp.path().join("config"),
            os: Os::Windows,
        };
        let m = tmp
            .path()
            .join("RSOverlay")
            .join("steamvr")
            .join("rsoverlay.vrmanifest");
        // Existing config of other apps.
        std::fs::create_dir_all(&cfg.dir).unwrap();
        let before = r#"{"manifest_paths":["C:/other/app.vrmanifest"],"version":1}"#;
        std::fs::write(cfg.appconfig_path(), before).unwrap();

        assert!(!cfg.is_registered(&m));
        let r = cfg.register(&OVERLAY, &m).unwrap();
        assert_eq!(
            r,
            Registered {
                listed: true,
                autolaunch: true,
                ..Default::default()
            }
        );
        assert!(cfg.is_registered(&m));
        let now = v(&std::fs::read_to_string(cfg.appconfig_path()).unwrap());
        assert_eq!(now["manifest_paths"][0], "C:/other/app.vrmanifest");
        assert_eq!(now["manifest_paths"].as_array().unwrap().len(), 2);
        // Backed up, byte for byte, and no temp file left.
        let bak = cfg.dir.join("appconfig.json.rsvr-setup.bak");
        assert_eq!(std::fs::read_to_string(bak).unwrap(), before);
        assert!(!cfg.dir.join("appconfig.json.rsvr-setup.tmp").exists());
        let app = v(&std::fs::read_to_string(vrappconfig_path(&cfg.dir, &OVERLAY)).unwrap());
        assert_eq!(app["autolaunch"], true);

        // Twice is a no-op.
        assert_eq!(cfg.register(&OVERLAY, &m).unwrap(), Registered::default());

        // The user turns auto-launch off; a reinstall keeps it off.
        std::fs::write(
            vrappconfig_path(&cfg.dir, &OVERLAY),
            r#"{"autolaunch":false}"#,
        )
        .unwrap();
        assert_eq!(cfg.register(&OVERLAY, &m).unwrap(), Registered::default());
        assert!(
            std::fs::read_to_string(vrappconfig_path(&cfg.dir, &OVERLAY))
                .unwrap()
                .contains("false")
        );

        // Removing takes ours out and leaves the other app's entry.
        assert!(cfg.unregister(&OVERLAY, &m).unwrap());
        assert!(!cfg.is_registered(&m));
        assert!(!vrappconfig_path(&cfg.dir, &OVERLAY).exists());
        let now = v(&std::fs::read_to_string(cfg.appconfig_path()).unwrap());
        assert_eq!(now["manifest_paths"], v(r#"["C:/other/app.vrmanifest"]"#));
        assert!(!cfg.unregister(&OVERLAY, &m).unwrap());
    }

    #[test]
    fn registering_with_a_broken_appconfig_writes_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = SteamVrConfig {
            dir: tmp.path().to_path_buf(),
            os: Os::Windows,
        };
        std::fs::write(cfg.appconfig_path(), "{ half a file").unwrap();
        let m = tmp.path().join("m.vrmanifest");
        assert!(cfg.register(&OVERLAY, &m).is_err());
        assert_eq!(
            std::fs::read_to_string(cfg.appconfig_path()).unwrap(),
            "{ half a file"
        );
        assert!(!vrappconfig_path(&cfg.dir, &OVERLAY).exists());
        assert!(cfg.unregister(&OVERLAY, &m).is_err());
    }

    #[test]
    fn a_fresh_steam_without_appconfig_gets_one() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = SteamVrConfig {
            dir: tmp.path().join("config"),
            os: Os::Windows,
        };
        let m = tmp.path().join("m.vrmanifest");
        cfg.register(&PLAYSPACE, &m).unwrap();
        assert!(cfg.is_registered(&m));
        assert!(vrappconfig_path(&cfg.dir, &PLAYSPACE).is_file());
        assert!(!cfg.dir.join("appconfig.json.rsvr-setup.bak").exists());
    }

    // ── Linux ─────────────────────────────────────────────────────────

    #[test]
    fn the_manifest_uses_the_binary_key_of_the_cpu() {
        let exe = Path::new("/home/deck/.local/share/rsvr-apps/RSPlayspace/rsplayspace");
        let dir = Path::new("/home/deck/.config/RSPlayspace/steamvr");
        for (p, key, absent) in [
            (
                Platform::LINUX_ARM64,
                "binary_path_linux_arm",
                ["binary_path_linux", "binary_path_windows"],
            ),
            (
                Platform::LINUX_X64,
                "binary_path_linux",
                ["binary_path_linux_arm", "binary_path_windows"],
            ),
            (
                Platform::WINDOWS_X64,
                "binary_path_windows",
                ["binary_path_linux", "binary_path_linux_arm"],
            ),
        ] {
            assert_eq!(binary_key(p), key);
            let text = manifest_json(&PLAYSPACE, p, exe, dir, true);
            let m = v(&text);
            let a = &m["applications"][0];
            assert_eq!(a[key], exe.to_string_lossy().as_ref());
            for k in absent {
                assert!(a.get(k).is_none(), "{k} must not be there for {p:?}");
            }
            assert_eq!(a["app_key"], "rsplayspace.overlay");
            // Whatever key it's under, the exe is found again.
            assert_eq!(manifest_binary(&text), Some(exe.to_path_buf()));
        }
    }

    #[test]
    fn paths_compare_by_the_rules_of_the_os() {
        assert!(same_path_on(Os::Windows, r"C:\A\b", "c:/a/B"));
        assert!(same_path_on(Os::Linux, "/home/deck/x", "/home/deck/x/"));
        assert!(!same_path_on(Os::Linux, "/home/Deck/x", "/home/deck/x"));
        assert!(!same_path_on(Os::Linux, "/home/deck/x", "/home/deck/y"));
    }

    #[test]
    fn steamvr_is_vrserver_on_linux_too() {
        assert!(steamvr_running(["bash", "vrserver"]));
        assert!(!steamvr_running(["bash", "vrmonitor", "vrserver-helper"]));
    }

    #[test]
    fn the_vrpath_lists_the_config_folders_to_try() {
        // As on a Steam Frame.
        let frame = r#"{
            "config": ["/home/deck/.config/openvr/config", "/home/deck/.local/share/Steam/config"],
            "runtime": ["/opt/steamvr"],
            "version": 1
        }"#;
        let steam = [PathBuf::from("/home/deck/.local/share/Steam")];
        let c = config_candidates(Some(frame), &steam);
        assert_eq!(
            c,
            [
                PathBuf::from("/home/deck/.config/openvr/config"),
                PathBuf::from("/home/deck/.local/share/Steam/config"),
            ],
            "Steam's folder is listed once"
        );
        // A desktop PC: just Steam's.
        let pc = r#"{"config":["/home/me/.local/share/Steam/config"]}"#;
        assert_eq!(
            config_candidates(Some(pc), &[]),
            [PathBuf::from("/home/me/.local/share/Steam/config")]
        );
        // No file, or junk: the Steam folders' config.
        assert_eq!(
            config_candidates(None, &[PathBuf::from("/s/Steam"), PathBuf::from("/s/root")]),
            [
                PathBuf::from("/s/Steam/config"),
                PathBuf::from("/s/root/config")
            ]
        );
        assert_eq!(
            config_candidates(Some("junk"), &steam),
            [PathBuf::from("/home/deck/.local/share/Steam/config")]
        );
        assert_eq!(
            config_candidates(Some(r#"{"config":["", "  "]}"#), &[]),
            Vec::<PathBuf>::new()
        );
    }

    #[test]
    fn the_first_existing_config_folder_is_the_one_edited() {
        let c = [
            PathBuf::from("/home/deck/.config/openvr/config"),
            PathBuf::from("/home/deck/.local/share/Steam/config"),
        ];
        let dirs =
            |have: &'static [&'static str]| move |p: &Path| have.iter().any(|h| p == Path::new(h));
        // Both there: SteamVR's own (first) wins.
        assert_eq!(
            choose_config(
                &c,
                &dirs(&[
                    "/home/deck/.config/openvr/config",
                    "/home/deck/.local/share/Steam/config"
                ])
            ),
            Some(c[0].clone())
        );
        // Only Steam's exists.
        assert_eq!(
            choose_config(&c, &dirs(&["/home/deck/.local/share/Steam/config"])),
            Some(c[1].clone())
        );
        // None yet, but SteamVR's parent is there (it creates the folder).
        assert_eq!(
            choose_config(&c, &dirs(&["/home/deck/.config/openvr"])),
            Some(c[0].clone())
        );
        assert_eq!(choose_config(&c, &dirs(&[])), None);
        assert_eq!(choose_config(&[], &dirs(&["/"])), None);
    }

    /// A Linux config folder with another app's manifest and `app`'s
    /// registered from a stale place, all really on disk (the stale check
    /// reads the listed manifests).
    struct Stale {
        _tmp: tempfile::TempDir,
        cfg: SteamVrConfig,
        ours: PathBuf,
        stale: PathBuf,
        other: PathBuf,
    }

    fn write_manifest(path: &Path, app: &App, platform: Platform) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            path,
            manifest_json(app, platform, Path::new("/x/bin"), Path::new("/x"), false),
        )
        .unwrap();
    }

    fn stale_rig() -> Stale {
        let tmp = tempfile::tempdir().unwrap();
        let r = tmp.path();
        let cfg = SteamVrConfig {
            dir: r.join("config"),
            os: Os::Linux,
        };
        let ours = r.join("home/.config/RSPlayspace/steamvr/rsplayspace.vrmanifest");
        // The same app key, written by another copy elsewhere.
        let stale = r.join("old/RSPlayspace/steamvr/renamed.vrmanifest");
        let other = r.join("home/.config/RSFaceTracking/steamvr/rsfacetracking.vrmanifest");
        write_manifest(&ours, &PLAYSPACE, Platform::LINUX_ARM64);
        write_manifest(&stale, &PLAYSPACE, Platform::LINUX_ARM64);
        write_manifest(&other, &FACE_TRACKING, Platform::LINUX_X64);
        std::fs::create_dir_all(&cfg.dir).unwrap();
        let list = json!({
            "manifest_paths": [other.to_string_lossy(), stale.to_string_lossy()],
            "version": 1
        });
        std::fs::write(cfg.appconfig_path(), list.to_string()).unwrap();
        Stale {
            _tmp: tmp,
            cfg,
            ours,
            stale,
            other,
        }
    }

    fn listed(cfg: &SteamVrConfig) -> Vec<String> {
        let t = std::fs::read_to_string(cfg.appconfig_path()).unwrap();
        v(&t)["manifest_paths"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p.as_str().unwrap().to_string())
            .collect()
    }

    #[test]
    fn a_stale_registration_of_the_same_app_is_replaced_never_doubled() {
        let s = stale_rig();
        let r = s.cfg.register(&PLAYSPACE, &s.ours).unwrap();
        assert!(r.listed && r.autolaunch);
        assert_eq!(r.stale_removed, 1);
        // Ours and the other app's; the stale one is gone, and its file
        // is not touched.
        assert_eq!(
            listed(&s.cfg),
            [
                s.other.to_string_lossy().to_string(),
                s.ours.to_string_lossy().to_string()
            ]
        );
        assert!(s.stale.is_file());
        // Again: nothing to do.
        assert_eq!(
            s.cfg.register(&PLAYSPACE, &s.ours).unwrap(),
            Registered::default()
        );
    }

    #[test]
    fn a_stale_entry_is_dropped_even_when_ours_is_already_listed() {
        let s = stale_rig();
        let list = json!({"manifest_paths": [
            s.ours.to_string_lossy(), s.stale.to_string_lossy(), s.other.to_string_lossy()]});
        std::fs::write(s.cfg.appconfig_path(), list.to_string()).unwrap();
        let r = s.cfg.register(&PLAYSPACE, &s.ours).unwrap();
        assert_eq!(
            r,
            Registered {
                listed: false,
                autolaunch: true,
                stale_removed: 1
            }
        );
        assert_eq!(listed(&s.cfg).len(), 2);
        assert!(s.cfg.is_registered(&s.ours));
    }

    #[test]
    fn dead_copies_of_the_app_manifest_are_stale_too_but_other_apps_stay() {
        let s = stale_rig();
        // A listed manifest that's gone, with the app's own file name.
        let gone = s
            .ours
            .with_file_name("elsewhere")
            .join("rsplayspace.vrmanifest");
        let unrelated = s
            .ours
            .with_file_name("elsewhere")
            .join("someone-else.vrmanifest");
        let list = json!({"manifest_paths": [
            gone.to_string_lossy(), unrelated.to_string_lossy(), s.other.to_string_lossy()]});
        std::fs::write(s.cfg.appconfig_path(), list.to_string()).unwrap();
        let r = s.cfg.register(&PLAYSPACE, &s.ours).unwrap();
        assert_eq!(r.stale_removed, 1);
        let now = listed(&s.cfg);
        assert!(!now.contains(&gone.to_string_lossy().to_string()));
        assert!(now.contains(&unrelated.to_string_lossy().to_string()));
        assert!(now.contains(&s.other.to_string_lossy().to_string()));
        assert!(now.contains(&s.ours.to_string_lossy().to_string()));
    }

    #[test]
    fn the_same_key_check_is_by_app_key_not_by_name() {
        let s = stale_rig();
        let read = |p: &str| std::fs::read_to_string(p).ok();
        let stale = |e: &Path, app: &App| {
            is_stale_entry(Os::Linux, app, &s.ours, &e.to_string_lossy(), &read)
        };
        assert!(stale(&s.stale, &PLAYSPACE), "renamed file, same key");
        assert!(!stale(&s.other, &PLAYSPACE), "another app");
        assert!(!stale(&s.ours, &PLAYSPACE), "ours is never stale");
        // The same entry is not stale for the app it belongs to.
        assert!(stale(&s.other, &FACE_TRACKING));
    }

    #[test]
    fn removing_the_app_takes_the_stale_registration_with_it() {
        let s = stale_rig();
        s.cfg.register(&PLAYSPACE, &s.ours).unwrap();
        // A stale one shows up again (SteamVR wrote it back).
        let list = json!({"manifest_paths": [
            s.ours.to_string_lossy(), s.stale.to_string_lossy(), s.other.to_string_lossy()]});
        std::fs::write(s.cfg.appconfig_path(), list.to_string()).unwrap();
        assert!(s.cfg.lists_app(&PLAYSPACE, &s.ours));
        assert!(s.cfg.unregister(&PLAYSPACE, &s.ours).unwrap());
        assert_eq!(listed(&s.cfg), [s.other.to_string_lossy().to_string()]);
        assert!(!s.cfg.lists_app(&PLAYSPACE, &s.ours));
        assert!(!vrappconfig_path(&s.cfg.dir, &PLAYSPACE).exists());
    }

    #[test]
    fn windows_keeps_its_registrations_exactly_as_before() {
        // Same layout, Windows rules: nothing is judged stale.
        let s = stale_rig();
        let win = SteamVrConfig {
            dir: s.cfg.dir.clone(),
            os: Os::Windows,
        };
        let r = win.register(&PLAYSPACE, &s.ours).unwrap();
        assert_eq!(r.stale_removed, 0);
        assert_eq!(listed(&win).len(), 3);
    }

    #[test]
    fn linux_paths_are_written_as_they_are() {
        let m = Path::new("/home/deck/.config/RSPlayspace/steamvr/rsplayspace.vrmanifest");
        let out = with_manifest_path(Os::Linux, None, m, &never)
            .unwrap()
            .unwrap();
        assert!(out.added);
        assert_eq!(
            v(&out.text)["manifest_paths"][0],
            "/home/deck/.config/RSPlayspace/steamvr/rsplayspace.vrmanifest"
        );
        assert!(has_manifest_path(Os::Linux, &out.text, m));
        assert!(!has_manifest_path(
            Os::Linux,
            &out.text,
            Path::new("/home/DECK/.config/RSPlayspace/steamvr/rsplayspace.vrmanifest")
        ));
    }
}
