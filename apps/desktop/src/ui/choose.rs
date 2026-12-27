//! Print settings. Everything shown here comes from the printer's own driver
//! on the other computer; nothing is made up on this side.

use super::{Link, lock, style};
use crate::lang::t;
use eframe::egui::{self, ComboBox, DragValue, RichText, TextEdit, Ui};
use jambatan_core::printer::{Caps, Choice, Feature, FeatureGroup, MediaSize, Orientation, Scaling, Settings, ValueKind, std_feature, typed_value};
use jambatan_core::proto::SharedPrinter;
use jambatan_node::HostStatus;
use serde_json::json;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub struct Choose {
    host_id: String,
    host_name: String,
    printer: SharedPrinter,
    file: Option<PathBuf>,
    settings: Settings,
    hold: bool,
    /// The driver's answer to the settings as they are now.
    live: Arc<Mutex<Option<Caps>>>,
    asked: Settings,
    changed: Option<Instant>,
    /// What is being typed, before it is a proper value.
    typing: HashMap<String, String>,
    custom: Option<(f64, f64)>,
}

impl Choose {
    fn new(h: &HostStatus, p: &SharedPrinter, file: Option<PathBuf>) -> Self {
        let settings = h.defaults.get(&p.info.id).cloned().unwrap_or_default();
        let custom = settings.media.as_ref().filter(|m| p.caps.find_media(m).is_none()).map(|m| (m.w_um as f64 / 1000.0, m.h_um as f64 / 1000.0));
        let typing = settings.features.iter().filter_map(|(k, v)| Some((k.clone(), typed_value(v)?.to_string()))).collect();
        Self {
            host_id: h.id.clone(),
            host_name: h.name.clone(),
            printer: p.clone(),
            file,
            settings,
            hold: false,
            live: Arc::default(),
            asked: Settings::default(),
            // The saved settings are checked right away.
            changed: Some(Instant::now()),
            typing,
            custom,
        }
    }

    pub fn print(h: &HostStatus, p: &SharedPrinter, file: PathBuf) -> Self {
        Self::new(h, p, Some(file))
    }

    pub fn defaults(h: &HostStatus, p: &SharedPrinter) -> Self {
        Self::new(h, p, None)
    }

    /// Returns false once the window is done.
    pub fn show(&mut self, ctx: &egui::Context, link: &Link) -> bool {
        let mut open = true;
        let height = (ctx.content_rect().height() - 190.0).max(200.0);
        let before = self.settings.clone();
        let r = egui::Modal::new(egui::Id::unique("choose")).frame(egui::Frame::popup(&ctx.global_style()).inner_margin(18)).show(ctx, |ui| {
            ui.set_width(560.0);
            let title = match &self.file {
                Some(f) => format!("{} “{}”", t("Cetak", "Print"), f.file_name().map(|n| n.to_string_lossy()).unwrap_or_default()),
                None => t("Tetapan cetak", "Print settings").to_string(),
            };
            ui.label(RichText::new(title).size(18.0).strong());
            ui.label(RichText::new(format!("{} · {}", self.printer.info.name, self.host_name)).weak());
            if self.file.is_none() {
                let text = t("Digunakan untuk setiap cetakan dari komputer ini.", "Used for everything printed from this computer.");
                ui.label(RichText::new(text).small().weak());
            }
            ui.separator();
            egui::ScrollArea::vertical().max_height(height).auto_shrink([false, true]).show(ui, |ui| self.form(ui));
            ui.separator();
            let caps = lock(&self.live).clone().unwrap_or_else(|| self.printer.caps.clone());
            let problem = self.problem(&caps);
            if let Some(p) = &problem {
                ui.label(RichText::new(p).color(style::BAD));
            }
            ui.horizontal(|ui| {
                let text = if self.file.is_some() { t("Cetak", "Print") } else { t("Simpan", "Save") };
                let ok = ui.add_enabled_ui(problem.is_none(), |ui| style::primary(ui, text)).inner.clicked();
                if ok {
                    self.finish(link);
                    open = false;
                }
                if ui.button(t("Batal", "Cancel")).clicked() {
                    open = false;
                }
                if self.settings != Settings::default() && ui.button(t("Ikut server semuanya", "All as on the server")).clicked() {
                    self.settings = Settings::default();
                    self.typing.clear();
                    self.custom = None;
                }
                if link.is_busy("options") {
                    ui.spinner();
                }
            });
        });
        if self.settings != before {
            self.changed = Some(Instant::now());
        }
        self.ask(ctx, link);
        open && !r.should_close()
    }

