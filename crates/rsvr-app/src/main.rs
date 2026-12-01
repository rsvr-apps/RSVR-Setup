//! RSVR Setup: installs, updates and removes RSOverlay, RSPlayspace and
//! RSFaceTracking for the current user, and registers them with SteamVR.
//! On Windows, and on Linux (desktop PCs and the Steam Frame), where only
//! the apps that are built for the system are offered.
//!
//! - no arguments: the window.
//! - `--uninstall <App> [--remove-settings] [--quiet]`: what Apps &
//!   features runs; asks in a small window, or just does it with `--quiet`.
//! - `--install <App,App|all> [--stable]`: install without a window (test
//!   builds included unless `--stable`).
//! - `--sandbox <dir>`: do everything inside `<dir>` (installs, Start menu /
//!   desktop entries, a fake Steam, a separate registry key) and never look
//!   at SteamVR's real state. For trying things out; the tests use it.
//! - `--screenshot <dir>`: render the window headlessly into PNGs.
//! - `--version`.

#![windows_subsystem = "windows"]

mod desktop;
mod gpu;
#[cfg(not(windows))]
mod linux;
mod model;
mod net;
mod ops;
mod screenshot;
mod sys;
mod theme;
mod ui;
mod update;
#[cfg(windows)]
mod win;

// The system side: `win.rs` or `linux.rs`.
#[cfg(not(windows))]
use linux as platform;
#[cfg(windows)]
use win as platform;

use anyhow::{bail, Context, Result};
use ops::{Ctx, Env};
use platform::RealSystem;
use rsvr_core::apps::{App, Platform};
use rsvr_core::install::Paths;
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Default)]
struct Args {
    sandbox: Option<PathBuf>,
    screenshot: Option<PathBuf>,
    uninstall: Option<String>,
    install: Option<String>,
    remove_settings: bool,
    quiet: bool,
    stable: bool,
    version: bool,
    help: bool,
}

fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Args> {
    let mut a = Args::default();
    let mut it = args.into_iter();
    while let Some(arg) = it.next() {
        let mut value = |what: &str| it.next().with_context(|| format!("{arg} needs {what}"));
        match arg.as_str() {
            "--sandbox" => a.sandbox = Some(value("a folder")?.into()),
            "--screenshot" => a.screenshot = Some(value("a folder")?.into()),
            "--uninstall" => a.uninstall = Some(value("an app name")?),
            "--install" => a.install = Some(value("app names")?),
            "--remove-settings" => a.remove_settings = true,
            "--quiet" => a.quiet = true,
            "--stable" => a.stable = true,
            "--version" => a.version = true,
            "--help" | "-h" => a.help = true,
            // `--after-update <pid>` from a restart: nothing to wait for here.
            "--after-update" => {
                let _ = it.next();
            }
            other => bail!("unknown argument {other} (try --help)"),
        }
    }
    Ok(a)
}

const HELP: &str = "RSVR Setup: installs RSOverlay, RSPlayspace and RSFaceTracking.

  rsvr-setup                          open the window
  rsvr-setup --install all [--stable] install without a window (or RSOverlay,RSPlayspace);
                                      all = every app built for this system
  rsvr-setup --uninstall <App> [--remove-settings] [--quiet]
  rsvr-setup --sandbox <folder> ...   do it all inside <folder>, touching nothing else
  rsvr-setup --screenshot <folder>    render the window to PNGs
  rsvr-setup --version
";

fn attach_console() {
    platform::attach_console();
}

fn build_env(sandbox: Option<&PathBuf>) -> Result<(Env, RealSystem)> {
    let setup_source = update::exe_path().ok();
    let (paths, sandboxed) = match sandbox {
        Some(root) => (
            Paths::sandbox(&std::path::absolute(root)?, Platform::current()),
            true,
        ),
        None => (platform::real_paths()?, false),
    };
    let sys = platform::system(sandboxed, &paths);
    Ok((
        Env {
            paths,
            sandbox: sandboxed,
            setup_source,
        },
        sys,
    ))
}

/// Log to `%APPDATA%\RSVR-Setup\rsvr-setup.log` (`~/.config/RSVR-Setup/`
/// on Linux), fresh each run.
fn init_logging(env: &Env) {
    let dir = env.paths.appdata.join("RSVR-Setup");
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(f) = std::fs::File::create(dir.join("rsvr-setup.log")) {
        let _ = tracing_subscriber::fmt()
            .with_env_filter(
                tracing_subscriber::EnvFilter::try_from_default_env()
                    .unwrap_or_else(|_| "info".into()),
            )
            .with_ansi(false)
            .with_writer(std::sync::Mutex::new(f))
            .try_init();
    }
}

/// The apps named (`all`: every one built for `platform`). Naming one
/// that isn't built for it is an error that says why.
fn pick_apps(names: &str, platform: Platform) -> Result<Vec<App>> {
    if names.eq_ignore_ascii_case("all") {
        return Ok(rsvr_core::ALL
            .into_iter()
            .filter(|a| a.supported_on(platform))
            .collect());
    }
    names
        .split(',')
        .map(|n| {
            let app = App::by_name(n).with_context(|| format!("no app called {n:?}"))?;
            match app.unavailable_note(platform) {
                Some(note) => bail!("{} isn't available for this system: {note}", app.name),
                None => Ok(app),
            }
        })
        .collect()
}

