//! The window. It holds no state of its own: it shows what the running part
//! says and sends back what the user does.

mod choose;
mod jobs;
mod picture;
mod place;
mod role;
mod settings;
mod share;
mod style;
mod using;

use crate::api::Api;
use crate::lang::{self, t};
use anyhow::Result;
use eframe::egui;
use egui::{Align, Layout, RichText};
use jambatan_agent::Queue;
use jambatan_core::Job;
use jambatan_node::{Config, Device, Hosted, HostStatus, Nearby, Pending, Role};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

#[cfg(windows)]
pub use place::bring_back;

#[derive(Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Page {
    #[default]
    Share,
    Use,
    Jobs,
    Settings,
}

/// Everything the running part told us last.
#[derive(Clone, Default)]
pub struct Snap {
    pub ready: bool,
    pub status: Value,
    pub config: Config,
    pub printers: Vec<Hosted>,
    pub pending: Vec<Pending>,
    pub devices: Vec<Value>,
    pub hosts: Vec<HostStatus>,
    pub nearby: Vec<Nearby>,
    pub queues: Vec<Added>,
    /// Printers that the system did not accept, and why.
    pub refused: HashMap<String, String>,
    pub host_jobs: Vec<Job>,
    pub my_jobs: Vec<Value>,
    /// What is known about new versions.
    pub update: Value,
    #[cfg(windows)]
    pub service: crate::service::Health,
}

/// A printer that was added to this computer's own list.
#[derive(Clone, serde::Deserialize)]
pub struct Added {
    #[serde(flatten)]
    pub queue: Queue,
    /// The system still shows what the printer was like earlier.
    #[serde(default)]
    pub outdated: bool,
}

