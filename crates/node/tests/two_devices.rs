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
        Self::with(false).await
    }

    async fn with(tells: bool) -> Self {
        let _ = tracing_subscriber::fmt()
            .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
            .with_test_writer()
            .try_init();
        let dir = tempfile::tempdir().unwrap();
        let paper = Arc::new(VirtualBackend::new(dir.path().join("paper")));
        paper.tells.store(tells, Ordering::SeqCst);
        let host = node(dir.path(), "host", Some(paper.clone()));
        let client = node(dir.path(), "client", None);
        until(|| async { host.call("status", Value::Null).await.unwrap()["addrs"][0].is_string() }).await;
        until(|| async { host.call("host.printers", Value::Null).await.unwrap()[0]["shared"] == true }).await;
        Self { dir, paper, host, client }
    }

    async fn paired() -> Self {
        Self::new().await.pair().await
    }

    async fn pair(self) -> Self {
        let r = self;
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
async fn the_other_device_sees_what_the_driver_allows_and_pins_stay_secret() {
    let r = Rig::paired().await;
    let ask = async |features: Value| {
        let printer = jambatan_engine::printer_id(COLOR_PRINTER);
        let a = json!({ "host_id": r.host.id(), "printer_id": printer, "settings": { "features": features } });
        let v = r.client.call("client.options", a).await.unwrap();
        serde_json::from_value::<jambatan_core::Caps>(v).unwrap()
    };
    let blocked = |c: &jambatan_core::Caps| c.feature("duplex").unwrap().options.iter().filter(|o| o.blocked).count();
    assert_eq!(blocked(&ask(json!({})).await), 0);
    let photo = ask(json!({ "media-type": "3" })).await;
    assert_eq!(blocked(&photo), 2);
    assert_eq!(photo.feature("media-type").unwrap().default.as_deref(), Some("3"));

    let features = json!({ "vendor:UserCode": "Secret.4711", "vendor:Density": "Custom.-3" });
    let id = r.print(&r.pdf("a.pdf", 1, false), json!({ "settings": { "features": features } })).await.unwrap();
    assert!(r.state(&id, JobState::Done).await.warnings.is_empty());
    let printed: Value = serde_json::from_slice(&std::fs::read(r.sheets()[0].join("job.json")).unwrap()).unwrap();
    assert_eq!(printed["settings"]["features"], features);
    let seen = format!("{}{}", r.client.call("client.jobs", Value::Null).await.unwrap(), r.host.call("host.jobs", Value::Null).await.unwrap());
    assert!(seen.contains("Custom.-3") && !seen.contains("4711"));
    // Nor does it stay on either disk once the page is out.
    for dir in ["host", "client"] {
        let out = std::process::Command::new(if cfg!(windows) { "findstr" } else { "grep" })
            .args(if cfg!(windows) { ["/s", "/m", "4711"] } else { ["-r", "-l", "Secret.4711"] })
            .arg(r.dir.path().join(dir).join(if cfg!(windows) { "*" } else { "" }))
            .output()
            .unwrap();
        assert!(out.stdout.is_empty(), "{}", String::from_utf8_lossy(&out.stdout));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn jobs_wait_while_the_host_is_away_and_print_once_when_it_returns() {
    let r = Rig::paired().await;
    let file = r.pdf("a.pdf", 1, false);
    let host_id = r.host.id();
    r.host.cut().await;
    // The host rebuilds its connection by itself, on another port.
    until(|| async { r.link().await != "online" }).await;
    let id = r.print(&file, json!({})).await.unwrap();
    assert!(r.client.my_job(&id).is_some());
    r.state(&id, JobState::Done).await;
    assert_eq!(r.host.id(), host_id);
    assert_eq!(r.sheets().len(), 1);
}

/// A computer that has just started knows its printers later than the network.
#[tokio::test(flavor = "multi_thread")]
async fn a_host_that_is_still_starting_loses_no_job() {
    let r = Rig::paired().await;
    let file = r.pdf("a.pdf", 1, false);
    r.host.cut().await;
    r.paper.trouble.store(1, Ordering::SeqCst);
    r.host.call("host.refresh", Value::Null).await.unwrap();
    until(|| async { r.host.call("host.printers", Value::Null).await.unwrap() == json!([]) }).await;
    until(|| async { r.link().await != "online" }).await;
    let id = r.print(&file, json!({})).await.unwrap();
    until(|| async { r.client.my_job(&id).unwrap().message.contains("not connected") }).await;
    assert_eq!(r.client.my_job(&id).unwrap().state, JobState::Waiting);
    r.paper.trouble.store(0, Ordering::SeqCst);
    r.state(&id, JobState::Done).await;
    assert_eq!(r.sheets().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_list_of_printers_is_never_sent_before_it_is_known() {
    let dir = tempfile::tempdir().unwrap();
    let paper = Arc::new(VirtualBackend::new(dir.path().join("paper")));
    paper.trouble.store(2, Ordering::SeqCst);
    let host = node(dir.path(), "host", Some(paper.clone()));
    let client = node(dir.path(), "client", None);
    until(|| async { host.call("status", Value::Null).await.unwrap()["addrs"][0].is_string() }).await;
    let link = host.call("host.pair_begin", Value::Null).await.unwrap();
    client.call("client.pair", json!({ "target": link["link"] })).await.unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_ne!(client.call("client.hosts", Value::Null).await.unwrap()[0]["link"], "online");
    paper.trouble.store(0, Ordering::SeqCst);
    until(|| async { client.call("client.hosts", Value::Null).await.unwrap()[0]["link"] == "online" }).await;
    assert_eq!(client.hosts()[0].printers.len(), 2);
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

/// The answer to a finished upload gets lost. The client cannot know that the
/// host has the job, so it sends it again, and still one copy comes out.
#[tokio::test(flavor = "multi_thread")]
async fn a_lost_answer_does_not_print_twice() {
    use jambatan_core::proto::*;
    let r = Rig::new().await;
    let link = r.host.call("host.pair_begin", Value::Null).await.unwrap();
    let link = jambatan_core::pairing::PairingLink::parse(link["link"].as_str().unwrap()).unwrap();

    async fn send(s: &mut iroh::endpoint::SendStream, req: &Request) {
        let body = serde_json::to_vec(req).unwrap();
        s.write_all(&(body.len() as u32).to_be_bytes()).await.unwrap();
        s.write_all(&body).await.unwrap();
    }
    async fn recv(r: &mut iroh::endpoint::RecvStream) -> Reply {
        let mut len = [0; 4];
        r.read_exact(&mut len).await.unwrap();
        let mut body = vec![0; u32::from_be_bytes(len) as usize];
        r.read_exact(&mut body).await.unwrap();
        serde_json::from_slice(&body).unwrap()
    }
    let ep = iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
        .relay_mode(iroh::RelayMode::Disabled)
        .bind()
        .await
        .unwrap();
    let mut addr = iroh::EndpointAddr::new(link.host_id.parse().unwrap());
    for a in &link.addrs {
        addr = addr.with_ip_addr(a.parse().unwrap());
    }
    let conn = ep.connect(addr.clone(), ALPN).await.unwrap();
    let (mut s, mut rx) = conn.open_bi().await.unwrap();
    send(&mut s, &Request::Pair { secret: Some(link.secret), device_name: "raw".into(), platform: String::new() }).await;
    assert!(matches!(recv(&mut rx).await, Reply::Paired { status: PairStatus::Accepted }));

    let pdf = make_pdf(1, false);
    let id = new_id();
    let job: Job = serde_json::from_value(json!({
        "id": id, "host_id": "", "printer_id": jambatan_engine::printer_id(COLOR_PRINTER), "format": "pdf",
        "size": pdf.len(), "hash": blake3::hash(&pdf).to_hex().as_str(), "state": "waiting", "created_ms": 1,
    }))
    .unwrap();
    let submit = Request::Submit { job: Box::new(job.clone()), hold: false, tell: false };
    let telling = Request::Submit { job: Box::new(job), hold: false, tell: true };

    // First half only, then the line drops. The host tells what it has.
    let (mut s, mut rx) = conn.open_bi().await.unwrap();
    send(&mut s, &telling).await;
    assert!(matches!(recv(&mut rx).await, Reply::Submit { offset: Some(0), tells: true, .. }));
    s.write_all(&pdf[..200]).await.unwrap();
    tokio::time::sleep(Duration::from_millis(600)).await;
    s.write_all(&pdf[200..300]).await.unwrap();
    assert!(matches!(recv(&mut rx).await, Reply::Received { bytes: 200 | 300 }));
    let stored = r.dir.path().join("host/jobs").join(&id).join("document");
    until(|| async { std::fs::metadata(&stored).is_ok_and(|m| m.len() == 300) }).await;
    conn.close(0u32.into(), b"");

    // The rest, but the line drops before the answer is read.
    let conn = ep.connect(addr.clone(), ALPN).await.unwrap();
    let (mut s, mut rx) = conn.open_bi().await.unwrap();
    send(&mut s, &submit).await;
    let Reply::Submit { offset: Some(300), .. } = recv(&mut rx).await else { panic!("did not resume") };
    s.write_all(&pdf[300..]).await.unwrap();
    until(|| async { r.host.call("host.jobs", Value::Null).await.unwrap()[0]["state"] == "done" }).await;
    conn.close(0u32.into(), b"");

    // Asked again, the host says that it has the job and wants no data.
    let conn = ep.connect(addr, ALPN).await.unwrap();
    let (mut s, mut rx) = conn.open_bi().await.unwrap();
    send(&mut s, &submit).await;
    let Reply::Submit { offset: None, job, .. } = recv(&mut rx).await else { panic!("wants the document again") };
    assert_eq!(job.state, JobState::Done);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(r.sheets().len(), 1);
}

/// The connection is cut again and again while jobs are on their way.
#[tokio::test(flavor = "multi_thread")]
async fn an_unstable_connection_loses_and_repeats_nothing() {
    let r = Rig::paired().await;
    let file = r.dir.path().join("big.pdf");
    let mut pdf = make_pdf(1, false);
    // Something to transfer; readers ignore what follows a comment sign.
    pdf.extend(b"\n%");
    pdf.resize(3_000_000, b'x');
    pdf.extend(make_pdf(1, false).split_off(5));
    std::fs::write(&file, &pdf).unwrap();
    let mut ids = vec![];
    for i in 0..8 {
        ids.push(r.print(&file, json!({ "doc_name": format!("job {i}") })).await.unwrap());
        tokio::time::sleep(Duration::from_millis(37 * i)).await;
        if i % 2 == 0 { &r.client } else { &r.host }.cut().await;
    }
    for id in &ids {
        r.state(id, JobState::Done).await;
    }
    let mut names: Vec<String> = r
        .sheets()
        .iter()
        .map(|s| serde_json::from_slice::<Value>(&std::fs::read(s.join("job.json")).unwrap()).unwrap()["document"].to_string())
        .collect();
    names.sort();
    assert_eq!(names, (0..8).map(|i| format!("\"job {i}\"")).collect::<Vec<_>>());
}

/// The host of real Windows looks by itself only every five minutes, so a job
/// that is taken in just as another one ends must not wait for that.
#[tokio::test(flavor = "multi_thread")]
async fn a_job_that_comes_as_another_one_ends_is_printed_at_once() {
    let r = Rig::with(true).await.pair().await;
    let file = r.pdf("one.pdf", 1, false);
    for after in 0..40 {
        // The second one comes a little later each time, and nothing follows
        // that would set it going.
        let late = async {
            tokio::time::sleep(Duration::from_millis(after)).await;
            r.print(&file, Value::Null).await.unwrap()
        };
        let (a, b) = tokio::join!(r.print(&file, Value::Null), late);
        let start = Instant::now();
        while [a.as_ref().unwrap(), &b].iter().any(|id| r.client.my_job(id).is_none_or(|j| j.state != JobState::Done)) {
            assert!(start.elapsed() < Duration::from_secs(10), "a job waits, {after} ms after the first");
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }
}
