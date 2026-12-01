//! Installing and removing one app's files: the plan (what goes where),
//! unpacking a release, swapping files in with a way back, and the
//! SteamVR files. Start menu shortcuts and the Apps & features entry (and
//! on Linux the desktop entry) are the system part and live in the app
//! crate; everything here works on plain folders, so the tests use temp
//! ones.

use crate::apps::{App, Os, Platform};
use crate::steamvr::{self, manifest_json, SteamVrConfig};
use anyhow::{bail, Context, Result};
use std::io::Read;
use std::path::{Component, Path, PathBuf};

/// Where everything goes. The app passes the real folders; tests pass
/// temp ones.
#[derive(Clone, Debug)]
pub struct Paths {
    /// What this is for: decides the file names and the SteamVR keys.
    pub platform: Platform,
    /// Windows: `%LOCALAPPDATA%\Programs\rsvr-apps`.
    /// Linux: `~/.local/share/rsvr-apps`.
    pub programs_root: PathBuf,
    /// Where the apps keep their settings (`<appdata>/<App>`):
    /// Windows `%APPDATA%`, Linux `~/.config`.
    pub appdata: PathBuf,
    /// Where the launcher entries go. Windows:
    /// `%APPDATA%\Microsoft\Windows\Start Menu\Programs\rsvr-apps`.
    /// Linux: `~/.local/share/applications`.
    pub shortcut_dir: PathBuf,
    /// Steam's / SteamVR's `config` folder, if found.
    pub steam_config: Option<PathBuf>,
}

impl Paths {
    /// Everything inside `root`, for `--sandbox` runs: nothing outside it
    /// is touched.
    pub fn sandbox(root: &Path, platform: Platform) -> Paths {
        match platform.os {
            Os::Windows => Paths {
                platform,
                programs_root: root.join("Local").join("Programs").join("rsvr-apps"),
                appdata: root.join("Roaming"),
                shortcut_dir: root.join("StartMenu").join("rsvr-apps"),
                steam_config: Some(root.join("Steam").join("config")),
            },
            Os::Linux => Paths {
                platform,
                programs_root: root.join("share").join("rsvr-apps"),
                appdata: root.join("config"),
                shortcut_dir: root.join("share").join("applications"),
                steam_config: Some(root.join("Steam").join("config")),
            },
        }
    }

    /// The setup program, copied here for Apps & features' Uninstall (and
    /// to run `--uninstall` from on Linux).
    pub fn setup_exe(&self) -> PathBuf {
        self.programs_root.join(match self.platform.os {
            Os::Windows => "rsvr-setup.exe",
            Os::Linux => "rsvr-setup",
        })
    }

    pub fn app_dir(&self, app: &App) -> PathBuf {
        app.dir(&self.programs_root)
    }

    pub fn app_exe(&self, app: &App) -> PathBuf {
        app.exe_path(&self.programs_root, self.platform.os)
    }

    /// The `.vrmanifest` the app itself writes in the same place.
    pub fn manifest(&self, app: &App) -> PathBuf {
        app.steamvr_dir(&self.appdata).join(app.manifest_file)
    }

    /// The Start menu shortcut (Windows) / the desktop entry (Linux).
    pub fn shortcut(&self, app: &App) -> PathBuf {
        match self.platform.os {
            Os::Windows => self.shortcut_dir.join(format!("{}.lnk", app.name)),
            Os::Linux => self
                .shortcut_dir
                .join(format!("rsvr-apps-{}.desktop", app.bin)),
        }
    }

    fn staging(&self, app: &App) -> PathBuf {
        self.programs_root.join(".staging").join(app.name)
    }

    fn steamvr(&self) -> Option<SteamVrConfig> {
        self.steam_config.as_ref().map(|d| SteamVrConfig {
            dir: d.clone(),
            os: self.platform.os,
        })
    }

    /// `"<setup>" --uninstall <App>`: Apps & features' Uninstall button.
    pub fn uninstall_string(&self, app: &App) -> String {
        format!(
            "\"{}\" --uninstall {}",
            self.setup_exe().display(),
            app.name
        )
    }
}

/// The app's exe is running (or otherwise locked): the user has to close
/// it first.
#[derive(Debug)]
pub struct InUse(pub String);

impl std::fmt::Display for InUse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} is running: close it and try again", self.0)
    }
}

impl std::error::Error for InUse {}

/// Is a running exe holding `exe`? (A running exe can't be opened for
/// writing on Windows; nothing is changed by asking.)
pub fn ensure_not_in_use(app: &App, exe: &Path) -> Result<()> {
    if !exe.is_file() {
        return Ok(());
    }
    match std::fs::OpenOptions::new().write(true).open(exe) {
        Ok(_) => Ok(()),
        Err(_) => Err(InUse(app.name.to_string()).into()),
    }
}

// ── Release packages ──────────────────────────────────────────────────