/// Shared with the threads that wait for answers.
#[derive(Clone)]
pub struct Link {
    snap: Arc<Mutex<Snap>>,
    notes: Arc<Mutex<Vec<(Instant, bool, String)>>>,
    busy: Arc<Mutex<Vec<String>>>,
    /// How much of an update is here, and how much there is.
    loaded: Arc<Mutex<(u64, u64)>>,
    ctx: egui::Context,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Link {
    fn new(ctx: &egui::Context) -> Self {
        Self { snap: Arc::default(), notes: Arc::default(), busy: Arc::default(), loaded: Arc::default(), ctx: ctx.clone() }
    }

    pub fn note(&self, good: bool, text: impl Into<String>) {
        lock(&self.notes).push((Instant::now(), good, text.into()));
        self.ctx.request_repaint();
    }

    /// Whether the action called `tag` is still running.
    pub fn is_busy(&self, tag: &str) -> bool {
        lock(&self.busy).iter().any(|b| b == tag)
    }

    /// Does something slow without holding up the window.
    pub fn work(&self, tag: &str, f: impl FnOnce(&Link, &Api) -> Result<()> + Send + 'static) {
        if self.is_busy(tag) {
            return;
        }
        lock(&self.busy).push(tag.into());
        let (l, tag) = (self.clone(), tag.to_string());
        std::thread::spawn(move || {
            if let Err(e) = crate::background::ensure().and_then(|a| f(&l, &a)) {
                l.note(false, format!("{e:#}"));
            }
            lock(&l.busy).retain(|b| *b != tag);
            l.ctx.request_repaint();
        });
    }

    #[cfg(windows)]
    pub fn look_again(&self) {
        lock(&self.snap).service = crate::service::health();
        self.ctx.request_repaint();
    }

    pub fn call(&self, method: &'static str, args: Value) {
        self.work(&format!("{method}{args}"), move |_, a| a.call(method, args).map(drop));
    }

    /// The same with a sentence for when it worked.
    pub fn call_then(&self, method: &'static str, args: Value, done: &'static str) {
        self.work(&format!("{method}{args}"), move |l, a| {
            a.call(method, args)?;
            l.note(true, done);
            Ok(())
        });
    }

    fn follow(self) {
        let mut wait = 0;
        loop {
            let api = match crate::background::ensure() {
                Ok(a) => a,
                Err(e) => {
                    self.note(false, format!("{e:#}"));
                    std::thread::sleep(Duration::from_secs(5));
                    continue;
                }
            };
            let mut rev = Value::from(u64::MAX);
            while let Ok(r) = api.call("events.poll", json!({ "since": rev, "timeout_ms": wait })) {
                rev = r["rev"].clone();
                wait = 20_000;
                match fetch(&api) {
                    Ok(s) => {
                        lang::set(&s.config.language);
                        *lock(&self.snap) = s;
                    }
                    Err(e) => tracing::warn!("{e:#}"),
                }
                self.ctx.request_repaint();
                // Many changes in a row are shown together.
                std::thread::sleep(Duration::from_millis(120));
            }
            lock(&self.snap).ready = false;
            self.ctx.request_repaint();
            std::thread::sleep(Duration::from_millis(500));
        }
    }
}

fn fetch(a: &Api) -> Result<Snap> {
    fn list<T: DeserializeOwned>(a: &Api, m: &str) -> Vec<T> {
        a.get(m).unwrap_or_default()
    }
    Ok(Snap {
        ready: true,
        status: a.call("status", Value::Null)?,
        config: a.get("settings.get")?,
        printers: list(a, "host.printers"),
        pending: list(a, "host.pending"),
        devices: list(a, "host.devices"),
        hosts: list(a, "client.hosts"),
        nearby: list(a, "client.nearby"),
        queues: list(a, "queue.list"),
        refused: a.get("queue.refused").unwrap_or_default(),
        host_jobs: list(a, "host.jobs"),
        my_jobs: list(a, "client.jobs"),
        update: a.call("update.state", Value::Null)?,
        #[cfg(windows)]
        service: crate::service::health(),
    })
}

pub fn device(v: &Value) -> Option<Device> {
    serde_json::from_value(v.clone()).ok()
}

struct App {
    page: Page,
    link: Link,
    share: share::State,
    using: using::State,
    settings: settings::State,
    choose: Option<choose::Choose>,
    size: Option<(f32, f32)>,
    #[cfg(windows)]
    focused: bool,
}

/// `what` is a page, a link from another computer, or empty for what was
/// shown last.
pub fn run(what: &str) -> Result<()> {
    #[cfg(windows)]
    let Some(_only) = place::only_one(what) else { return Ok(()) };
    let place = place::Place::load();
    let (width, height) = place.size.unwrap_or((960.0, 660.0));
    let size = [width.clamp(680.0, 3000.0), height.clamp(460.0, 2000.0)];
    let what = what.to_string();
    lang::set("");
    let icon = image::load_from_memory(include_bytes!("../../assets/icon.png"))?.to_rgba8();
    let (width, height) = icon.dimensions();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Jambatan")
            .with_app_id("jambatan")
            .with_inner_size(size)
            .with_min_inner_size([680.0, 460.0])
            .with_icon(egui::IconData { rgba: icon.into_raw(), width, height }),
        // Direct3D works without a graphics driver too, OpenGL does not.
        #[cfg(windows)]
        renderer: eframe::Renderer::Wgpu,
        #[cfg(windows)]
        wgpu_options: little_memory(),
        #[cfg(not(windows))]
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    eframe::run_native(
        "jambatan",
        options,
        Box::new(move |cc| {
            style::set_up(&cc.egui_ctx);
            let link = Link::new(&cc.egui_ctx);
            // The icon next to the clock belongs to every session; a second one
            // ends by itself.
            #[cfg(windows)]
            let _ = crate::background::start_program("background", None);
            std::thread::spawn({
                let l = link.clone();
                move || l.follow()
            });
            let mut app = App {
                page: place.page,
                link,
                share: Default::default(),
                using: Default::default(),
                settings: Default::default(),
                choose: None,
                size: place.size,
                #[cfg(windows)]
                focused: false,
            };
            app.show(&what);
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| anyhow::anyhow!("the window cannot be opened: {e}"))
}

/// A few hundred rectangles and letters need no fast graphics card and no
/// large buffers on it.
#[cfg(windows)]
fn little_memory() -> eframe::egui_wgpu::WgpuConfiguration {
    use eframe::egui_wgpu::{SurfaceConfig, WgpuConfiguration, WgpuSetup, WgpuSetupCreateNew};
    let mut new = WgpuSetupCreateNew::without_display_handle();
    new.instance_descriptor.backends = wgpu::Backends::DX12;
    new.power_preference = wgpu::PowerPreference::LowPower;
    let usual = new.device_descriptor.clone();
    new.device_descriptor = Arc::new(move |a| wgpu::DeviceDescriptor { memory_hints: wgpu::MemoryHints::MemoryUsage, ..usual(a) });
    WgpuConfiguration { surface: SurfaceConfig::LOW_LATENCY, wgpu_setup: WgpuSetup::CreateNew(new), ..Default::default() }
}

impl eframe::App for App {
    /// Runs also while the window is minimised. It then ends, and the icon
    /// next to the clock stays, unless something here would be lost.
    #[cfg(windows)]
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        let (small, focused) = ctx.input(|i| (i.viewport().minimized == Some(true), i.viewport().focused == Some(true)));
        if small && !self.unfinished() && crate::background::has_icon() && place::leave() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            place::closes();
        }
        if focused && !self.focused
            && let Some(w) = place::take_wish()
        {
            self.show(&w);
        }
        self.focused = focused;
    }

    fn on_exit(&mut self, #[cfg(not(windows))] _: Option<&eframe::glow::Context>) {
        place::Place { page: self.page, size: self.size }.save();
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let snap = lock(&self.link.snap).clone();
        let area = ui.ctx().input(|i| i.viewport().inner_rect);
        if let Some(r) = area.filter(|r| r.is_positive() && r.width() > 100.0) {
            self.size = Some((r.width(), r.height()));
        }
        if snap.ready && snap.config.role == Role::None {
            egui::CentralPanel::default().frame(style::page(ui)).show(ui, |ui| role::choose(ui, &self.link));
            self.notes(&ui.ctx().clone());
            return;
        }
        // A page that this computer does not have.
        if snap.ready && !Self::has(&snap, self.page) {
            self.page = if snap.config.role == Role::Client { Page::Use } else { Page::Share };
        }
        egui::Panel::left("pages").resizable(false).exact_size(196.0).frame(style::side(ui)).show(ui, |ui| self.pages(ui, &snap));
        egui::CentralPanel::default().frame(style::page(ui)).show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                let width = (ui.available_width() - 12.0).min(820.0);
                ui.set_max_width(width);
                if !snap.ready {
                    ui.add_space(24.0);
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(t("Memulakan Jambatan…", "Starting Jambatan…"));
                    });
                    return;
                }
                update(ui, &self.link, &snap, || place::Place { page: self.page, size: self.size }.save());
                match self.page {
                    Page::Share => share::show(ui, &self.link, &snap, &mut self.share),
                    Page::Use => using::show(ui, &self.link, &snap, &mut self.using, &mut self.choose),
                    Page::Jobs => jobs::show(ui, &self.link, &snap),
                    Page::Settings => settings::show(ui, &self.link, &snap, &mut self.settings),
                }
                ui.add_space(16.0);
            });
        });
        let ctx = ui.ctx().clone();
        if let Some(c) = &mut self.choose
            && !c.show(&ctx, &self.link)
        {
            self.choose = None;
        }
        self.dropped(&ctx, &snap);
        self.notes(&ctx);
    }
}

