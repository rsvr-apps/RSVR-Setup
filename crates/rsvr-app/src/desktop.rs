//! The window: winit + egui-winit + wgpu on the main thread. Background
//! work runs on its own threads and wakes the loop when it has news.

use crate::gpu::{Gpu, Painter};
use crate::model::{lock, Model};
use crate::ui::{Action, Mode, Page};
use anyhow::{Context, Result};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tracing::{info, warn};
use winit::dpi::{LogicalPosition, LogicalSize};
use winit::event::{Event, StartCause, WindowEvent};
use winit::event_loop::{ControlFlow, EventLoopBuilder, EventLoopWindowTarget};
use winit::window::{Icon, Window, WindowBuilder};

const ICON: &[u8] = include_bytes!("../assets/icon.png");

/// The window's first size (logical px), cut down to fit small screens.
const WANT: (f64, f64) = (780.0, 760.0);
const MIN: (f64, f64) = (600.0, 520.0);
/// Window frame around the content, and the gap kept to the screen edges.
const CHROME: (f64, f64) = (16.0, 40.0);
const EDGE_GAP: f64 = 16.0;

/// Inner size (at most `want`) and outer position that put the window,
/// title bar included, inside the work area `(x, y, w, h)`, centred.
pub fn fit_in(want: (f64, f64), work: (f64, f64, f64, f64)) -> ((f64, f64), (f64, f64)) {
    let (x, y, w, h) = work;
    let iw = want.0.min(w - CHROME.0 - 2.0 * EDGE_GAP).max(400.0);
    let ih = want.1.min(h - CHROME.1 - 2.0 * EDGE_GAP).max(300.0);
    let px = x + ((w - iw - CHROME.0) / 2.0).max(0.0);
    let py = y + ((h - ih - CHROME.1) / 2.0).max(0.0);
    ((iw, ih), (px, py))
}

/// The primary monitor's work area (screen minus taskbar), logical px.
fn work_area<T>(target: &EventLoopWindowTarget<T>) -> Option<(f64, f64, f64, f64)> {
    let m = target
        .primary_monitor()
        .or_else(|| target.available_monitors().next())?;
    let scale = m.scale_factor();
    // Windows knows the taskbar; elsewhere the monitor minus a margin.
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::RECT;
        use windows::Win32::UI::WindowsAndMessaging::{
            SystemParametersInfoW, SPI_GETWORKAREA, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
        };
        let mut r = RECT::default();
        // SAFETY: SPI_GETWORKAREA writes one RECT into the pointer, which
        // points at a live RECT on our stack.
        let ok = unsafe {
            SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                Some(&mut r as *mut RECT as *mut std::ffi::c_void),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        };
        if ok.is_ok() && r.right > r.left && r.bottom > r.top {
            return Some((
                r.left as f64 / scale,
                r.top as f64 / scale,
                (r.right - r.left) as f64 / scale,
                (r.bottom - r.top) as f64 / scale,
            ));
        }
    }
    let p = m.position().to_logical::<f64>(scale);
    let s = m.size().to_logical::<f64>(scale);
    Some((p.x, p.y, s.width, s.height * 0.94))
}

fn window_icon() -> Option<Icon> {
    let mut r = png::Decoder::new(ICON).read_info().ok()?;
    let mut buf = vec![0; r.output_buffer_size()];
    let info = r.next_frame(&mut buf).ok()?;
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    buf.truncate(info.buffer_size());
    Icon::from_rgba(buf, info.width, info.height).ok()
}

/// A swap-chain format egui can draw into: not sRGB (egui blends in gamma
/// space).
fn pick_format(formats: &[wgpu::TextureFormat]) -> wgpu::TextureFormat {
    formats
        .iter()
        .copied()
        .find(|f| *f == wgpu::TextureFormat::Bgra8Unorm)
        .or_else(|| formats.iter().copied().find(|f| !f.is_srgb()))
        .unwrap_or(formats[0])
}

struct Win {
    window: Arc<Window>,
    gpu: Gpu,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    painter: Painter,
    ctx: egui::Context,
    state: egui_winit::State,
    page: Page,
    occluded: bool,
    next_frame: Option<Instant>,
}

#[derive(Clone, Copy, Debug)]
struct Wake;