/// What was downloaded.
#[derive(Clone, Copy)]
pub enum Payload<'a> {
    Zip(&'a [u8]),
    /// A Linux `.tar.gz`.
    Tar(&'a [u8]),
    Exe(&'a [u8]),
}

const MAX_FILE: u64 = 256 << 20;
const MAX_TOTAL: u64 = 512 << 20;

/// Unpack a release zip into `staging` (made empty first): the files in
/// the zip's single top folder (`RSOverlay-v1-windows-x64/…`) or at its
/// root. Names that would leave the folder are an error. The app's exe
/// must be in there. Returns the relative file names.
pub fn extract_zip(app: &App, bytes: &[u8], staging: &Path) -> Result<Vec<PathBuf>> {
    let _ = std::fs::remove_dir_all(staging);
    std::fs::create_dir_all(staging)?;
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).context("not a zip file")?;

    // Every entry's safe, relative name.
    let mut names: Vec<Option<PathBuf>> = Vec::new();
    for i in 0..zip.len() {
        let f = zip.by_index_raw(i)?;
        let name = f
            .enclosed_name()
            .with_context(|| format!("unsafe name in the zip: {:?}", f.name()))?;
        names.push(Some(name));
    }
    // One shared top folder is stripped.
    let first_of = |p: &PathBuf| p.components().next().map(|c| c.as_os_str().to_os_string());
    let top = names.first().and_then(|n| n.as_ref()).and_then(first_of);
    let strip = top.is_some()
        && names.iter().flatten().all(|n| first_of(n) == top)
        && names.iter().flatten().any(|n| n.components().count() > 1);

    let mut written = Vec::new();
    let mut total = 0u64;
    for (i, name) in names.into_iter().enumerate() {
        let mut f = zip.by_index(i)?;
        if f.is_dir() {
            continue;
        }
        let name = name.context("no name")?;
        let rel: PathBuf = if strip {
            name.components().skip(1).collect()
        } else {
            name
        };
        if rel.as_os_str().is_empty()
            || !rel.components().all(|c| matches!(c, Component::Normal(_)))
        {
            bail!("unsafe name in the zip: {}", rel.display());
        }
        if f.size() > MAX_FILE {
            bail!("{} is too large", rel.display());
        }
        total += f.size();
        if total > MAX_TOTAL {
            bail!("the zip unpacks to too much");
        }
        let target = staging.join(&rel);
        if let Some(dir) = target.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut out = std::fs::File::create(&target)?;
        // Limit what is actually produced, not what the header claims.
        let n = std::io::copy(&mut (&mut f).take(MAX_FILE + 1), &mut out)?;
        if n > MAX_FILE {
            bail!("{} is too large", rel.display());
        }
        written.push(rel);
    }
    if !written.iter().any(|p| p == Path::new(app.exe)) {
        bail!("the zip has no {}", app.exe);
    }
    Ok(written)
}

/// Unpack a Linux release tarball into `staging` (made empty first): the
/// files in its single top folder (`RSPlayspace-v1-linux-x64/...`) or at
/// its root. Only plain files are unpacked (a link or device in there is
/// an error), names that would leave the folder are an error, and the
/// program is made executable. The app's program must be in there.
/// Returns the relative file names.
pub fn extract_tar_gz(app: &App, bytes: &[u8], staging: &Path) -> Result<Vec<PathBuf>> {
    let _ = std::fs::remove_dir_all(staging);
    std::fs::create_dir_all(staging)?;
    let open = || tar::Archive::new(flate2::read::GzDecoder::new(std::io::Cursor::new(bytes)));
    let program = Path::new(app.program(Os::Linux));

    // Every entry's safe, relative name (None: a folder, nothing to write).
    let mut names: Vec<(PathBuf, bool)> = Vec::new();
    for entry in open().entries().context("not a tar.gz file")? {
        let entry = entry.context("the tar.gz is damaged")?;
        let kind = entry.header().entry_type();
        let is_dir = kind.is_dir();
        if !is_dir && !kind.is_file() {
            bail!("unsupported entry in the tar.gz: {:?}", entry.path());
        }
        let path = entry.path().context("unreadable name in the tar.gz")?;
        let mut name = PathBuf::new();
        for c in path.components() {
            match c {
                Component::Normal(p) => name.push(p),
                Component::CurDir => {}
                _ => bail!("unsafe name in the tar.gz: {}", path.display()),
            }
        }
        names.push((name, is_dir));
    }
    // One shared top folder is stripped.
    let first_of = |p: &PathBuf| p.components().next().map(|c| c.as_os_str().to_os_string());
    let top = names.first().and_then(|(n, _)| first_of(n));
    let strip = top.is_some()
        && names.iter().all(|(n, _)| first_of(n) == top)
        && names.iter().any(|(n, _)| n.components().count() > 1);

    let mut written = Vec::new();
    let mut total = 0u64;
    for (entry, (name, is_dir)) in open().entries()?.zip(names) {
        let mut entry = entry?;
        if is_dir {
            continue;
        }
        let rel: PathBuf = if strip {
            name.components().skip(1).collect()
        } else {
            name
        };
        if rel.as_os_str().is_empty() {
            bail!("unsafe name in the tar.gz");
        }
        let size = entry.size();
        if size > MAX_FILE {
            bail!("{} is too large", rel.display());
        }
        total += size;
        if total > MAX_TOTAL {
            bail!("the tar.gz unpacks to too much");
        }
        let target = staging.join(&rel);
        if let Some(dir) = target.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut out = std::fs::File::create(&target)?;
        // Limit what is actually produced, not what the header claims.
        let n = std::io::copy(&mut (&mut entry).take(MAX_FILE + 1), &mut out)?;
        if n > MAX_FILE {
            bail!("{} is too large", rel.display());
        }
        drop(out);
        let executable = rel == program || entry.header().mode().unwrap_or(0) & 0o111 != 0;
        set_executable(&target, executable)?;
        written.push(rel);
    }
    if !written.iter().any(|p| p == program) {
        bail!("the tar.gz has no {}", program.display());
    }
    Ok(written)
}

/// Unix permissions of an unpacked file: 755 for programs and libraries
/// that were executable in the archive, 644 for the rest. A no-op where
/// there are no such bits.
#[cfg(unix)]
fn set_executable(path: &Path, executable: bool) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mode = if executable { 0o755 } else { 0o644 };
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
        .with_context(|| format!("setting permissions on {}", path.display()))
}

#[cfg(not(unix))]
fn set_executable(_path: &Path, _executable: bool) -> Result<()> {
    Ok(())
}

/// A bare program as the whole package.
pub fn stage_exe(app: &App, bytes: &[u8], staging: &Path, os: Os) -> Result<Vec<PathBuf>> {
    let _ = std::fs::remove_dir_all(staging);
    std::fs::create_dir_all(staging)?;
    let name = app.program(os);
    std::fs::write(staging.join(name), bytes)?;
    set_executable(&staging.join(name), true)?;
    Ok(vec![PathBuf::from(name)])
}

/// The `.desktop` file for the app on Linux: starts the program, with the
/// icon next to it. Quoting follows the Desktop Entry spec (`Exec` takes
/// the path as one quoted argument).
pub fn desktop_entry(app: &App, exe: &Path, icon: Option<&Path>) -> String {
    let quoted = exe
        .to_string_lossy()
        .replace('\\', "\\\\\\\\")
        .replace('"', "\\\"")
        .replace('`', "\\`")
        .replace('$', "\\$")
        .replace('%', "%%");
    let mut out = format!(
        "[Desktop Entry]\nType=Application\nName={}\nComment={}\nExec=\"{quoted}\"\nTerminal=false\nCategories=Utility;\n",
        app.name, app.tagline
    );
    if let Some(icon) = icon {
        out.push_str(&format!("Icon={}\n", icon.to_string_lossy()));
    }
    out
}

const OLD: &str = "rsvr-old";

fn with_suffix(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_os_string();
    s.push(".");
    s.push(OLD);
    PathBuf::from(s)
}