    /// Asks the driver which choices go together, a moment after the last
    /// change.
    fn ask(&mut self, ctx: &egui::Context, link: &Link) {
        const PAUSE: Duration = Duration::from_millis(350);
        let Some(at) = self.changed else { return };
        if at.elapsed() < PAUSE || link.is_busy("options") {
            ctx.request_repaint_after(PAUSE);
            return;
        }
        self.changed = None;
        if self.asked == self.settings && lock(&self.live).is_some() {
            return;
        }
        self.asked = self.settings.clone();
        let args = json!({ "host_id": self.host_id, "printer_id": self.printer.info.id, "settings": self.settings });
        let live = self.live.clone();
        link.work("options", move |_, a| {
            let caps = serde_json::from_value(a.call("client.options", args)?)?;
            *lock(&live) = Some(caps);
            Ok(())
        });
    }

    fn problem(&self, caps: &Caps) -> Option<String> {
        if let Some(m) = &self.settings.media
            && let Some(p) = caps.media_problem(m)
        {
            return Some(p);
        }
        if jambatan_core::printer::parse_pages(&self.settings.pages, 100_000).is_err() {
            return Some(t("Muka surat ditulis seperti 1-3,7", "Pages are written like 1-3,7").into());
        }
        let wrong = self.settings.features.iter().find(|(k, v)| typed_value(v).is_some() && caps.feature(k).is_some_and(|f| !f.accepts(v)));
        wrong.map(|(k, _)| format!("{}: {}", caps.feature(k).map(feature_name).unwrap_or_default(), t("nilai tidak sah", "not a valid value")))
    }

    fn finish(&mut self, link: &Link) {
        let mut args = json!({ "host_id": self.host_id, "printer_id": self.printer.info.id, "settings": self.settings });
        let Some(file) = self.file.clone() else {
            link.call_then("client.defaults_set", args, t("Tetapan disimpan.", "Settings saved."));
            return;
        };
        args["doc_name"] = file.file_name().map(|n| n.to_string_lossy()).into();
        args["user"] = crate::cli::user().into();
        args["hold"] = self.hold.into();
        args["complete"] = true.into();
        link.work(&format!("print{args}"), move |l, a| {
            a.print(&file, &args)?;
            l.note(true, t("Diterima. Lihat kemajuan di Kerja cetak.", "Accepted. See Print jobs for progress."));
            Ok(())
        });
    }

