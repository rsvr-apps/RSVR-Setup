//! The window: the three apps as cards with a checkbox each, and Install /
//! Update / Remove underneath. Drawn from a snapshot of the shared state;
//! what the user asked for comes back as [`Action`]s.

use crate::model::{Latest, Row, Shared, Status};
use crate::ops::SteamVrState;
use crate::theme::{self, icons, *};
use egui::{Color32, RichText};
use rsvr_core::apps::{App, Os, Platform};

/// What a click asks for; the caller does it.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Install(Vec<App>),
    Remove(Vec<App>, bool),
    Register(App),
    /// Look again (the test-builds switch changed, or "Check again").
    Refresh {
        include_test: bool,
    },
    OpenUrl(String),
    SelfUpdate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Main,
    /// Opened from Apps & features' Uninstall: just this app, asking.
    Uninstall(App),
}

pub struct Page {
    pub mode: Mode,
    /// Ticked cards, in `rsvr_core::ALL` order.
    pub sel: [bool; 3],
    pub include_test: bool,
    pub remove_settings: bool,
    pub confirm_remove: bool,
    /// Initial ticks were set from the first scan.
    seeded: bool,
    /// What RSVR Setup shows for itself in the footer.
    pub version: String,
    textures: Option<[egui::TextureHandle; 3]>,
}

impl Page {
    pub fn new(mode: Mode, version: &str) -> Page {
        let mut p = Page {
            mode,
            sel: [false; 3],
            include_test: true,
            remove_settings: false,
            confirm_remove: false,
            seeded: false,
            version: version.to_string(),
            textures: None,
        };
        if let Mode::Uninstall(app) = mode {
            p.sel[index(&app)] = true;
            p.confirm_remove = true;
            p.seeded = true;
        }
        p
    }
}

impl Page {
    /// Tick exactly these cards (instead of what the first scan suggests).
    pub fn choose(&mut self, sel: [bool; 3]) {
        self.sel = sel;
        self.seeded = true;
    }
}

fn index(app: &App) -> usize {
    rsvr_core::ALL.iter().position(|a| a == app).unwrap_or(0)
}

fn icon_textures(ctx: &egui::Context) -> [egui::TextureHandle; 3] {
    rsvr_core::ALL.map(|app| {
        let img = decode_png(crate::ops::icon_png(&app))
            .unwrap_or_else(|| egui::ColorImage::new([1, 1], Color32::TRANSPARENT));
        ctx.load_texture(app.name, img, egui::TextureOptions::LINEAR)
    })
}

fn decode_png(bytes: &[u8]) -> Option<egui::ColorImage> {
    let mut r = png::Decoder::new(bytes).read_info().ok()?;
    let mut buf = vec![0; r.output_buffer_size()];
    let info = r.next_frame(&mut buf).ok()?;
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    Some(egui::ColorImage::from_rgba_unmultiplied(
        [info.width as usize, info.height as usize],
        &buf[..info.buffer_size()],
    ))
}

fn primary(ui: &mut egui::Ui, text: &str, enabled: bool) -> egui::Response {
    ui.add_enabled(
        enabled,
        egui::Button::new(RichText::new(text).font(medium(SIZE_BODY)).color(BG_ROOT))
            .fill(ACCENT)
            .min_size(egui::vec2(120.0, 36.0)),
    )
}

fn secondary(ui: &mut egui::Ui, text: &str, enabled: bool) -> egui::Response {
    ui.add_enabled(
        enabled,
        egui::Button::new(RichText::new(text).size(SIZE_BODY).color(FG_PRIMARY))
            .min_size(egui::vec2(100.0, 36.0)),
    )
}

