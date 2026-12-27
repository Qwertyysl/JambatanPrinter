//! Another program holds the multicast port. In a file of its own, because
//! the port belongs to the whole computer.

use jambatan_engine::virtual_printer::VirtualBackend;
use jambatan_node::{Node, Options};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[tokio::test(flavor = "multi_thread")]
async fn a_link_works_without_multicast() {
    let _v6 = std::net::UdpSocket::bind("[::]:5353");
    let _v4 = std::net::UdpSocket::bind("0.0.0.0:5353");
    let dir = tempfile::tempdir().unwrap();
    let node = |name: &str, host: bool| {
        let backend = host.then(|| Arc::new(VirtualBackend::new(dir.path().join("paper"))) as _);
        Node::start(Options { dir: dir.path().join(name), backend, device_name: name.into(), port: 0, force_offline: true }).unwrap()
    };
    let (host, client) = (node("host", true), node("client", false));
    let link = host.call("host.pair_begin", Value::Null).await.unwrap()["link"].clone();
    client.call("client.pair", json!({ "target": link })).await.unwrap();
    let end = Instant::now() + Duration::from_secs(20);
    while client.call("client.hosts", Value::Null).await.unwrap()[0]["link"] != "online" {
        assert!(Instant::now() < end, "not connected");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let status = host.call("status", Value::Null).await.unwrap();
    assert_eq!(status["online"], true);
    // Windows lets programs share the port anyway.
    if cfg!(target_os = "linux") {
        assert!(status["multicast_error"].as_str().unwrap().contains("multicast"), "{status}");
    }
}