/// Move the staged files into `dest`. Files already there are set aside
/// first and put back if anything fails, so a failed update leaves the
/// old version working; on success the old ones are deleted. Other files
/// in `dest` (the app's own leftovers, say) are left as they are.
pub fn commit_staged(app: &App, staging: &Path, files: &[PathBuf], dest: &Path) -> Result<()> {
    std::fs::create_dir_all(dest)?;
    // Set-asides of an earlier, interrupted run.
    for f in files {
        let _ = std::fs::remove_file(with_suffix(&dest.join(f)));
    }
    // (target, set-aside if one was made)
    let mut done: Vec<(PathBuf, Option<PathBuf>)> = Vec::new();
    let rollback = |done: &[(PathBuf, Option<PathBuf>)]| {
        for (target, aside) in done.iter().rev() {
            let _ = std::fs::remove_file(target);
            if let Some(a) = aside {
                let _ = std::fs::rename(a, target);
            }
        }
    };
    for f in files {
        let target = dest.join(f);
        if let Some(dir) = target.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let aside = if target.exists() {
            let a = with_suffix(&target);
            if let Err(e) = std::fs::rename(&target, &a) {
                rollback(&done);
                if f == Path::new(app.exe) {
                    return Err(InUse(app.name.to_string()).into());
                }
                bail!("can't replace {}: {e}", target.display());
            }
            Some(a)
        } else {
            None
        };
        if let Err(e) = std::fs::rename(staging.join(f), &target) {
            if let Some(a) = &aside {
                let _ = std::fs::rename(a, &target);
            }
            rollback(&done);
            bail!("can't write {}: {e}", target.display());
        }
        done.push((target, aside));
    }
    for (_, aside) in done {
        if let Some(a) = aside {
            let _ = std::fs::remove_file(a);
        }
    }
    Ok(())
}

// ── Install ───────────────────────────────────────────────────────────

/// What happens with SteamVR's own files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SteamVrPlan {
    /// Edit this `config` folder.
    Register(PathBuf),
    /// SteamVR is running: its files stay untouched. The app registers
    /// itself when it's started with SteamVR, or Register can be pressed
    /// once SteamVR is closed.
    SteamVrRunning,
    /// No Steam / SteamVR found.
    NoSteam,
}

#[derive(Clone, Debug)]
pub struct InstallPlan {
    pub app: App,
    pub platform: Platform,
    pub dir: PathBuf,
    pub exe: PathBuf,
    /// The `.vrmanifest` written and (when possible) registered.
    pub manifest: PathBuf,
    pub shortcut: PathBuf,
    pub uninstall_string: String,
    pub steamvr: SteamVrPlan,
}

pub fn install_plan(app: &App, paths: &Paths, steamvr_running: bool) -> InstallPlan {
    InstallPlan {
        app: *app,
        platform: paths.platform,
        dir: paths.app_dir(app),
        exe: paths.app_exe(app),
        manifest: paths.manifest(app),
        shortcut: paths.shortcut(app),
        uninstall_string: paths.uninstall_string(app),
        steamvr: match (&paths.steam_config, steamvr_running) {
            (_, true) => SteamVrPlan::SteamVrRunning,
            (Some(c), false) => SteamVrPlan::Register(c.clone()),
            (None, false) => SteamVrPlan::NoSteam,
        },
    }
}

/// How SteamVR registration went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SteamVrOutcome {
    Registered(steamvr::Registered),
    /// It was all in place already.
    AlreadyRegistered,
    /// SteamVR is running: restart it (close, then Register) to finish.
    SteamVrRunning,
    NoSteam,
    /// Couldn't edit SteamVR's files; the install itself is fine.
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct InstallReport {
    pub files: usize,
    pub steamvr: SteamVrOutcome,
}

/// Write the app's `.vrmanifest` (and `icon.png`, which the manifest's
/// `image_path` points at) in `<appdata>/<App>/steamvr`, where the app
/// writes the same files itself, and register it with SteamVR as `plan`
/// says.
pub fn register(plan: &InstallPlan, icon: &[u8]) -> Result<SteamVrOutcome> {
    let dir = plan
        .manifest
        .parent()
        .context("manifest has no folder")?
        .to_path_buf();
    std::fs::create_dir_all(&dir)?;
    if plan.app.manifest_icon {
        steamvr::write_atomic(&dir.join("icon.png"), icon)?;
    }
    let text = manifest_json(
        &plan.app,
        plan.platform,
        &plan.exe,
        &dir,
        dir.join("actions.json").is_file(),
    );
    steamvr::write_atomic(&plan.manifest, text.as_bytes())?;
    Ok(match &plan.steamvr {
        SteamVrPlan::SteamVrRunning => SteamVrOutcome::SteamVrRunning,
        SteamVrPlan::NoSteam => SteamVrOutcome::NoSteam,
        SteamVrPlan::Register(config) => {
            match (SteamVrConfig {
                dir: config.clone(),
                os: plan.platform.os,
            })
            .register(&plan.app, &plan.manifest)
            {
                Ok(r) if r == steamvr::Registered::default() => SteamVrOutcome::AlreadyRegistered,
                Ok(r) => SteamVrOutcome::Registered(r),
                Err(e) => SteamVrOutcome::Failed(format!("{e:#}")),
            }
        }
    })
}

/// Unpack `payload`, swap it into the app's folder and write / register
/// the SteamVR files. The old version stays in place if anything before
/// the SteamVR step fails.
pub fn install(
    plan: &InstallPlan,
    paths: &Paths,
    payload: Payload,
    icon: &[u8],
) -> Result<InstallReport> {
    ensure_not_in_use(&plan.app, &plan.exe)?;
    let staging = paths.staging(&plan.app);
    let files = match payload {
        Payload::Zip(b) => extract_zip(&plan.app, b, &staging)?,
        Payload::Tar(b) => extract_tar_gz(&plan.app, b, &staging)?,
        Payload::Exe(b) => {
            anyhow::ensure!(
                plan.platform.is_program(b),
                "download isn't {}",
                plan.platform.program_kind()
            );
            stage_exe(&plan.app, b, &staging, plan.platform.os)?
        }
    };
    let committed = commit_staged(&plan.app, &staging, &files, &plan.dir);
    let _ = std::fs::remove_dir_all(&staging);
    let _ = std::fs::remove_dir(paths.programs_root.join(".staging"));
    committed?;
    let steamvr = register(plan, icon)?;
    Ok(InstallReport {
        files: files.len(),
        steamvr,
    })
}

// ── Remove ────────────────────────────────────────────────────────────

/// Why a removal can't start.
#[derive(Debug, PartialEq, Eq)]
pub enum Blocked {
    /// SteamVR is running and lists the app: its files aren't edited
    /// while it runs, and leaving the entry behind would have it start a
    /// program that's gone.
    SteamVrRunning,
}