fn small_link(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.add(
        egui::Label::new(RichText::new(text).size(SIZE_CAPTION + 1.0).color(ACCENT))
            .sense(egui::Sense::click()),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
}

impl Page {
    /// One frame. `s` is a snapshot of the shared state.
    pub fn frame(&mut self, ctx: &egui::Context, s: &Shared) -> Vec<Action> {
        let mut out = Vec::new();
        if self.textures.is_none() {
            self.textures = Some(icon_textures(ctx));
        }
        self.seed(s);

        egui::TopBottomPanel::bottom("actions")
            .frame(
                egui::Frame::none()
                    .fill(BG_CARD)
                    .stroke(egui::Stroke::new(1.0_f32, STROKE_CARD))
                    .inner_margin(egui::Margin::symmetric(24.0, 14.0)),
            )
            .show(ctx, |ui| self.actions(ui, s, &mut out));

        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(BG_ROOT)
                    .inner_margin(egui::Margin::symmetric(24.0, 16.0)),
            )
            .show(ctx, |ui| {
                self.header(ui, s, &mut out);
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        self.banners(ui, s, &mut out);
                        let shown: Vec<usize> = match self.mode {
                            Mode::Main => (0..s.rows.len()).collect(),
                            Mode::Uninstall(app) => vec![index(&app)],
                        };
                        for i in shown {
                            self.card(ui, i, &s.rows[i], s, &mut out);
                        }
                        // Install advice only belongs on the main screen.
                        if self.mode == Mode::Main {
                            theme::note(
                                ui,
                                "Installs for this user only, no administrator needed. The apps update themselves afterwards.",
                            );
                        }
                    });
            });
        out
    }

    /// First scan: tick what needs doing (not installed and not found
    /// elsewhere, or an update waiting).
    fn seed(&mut self, s: &Shared) {
        if self.seeded || !s.scanned || s.rows.iter().any(|r| r.latest == Latest::Loading) {
            return;
        }
        self.seeded = true;
        for (i, r) in s.rows.iter().enumerate() {
            self.sel[i] = if r.found.installed {
                r.update_available()
            } else {
                r.found.existing.is_empty() && matches!(r.latest, Latest::Ready(_))
            };
        }
    }

    fn header(&mut self, ui: &mut egui::Ui, s: &Shared, out: &mut Vec<Action>) {
        ui.horizontal(|ui| {
            ui.add(icon(icons::BRAND, 36.0, ACCENT));
            ui.add_space(4.0);
            let title = match self.mode {
                Mode::Main => "RSVR Setup".to_string(),
                Mode::Uninstall(app) => format!("Remove {}", app.name),
            };
            ui.label(RichText::new(title).font(medium(26.0)).color(FG_PRIMARY));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.mode == Mode::Main {
                    let r = ui.checkbox(
                        &mut self.include_test,
                        RichText::new("Include test builds")
                            .size(SIZE_BODY)
                            .color(FG_MUTED),
                    );
                    track(ui, "test_builds", r.clone());
                    r.clone().on_hover_text(
                        "The apps are in beta: test builds are the newest versions.",
                    );
                    if r.changed() {
                        out.push(Action::Refresh {
                            include_test: self.include_test,
                        });
                    }
                }
            });
        });
        ui.add_space(4.0);
        let rule = egui::Rect::from_min_size(
            ui.cursor().left_top() + egui::vec2(1.0, 0.0),
            egui::vec2(28.0, 3.0),
        );
        ui.painter().rect_filled(rule, 1.5, ACCENT);
        ui.add_space(GUTTER + 6.0);
        let _ = s;
    }

    fn banners(&mut self, ui: &mut egui::Ui, s: &Shared, out: &mut Vec<Action>) {
        if let Some(r) = &s.self_update {
            banner(ui, icons::UPDATE, ACCENT, |ui| {
                match &s.self_update_status {
                    Status::Working(t, _) => {
                        ui.label(body_muted(&format!("{t}...")));
                    }
                    Status::Failed(e) => {
                        ui.label(
                            RichText::new(format!("Couldn't update RSVR Setup: {e}"))
                                .size(SIZE_BODY)
                                .color(DANGER),
                        );
                    }
                    _ => {
                        ui.label(
                            RichText::new(format!("RSVR Setup {} is available.", r.tag))
                                .size(SIZE_BODY)
                                .color(FG_PRIMARY),
                        );
                        if small_link(ui, "Update now").clicked() {
                            out.push(Action::SelfUpdate);
                        }
                        if small_link(ui, "Release page").clicked() {
                            out.push(Action::OpenUrl(r.url.clone()));
                        }
                    }
                }
            });
        }
        if s.steamvr_running {
            banner(ui, icons::ALERT, ACCENT, |ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new("SteamVR is running, so its own settings aren't touched. Close it and press Register with SteamVR on the app, or just start the app with SteamVR and it adds itself.")
                            .size(SIZE_BODY)
                            .color(FG_MUTED),
                    )
                    .wrap(true),
                );
            });
        }
    }

    fn card(&mut self, ui: &mut egui::Ui, i: usize, row: &Row, s: &Shared, out: &mut Vec<Action>) {
        let app = row.app();
        let f = &row.found;
        let working = matches!(row.status, Status::Working(..) | Status::Waiting);
        egui::Frame::none()
            .fill(BG_CARD)
            .stroke(egui::Stroke::new(1.0_f32, if self.sel[i] && self.mode == Mode::Main { ACCENT } else { STROKE_CARD }))
            .rounding(RADIUS_CARD)
            .inner_margin(egui::Margin::symmetric(PAD_CARD_H, PAD_CARD_V))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    if self.mode == Mode::Main {
                        // Nothing to tick for an app that isn't built for this system.
                        let tickable = !s.busy && !matches!(row.latest, Latest::Unavailable(_));
                        let r = ui.add_enabled(tickable, egui::Checkbox::without_text(&mut self.sel[i]));
                        track(ui, format!("sel_{}", app.name), r);
                        ui.add_space(4.0);
                    }
                    if let Some(t) = &self.textures {
                        ui.add(egui::Image::new(&t[i]).fit_to_exact_size(egui::vec2(56.0, 56.0)).rounding(12.0));
                    }
                    ui.add_space(6.0);
                    ui.vertical(|ui| {
                        ui.label(RichText::new(app.name).font(medium(SIZE_CARD_TITLE + 2.0)).color(FG_PRIMARY));
                        ui.label(body_muted(app.tagline));
                        ui.horizontal_wrapped(|ui| {
                            let installed = match (&f.version, f.installed) {
                                (Some(v), _) => format!("Installed {v}"),
                                (None, true) => "Installed".to_string(),
                                (None, false) => "Not installed".to_string(),
                            };
                            ui.label(caption(&installed));
                            ui.label(RichText::new("·").size(SIZE_CAPTION + 1.0).color(FG_FAINT));
                            match &row.latest {
                                Latest::Loading => ui.label(caption("Checking for the latest version...")),
                                Latest::Ready(r) => ui.label(caption(&format!("Latest {}", r.version))),
                                Latest::None => ui.label(caption("No download available")),
                                Latest::Unavailable(note) => ui.label(caption(note)),
                                Latest::Failed(e) => ui.label(
                                    RichText::new(format!("Couldn't check GitHub: {e}")).size(SIZE_CAPTION + 1.0).color(DANGER),
                                ),
                            };
                        });
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        self.chip(ui, row);
                    });
                });
                // Details under the header line.
                let indent = if self.mode == Mode::Main { 30.0 } else { 0.0 };
                for e in &f.existing {
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.add_space(indent);
                        ui.add(icon(icons::ALERT, 15.0, ACCENT));
                        let text = if f.installed {
                            format!("Another copy is at {}. It's left alone.", e.exe.display())
                        } else if self.sel[i] {
                            format!("Another copy is at {}. SteamVR will start the new one instead; the old files stay where they are.", e.exe.display())
                        } else {
                            format!("Already on this PC at {}. Left alone: tick the box to install here as well.", e.exe.display())
                        };
                        ui.add(egui::Label::new(caption(&text)).wrap(true));
                    });
                }
                if f.installed && self.mode == Mode::Main {
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.add_space(indent);
                        match f.steamvr {
                            SteamVrState::Registered => {
                                ui.add(icon(icons::CHECK, 15.0, FG_MUTED));
                                ui.label(caption("Starts with SteamVR (SteamVR › Settings › Startup)"));
                            }
                            SteamVrState::NotRegistered => {
                                ui.add(icon(icons::ALERT, 15.0, ACCENT));
                                ui.label(caption("Not added to SteamVR yet."));
                                let can = !s.busy && !s.steamvr_running;
                                let r = ui.add_enabled(
                                    can,
                                    egui::Button::new(RichText::new("Register with SteamVR").size(SIZE_CAPTION + 1.0)),
                                );
                                track(ui, format!("register_{}", app.name), r.clone());
                                if s.steamvr_running {
                                    r.on_disabled_hover_text("Close SteamVR first");
                                } else if r.clicked() {
                                    out.push(Action::Register(app));
                                }
                            }
                            SteamVrState::Unknown => {
                                ui.label(caption("SteamVR wasn't found. The app adds itself when SteamVR starts it."));
                            }
                        }
                    });
                }
                match &row.status {
                    Status::Working(text, frac) => {
                        ui.add_space(10.0);
                        ui.label(caption(text));
                        let bar = match frac {
                            Some(f) => egui::ProgressBar::new(*f),
                            None => egui::ProgressBar::new(0.0).animate(true),
                        };
                        ui.add(bar.desired_height(8.0).fill(ACCENT));
                    }
                    Status::Waiting => {
                        ui.add_space(10.0);
                        ui.label(caption("Waiting..."));
                    }
                    Status::Done(t) => {
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            ui.add(icon(icons::CHECK, 15.0, ACCENT));
                            ui.add(egui::Label::new(RichText::new(t).size(SIZE_CAPTION + 1.0).color(ACCENT)).wrap(true));
                        });
                    }
                    Status::Failed(e) => {
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            ui.add(icon(icons::ALERT, 15.0, DANGER));
                            ui.add(egui::Label::new(RichText::new(e).size(SIZE_CAPTION + 1.0).color(DANGER)).wrap(true));
                        });
                    }
                    Status::Idle => {}
                }
                let _ = working;
            });
        ui.add_space(GUTTER);
    }

    fn chip(&self, ui: &mut egui::Ui, row: &Row) {
        // The Remove screen isn't about updates.
        if self.mode != Mode::Main {
            return;
        }
        let f = &row.found;
        let (text, color) = if f.installed && row.update_available() {
            ("Update available", ACCENT)
        } else if f.installed && matches!(row.latest, Latest::Ready(_)) {
            ("Up to date", FG_MUTED)
        } else if f.installed {
            ("Installed", FG_MUTED)
        } else {
            ("", FG_FAINT)
        };
        if !text.is_empty() {
            // Sized to the text (a Frame would stretch to the card's height).
            let galley = ui.painter().layout_no_wrap(
                text.to_string(),
                egui::FontId::proportional(SIZE_CAPTION + 1.0),
                color,
            );
            let pad = egui::vec2(10.0, 5.0);
            let (rect, _) = ui.allocate_exact_size(galley.size() + pad * 2.0, egui::Sense::hover());
            ui.painter()
                .rect_stroke(rect, RADIUS_CONTROL, egui::Stroke::new(1.0_f32, color));
            ui.painter().galley(rect.min + pad, galley, color);
        }
    }

    /// The bottom bar: Install / Update and Remove, and the confirmation
    /// for Remove.
    fn actions(&mut self, ui: &mut egui::Ui, s: &Shared, out: &mut Vec<Action>) {
        let chosen: Vec<&Row> = s
            .rows
            .iter()
            .enumerate()
            .filter(|(i, _)| self.sel[*i])
            .map(|(_, r)| r)
            .collect();
        let installable: Vec<App> = chosen
            .iter()
            .filter(|r| matches!(r.latest, Latest::Ready(_)))
            .map(|r| r.app())
            .collect();
        let removable: Vec<App> = chosen
            .iter()
            .filter(|r| r.found.installed)
            .map(|r| r.app())
            .collect();
        let all_installed = !chosen.is_empty() && chosen.iter().all(|r| r.found.installed);

        if self.confirm_remove {
            let names = removable
                .iter()
                .map(|a| a.name)
                .collect::<Vec<_>>()
                .join(", ");
            ui.horizontal(|ui| {
                ui.add(icon(icons::ALERT, 18.0, ACCENT));
                ui.label(
                    RichText::new(if removable.is_empty() {
                        "Nothing ticked is installed.".to_string()
                    } else {
                        format!("Remove {names}?")
                    })
                    .font(medium(SIZE_BODY))
                    .color(FG_PRIMARY),
                );
            });
            ui.add_space(2.0);
            let (what, settings) = match Platform::current().os {
                Os::Windows => ("Start menu shortcut", "%APPDATA%"),
                Os::Linux => ("desktop entry", "~/.config"),
            };
            ui.label(caption(&format!(
                "The program, its {what} and its SteamVR entry go. It has to be closed first, and SteamVR too if it's listed there.",
            )));
            ui.checkbox(
                &mut self.remove_settings,
                RichText::new(format!("Also remove its settings ({settings})"))
                    .size(SIZE_BODY)
                    .color(FG_MUTED),
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let go = primary(ui, "Remove", !s.busy && !removable.is_empty());
                track(ui, "confirm_remove", go.clone());
                if go.clicked() {
                    out.push(Action::Remove(removable.clone(), self.remove_settings));
                    if self.mode == Mode::Main {
                        self.confirm_remove = false;
                    }
                }
                if self.mode == Mode::Main {
                    let c = secondary(ui, "Cancel", true);
                    track(ui, "cancel_remove", c.clone());
                    if c.clicked() {
                        self.confirm_remove = false;
                    }
                }
            });
            return;
        }

        ui.horizontal(|ui| {
            let label = if installable.is_empty() {
                "Install".to_string()
            } else if all_installed {
                format!("Update ({})", installable.len())
            } else {
                format!("Install ({})", installable.len())
            };
            let go = primary(ui, &label, !s.busy && !installable.is_empty());
            track(ui, "install", go.clone());
            if go.clicked() {
                out.push(Action::Install(installable.clone()));
            }
            let rm = secondary(ui, "Remove...", !s.busy && !removable.is_empty());
            track(ui, "remove", rm.clone());
            if rm.clicked() {
                self.confirm_remove = true;
            }
            ui.add_space(8.0);
            let msg = if s.busy {
                "Working...".to_string()
            } else {
                s.message.clone().unwrap_or_default()
            };
            ui.add(egui::Label::new(caption(&msg)).wrap(true));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(&self.version)
                        .size(SIZE_CAPTION)
                        .color(FG_FAINT),
                );
                if small_link(ui, "Report a problem").clicked() {
                    out.push(Action::OpenUrl(
                        "https://github.com/rsvr-apps/RSVR-Setup/issues".into(),
                    ));
                }
            });
        });
    }
}

