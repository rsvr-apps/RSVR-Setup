//! `rsvr-setup --screenshot <dir>`: the window rendered headlessly with
//! demo values, to look at (and for the README).

use crate::gpu::{Gpu, Panel};
use crate::model::{Latest, Row, Shared, Status};
use crate::ops::{Found, SteamVrState};
use crate::ui::{Mode, Page};
use anyhow::{Context, Result};
use rsvr_core::apps::{App, FACE_TRACKING, OVERLAY, PLAYSPACE};
use rsvr_core::existing::{Existing, Found as How};
use rsvr_core::release::{Package, Release};
use rsvr_core::version::Version;
use std::path::Path;

const SIZE: [u32; 2] = [1170, 1140];
/// The scene with every banner and note is taller.
const TALL: [u32; 2] = [1170, 1500];
const PPP: f32 = 1.5;

fn release(app: &App, tag: &str) -> Latest {
    let u = format!(
        "https://github.com/rsvr-apps/{}/releases/download/{tag}/x.zip",
        app.name
    );
    Latest::Ready(Box::new(Release {
        tag: tag.into(),
        version: Version::parse(tag).expect("demo tag"),
        url: format!(
            "https://github.com/rsvr-apps/{}/releases/tag/{tag}",
            app.name
        ),
        prerelease: true,
        notes: String::new(),
        package: Package::Zip {
            url: u.clone(),
            sha_url: format!("{u}.sha256"),
        },
    }))
}

fn row(app: App, installed: Option<&str>, latest: &str) -> Row {
    Row {
        found: Found {
            app,
            installed: installed.is_some(),
            version: installed.and_then(Version::parse),
            existing: vec![],
            steamvr: SteamVrState::Registered,
        },
        latest: release(&app, latest),
        status: Status::Idle,
    }
}

fn demo() -> Shared {
    let mut s = Shared::new();
    s.scanned = true;
    s.rows = vec![
        row(OVERLAY, Some("0.2.0-beta.15"), "v0.2.0-beta.16"),
        row(PLAYSPACE, Some("0.1.0-beta.9"), "v0.1.0-beta.9"),
        row(FACE_TRACKING, None, "v0.1.0-beta.8"),
    ];
    s
}

fn fresh() -> Shared {
    let mut s = demo();
    s.rows = vec![
        row(OVERLAY, None, "v0.2.0-beta.16"),
        row(PLAYSPACE, None, "v0.1.0-beta.9"),
        row(FACE_TRACKING, None, "v0.1.0-beta.8"),
    ];
    s
}

fn working() -> Shared {
    let mut s = fresh();
    s.busy = true;
    s.rows[0].status = Status::Done("v0.2.0-beta.16 installed, added to SteamVR".into());
    s.rows[1].status = Status::Working("Downloading".into(), Some(0.42));
    s.rows[2].status = Status::Waiting;
    s
}

fn steamvr_running() -> Shared {
    let mut s = demo();
    s.steamvr_running = true;
    s.rows[1].found.steamvr = SteamVrState::NotRegistered;
    s.rows[1].found.installed = true;
    s.rows[2].found.existing = vec![Existing {
        exe: r"D:\Apps\RSFaceTracking\rsfacetracking.exe".into(),
        found: How::Manifest,
    }];
    s.self_update = Some(match release(&OVERLAY, "v0.1.1") {
        Latest::Ready(r) => *r,
        _ => unreachable!(),
    });
    s
}

fn scenes() -> Vec<(&'static str, Shared, Page)> {
    let v = "RSVR Setup 0.1.0";
    // The first scan ticks what needs doing, as a real run would.
    let page = |_: &Shared| Page::new(Mode::Main, v);
    let main = demo();
    let mut confirm = demo();
    confirm.rows[0].found.installed = true;
    let mut confirm_page = Page::new(Mode::Main, v);
    confirm_page.choose([true, true, false]);
    confirm_page.confirm_remove = true;
    let mut uninstall = demo();
    uninstall.rows[0].status = Status::Idle;
    vec![
        ("setup-main", main.clone(), page(&main)),
        ("setup-fresh", fresh(), page(&fresh())),
        ("setup-installing", working(), page(&working())),
        (
            "setup-steamvr-running",
            steamvr_running(),
            page(&steamvr_running()),
        ),
        ("setup-remove", confirm, confirm_page),
        (
            "setup-uninstall",
            uninstall,
            Page::new(Mode::Uninstall(OVERLAY), v),
        ),
    ]
}

/// Render every scene into `dir` as PNGs.
pub fn run(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let gpu = Gpu::new()?;
    for (name, shared, mut page) in scenes() {
        let size = if name == "setup-steamvr-running" {
            TALL
        } else {
            SIZE
        };
        let mut panel = Panel::new(&gpu, size, PPP)?;
        // A few frames: textures and layout settle.
        for _ in 0..4 {
            panel.render(&gpu, egui::RawInput::default(), |ctx| {
                page.frame(ctx, &shared);
            });
        }
        let rgba = panel.read_rgba(&gpu);
        let path = dir.join(format!("{name}.png"));
        let file = std::fs::File::create(&path).with_context(|| path.display().to_string())?;
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), size[0], size[1]);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()?.write_image_data(&rgba)?;
        println!("{}", path.display());
    }
    Ok(())
}
