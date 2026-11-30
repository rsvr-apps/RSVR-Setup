//! RSVR Setup: installs, updates and removes RSOverlay, RSPlayspace and
//! RSFaceTracking for the current user, and registers them with SteamVR.
//!
//! - no arguments: the window.
//! - `--uninstall <App> [--remove-settings] [--quiet]`: what Apps &
//!   features runs; asks in a small window, or just does it with `--quiet`.
//! - `--install <App,App|all> [--stable]`: install without a window (test
//!   builds included unless `--stable`).
//! - `--sandbox <dir>`: do everything inside `<dir>` (installs, Start menu,
//!   a fake Steam, a separate registry key) and never look at SteamVR's
//!   real state. For trying things out; the tests use it.
//! - `--screenshot <dir>`: render the window headlessly into PNGs.
//! - `--version`.

#![windows_subsystem = "windows"]

mod desktop;
mod gpu;
mod model;
mod net;
mod ops;
mod screenshot;
mod theme;
mod ui;
mod update;
mod win;

use anyhow::{bail, Context, Result};
use ops::{Ctx, Env};
use rsvr_core::apps::App;
use rsvr_core::install::Paths;
use std::path::PathBuf;
use std::sync::Arc;
use win::{RealSystem, SANDBOX_UNINSTALL_ROOT, UNINSTALL_ROOT};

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
  rsvr-setup --install all [--stable] install without a window (or RSOverlay,RSPlayspace)
  rsvr-setup --uninstall <App> [--remove-settings] [--quiet]
  rsvr-setup --sandbox <folder> ...   do it all inside <folder>, touching nothing else
  rsvr-setup --screenshot <folder>    render the window to PNGs
  rsvr-setup --version
";

/// A command-line run prints to the console it was started from (this is
/// a windowed program otherwise).
fn attach_console() {
    use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
    // SAFETY: a plain call; failing (no parent console) is fine.
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

fn build_env(sandbox: Option<&PathBuf>) -> Result<(Env, RealSystem)> {
    let setup_source = std::env::current_exe().ok();
    Ok(match sandbox {
        Some(root) => {
            let root = std::path::absolute(root)?;
            (
                Env {
                    paths: Paths {
                        programs_root: root.join("Local").join("Programs").join("rsvr-apps"),
                        appdata: root.join("Roaming"),
                        start_menu: root.join("StartMenu").join("rsvr-apps"),
                        steam_config: Some(root.join("Steam").join("config")),
                    },
                    sandbox: true,
                    setup_source,
                },
                RealSystem {
                    registry_root: SANDBOX_UNINSTALL_ROOT,
                },
            )
        }
        None => (
            Env {
                paths: win::real_paths()?,
                sandbox: false,
                setup_source,
            },
            RealSystem {
                registry_root: UNINSTALL_ROOT,
            },
        ),
    })
}

/// Log to `%APPDATA%\RSVR-Setup\rsvr-setup.log` (fresh each run).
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

fn pick_apps(names: &str) -> Result<Vec<App>> {
    if names.eq_ignore_ascii_case("all") {
        return Ok(rsvr_core::ALL.to_vec());
    }
    names
        .split(',')
        .map(|n| App::by_name(n).with_context(|| format!("no app called {n:?}")))
        .collect()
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
    let sys: Arc<win::RealSystem> = Arc::new(sys);

    if let Some(names) = &args.install {
        let ctx = Ctx {
            env: &env,
            sys: sys.as_ref(),
            net: &net::WinHttp,
        };
        for app in pick_apps(names)? {
            let rel = ops::fetch_latest(ctx.net, &app, !args.stable)?
                .with_context(|| format!("no download for {}", app.name))?;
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
                net: &net::WinHttp,
            };
            ops::remove_app(&ctx, &app, args.remove_settings)?;
            println!("{} removed", app.name);
            return Ok(());
        }
        let model = model::Model::new(env, sys, Arc::new(net::WinHttp));
        return desktop::run(model, ui::Mode::Uninstall(app));
    }

    let model = model::Model::new(env, sys, Arc::new(net::WinHttp));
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
        assert_eq!(pick_apps("all").unwrap().len(), 3);
        assert_eq!(pick_apps("rsoverlay,RSPlayspace").unwrap().len(), 2);
        assert!(pick_apps("nope").is_err());
    }
}
