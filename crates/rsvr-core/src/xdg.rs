//! Where things are on Linux (desktop and Steam Frame): the XDG folders,
//! SteamVR's config folder found through `openvrpaths.vrpath`, and a few
//! parsers for `/proc`. Pure functions of what they're given (the app
//! crate reads the environment and the file system), so the Windows test
//! runs cover them.

use crate::apps::Platform;
use crate::install::Paths;
use crate::steamvr::{choose_config, config_candidates};
use std::path::{Path, PathBuf};

/// An XDG base directory: the variable's value if it's an absolute path
/// (the spec says to ignore relative ones), else `<home>/<default>`.
pub fn xdg_dir(var: Option<&Path>, home: &Path, default: &str) -> PathBuf {
    match var {
        // `is_absolute` is per host OS; a Linux path starts with a slash.
        Some(p) if p.to_string_lossy().starts_with('/') || p.is_absolute() => p.to_path_buf(),
        _ => home.join(default),
    }
}

/// `$XDG_CONFIG_HOME`, else `~/.config`.
pub fn config_home(xdg: Option<&Path>, home: &Path) -> PathBuf {
    xdg_dir(xdg, home, ".config")
}

/// `$XDG_DATA_HOME`, else `~/.local/share`.
pub fn data_home(xdg: Option<&Path>, home: &Path) -> PathBuf {
    xdg_dir(xdg, home, ".local/share")
}

/// OpenVR's `openvrpaths.vrpath`, where SteamVR lists its config folders.
pub fn vrpath_file(config_home: &Path) -> PathBuf {
    config_home.join("openvr").join("openvrpaths.vrpath")
}

/// Steam folders to look in when `openvrpaths.vrpath` doesn't say.
pub fn steam_folders(home: &Path, data_home: &Path) -> Vec<PathBuf> {
    vec![
        data_home.join("Steam"),
        home.join(".steam").join("steam"),
        home.join(".steam").join("root"),
        home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"),
    ]
}

/// The real folders on Linux:
/// - programs `<data>/rsvr-apps` (`~/.local/share/rsvr-apps`),
/// - settings under `<config>` (`~/.config/<App>`),
/// - desktop entries in `<data>/applications`,
/// - SteamVR's config folder from `vrpath` (the text of
///   `~/.config/openvr/openvrpaths.vrpath`, if there is one): the first
///   folder it lists that exists. A Steam Frame lists
///   `~/.config/openvr/config` first and Steam's own after it; a desktop
///   PC just Steam's. Without the file, Steam's own folders are tried.
///
/// `is_dir` says whether a folder exists.
pub fn real_paths(
    platform: Platform,
    home: &Path,
    xdg_config: Option<&Path>,
    xdg_data: Option<&Path>,
    vrpath: Option<&str>,
    is_dir: &dyn Fn(&Path) -> bool,
) -> Paths {
    let config = config_home(xdg_config, home);
    let data = data_home(xdg_data, home);
    let candidates = config_candidates(vrpath, &steam_folders(home, &data));
    Paths {
        platform,
        programs_root: data.join("rsvr-apps"),
        appdata: config,
        shortcut_dir: data.join("applications"),
        steam_config: choose_config(&candidates, is_dir),
    }
}

