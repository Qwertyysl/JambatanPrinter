//! What this computer shares, and with whom.

use super::{Link, Snap, device, style};
use crate::lang::t;
use base64::Engine;
use eframe::egui::{self, Align, Color32, Layout, RichText, Ui};
use jambatan_core::PrinterState;
use jambatan_node::{Device, Hosted};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct State {
    /// The invitation that is open now, and until when.
    invite: Arc<Mutex<Option<(String, Instant)>>>,
    names: BTreeMap<String, String>,
}

pub fn state_name(s: PrinterState) -> (Color32, &'static str) {
    match s {
        PrinterState::Ready => (style::GOOD, t("Sedia", "Ready")),
        PrinterState::Printing => (style::GOOD, t("Sedang mencetak", "Printing")),
        PrinterState::Offline => (style::BAD, t("Printer tidak bersambung", "Printer is offline")),
        PrinterState::PaperOut => (style::WARN, t("Kertas habis", "Out of paper")),
        PrinterState::PaperJam => (style::BAD, t("Kertas tersekat", "Paper jam")),
        PrinterState::Paused => (style::WARN, t("Dijeda", "Paused")),
        PrinterState::Attention => (style::WARN, t("Perlu diperiksa", "Needs attention")),
        PrinterState::Unknown => (Color32::GRAY, t("Status tidak diketahui", "State unknown")),
    }
}

pub fn show(ui: &mut Ui, link: &Link, snap: &Snap, state: &mut State) {
    style::title(ui, t("Kongsi printer", "Share printers"));
    for p in &snap.pending {
        style::row(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new(format!("{} {}", p.name, t("mahu guna printer anda", "wants to use your printers"))).strong());
                    ui.label(RichText::new(platform(&p.platform)).weak().small());
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if style::primary(ui, t("Benarkan", "Allow")).clicked() {
                        link.call("host.approve", json!({ "id": p.id }));
                    }
                    if ui.button(t("Tolak", "Refuse")).clicked() {
                        link.call("host.deny", json!({ "id": p.id }));
                    }
                });
            });
        });
    }
    style::section(ui, t("Printer di komputer ini", "Printers on this computer"));
    let trouble = snap.status["printers_error"].as_str().unwrap_or_default();
    if !trouble.is_empty() {
        style::row(ui, |ui| {
            ui.label(RichText::new(t("Senarai printer tidak dapat dibaca.", "The list of printers cannot be read.")).color(style::BAD));
            ui.label(RichText::new(trouble).small().weak());
        });
    } else if snap.printers.is_empty() && snap.status["printers_read"] != true {
        style::row(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(t("Mencari printer…", "Looking for printers…"));
            });
        });
    } else if snap.printers.is_empty() {
        style::row(ui, |ui| {
            ui.label(t(
                "Belum ada printer. Pasang printer di komputer ini seperti biasa; ia akan muncul di sini.",
                "No printers yet. Install the printer on this computer as usual and it appears here.",
            ));
        });
    }
    for p in &snap.printers {
        style::row(ui, |ui| printer(ui, link, p, state));
    }

    style::section(ui, t("Tambah peranti", "Add a device"));
    style::row(ui, |ui| invitation(ui, link, snap, state));

    style::section(ui, t("Peranti yang dibenarkan", "Allowed devices"));
    if snap.devices.is_empty() {
        ui.label(RichText::new(t("Belum ada.", "None yet.")).weak());
    }
    for v in &snap.devices {
        if let Some(d) = device(v) {
            style::row(ui, |ui| allowed(ui, link, snap, v, d, state));
        }
    }
}

