//! Colours and the few building blocks that all pages use.

use eframe::egui::{self, Color32, Frame, Margin, Response, RichText, Stroke, Ui};

pub const ACCENT: Color32 = Color32::from_rgb(13, 110, 115);
pub const GOOD: Color32 = Color32::from_rgb(31, 122, 77);
pub const WARN: Color32 = Color32::from_rgb(178, 101, 14);
pub const BAD: Color32 = Color32::from_rgb(176, 48, 48);

pub fn set_up(ctx: &egui::Context) {
    ctx.add_image_loader(std::sync::Arc::new(Png(Default::default())));
    system_font(ctx);
    ctx.all_styles_mut(|s| {
        for (k, size) in [
            (egui::TextStyle::Body, 14.5),
            (egui::TextStyle::Button, 14.5),
            (egui::TextStyle::Heading, 21.0),
            (egui::TextStyle::Small, 12.5),
        ] {
            if let Some(f) = s.text_styles.get_mut(&k) {
                f.size = size;
            }
        }
        s.spacing.item_spacing = egui::vec2(8.0, 7.0);
        s.spacing.button_padding = egui::vec2(12.0, 6.0);
        s.spacing.interact_size.y = 28.0;
        s.spacing.combo_width = 220.0;
        let dark = s.visuals.dark_mode;
        let v = &mut s.visuals;
        v.selection.bg_fill = if dark { Color32::from_rgb(20, 92, 97) } else { Color32::from_rgb(188, 226, 226) };
        v.selection.stroke = Stroke::new(1.0, if dark { Color32::WHITE } else { Color32::from_rgb(6, 62, 66) });
        v.weak_text_color = Some(if dark { Color32::from_gray(165) } else { Color32::from_rgb(92, 104, 107) });
        v.hyperlink_color = if dark { Color32::from_rgb(112, 200, 203) } else { ACCENT };
        for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open, &mut v.widgets.noninteractive] {
            w.corner_radius = 4.into();
        }
        if !dark {
            v.panel_fill = Color32::from_rgb(243, 246, 246);
            v.widgets.inactive.weak_bg_fill = Color32::from_rgb(226, 234, 234);
            v.widgets.noninteractive.fg_stroke.color = Color32::from_rgb(38, 48, 50);
            v.widgets.inactive.fg_stroke.color = Color32::from_rgb(28, 40, 42);
        }
    });
}

/// The font that the rest of Windows uses.
#[cfg(windows)]
fn system_font(ctx: &egui::Context) {
    let folder = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into())).join("Fonts");
    let Ok(font) = std::fs::read(folder.join("segoeui.ttf")) else { return };
    let mut f = egui::FontDefinitions::default();
    f.font_data.insert("system".into(), std::sync::Arc::new(egui::FontData::from_owned(font)));
    if let Some(list) = f.families.get_mut(&egui::FontFamily::Proportional) {
        list.insert(0, "system".into());
    }
    ctx.set_fonts(f);
}

#[cfg(not(windows))]
fn system_font(_: &egui::Context) {}

/// Decodes the program's icon, the only picture in the window.
struct Png(egui::mutex::Mutex<Option<std::sync::Arc<egui::ColorImage>>>);

impl egui::load::ImageLoader for Png {
    fn id(&self) -> &str {
        "jambatan::png"
    }
    fn load(&self, ctx: &egui::Context, uri: &str, _: egui::SizeHint) -> egui::load::ImageLoadResult {
        if let Some(i) = &*self.0.lock() {
            return Ok(egui::load::ImagePoll::Ready { image: i.clone() });
        }
        match ctx.try_load_bytes(uri)? {
            egui::load::BytesPoll::Ready { bytes, .. } => {
                let i = image::load_from_memory(&bytes).map_err(|e| egui::load::LoadError::Loading(e.to_string()))?;
                let i = i.resize(96, 96, image::imageops::FilterType::Lanczos3).to_rgba8();
                let i = std::sync::Arc::new(egui::ColorImage::from_rgba_unmultiplied([i.width() as usize, i.height() as usize], &i));
                *self.0.lock() = Some(i.clone());
                Ok(egui::load::ImagePoll::Ready { image: i })
            }
            egui::load::BytesPoll::Pending { size } => Ok(egui::load::ImagePoll::Pending { size }),
        }
    }
    fn forget(&self, _: &str) {}
    fn forget_all(&self) {}
    fn byte_size(&self) -> usize {
        0
    }
}

pub fn side(ui: &Ui) -> Frame {
    Frame::new().fill(ui.visuals().window_fill).inner_margin(Margin::symmetric(12, 14))
}

pub fn page(ui: &Ui) -> Frame {
    Frame::new().fill(ui.visuals().panel_fill).inner_margin(Margin { left: 24, right: 12, top: 18, bottom: 8 })
}

pub fn title(ui: &mut Ui, text: &str) {
    ui.heading(RichText::new(text).strong());
}

pub fn section(ui: &mut Ui, text: &str) {
    ui.add_space(18.0);
    ui.label(RichText::new(text).strong());
}

/// One entry of a list, set off from the one before by a thin line.
pub fn row<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let line = ui.visuals().widgets.noninteractive.bg_stroke;
    let top = ui.cursor().min.y;
    ui.painter().hline(ui.max_rect().x_range(), top, line);
    Frame::new()
        .inner_margin(Margin::symmetric(0, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

pub fn dot(ui: &mut Ui, color: Color32) {
    let (r, _) = ui.allocate_exact_size(egui::vec2(10.0, 14.0), egui::Sense::hover());
    ui.painter().circle_filled(r.center(), 4.5, color);
}

pub fn primary(ui: &mut Ui, text: &str) -> Response {
    ui.add(egui::Button::new(RichText::new(text).color(Color32::WHITE)).fill(ACCENT))
}

pub fn page_button(ui: &mut Ui, on: bool, text: &str, n: usize) -> Response {
    let mut label = RichText::new(text);
    if on {
        label = label.strong();
    }
    let width = ui.available_width();
    let r = ui.add_sized([width, 36.0], egui::Button::selectable(on, (label, egui::Atom::grow())));
    if n > 0 {
        let c = egui::pos2(r.rect.right() - 18.0, r.rect.center().y);
        ui.painter().circle_filled(c, 10.0, ACCENT);
        ui.painter().text(c, egui::Align2::CENTER_CENTER, n, egui::FontId::proportional(12.0), Color32::WHITE);
    }
    r
}

/// Asks once more before something that cannot be undone: the first click
/// changes the button, the second one counts.
pub fn sure(ui: &mut Ui, text: &str, again: &str) -> bool {
    let id = ui.make_persistent_id(("sure", text, again, ui.next_auto_id()));
    let now = ui.input(|i| i.time);
    let armed = ui.data(|d| d.get_temp::<f64>(id)).is_some_and(|t| now - t < 4.0);
    let b = if armed { egui::Button::new(RichText::new(again).color(Color32::WHITE)).fill(BAD) } else { egui::Button::new(text) };
    let r = ui.add(b);
    if armed {
        ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
    }
    if r.clicked() {
        ui.data_mut(|d| {
            if armed {
                d.remove::<f64>(id);
            } else {
                d.insert_temp(id, now);
            }
        });
        return armed;
    }
    false
}
