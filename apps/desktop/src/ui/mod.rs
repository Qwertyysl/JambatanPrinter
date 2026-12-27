//! The window. It holds no state of its own: it shows what the running part
//! says and sends back what the user does.

mod choose;
mod jobs;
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
use jambatan_node::{Config, Device, Hosted, HostStatus, Nearby, Pending};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Share,
    Use,
    Jobs,
    Settings,
}

impl Page {
    pub fn named(s: &str) -> Self {
        match s {
            "use" => Self::Use,
            "jobs" => Self::Jobs,
            "settings" => Self::Settings,
            _ => Self::Share,
        }
    }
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
    pub host_jobs: Vec<Job>,
    pub my_jobs: Vec<Value>,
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
    ctx: egui::Context,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Link {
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
        host_jobs: list(a, "host.jobs"),
        my_jobs: list(a, "client.jobs"),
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
}

pub fn run(page: Page) -> Result<()> {
    run_with(page, "")
}

/// `link` is put into the box for it. Connecting stays a decision of the
/// user, because any web page can open such a link.
pub fn run_with(page: Page, link: &str) -> Result<()> {
    let using = using::State::with(link);
    lang::set("");
    let icon = image::load_from_memory(include_bytes!("../../assets/icon.png"))?.to_rgba8();
    let (width, height) = icon.dimensions();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Jambatan")
            .with_app_id("jambatan")
            .with_inner_size([960.0, 660.0])
            .with_min_inner_size([680.0, 460.0])
            .with_icon(egui::IconData { rgba: icon.into_raw(), width, height }),
        // Direct3D works without a graphics driver too, OpenGL does not.
        #[cfg(windows)]
        renderer: eframe::Renderer::Wgpu,
        #[cfg(not(windows))]
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    eframe::run_native(
        "jambatan",
        options,
        Box::new(move |cc| {
            style::set_up(&cc.egui_ctx);
            let link = Link { snap: Arc::default(), notes: Arc::default(), busy: Arc::default(), ctx: cc.egui_ctx.clone() };
            // The icon next to the clock belongs to every session; a second one
            // ends by itself.
            #[cfg(windows)]
            let _ = crate::background::start_program("background", None);
            std::thread::spawn({
                let l = link.clone();
                move || l.follow()
            });
            Ok(Box::new(App {
                page,
                link,
                share: Default::default(),
                using,
                settings: Default::default(),
                choose: None,
            }))
        }),
    )
    .map_err(|e| anyhow::anyhow!("the window cannot be opened: {e}"))
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let snap = lock(&self.link.snap).clone();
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

impl App {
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
            if style::page_button(ui, self.page == page, name, n).clicked() {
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
        });
    }

    /// A file dropped on the window is printed.
    fn dropped(&mut self, ctx: &egui::Context, snap: &Snap) {
        let files: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if let Some(f) = files.into_iter().next() {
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
