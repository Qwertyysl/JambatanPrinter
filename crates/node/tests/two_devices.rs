//! Two devices on one computer, talking over the real transport.

use jambatan_core::*;
use jambatan_engine::Backend;
use jambatan_engine::virtual_printer::{COLOR_PRINTER, VirtualBackend};
use jambatan_node::{Node, Options};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

struct Rig {
    dir: tempfile::TempDir,
    paper: Arc<VirtualBackend>,
    host: Node,
    client: Node,
}

fn node(dir: &Path, name: &str, backend: Option<Arc<dyn Backend>>) -> Node {
    Node::start(Options { dir: dir.join(name), backend, device_name: name.into(), port: 0, force_offline: true }).unwrap()
}

impl Rig {
    async fn new() -> Self {
        let _ = tracing_subscriber::fmt()
            .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
            .with_test_writer()
            .try_init();
        let dir = tempfile::tempdir().unwrap();
        let paper = Arc::new(VirtualBackend::new(dir.path().join("paper")));
        let host = node(dir.path(), "host", Some(paper.clone()));
        let client = node(dir.path(), "client", None);
        until(|| async { host.call("status", Value::Null).await.unwrap()["addrs"][0].is_string() }).await;
        until(|| async { host.call("host.printers", Value::Null).await.unwrap()[0]["shared"] == true }).await;
        Self { dir, paper, host, client }
    }

    async fn paired() -> Self {
        let r = Self::new().await;
        let link = r.host.call("host.pair_begin", Value::Null).await.unwrap();
        r.client.call("client.pair", json!({ "target": link["link"] })).await.unwrap();
        r.online().await;
        r
    }

    async fn online(&self) {
        until(|| async { self.link().await == "online" }).await;
    }

    async fn link(&self) -> String {
        let h = self.client.call("client.hosts", Value::Null).await.unwrap();
        h[0]["link"].as_str().unwrap_or("none").to_string()
    }

    fn pdf(&self, name: &str, pages: usize, color: bool) -> PathBuf {
        let p = self.dir.path().join(name);
        std::fs::write(&p, make_pdf(pages, color)).unwrap();
        p
    }

    async fn print(&self, file: &Path, extra: Value) -> anyhow::Result<String> {
        let mut a = json!({
            "host_id": self.host.id(),
            "printer_id": jambatan_engine::printer_id(COLOR_PRINTER),
            "path": file,
        });
        for (k, v) in extra.as_object().into_iter().flatten() {
            a[k] = v.clone();
        }
        Ok(self.client.call("client.print", a).await?["id"].as_str().unwrap().to_string())
    }

    async fn state(&self, id: &str, want: JobState) -> Job {
        until(|| async { self.client.my_job(id).is_some_and(|j| j.state == want) }).await;
        self.client.my_job(id).unwrap()
    }

    fn sheets(&self) -> Vec<PathBuf> {
        let mut v: Vec<_> = std::fs::read_dir(self.dir.path().join("paper")).into_iter().flatten().flatten().map(|e| e.path()).collect();
        v.sort();
        v
    }
}