fn printer(ui: &mut Ui, link: &Link, p: &Hosted, state: &mut State) {
    let i = &p.info;
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(RichText::new(&i.name).strong());
            let (color, text) = state_name(i.state);
            ui.horizontal(|ui| {
                style::dot(ui, color);
                ui.label(RichText::new(text).small());
                if !i.model.is_empty() && i.model != i.name {
                    ui.label(RichText::new(&i.model).small().weak());
                }
            });
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let mut on = p.shared;
            if !p.shareable {
                ui.label(RichText::new(t("tidak boleh dikongsi", "cannot be shared")).weak());
            } else if ui.checkbox(&mut on, t("Dikongsi", "Shared")).changed() {
                link.call("host.share", json!({ "id": i.id, "on": on }));
            }
        });
    });
    if !p.problem.is_empty() {
        ui.label(
            RichText::new(t(
                "Pemacu printer ini tidak menjawab, jadi tetapannya belum dapat dibaca. Jambatan akan cuba lagi.",
                "The driver of this printer does not answer, so its settings are not known yet. Jambatan tries again.",
            ))
            .color(style::WARN),
        );
        ui.label(RichText::new(&p.problem).small().weak());
    }
    if !p.shared || !cfg!(windows) {
        return;
    }
    egui::CollapsingHeader::new(t("Tetapan siap dari pemacu printer", "Ready-made settings from the printer's driver")).id_salt(&i.id).show(ui, |ui| {
        ui.label(
            RichText::new(t(
                "Pilih dalam tetingkap tetapan asal printer dan simpan dengan nama. Peranti lain boleh memilihnya semasa mencetak.",
                "Choose in the printer's own settings window and save it under a name. Other devices can pick it when printing.",
            ))
            .weak()
            .small(),
        );
        for s in &p.caps.presets {
            ui.horizontal(|ui| {
                ui.label(&s.name);
                if style::sure(ui, t("Buang", "Remove"), t("Buang?", "Remove?")) {
                    link.call("host.preset_remove", json!({ "id": s.id }));
                }
            });
        }
        ui.horizontal(|ui| {
            let name = state.names.entry(i.id.clone()).or_default();
            ui.add(egui::TextEdit::singleline(name).hint_text(t("Nama, contoh: Label 80 mm", "Name, for example: Label 80 mm")).desired_width(230.0));
            let ready = !name.trim().is_empty() && !link.is_busy("preset");
            if ui.add_enabled(ready, egui::Button::new(t("Pilih tetapan…", "Choose settings…"))).clicked() {
                let (id, printer, name) = (i.id.clone(), i.name.clone(), std::mem::take(name));
                link.work("preset", move |l, a| {
                    let own = jambatan_engine::system_backend(&crate::api::user_dir().join("driver"), false);
                    if let Some(d) = own.edit_settings(&printer, None, 0)? {
                        let data = base64::prelude::BASE64_STANDARD.encode(d);
                        a.call("host.preset_add", json!({ "printer_id": id, "name": name, "data": data }))?;
                        l.note(true, t("Tetapan disimpan.", "Settings saved."));
                    }
                    Ok(())
                });
            }
        });
    });
}

