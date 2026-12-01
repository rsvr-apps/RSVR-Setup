//! The Linux side (desktop PCs and the Steam Frame): running processes
//! from `/proc`, the `.desktop` entry, the version RSVR Setup recorded,
//! the real folders and opening links. Behind the [`System`] trait
//! (`sys.rs`), so the install logic is tested against a fake.
//!
//! There is no registry or "Apps & features" here: what the Windows build
//! keeps there is one small file in the app's folder.

use crate::sys::{collect_version, Procs, System, UninstallEntry};
use anyhow::{Context, Result};
use rsvr_core::apps::{App, Platform};
use rsvr_core::install::{desktop_entry, Paths};
use rsvr_core::xdg;
use std::path::{Path, PathBuf};

/// The version recorded at the last install, in the app's folder.
const VERSION_FILE: &str = ".rsvr-setup-version";

pub struct RealSystem {
    programs_root: PathBuf,
}

/// The system side for a real run or for `--sandbox`.
pub fn system(_sandbox: bool, paths: &Paths) -> RealSystem {
    RealSystem {
        programs_root: paths.programs_root.clone(),
    }
}

impl System for RealSystem {
    fn processes(&self) -> Procs {
        processes()
    }

    fn create_shortcut(
        &self,
        app: &App,
        lnk: &Path,
        target: &Path,
        icon: Option<&Path>,
    ) -> Result<()> {
        let text = desktop_entry(app, target, icon);
        rsvr_core::steamvr::write_atomic(lnk, text.as_bytes())
            .with_context(|| format!("writing {}", lnk.display()))
    }

    fn write_uninstall(&self, _app: &App, e: &UninstallEntry) -> Result<()> {
        let path = e.install_location.join(VERSION_FILE);
        std::fs::write(&path, &e.display_version)
            .with_context(|| format!("writing {}", path.display()))
    }

    fn remove_uninstall(&self, _app: &App) -> Result<()> {
        // It's in the app's folder, which goes with the app.
        Ok(())
    }

    fn recorded_version(&self, app: &App) -> Option<String> {
        let t = std::fs::read_to_string(app.dir(&self.programs_root).join(VERSION_FILE)).ok()?;
        let t = t.trim();
        (!t.is_empty()).then(|| t.to_string())
    }

    fn exe_version_text(&self, exe: &Path, appdata: &Path) -> Option<String> {
        use std::process::{Command, Stdio};
        let child = Command::new(exe)
            .arg("--version")
            .env("XDG_CONFIG_HOME", appdata)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .ok()?;
        collect_version(child)
    }
}

/// Every running process's name (`comm`), plus the full path of the ones
/// that are one of the apps.
pub fn processes() -> Procs {
    let mut out = Procs::default();
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return out;
    };
    for entry in dir.flatten() {
        let name = entry.file_name();
        let Some(pid) = name
            .to_str()
            .filter(|n| n.bytes().all(|b| b.is_ascii_digit()))
        else {
            continue;
        };
        let Ok(comm) = std::fs::read_to_string(format!("/proc/{pid}/comm")) else {
            continue;
        };
        let comm = comm.trim_end_matches('\n').to_string();
        if rsvr_core::ALL.iter().any(|a| a.bin == comm) {
            if let Ok(link) = std::fs::read_link(format!("/proc/{pid}/exe")) {
                out.app_paths.push(xdg::proc_exe(&link));
            }
        }
        out.names.push(comm);
    }
    out
}

/// The real folders: XDG, and SteamVR's config through
/// `~/.config/openvr/openvrpaths.vrpath`.
pub fn real_paths() -> Result<Paths> {
    let home = PathBuf::from(std::env::var_os("HOME").context("no $HOME")?);
    let env_dir = |k: &str| std::env::var_os(k).map(PathBuf::from);
    let (xdg_config, xdg_data) = (env_dir("XDG_CONFIG_HOME"), env_dir("XDG_DATA_HOME"));
    let config = xdg::config_home(xdg_config.as_deref(), &home);
    let vrpath = std::fs::read_to_string(xdg::vrpath_file(&config)).ok();
    Ok(xdg::real_paths(
        Platform::current(),
        &home,
        xdg_config.as_deref(),
        xdg_data.as_deref(),
        vrpath.as_deref(),
        &|p| p.is_dir(),
    ))
}

/// Output goes to the terminal RSVR Setup was started from already.
pub fn attach_console() {}

/// Is there an X11 or Wayland display to open a window on? (Not over SSH
/// on a Steam Frame: the command line works there.)
pub fn has_display() -> bool {
    ["DISPLAY", "WAYLAND_DISPLAY"]
        .iter()
        .any(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty()))
}

/// An exclusive `flock` on `$XDG_RUNTIME_DIR/rsvr-setup.lock` (else a
/// file in the config folder), held while this value lives and dropped by
/// the kernel when the process ends, however it ends.
pub struct SingleInstance(#[allow(dead_code)] Option<std::fs::File>);

/// `None`: another RSVR Setup holds the lock.
pub fn single_instance(paths: &Paths) -> Option<SingleInstance> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.is_dir())
        .unwrap_or_else(|| paths.appdata.join("RSVR-Setup"));
    let _ = std::fs::create_dir_all(&dir);
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("rsvr-setup.lock"))
        .map_err(|e| tracing::warn!("single-instance lock: {e}"))
        .ok();
    let Some(file) = file else {
        // Better to run than to refuse.
        return Some(SingleInstance(None));
    };
    match file.try_lock() {
        Ok(()) => Some(SingleInstance(Some(file))),
        Err(std::fs::TryLockError::WouldBlock) => None,
        // A filesystem without locks: better to run than to refuse.
        Err(e) => {
            tracing::warn!("single-instance lock unavailable: {e}");
            Some(SingleInstance(Some(file)))
        }
    }
}

/// Open a link with the desktop's handler, on a short-lived thread.
pub fn open_url(target: &str) {
    let target = target.to_string();
    let _ = std::thread::Builder::new()
        .name("rsvr-open".into())
        .spawn(move || {
            // SteamVR starts programs with its own runtime libraries on
            // LD_LIBRARY_PATH, which can break the browser we start.
            let r = std::process::Command::new("xdg-open")
                .arg(&target)
                .env_remove("LD_LIBRARY_PATH")
                .env_remove("LD_PRELOAD")
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();
            match r {
                // Reaped here so no zombie is left behind.
                Ok(mut child) => {
                    let _ = child.wait();
                }
                Err(e) => tracing::warn!("couldn't open {target} (is xdg-open installed?): {e}"),
            }
        });
}
