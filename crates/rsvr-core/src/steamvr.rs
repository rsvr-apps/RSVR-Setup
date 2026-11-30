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

use crate::apps::App;
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// SteamVR's server process: its presence is "SteamVR is running".
pub const SERVER_EXE: &str = "vrserver.exe";

/// Is SteamVR running, given the running processes' exe names?
pub fn steamvr_running<'a>(processes: impl IntoIterator<Item = &'a str>) -> bool {
    processes
        .into_iter()
        .any(|p| p.eq_ignore_ascii_case(SERVER_EXE))
}

/// The app's `.vrmanifest`, the same content the app writes at its own
/// start: started with SteamVR, shown in the dashboard. `dir` is the
/// folder the manifest lives in (`%APPDATA%\<App>\steamvr`); `actions`:
/// whether the app's `actions.json` is there yet (it writes it itself at
/// its first start; until then the manifest leaves it out).
pub fn manifest_json(app: &App, exe: &Path, dir: &Path, actions: bool) -> String {
    let mut entry = json!({
        "app_key": app.app_key,
        "launch_type": "binary",
        "binary_path_windows": exe.to_string_lossy(),
        "arguments": app.vr_args,
        "is_dashboard_overlay": true,
        "strings": { "en_us": {
            "name": app.name,
            "description": app.manifest_description
        } }
    });
    if app.manifest_icon {
        entry["image_path"] = json!(dir.join("icon.png").to_string_lossy());
    }
    if app.manifest_actions && actions {
        entry["action_manifest_path"] = json!(dir.join("actions.json").to_string_lossy());
    }
    let doc = json!({ "source": "builtin", "applications": [entry] });
    serde_json::to_string_pretty(&doc).unwrap_or_default()
}