    fn form(&mut self, ui: &mut Ui) {
        // Defaults come from the host as it is; what is possible comes from
        // the driver's latest answer.
        let own = self.printer.caps.clone();
        let live = lock(&self.live).clone().unwrap_or_else(|| own.clone());
        if !live.presets.is_empty() {
            row(ui, t("Tetapan siap", "Ready-made settings"), |ui| {
                let now = self.settings.preset.as_ref().and_then(|id| live.presets.iter().find(|p| p.id == *id));
                ComboBox::from_id_salt("preset").selected_text(now.map_or(t("Tiada", "None"), |p| &p.name)).show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.settings.preset, None, t("Tiada", "None"));
                    for p in &live.presets {
                        ui.selectable_value(&mut self.settings.preset, Some(p.id.clone()), &p.name);
                    }
                });
            });
        }
        row(ui, t("Salinan", "Copies"), |ui| {
            let mut n = self.settings.copies.unwrap_or(1);
            if ui.add(DragValue::new(&mut n).range(1..=live.max_copies.max(1))).changed() {
                self.settings.copies = (n > 1).then_some(n);
            }
        });
        if self.file.is_some() {
            row(ui, t("Muka surat", "Pages"), |ui| {
                ui.add(TextEdit::singleline(&mut self.settings.pages).hint_text(t("Semua, atau 1-3,7", "All, or 1-3,7")).desired_width(220.0));
            });
        }
        self.paper(ui, &own, &live);
        row(ui, t("Orientasi", "Orientation"), |ui| {
            let o = &mut self.settings.orientation;
            ui.selectable_value(o, None, t("Ikut dokumen", "As the document"));
            ui.selectable_value(o, Some(Orientation::Portrait), t("Menegak", "Portrait"));
            ui.selectable_value(o, Some(Orientation::Landscape), t("Melintang", "Landscape"));
        });
        row(ui, t("Saiz cetakan", "Scaling"), |ui| {
            let names = [
                (Scaling::Auto, t("Automatik", "Automatic")),
                (Scaling::Actual, t("Saiz sebenar", "Actual size")),
                (Scaling::Fit, t("Muatkan dalam kertas", "Fit the paper")),
                (Scaling::Fill, t("Penuhkan kertas", "Fill the paper")),
            ];
            let now = names.iter().find(|n| n.0 == self.settings.scaling).map_or("", |n| n.1);
            ComboBox::from_id_salt("scaling").selected_text(now).show_ui(ui, |ui| {
                for (k, n) in names {
                    ui.selectable_value(&mut self.settings.scaling, k, n);
                }
            });
        });
        // Settings stand under the driver's own headings, in its order.
        let mut heading = String::new();
        let mut features: Vec<&Feature> = live.features.iter().collect();
        features.sort_by_key(|f| (!f.section.is_empty(), group_order(f.group)));
        let mut sections: Vec<String> = vec![];
        for f in &features {
            let s = section_name(f);
            if !sections.contains(&s) {
                sections.push(s);
            }
        }
        for s in sections {
            for f in features.iter().filter(|f| section_name(f) == s) {
                if heading != s {
                    ui.add_space(8.0);
                    ui.label(RichText::new(&s).strong());
                    heading = s.clone();
                }
                self.feature(ui, own.feature(&f.id), f);
            }
        }
    }

    fn paper(&mut self, ui: &mut Ui, own: &Caps, live: &Caps) {
        row(ui, t("Kertas", "Paper"), |ui| {
            let server = match &own.default_media {
                Some(m) => format!("{} ({})", t("Ikut server", "As on the server"), media_name(own, m)),
                None => t("Ikut server", "As on the server").into(),
            };
            let text = match (&self.settings.media, self.settings.media_from_document, self.custom) {
                (_, true, _) => t("Ikut saiz dokumen", "Same as the document").into(),
                (_, _, Some(_)) => t("Saiz sendiri", "Custom size").into(),
                (Some(m), _, _) => media_name(live, m),
                _ => server.clone(),
            };
            ComboBox::from_id_salt("paper").width(290.0).selected_text(text).height(320.0).show_ui(ui, |ui| {
                let none = self.settings.media.is_none() && !self.settings.media_from_document;
                if ui.selectable_label(none, server).clicked() {
                    (self.settings.media, self.settings.media_from_document, self.custom) = (None, false, None);
                }
                if ui.selectable_label(self.settings.media_from_document, t("Ikut saiz dokumen", "Same as the document")).clicked() {
                    (self.settings.media, self.settings.media_from_document, self.custom) = (None, true, None);
                }
                if live.custom_media.is_some() && ui.selectable_label(self.custom.is_some(), t("Saiz sendiri…", "Custom size…")).clicked() {
                    let m = self.settings.media.clone().or(own.default_media.clone()).unwrap_or(MediaSize::mm(80.0, 200.0));
                    self.custom = Some((m.w_um as f64 / 1000.0, m.h_um as f64 / 1000.0));
                    self.settings.media_from_document = false;
                }
                ui.separator();
                let now = self.settings.media.as_ref().filter(|_| self.custom.is_none()).and_then(|m| live.find_media(m)).map(|m| m.id.clone());
                for m in &live.media {
                    let text = with_mark(&format!("{}  {} × {} mm", m.name, mm(m.w_um), mm(m.h_um)), m.blocked);
                    if ui.selectable_label(now.as_deref() == Some(&m.id), text).clicked() {
                        self.settings.media = Some(MediaSize { w_um: m.w_um, h_um: m.h_um, name: Some(m.name.clone()) });
                        (self.settings.media_from_document, self.custom) = (false, None);
                    }
                }
            });
        });
        if let Some((w, h)) = &mut self.custom {
            row(ui, "", |ui| {
                ui.add(DragValue::new(w).range(1.0..=5000.0).max_decimals(2).suffix(" mm"));
                ui.label("×");
                ui.add(DragValue::new(h).range(1.0..=50_000.0).max_decimals(2).suffix(" mm"));
                ui.label(RichText::new(t("lebar × tinggi", "width × height")).weak().small());
            });
            if let Some(c) = &live.custom_media {
                let text = format!(
                    "{} {}–{} × {}–{} mm",
                    t("Printer ini menerima", "This printer takes"),
                    mm(c.min_w_um),
                    mm(c.max_w_um),
                    mm(c.min_h_um),
                    mm(c.max_h_um)
                );
                row(ui, "", |ui| ui.label(RichText::new(text).weak().small()));
            }
            self.settings.media = Some(MediaSize::mm(*w, *h));
        }
    }

    fn feature(&mut self, ui: &mut Ui, own: Option<&Feature>, f: &Feature) {
        let server = own.and_then(|o| o.default.as_deref()).map(|d| value_name(own.unwrap_or(f), d));
        let as_server = match &server {
            Some(s) => format!("{} ({s})", t("Ikut server", "As on the server")),
            None => t("Ikut server", "As on the server").into(),
        };
        row(ui, &feature_name(f), |ui| {
            let now = self.settings.features.get(&f.id).cloned();
            let typed = now.as_deref().and_then(typed_value).is_some();
            let text = match &now {
                None => as_server.clone(),
                Some(_) if typed => t("Nilai sendiri", "Own value").into(),
                Some(v) => value_name(f, v),
            };
            ComboBox::from_id_salt(&f.id).width(290.0).selected_text(text).height(320.0).show_ui(ui, |ui| {
                if ui.selectable_label(now.is_none(), &as_server).clicked() {
                    self.settings.features.remove(&f.id);
                }
                for o in &f.options {
                    if ui.selectable_label(now.as_deref() == Some(&o.id), with_mark(&option_name(f, o), o.blocked)).clicked() {
                        self.settings.features.insert(f.id.clone(), o.id.clone());
                    }
                }
                if let Some(k) = f.value.as_ref().filter(|k| **k != ValueKind::Unknown)
                    && ui.selectable_label(typed, t("Nilai sendiri…", "Own value…")).clicked()
                {
                    let first = match k {
                        ValueKind::Number { min, .. } => own.and_then(|o| typed_value(o.default.as_deref()?)).map_or(min.to_string(), str::to_string),
                        _ => String::new(),
                    };
                    self.settings.features.insert(f.id.clone(), format!("{}{first}", k.prefix()));
                    self.typing.insert(f.id.clone(), first);
                }
            });
            if !typed {
                return;
            }
            let buffer = self.typing.entry(f.id.clone()).or_default();
            let (secret, hint, unit) = match &f.value {
                Some(ValueKind::Number { min, max, unit, .. }) => (false, format!("{min}–{max}"), unit.as_str()),
                Some(ValueKind::Text { secret, max, .. }) => (*secret, format!("≤ {max}"), ""),
                _ => (false, String::new(), ""),
            };
            if ui.add(TextEdit::singleline(buffer).password(secret).hint_text(hint).desired_width(80.0)).changed()
                && let Some(k) = &f.value
            {
                self.settings.features.insert(f.id.clone(), format!("{}{}", k.prefix(), buffer.trim()));
            }
            ui.label(unit);
        });
    }
}