async fn until<F: Future<Output = bool>>(mut f: impl FnMut() -> F) {
    let start = Instant::now();
    while !f().await {
        assert!(start.elapsed() < Duration::from_secs(40), "waited too long");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn make_pdf(pages: usize, color: bool) -> Vec<u8> {
    let mut objs = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        format!("<< /Type /Pages /Kids [{}] /Count {pages} >>", (0..pages).map(|i| format!("{} 0 R", 3 + i * 2)).collect::<Vec<_>>().join(" ")),
    ];
    for i in 0..pages {
        objs.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents {} 0 R >>", 4 + i * 2));
        let c = if color { "1 0 0 rg 72 698 72 72 re f" } else { "0 g 72 698 72 72 re f" };
        objs.push(format!("<< /Length {} >>\nstream\n{c}\nendstream", c.len()));
    }
    let mut out = String::from("%PDF-1.4\n");
    let mut at = vec![];
    for (i, o) in objs.iter().enumerate() {
        at.push(out.len());
        out += &format!("{} 0 obj\n{o}\nendobj\n", i + 1);
    }
    let x = out.len();
    out += &format!("xref\n0 {}\n0000000000 65535 f \n", at.len() + 1);
    for a in &at {
        out += &format!("{a:010} 00000 n \n");
    }
    out += &format!("trailer << /Size {} /Root 1 0 R >>\nstartxref\n{x}\n%%EOF\n", at.len() + 1);
    out.into_bytes()
}

#[tokio::test(flavor = "multi_thread")]
async fn settings_reach_the_driver_unchanged_and_nothing_is_added() {
    let r = Rig::paired().await;
    let file = r.pdf("a.pdf", 2, true);
    // Nothing chosen: the host's own settings must be left alone.
    let id = r.print(&file, json!({})).await.unwrap();
    let j = r.state(&id, JobState::Done).await;
    assert_eq!((j.pages, j.color), (2, true));
    // A custom size, a driver-only feature and black and white.
    let settings = json!({
        "media": { "w_um": 80_000, "h_um": 200_000 },
        "features": { "vendor:ColorTone": "vivid", "color": "mono" },
        "copies": 3,
    });
    let id = r.print(&file, json!({ "settings": settings, "doc_name": "Label" })).await.unwrap();
    let j = r.state(&id, JobState::Done).await;
    assert!(j.warnings.is_empty(), "{:?}", j.warnings);

    let sheets = r.sheets();
    let first: Value = serde_json::from_slice(&std::fs::read(sheets[0].join("job.json")).unwrap()).unwrap();
    assert_eq!(first["settings"], json!({ "scaling": "auto" }));
    let second: Value = serde_json::from_slice(&std::fs::read(sheets[1].join("job.json")).unwrap()).unwrap();
    for k in ["media", "features", "copies"] {
        assert_eq!(second["settings"][k], settings[k]);
    }
    assert_eq!(second["document"], "Label");
    // 80 × 200 mm less 3 mm margins, at 100 dpi.
    let png = std::fs::read(sheets[1].join("page-001.png")).unwrap();
    let size = |at: usize| u32::from_be_bytes(png[at..at + 4].try_into().unwrap());
    assert_eq!((size(16), size(20)), (291, 764));

    // Impossible sizes are refused before anything is sent.
    let e = r.print(&file, json!({ "settings": { "media": { "w_um": 900_000, "h_um": 900_000 } } })).await.unwrap_err();
    assert!(e.to_string().contains("range"), "{e}");
    // Documents do not stay behind.
    until(|| async { !r.dir.path().join("host/jobs").join(&id).join("document").exists() }).await;
    assert!(!r.dir.path().join("client/outbox").join(&id).join("document").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn jobs_wait_while_the_host_is_away_and_print_once_when_it_returns() {
    let r = Rig::paired().await;
    let file = r.pdf("a.pdf", 1, false);
    let host_id = r.host.id();
    r.host.shutdown().await;
    // The host rebuilds its connection by itself, on another port.
    until(|| async { r.link().await != "online" }).await;
    let id = r.print(&file, json!({})).await.unwrap();
    assert!(r.client.my_job(&id).is_some());
    r.state(&id, JobState::Done).await;
    assert_eq!(r.host.id(), host_id);
    assert_eq!(r.sheets().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_owner_decides_who_may_print() {
    let r = Rig::new().await;
    let link = r.host.call("host.pair_begin", Value::Null).await.unwrap()["link"].clone();
    r.host.call("host.pair_end", Value::Null).await.unwrap();
    // The code is no longer valid, so the owner is asked.
    r.client.call("client.pair", json!({ "target": link })).await.unwrap();
    until(|| async { r.link().await == "approval" }).await;
    let pending = r.host.call("host.pending", Value::Null).await.unwrap();
    assert_eq!(pending[0]["name"], "client");
    assert!(r.client.hosts()[0].printers.is_empty());
    r.host.call("host.approve", json!({ "id": pending[0]["id"] })).await.unwrap();
    r.online().await;

    // Rules: black and white only, held, three pages a month.
    let rules = json!({ "force_mono": true, "hold": true, "quota_pages": 3 });
    r.host.call("host.device_set", json!({ "id": r.client.id(), "rules": rules })).await.unwrap();
    let file = r.pdf("a.pdf", 2, true);
    let id = r.print(&file, json!({})).await.unwrap();
    let j = r.state(&id, JobState::Held).await;
    let pin = j.pin.clone().unwrap();
    assert_eq!(j.settings.features["color"], "mono");
    // The host's list never shows the code.
    let jobs = r.host.call("host.jobs", Value::Null).await.unwrap();
    assert!(jobs[0]["pin"].is_null());
    assert!(r.host.call("host.job_release", json!({ "id": id, "pin": "x" })).await.is_err());
    r.host.call("host.job_release", json!({ "id": id, "pin": pin })).await.unwrap();
    r.state(&id, JobState::Done).await;
    let over = r.print(&file, json!({})).await.unwrap();
    assert!(r.state(&over, JobState::Failed).await.message.contains("only 1 of 3"));

    let report = r.host.call("host.report", Value::Null).await.unwrap();
    assert_eq!((report["pages"].as_u64(), report["color_pages"].as_u64()), (Some(2), Some(0)));

    // Printers can be taken away one by one, and the device altogether.
    let p = jambatan_engine::printer_id(COLOR_PRINTER);
    r.host.call("host.share", json!({ "id": p, "on": false })).await.unwrap();
    until(|| async { r.client.hosts()[0].printers.len() == 1 }).await;
    r.host.call("host.revoke", json!({ "id": r.client.id() })).await.unwrap();
    until(|| async { r.link().await == "removed" }).await;
    assert!(r.host.call("host.pending", Value::Null).await.unwrap().as_array().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelling_stops_the_paper() {
    let r = Rig::paired().await;
    r.paper.page_delay_ms.store(100, Ordering::Relaxed);
    let file = r.pdf("a.pdf", 60, false);
    let id = r.print(&file, json!({})).await.unwrap();
    r.state(&id, JobState::Printing).await;
    r.client.call("client.job_cancel", json!({ "id": id })).await.unwrap();
    r.state(&id, JobState::Cancelled).await;
    assert!(std::fs::read_dir(&r.sheets()[0]).unwrap().count() < 40);
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_files_are_refused() {
    let r = Rig::paired().await;
    let bad = r.dir.path().join("x.pdf");
    std::fs::write(&bad, b"MZ this is a program").unwrap();
    assert!(r.print(&bad, json!({})).await.is_err());
    // Looks like a PDF but is not one.
    std::fs::write(&bad, b"%PDF-1.4 nothing here").unwrap();
    let id = r.print(&bad, json!({})).await.unwrap();
    assert!(!r.state(&id, JobState::Failed).await.message.is_empty());
    assert!(r.sheets().is_empty());
}

/// A host that stops in the middle of a page must not print it again by
/// itself, because some paper is already out.
#[tokio::test(flavor = "multi_thread")]
async fn a_crash_while_printing_asks_a_person() {
    let dir = tempfile::tempdir().unwrap();
    let id = new_id();
    let folder = dir.path().join("host/jobs").join(&id);
    let job = json!({
        "id": id, "host_id": "", "printer_id": jambatan_engine::printer_id(COLOR_PRINTER), "format": "pdf",
        "size": 1, "hash": "", "state": "printing", "created_ms": 1, "pages": 1,
    });
    store::write_json(&folder.join("job.json"), &job).unwrap();
    std::fs::write(folder.join("document"), make_pdf(1, false)).unwrap();
    let paper = Arc::new(VirtualBackend::new(dir.path().join("paper")));
    let host = node(dir.path(), "host", Some(paper));
    tokio::time::sleep(Duration::from_secs(2)).await;
    let state = || async { host.call("host.jobs", Value::Null).await.unwrap()[0]["state"].clone() };
    assert_eq!(state().await, "interrupted");
    assert!(!dir.path().join("paper").exists());
    host.call("host.job_retry", json!({ "id": id })).await.unwrap();
    until(|| async { state().await == "done" }).await;
}