impl std::fmt::Display for Blocked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Blocked::SteamVrRunning => {
                write!(
                    f,
                    "SteamVR is running and lists this app: close SteamVR first"
                )
            }
        }
    }
}

impl std::error::Error for Blocked {}

#[derive(Clone, Debug)]
pub struct UninstallPlan {
    pub app: App,
    pub dir: PathBuf,
    pub exe: PathBuf,
    pub manifest: PathBuf,
    pub shortcut: PathBuf,
    /// SteamVR's `config` folder to take the app out of, if it's listed
    /// there.
    pub steamvr: Option<PathBuf>,
    pub os: Os,
    /// `%APPDATA%\<App>`, removed only on request.
    pub settings: PathBuf,
    pub remove_settings: bool,
}

pub fn uninstall_plan(
    app: &App,
    paths: &Paths,
    steamvr_running: bool,
    remove_settings: bool,
) -> Result<UninstallPlan, Blocked> {
    let manifest = paths.manifest(app);
    let steamvr = paths.steamvr().filter(|c| {
        c.lists_app(app, &manifest) || steamvr::vrappconfig_path(&c.dir, app).is_file()
    });
    if steamvr.is_some() && steamvr_running {
        return Err(Blocked::SteamVrRunning);
    }
    Ok(UninstallPlan {
        app: *app,
        dir: paths.app_dir(app),
        exe: paths.app_exe(app),
        manifest,
        shortcut: paths.shortcut(app),
        steamvr: steamvr.map(|c| c.dir),
        os: paths.platform.os,
        settings: app.settings_dir(&paths.appdata),
        remove_settings,
    })
}

#[derive(Clone, Debug, Default)]
pub struct UninstallReport {
    pub steamvr_cleaned: bool,
    pub settings_removed: bool,
}

