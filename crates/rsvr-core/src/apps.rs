//! The three apps and everything fixed about them: where they come from,
//! what SteamVR knows them as, where they keep their files.

use std::path::{Path, PathBuf};

/// GitHub organisation every download comes from.
pub const OWNER: &str = "rsvr-apps";

/// The operating systems RSVR Setup runs on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Os {
    Windows,
    Linux,
}

/// The CPUs the releases are built for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Arch {
    X64,
    /// aarch64: the Steam Frame (SteamOS).
    Arm64,
}

/// What RSVR Setup installs for: decides which release asset is fetched,
/// the exe's name, the SteamVR manifest key and where files go. Passed
/// around explicitly (rather than read from `cfg!` in the logic), so the
/// Linux rules are tested on Windows too.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Platform {
    pub os: Os,
    pub arch: Arch,
}

impl Platform {
    pub const WINDOWS_X64: Platform = Platform {
        os: Os::Windows,
        arch: Arch::X64,
    };
    pub const LINUX_X64: Platform = Platform {
        os: Os::Linux,
        arch: Arch::X64,
    };
    /// The Steam Frame.
    pub const LINUX_ARM64: Platform = Platform {
        os: Os::Linux,
        arch: Arch::Arm64,
    };

    /// What this build runs on.
    pub const fn current() -> Platform {
        if cfg!(windows) {
            Platform::WINDOWS_X64
        } else if cfg!(target_arch = "aarch64") {
            Platform::LINUX_ARM64
        } else {
            Platform::LINUX_X64
        }
    }

    /// The part of a release asset's name that says which build it is:
    /// `windows-x64`, `linux-x64`, `linux-arm64`.
    pub fn tag(self) -> &'static str {
        match (self.os, self.arch) {
            (Os::Windows, _) => "windows-x64",
            (Os::Linux, Arch::X64) => "linux-x64",
            (Os::Linux, Arch::Arm64) => "linux-arm64",
        }
    }

    /// Does `bytes` look like a program for this platform? A PE file
    /// ("MZ") on Windows; on Linux an ELF file built for this CPU
    /// (`e_machine`: 0x3E x86-64, 0xB7 aarch64), so the other CPU's build
    /// is never swapped in.
    pub fn is_program(self, bytes: &[u8]) -> bool {
        match self.os {
            Os::Windows => bytes.starts_with(b"MZ"),
            Os::Linux => {
                let machine = match self.arch {
                    Arch::X64 => 0x3E,
                    Arch::Arm64 => 0xB7,
                };
                // ELF magic, 64-bit (EI_CLASS 2), little endian (EI_DATA 1).
                bytes.len() >= 20
                    && bytes.starts_with(b"\x7fELF")
                    && bytes[4] == 2
                    && bytes[5] == 1
                    && u16::from_le_bytes([bytes[18], bytes[19]]) == machine
            }
        }
    }

    /// What a download that isn't a program of this platform is called.
    pub fn program_kind(self) -> &'static str {
        match self.os {
            Os::Windows => "a Windows program",
            Os::Linux => "a Linux program for this CPU",
        }
    }
}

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
    /// The program's file name on Linux (no extension).
    pub bin: &'static str,
    /// Releases carry a Linux x86-64 build of this app.
    pub linux_x64: bool,
    /// Releases carry a Linux arm64 build (the Steam Frame).
    pub linux_arm64: bool,
    /// SteamVR application key (what the app registers itself under).
    pub app_key: &'static str,
    /// The `.vrmanifest` file name the app writes.
    pub manifest_file: &'static str,
    /// Arguments SteamVR starts the exe with.
    pub vr_args: &'static str,
    /// The manifest's description string.
    pub manifest_description: &'static str,
    /// Whether the manifest carries `image_path` (`icon.png` next to the
    /// manifest).
    pub manifest_icon: bool,
    /// Whether the manifest carries `action_manifest_path` (`actions.json`
    /// next to it, which the app writes itself at its first start).
    pub manifest_actions: bool,
}

pub const OVERLAY: App = App {
    name: "RSOverlay",
    tagline: "Desktop, window and widget overlays for SteamVR",
    exe: "rsoverlay.exe",
    bin: "rsoverlay",
    // Linux x64 and the Steam Frame (arm64) since v0.2.0-beta.15; older
    // releases have no Linux download, so it shows "No download
    // available" until one does.
    linux_x64: true,
    linux_arm64: true,
    app_key: "rsoverlay.overlay",
    manifest_file: "rsoverlay.vrmanifest",
    vr_args: "--vr",
    manifest_description: "Open-source desktop, window and widget overlay for SteamVR",
    manifest_icon: true,
    manifest_actions: true,
};