/// A window needs a display; over SSH on a Steam Frame there's none.
fn require_display() -> Result<()> {
    if platform::has_display() {
        return Ok(());
    }
    bail!(
        "no display to open a window on (is this an SSH session?). The command line works \
         without one: rsvr-setup --install all, rsvr-setup --uninstall <App> --quiet (try --help)"
    )
}

fn run() -> Result<()> {
    let args = parse_args(std::env::args().skip(1))?;
    let cli = args.help
        || args.version
        || args.quiet
        || args.install.is_some()
        || args.screenshot.is_some();
    if cli {
        attach_console();
    }
    if args.help {
        print!("{HELP}");
        return Ok(());
    }
    if args.version {
        println!("{}", update::version_line());
        return Ok(());
    }
    if let Some(dir) = &args.screenshot {
        return screenshot::run(dir);
    }
    update::cleanup();
    let (env, sys) = build_env(args.sandbox.as_ref())?;
    init_logging(&env);
    tracing::info!("{} starting", update::version_line());
    let sys: Arc<RealSystem> = Arc::new(sys);
    // One RSVR Setup changes things at a time (a sandbox run is its own).
    let _single = if args.sandbox.is_none() {
        Some(
            platform::single_instance(&env.paths)
                .context("RSVR Setup is already running; close it first")?,
        )
    } else {
        None
    };

    if let Some(names) = &args.install {
        let ctx = Ctx {
            env: &env,
            sys: sys.as_ref(),
            net: &net::Http,
        };
        for app in pick_apps(names, env.paths.platform)? {
            let rel = ops::fetch_latest(ctx.net, &app, !args.stable, env.paths.platform)?
                .with_context(|| format!("no download for {} on this system", app.name))?;
            let r = ops::install_app(&ctx, &app, &rel, &mut |t, f| match f {
                Some(f) => println!("{}: {t} {:.0}%", app.name, f * 100.0),
                None => println!("{}: {t}", app.name),
            })?;
            let (text, _) = model::steamvr_text(&r.steamvr);
            println!("{} {} installed{text}", app.name, r.tag);
        }
        return Ok(());
    }

    if let Some(name) = &args.uninstall {
        let app = App::by_name(name).with_context(|| format!("no app called {name:?}"))?;
        if args.quiet {
            let ctx = Ctx {
                env: &env,
                sys: sys.as_ref(),
                net: &net::Http,
            };
            ops::remove_app(&ctx, &app, args.remove_settings)?;
            println!("{} removed", app.name);
            return Ok(());
        }
        require_display()?;
        let model = model::Model::new(env, sys, Arc::new(net::Http));
        return desktop::run(model, ui::Mode::Uninstall(app));
    }

    require_display()?;
    let model = model::Model::new(env, sys, Arc::new(net::Http));
    desktop::run(model, ui::Mode::Main)
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            attach_console();
            eprintln!("rsvr-setup: {e:#}");
            tracing::error!("{e:#}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Result<Args> {
        parse_args(a.iter().map(|s| s.to_string()))
    }

    #[test]
    fn arguments_parse() {
        let a = args(&["--uninstall", "RSOverlay", "--remove-settings", "--quiet"]).unwrap();
        assert_eq!(a.uninstall.as_deref(), Some("RSOverlay"));
        assert!(a.remove_settings && a.quiet);
        let a = args(&["--sandbox", "x", "--install", "all", "--stable"]).unwrap();
        assert!(a.sandbox.is_some() && a.stable);
        assert!(args(&["--bogus"]).is_err());
        assert!(args(&["--sandbox"]).is_err());
        assert!(args(&["--after-update", "123"]).is_ok());
    }

    #[test]
    fn apps_are_picked_by_name() {
        let win = Platform::WINDOWS_X64;
        assert_eq!(pick_apps("all", win).unwrap().len(), 3);
        assert_eq!(pick_apps("rsoverlay,RSPlayspace", win).unwrap().len(), 2);
        assert!(pick_apps("nope", win).is_err());
    }

    #[test]
    fn all_means_the_apps_built_for_the_system() {
        let names = |p| -> Vec<&'static str> {
            pick_apps("all", p)
                .unwrap()
                .iter()
                .map(|a| a.name)
                .collect()
        };
        assert_eq!(
            names(Platform::LINUX_X64),
            ["RSPlayspace", "RSFaceTracking"]
        );
        // The Steam Frame: no RSOverlay, no RSFaceTracking.
        assert_eq!(names(Platform::LINUX_ARM64), ["RSPlayspace"]);
        // Asking for one by name says why not.
        let e = pick_apps("RSOverlay", Platform::LINUX_X64).unwrap_err();
        assert!(format!("{e}").contains("Windows only for now"), "{e}");
        let e = pick_apps("RSPlayspace,RSFaceTracking", Platform::LINUX_ARM64).unwrap_err();
        assert!(format!("{e}").contains("Steam Frame"), "{e}");
        assert_eq!(
            pick_apps("RSFaceTracking", Platform::LINUX_X64)
                .unwrap()
                .len(),
            1
        );
    }
}
