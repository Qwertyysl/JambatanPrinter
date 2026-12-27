//! What this computer is for: the first question, before anything else.

use super::{Link, picture, style};
use crate::lang::t;
use eframe::egui::{self, Color32, CornerRadius, RichText, Sense, Stroke, StrokeKind, Ui, vec2};
use jambatan_node::Role;
use serde_json::json;

pub fn name(r: Role) -> &'static str {
    match r {
        Role::None => "",
        Role::Server => "Server",
        Role::Client => "Client",
    }
}

fn meaning(r: Role) -> &'static str {
    match r {
        Role::None => "",
        Role::Server => t(
            "Printer disambung pada komputer ini. Komputer lain dan telefon mencetak melaluinya.",
            "The printer is connected to this computer. Other computers and phones print through it.",
        ),
        Role::Client => t(
            "Komputer ini mencetak ke printer pada komputer Server. Ia tidak berkongsi apa-apa.",
            "This computer prints to the printer of a Server. It shares nothing itself.",
        ),
    }
}

/// Two large boxes that fill the window.
pub fn choose(ui: &mut Ui, link: &Link) {
    const GAP: f32 = 20.0;
    ui.add_space(ui.available_height() * 0.08);
    ui.vertical_centered(|ui| ui.heading(RichText::new(t("Komputer ini sebagai apa?", "What is this computer?")).strong().size(26.0)));
    ui.add_space(24.0);
    let whole = ui.available_width();
    let width = ((whole - GAP) / 2.0).min(380.0);
    let height = (ui.available_height() - 70.0).clamp(200.0, 325.0);
    let busy = link.is_busy("role");
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = GAP;
        ui.add_space(((whole - 2.0 * width - GAP) / 2.0).max(0.0));
        for r in [Role::Server, Role::Client] {
            if card(ui, r, vec2(width, height)) && !busy {
                set(link, r);
            }
        }
    });
    ui.add_space(16.0);
    ui.vertical_centered(|ui| {
        if busy {
            ui.spinner();
        } else {
            ui.label(RichText::new(t("Boleh ditukar kemudian dalam Tetapan.", "Can be changed later in Settings.")).weak());
        }
    });
}

fn card(ui: &mut Ui, r: Role, size: egui::Vec2) -> bool {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name(r)));
    let hot = resp.hovered() || resp.has_focus();
    let v = ui.visuals();
    let line = match (hot, v.dark_mode) {
        (true, _) => Color32::WHITE,
        (_, true) => Color32::from_rgb(0x5a, 0xb9, 0xbd),
        _ => style::ACCENT,
    };
    let paper = if hot { Color32::from_white_alpha(50) } else { v.faint_bg_color };
    let (fill, edge, head, text) = if hot {
        (style::ACCENT, style::ACCENT, Color32::WHITE, Color32::WHITE)
    } else {
        (v.window_fill, v.widgets.inactive.weak_bg_fill, v.strong_text_color(), v.weak_text_color())
    };
    ui.painter().rect(rect, CornerRadius::same(8), fill, Stroke::new(2.0, edge), StrokeKind::Inside);
    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink(24.0)).layout(egui::Layout::top_down(egui::Align::Min)));
    // What the words below need stays free.
    let space = vec2(size.x - 48.0, (size.y - 48.0 - 124.0).min(130.0));
    if space.y > 30.0 {
        let (area, _) = inner.allocate_exact_size(space, Sense::hover());
        picture::draw(inner.painter(), area, r, line, fill, paper);
        inner.add_space(14.0);
    }
    inner.add(egui::Label::new(RichText::new(name(r)).size(34.0).strong().color(head)).selectable(false));
    inner.add(egui::Label::new(RichText::new(meaning(r)).size(15.5).color(text)).selectable(false).wrap());
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

fn set(link: &Link, r: Role) {
    link.work("role", move |_, a| a.call("settings.set", json!({ "role": r })).map(drop));
}

/// The same choice in the settings.
pub fn change(ui: &mut Ui, link: &Link, now: Role) {
    let (other, ask) = match now {
        Role::Client => (Role::Server, t("Tukar jadi Server?", "Make it a Server?")),
        _ => (Role::Client, t("Berhenti berkongsi printer?", "Stop sharing printers?")),
    };
    ui.label(RichText::new(name(now)).strong());
    ui.label(RichText::new(meaning(now)).small().weak());
    let text = if other == Role::Client { t("Tukar kepada Client", "Change to Client") } else { t("Tukar kepada Server", "Change to Server") };
    if style::sure(ui, text, ask) {
        set(link, other);
    }
}