impl Win {
    fn open<T>(
        elwt: &EventLoopWindowTarget<T>,
        mode: Mode,
        model: &Model,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Result<Win> {
        let title = match mode {
            Mode::Main => "RSVR Setup".to_string(),
            Mode::Uninstall(a) => format!("Remove {}", a.name),
        };
        let mut builder = WindowBuilder::new()
            .with_title(title)
            .with_window_icon(window_icon())
            .with_min_inner_size(LogicalSize::new(MIN.0, MIN.1));
        // Windows: the window icon is only the small one (title bar); the
        // taskbar wants the big one, else it showed a blank app icon
        // (owner). The exe has no icon resource to fall back on.
        #[cfg(windows)]
        {
            use winit::platform::windows::WindowBuilderExtWindows;
            builder = builder.with_taskbar_icon(window_icon());
        }
        match work_area(elwt) {
            Some(work) => {
                let ((w, h), (x, y)) = fit_in(WANT, work);
                builder = builder
                    .with_inner_size(LogicalSize::new(w, h))
                    .with_position(LogicalPosition::new(x, y));
            }
            None => builder = builder.with_inner_size(LogicalSize::new(WANT.0, WANT.1)),
        }
        let window = Arc::new(builder.build(elwt).context("creating the window")?);
        let (gpu, surface) = Gpu::with_surface(window.clone())?;
        let caps = surface.get_capabilities(&gpu.adapter);
        let format = pick_format(&caps.formats);
        let size = window.inner_size();
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: wgpu::PresentMode::AutoVsync,
            alpha_mode: caps.alpha_modes[0],
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&gpu.device, &config);
        let ctx = egui::Context::default();
        crate::theme::install_style(&ctx);
        // Workers ask for a redraw through here.
        ctx.set_request_repaint_callback(move |_| wake());
        model.set_repaint(&ctx);
        let state = egui_winit::State::new(
            ctx.clone(),
            egui::ViewportId::ROOT,
            &*window,
            Some(window.scale_factor() as f32),
            Some(gpu.device.limits().max_texture_dimension_2d as usize),
        );
        let painter = Painter::new(&gpu, format);
        Ok(Win {
            window,
            gpu,
            surface,
            config,
            painter,
            ctx,
            state,
            page: Page::new(mode, &crate::update::version_line()),
            occluded: false,
            next_frame: None,
        })
    }

    fn visible(&self) -> bool {
        let s = self.window.inner_size();
        self.window.is_minimized() != Some(true) && !self.occluded && s.width > 0 && s.height > 0
    }

    fn resize(&mut self) {
        let s = self.window.inner_size();
        if s.width == 0 || s.height == 0 {
            return;
        }
        if (s.width, s.height) != (self.config.width, self.config.height) {
            self.config.width = s.width;
            self.config.height = s.height;
            self.surface.configure(&self.gpu.device, &self.config);
        }
    }

    fn draw(&mut self, model: &Model) -> Vec<Action> {
        self.resize();
        let s = self.window.inner_size();
        if s.width == 0 || s.height == 0 {
            return vec![];
        }
        let frame = match self.surface.get_current_texture() {
            Ok(f) => f,
            Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                self.surface.configure(&self.gpu.device, &self.config);
                return vec![];
            }
            Err(e) => {
                warn!("window frame: {e}");
                return vec![];
            }
        };
        let snapshot = lock(&model.shared).clone();
        let raw = self.state.take_egui_input(&self.window);
        let page = &mut self.page;
        let mut actions = Vec::new();
        let mut out = self
            .ctx
            .run(raw, |ctx| actions = page.frame(ctx, &snapshot));
        self.state
            .handle_platform_output(&self.window, std::mem::take(&mut out.platform_output));
        let view = frame.texture.create_view(&Default::default());
        let wants = self.painter.paint(
            &self.gpu,
            &self.ctx,
            out,
            &view,
            [self.config.width, self.config.height],
        );
        self.window.pre_present_notify();
        frame.present();
        match wants {
            Some(d) if d.is_zero() => self.window.request_redraw(),
            Some(d) => self.next_frame = Some(Instant::now() + d),
            None => self.next_frame = None,
        }
        actions
    }
}

/// Is `url` somewhere we send people: this organisation's GitHub pages.
pub fn is_ours(url: &str) -> bool {
    url.strip_prefix("https://github.com/rsvr-apps/")
        .is_some_and(|r| !r.is_empty())
}

/// Do what the page asked for.
fn perform(model: &Model, a: Action) {
    match a {
        Action::Install(apps) => model.install(apps),
        Action::Remove(apps, settings) => model.remove(apps, settings),
        Action::Register(app) => model.register(app),
        Action::Refresh { include_test } => model.refresh(include_test),
        Action::OpenUrl(u) if is_ours(&u) => crate::platform::open_url(&u),
        Action::OpenUrl(u) => warn!("not opening {u}"),
        Action::SelfUpdate => model.self_update(),
    }
}

