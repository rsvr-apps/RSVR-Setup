//! What the window shows and the background work behind it: one shared
//! state, one worker thread at a time (look, ask GitHub, install, remove),
//! each reporting into the state and asking the window to redraw.

use crate::net::Net;
use crate::ops::{self, Ctx, Env, Found, SteamVrState};
use crate::sys::System;
use rsvr_core::apps::App;
use rsvr_core::install::SteamVrOutcome;
use rsvr_core::release::Release;
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, PartialEq)]
pub enum Latest {
    Loading,
    Ready(Box<Release>),
    /// GitHub has nothing installable.
    None,
    /// Not built for this system (a note says why); GitHub isn't asked.
    Unavailable(&'static str),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Idle,
    Waiting,
    Working(String, Option<f32>),
    Done(String),
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct Row {
    pub found: Found,
    pub latest: Latest,
    pub status: Status,
}

impl Row {
    pub fn app(&self) -> App {
        self.found.app
    }

    /// A newer version than the installed one is out. An installed app
    /// whose version couldn't be told counts as outdated (a reinstall is
    /// harmless).
    pub fn update_available(&self) -> bool {
        match (&self.latest, &self.found.version) {
            (Latest::Ready(r), Some(v)) => r.version > *v,
            (Latest::Ready(_), None) => self.found.installed,
            _ => false,
        }
    }
}

#[derive(Clone)]
pub struct Shared {
    pub rows: Vec<Row>,
    pub steamvr_running: bool,
    /// A first scan has finished.
    pub scanned: bool,
    /// A worker is running: buttons wait.
    pub busy: bool,
    /// A newer RSVR Setup (shown as a banner).
    pub self_update: Option<Release>,
    pub self_update_status: Status,
    /// A line for the footer (what the last job did).
    pub message: Option<String>,
}

impl Shared {
    pub fn new() -> Shared {
        Shared {
            rows: rsvr_core::ALL
                .iter()
                .map(|app| Row {
                    found: Found {
                        app: *app,
                        installed: false,
                        version: None,
                        existing: Vec::new(),
                        steamvr: SteamVrState::Unknown,
                    },
                    latest: Latest::Loading,
                    status: Status::Idle,
                })
                .collect(),
            steamvr_running: false,
            scanned: false,
            busy: false,
            self_update: None,
            self_update_status: Status::Idle,
            message: None,
        }
    }

    pub fn row_mut(&mut self, app: &App) -> &mut Row {
        self.rows
            .iter_mut()
            .find(|r| r.found.app == *app)
            .expect("every app has a row")
    }
}

impl Default for Shared {
    fn default() -> Self {
        Self::new()
    }
}

/// The state plus what's needed to act on it.
#[derive(Clone)]
pub struct Model {
    pub shared: Arc<Mutex<Shared>>,
    env: Arc<Env>,
    sys: Arc<dyn System + Send>,
    net: Arc<dyn Net + Send>,
    repaint: Arc<Mutex<Option<egui::Context>>>,
}

pub fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Model {
    pub fn new(env: Env, sys: Arc<dyn System + Send>, net: Arc<dyn Net + Send>) -> Model {
        Model {
            shared: Arc::new(Mutex::new(Shared::new())),
            env: Arc::new(env),
            sys,
            net,
            repaint: Arc::new(Mutex::new(None)),
        }
    }

    pub fn set_repaint(&self, ctx: &egui::Context) {
        *lock(&self.repaint) = Some(ctx.clone());
    }

    fn poke(&self) {
        if let Some(c) = lock(&self.repaint).as_ref() {
            c.request_repaint();
        }
    }

    fn ctx(&self) -> Ctx<'_> {
        Ctx {
            env: &self.env,
            sys: self.sys.as_ref(),
            net: self.net.as_ref(),
        }
    }

    /// Run `job` on its own thread, with the window told when it's done.
    fn spawn(&self, name: &str, job: impl FnOnce(&Model) + Send + 'static) {
        let me = self.clone();
        let _ = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                job(&me);
                me.poke();
            });
    }

    /// Look at the PC (installed versions, copies elsewhere, SteamVR) and
    /// ask GitHub for the newest releases.
    pub fn refresh(&self, include_test: bool) {
        {
            let mut s = lock(&self.shared);
            if s.busy {
                return;
            }
            s.busy = true;
            for r in &mut s.rows {
                r.latest = Latest::Loading;
            }
        }
        self.spawn("rsvr-refresh", move |m| {
            m.rescan();
            let platform = m.env.paths.platform;
            for app in rsvr_core::ALL {
                let latest = match ops::fetch_latest(m.net.as_ref(), &app, include_test, platform) {
                    Ok(Some(r)) => Latest::Ready(Box::new(r)),
                    Ok(None) => match app.unavailable_note(platform) {
                        Some(note) => Latest::Unavailable(note),
                        None => Latest::None,
                    },
                    Err(e) => Latest::Failed(format!("{e:#}")),
                };
                lock(&m.shared).row_mut(&app).latest = latest;
                m.poke();
            }
            lock(&m.shared).busy = false;
        });
    }

    /// Re-read what's installed.
    fn rescan(&self) {
        let scan = ops::scan(&self.ctx());
        let mut s = lock(&self.shared);
        s.steamvr_running = scan.steamvr_running;
        s.scanned = true;
        for f in scan.apps {
            let app = f.app;
            s.row_mut(&app).found = f;
        }
        drop(s);
        self.poke();
    }

    /// Install or update `apps` (latest releases already fetched), one
    /// after the other.
    pub fn install(&self, apps: Vec<App>) {
        if !self.begin(&apps) {
            return;
        }
        self.spawn("rsvr-install", move |m| {
            let mut ok = 0;
            let mut notes: Vec<String> = Vec::new();
            for app in &apps {
                let rel = match &lock(&m.shared).row_mut(app).latest {
                    Latest::Ready(r) => Some((**r).clone()),
                    _ => None,
                };
                let result = match rel {
                    None => Err(anyhow::anyhow!("no release to install")),
                    Some(rel) => ops::install_app(&m.ctx(), app, &rel, &mut |text, frac| {
                        lock(&m.shared).row_mut(app).status = Status::Working(text.into(), frac);
                        m.poke();
                    }),
                };
                let status = match result {
                    Ok(i) => {
                        ok += 1;
                        let (text, note) = steamvr_text(&i.steamvr);
                        if let Some(n) = note {
                            notes.push(format!("{}: {n}", app.name));
                        }
                        Status::Done(format!("{} installed{text}", i.tag))
                    }
                    Err(e) => {
                        tracing::warn!("installing {}: {e:#}", app.name);
                        Status::Failed(format!("{e:#}"))
                    }
                };
                lock(&m.shared).row_mut(app).status = status;
                m.poke();
            }
            m.rescan();
            let mut s = lock(&m.shared);
            s.busy = false;
            s.message = Some(match (ok, notes.first()) {
                (0, _) => "Nothing was installed.".to_string(),
                (_, Some(n)) => n.clone(),
                _ => "Done.".to_string(),
            });
        });
    }

    /// Remove `apps`.
    pub fn remove(&self, apps: Vec<App>, remove_settings: bool) {
        if !self.begin(&apps) {
            return;
        }
        self.spawn("rsvr-remove", move |m| {
            for app in &apps {
                let status = match ops::remove_app(&m.ctx(), app, remove_settings) {
                    Ok(_) => Status::Done("Removed".into()),
                    Err(e) => {
                        tracing::warn!("removing {}: {e:#}", app.name);
                        Status::Failed(format!("{e:#}"))
                    }
                };
                lock(&m.shared).row_mut(app).status = status;
                m.poke();
            }
            m.rescan();
            let mut s = lock(&m.shared);
            s.busy = false;
            s.message = None;
        });
    }

    /// List an installed app with SteamVR (SteamVR closed).
    pub fn register(&self, app: App) {
        if !self.begin(&[app]) {
            return;
        }
        self.spawn("rsvr-register", move |m| {
            let status = match ops::register_app(&m.ctx(), &app) {
                Ok(o) => {
                    let (text, note) = steamvr_text(&o);
                    match note {
                        Some(n) => Status::Failed(n),
                        None => Status::Done(format!("Registered with SteamVR{text}")),
                    }
                }
                Err(e) => Status::Failed(format!("{e:#}")),
            };
            lock(&m.shared).row_mut(&app).status = status;
            m.rescan();
            lock(&m.shared).busy = false;
        });
    }

    /// Claim the worker for `apps`: false if one is running already.
    fn begin(&self, apps: &[App]) -> bool {
        let mut s = lock(&self.shared);
        if s.busy {
            return false;
        }
        s.busy = true;
        s.message = None;
        for r in &mut s.rows {
            r.status = if apps.contains(&r.found.app) {
                Status::Waiting
            } else {
                Status::Idle
            };
        }
        true
    }

    /// Replace this program with the newer release and start it.
    pub fn self_update(&self) {
        let Some(rel) = lock(&self.shared).self_update.clone() else {
            return;
        };
        self.spawn("rsvr-self-update", move |m| {
            lock(&m.shared).self_update_status = Status::Working("Updating".into(), None);
            m.poke();
            let result = crate::update::apply(m.net.as_ref(), &rel, &mut |f| {
                lock(&m.shared).self_update_status = Status::Working("Downloading".into(), f);
                m.poke();
            })
            .and_then(|()| crate::update::restart());
            match result {
                // The new copy is running: this one's job is done.
                Ok(()) => std::process::exit(0),
                Err(e) => lock(&m.shared).self_update_status = Status::Failed(format!("{e:#}")),
            }
        });
    }

    /// Ask GitHub about RSVR Setup itself (a banner if there's a newer one).
    pub fn check_self(&self, current: &str, include_test: bool) {
        let current = current.to_string();
        self.spawn("rsvr-self", move |m| {
            if let Some(r) = crate::update::check(m.net.as_ref(), &current, include_test) {
                lock(&m.shared).self_update = Some(r);
            }
        });
    }
}

/// Words about SteamVR for a row, and a note when the user has something
/// to do.
pub fn steamvr_text(o: &SteamVrOutcome) -> (String, Option<String>) {
    match o {
        SteamVrOutcome::Registered(_) => (", added to SteamVR".into(), None),
        SteamVrOutcome::AlreadyRegistered => (String::new(), None),
        SteamVrOutcome::NoSteam => (
            ". SteamVR wasn't found; the app adds itself when started with SteamVR".into(),
            None,
        ),
        SteamVrOutcome::SteamVrRunning => (
            ". SteamVR is running, so its settings weren't touched".into(),
            Some("SteamVR is running: restart it, then press Register with SteamVR".into()),
        ),
        SteamVrOutcome::Failed(e) => (
            ". Couldn't update SteamVR's settings".into(),
            Some(format!("SteamVR's settings weren't changed ({e})")),
        ),
    }
}
