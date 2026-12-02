//! The operations the window and the command line run: look at what's
//! installed, ask GitHub, install / update, register with SteamVR, remove.
//! Everything outside this program (network, processes, registry, shortcuts)
//! comes in through [`Net`] and [`System`], so the tests run all of it
//! against fakes and temp folders.

use crate::net::{sha256, Net};
use crate::sys::{System, UninstallEntry};
use anyhow::{bail, ensure, Context, Result};
use rsvr_core::apps::{App, Os, Platform};
use rsvr_core::existing::{self, Existing};
use rsvr_core::install::{self, Paths, Payload, SteamVrOutcome};
use rsvr_core::release::{self, Package, Release};
use rsvr_core::steamvr::{steamvr_running, SteamVrConfig};
use rsvr_core::version::{parse_version_output, Version};
use std::path::PathBuf;

/// Biggest release list / package accepted.
const MAX_LIST: usize = 2 << 20;
const MAX_PACKAGE: usize = 128 << 20;

/// Where things go on this PC, and the one switch that makes a run
/// harmless (`--sandbox`).
pub struct Env {
    pub paths: Paths,
    /// A `--sandbox` run: everything lives in a scratch folder, SteamVR's
    /// real state is not consulted.
    pub sandbox: bool,
    /// The running setup program, copied next to the apps for Apps &
    /// features' Uninstall (and for `--uninstall` on Linux).
    pub setup_source: Option<PathBuf>,
}

pub struct Ctx<'a> {
    pub env: &'a Env,
    pub sys: &'a dyn System,
    pub net: &'a dyn Net,
}

/// `(what's happening, fraction done if known)`.
pub type Progress<'a> = &'a mut dyn FnMut(&str, Option<f32>);

/// The app's icon (also the one in its SteamVR manifest). On the Steam
/// Frame (ARM Linux) the apps' own headset builds carry a Steam Frame
/// badge, so the copies on the headset can be told apart from the PC's;
/// use the same here.
pub fn icon_png(app: &App) -> &'static [u8] {
    let headset = cfg!(all(target_os = "linux", target_arch = "aarch64"));
    match (app.name, headset) {
        ("RSOverlay", false) => include_bytes!("../assets/rsoverlay.png"),
        ("RSOverlay", true) => include_bytes!("../assets/rsoverlay-headset.png"),
        ("RSPlayspace", false) => include_bytes!("../assets/rsplayspace.png"),
        ("RSPlayspace", true) => include_bytes!("../assets/rsplayspace-headset.png"),
        _ => include_bytes!("../assets/rsfacetracking.png"),
    }
}

// ── Looking ───────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SteamVrState {
    Registered,
    NotRegistered,
    /// No Steam found to look at.
    Unknown,
}

#[derive(Clone, Debug)]
pub struct Found {
    pub app: App,
    pub installed: bool,
    /// The installed version, if it could be told.
    pub version: Option<Version>,
    pub existing: Vec<Existing>,
    pub steamvr: SteamVrState,
}

#[derive(Clone, Debug)]
pub struct Scan {
    pub apps: Vec<Found>,
    pub steamvr_running: bool,
}

pub fn is_steamvr_running(ctx: &Ctx) -> bool {
    !ctx.env.sandbox && steamvr_running(ctx.sys.processes().names.iter().map(String::as_str))
}

/// What's on this PC: ours installed (and which version), copies elsewhere,
/// SteamVR's state.
pub fn scan(ctx: &Ctx) -> Scan {
    let procs = ctx.sys.processes();
    let running = !ctx.env.sandbox && steamvr_running(procs.names.iter().map(String::as_str));
    let p = &ctx.env.paths;
    let apps = rsvr_core::ALL
        .iter()
        .map(|app| {
            let exe = p.app_exe(app);
            let installed = exe.is_file();
            let version = installed.then(|| installed_version(ctx, app)).flatten();
            let manifest = p.manifest(app);
            let text = std::fs::read_to_string(&manifest).ok();
            // A manifest of ours doesn't make a foreign install; one the
            // app wrote for another exe does.
            let existing = existing::find(
                p.platform.os,
                app,
                &exe,
                text.as_deref(),
                &procs.app_paths,
                &|f| f.is_file(),
            );
            let steamvr = match &p.steam_config {
                Some(c)
                    if (SteamVrConfig {
                        dir: c.clone(),
                        os: p.platform.os,
                    })
                    .is_registered(&manifest) =>
                {
                    SteamVrState::Registered
                }
                Some(_) => SteamVrState::NotRegistered,
                None => SteamVrState::Unknown,
            };
            Found {
                app: *app,
                installed,
                version,
                existing,
                steamvr,
            }
        })
        .collect();
    Scan {
        apps,
        steamvr_running: running,
    }
}

