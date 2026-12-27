//! A device without a window, for the network tests.
//!
//! `node <dir> <name> host|client`, then one `method {json}` per line on
//! standard input. `host` shares a virtual printer that writes pictures.
//! Set `JAMBATAN_RELAY` to the address of an own relay or to `public`;
//! otherwise the internet is off.

use jambatan_engine::virtual_printer::VirtualBackend;
use jambatan_node::{Node, Options};
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;
use tokio::io::AsyncBufReadExt;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_writer(std::io::stderr)
        .init();
    let a: Vec<String> = std::env::args().collect();
    let dir = PathBuf::from(&a[1]);
    let host = a[3] == "host";
    let relay = std::env::var("JAMBATAN_RELAY").ok();
    let node = Node::start(Options {
        backend: host.then(|| Arc::new(VirtualBackend::new(dir.join("paper"))) as _),
        dir,
        device_name: a[2].clone(),
        port: 47631,
        force_offline: relay.is_none(),
    })?;
    if let Some(r) = relay {
        let s = if r == "public" { json!({ "internet": r }) } else { json!({ "internet": "own", "relay_url": r }) };
        node.call("settings.set", s).await?;
    }
    let start = Instant::now();
    let mut rev = node.revision();
    let mut last = String::new();
    let mut lines = tokio::io::BufReader::new(tokio::io::stdin()).lines();
    loop {
        tokio::select! {
            l = lines.next_line() => {
                let Some(l) = l? else { std::future::pending::<()>().await; unreachable!() };
                let (method, p) = l.split_once(' ').unwrap_or((&l, "null"));
                match node.call(method, serde_json::from_str(p)?).await {
                    Ok(v) => println!("= {v}"),
                    Err(e) => println!("! {e:#}"),
                }
            }
            _ = rev.changed() => {
                let links: Vec<String> = node.hosts().iter().map(|h| format!("{}={:?}/{}", h.name, h.link, h.via)).collect();
                let jobs: Vec<String> = node.my_jobs().iter().map(|j| format!("{}={:?}", j.doc_name, j.state)).collect();
                let now = format!("{} {}", links.join(","), jobs.join(","));
                if !host && now != last {
                    println!("{:.1} {now}", start.elapsed().as_secs_f32());
                    last = now;
                }
            }
        }
    }
}
