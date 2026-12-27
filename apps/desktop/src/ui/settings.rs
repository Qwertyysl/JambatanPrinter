//! Settings of this computer.

use super::{Link, Snap, style};
use crate::lang::t;
use eframe::egui::{self, ComboBox, DragValue, RichText, TextEdit, Ui};
use jambatan_node::{Config, Internet, Role};
use serde_json::json;

#[derive(Default)]
pub struct State {
    /// Values that are being changed, and what they were based on.
    draft: Option<(Config, Config)>,
}

impl State {
    #[cfg(windows)]
    pub fn unfinished(&self) -> bool {
        self.draft.as_ref().is_some_and(|(d, base)| d != base)
    }
}

pub fn show(ui: &mut Ui, link: &Link, snap: &Snap, state: &mut State) {
    style::title(ui, t("Tetapan", "Settings"));
    if state.draft.as_ref().is_none_or(|(d, base)| d == base && *base != snap.config) {
        state.draft = Some((snap.config.clone(), snap.config.clone()));
    }
    let server = snap.config.role == Role::Server;
    let Some((c, base)) = &mut state.draft else { return };
    style::row(ui, |ui| super::role::change(ui, link, snap.config.role));
    #[cfg(windows)]
    style::row(ui, |ui| service(ui, link, snap.service));
    style::row(ui, |ui| {
        field(ui, t("Nama komputer ini", "Name of this computer"), |ui| {
            ui.add(TextEdit::singleline(&mut c.device_name).desired_width(260.0));
        });
        field(ui, t("Bahasa", "Language"), |ui| {
            let names = [("", t("Ikut sistem", "As the system")), ("ms", "Bahasa Melayu"), ("en", "English")];
            let now = names.iter().find(|n| n.0 == c.language).map_or("", |n| n.1);
            ComboBox::from_id_salt("language").selected_text(now).show_ui(ui, |ui| {
                for (id, n) in names {
                    ui.selectable_value(&mut c.language, id.into(), n);
                }
            });
        });
        if !server {
            return;
        }
        ui.checkbox(&mut c.keep_awake, t("Jangan biar komputer tidur semasa berkongsi printer", "Keep the computer awake while it shares printers"));
        ui.checkbox(&mut c.hold_all, t("Tahan semua kerja sehingga dilepaskan", "Hold every job until released"));
    });

    style::section(ui, t("Cetak dari rangkaian lain", "Printing from other networks"));
    style::row(ui, |ui| {
        ui.radio_value(&mut c.internet, Internet::Public, t("Hidup, melalui pelayan perantara awam iroh", "On, through iroh's public relays"));
        ui.label(
            RichText::new(t(
                "Pelayan ini percuma, tanpa jaminan sentiasa hidup. Ia tidak boleh membaca dokumen.",
                "These relays are free, without a promise to be always up. They cannot read documents.",
            ))
            .small()
            .weak(),
        );
        ui.radio_value(&mut c.internet, Internet::Own, t("Hidup, melalui pelayan perantara saya sendiri", "On, through my own relay"));
        if c.internet == Internet::Own {
            field(ui, t("Alamat", "Address"), |ui| {
                ui.add(TextEdit::singleline(&mut c.relay_url).hint_text("https://relay.example.com").desired_width(300.0));
            });
            field(ui, t("Kod akses (jika ada)", "Access token (if any)"), |ui| {
                ui.add(TextEdit::singleline(&mut c.relay_token).password(true).desired_width(300.0));
            });
        }
        ui.radio_value(&mut c.internet, Internet::Off, t("Mati, rangkaian yang sama sahaja", "Off, same network only"));
    });

    if server {
        costs(ui, link, c);
    }

    if c != base {
        ui.add_space(8.0);
        let mut undo = false;
        ui.horizontal(|ui| {
            if style::primary(ui, t("Simpan", "Save")).clicked() {
                // Only what was changed here; the rest may have moved on.
                let (new, old) = (json!(c), json!(base));
                let diff: serde_json::Map<_, _> =
                    new.as_object().into_iter().flatten().filter(|(k, v)| old[k.as_str()] != **v).map(|(k, v)| (k.clone(), v.clone())).collect();
                link.call_then("settings.set", diff.into(), t("Tetapan disimpan.", "Settings saved."));
                *base = c.clone();
            }
            undo = ui.button(t("Batal", "Cancel")).clicked();
        });
        if undo {
            state.draft = None;
        }
    }
    ui.add_space(12.0);
    if ui
        .button(t("Salin laporan masalah", "Copy problem report"))
        .on_hover_text(t(
            "Keadaan rangkaian, nama printer dan log. Tiada dokumen atau kata laluan.",
            "The state of the network, printer names and the log. No documents or passwords.",
        ))
        .clicked()
    {
        let ctx = ui.ctx().clone();
        link.work("problems", move |l, a| {
            let r = a.call("problems", json!(null))?;
            ctx.copy_text(r["text"].as_str().unwrap_or_default().to_string());
            l.note(true, t("Laporan disalin. Tampal dalam mesej.", "Report copied. Paste it into a message."));
            Ok(())
        });
    }
    if jambatan_node::update::SUPPORTED {
        style::section(ui, t("Versi", "Version"));
        style::row(ui, |ui| version(ui, link, snap));
    }
}

