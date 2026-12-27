//! Printer drivers that hang or crash must not take the others with them.

use jambatan_core::{DocFormat, Settings};
use jambatan_engine::isolated::Isolated;
use jambatan_engine::virtual_printer::{COLOR_PRINTER, CRASHING_PRINTER, HANGING_PRINTER};
use jambatan_engine::{Backend, Cancelled, PrintRequest};
use jambatan_node::{Node, Options};
use serde_json::{Value, json};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

fn drivers(paper: &Path) -> Isolated {
    std::fs::create_dir_all(paper).unwrap();
    std::fs::write(paper.join("faults"), "").unwrap();
    let paper = paper.to_path_buf();
    let mut b = Isolated::new(move || {
        let mut c = Command::new(env!("CARGO_BIN_EXE_jambatan"));
        c.args(["driver", "unused", "user"]).env("JAMBATAN_VIRTUAL", &paper);
        c
    });
    b.patience = Duration::from_secs(3);
    b
}

fn picture(dir: &Path) -> std::path::PathBuf {
    let file = dir.join("a.png");
    let icon = include_bytes!("../assets/icon.png");
    std::fs::write(&file, icon).unwrap();
    file
}

#[test]
fn a_bad_driver_is_an_error_and_the_next_question_is_answered() {
    let dir = tempfile::tempdir().unwrap();
    let b = drivers(&dir.path().join("paper"));
    assert_eq!(b.list().unwrap().len(), 4);
    let started = Instant::now();
    assert!(b.caps(HANGING_PRINTER).unwrap_err().to_string().contains("did not answer"));
    assert!(started.elapsed() < Duration::from_secs(8));
    assert!(b.caps(CRASHING_PRINTER).unwrap_err().to_string().contains("crashed"));
    assert!(b.caps("nobody").unwrap_err().to_string().contains("no such printer"));
    assert!(!b.caps(COLOR_PRINTER).unwrap().media.is_empty());
}

#[test]
fn printing_can_be_cancelled_and_goes_on_after_that() {
    let dir = tempfile::tempdir().unwrap();
    let b = drivers(&dir.path().join("paper"));
    let file = picture(dir.path());
    let settings = Settings::default();
    let print = |stop: bool| {
        b.print(&PrintRequest {
            printer: COLOR_PRINTER,
            document: &file,
            format: DocFormat::Png,
            doc_name: "a",
            settings: &settings,
            preset: None,
            output: None,
            cancelled: &AtomicBool::new(stop),
        })
    };
    assert_eq!(print(false).unwrap().spool_id, Some(1));
    // Either it was stopped in time or it was done already.
    if let Err(e) = print(true) {
        assert!(e.is::<Cancelled>(), "{e:#}");
    }
    assert!(print(false).unwrap().spool_id > Some(1));
}

async fn ask(n: &Node, method: &str, args: Value) -> Value {
    n.call(method, args).await.unwrap()
}

async fn until(what: &str, seconds: u64, mut test: impl AsyncFnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(seconds);
    while !test().await {
        assert!(Instant::now() < end, "still waiting: {what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn other_printers_are_shared_and_print() {
    let dir = tempfile::tempdir().unwrap();
    let node = |name: &str, backend: Option<Arc<dyn Backend>>| {
        Node::start(Options { dir: dir.path().join(name), backend, device_name: name.into(), port: 0, force_offline: true }).unwrap()
    };
    let mut slow = drivers(&dir.path().join("paper"));
    // Longer than the whole test may take.
    slow.patience = Duration::from_secs(15);
    let host = node("host", Some(Arc::new(slow)));
    let client = node("client", None);

    until("all names", 5, async || ask(&host, "host.printers", Value::Null).await.as_array().unwrap().len() == 4).await;
    let of = |v: &Value, name: &str| v.as_array().unwrap().iter().find(|p| p["name"] == name).unwrap().clone();
    until("settings of the good one and the crash", 10, async || {
        let all = ask(&host, "host.printers", Value::Null).await;
        !of(&all, COLOR_PRINTER)["caps"]["media"].as_array().unwrap().is_empty()
            && of(&all, CRASHING_PRINTER)["problem"].as_str().unwrap().contains("crashed")
    })
    .await;

    let link = ask(&host, "host.pair_begin", Value::Null).await["link"].clone();
    ask(&client, "client.pair", json!({ "target": link })).await;
    until("the second device", 15, async || ask(&client, "client.hosts", Value::Null).await[0]["link"] == "online").await;
    let id = jambatan_engine::printer_id(COLOR_PRINTER);
    let job = json!({ "host_id": host.id(), "printer_id": id, "path": picture(dir.path()) });
    ask(&client, "client.print", job).await;
    until("the paper", 15, async || dir.path().join("paper/0001/page-001.png").exists()).await;
    let report = ask(&host, "problems", Value::Null).await["text"].as_str().unwrap().to_string();
    assert!(report.contains(HANGING_PRINTER) && !report.contains(link.as_str().unwrap()));
}