/// What the installed exe says it is (the apps update themselves, so what
/// we wrote down may be old); the Apps & features entry if it doesn't say.
fn installed_version(ctx: &Ctx, app: &App) -> Option<Version> {
    let exe = ctx.env.paths.app_exe(app);
    ctx.sys
        .exe_version_text(&exe, &ctx.env.paths.appdata)
        .and_then(|t| parse_version_output(app.name, &t))
        .or_else(|| {
            ctx.sys
                .recorded_version(app)
                .and_then(|v| Version::parse(&v))
        })
}

/// The newest release of `app` that has a download for `platform` (test
/// builds too if asked). `None`: nothing to offer, which includes an app
/// that isn't built for this system at all (no request is made then).
pub fn fetch_latest(
    net: &dyn Net,
    app: &App,
    prereleases: bool,
    platform: Platform,
) -> Result<Option<Release>> {
    if !app.supported_on(platform) {
        return Ok(None);
    }
    let body = net.api(&release::api_path(app.name), MAX_LIST)?;
    Ok(release::newest_from_json(
        app.name,
        &String::from_utf8(body)?,
        prereleases,
        platform,
    ))
}

// ── Installing ────────────────────────────────────────────────────────

#[derive(Clone, Debug)]
pub struct Installed {
    pub tag: String,
    pub steamvr: SteamVrOutcome,
}

/// Download `rel`, check it, install it, then the shortcut and the Apps &
/// features entry. Refuses to start if the app is running.
pub fn install_app(ctx: &Ctx, app: &App, rel: &Release, progress: Progress) -> Result<Installed> {
    let p = &ctx.env.paths;
    progress("Checking", None);
    ensure!(
        app.supported_on(p.platform),
        "{} isn't available for this system",
        app.name
    );
    let plan = install::install_plan(app, p, is_steamvr_running(ctx));
    install::ensure_not_in_use(app, &plan.exe)?;

    let (url, sha_url) = rel.package.urls();
    for u in [url, sha_url] {
        ensure!(
            release::is_download(app.name, u),
            "refusing to download from {u}"
        );
    }
    progress("Downloading", Some(0.0));
    let sha_text = String::from_utf8(ctx.net.download(sha_url, 4096, &mut |_, _| {})?)?;
    let want = release::parse_sha256(&sha_text).context("the checksum file is unreadable")?;
    let bytes = ctx.net.download(url, MAX_PACKAGE, &mut |got, total| {
        progress("Downloading", total.map(|t| got as f32 / t.max(1) as f32));
    })?;
    progress("Checking the download", None);
    ensure!(
        sha256(&bytes)? == want,
        "the download is damaged (checksum doesn't match)"
    );

    progress("Installing", None);
    let payload = match &rel.package {
        Package::Zip { .. } => Payload::Zip(&bytes),
        Package::Tar { .. } => Payload::Tar(&bytes),
        Package::Exe { .. } => Payload::Exe(&bytes),
    };
    let report = install::install(&plan, p, payload, icon_png(app))?;

    progress(
        match p.platform.os {
            Os::Windows => "Adding the shortcut",
            Os::Linux => "Adding the desktop entry",
        },
        None,
    );
    // The desktop entry's icon sits next to the program.
    let icon = (p.platform.os == Os::Linux)
        .then(|| plan.dir.join("icon.png"))
        .filter(|f| std::fs::write(f, icon_png(app)).is_ok());
    ctx.sys
        .create_shortcut(app, &plan.shortcut, &plan.exe, icon.as_deref())
        .context(match p.platform.os {
            Os::Windows => "Start menu shortcut",
            Os::Linux => "desktop entry",
        })?;
    ctx.sys
        .write_uninstall(
            app,
            &UninstallEntry {
                display_version: rel.version.to_string(),
                icon: plan.exe.clone(),
                install_location: plan.dir.clone(),
                uninstall_string: plan.uninstall_string.clone(),
                url: release::releases_url(app.name)
                    .trim_end_matches("/releases")
                    .to_string(),
            },
        )
        .context(match p.platform.os {
            Os::Windows => "Apps & features entry",
            Os::Linux => "recording the version",
        })?;
    ensure_setup_copy(ctx.env);
    Ok(Installed {
        tag: rel.tag.clone(),
        steamvr: report.steamvr,
    })
}

