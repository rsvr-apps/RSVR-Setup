//! Installing and removing one app's files: the plan (what goes where),
//! unpacking a release, swapping files in with a way back, and the
//! SteamVR files. Start menu shortcuts and the Apps & features entry are
//! the Windows part and live in the app crate; everything here works on
//! plain folders, so the tests use temp ones.

use crate::apps::App;
use crate::steamvr::{self, manifest_json, SteamVrConfig};
use anyhow::{bail, Context, Result};
use std::io::Read;
use std::path::{Component, Path, PathBuf};

/// Where everything goes. The app passes the real folders; tests pass
/// temp ones.
#[derive(Clone, Debug)]
pub struct Paths {
    /// `%LOCALAPPDATA%\Programs\rsvr-apps`
    pub programs_root: PathBuf,
    /// `%APPDATA%`
    pub appdata: PathBuf,
    /// `%APPDATA%\Microsoft\Windows\Start Menu\Programs\rsvr-apps`
    pub start_menu: PathBuf,
    /// Steam's `config` folder, if Steam / SteamVR was found.
    pub steam_config: Option<PathBuf>,
}

impl Paths {
    /// The setup exe, copied here for Apps & features' Uninstall.
    pub fn setup_exe(&self) -> PathBuf {
        self.programs_root.join("rsvr-setup.exe")
    }

    pub fn app_dir(&self, app: &App) -> PathBuf {
        app.dir(&self.programs_root)
    }

    pub fn app_exe(&self, app: &App) -> PathBuf {
        app.exe_path(&self.programs_root)
    }

    /// The `.vrmanifest` the app itself writes in the same place.
    pub fn manifest(&self, app: &App) -> PathBuf {
        app.steamvr_dir(&self.appdata).join(app.manifest_file)
    }

    pub fn shortcut(&self, app: &App) -> PathBuf {
        self.start_menu.join(format!("{}.lnk", app.name))
    }

    fn staging(&self, app: &App) -> PathBuf {
        self.programs_root.join(".staging").join(app.name)
    }

    fn steamvr(&self) -> Option<SteamVrConfig> {
        self.steam_config
            .as_ref()
            .map(|d| SteamVrConfig { dir: d.clone() })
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

/// A bare exe as the whole package.
pub fn stage_exe(app: &App, bytes: &[u8], staging: &Path) -> Result<Vec<PathBuf>> {
    let _ = std::fs::remove_dir_all(staging);
    std::fs::create_dir_all(staging)?;
    std::fs::write(staging.join(app.exe), bytes)?;
    Ok(vec![PathBuf::from(app.exe)])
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
/// `image_path` points at) in `%APPDATA%\<App>\steamvr`, where the app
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
        Payload::Exe(b) => {
            anyhow::ensure!(b.starts_with(b"MZ"), "download isn't a Windows program");
            stage_exe(&plan.app, b, &staging)?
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
    let steamvr = paths
        .steamvr()
        .filter(|c| c.is_registered(&manifest) || steamvr::vrappconfig_path(&c.dir, app).is_file());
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
            programs_root: root.join("Programs").join("rsvr-apps"),
            appdata: root.join("Roaming"),
            start_menu: root.join("StartMenu").join("rsvr-apps"),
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
        assert_eq!(plan.shortcut, p.start_menu.join("RSOverlay.lnk"));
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
        let c = SteamVrConfig { dir: cfg.clone() };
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
}