fn version(ui: &mut Ui, link: &Link, snap: &Snap) {
    ui.horizontal(|ui| {
        ui.label(format!("Jambatan {}", snap.status["version"].as_str().unwrap_or_default()));
        if link.is_busy("look") {
            ui.spinner();
        } else if ui.button(t("Semak versi baharu", "Look for a new version")).clicked() {
            link.work("look", |l, a| {
                let r = a.call("update.check", json!(null))?;
                if r["newer"].is_null() {
                    l.note(true, t("Ini versi terkini.", "This is the latest version."));
                }
                Ok(())
            });
        }
    });
    let mut on = snap.config.check_updates;
    if ui.checkbox(&mut on, t("Semak di GitHub sekali sehari", "Look on GitHub once a day")).changed() {
        link.call("settings.set", json!({ "check_updates": on }));
    }
}

/// Whether Jambatan starts with the computer.
#[cfg(windows)]
fn service(ui: &mut Ui, link: &Link, now: crate::service::Health) {
    use crate::service::Health::*;
    let (color, text) = match now {
        Good => (style::GOOD, t("Hidup, dan bermula sendiri bersama komputer", "On, and starts by itself with the computer")),
        Stopped => (style::BAD, t("Servis Windows terhenti", "The Windows service is stopped")),
        NotAutomatic => (style::WARN, t("Servis Windows tidak akan bermula selepas komputer dihidupkan semula", "The Windows service will not start after a restart of the computer")),
        Missing => (style::WARN, t("Hanya hidup semasa anda log masuk", "Only on while you are logged in")),
    };
    ui.horizontal(|ui| {
        style::dot(ui, color);
        ui.label(text);
    });
    if now == Good {
        ui.label(RichText::new(t("Minimize atau tutup tetingkap ini: Jambatan terus berjalan dari ikon di sebelah jam.", "Minimise or close this window: Jambatan goes on from the icon next to the clock.")).small().weak());
    } else if link.is_busy("service") {
        ui.spinner();
    } else if style::primary(ui, t("Hidupkan dan mula sendiri", "Turn on and start by itself")).clicked() {
        link.work("service", |l, _| {
            crate::service::repair()?;
            l.look_again();
            Ok(())
        });
    }
}

fn costs(ui: &mut Ui, link: &Link, c: &mut Config) {
    style::section(ui, t("Kos dan had", "Cost and limits"));
    style::row(ui, |ui| {
        field(ui, t("Mata wang", "Currency"), |ui| {
            ui.add(TextEdit::singleline(&mut c.currency).desired_width(60.0));
        });
        field(ui, t("Semuka hitam putih", "Black and white page"), |ui| {
            ui.add(DragValue::new(&mut c.cost_mono).range(0.0..=1000.0).speed(0.01).max_decimals(3));
        });
        field(ui, t("Semuka berwarna", "Colour page"), |ui| {
            ui.add(DragValue::new(&mut c.cost_color).range(0.0..=1000.0).speed(0.01).max_decimals(3));
        });
        field(ui, t("Saiz fail paling besar", "Largest file"), |ui| {
            ui.add(DragValue::new(&mut c.max_job_mb).range(1..=4096).suffix(" MB"));
        });
        if ui.button(t("Simpan sejarah cetakan (CSV)…", "Save print history (CSV)…")).clicked()
            && let Some(f) = rfd::FileDialog::new().set_file_name("jambatan.csv").add_filter("CSV", &["csv"]).save_file()
        {
            link.work("report", move |l, a| {
                let r = a.call("host.report", json!({}))?;
                // The mark makes Excel read it as UTF-8.
                std::fs::write(&f, format!("\u{feff}{}", r["csv"].as_str().unwrap_or_default()))?;
                l.note(true, t("Sejarah disimpan.", "History saved."));
                Ok(())
            });
        }
    });
}

fn field(ui: &mut Ui, name: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(egui::vec2(190.0, 28.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.set_min_width(190.0);
            ui.label(name);
        });
        add(ui);
    });
}