/// Copy the running setup exe next to the apps, for Apps & features'
/// Uninstall. A copy that's in use (the uninstaller running from it) is
/// left alone.
pub fn ensure_setup_copy(env: &Env) {
    let Some(src) = &env.setup_source else { return };
    let dst = env.paths.setup_exe();
    if src == &dst {
        return;
    }
    let tmp = dst.with_extension("exe.tmp");
    let copy = || -> std::io::Result<()> {
        std::fs::create_dir_all(&env.paths.programs_root)?;
        std::fs::copy(src, &tmp)?;
        std::fs::rename(&tmp, &dst)
    };
    if let Err(e) = copy() {
        let _ = std::fs::remove_file(&tmp);
        tracing::warn!("couldn't copy the setup program to {}: {e}", dst.display());
    }
}

/// Write the SteamVR manifest again and list it with SteamVR (for an
/// installed app: "Register with SteamVR").
pub fn register_app(ctx: &Ctx, app: &App) -> Result<SteamVrOutcome> {
    let plan = install::install_plan(app, &ctx.env.paths, is_steamvr_running(ctx));
    ensure!(plan.exe.is_file(), "{} isn't installed", app.name);
    install::register(&plan, icon_png(app))
}

// ── Removing ──────────────────────────────────────────────────────────