/// Tells about a new version, on every page.
/// `keep` is called before the installer ends this program.
fn update(ui: &mut egui::Ui, link: &Link, snap: &Snap, keep: impl FnOnce()) {
    let Some(v) = snap.update["newer"].as_str() else { return };
    egui::Frame::new().fill(ui.visuals().faint_bg_color).corner_radius(6).inner_margin(12).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.set_min_width(ui.available_width());
            if link.is_busy("update") {
                let (got, size) = *lock(&link.loaded);
                ui.spinner();
                ui.label(match (got * 100).checked_div(size) {
                    None => t("Menyemak…", "Checking…").to_string(),
                    Some(100) => t("Memasang… Jambatan akan dibuka semula sendiri.", "Installing… Jambatan opens again by itself.").to_string(),
                    Some(p) => format!("{} {p} %", t("Memuat turun", "Downloading")),
                });
                return;
            }
            ui.label(RichText::new(format!("{} {v}", t("Ada versi baharu:", "There is a new version:"))).strong());
            if style::primary(ui, t("Kemas kini", "Update")).clicked() {
                keep();
                *lock(&link.loaded) = (0, 0);
                link.work("update", |l, _| {
                    crate::update::install(|got, size| {
                        *lock(&l.loaded) = (got.min(size), size);
                        l.ctx.request_repaint();
                    })
                });
            }
        });
    });
    ui.add_space(12.0);
}

impl App {
    /// `what` as for [`run`]. A link is only put into the box for it:
    /// connecting stays a decision of the user, because any web page can open
    /// such a link.
    fn show(&mut self, what: &str) {
        match what {
            "" => {}
            "share" => self.page = Page::Share,
            "jobs" => self.page = Page::Jobs,
            link => {
                self.page = Page::Use;
                self.using = using::State::with(link);
            }
        }
    }

