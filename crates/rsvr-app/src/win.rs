//! The Windows side: running processes, the Start menu shortcut, the
//! Apps & features entry, finding Steam, opening links. Behind the
//! [`System`] trait, so the install logic is tested against a fake and the
//! tests never touch the real registry or Start menu.

use anyhow::{Context, Result};
use rsvr_core::apps::App;
use std::path::{Path, PathBuf};

/// What the Apps & features entry says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UninstallEntry {
    pub display_version: String,
    pub icon: PathBuf,
    pub install_location: PathBuf,
    pub uninstall_string: String,
    pub url: String,
}

/// Running processes that matter: every exe name (is SteamVR up?) and the
/// full paths of the apps' exes.
#[derive(Clone, Debug, Default)]
pub struct Procs {
    pub names: Vec<String>,
    pub app_paths: Vec<PathBuf>,
}

pub trait System: Sync {
    fn processes(&self) -> Procs;
    fn create_shortcut(&self, lnk: &Path, target: &Path, description: &str) -> Result<()>;
    fn write_uninstall(&self, app: &App, e: &UninstallEntry) -> Result<()>;
    fn remove_uninstall(&self, app: &App) -> Result<()>;
    /// `DisplayVersion` we recorded at the last install.
    fn recorded_version(&self, app: &App) -> Option<String>;
    /// What `<exe> --version` prints (stdout + stderr), run with the given
    /// `%APPDATA%`; `None` if it doesn't answer in a few seconds.
    fn exe_version_text(&self, exe: &Path, appdata: &Path) -> Option<String>;
}

/// The key under HKCU that holds the Apps & features entries.
pub const UNINSTALL_ROOT: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
/// Where `--sandbox` runs put theirs instead.
pub const SANDBOX_UNINSTALL_ROOT: &str = r"Software\RSVR-Setup-Sandbox\Uninstall";

pub struct RealSystem {
    pub registry_root: &'static str,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

impl System for RealSystem {
    fn processes(&self) -> Procs {
        processes()
    }

    fn create_shortcut(&self, lnk: &Path, target: &Path, description: &str) -> Result<()> {
        use windows::core::HSTRING;
        use windows::Win32::System::Com::{
            CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER,
            COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
        };
        use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
        if let Some(dir) = lnk.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // SAFETY: plain COM: initialised for this thread, interfaces owned
        // by their smart pointers, strings alive for each call.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
                .context("creating a shortcut")?;
            link.SetPath(&HSTRING::from(target.as_os_str()))?;
            if let Some(dir) = target.parent() {
                link.SetWorkingDirectory(&HSTRING::from(dir.as_os_str()))?;
            }
            link.SetDescription(&HSTRING::from(description))?;
            link.SetIconLocation(&HSTRING::from(target.as_os_str()), 0)?;
            let file: IPersistFile = windows::core::ComInterface::cast(&link)?;
            file.Save(&HSTRING::from(lnk.as_os_str()), true)
                .with_context(|| format!("saving {}", lnk.display()))?;
        }
        Ok(())
    }

    fn write_uninstall(&self, app: &App, e: &UninstallEntry) -> Result<()> {
        use windows::core::HSTRING;
        use windows::Win32::System::Registry::*;
        let key = format!(r"{}\{}", self.registry_root, app.name);
        let strings: [(&str, String); 8] = [
            ("DisplayName", app.name.to_string()),
            ("DisplayVersion", e.display_version.clone()),
            ("Publisher", "rsvr-apps".to_string()),
            ("DisplayIcon", e.icon.display().to_string()),
            ("InstallLocation", e.install_location.display().to_string()),
            ("UninstallString", e.uninstall_string.clone()),
            ("URLInfoAbout", e.url.clone()),
            ("Comments", app.tagline.to_string()),
        ];
        // SAFETY: the key handle is closed below; value buffers outlive
        // each call.
        unsafe {
            let mut h = HKEY::default();
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                &HSTRING::from(key.as_str()),
                0,
                None,
                REG_OPTION_NON_VOLATILE,
                KEY_WRITE,
                None,
                &mut h,
                None,
            )
            .context("creating the Apps & features entry")?;
            let mut result = Ok(());
            for (name, value) in &strings {
                let w = wide(value);
                let bytes = std::slice::from_raw_parts(w.as_ptr() as *const u8, w.len() * 2);
                if let Err(e) = RegSetValueExW(h, &HSTRING::from(*name), 0, REG_SZ, Some(bytes)) {
                    result = Err(e);
                }
            }
            for name in ["NoModify", "NoRepair"] {
                let one = 1u32.to_le_bytes();
                let _ = RegSetValueExW(h, &HSTRING::from(name), 0, REG_DWORD, Some(&one));
            }
            let _ = RegCloseKey(h);
            result.context("writing the Apps & features entry")?;
        }
        Ok(())
    }

    fn remove_uninstall(&self, app: &App) -> Result<()> {
        use windows::core::HSTRING;
        use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
        use windows::Win32::System::Registry::{RegDeleteTreeW, HKEY_CURRENT_USER};
        let key = format!(r"{}\{}", self.registry_root, app.name);
        // SAFETY: a plain call with a live string.
        let r = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(key.as_str())) };
        match r {
            Err(e) if e.code() == ERROR_FILE_NOT_FOUND.to_hresult() => Ok(()),
            other => other.context("removing the Apps & features entry"),
        }
    }

    fn recorded_version(&self, app: &App) -> Option<String> {
        read_string(
            &format!(r"{}\{}", self.registry_root, app.name),
            "DisplayVersion",
        )
    }

    fn exe_version_text(&self, exe: &Path, appdata: &Path) -> Option<String> {
        use std::io::Read;
        use std::os::windows::process::CommandExt;
        use std::process::{Command, Stdio};
        let mut child = Command::new(exe)
            .arg("--version")
            .env("APPDATA", appdata)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .spawn()
            .ok()?;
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
}