/// Take the app out of SteamVR, delete its folder and manifest (and its
/// settings if asked). Nothing is touched while its exe is in use.
pub fn uninstall(plan: &UninstallPlan) -> Result<UninstallReport> {
    ensure_not_in_use(&plan.app, &plan.exe)?;
    let mut report = UninstallReport::default();
    if let Some(config) = &plan.steamvr {
        report.steamvr_cleaned = (SteamVrConfig {
            dir: config.clone(),
            os: plan.os,
        })
        .unregister(&plan.app, &plan.manifest)?;
    }
    if plan.dir.exists() {
        std::fs::remove_dir_all(&plan.dir)
            .with_context(|| format!("removing {}", plan.dir.display()))?;
    }
    let _ = std::fs::remove_file(&plan.manifest);
    if plan.remove_settings && plan.settings.exists() {
        std::fs::remove_dir_all(&plan.settings)
            .with_context(|| format!("removing {}", plan.settings.display()))?;
        report.settings_removed = true;
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::{FACE_TRACKING, OVERLAY, PLAYSPACE};
    use std::io::Write;

    fn paths(root: &Path) -> Paths {
        Paths {
            platform: Platform::WINDOWS_X64,
            programs_root: root.join("Programs").join("rsvr-apps"),
            appdata: root.join("Roaming"),
            shortcut_dir: root.join("StartMenu").join("rsvr-apps"),
            steam_config: Some(root.join("Steam").join("config")),
        }
    }

    /// A release zip like the real ones: one folder with the exe, README
    /// and licences.
    fn release_zip(app: &App, exe: &[u8]) -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        let mut z = zip::ZipWriter::new(&mut buf);
        let o = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        let top = format!("{}-v1.0.0-windows-x64", app.name);
        z.add_directory(format!("{top}/"), o).unwrap();
        for (name, body) in [
            (app.exe, exe),
            ("README.md", &b"readme"[..]),
            ("LICENSE-MIT", b"mit"),
            ("LICENSE-APACHE", b"apache"),
            ("THIRD-PARTY.md", b"notices"),
        ] {
            z.start_file(format!("{top}/{name}"), o).unwrap();
            z.write_all(body).unwrap();
        }
        z.finish().unwrap();
        buf.into_inner()
    }

    fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        let mut z = zip::ZipWriter::new(&mut buf);
        let o = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (n, b) in entries {
            z.start_file(*n, o).unwrap();
            z.write_all(b).unwrap();
        }
        z.finish().unwrap();
        buf.into_inner()
    }

    fn exe_bytes(tag: &str) -> Vec<u8> {
        let mut v = b"MZ".to_vec();
        v.extend_from_slice(tag.as_bytes());
        v
    }

    #[test]
    fn extracts_the_release_and_keeps_the_licences() {
        let tmp = tempfile::tempdir().unwrap();
        let zip = release_zip(&FACE_TRACKING, &exe_bytes("a"));
        let files = extract_zip(&FACE_TRACKING, &zip, &tmp.path().join("s")).unwrap();
        let mut names: Vec<String> = files
            .iter()
            .map(|f| f.to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(
            names,
            [
                "LICENSE-APACHE",
                "LICENSE-MIT",
                "README.md",
                "THIRD-PARTY.md",
                "rsfacetracking.exe"
            ]
        );
        assert_eq!(
            std::fs::read(tmp.path().join("s/rsfacetracking.exe")).unwrap(),
            exe_bytes("a")
        );
        assert_eq!(
            std::fs::read(tmp.path().join("s/LICENSE-MIT")).unwrap(),
            b"mit"
        );
    }

    #[test]
    fn a_zip_without_a_top_folder_works_too() {
        let tmp = tempfile::tempdir().unwrap();
        let zip = zip_of(&[("rsplayspace.exe", b"MZ"), ("LICENSE-MIT", b"x")]);
        let files = extract_zip(&PLAYSPACE, &zip, &tmp.path().join("s")).unwrap();
        assert_eq!(files.len(), 2);
        assert!(tmp.path().join("s/rsplayspace.exe").is_file());
    }

    #[test]
    fn bad_zips_are_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let s = tmp.path().join("s");
        // Path traversal.
        let evil = zip_of(&[("../evil.txt", b"x"), ("rsplayspace.exe", b"MZ")]);
        assert!(extract_zip(&PLAYSPACE, &evil, &s).is_err());
        assert!(!tmp.path().join("evil.txt").exists());
        let evil = zip_of(&[("a/../../evil.txt", b"x"), ("a/rsplayspace.exe", b"MZ")]);
        assert!(extract_zip(&PLAYSPACE, &evil, &s).is_err());
        assert!(!tmp.path().join("evil.txt").exists());
        // Absolute: the root is dropped, the file lands inside the folder.
        let abs = zip_of(&[("/abs.txt", b"x"), ("rsplayspace.exe", b"MZ")]);
        extract_zip(&PLAYSPACE, &abs, &s).unwrap();
        assert!(s.join("abs.txt").is_file());
        // No exe.
        let noexe = zip_of(&[("README.md", b"x")]);
        assert!(extract_zip(&PLAYSPACE, &noexe, &s).is_err());
        // The wrong app's exe.
        let other = zip_of(&[("rsoverlay.exe", b"MZ")]);
        assert!(extract_zip(&PLAYSPACE, &other, &s).is_err());
        // Not a zip.
        assert!(extract_zip(&PLAYSPACE, b"MZ not a zip", &s).is_err());
    }

    #[test]
    fn plans_say_where_everything_goes() {
        let tmp = tempfile::tempdir().unwrap();
        let p = paths(tmp.path());
        let plan = install_plan(&OVERLAY, &p, false);
        assert_eq!(
            plan.exe,
            p.programs_root.join("RSOverlay").join("rsoverlay.exe")
        );
        assert_eq!(
            plan.manifest,
            p.appdata
                .join("RSOverlay")
                .join("steamvr")
                .join("rsoverlay.vrmanifest")
        );
        assert_eq!(plan.shortcut, p.shortcut_dir.join("RSOverlay.lnk"));
        assert!(plan
            .uninstall_string
            .ends_with("rsvr-setup.exe\" --uninstall RSOverlay"));
        assert_eq!(
            plan.steamvr,
            SteamVrPlan::Register(p.steam_config.clone().unwrap())
        );
        assert_eq!(
            install_plan(&OVERLAY, &p, true).steamvr,
            SteamVrPlan::SteamVrRunning
        );
        let no_steam = Paths {
            steam_config: None,
            ..p
        };
        assert_eq!(
            install_plan(&OVERLAY, &no_steam, false).steamvr,
            SteamVrPlan::NoSteam
        );
    }

    #[test]
    fn a_fresh_install_unpacks_and_registers() {
        let tmp = tempfile::tempdir().unwrap();
        let p = paths(tmp.path());
        let plan = install_plan(&PLAYSPACE, &p, false);
        let zip = release_zip(&PLAYSPACE, &exe_bytes("v1"));
        let r = install(&plan, &p, Payload::Zip(&zip), b"PNG").unwrap();
        assert_eq!(r.files, 5);
        assert!(matches!(r.steamvr, SteamVrOutcome::Registered(x) if x.listed && x.autolaunch));
        assert_eq!(std::fs::read(&plan.exe).unwrap(), exe_bytes("v1"));
        assert!(plan.dir.join("LICENSE-APACHE").is_file());
        assert!(!p
            .programs_root
            .join(".staging")
            .join("RSPlayspace")
            .exists());
        // The manifest is where the app writes its own, pointing at the exe.
        let m = std::fs::read_to_string(&plan.manifest).unwrap();
        assert_eq!(steamvr::manifest_binary(&m), Some(plan.exe.clone()));
        assert!(
            !m.contains("action_manifest_path"),
            "actions.json isn't there yet"
        );
        assert_eq!(
            std::fs::read(plan.manifest.with_file_name("icon.png")).unwrap(),
            b"PNG"
        );
        let cfg = SteamVrConfig {
            dir: p.steam_config.clone().unwrap(),
            os: Os::Windows,
        };
        assert!(cfg.is_registered(&plan.manifest));
        assert!(steamvr::vrappconfig_path(&cfg.dir, &PLAYSPACE).is_file());

        // Once the app has written its actions.json, a refresh lists it.
        std::fs::write(plan.manifest.with_file_name("actions.json"), "{}").unwrap();
        let r = register(&plan, b"PNG").unwrap();
        assert_eq!(r, SteamVrOutcome::AlreadyRegistered);
        assert!(std::fs::read_to_string(&plan.manifest)
            .unwrap()
            .contains("action_manifest_path"));
    }

    #[test]
    fn an_update_replaces_the_exe_and_keeps_other_files() {
        let tmp = tempfile::tempdir().unwrap();
        let p = paths(tmp.path());
        let plan = install_plan(&OVERLAY, &p, false);
        install(
            &plan,
            &p,
            Payload::Zip(&release_zip(&OVERLAY, &exe_bytes("v1"))),
            b"",
        )
        .unwrap();
        std::fs::write(plan.dir.join("mine.txt"), "keep").unwrap();
        let r = install(
            &plan,
            &p,
            Payload::Zip(&release_zip(&OVERLAY, &exe_bytes("v2"))),
            b"",
        )
        .unwrap();
        assert_eq!(r.steamvr, SteamVrOutcome::AlreadyRegistered);
        assert_eq!(std::fs::read(&plan.exe).unwrap(), exe_bytes("v2"));
        assert_eq!(
            std::fs::read_to_string(plan.dir.join("mine.txt")).unwrap(),
            "keep"
        );
        // No set-asides left.
        let leftovers: Vec<_> = std::fs::read_dir(&plan.dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().ends_with(OLD))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn a_failed_swap_puts_the_old_version_back() {
        let tmp = tempfile::tempdir().unwrap();
        let p = paths(tmp.path());
        let plan = install_plan(&OVERLAY, &p, false);
        install(
            &plan,
            &p,
            Payload::Zip(&release_zip(&OVERLAY, &exe_bytes("v1"))),
            b"",
        )
        .unwrap();
        // The second file isn't there to move: the swap fails after the
        // exe was already replaced.
        let staging = tmp.path().join("stg");
        std::fs::create_dir_all(&staging).unwrap();
        std::fs::write(staging.join(OVERLAY.exe), exe_bytes("v2")).unwrap();
        let files = vec![PathBuf::from(OVERLAY.exe), PathBuf::from("missing.txt")];
        let err = commit_staged(&OVERLAY, &staging, &files, &plan.dir);
        assert!(err.is_err());
        assert_eq!(
            std::fs::read(&plan.exe).unwrap(),
            exe_bytes("v1"),
            "old exe restored"
        );
    }

    #[test]
    fn a_bare_exe_installs_and_a_non_exe_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let p = paths(tmp.path());
        let plan = install_plan(&FACE_TRACKING, &p, false);
        assert!(install(&plan, &p, Payload::Exe(b"<html>"), b"").is_err());
        assert!(!plan.exe.exists());
        install(&plan, &p, Payload::Exe(&exe_bytes("x")), b"").unwrap();
        assert_eq!(std::fs::read(&plan.exe).unwrap(), exe_bytes("x"));
    }

    #[test]
    fn while_steamvr_runs_its_files_stay_untouched() {
        let tmp = tempfile::tempdir().unwrap();
        let p = paths(tmp.path());
        let plan = install_plan(&FACE_TRACKING, &p, true);
        let r = install(
            &plan,
            &p,
            Payload::Zip(&release_zip(&FACE_TRACKING, &exe_bytes("a"))),
            b"I",
        )
        .unwrap();
        assert_eq!(r.steamvr, SteamVrOutcome::SteamVrRunning);
        assert!(plan.manifest.is_file(), "the manifest itself is written");
        assert!(
            !p.steam_config.unwrap().exists(),
            "Steam's config is not touched"
        );
    }

    #[test]
    fn no_steam_means_no_registration_but_a_working_install() {
        let tmp = tempfile::tempdir().unwrap();
        let p = Paths {
            steam_config: None,
            ..paths(tmp.path())
        };
        let plan = install_plan(&OVERLAY, &p, false);
        let r = install(
            &plan,
            &p,
            Payload::Zip(&release_zip(&OVERLAY, &exe_bytes("a"))),
            b"",
        )
        .unwrap();
        assert_eq!(r.steamvr, SteamVrOutcome::NoSteam);
        assert!(plan.exe.is_file());
    }

    #[test]
    fn a_broken_appconfig_fails_only_the_registration() {
        let tmp = tempfile::tempdir().unwrap();
        let p = paths(tmp.path());
        let cfg = p.steam_config.clone().unwrap();
        std::fs::create_dir_all(&cfg).unwrap();
        std::fs::write(cfg.join("appconfig.json"), "{ nope").unwrap();
        let plan = install_plan(&OVERLAY, &p, false);
        let r = install(
            &plan,
            &p,
            Payload::Zip(&release_zip(&OVERLAY, &exe_bytes("a"))),
            b"",
        )
        .unwrap();
        assert!(matches!(r.steamvr, SteamVrOutcome::Failed(_)));
        assert!(plan.exe.is_file());
        assert_eq!(
            std::fs::read_to_string(cfg.join("appconfig.json")).unwrap(),
            "{ nope"
        );
    }

    #[test]
    fn removal_cleans_up_but_keeps_settings_unless_asked() {
        let tmp = tempfile::tempdir().unwrap();
        let p = paths(tmp.path());
        let cfg = p.steam_config.clone().unwrap();
        std::fs::create_dir_all(&cfg).unwrap();
        std::fs::write(
            cfg.join("appconfig.json"),
            r#"{"manifest_paths":["C:/other.vrmanifest"],"version":1}"#,
        )
        .unwrap();
        for app in [OVERLAY, PLAYSPACE] {
            let plan = install_plan(&app, &p, false);
            install(
                &plan,
                &p,
                Payload::Zip(&release_zip(&app, &exe_bytes("a"))),
                b"",
            )
            .unwrap();
        }
        // The app's own settings.
        let settings = OVERLAY.settings_dir(&p.appdata);
        std::fs::write(settings.join("config.toml"), "x=1").unwrap();

        let plan = uninstall_plan(&OVERLAY, &p, false, false).unwrap();
        assert_eq!(plan.steamvr, Some(cfg.clone()));
        let r = uninstall(&plan).unwrap();
        assert!(r.steamvr_cleaned && !r.settings_removed);
        assert!(!p.app_dir(&OVERLAY).exists());
        assert!(!p.manifest(&OVERLAY).exists());
        assert!(settings.join("config.toml").is_file(), "settings stay");
        let c = SteamVrConfig {
            dir: cfg.clone(),
            os: Os::Windows,
        };
        assert!(!c.is_registered(&p.manifest(&OVERLAY)));
        assert!(
            c.is_registered(&p.manifest(&PLAYSPACE)),
            "the other app is untouched"
        );
        assert!(std::fs::read_to_string(cfg.join("appconfig.json"))
            .unwrap()
            .contains("other.vrmanifest"));
        assert!(steamvr::vrappconfig_path(&cfg, &PLAYSPACE).is_file());
        assert!(p.app_dir(&PLAYSPACE).is_dir());

        // Now with the settings too.
        let plan = uninstall_plan(&PLAYSPACE, &p, false, true).unwrap();
        let r = uninstall(&plan).unwrap();
        assert!(r.settings_removed);
        assert!(!PLAYSPACE.settings_dir(&p.appdata).exists());
    }

    #[test]
    fn removal_waits_for_steamvr_when_it_lists_the_app() {
        let tmp = tempfile::tempdir().unwrap();
        let p = paths(tmp.path());
        let plan = install_plan(&OVERLAY, &p, false);
        install(
            &plan,
            &p,
            Payload::Zip(&release_zip(&OVERLAY, &exe_bytes("a"))),
            b"",
        )
        .unwrap();
        assert_eq!(
            uninstall_plan(&OVERLAY, &p, true, false).unwrap_err(),
            Blocked::SteamVrRunning
        );
        // Not listed there: SteamVR running doesn't matter.
        let q = Paths {
            steam_config: Some(tmp.path().join("elsewhere")),
            ..p.clone()
        };
        assert!(uninstall_plan(&OVERLAY, &q, true, false).is_ok());
    }

    #[cfg(windows)]
    #[test]
    fn a_running_exe_blocks_install_and_removal_untouched() {
        let tmp = tempfile::tempdir().unwrap();
        let p = paths(tmp.path());
        let plan = install_plan(&FACE_TRACKING, &p, false);
        install(
            &plan,
            &p,
            Payload::Zip(&release_zip(&FACE_TRACKING, &exe_bytes("v1"))),
            b"",
        )
        .unwrap();
        // Hold the exe open the way a running program does (no sharing).
        use std::os::windows::fs::OpenOptionsExt;
        let _held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&plan.exe)
            .unwrap();
        let e = install(
            &plan,
            &p,
            Payload::Zip(&release_zip(&FACE_TRACKING, &exe_bytes("v2"))),
            b"",
        )
        .unwrap_err();
        assert!(e.downcast_ref::<InUse>().is_some(), "{e:#}");
        let up = uninstall_plan(&FACE_TRACKING, &p, false, true).unwrap();
        let e = uninstall(&up).unwrap_err();
        assert!(e.downcast_ref::<InUse>().is_some());
        assert!(
            plan.dir.join("LICENSE-MIT").is_file(),
            "nothing was removed"
        );
        assert!(FACE_TRACKING.settings_dir(&p.appdata).exists());
        drop(_held);
        assert_eq!(std::fs::read(&plan.exe).unwrap(), exe_bytes("v1"));
    }

    // ── Linux ─────────────────────────────────────────────────────────

    fn linux_paths(root: &Path, platform: Platform) -> Paths {
        Paths::sandbox(root, platform)
    }

    fn elf(machine: u16, tag: &str) -> Vec<u8> {
        let mut b = vec![0u8; 64];
        b[..4].copy_from_slice(b"\x7fELF");
        b[4] = 2;
        b[5] = 1;
        b[18..20].copy_from_slice(&machine.to_le_bytes());
        b.extend_from_slice(tag.as_bytes());
        b
    }

    /// A tarball like RSPlayspace's: one folder with the program, the
    /// README and licences (and a library next to the program).
    fn tarball(top: Option<&str>, entries: &[(&str, &[u8], u32)]) -> Vec<u8> {
        let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        let mut b = tar::Builder::new(gz);
        for (name, body, mode) in entries {
            let mut h = tar::Header::new_gnu();
            h.set_size(body.len() as u64);
            h.set_mode(*mode);
            h.set_entry_type(tar::EntryType::Regular);
            let path = match top {
                Some(t) => format!("{t}/{name}"),
                None => name.to_string(),
            };
            // Written raw: `set_path` refuses the unsafe names some tests use.
            h.as_old_mut().name[..path.len()].copy_from_slice(path.as_bytes());
            h.set_cksum();
            b.append(&h, *body).unwrap();
        }
        b.into_inner().unwrap().finish().unwrap()
    }

    fn release_tar(app: &App, exe: &[u8]) -> Vec<u8> {
        tarball(
            Some(&format!("{}-v1.0.0-linux-arm64", app.name)),
            &[
                (app.bin, exe, 0o755),
                ("README.md", b"readme", 0o644),
                ("LICENSE-MIT", b"mit", 0o644),
                ("libopenvr_api.so", b"so", 0o644),
            ],
        )
    }

    #[test]
    fn linux_paths_follow_the_xdg_layout() {
        let root = Path::new("/home/deck");
        let p = Paths {
            platform: Platform::LINUX_ARM64,
            programs_root: root.join(".local/share/rsvr-apps"),
            appdata: root.join(".config"),
            shortcut_dir: root.join(".local/share/applications"),
            steam_config: Some(root.join(".config/openvr/config")),
        };
        assert_eq!(
            p.app_exe(&PLAYSPACE),
            root.join(".local/share/rsvr-apps/RSPlayspace/rsplayspace")
        );
        assert_eq!(
            p.manifest(&PLAYSPACE),
            root.join(".config/RSPlayspace/steamvr/rsplayspace.vrmanifest")
        );
        assert_eq!(
            p.shortcut(&FACE_TRACKING),
            root.join(".local/share/applications/rsvr-apps-rsfacetracking.desktop")
        );
        assert_eq!(
            p.setup_exe(),
            root.join(".local/share/rsvr-apps/rsvr-setup")
        );
        assert_eq!(
            PLAYSPACE.settings_dir(&p.appdata),
            root.join(".config/RSPlayspace")
        );
        let plan = install_plan(&PLAYSPACE, &p, false);
        assert_eq!(plan.platform, Platform::LINUX_ARM64);
        assert_eq!(
            plan.steamvr,
            SteamVrPlan::Register(root.join(".config/openvr/config"))
        );
        assert_eq!(
            install_plan(&PLAYSPACE, &p, true).steamvr,
            SteamVrPlan::SteamVrRunning
        );
    }

    #[test]
    fn the_sandbox_keeps_everything_inside_its_folder() {
        for platform in [Platform::WINDOWS_X64, Platform::LINUX_X64] {
            let root = Path::new("/sandbox");
            let p = Paths::sandbox(root, platform);
            for dir in [
                &p.programs_root,
                &p.appdata,
                &p.shortcut_dir,
                p.steam_config.as_ref().unwrap(),
            ] {
                assert!(dir.starts_with(root), "{dir:?}");
            }
            assert!(p.shortcut(&PLAYSPACE).starts_with(root));
        }
    }

    #[test]
    fn a_tarball_unpacks_with_the_program_executable() {
        let tmp = tempfile::tempdir().unwrap();
        let s = tmp.path().join("s");
        let files =
            extract_tar_gz(&PLAYSPACE, &release_tar(&PLAYSPACE, &elf(0xB7, "v1")), &s).unwrap();
        let mut names: Vec<String> = files.iter().map(|f| f.display().to_string()).collect();
        names.sort();
        assert_eq!(
            names,
            [
                "LICENSE-MIT",
                "README.md",
                "libopenvr_api.so",
                "rsplayspace"
            ]
        );
        assert_eq!(
            std::fs::read(s.join("rsplayspace")).unwrap(),
            elf(0xB7, "v1")
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |n: &str| std::fs::metadata(s.join(n)).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode("rsplayspace"), 0o755);
            assert_eq!(mode("README.md"), 0o644);
        }
        // Without a top folder too.
        let flat = tarball(
            None,
            &[("rsplayspace", b"x", 0o644), ("LICENSE-MIT", b"y", 0o644)],
        );
        assert!(extract_tar_gz(&PLAYSPACE, &flat, &s).is_ok());
        assert!(s.join("rsplayspace").is_file());
    }

    #[test]
    fn bad_tarballs_are_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let s = tmp.path().join("s");
        let evil = tarball(
            None,
            &[("../evil", b"x", 0o644), ("rsplayspace", b"x", 0o755)],
        );
        assert!(extract_tar_gz(&PLAYSPACE, &evil, &s).is_err());
        assert!(!tmp.path().join("evil").exists());
        let evil = tarball(None, &[("/abs", b"x", 0o644), ("rsplayspace", b"x", 0o755)]);
        assert!(extract_tar_gz(&PLAYSPACE, &evil, &s).is_err());
        // No program, or another app's.
        let none = tarball(None, &[("README.md", b"x", 0o644)]);
        assert!(extract_tar_gz(&PLAYSPACE, &none, &s).is_err());
        let other = tarball(None, &[("rsoverlay", b"x", 0o755)]);
        assert!(extract_tar_gz(&PLAYSPACE, &other, &s).is_err());
        // Not a tarball at all.
        assert!(extract_tar_gz(&PLAYSPACE, b"MZ not gzip", &s).is_err());
        // A link isn't unpacked.
        let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        let mut b = tar::Builder::new(gz);
        let mut h = tar::Header::new_gnu();
        h.set_entry_type(tar::EntryType::Symlink);
        h.set_size(0);
        b.append_link(&mut h, "rsplayspace", "/etc/passwd").unwrap();
        let link = b.into_inner().unwrap().finish().unwrap();
        assert!(extract_tar_gz(&PLAYSPACE, &link, &s).is_err());
    }

    #[test]
    fn the_desktop_entry_quotes_the_path() {
        let e = desktop_entry(
            &PLAYSPACE,
            Path::new("/home/deck/.local/share/rsvr-apps/RSPlayspace/rsplayspace"),
            Some(Path::new(
                "/home/deck/.local/share/rsvr-apps/RSPlayspace/icon.png",
            )),
        );
        assert!(e.starts_with("[Desktop Entry]\nType=Application\nName=RSPlayspace\n"));
        assert!(e.contains("Exec=\"/home/deck/.local/share/rsvr-apps/RSPlayspace/rsplayspace\"\n"));
        assert!(e.contains("Icon=/home/deck/.local/share/rsvr-apps/RSPlayspace/icon.png\n"));
        assert!(e.contains("Comment=Move, turn and level your SteamVR playspace\n"));
        assert!(e.ends_with('\n'));
        // Awkward characters: space is fine inside the quotes, the rest is escaped.
        let e = desktop_entry(&PLAYSPACE, Path::new("/a b/\"x\"/$y/`z`/100%/b\\s"), None);
        assert!(
            e.contains("Exec=\"/a b/\\\"x\\\"/\\$y/\\`z\\`/100%%/b\\\\\\\\s\"\n"),
            "{e}"
        );
        assert!(!e.contains("Icon="));
    }

    /// Installs `app` for `platform` into a sandbox and returns the plan.
    fn install_linux(root: &Path, platform: Platform, app: &App, tar: &[u8]) -> InstallPlan {
        let p = linux_paths(root, platform);
        let plan = install_plan(app, &p, false);
        install(&plan, &p, Payload::Tar(tar), b"PNG").unwrap();
        plan
    }

    #[test]
    fn a_linux_install_writes_the_manifest_under_the_cpus_key() {
        for (platform, machine, key) in [
            (Platform::LINUX_ARM64, 0xB7, "binary_path_linux_arm"),
            (Platform::LINUX_X64, 0x3E, "binary_path_linux"),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let tar = release_tar(&PLAYSPACE, &elf(machine, "v1"));
            let plan = install_linux(tmp.path(), platform, &PLAYSPACE, &tar);
            assert!(plan.exe.is_file());
            assert!(
                plan.dir.join("libopenvr_api.so").is_file(),
                "libraries kept"
            );
            assert_eq!(plan.exe.file_name().unwrap(), "rsplayspace");
            let text = std::fs::read_to_string(&plan.manifest).unwrap();
            let m: serde_json::Value = serde_json::from_str(&text).unwrap();
            let a = &m["applications"][0];
            assert_eq!(a[key], plan.exe.to_string_lossy().as_ref());
            assert!(a.get("binary_path_windows").is_none());
            assert_eq!(steamvr::manifest_binary(&text), Some(plan.exe.clone()));
            assert!(plan.manifest.with_file_name("icon.png").is_file());
            // Registered in the sandbox's config, with auto-launch.
            let cfg = SteamVrConfig {
                dir: tmp.path().join("Steam/config"),
                os: Os::Linux,
            };
            assert!(cfg.is_registered(&plan.manifest));
            assert!(steamvr::vrappconfig_path(&cfg.dir, &PLAYSPACE).is_file());
        }
    }

    #[test]
    fn a_linux_bare_program_must_be_for_this_cpu() {
        let tmp = tempfile::tempdir().unwrap();
        let p = linux_paths(tmp.path(), Platform::LINUX_ARM64);
        let plan = install_plan(&PLAYSPACE, &p, false);
        // The x86-64 build, a Windows exe and a web page are all refused.
        for bad in [elf(0x3E, "x"), b"MZ-windows".to_vec(), b"<html>".to_vec()] {
            let e = install(&plan, &p, Payload::Exe(&bad), b"").unwrap_err();
            assert!(format!("{e:#}").contains("Linux program"), "{e:#}");
        }
        assert!(!plan.exe.exists());
        install(&plan, &p, Payload::Exe(&elf(0xB7, "ok")), b"").unwrap();
        assert_eq!(std::fs::read(&plan.exe).unwrap(), elf(0xB7, "ok"));
    }

    #[test]
    fn installing_again_replaces_a_stale_registration_of_the_app() {
        let tmp = tempfile::tempdir().unwrap();
        let p = linux_paths(tmp.path(), Platform::LINUX_ARM64);
        // An earlier registration of the same app key from another place.
        let stale = tmp.path().join("old/steamvr/rsplayspace.vrmanifest");
        std::fs::create_dir_all(stale.parent().unwrap()).unwrap();
        std::fs::write(
            &stale,
            steamvr::manifest_json(
                &PLAYSPACE,
                Platform::LINUX_ARM64,
                Path::new("/old/rsplayspace"),
                Path::new("/old"),
                false,
            ),
        )
        .unwrap();
        let cfg = SteamVrConfig {
            dir: p.steam_config.clone().unwrap(),
            os: Os::Linux,
        };
        std::fs::create_dir_all(&cfg.dir).unwrap();
        let other = "/keep/other.vrmanifest";
        std::fs::write(
            cfg.appconfig_path(),
            serde_json::json!({"manifest_paths": [other, stale.to_string_lossy()]}).to_string(),
        )
        .unwrap();

        let plan = install_plan(&PLAYSPACE, &p, false);
        let tar = release_tar(&PLAYSPACE, &elf(0xB7, "v1"));
        let r = install(&plan, &p, Payload::Tar(&tar), b"PNG").unwrap();
        let SteamVrOutcome::Registered(reg) = r.steamvr else {
            panic!("{:?}", r.steamvr);
        };
        assert_eq!(reg.stale_removed, 1);
        let text = std::fs::read_to_string(cfg.appconfig_path()).unwrap();
        let doc: serde_json::Value = serde_json::from_str(&text).unwrap();
        let list: Vec<&str> = doc["manifest_paths"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(list, [other, plan.manifest.to_str().unwrap()]);

        // An update changes nothing in SteamVR's files.
        let r = install(&plan, &p, Payload::Tar(&tar), b"PNG").unwrap();
        assert_eq!(r.steamvr, SteamVrOutcome::AlreadyRegistered);
        assert_eq!(std::fs::read_to_string(cfg.appconfig_path()).unwrap(), text);

        // Removing takes ours out and keeps the other app.
        let up = uninstall_plan(&PLAYSPACE, &p, false, false).unwrap();
        uninstall(&up).unwrap();
        let doc: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(cfg.appconfig_path()).unwrap()).unwrap();
        assert_eq!(doc["manifest_paths"], serde_json::json!([other]));
        assert!(!plan.dir.exists());
    }
}