fn row<R>(ui: &mut Ui, name: &str, add: impl FnOnce(&mut Ui) -> R) {
    ui.horizontal(|ui| {
        let label = egui::Label::new(name).truncate();
        ui.allocate_ui_with_layout(egui::vec2(180.0, 28.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.set_min_width(180.0);
            ui.add(label);
        });
        add(ui);
    });
}

/// The driver itself decides in the end, so such a choice can still be made.
fn with_mark(name: &str, blocked: bool) -> RichText {
    if blocked { RichText::new(format!("{name}  ({})", t("tidak sesuai dengan pilihan lain", "does not go with other choices"))).weak() } else { RichText::new(name) }
}

fn mm(um: u32) -> String {
    let v = (um as f64 / 100.0).round() / 10.0;
    v.to_string()
}

fn media_name(c: &Caps, m: &MediaSize) -> String {
    match (c.find_media(m), &m.name) {
        (Some(x), _) => x.name.clone(),
        (_, Some(n)) if !n.is_empty() => n.clone(),
        _ => format!("{} × {} mm", mm(m.w_um), mm(m.h_um)),
    }
}

fn group_order(g: FeatureGroup) -> u8 {
    match g {
        FeatureGroup::Color => 0,
        FeatureGroup::Layout => 1,
        FeatureGroup::Paper => 2,
        FeatureGroup::Quality => 3,
        FeatureGroup::Finishing => 4,
        FeatureGroup::Other => 5,
    }
}