/// Where the exe a manifest starts is: its first application's
/// `binary_path_windows`.
pub fn manifest_binary(text: &str) -> Option<PathBuf> {
    let v: Value = serde_json::from_str(text).ok()?;
    let p = v
        .get("applications")?
        .as_array()?
        .first()?
        .get("binary_path_windows")?
        .as_str()?;
    Some(PathBuf::from(p))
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

/// Same file, whatever the slashes or case (Windows paths).
pub fn same_path(a: &str, b: &str) -> bool {
    let norm = |s: &str| s.trim().replace('\\', "/").to_lowercase();
    norm(a) == norm(b)
}

/// The path as SteamVR writes it into `appconfig.json`.
fn config_form(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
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
pub fn has_manifest_path(appconfig: &str, manifest: &Path) -> bool {
    let want = manifest.to_string_lossy();
    serde_json::from_str::<Value>(appconfig)
        .ok()
        .and_then(|v| {
            v.get("manifest_paths")?.as_array().map(|a| {
                a.iter()
                    .any(|p| p.as_str().is_some_and(|p| same_path(p, &want)))
            })
        })
        .unwrap_or(false)
}

/// `appconfig.json` with `manifest` added to `manifest_paths` (everything
/// else kept as it was). `existing`: the file's text, `None` if there's no
/// file. `Ok(None)`: already listed, nothing to write. An existing file
/// that isn't a JSON object, or whose `manifest_paths` isn't a list, is an
/// error: it's left alone.
pub fn with_manifest_path(existing: Option<&str>, manifest: &Path) -> Result<Option<String>> {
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
    if list
        .iter()
        .any(|p| p.as_str().is_some_and(|p| same_path(p, &want)))
    {
        return Ok(None);
    }
    list.push(Value::String(config_form(manifest)));
    doc.entry("version").or_insert_with(|| json!(1));
    Ok(Some(pretty(doc)))
}

/// `appconfig.json` without `manifest` in `manifest_paths`. `Ok(None)`:
/// it wasn't listed.
pub fn without_manifest_path(existing: &str, manifest: &Path) -> Result<Option<String>> {
    let mut doc = parse_object(existing, "appconfig.json")?;
    let want = manifest.to_string_lossy();
    let Some(Value::Array(list)) = doc.get_mut("manifest_paths") else {
        return Ok(None);
    };
    let before = list.len();
    list.retain(|p| !p.as_str().is_some_and(|p| same_path(p, &want)));
    if list.len() == before {
        return Ok(None);
    }
    Ok(Some(pretty(doc)))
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
}

/// Steam's `config` folder, edited in place. Callers make sure SteamVR is
/// not running first.
pub struct SteamVrConfig {
    pub dir: PathBuf,
}

impl SteamVrConfig {
    pub fn appconfig_path(&self) -> PathBuf {
        self.dir.join("appconfig.json")
    }

    /// Is the app's manifest listed?
    pub fn is_registered(&self, manifest: &Path) -> bool {
        read_opt(&self.appconfig_path())
            .ok()
            .flatten()
            .is_some_and(|t| has_manifest_path(&t, manifest))
    }

    /// List `manifest` and switch auto-launch on (unless the user already
    /// chose). Both files are backed up and written atomically, and nothing
    /// is written when it's all there already. If `appconfig.json` is
    /// unreadable as JSON nothing at all is written.
    pub fn register(&self, app: &App, manifest: &Path) -> Result<Registered> {
        let mut out = Registered::default();
        let path = self.appconfig_path();
        let existing = read_opt(&path)?;
        if let Some(new) = with_manifest_path(existing.as_deref(), manifest)? {
            backup_and_write(&path, &new)?;
            out.listed = true;
        }
        let vpath = vrappconfig_path(&self.dir, app);
        let vexisting = read_opt(&vpath)?;
        if let Some(new) = with_autolaunch(vexisting.as_deref())? {
            backup_and_write(&vpath, &new)?;
            out.autolaunch = true;
        }
        Ok(out)
    }

    /// Take `manifest` out of `appconfig.json` and delete the app's
    /// vrappconfig. Returns whether anything was removed.
    pub fn unregister(&self, app: &App, manifest: &Path) -> Result<bool> {
        let mut changed = false;
        let path = self.appconfig_path();
        if let Some(existing) = read_opt(&path)? {
            if let Some(new) = without_manifest_path(&existing, manifest)? {
                backup_and_write(&path, &new)?;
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

    fn v(s: &str) -> Value {
        serde_json::from_str(s).unwrap()
    }

    #[test]
    fn manifests_match_what_the_apps_write() {
        let exe =
            Path::new(r"C:\Users\me\AppData\Local\Programs\rsvr-apps\RSOverlay\rsoverlay.exe");
        let dir = Path::new(r"C:\Users\me\AppData\Roaming\RSOverlay\steamvr");
        let m = v(&manifest_json(&OVERLAY, exe, dir, true));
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

        let p = v(&manifest_json(&PLAYSPACE, exe, dir, true));
        let a = &p["applications"][0];
        assert_eq!(a["arguments"], "");
        assert_eq!(a["app_key"], "rsplayspace.overlay");
        assert!(a["image_path"].as_str().unwrap().ends_with("icon.png"));
        assert!(a["action_manifest_path"].is_string());

        let f = v(&manifest_json(&FACE_TRACKING, exe, dir, true));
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
        let out = with_manifest_path(Some(existing), m).unwrap().unwrap();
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
        assert_eq!(with_manifest_path(Some(&out), m).unwrap(), None);
        let other_form =
            Path::new(r"c:/users/ME/appdata/roaming/rsoverlay/steamvr/RSOverlay.vrmanifest");
        assert_eq!(with_manifest_path(Some(&out), other_form).unwrap(), None);
        assert!(has_manifest_path(&out, m));
        assert!(!has_manifest_path(existing, m));
    }

    #[test]
    fn a_missing_or_empty_appconfig_gets_a_fresh_one() {
        let m = Path::new("C:/a/b.vrmanifest");
        let o = v(&with_manifest_path(None, m).unwrap().unwrap());
        assert_eq!(o["manifest_paths"], v(r#"["C:/a/b.vrmanifest"]"#));
        assert_eq!(o["version"], 1);
        let o = v(&with_manifest_path(Some("{}"), m).unwrap().unwrap());
        assert_eq!(o["manifest_paths"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn a_broken_appconfig_is_never_overwritten() {
        let m = Path::new("C:/a/b.vrmanifest");
        assert!(with_manifest_path(Some("{ not json"), m).is_err());
        assert!(with_manifest_path(Some("[1,2]"), m).is_err());
        assert!(with_manifest_path(Some(r#"{"manifest_paths": "x"}"#), m).is_err());
        assert!(without_manifest_path("{ not json", m).is_err());
    }

    #[test]
    fn removing_a_manifest_leaves_the_others() {
        let existing = r#"{"manifest_paths":["C:/keep/one.vrmanifest","C:/a/b.vrmanifest","C:/keep/two.vrmanifest"],"version":1}"#;
        let out = without_manifest_path(existing, Path::new(r"C:\A\b.vrmanifest"))
            .unwrap()
            .unwrap();
        assert_eq!(
            v(&out)["manifest_paths"],
            v(r#"["C:/keep/one.vrmanifest","C:/keep/two.vrmanifest"]"#)
        );
        assert_eq!(
            without_manifest_path(&out, Path::new("C:/a/b.vrmanifest")).unwrap(),
            None
        );
        assert_eq!(
            without_manifest_path("{}", Path::new("C:/a/b.vrmanifest")).unwrap(),
            None
        );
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
                autolaunch: true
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
        };
        let m = tmp.path().join("m.vrmanifest");
        cfg.register(&PLAYSPACE, &m).unwrap();
        assert!(cfg.is_registered(&m));
        assert!(vrappconfig_path(&cfg.dir, &PLAYSPACE).is_file());
        assert!(!cfg.dir.join("appconfig.json.rsvr-setup.bak").exists());
    }
}