fn invitation(ui: &mut Ui, link: &Link, snap: &Snap, state: &State) {
    // A copy: the button below closes the invitation while this still shows it.
    let open = super::lock(&state.invite).clone().filter(|i| i.1 > Instant::now());
    let Some((text, until)) = &open else {
        ui.label(t(
            "Kod QR untuk telefon, pautan untuk komputer lain.",
            "A QR code for a phone, a link for another computer.",
        ));
        if style::primary(ui, t("Tunjuk kod QR", "Show QR code")).clicked() {
            let invite = state.invite.clone();
            link.work("invite", move |_, a| {
                let v = a.call("host.pair_begin", Value::Null)?;
                let text = v["link"].as_str().unwrap_or_default().to_string();
                *super::lock(&invite) = Some((text, Instant::now() + Duration::from_secs(600)));
                Ok(())
            });
        }
        return;
    };
    ui.ctx().request_repaint_after(Duration::from_secs(5));
    ui.horizontal_top(|ui| {
        qr(ui, text);
        ui.add_space(10.0);
        ui.vertical(|ui| {
            ui.label(RichText::new(t("Telefon Android", "Android phone")).strong());
            ui.label(t("Buka aplikasi Jambatan, tekan “Imbas kod QR”.", "Open the Jambatan app and tap “Scan QR code”."));
            ui.add_space(6.0);
            ui.label(RichText::new(t("Komputer lain", "Another computer")).strong());
            ui.label(format!(
                "{} “{}”, {}",
                t("Di rangkaian yang sama: pilih", "On the same network: choose"),
                snap.config.device_name,
                t("di halaman Guna printer. Di rangkaian lain: tampal pautan ini.", "on its Use a printer page. Elsewhere: paste this link."),
            ));
            ui.horizontal(|ui| {
                if ui.button(t("Salin pautan", "Copy link")).clicked() {
                    ui.ctx().copy_text(text.clone());
                    link.note(true, t("Pautan disalin.", "Link copied."));
                }
                if ui.button(t("Tutup", "Close")).clicked() {
                    link.call("host.pair_end", Value::Null);
                    *super::lock(&state.invite) = None;
                }
            });
            let left = until.saturating_duration_since(Instant::now()).as_secs().div_ceil(60);
            ui.label(
                RichText::new(format!(
                    "{} {left} {}",
                    t("Untuk satu peranti sahaja, sah", "For one device only, valid for"),
                    t("minit lagi.", "more minutes."),
                ))
                .weak()
                .small(),
            );
        });
    });
}

fn qr(ui: &mut Ui, text: &str) {
    let Ok(code) = qrcode::QrCode::with_error_correction_level(text, qrcode::EcLevel::L) else { return };
    let n = code.width();
    let side = 210.0;
    let (r, _) = ui.allocate_exact_size(egui::vec2(side, side), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(r, 6.0, Color32::WHITE);
    let k = side / (n + 6) as f32;
    for (i, c) in code.to_colors().into_iter().enumerate() {
        if c == qrcode::Color::Dark {
            let at = r.min + egui::vec2(((i % n) + 3) as f32 * k, ((i / n) + 3) as f32 * k);
            // A little overlap, so that no light lines show between dots.
            p.rect_filled(egui::Rect::from_min_size(at, egui::vec2(k + 0.3, k + 0.3)), 0.0, Color32::BLACK);
        }
    }
}

pub fn platform(p: &str) -> &'static str {
    match p {
        "android" => "Android",
        "windows" => "Windows",
        "linux" => "Linux",
        "macos" => "macOS",
        _ => "",
    }
}