fn banner(
    ui: &mut egui::Ui,
    src: egui::ImageSource<'static>,
    color: Color32,
    body: impl FnOnce(&mut egui::Ui),
) {
    egui::Frame::none()
        .fill(BG_CARD)
        .stroke(egui::Stroke::new(1.0_f32, color))
        .rounding(RADIUS_CARD)
        .inner_margin(egui::Margin::symmetric(PAD_CARD_H, 12.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.add(icon(src, 18.0, color));
                ui.add_space(4.0);
                ui.horizontal_wrapped(body);
            });
        });
    ui.add_space(GUTTER);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Latest, Row};
    use crate::ops::Found;
    use rsvr_core::release::{Package, Release};
    use rsvr_core::version::Version;

    pub fn release(app: &App, tag: &str) -> Release {
        let u = format!(
            "https://github.com/rsvr-apps/{}/releases/download/{tag}/x.zip",
            app.name
        );
        Release {
            tag: tag.into(),
            version: Version::parse(tag).unwrap(),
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
        }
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
            latest: Latest::Ready(Box::new(release(&app, latest))),
            status: Status::Idle,
        }
    }

    fn shared() -> Shared {
        let mut s = Shared::new();
        s.scanned = true;
        s.rows = vec![
            row(
                rsvr_core::apps::OVERLAY,
                Some("0.2.0-beta.8"),
                "v0.2.0-beta.10",
            ),
            row(rsvr_core::apps::PLAYSPACE, None, "v0.1.0-beta.4"),
            row(
                rsvr_core::apps::FACE_TRACKING,
                Some("0.1.0-beta.2"),
                "v0.1.0-beta.2",
            ),
        ];
        s
    }

    /// Run frames with pointer clicks at each control's drawn spot, the way
    /// a user would, and collect what the page asked for.
    struct Rig {
        ctx: egui::Context,
        page: Page,
        time: f64,
    }

    impl Rig {
        fn new(page: Page) -> Rig {
            let ctx = egui::Context::default();
            crate::theme::install_style(&ctx);
            Rig {
                ctx,
                page,
                time: 0.0,
            }
        }

        fn run(&mut self, s: &Shared, events: Vec<egui::Event>) -> Vec<Action> {
            self.time += 0.1;
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(780.0, 700.0),
                )),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let mut out = Vec::new();
            let page = &mut self.page;
            let _ = self.ctx.run(raw, |ctx| out = page.frame(ctx, s));
            out
        }

        fn click(&mut self, s: &Shared, name: &str) -> Vec<Action> {
            // Panels settle over a couple of frames.
            for _ in 0..3 {
                let _ = self.run(s, vec![]);
            }
            let r = hit_rect(&self.ctx, name).unwrap_or_else(|| panic!("no control {name}"));
            let pos = r.center();
            let btn = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            let mut out = self.run(s, vec![egui::Event::PointerMoved(pos)]);
            out.extend(self.run(s, vec![btn(true)]));
            out.extend(self.run(s, vec![btn(false)]));
            out.extend(self.run(s, vec![]));
            out
        }
    }

    #[test]
    fn the_first_scan_ticks_what_needs_doing() {
        let s = shared();
        let mut rig = Rig::new(Page::new(Mode::Main, "test"));
        rig.run(&s, vec![]);
        // Update waiting + not installed ticked; the up to date one not.
        assert_eq!(rig.page.sel, [true, true, false]);
    }

    #[test]
    fn install_asks_for_the_ticked_apps_and_remove_confirms_first() {
        let s = shared();
        let mut rig = Rig::new(Page::new(Mode::Main, "test"));
        let a = rig.click(&s, "install");
        assert_eq!(
            a,
            vec![Action::Install(vec![
                rsvr_core::apps::OVERLAY,
                rsvr_core::apps::PLAYSPACE
            ])]
        );

        // Tick RSFaceTracking too, untick RSPlayspace, press Remove...
        rig.click(&s, "sel_RSPlayspace");
        rig.click(&s, "sel_RSFaceTracking");
        assert_eq!(rig.page.sel, [true, false, true]);
        let a = rig.click(&s, "remove");
        assert!(a.is_empty(), "Remove asks first");
        assert!(rig.page.confirm_remove);
        // ...and cancel, then again and confirm, with settings off by default.
        rig.click(&s, "cancel_remove");
        assert!(!rig.page.confirm_remove);
        rig.click(&s, "remove");
        let a = rig.click(&s, "confirm_remove");
        assert_eq!(
            a,
            vec![Action::Remove(
                vec![rsvr_core::apps::OVERLAY, rsvr_core::apps::FACE_TRACKING],
                false
            )]
        );
    }

    #[test]
    fn the_test_builds_switch_asks_to_look_again() {
        let s = shared();
        let mut rig = Rig::new(Page::new(Mode::Main, "test"));
        assert!(
            rig.page.include_test,
            "on by default while the apps are in beta"
        );
        let a = rig.click(&s, "test_builds");
        assert_eq!(
            a,
            vec![Action::Refresh {
                include_test: false
            }]
        );
    }

    #[test]
    fn nothing_starts_while_busy_or_without_a_choice() {
        let mut s = shared();
        s.busy = true;
        let mut rig = Rig::new(Page::new(Mode::Main, "test"));
        assert!(rig.click(&s, "install").is_empty());
        s.busy = false;
        let mut rig = Rig::new(Page::new(Mode::Main, "test"));
        rig.run(&s, vec![]);
        rig.page.sel = [false; 3];
        assert!(rig.click(&s, "install").is_empty());
        assert!(rig.click(&s, "remove").is_empty());
        assert!(!rig.page.confirm_remove);
    }

    #[test]
    fn register_is_offered_only_with_steamvr_closed() {
        let mut s = shared();
        s.rows[2].found.steamvr = SteamVrState::NotRegistered;
        let mut rig = Rig::new(Page::new(Mode::Main, "test"));
        let a = rig.click(&s, "register_RSFaceTracking");
        assert_eq!(a, vec![Action::Register(rsvr_core::apps::FACE_TRACKING)]);
        s.steamvr_running = true;
        let mut rig = Rig::new(Page::new(Mode::Main, "test"));
        assert!(rig.click(&s, "register_RSFaceTracking").is_empty());
    }

    #[test]
    fn an_app_found_elsewhere_stays_unticked() {
        let mut s = shared();
        s.rows[1].found.existing = vec![rsvr_core::existing::Existing {
            exe: r"D:\tools\rsplayspace.exe".into(),
            found: rsvr_core::existing::Found::Manifest,
        }];
        let mut rig = Rig::new(Page::new(Mode::Main, "test"));
        rig.run(&s, vec![]);
        assert_eq!(rig.page.sel, [true, false, false]);
    }

    #[test]
    fn the_uninstall_window_asks_about_one_app() {
        let mut s = shared();
        s.rows[0].found.installed = true;
        let mut rig = Rig::new(Page::new(Mode::Uninstall(rsvr_core::apps::OVERLAY), "test"));
        rig.page.remove_settings = true;
        let a = rig.click(&s, "confirm_remove");
        assert_eq!(
            a,
            vec![Action::Remove(vec![rsvr_core::apps::OVERLAY], true)]
        );
    }
}