/// Remove the app: SteamVR entries (SteamVR closed), files, shortcut, the
/// Apps & features entry; its settings only if asked.
pub fn remove_app(ctx: &Ctx, app: &App, remove_settings: bool) -> Result<install::UninstallReport> {
    let p = &ctx.env.paths;
    let plan = match install::uninstall_plan(app, p, is_steamvr_running(ctx), remove_settings) {
        Ok(plan) => plan,
        Err(b) => bail!("{b}"),
    };
    let report = install::uninstall(&plan)?;
    let _ = std::fs::remove_file(&plan.shortcut);
    // The Start menu folder goes with its last shortcut. (On Linux the
    // desktop entries share `~/.local/share/applications`: never removed.)
    if p.platform.os == Os::Windows {
        let _ = std::fs::remove_dir(&p.shortcut_dir);
    }
    ctx.sys.remove_uninstall(app)?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::Procs;
    use rsvr_core::apps::{FACE_TRACKING, OVERLAY, PLAYSPACE};
    use rsvr_core::steamvr;
    use std::collections::HashMap;
    use std::io::Write;
    use std::path::Path;
    use std::sync::Mutex;

    const TAG: &str = "v0.3.0-beta.1";

    fn zip_for(app: &App, exe: &[u8]) -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        let mut z = zip::ZipWriter::new(&mut buf);
        let o = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        let top = format!("{}-{TAG}-windows-x64", app.name);
        for (n, b) in [
            (app.exe, exe),
            ("LICENSE-MIT", &b"mit"[..]),
            ("README.md", b"r"),
        ] {
            z.start_file(format!("{top}/{n}"), o).unwrap();
            z.write_all(b).unwrap();
        }
        z.finish().unwrap();
        buf.into_inner()
    }

    fn hex(d: [u8; 32]) -> String {
        d.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// A release tarball like the Linux ones: a folder with the program,
    /// README and licence.
    fn tar_for(app: &App, platform: Platform, exe: &[u8]) -> Vec<u8> {
        let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        let mut b = tar::Builder::new(gz);
        let top = format!("{}-{TAG}-{}", app.name, platform.tag());
        for (n, body, mode) in [
            (app.bin, exe, 0o755),
            ("LICENSE-MIT", &b"mit"[..], 0o644),
            ("README.md", b"r", 0o644),
        ] {
            let mut h = tar::Header::new_gnu();
            h.set_size(body.len() as u64);
            h.set_mode(mode);
            h.set_entry_type(tar::EntryType::Regular);
            h.set_cksum();
            b.append_data(&mut h, format!("{top}/{n}"), body).unwrap();
        }
        b.into_inner().unwrap().finish().unwrap()
    }

    /// A fake GitHub: a release list per repo and the files behind it. An
    /// app has assets only for the platforms it's built for.
    struct FakeNet {
        platform: Platform,
        files: Mutex<HashMap<String, Vec<u8>>>,
        asked: Mutex<Vec<String>>,
    }

    impl FakeNet {
        fn new(platform: Platform, apps: &[(App, &[u8])]) -> FakeNet {
            let mut files = HashMap::new();
            for (app, exe) in apps {
                let (archive, ext) = match platform.os {
                    Os::Windows => (zip_for(app, exe), "zip"),
                    Os::Linux => (tar_for(app, platform, exe), "tar.gz"),
                };
                let base = format!(
                    "https://github.com/rsvr-apps/{}/releases/download/{TAG}/{}-{TAG}-{}.{ext}",
                    app.name,
                    app.name,
                    platform.tag()
                );
                files.insert(
                    format!("{base}.sha256"),
                    format!("{}  x.{ext}\n", hex(sha256(&archive).unwrap())).into_bytes(),
                );
                files.insert(base, archive);
            }
            FakeNet {
                platform,
                files: Mutex::new(files),
                asked: Mutex::new(Vec::new()),
            }
        }
    }

    impl Net for FakeNet {
        fn api(&self, path: &str, _max: usize) -> Result<Vec<u8>> {
            self.asked.lock().unwrap().push(path.to_string());
            let name = path.split('/').nth(3).unwrap().to_string();
            let tag = self.platform.tag();
            let ext = match self.platform.os {
                Os::Windows => "zip",
                Os::Linux => "tar.gz",
            };
            let base = format!("https://github.com/rsvr-apps/{name}/releases/download/{TAG}/{name}-{TAG}-{tag}.{ext}");
            // Only what was put on the fake server is a release asset.
            let has = self.files.lock().unwrap().contains_key(&base);
            let assets = if has {
                format!(
                    r#"{{"name":"{name}-{TAG}-{tag}.{ext}","browser_download_url":"{base}"}},
                          {{"name":"{name}-{TAG}-{tag}.{ext}.sha256","browser_download_url":"{base}.sha256"}}"#
                )
            } else {
                String::new()
            };
            Ok(format!(
                r#"[{{"tag_name":"{TAG}","prerelease":true,"draft":false,"body":"n",
                 "html_url":"https://github.com/rsvr-apps/{name}/releases/tag/{TAG}",
                 "assets":[{assets}]}}]"#
            )
            .into_bytes())
        }

        fn download(
            &self,
            url: &str,
            _max: usize,
            progress: &mut dyn FnMut(u64, Option<u64>),
        ) -> Result<Vec<u8>> {
            self.asked.lock().unwrap().push(url.to_string());
            let b = self
                .files
                .lock()
                .unwrap()
                .get(url)
                .cloned()
                .context("404")?;
            progress(b.len() as u64 / 2, Some(b.len() as u64));
            Ok(b)
        }
    }

    #[derive(Default)]
    struct FakeSys {
        names: Mutex<Vec<String>>,
        shortcuts: Mutex<Vec<PathBuf>>,
        entries: Mutex<HashMap<String, UninstallEntry>>,
        versions: Mutex<HashMap<String, String>>,
    }

    impl System for FakeSys {
        fn processes(&self) -> Procs {
            Procs {
                names: self.names.lock().unwrap().clone(),
                app_paths: vec![],
            }
        }
        fn create_shortcut(
            &self,
            _app: &App,
            lnk: &Path,
            _t: &Path,
            _icon: Option<&Path>,
        ) -> Result<()> {
            std::fs::create_dir_all(lnk.parent().unwrap())?;
            std::fs::write(lnk, b"lnk")?;
            self.shortcuts.lock().unwrap().push(lnk.to_path_buf());
            Ok(())
        }
        fn write_uninstall(&self, app: &App, e: &UninstallEntry) -> Result<()> {
            self.entries
                .lock()
                .unwrap()
                .insert(app.name.into(), e.clone());
            Ok(())
        }
        fn remove_uninstall(&self, app: &App) -> Result<()> {
            self.entries.lock().unwrap().remove(app.name);
            Ok(())
        }
        fn recorded_version(&self, app: &App) -> Option<String> {
            self.entries
                .lock()
                .unwrap()
                .get(app.name)
                .map(|e| e.display_version.clone())
        }
        fn exe_version_text(&self, exe: &Path, _a: &Path) -> Option<String> {
            let name = exe.parent()?.file_name()?.to_str()?.to_string();
            self.versions.lock().unwrap().get(&name).cloned()
        }
    }

    struct Rig {
        _tmp: tempfile::TempDir,
        env: Env,
        net: FakeNet,
        sys: FakeSys,
    }

    impl Rig {
        fn new() -> Rig {
            Rig::on(Platform::WINDOWS_X64)
        }

        /// A rig for `platform`: the apps that are built for it are on the
        /// fake server.
        fn on(platform: Platform) -> Rig {
            let tmp = tempfile::tempdir().unwrap();
            let r = tmp.path();
            let setup = r.join("setup-source.exe");
            std::fs::write(&setup, b"MZsetup").unwrap();
            let env = Env {
                paths: match platform.os {
                    Os::Windows => Paths {
                        platform,
                        programs_root: r.join("Local/Programs/rsvr-apps"),
                        appdata: r.join("Roaming"),
                        shortcut_dir: r.join("StartMenu/rsvr-apps"),
                        steam_config: Some(r.join("Steam/config")),
                    },
                    Os::Linux => Paths::sandbox(r, platform),
                },
                sandbox: false,
                setup_source: Some(setup),
            };
            let on_server: Vec<(App, &[u8])> = [
                (OVERLAY, &b"MZ-overlay"[..]),
                (PLAYSPACE, b"MZ-playspace"),
                (FACE_TRACKING, b"MZ-face"),
            ]
            .into_iter()
            .filter(|(app, _)| app.supported_on(platform))
            .collect();
            let net = FakeNet::new(platform, &on_server);
            Rig {
                _tmp: tmp,
                env,
                net,
                sys: FakeSys::default(),
            }
        }

        fn ctx(&self) -> Ctx<'_> {
            Ctx {
                env: &self.env,
                sys: &self.sys,
                net: &self.net,
            }
        }

        fn install(&self, app: &App) -> Result<Installed> {
            let ctx = self.ctx();
            let rel =
                fetch_latest(ctx.net, app, true, self.env.paths.platform)?.context("no release")?;
            install_app(&ctx, app, &rel, &mut |_, _| {})
        }
    }

    #[test]
    fn installs_all_three_end_to_end() {
        let rig = Rig::new();
        let ctx = rig.ctx();
        let before = scan(&ctx);
        assert!(before
            .apps
            .iter()
            .all(|f| !f.installed && f.version.is_none()));
        assert!(before
            .apps
            .iter()
            .all(|f| f.steamvr == SteamVrState::NotRegistered));

        for app in rsvr_core::ALL {
            let r = rig.install(&app).unwrap();
            assert_eq!(r.tag, TAG);
            assert!(matches!(r.steamvr, SteamVrOutcome::Registered(_)));
            let p = &rig.env.paths;
            assert_eq!(std::fs::read(p.app_exe(&app)).unwrap()[..2], *b"MZ");
            assert!(
                p.app_dir(&app).join("LICENSE-MIT").is_file(),
                "licences kept"
            );
            assert!(p.shortcut(&app).is_file());
            let e = rig
                .sys
                .entries
                .lock()
                .unwrap()
                .get(app.name)
                .cloned()
                .unwrap();
            assert_eq!(e.display_version, "0.3.0-beta.1");
            assert_eq!(e.install_location, p.app_dir(&app));
            assert_eq!(
                e.uninstall_string,
                format!("\"{}\" --uninstall {}", p.setup_exe().display(), app.name)
            );
            assert_eq!(e.url, format!("https://github.com/rsvr-apps/{}", app.name));
        }
        // The setup exe sits next to the apps for Uninstall.
        assert_eq!(
            std::fs::read(rig.env.paths.setup_exe()).unwrap(),
            b"MZsetup"
        );

        // Registered with SteamVR, all three, in one appconfig.
        let cfg = rig.env.paths.steam_config.clone().unwrap();
        let t = std::fs::read_to_string(cfg.join("appconfig.json")).unwrap();
        for app in rsvr_core::ALL {
            assert!(steamvr::has_manifest_path(
                Os::Windows,
                &t,
                &rig.env.paths.manifest(&app)
            ));
            assert!(steamvr::vrappconfig_path(&cfg, &app).is_file());
        }
        let after = scan(&ctx);
        assert!(after
            .apps
            .iter()
            .all(|f| f.installed && f.steamvr == SteamVrState::Registered));
        // Version: from the apps' Apps & features entry here (the fake
        // exe prints nothing), from the exe itself when it answers.
        assert_eq!(after.apps[0].version, Version::parse(TAG));
        rig.sys
            .versions
            .lock()
            .unwrap()
            .insert("RSOverlay".into(), "RSOverlay 0.9.0 (abc)".into());
        assert_eq!(scan(&ctx).apps[0].version, Version::parse("0.9.0"));
    }

    #[test]
    fn only_rsvr_apps_urls_ever_reach_the_network() {
        let rig = Rig::new();
        let ctx = rig.ctx();
        let mut rel = fetch_latest(ctx.net, &OVERLAY, true, Platform::WINDOWS_X64)
            .unwrap()
            .unwrap();
        rel.package = Package::Zip {
            url: "https://github.com/evil/RSOverlay/releases/download/v1/a.zip".into(),
            sha_url: "https://github.com/evil/RSOverlay/releases/download/v1/a.zip.sha256".into(),
        };
        let e = install_app(&ctx, &OVERLAY, &rel, &mut |_, _| {}).unwrap_err();
        assert!(format!("{e:#}").contains("refusing"));
        assert!(rig
            .net
            .asked
            .lock()
            .unwrap()
            .iter()
            .all(|u| !u.contains("evil")));
        // And one app's release can't be installed as another app.
        let other = fetch_latest(ctx.net, &PLAYSPACE, true, Platform::WINDOWS_X64)
            .unwrap()
            .unwrap();
        assert!(install_app(&ctx, &OVERLAY, &other, &mut |_, _| {}).is_err());
        assert!(!rig.env.paths.app_dir(&OVERLAY).exists());
    }

    #[test]
    fn a_damaged_download_installs_nothing() {
        let rig = Rig::new();
        {
            let mut f = rig.net.files.lock().unwrap();
            let k = f
                .keys()
                .find(|k| k.contains("RSPlayspace") && k.ends_with(".zip"))
                .unwrap()
                .clone();
            f.get_mut(&k).unwrap()[40] ^= 0xFF;
        }
        let e = rig.install(&PLAYSPACE).unwrap_err();
        assert!(format!("{e:#}").contains("damaged"), "{e:#}");
        assert!(!rig.env.paths.app_dir(&PLAYSPACE).exists());
        assert!(!rig.env.paths.manifest(&PLAYSPACE).exists());
        assert!(!rig.env.paths.steam_config.clone().unwrap().exists());
        assert!(rig.sys.entries.lock().unwrap().is_empty());
    }

    #[test]
    fn steamvr_running_leaves_its_files_and_register_finishes_it_later() {
        let rig = Rig::new();
        rig.sys.names.lock().unwrap().push("vrserver.exe".into());
        let r = rig.install(&FACE_TRACKING).unwrap();
        assert_eq!(r.steamvr, SteamVrOutcome::SteamVrRunning);
        let cfg = rig.env.paths.steam_config.clone().unwrap();
        assert!(!cfg.exists());
        assert!(scan(&rig.ctx()).steamvr_running);
        assert_eq!(
            scan(&rig.ctx()).apps[2].steamvr,
            SteamVrState::NotRegistered
        );
        // SteamVR closes; Register does it.
        rig.sys.names.lock().unwrap().clear();
        let o = register_app(&rig.ctx(), &FACE_TRACKING).unwrap();
        assert!(matches!(o, SteamVrOutcome::Registered(_)));
        assert_eq!(scan(&rig.ctx()).apps[2].steamvr, SteamVrState::Registered);
    }

    #[test]
    fn remove_takes_everything_it_made_and_waits_for_steamvr() {
        let rig = Rig::new();
        rig.install(&OVERLAY).unwrap();
        rig.install(&PLAYSPACE).unwrap();
        let p = &rig.env.paths;
        std::fs::write(OVERLAY.settings_dir(&p.appdata).join("config.toml"), "x").unwrap();

        rig.sys.names.lock().unwrap().push("VRSERVER.EXE".into());
        let e = remove_app(&rig.ctx(), &OVERLAY, false).unwrap_err();
        assert!(format!("{e}").contains("close SteamVR"));
        assert!(p.app_exe(&OVERLAY).is_file(), "nothing removed");
        rig.sys.names.lock().unwrap().clear();

        remove_app(&rig.ctx(), &OVERLAY, false).unwrap();
        assert!(!p.app_dir(&OVERLAY).exists());
        assert!(!p.shortcut(&OVERLAY).exists());
        assert!(!rig.sys.entries.lock().unwrap().contains_key("RSOverlay"));
        assert!(OVERLAY
            .settings_dir(&p.appdata)
            .join("config.toml")
            .is_file());
        assert!(p.app_exe(&PLAYSPACE).is_file());
        assert_eq!(scan(&rig.ctx()).apps[1].steamvr, SteamVrState::Registered);

        remove_app(&rig.ctx(), &PLAYSPACE, true).unwrap();
        assert!(!p.shortcut_dir.exists(), "empty Start menu folder removed");
        assert!(!PLAYSPACE.settings_dir(&p.appdata).exists());
    }

    #[test]
    fn a_copy_elsewhere_is_noticed_and_not_touched() {
        let rig = Rig::new();
        let p = &rig.env.paths;
        let elsewhere = rig._tmp.path().join("Downloads").join("rsplayspace.exe");
        std::fs::create_dir_all(elsewhere.parent().unwrap()).unwrap();
        std::fs::write(&elsewhere, b"MZ").unwrap();
        let dir = PLAYSPACE.steamvr_dir(&p.appdata);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            p.manifest(&PLAYSPACE),
            steamvr::manifest_json(&PLAYSPACE, Platform::WINDOWS_X64, &elsewhere, &dir, false),
        )
        .unwrap();
        let s = scan(&rig.ctx());
        assert!(!s.apps[1].installed);
        assert_eq!(s.apps[1].existing.len(), 1);
        assert_eq!(s.apps[1].existing[0].exe, elsewhere);
        assert!(s.apps[0].existing.is_empty());
        assert_eq!(std::fs::read(&elsewhere).unwrap(), b"MZ");
    }

    #[cfg(windows)]
    #[test]
    fn a_running_app_is_not_replaced_or_removed() {
        use std::os::windows::fs::OpenOptionsExt;
        let rig = Rig::new();
        rig.install(&OVERLAY).unwrap();
        let exe = rig.env.paths.app_exe(&OVERLAY);
        let _held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&exe)
            .unwrap();
        let e = rig.install(&OVERLAY).unwrap_err();
        assert!(e.downcast_ref::<install::InUse>().is_some());
        let e = remove_app(&rig.ctx(), &OVERLAY, true).unwrap_err();
        assert!(e.downcast_ref::<install::InUse>().is_some());
        assert!(rig.sys.entries.lock().unwrap().contains_key("RSOverlay"));
    }

    // ── Linux (run here on any OS: the platform is a value) ────────────

    #[test]
    fn the_frame_gets_overlay_and_playspace_and_never_asks_for_facetracking() {
        let rig = Rig::on(Platform::LINUX_ARM64);
        let ctx = rig.ctx();
        let p = Platform::LINUX_ARM64;
        // RSFaceTracking (not on the Frame): not offered, and GitHub isn't
        // even asked.
        assert!(fetch_latest(ctx.net, &FACE_TRACKING, true, p)
            .unwrap()
            .is_none());
        assert!(rig.net.asked.lock().unwrap().is_empty());
        for app in [OVERLAY, PLAYSPACE] {
            let rel = fetch_latest(ctx.net, &app, true, p).unwrap().unwrap();
            assert!(
                matches!(&rel.package, Package::Tar { url, .. } if url.ends_with("-linux-arm64.tar.gz"))
            );
        }
        // And installing an app that isn't built for it is refused.
        let other = fetch_latest(&rig.net, &PLAYSPACE, true, p)
            .unwrap()
            .unwrap();
        let e = install_app(&ctx, &FACE_TRACKING, &other, &mut |_, _| {}).unwrap_err();
        assert!(format!("{e:#}").contains("isn't available"), "{e:#}");
        assert!(!rig.env.paths.app_dir(&FACE_TRACKING).exists());
    }

    #[test]
    fn a_linux_pc_gets_all_three() {
        let rig = Rig::on(Platform::LINUX_X64);
        let ctx = rig.ctx();
        let p = Platform::LINUX_X64;
        for app in [OVERLAY, PLAYSPACE, FACE_TRACKING] {
            let rel = fetch_latest(ctx.net, &app, true, p).unwrap().unwrap();
            assert!(
                matches!(&rel.package, Package::Tar { url, .. } if url.ends_with("-linux-x64.tar.gz"))
            );
        }
    }

    #[test]
    fn linux_install_and_remove_end_to_end() {
        let rig = Rig::on(Platform::LINUX_ARM64);
        let p = &rig.env.paths;
        // The applications folder is shared with other programs.
        std::fs::create_dir_all(&p.shortcut_dir).unwrap();
        std::fs::write(p.shortcut_dir.join("other.desktop"), "x").unwrap();

        let r = rig.install(&PLAYSPACE).unwrap();
        assert_eq!(r.tag, TAG);
        assert!(matches!(r.steamvr, SteamVrOutcome::Registered(_)));
        assert_eq!(
            std::fs::read(p.app_exe(&PLAYSPACE)).unwrap(),
            b"MZ-playspace"
        );
        assert!(p.app_exe(&PLAYSPACE).ends_with("RSPlayspace/rsplayspace"));
        assert!(p.app_dir(&PLAYSPACE).join("LICENSE-MIT").is_file());
        assert!(
            p.app_dir(&PLAYSPACE).join("icon.png").is_file(),
            "for the entry"
        );
        assert!(p.shortcut(&PLAYSPACE).is_file());
        // The manifest has the Frame's key and the app is listed.
        let m = std::fs::read_to_string(p.manifest(&PLAYSPACE)).unwrap();
        assert!(m.contains("binary_path_linux_arm"));
        assert!(!m.contains("binary_path_windows"));
        let cfg = p.steam_config.clone().unwrap();
        assert!(steamvr::vrappconfig_path(&cfg, &PLAYSPACE).is_file());
        let s = scan(&rig.ctx());
        assert!(s.apps[1].installed && s.apps[1].steamvr == SteamVrState::Registered);
        // The version comes from what was recorded (the fake exe says nothing).
        assert_eq!(s.apps[1].version, Version::parse(TAG));
        // The setup program is kept next to the apps.
        assert!(p.setup_exe().ends_with("rsvr-apps/rsvr-setup"));
        assert!(p.setup_exe().is_file());

        // SteamVR running: removal waits (its comm is `vrserver`).
        rig.sys.names.lock().unwrap().push("vrserver".into());
        assert!(scan(&rig.ctx()).steamvr_running);
        assert!(remove_app(&rig.ctx(), &PLAYSPACE, false).is_err());
        assert!(p.app_exe(&PLAYSPACE).is_file());
        rig.sys.names.lock().unwrap().clear();

        std::fs::write(
            PLAYSPACE.settings_dir(&p.appdata).join("settings.toml"),
            "x",
        )
        .unwrap();
        remove_app(&rig.ctx(), &PLAYSPACE, false).unwrap();
        assert!(!p.app_dir(&PLAYSPACE).exists());
        assert!(!p.shortcut(&PLAYSPACE).exists());
        assert!(!steamvr::vrappconfig_path(&cfg, &PLAYSPACE).exists());
        assert!(!SteamVrConfig {
            dir: cfg,
            os: Os::Linux
        }
        .is_registered(&p.manifest(&PLAYSPACE)));
        assert!(
            PLAYSPACE
                .settings_dir(&p.appdata)
                .join("settings.toml")
                .is_file(),
            "settings stay"
        );
        // Other programs' desktop entries and the folder itself stay.
        assert!(p.shortcut_dir.join("other.desktop").is_file());
        remove_app(&rig.ctx(), &PLAYSPACE, true).unwrap();
        assert!(!PLAYSPACE.settings_dir(&p.appdata).exists());
        assert!(p.shortcut_dir.is_dir());
    }

    #[test]
    fn linux_finds_a_running_copy_by_its_program_path() {
        let rig = Rig::on(Platform::LINUX_X64);
        let p = &rig.env.paths;
        let elsewhere = rig._tmp.path().join("Downloads/rsplayspace");
        std::fs::create_dir_all(elsewhere.parent().unwrap()).unwrap();
        std::fs::write(&elsewhere, b"ELF").unwrap();
        let dir = PLAYSPACE.steamvr_dir(&p.appdata);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            p.manifest(&PLAYSPACE),
            steamvr::manifest_json(&PLAYSPACE, Platform::LINUX_X64, &elsewhere, &dir, false),
        )
        .unwrap();
        let s = scan(&rig.ctx());
        assert!(!s.apps[1].installed);
        assert_eq!(s.apps[1].existing.len(), 1);
        assert_eq!(s.apps[1].existing[0].exe, elsewhere);
    }
}
