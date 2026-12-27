//! The printing system asks about a job all the time, also while its document
//! is still being taken in. Windows cancels a job that is not known then.

use ipp::attribute::IppAttribute;
use ipp::model::{DelimiterTag, IppVersion, Operation, StatusCode};
use ipp::parser::IppParser;
use ipp::request::IppRequestResponse;
use ipp::value::IppValue;
use jambatan_agent::Agent;
use jambatan_core::JobState;
use jambatan_engine::virtual_printer::{COLOR_PRINTER, VirtualBackend};
use jambatan_node::{Node, Options};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn until<F: Future<Output = bool>>(mut f: impl FnMut() -> F) {
    let start = Instant::now();
    while !f().await {
        assert!(start.elapsed() < Duration::from_secs(40), "waited too long");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn ask(port: u16, op: Operation, job: Option<i32>, document: &[u8]) -> (u16, Option<i32>) {
    let version = IppVersion::v2_0();
    let mut r = IppRequestResponse::new_response(version, StatusCode::SuccessfulOk, 1).unwrap();
    r.header_mut().operation_or_status = op as i16;
    let mut add = |n: &str, v: IppValue| r.attributes_mut().add(DelimiterTag::OperationAttributes, IppAttribute::with_name(n, v).unwrap());
    add("printer-uri", IppValue::new_uri("ipp://127.0.0.1/ipp/print/test").unwrap());
    if let Some(no) = job {
        add("job-id", IppValue::Integer(no));
    }
    if op == Operation::SendDocument {
        add("last-document", IppValue::Boolean(true));
    }
    let head = r.to_bytes();
    let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let http = format!(
        "POST /ipp/print/test HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Type: application/ipp\r\nContent-Length: {}\r\n\r\n",
        head.len() + document.len()
    );
    s.write_all(http.as_bytes()).await.unwrap();
    s.write_all(&head).await.unwrap();
    s.write_all(document).await.unwrap();
    let mut answer = vec![];
    s.read_to_end(&mut answer).await.unwrap();
    let body = answer.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
    let r = IppParser::new(std::io::Cursor::new(answer[body..].to_vec())).parse().unwrap();
    let no = r.attributes().first_of(DelimiterTag::JobAttributes).and_then(|g| {
        g.attributes().iter().find(|a| a.name().as_str() == "job-id").and_then(|a| match a.value() {
            IppValue::Integer(i) => Some(*i),
            _ => None,
        })
    });
    (r.header().operation_or_status as u16, no)
}

struct Rig {
    port: u16,
    client: Node,
    _host: Node,
    dir: tempfile::TempDir,
}

/// A host with a printer, and a computer that has this printer as a queue.
async fn rig() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let node = |name: &str, backend| {
        Node::start(Options { dir: dir.path().join(name), backend, device_name: name.into(), port: 0, force_offline: true }).unwrap()
    };
    let paper: Arc<dyn jambatan_engine::Backend> = Arc::new(VirtualBackend::new(dir.path().join("paper")));
    let (host, client) = (node("host", Some(paper)), node("client", None));
    until(|| async { host.call("status", Value::Null).await.unwrap()["addrs"][0].is_string() }).await;
    until(|| async { host.call("host.printers", Value::Null).await.unwrap()[0]["shared"] == true }).await;
    let link = host.call("host.pair_begin", Value::Null).await.unwrap();
    client.call("client.pair", json!({ "target": link["link"] })).await.unwrap();
    until(|| async { !client.hosts().is_empty() && !client.hosts()[0].printers.is_empty() }).await;

    let folder: &Path = &dir.path().join("agent");
    std::fs::create_dir(folder).unwrap();
    let queue = json!([{ "key": "test", "host_id": host.id(), "printer_id": jambatan_engine::printer_id(COLOR_PRINTER), "os_name": "Test" }]);
    std::fs::write(folder.join("queues.json"), queue.to_string()).unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let agent = Agent::new(client.clone(), folder.into()).unwrap();
    tokio::spawn(async move { agent.run(port).await });
    until(|| async { tokio::net::TcpStream::connect(("127.0.0.1", port)).await.is_ok() }).await;
    Rig { port, client, _host: host, dir }
}

/// Long enough that taking it in lasts a while.
fn document() -> Vec<u8> {
    let mut d = b"%PDF-1.4\n".to_vec();
    d.resize(24 << 20, b' ');
    d
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_job_is_known_from_the_first_moment() {
    let r = rig().await;
    let port = r.port;
    let (_, no) = ask(port, Operation::CreateJob, None, &[]).await;
    let sending = tokio::spawn(async move { ask(port, Operation::SendDocument, no, &document()).await });
    let mut asked = 0;
    while !sending.is_finished() {
        assert_eq!(ask(port, Operation::GetJobAttributes, no, &[]).await, (0, no), "after {asked} questions");
        asked += 1;
    }
    assert_eq!(sending.await.unwrap(), (0, no));
    assert_eq!(ask(port, Operation::GetJobAttributes, no, &[]).await, (0, no));
    assert!(asked > 3);
    // An empty last document closes the job; it is not lost by that.
    assert_eq!(ask(port, Operation::SendDocument, no, &[]).await, (0, no));
    assert_ne!(r.client.my_jobs()[0].state, JobState::Cancelled);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_job_can_be_cancelled_while_it_arrives() {
    let r = rig().await;
    let port = r.port;
    let (_, no) = ask(port, Operation::CreateJob, None, &[]).await;
    let sending = tokio::spawn(async move { ask(port, Operation::SendDocument, no, &document()).await });
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert_eq!(ask(port, Operation::CancelJob, no, &[]).await.0, 0);
    sending.await.unwrap();
    until(|| async { r.client.my_jobs().iter().all(|j| j.state == JobState::Cancelled) }).await;
}

/// Many short jobs, one after the other, the way Windows sends them.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_row_of_jobs_arrives_whole() {
    let r = rig().await;
    for _ in 0..40 {
        let (_, no) = ask(r.port, Operation::CreateJob, None, &[]).await;
        assert_eq!(ask(r.port, Operation::SendDocument, no, SMALL).await, (0, no));
        assert_eq!(ask(r.port, Operation::GetJobAttributes, no, &[]).await, (0, no));
    }
    until(|| async { r.client.my_jobs().iter().filter(|j| j.state == JobState::Done).count() == 40 }).await;
    assert_eq!(std::fs::read_dir(r.dir.path().join("paper")).unwrap().count(), 40);
}

const SMALL: &[u8] = b"%PDF-1.4\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >>\nendobj\ntrailer\n<< /Root 1 0 R /Size 4 >>\n%%EOF\n";
