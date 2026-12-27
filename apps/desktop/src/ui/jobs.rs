//! What is printing, what waits, and what went wrong.

use super::{Link, Snap, style};
use crate::lang::t;
use eframe::egui::{Align, Color32, Layout, RichText, Ui};
use jambatan_core::{Job, JobState};
use serde_json::json;

fn state(s: JobState) -> (Color32, &'static str) {
    match s {
        JobState::Waiting => (style::WARN, t("Menunggu komputer printer", "Waiting for the printer's computer")),
        JobState::Sending => (style::WARN, t("Sedang dihantar", "Sending")),
        JobState::Queued => (style::WARN, t("Dalam giliran", "In the queue")),
        JobState::Held => (style::WARN, t("Ditahan, perlu dilepaskan", "Held until released")),
        JobState::Printing => (style::GOOD, t("Sedang dicetak", "Printing")),
        JobState::Done => (style::GOOD, t("Siap", "Done")),
        JobState::Failed => (style::BAD, t("Gagal", "Failed")),
        JobState::Cancelled => (Color32::GRAY, t("Dibatalkan", "Cancelled")),
        JobState::Interrupted => (style::BAD, t("Terhenti. Periksa kertas dahulu.", "Interrupted. Check the paper first.")),
    }
}

/// How long ago, in words.
fn ago(ms: u64) -> String {
    let s = jambatan_core::now_ms().saturating_sub(ms) / 1000;
    let (n, unit) = match s {
        0..60 => return t("baru sahaja", "just now").into(),
        60..3600 => (s / 60, t("minit lalu", "min ago")),
        3600..86_400 => (s / 3600, t("jam lalu", "h ago")),
        _ => (s / 86_400, t("hari lalu", "days ago")),
    };
    format!("{n} {unit}")
}

pub fn show(ui: &mut Ui, link: &Link, snap: &Snap) {
    style::title(ui, t("Kerja cetak", "Print jobs"));
    style::section(ui, t("Dari komputer ini", "From this computer"));
    let mine: Vec<(Job, u64)> =
        snap.my_jobs.iter().filter_map(|v| Some((serde_json::from_value(v.clone()).ok()?, v["sent"].as_u64().unwrap_or(0)))).collect();
    if mine.is_empty() {
        ui.label(RichText::new(t("Tiada.", "None.")).weak());
    }
    for (j, sent) in mine.iter().take(100) {
        style::row(ui, |ui| job(ui, link, j, Some(*sent)));
    }
    style::section(ui, t("Di printer komputer ini", "On this computer's printers"));
    if snap.host_jobs.is_empty() {
        ui.label(RichText::new(t("Tiada.", "None.")).weak());
    }
    for j in snap.host_jobs.iter().take(100) {
        style::row(ui, |ui| job(ui, link, j, None));
    }
}

fn job(ui: &mut Ui, link: &Link, j: &Job, sent: Option<u64>) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.set_max_width(ui.available_width() - 210.0);
            ui.label(RichText::new(&j.doc_name).strong());
            let (c, s) = state(j.state);
            ui.horizontal_wrapped(|ui| {
                style::dot(ui, c);
                ui.label(RichText::new(s).small());
                if j.state == JobState::Sending
                    && let Some(n) = sent.filter(|_| j.size > 0)
                {
                    ui.label(RichText::new(format!("{} %", n * 100 / j.size)).small());
                }
                let mut about = vec![j.printer_name.clone()];
                if sent.is_none() {
                    about.push(j.device_name.clone());
                    about.push(j.user.clone());
                }
                if j.pages > 0 {
                    about.push(match j.pages * j.copies() {
                        1 => t("1 muka", "1 page").into(),
                        n => format!("{n} {}", t("muka", "pages")),
                    });
                }
                about.push(ago(j.created_ms));
                about.retain(|a| !a.is_empty());
                ui.label(RichText::new(about.join(" · ")).weak().small());
            });
            if let Some(p) = j.pin.as_ref().filter(|_| j.state == JobState::Held) {
                ui.label(RichText::new(format!("PIN: {p}")).strong());
            }
            if !j.message.is_empty() {
                ui.label(RichText::new(&j.message).small().color(if j.state == JobState::Failed { style::BAD } else { ui.visuals().text_color() }));
            }
            if !j.warnings.is_empty() {
                let text = format!("{} {}", t("Tidak diterima oleh pemacu printer:", "Not accepted by the printer's driver:"), j.warnings.join("; "));
                ui.label(RichText::new(text).small().color(style::WARN));
            }
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let id = json!({ "id": j.id });
            let pick = |host: &'static str, client: &'static str| if sent.is_none() { host } else { client };
            if matches!(j.state, JobState::Failed | JobState::Interrupted) && ui.button(t("Cetak semula", "Print again")).clicked() {
                link.call(pick("host.job_retry", "client.job_retry"), id.clone());
            }
            if j.state == JobState::Held && style::primary(ui, t("Lepaskan", "Release")).clicked() {
                link.call(pick("host.job_release", "client.job_release"), id.clone());
            }
            if j.state.is_final() || j.state == JobState::Interrupted {
                if ui.button(t("Padam", "Clear")).clicked() {
                    link.call(pick("host.job_discard", "client.job_discard"), id);
                }
            } else if ui.button(t("Batal", "Cancel")).clicked() {
                link.call(pick("host.job_cancel", "client.job_cancel"), id);
            }
        });
    });
}