fn section_name(f: &Feature) -> String {
    if !f.section.is_empty() {
        return f.section.clone();
    }
    match f.group {
        FeatureGroup::Color => t("Warna", "Colour"),
        FeatureGroup::Layout => t("Susun atur", "Layout"),
        FeatureGroup::Paper => t("Kertas", "Paper"),
        FeatureGroup::Quality => t("Kualiti", "Quality"),
        FeatureGroup::Finishing => t("Kemasan", "Finishing"),
        FeatureGroup::Other => t("Tetapan lain printer", "Other printer settings"),
    }
    .into()
}

fn feature_name(f: &Feature) -> String {
    match f.id.as_str() {
        std_feature::COLOR => t("Warna", "Colour").into(),
        std_feature::DUPLEX => t("Dua belah", "Two-sided").into(),
        std_feature::TRAY => t("Dulang kertas", "Paper tray").into(),
        std_feature::MEDIA_TYPE => t("Jenis kertas", "Paper type").into(),
        std_feature::RESOLUTION => t("Resolusi", "Resolution").into(),
        std_feature::COLLATE => t("Susun ikut set", "Collate").into(),
        _ if f.name.is_empty() => f.id.clone(),
        _ => f.name.clone(),
    }
}

fn option_name(f: &Feature, o: &Choice) -> String {
    match (f.id.as_str(), o.id.as_str()) {
        (std_feature::COLOR, std_feature::COLOR_ON) => t("Berwarna", "Colour").into(),
        (std_feature::COLOR, std_feature::COLOR_OFF) => t("Hitam putih", "Black and white").into(),
        (std_feature::DUPLEX, std_feature::ONE_SIDED) => t("Sebelah sahaja", "One-sided").into(),
        (std_feature::DUPLEX, std_feature::LONG_EDGE) => t("Dua belah, balik di tepi panjang", "Two-sided, long edge").into(),
        (std_feature::DUPLEX, std_feature::SHORT_EDGE) => t("Dua belah, balik di tepi pendek", "Two-sided, short edge").into(),
        (std_feature::COLLATE, "on") => t("Ya", "Yes").into(),
        (std_feature::COLLATE, "off") => t("Tidak", "No").into(),
        _ if o.name.is_empty() => o.id.clone(),
        _ => o.name.clone(),
    }
}

fn value_name(f: &Feature, v: &str) -> String {
    match (typed_value(v), f.options.iter().find(|o| o.id == v)) {
        (Some(_), _) if v.starts_with(jambatan_core::printer::SECRET) => "••••".into(),
        (Some(x), _) => x.into(),
        (_, Some(o)) => option_name(f, o),
        _ => v.into(),
    }
}