pub const PLAYSPACE: App = App {
    name: "RSPlayspace",
    tagline: "Move, turn and level your SteamVR playspace",
    exe: "rsplayspace.exe",
    bin: "rsplayspace",
    linux_x64: true,
    linux_arm64: true,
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
    bin: "rsfacetracking",
    linux_x64: true,
    // Not offered on the Steam Frame: VRChat doesn't run on the headset,
    // this app's home is the PC.
    linux_arm64: false,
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

    /// The program's file name on `os`.
    pub fn program(&self, os: Os) -> &'static str {
        match os {
            Os::Windows => self.exe,
            Os::Linux => self.bin,
        }
    }

    /// `<root>/<App>/<program>`.
    pub fn exe_path(&self, programs_root: &Path, os: Os) -> PathBuf {
        self.dir(programs_root).join(self.program(os))
    }

    /// Does this app have a build for `p`? (Whether a release carrying
    /// it exists is up to the release list.)
    pub fn supported_on(&self, p: Platform) -> bool {
        match (p.os, p.arch) {
            (Os::Windows, _) => true,
            (Os::Linux, Arch::X64) => self.linux_x64,
            (Os::Linux, Arch::Arm64) => self.linux_arm64,
        }
    }

    /// Why the app isn't offered on `p`, `None` if it is.
    pub fn unavailable_note(&self, p: Platform) -> Option<&'static str> {
        if self.supported_on(p) {
            None
        } else if !self.linux_x64 && !self.linux_arm64 {
            Some("Windows only for now")
        } else {
            Some("Not offered on the Steam Frame: it belongs on your PC")
        }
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
            assert_eq!(a.bin, a.name.to_lowercase());
        }
    }

    #[test]
    fn programs_are_named_per_os() {
        assert_eq!(PLAYSPACE.program(Os::Windows), "rsplayspace.exe");
        assert_eq!(PLAYSPACE.program(Os::Linux), "rsplayspace");
        let root = Path::new("/r");
        assert_eq!(
            FACE_TRACKING.exe_path(root, Os::Linux),
            root.join("RSFaceTracking").join("rsfacetracking")
        );
    }

    #[test]
    fn which_app_is_offered_where() {
        for a in ALL {
            assert!(a.supported_on(Platform::WINDOWS_X64));
        }
        // RSOverlay: PC and Steam Frame.
        assert!(OVERLAY.supported_on(Platform::LINUX_X64));
        assert!(OVERLAY.supported_on(Platform::LINUX_ARM64));
        assert_eq!(OVERLAY.unavailable_note(Platform::LINUX_X64), None);
        // RSPlayspace: PC and Steam Frame.
        assert!(PLAYSPACE.supported_on(Platform::LINUX_X64));
        assert!(PLAYSPACE.supported_on(Platform::LINUX_ARM64));
        // RSFaceTracking: the PC, not the Frame.
        assert!(FACE_TRACKING.supported_on(Platform::LINUX_X64));
        assert!(!FACE_TRACKING.supported_on(Platform::LINUX_ARM64));
        assert!(FACE_TRACKING
            .unavailable_note(Platform::LINUX_ARM64)
            .unwrap()
            .contains("Steam Frame"));
        assert_eq!(PLAYSPACE.unavailable_note(Platform::LINUX_ARM64), None);
    }

    #[test]
    fn platforms_name_their_assets_and_recognise_their_programs() {
        assert_eq!(Platform::WINDOWS_X64.tag(), "windows-x64");
        assert_eq!(Platform::LINUX_X64.tag(), "linux-x64");
        assert_eq!(Platform::LINUX_ARM64.tag(), "linux-arm64");
        let elf = |machine: u16| {
            let mut b = vec![0u8; 64];
            b[..4].copy_from_slice(b"\x7fELF");
            b[4] = 2;
            b[5] = 1;
            b[18..20].copy_from_slice(&machine.to_le_bytes());
            b
        };
        assert!(Platform::LINUX_X64.is_program(&elf(0x3E)));
        assert!(!Platform::LINUX_X64.is_program(&elf(0xB7)));
        assert!(Platform::LINUX_ARM64.is_program(&elf(0xB7)));
        assert!(!Platform::LINUX_ARM64.is_program(&elf(0x3E)));
        assert!(!Platform::LINUX_X64.is_program(b"MZ-pe"));
        assert!(!Platform::LINUX_X64.is_program(b"\x7fELF"));
        assert!(Platform::WINDOWS_X64.is_program(b"MZ-pe"));
        assert!(!Platform::WINDOWS_X64.is_program(&elf(0x3E)));
    }
}
