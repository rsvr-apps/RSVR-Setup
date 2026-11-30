//! The three apps and everything fixed about them: where they come from,
//! what SteamVR knows them as, where they keep their files.

use std::path::{Path, PathBuf};

/// GitHub organisation every download comes from.
pub const OWNER: &str = "rsvr-apps";

/// One of the rsvr-apps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct App {
    /// Display name, also the GitHub repository, the install folder, the
    /// Start menu entry, the Apps & features key and the settings folder
    /// under `%APPDATA%`.
    pub name: &'static str,
    /// One line for the app card.
    pub tagline: &'static str,
    /// The exe inside the release zip (and the install folder).
    pub exe: &'static str,
    /// SteamVR application key (what the app registers itself under).
    pub app_key: &'static str,
    /// The `.vrmanifest` file name the app writes.
    pub manifest_file: &'static str,
    /// Arguments SteamVR starts the exe with.
    pub vr_args: &'static str,
    /// The manifest's description string.
    pub manifest_description: &'static str,
    /// Whether the manifest carries `image_path` (`icon.png` next to the
    /// manifest). RSOverlay's doesn't.
    pub manifest_icon: bool,
    /// Whether the manifest carries `action_manifest_path` (`actions.json`
    /// next to it, which the app writes itself at its first start).
    pub manifest_actions: bool,
}

pub const OVERLAY: App = App {
    name: "RSOverlay",
    tagline: "Desktop, window and widget overlays for SteamVR",
    exe: "rsoverlay.exe",
    app_key: "rsoverlay.overlay",
    manifest_file: "rsoverlay.vrmanifest",
    vr_args: "--vr",
    manifest_description: "Open-source desktop, window and widget overlay for SteamVR",
    manifest_icon: false,
    manifest_actions: true,
};

pub const PLAYSPACE: App = App {
    name: "RSPlayspace",
    tagline: "Move, turn and level your SteamVR playspace",
    exe: "rsplayspace.exe",
    app_key: "rsplayspace.overlay",
    manifest_file: "rsplayspace.vrmanifest",
    vr_args: "",
    manifest_description: "Move, turn and level your playspace",
    manifest_icon: true,
    manifest_actions: true,
};

pub const FACE_TRACKING: App = App {
    name: "RSFaceTracking",
    tagline: "Eye and face tracking for VRChat",
    exe: "rsfacetracking.exe",
    app_key: "rsfacetracking.overlay",
    manifest_file: "rsfacetracking.vrmanifest",
    vr_args: "",
    manifest_description: "Eye and face tracking for VRChat",
    manifest_icon: true,
    manifest_actions: false,
};

/// All three, in the order they're listed.
pub const ALL: [App; 3] = [OVERLAY, PLAYSPACE, FACE_TRACKING];

impl App {
    /// `owner/repo` on GitHub.
    pub fn repo(&self) -> String {
        format!("{OWNER}/{}", self.name)
    }

    /// Look an app up by name, ignoring case ("rsoverlay").
    pub fn by_name(name: &str) -> Option<App> {
        ALL.into_iter()
            .find(|a| a.name.eq_ignore_ascii_case(name.trim()))
    }

    /// `<root>\<App>`: where the app is installed.
    pub fn dir(&self, programs_root: &Path) -> PathBuf {
        programs_root.join(self.name)
    }

    /// `<root>\<App>\<exe>`.
    pub fn exe_path(&self, programs_root: &Path) -> PathBuf {
        self.dir(programs_root).join(self.exe)
    }

    /// `%APPDATA%\<App>`: the app's own settings and logs.
    pub fn settings_dir(&self, appdata: &Path) -> PathBuf {
        appdata.join(self.name)
    }

    /// `%APPDATA%\<App>\steamvr`: where the apps write their SteamVR files.
    pub fn steamvr_dir(&self, appdata: &Path) -> PathBuf {
        self.settings_dir(appdata).join("steamvr")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_keys_match_the_apps() {
        assert_eq!(App::by_name("rsplayspace"), Some(PLAYSPACE));
        assert_eq!(App::by_name(" RSOverlay "), Some(OVERLAY));
        assert_eq!(App::by_name("nope"), None);
        assert_eq!(FACE_TRACKING.repo(), "rsvr-apps/RSFaceTracking");
        for a in ALL {
            assert!(a.app_key.ends_with(".overlay"));
            assert!(a.manifest_file.ends_with(".vrmanifest"));
            assert_eq!(
                a.exe.to_lowercase(),
                format!("{}.exe", a.name.to_lowercase())
            );
        }
    }
}
