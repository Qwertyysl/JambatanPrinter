//! Printers of other computers.

use super::choose::Choose;
use super::{Added, Link, Snap, share, style};
use crate::lang::t;
use eframe::egui::{self, Align, Color32, Layout, RichText, Ui};
use jambatan_core::MediaSize;
use jambatan_core::proto::SharedPrinter;
use jambatan_node::{HostStatus, Link as Way};
use serde_json::json;
use std::path::PathBuf;

#[derive(Default)]
pub struct State {
    address: String,
    /// A paper size being typed, in millimetres.
    size: Option<(f64, f64)>,
    /// A file that waits for the user to pick a printer.
    pub file: Option<PathBuf>,
}

impl State {
    #[cfg(windows)]
    pub fn unfinished(&self) -> bool {
        !self.address.is_empty() || self.file.is_some()
    }

    pub fn with(link: &str) -> Self {
        Self { address: if link.starts_with("jambatan://") { link.into() } else { String::new() }, ..Default::default() }
    }
}

pub fn show(ui: &mut Ui, link: &Link, snap: &Snap, state: &mut State, choose: &mut Option<Choose>) {
    style::title(ui, t("Guna printer", "Use a printer"));
    if let Some(f) = &state.file {
        let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mut stop = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("{} “{name}”.", t("Pilih printer untuk", "Choose a printer for"))).strong());
            stop = ui.button(t("Batal", "Cancel")).clicked();
        });
        if stop {
            state.file = None;
        }
    }
    let fresh: Vec<_> = snap.nearby.iter().filter(|n| !n.known).collect();
    if !fresh.is_empty() {
        style::section(ui, t("Dijumpai berdekatan", "Found nearby"));
        for n in fresh {
            style::row(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(if n.name.is_empty() { t("Komputer", "Computer") } else { &n.name }).strong());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if style::primary(ui, t("Sambung", "Connect")).clicked() {
                            link.call("queue.connect", json!({ "target": n.id }));
                        }
                    });
                });
            });
        }
    }
    if !snap.hosts.is_empty() {
        style::section(ui, t("Komputer saya", "My computers"));
    }
    for h in &snap.hosts {
        style::row(ui, |ui| host(ui, link, snap, h, state, choose));
    }
    if snap.hosts.is_empty() && !snap.nearby.iter().any(|n| !n.known) {
        style::section(ui, t("Dijumpai berdekatan", "Found nearby"));
        style::row(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(t("Mencari komputer Server di rangkaian ini…", "Looking for a Server on this network…"));
            });
        });
    }
    style::section(ui, t("Sambung dengan pautan", "Connect with a link"));
    style::row(ui, |ui| {
        ui.label(t(
            "Server tidak muncul di atas? Ia mungkin di rangkaian lain, contohnya LAN dan Wi-Fi yang berasingan. Di komputer Server itu, buka Kongsi printer > Tunjuk kod QR > Salin pautan, kemudian tampal di sini.",
            "A Server is missing above? It may be on another network, for example when cable and Wi-Fi are separate. On that Server, open Share printers > Show QR code > Copy link, and paste it here.",
        ));
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut state.address).hint_text("jambatan://pair/…").desired_width(ui.available_width() - 110.0));
            let ok = !state.address.trim().is_empty();
            if ui.add_enabled(ok, egui::Button::new(t("Sambung", "Connect"))).clicked() {
                let a = std::mem::take(&mut state.address);
                link.call_then("queue.connect", json!({ "target": a.trim() }), t("Sedang menyambung…", "Connecting…"));
            }
        });
    });
}

fn way(h: &HostStatus) -> (Color32, String) {
    let (c, s) = match (h.link, h.via.as_str()) {
        (Way::Online, "local") => (style::GOOD, t("Bersambung di rangkaian ini", "Connected on this network")),
        (Way::Online, "relay") => (style::GOOD, t(
            "Bersambung melalui pelayan perantara. Dokumen besar mungkin lambat.",
            "Connected through a relay. Large documents may be slow.",
        )),
        (Way::Online, _) => (style::GOOD, t("Bersambung terus", "Connected directly")),
        (Way::Connecting, _) => (style::WARN, t("Menyambung…", "Connecting…")),
        (Way::Approval, _) => (style::WARN, t("Tunggu: tekan “Benarkan” di komputer itu", "Waiting: press “Allow” on that computer")),
        (Way::Denied, _) => (style::BAD, t("Komputer itu menolak", "That computer refused")),
        (Way::Removed, _) => (style::BAD, t("Komputer itu telah membuang peranti ini", "That computer removed this device")),
        (Way::Offline, _) => (Color32::GRAY, t(
            "Tidak dapat dihubungi. Semak sama ada komputer itu hidup dan Jambatan di situ menunjukkan “Sedia”. Kerja dihantar apabila ia kembali.",
            "Not reachable. Check that the computer is on and that Jambatan there says “Ready”. Jobs are sent when it returns.",
        )),
    };
    (c, s.into())
}

fn host(ui: &mut Ui, link: &Link, snap: &Snap, h: &HostStatus, state: &mut State, choose: &mut Option<Choose>) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(RichText::new(if h.name.is_empty() { t("Komputer", "Computer") } else { &h.name }).strong());
            let (c, s) = way(h);
            let r = ui
                .horizontal(|ui| {
                    style::dot(ui, c);
                    ui.label(RichText::new(s).small());
                })
                .response;
            if !h.error.is_empty() {
                r.on_hover_text(&h.error);
            }
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if style::sure(ui, t("Buang", "Remove"), t("Buang komputer?", "Remove computer?")) {
                link.call("client.remove_host", json!({ "id": h.id }));
            }
            if matches!(h.link, Way::Denied | Way::Removed) && ui.button(t("Minta lagi", "Ask again")).clicked() {
                link.call("queue.connect", json!({ "target": h.id }));
            }
        });
    });
    for p in &h.printers {
        ui.add_space(6.0);
        printer(ui, link, snap, h, p, state, choose);
    }
}