/// Run the window until it's closed.
pub fn run(model: Model, mode: Mode) -> Result<()> {
    let event_loop = EventLoopBuilder::<Wake>::with_user_event()
        .build()
        .context("creating the event loop")?;
    let proxy = Mutex::new(event_loop.create_proxy());
    let wake = move || {
        if let Ok(p) = proxy.lock() {
            let _ = p.send_event(Wake);
        }
    };
    let mut win: Option<Win> = None;
    let mut wake = Some(wake);
    event_loop
        .run(move |event, elwt| match event {
            Event::NewEvents(StartCause::Init) => {
                match Win::open(elwt, mode, &model, wake.take().expect("opened once")) {
                    Ok(w) => {
                        info!("window open");
                        let include = w.page.include_test;
                        win = Some(w);
                        if mode == Mode::Main {
                            model.check_self(crate::update::CURRENT, include);
                        }
                        model.refresh(include);
                    }
                    Err(e) => {
                        warn!("no window: {e:#}");
                        elwt.exit();
                    }
                }
            }
            Event::UserEvent(Wake) => {
                if let Some(w) = &win {
                    w.window.request_redraw();
                }
            }
            Event::WindowEvent { event, window_id } => {
                let Some(w) = win.as_mut().filter(|w| w.window.id() == window_id) else {
                    return;
                };
                let r = w.state.on_window_event(&w.window, &event);
                if r.repaint && !matches!(event, WindowEvent::RedrawRequested) {
                    w.window.request_redraw();
                }
                match event {
                    WindowEvent::CloseRequested => {
                        // Leaving mid-install would stop it half way.
                        if !lock(&model.shared).busy {
                            elwt.exit();
                        }
                    }
                    WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                        w.resize();
                        w.window.request_redraw();
                    }
                    WindowEvent::Occluded(o) => {
                        w.occluded = o;
                        if !o {
                            w.window.request_redraw();
                        }
                    }
                    WindowEvent::RedrawRequested => {
                        let actions = w.draw(&model);
                        let had = !actions.is_empty();
                        for a in actions {
                            perform(&model, a);
                        }
                        if had {
                            w.window.request_redraw();
                        }
                    }
                    _ => {}
                }
            }
            Event::AboutToWait => match &win {
                Some(w) if w.visible() => match w.next_frame {
                    Some(t) if Instant::now() >= t => w.window.request_redraw(),
                    Some(t) => elwt.set_control_flow(ControlFlow::WaitUntil(t)),
                    None => elwt.set_control_flow(ControlFlow::Wait),
                },
                _ => elwt.set_control_flow(ControlFlow::Wait),
            },
            _ => {}
        })
        .context("running the event loop")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_fits_the_work_area_and_is_centred() {
        let ((w, h), (x, y)) = fit_in(WANT, (0.0, 0.0, 2560.0, 1400.0));
        assert_eq!((w, h), WANT);
        assert_eq!(
            (x, y),
            ((2560.0 - w - CHROME.0) / 2.0, (1400.0 - h - CHROME.1) / 2.0)
        );
        let ((w, h), (x, y)) = fit_in(WANT, (0.0, 0.0, 1366.0, 728.0));
        assert!(w + CHROME.0 + 2.0 * EDGE_GAP <= 1366.0);
        assert!(h + CHROME.1 + 2.0 * EDGE_GAP <= 728.0);
        assert!(x >= 0.0 && y >= 0.0);
    }

    #[test]
    fn the_app_icon_decodes_for_the_window() {
        assert!(window_icon().is_some());
    }

    #[test]
    fn links_go_only_to_the_organisation() {
        assert!(is_ours(
            "https://github.com/rsvr-apps/RSOverlay/releases/tag/v1"
        ));
        assert!(!is_ours("https://github.com/rsvr-apps/"));
        assert!(!is_ours("https://github.com/evil/rsvr-apps/x"));
        assert!(!is_ours("file:///C:/Windows/System32/cmd.exe"));
        assert!(!is_ours("https://github.com.evil.com/rsvr-apps/x"));
    }

    #[test]
    fn swap_chain_format_prefers_plain_bgra() {
        use wgpu::TextureFormat as F;
        assert_eq!(
            pick_format(&[F::Bgra8UnormSrgb, F::Bgra8Unorm]),
            F::Bgra8Unorm
        );
        assert_eq!(
            pick_format(&[F::Bgra8UnormSrgb, F::Rgba8Unorm]),
            F::Rgba8Unorm
        );
    }
}