/// HKCU value as a string.
fn read_string(key: &str, name: &str) -> Option<String> {
    use windows::core::HSTRING;
    use windows::Win32::System::Registry::*;
    // SAFETY: the handle is closed; the buffer is sized by the first call.
    unsafe {
        let mut h = HKEY::default();
        RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(key), 0, KEY_READ, &mut h).ok()?;
        let mut len = 0u32;
        let name = HSTRING::from(name);
        let mut kind = REG_VALUE_TYPE(0);
        let mut out = None;
        if RegQueryValueExW(h, &name, None, Some(&mut kind), None, Some(&mut len)).is_ok()
            && kind == REG_SZ
            && len > 0
        {
            let mut buf = vec![0u16; (len as usize).div_ceil(2)];
            let mut len2 = len;
            if RegQueryValueExW(
                h,
                &name,
                None,
                None,
                Some(buf.as_mut_ptr() as *mut u8),
                Some(&mut len2),
            )
            .is_ok()
            {
                let n = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
                out = Some(String::from_utf16_lossy(&buf[..n]));
            }
        }
        let _ = RegCloseKey(h);
        out
    }
}

/// Every running process's exe name, plus the full path of the ones that
/// are one of the apps.
pub fn processes() -> Procs {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    let mut out = Procs::default();
    // SAFETY: a process snapshot we close; the entry is sized as required.
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return out;
        };
        let mut e = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut ok = Process32FirstW(snap, &mut e).is_ok();
        while ok {
            let n = e.szExeFile.iter().take_while(|c| **c != 0).copied();
            let name = String::from_utf16_lossy(&n.collect::<Vec<_>>());
            if rsvr_core::ALL
                .iter()
                .any(|a| a.exe.eq_ignore_ascii_case(&name))
            {
                if let Some(p) = image_path(e.th32ProcessID) {
                    out.app_paths.push(p);
                }
            }
            out.names.push(name);
            ok = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    out
}

fn image_path(pid: u32) -> Option<PathBuf> {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    // SAFETY: a query-only handle we close; the buffer is as long as said.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        let r =
            QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(h);
        r.ok()?;
        Some(PathBuf::from(String::from_utf16_lossy(
            &buf[..len as usize],
        )))
    }
}

/// Where the real folders are.
pub fn real_paths() -> Result<rsvr_core::install::Paths> {
    let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").context("no %LOCALAPPDATA%")?);
    let appdata = PathBuf::from(std::env::var_os("APPDATA").context("no %APPDATA%")?);
    let vrpath = std::fs::read_to_string(local.join("openvr").join("openvrpaths.vrpath")).ok();
    let steam = read_string(r"Software\Valve\Steam", "SteamPath").map(PathBuf::from);
    let steam_config = rsvr_core::steamvr::config_dir(vrpath.as_deref(), steam.as_deref())
        // Both only help if the folder is there (a stale registry entry).
        .filter(|c| c.is_dir() || c.parent().is_some_and(Path::is_dir));
    Ok(rsvr_core::install::Paths {
        programs_root: local.join("Programs").join("rsvr-apps"),
        start_menu: appdata
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs")
            .join("rsvr-apps"),
        appdata,
        steam_config,
    })
}

/// Open a link or folder with the shell, on a short-lived thread (starting
/// a browser can take a moment).
pub fn open_url(target: &str) {
    let target = target.to_string();
    let _ = std::thread::Builder::new()
        .name("rsvr-open".into())
        .spawn(move || {
            use windows::core::{w, HSTRING, PCWSTR};
            use windows::Win32::Foundation::HWND;
            use windows::Win32::System::Com::{
                CoInitializeEx, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
            };
            use windows::Win32::UI::Shell::ShellExecuteW;
            use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
            // SAFETY: COM set up for this thread as ShellExecute asks; valid,
            // NUL-terminated wide strings for the call's duration.
            let r = unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
                ShellExecuteW(
                    HWND(0),
                    w!("open"),
                    &HSTRING::from(target.as_str()),
                    PCWSTR::null(),
                    PCWSTR::null(),
                    SW_SHOWNORMAL,
                )
            };
            if r.0 <= 32 {
                tracing::warn!("couldn't open {target} (shell error {})", r.0);
            }
        });
}