fn printer(ui: &mut Ui, link: &Link, snap: &Snap, h: &HostStatus, p: &SharedPrinter, state: &mut State, choose: &mut Option<Choose>) {
    let added = snap.queues.iter().find(|q| q.queue.host_id == h.id && q.queue.printer_id == p.info.id);
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(RichText::new(&p.info.name).strong());
            if h.link == Way::Online {
                let (c, s) = share::state_name(p.info.state);
                ui.horizontal(|ui| {
                    style::dot(ui, c);
                    ui.label(RichText::new(s).small());
                });
            }
        });
    });
    ui.horizontal_wrapped(|ui| {
        if let Some(f) = &state.file {
            if style::primary(ui, t("Cetak di sini", "Print here")).clicked() {
                *choose = Some(Choose::print(h, p, f.clone()));
                state.file = None;
            }
            return;
        }
        match added {
            Some(q) => {
                ui.label(
                    RichText::new(format!("{} {}", t("Dalam senarai printer komputer ini:", "On this computer's printer list:"), q.queue.os_name)),
                );
                if style::sure(ui, t("Buang dari komputer ini", "Remove from this computer"), t("Buang?", "Remove?")) {
                    link.call("queue.remove", json!({ "key": q.queue.key }));
                }
            }
            None => {
                let args = json!({ "host_id": h.id, "printer_id": p.info.id });
                if link.is_busy(&format!("queue.add{args}")) {
                    ui.spinner();
                    ui.label(t("Menambah…", "Adding…"));
                } else if style::primary(ui, t("Tambah ke komputer ini", "Add to this computer"))
                    .on_hover_text(t("Selepas ini boleh cetak dari mana-mana program", "Afterwards you can print from any program"))
                    .clicked()
                {
                    link.call_then("queue.add", args, t("Printer ditambah. Cetak dari mana-mana program.", "Printer added. Print from any program."));
                }
                if let Some(e) = snap.refused.get(&jambatan_agent::key(&h.id, &p.info.id)) {
                    ui.add(egui::Label::new(RichText::new(format!("{} {e}", t("Windows tidak menerima printer ini:", "The system did not accept this printer:"))).color(style::BAD)).wrap());
                }
            }
        }
        if ui.button(t("Cetak fail…", "Print a file…")).clicked()
            && let Some(f) = rfd::FileDialog::new().add_filter("PDF, JPEG, PNG", &["pdf", "jpg", "jpeg", "png"]).pick_file()
        {
            *choose = Some(Choose::print(h, p, f));
        }
        if ui.button(t("Tetapan cetak…", "Print settings…")).clicked() {
            *choose = Some(Choose::defaults(h, p));
        }
    });
    let Some(q) = added else { return };
    let busy = link.is_busy("refresh");
    if q.outdated {
        ui.horizontal(|ui| {
            ui.label(RichText::new(t("Tetapan printer di server telah berubah.", "The printer's settings on the server changed.")).color(style::WARN));
            if ui.add_enabled(!busy, egui::Button::new(t("Kemas kini di sini", "Update here"))).clicked() {
                refresh(link, q, None);
            }
        });
    }
    if p.caps.custom_media.is_some() {
        own_sizes(ui, link, q, state, busy);
    }
}

fn refresh(link: &Link, q: &Added, sizes: Option<Vec<MediaSize>>) {
    let args = json!({ "key": q.queue.key, "sizes": sizes });
    link.work("refresh", move |l, a| {
        a.call("queue.refresh", args)?;
        l.note(true, t("Printer dikemas kini. Buka semula program yang hendak mencetak.", "Printer updated. Open the program you print from again."));
        Ok(())
    });
}

/// Windows shows only papers with a name, so the user's own sizes are put on
/// its list.
fn own_sizes(ui: &mut Ui, link: &Link, q: &Added, state: &mut State, busy: bool) {
    egui::CollapsingHeader::new(t("Saiz kertas sendiri untuk semua program", "Own paper sizes for all programs")).id_salt(&q.queue.key).show(ui, |ui| {
        let sizes = &q.queue.sizes;
        for (i, s) in sizes.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(format!("{} × {} mm", s.w_um as f64 / 1000.0, s.h_um as f64 / 1000.0));
                if ui.add_enabled(!busy, egui::Button::new(t("Buang", "Remove"))).clicked() {
                    let rest = sizes.iter().enumerate().filter(|x| x.0 != i).map(|x| x.1.clone()).collect();
                    refresh(link, q, Some(rest));
                }
            });
        }
        ui.horizontal(|ui| {
            let (w, h) = state.size.get_or_insert((80.0, 200.0));
            ui.add(egui::DragValue::new(w).range(1.0..=5000.0).max_decimals(2).suffix(" mm"));
            ui.label("×");
            ui.add(egui::DragValue::new(h).range(1.0..=50_000.0).max_decimals(2).suffix(" mm"));
            if ui.add_enabled(!busy, egui::Button::new(t("Tambah saiz", "Add size"))).clicked() {
                let new = MediaSize::mm(*w, *h);
                if !sizes.contains(&new) {
                    refresh(link, q, Some(sizes.iter().cloned().chain([new]).collect()));
                }
            }
            if busy {
                ui.spinner();
            }
        });
    });
}