/// The path `/proc/<pid>/exe` points to, without the " (deleted)" the
/// kernel appends when the file was replaced or removed while running.
pub fn proc_exe(link: &Path) -> PathBuf {
    let s = link.to_string_lossy();
    PathBuf::from(s.strip_suffix(" (deleted)").unwrap_or(&s).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME_VRPATH: &str = r#"{
        "config": ["/home/deck/.config/openvr/config", "/home/deck/.local/share/Steam/config"],
        "external_drivers": null,
        "jsonid": "vrpathreg",
        "log": ["/home/deck/.local/share/Steam/logs"],
        "runtime": ["/opt/steamvr"],
        "version": 1
    }"#;

    fn dirs(have: &'static [&'static str]) -> impl Fn(&Path) -> bool {
        move |p| have.iter().any(|h| p == Path::new(h))
    }

    #[test]
    fn xdg_variables_must_be_absolute() {
        let home = Path::new("/home/deck");
        assert_eq!(config_home(None, home), Path::new("/home/deck/.config"));
        assert_eq!(
            config_home(Some(Path::new("/cfg")), home),
            Path::new("/cfg")
        );
        assert_eq!(
            config_home(Some(Path::new("relative/x")), home),
            Path::new("/home/deck/.config")
        );
        assert_eq!(data_home(None, home), Path::new("/home/deck/.local/share"));
        assert_eq!(
            vrpath_file(Path::new("/home/deck/.config")),
            Path::new("/home/deck/.config/openvr/openvrpaths.vrpath")
        );
    }

    #[test]
    fn a_steam_frame_edits_its_own_openvr_config() {
        let home = Path::new("/home/deck");
        let p = real_paths(
            Platform::LINUX_ARM64,
            home,
            None,
            None,
            Some(FRAME_VRPATH),
            &dirs(&[
                "/home/deck/.config/openvr/config",
                "/home/deck/.local/share/Steam/config",
            ]),
        );
        assert_eq!(
            p.steam_config.as_deref(),
            Some(Path::new("/home/deck/.config/openvr/config"))
        );
        assert_eq!(
            p.programs_root,
            Path::new("/home/deck/.local/share/rsvr-apps")
        );
        assert_eq!(p.appdata, Path::new("/home/deck/.config"));
        assert_eq!(
            p.shortcut_dir,
            Path::new("/home/deck/.local/share/applications")
        );
        assert_eq!(p.platform, Platform::LINUX_ARM64);
    }

    #[test]
    fn a_desktop_pc_uses_steams_config_folder() {
        let home = Path::new("/home/me");
        let vrpath = r#"{"config":["/home/me/.local/share/Steam/config"]}"#;
        let p = real_paths(
            Platform::LINUX_X64,
            home,
            Some(Path::new("/cfg")),
            Some(Path::new("/data")),
            Some(vrpath),
            &dirs(&["/home/me/.local/share/Steam/config"]),
        );
        assert_eq!(
            p.steam_config.as_deref(),
            Some(Path::new("/home/me/.local/share/Steam/config"))
        );
        // XDG overrides move ours, not SteamVR's.
        assert_eq!(p.programs_root, Path::new("/data/rsvr-apps"));
        assert_eq!(p.appdata, Path::new("/cfg"));
        assert_eq!(p.shortcut_dir, Path::new("/data/applications"));
    }

    #[test]
    fn without_a_vrpath_file_steams_own_folders_are_tried() {
        let home = Path::new("/home/me");
        let p = real_paths(
            Platform::LINUX_X64,
            home,
            None,
            None,
            None,
            &dirs(&["/home/me/.steam/steam/config"]),
        );
        assert_eq!(
            p.steam_config.as_deref(),
            Some(Path::new("/home/me/.steam/steam/config"))
        );
        // No Steam at all.
        let p = real_paths(Platform::LINUX_X64, home, None, None, None, &dirs(&[]));
        assert_eq!(p.steam_config, None);
        // A vrpath naming a folder that's gone falls through to the rest.
        let p = real_paths(
            Platform::LINUX_X64,
            home,
            None,
            None,
            Some(r#"{"config":["/gone/config"]}"#),
            &dirs(&["/home/me/.local/share/Steam/config"]),
        );
        assert_eq!(
            p.steam_config.as_deref(),
            Some(Path::new("/home/me/.local/share/Steam/config"))
        );
    }

    #[test]
    fn a_replaced_program_still_names_its_path() {
        assert_eq!(
            proc_exe(Path::new("/home/deck/x/rsplayspace (deleted)")),
            Path::new("/home/deck/x/rsplayspace")
        );
        assert_eq!(
            proc_exe(Path::new("/usr/bin/bash")),
            Path::new("/usr/bin/bash")
        );
    }
}