    /// Something was typed, chosen or is being sent.
    #[cfg(windows)]
    fn unfinished(&self) -> bool {
        self.choose.is_some() || self.using.unfinished() || self.settings.unfinished() || !lock(&self.link.busy).is_empty()
    }

    /// A server shares, a client uses. A server that already uses another
    /// computer's printers keeps the page for them.
    fn has(snap: &Snap, page: Page) -> bool {
        match page {
            Page::Share => snap.config.role == Role::Server,
            Page::Use => snap.config.role == Role::Client || !snap.hosts.is_empty(),
            Page::Jobs | Page::Settings => true,
        }
    }

    fn pages(&mut self, ui: &mut egui::Ui, snap: &Snap) {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.add(egui::Image::new(egui::include_image!("../../assets/icon.png")).fit_to_exact_size(egui::vec2(30.0, 30.0)));
            ui.label(RichText::new("Jambatan").size(20.0).strong());
        });
        ui.add_space(16.0);
        let active = snap.host_jobs.iter().filter(|j| !j.state.is_final()).count()
            + snap.my_jobs.iter().filter(|j| ["waiting", "sending"].contains(&j["state"].as_str().unwrap_or_default())).count();
        for (page, name, n) in [
            (Page::Share, t("Kongsi printer", "Share printers"), snap.pending.len()),
            (Page::Use, t("Guna printer", "Use a printer"), 0),
            (Page::Jobs, t("Kerja cetak", "Print jobs"), active),
            (Page::Settings, t("Tetapan", "Settings"), 0),
        ] {
            if Self::has(snap, page) && style::page_button(ui, self.page == page, name, n).clicked() {
                self.page = page;
            }
        }
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            if !snap.ready {
                return;
            }
            let error = snap.status["error"].as_str().unwrap_or_default();
            let online = snap.status["online"] == true;
            let (color, text) = match (online, snap.status["relay"].is_string()) {
                (true, true) => (style::GOOD, t("Sedia di semua rangkaian", "Ready on any network")),
                (true, false) => (style::GOOD, t("Sedia di rangkaian ini", "Ready on this network")),
                _ if error.is_empty() => (egui::Color32::GRAY, t("Memulakan rangkaian…", "Starting the network…")),
                _ => (style::BAD, t("Tiada rangkaian", "No network")),
            };
            ui.horizontal_wrapped(|ui| {
                style::dot(ui, color);
                ui.label(RichText::new(text).small());
            });
            if !online && !error.is_empty() {
                // Built from the bottom up, so this stands above the state.
                ui.add(egui::Label::new(RichText::new(error).small().weak()).wrap());
            }
            ui.label(RichText::new(snap.config.device_name.as_str()).small().strong());
            ui.label(RichText::new(role::name(snap.config.role)).small().weak());
        });
    }

    /// A file dropped on the window is printed.
    fn dropped(&mut self, ctx: &egui::Context, snap: &Snap) {
        let files: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if let Some(f) = files.into_iter().next().filter(|_| Self::has(snap, Page::Use)) {
            self.page = Page::Use;
            let printers: Vec<_> = snap.hosts.iter().flat_map(|h| h.printers.iter().map(move |p| (h, p))).collect();
            match printers[..] {
                [(h, p)] => self.choose = Some(choose::Choose::print(h, p, f)),
                [] => self.link.note(false, t("Sambung ke satu printer dahulu.", "Connect to a printer first.")),
                _ => self.using.file = Some(f),
            }
        }
    }

    fn notes(&mut self, ctx: &egui::Context) {
        let mut notes = lock(&self.link.notes);
        notes.retain(|(at, good, _)| at.elapsed() < Duration::from_secs(if *good { 4 } else { 12 }));
        if notes.is_empty() {
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(500));
        let mut gone = None;
        egui::Area::new(egui::Id::unique("notes")).anchor(egui::Align2::RIGHT_BOTTOM, [-16.0, -16.0]).order(egui::Order::Foreground).show(ctx, |ui| {
            for (i, (_, good, text)) in notes.iter().enumerate() {
                let color = if *good { style::GOOD } else { style::BAD };
                let r = egui::Frame::new().fill(color).corner_radius(8).inner_margin(12).show(ui, |ui| {
                    ui.set_max_width(380.0);
                    ui.label(RichText::new(text).color(egui::Color32::WHITE));
                });
                if r.response.interact(egui::Sense::click()).clicked() {
                    gone = Some(i);
                }
                ui.add_space(4.0);
            }
        });
        if let Some(i) = gone {
            notes.remove(i);
        }
    }
}