fn allowed(ui: &mut Ui, link: &Link, snap: &Snap, v: &Value, d: Device, state: &mut State) {
    ui.horizontal(|ui| {
        let online = v["online"] == true;
        style::dot(ui, if online { style::GOOD } else { Color32::GRAY });
        ui.label(RichText::new(&d.name).strong());
        ui.label(RichText::new(platform(&d.platform)).weak().small());
        ui.label(RichText::new(if online { t("bersambung", "connected") } else { t("tidak bersambung", "not connected") }).weak().small());
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if style::sure(ui, t("Buang", "Remove"), t("Buang peranti?", "Remove device?")) {
                link.call("host.revoke", json!({ "id": d.id }));
            }
        });
    });
    egui::CollapsingHeader::new(t("Had dan peraturan", "Limits and rules")).id_salt(&d.id).show(ui, |ui| {
        let old = d.rules.clone();
        let mut r = d.rules;
        ui.horizontal(|ui| {
            ui.label(t("Nama", "Name"));
            let name = state.names.entry(d.id.clone()).or_insert_with(|| d.name.clone());
            if ui.text_edit_singleline(name).lost_focus() && *name != d.name && !name.trim().is_empty() {
                link.call("host.device_set", json!({ "id": d.id, "name": name }));
            }
        });
        limit(ui, &mut r.quota_pages, t("Had muka surat sebulan", "Pages per month"), 100);
        if r.quota_pages.is_some() {
            ui.label(RichText::new(format!("{} {}", t("Diguna bulan ini:", "Used this month:"), v["pages_used"])).weak().small());
        }
        limit(ui, &mut r.max_pages, t("Had muka surat setiap kerja", "Pages per job"), 20);
        ui.checkbox(&mut r.force_mono, t("Hitam putih sahaja", "Black and white only"));
        ui.checkbox(&mut r.force_duplex, t("Sentiasa dua belah", "Always two-sided"));
        ui.checkbox(&mut r.hold, t("Tahan kerja sehingga dilepaskan di sini atau dengan PIN", "Hold jobs until released here or with a PIN"));
        ui.checkbox(&mut r.allow_raw, t("Benarkan data terus dari driver peranti itu", "Accept data straight from a driver on that device"));
        let mut some = r.printers.is_some();
        if ui.checkbox(&mut some, t("Printer tertentu sahaja", "Only some printers")).changed() {
            r.printers = some.then(|| snap.printers.iter().filter(|p| p.shared).map(|p| p.info.id.clone()).collect());
        }
        if let Some(list) = &mut r.printers {
            for p in snap.printers.iter().filter(|p| p.shared) {
                let mut on = list.contains(&p.info.id);
                if ui.checkbox(&mut on, &p.info.name).changed() {
                    if on { list.push(p.info.id.clone()) } else { list.retain(|x| *x != p.info.id) }
                }
            }
        }
        if r != old {
            link.call("host.device_set", json!({ "id": d.id, "rules": r }));
        }
    });
}

fn limit(ui: &mut Ui, v: &mut Option<u32>, name: &str, first: u32) {
    ui.horizontal(|ui| {
        let mut on = v.is_some();
        if ui.checkbox(&mut on, name).changed() {
            *v = on.then_some(first);
        }
        if let Some(n) = v {
            ui.add(egui::DragValue::new(n).range(0..=1_000_000).update_while_editing(false));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_puts_the_qr_code_away_and_the_window_goes_on() {
        let ctx = egui::Context::default();
        let link = Link::new(&ctx);
        // As if it was being asked already: there is no program here to ask.
        super::super::lock(&link.busy).push("host.pair_endnull".into());
        let state = State::default();
        *super::super::lock(&state.invite) = Some(("jambatan://pair/x".into(), Instant::now() + Duration::from_secs(600)));
        let invite = state.invite.clone();
        let (done, finished) = std::sync::mpsc::channel();
        // In a thread of its own, because this once waited for itself forever.
        std::thread::spawn(move || {
            let mut close = None;
            for frame in 0..4 {
                let mut input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(960.0, 660.0))), ..Default::default() };
                if let Some(pos) = close {
                    input.events.push(egui::Event::PointerMoved(pos));
                    if frame > 1 {
                        input.events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: frame == 2, modifiers: Default::default() });
                    }
                }
                let mut out = ctx.run_ui(input, |ui| invitation(ui, &link, &Snap::default(), &state));
                out.textures_delta.clear();
                close = close.or_else(|| out.shapes.iter().find_map(|s| where_it_says(&s.shape, &["Tutup", "Close"])));
            }
            done.send(close.is_some()).unwrap();
        });
        assert_eq!(finished.recv_timeout(Duration::from_secs(20)), Ok(true), "the window hangs or has no button");
        assert!(super::super::lock(&invite).is_none());
    }

    fn where_it_says(s: &egui::Shape, words: &[&str]) -> Option<egui::Pos2> {
        match s {
            egui::Shape::Text(t) if words.contains(&t.galley.text()) => Some(t.visual_bounding_rect().center()),
            egui::Shape::Vec(v) => v.iter().find_map(|s| where_it_says(s, words)),
            _ => None,
        }
    }
}
