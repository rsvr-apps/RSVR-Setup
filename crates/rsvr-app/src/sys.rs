//! What RSVR Setup asks of the system it runs on, behind a trait so the
//! install logic is tested against a fake and the tests never touch the
//! real registry, Start menu, desktop entries or processes. The Windows
//! side is in `win.rs`, the Linux side (desktop and Steam Frame) in
//! `linux.rs`.

use anyhow::Result;
use rsvr_core::apps::App;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Child;

/// What the Apps & features entry says (Windows). On Linux only the
/// version is kept, in a file in the app's folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UninstallEntry {
    pub display_version: String,
    pub icon: PathBuf,
    pub install_location: PathBuf,
    pub uninstall_string: String,
    pub url: String,
}

/// Running processes that matter: every process name (is SteamVR up?:
/// exe names on Windows, `comm` on Linux) and the full paths of the apps'
/// programs.
#[derive(Clone, Debug, Default)]
pub struct Procs {
    pub names: Vec<String>,
    pub app_paths: Vec<PathBuf>,
}

pub trait System: Sync {
    fn processes(&self) -> Procs;
    /// The Start menu shortcut (Windows) / `.desktop` file (Linux) at
    /// `lnk`, starting `target`. `icon`: a PNG next to the program.
    fn create_shortcut(
        &self,
        app: &App,
        lnk: &Path,
        target: &Path,
        icon: Option<&Path>,
    ) -> Result<()>;
    fn write_uninstall(&self, app: &App, e: &UninstallEntry) -> Result<()>;
    fn remove_uninstall(&self, app: &App) -> Result<()>;
    /// `DisplayVersion` we recorded at the last install.
    fn recorded_version(&self, app: &App) -> Option<String>;
    /// What `<exe> --version` prints (stdout + stderr), run with the given
    /// settings root (`%APPDATA%` / `$XDG_CONFIG_HOME`); `None` if it
    /// doesn't answer in a few seconds.
    fn exe_version_text(&self, exe: &Path, appdata: &Path) -> Option<String>;
}

/// Wait up to 6 seconds for a `--version` child (stdout and stderr piped)
/// and return what it printed; the child is killed after that.
pub fn collect_version(mut child: Child) -> Option<String> {
    let mut readers = Vec::new();
    if let Some(mut o) = child.stdout.take() {
        readers.push(std::thread::spawn(move || {
            let mut s = String::new();
            let _ = (&mut o).take(64 * 1024).read_to_string(&mut s);
            s
        }));
    }
    if let Some(mut e) = child.stderr.take() {
        readers.push(std::thread::spawn(move || {
            let mut s = String::new();
            let _ = (&mut e).take(64 * 1024).read_to_string(&mut s);
            s
        }));
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(6);
    let finished = loop {
        match child.try_wait() {
            Ok(Some(_)) => break true,
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(20))
            }
            _ => break false,
        }
    };
    if !finished {
        let _ = child.kill();
        let _ = child.wait();
    }
    let text: String = readers
        .into_iter()
        .filter_map(|r| r.join().ok())
        .collect::<Vec<_>>()
        .join("\n");
    finished.then_some(text)
}
