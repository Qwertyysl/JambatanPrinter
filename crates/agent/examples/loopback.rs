//! A sharing computer and a using computer in one program, already paired,
//! for trying the operating system's side of things.
//!
//! `loopback <dir> [add]`: writes the printed pages below `<dir>/paper`. With
//! `add` the printer is also added to this computer.

use jambatan_agent::{Agent, PORT};
use jambatan_engine::virtual_printer::{COLOR_PRINTER, RECEIPT_PRINTER, VirtualBackend};
use jambatan_node::{Node, Options};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .init();
    let dir = PathBuf::from(std::env::args().nth(1).expect("a folder"));
    let node = |name: &str, host: bool| {
        Node::start(Options {
            dir: dir.join(name),
            backend: host.then(|| Arc::new(VirtualBackend::new(dir.join("paper"))) as _),
            device_name: name.into(),
            port: 0,
            force_offline: true,
        })
    };
    let (host, client) = (node("Kaunter", true)?, node("client", false)?);
    while !host.call("status", Value::Null).await?["addrs"][0].is_string() {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let link = host.call("host.pair_begin", Value::Null).await?;
    client.call("client.pair", json!({ "target": link["link"] })).await?;
    while client.hosts()[0].printers.is_empty() {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let agent = Agent::new(client, dir.join("client"))?;
    let server = tokio::spawn({
        let a = agent.clone();
        async move { a.run(PORT).await }
    });
    if std::env::args().nth(2).as_deref() == Some("add") {
        for p in [COLOR_PRINTER, RECEIPT_PRINTER] {
            let a = json!({ "host_id": host.id(), "printer_id": jambatan_engine::printer_id(p) });
            match agent.call("queue.add", a).await {
                Ok(q) if p == COLOR_PRINTER => {
                    println!("added {q}");
                    let own = json!({ "key": q["key"], "sizes": [{ "w_um": 80_000, "h_um": 200_000 }] });
                    // More than once, because Windows tidies up in its own time.
                    for _ in 0..3 {
                        println!("own size {:?}", agent.call("queue.refresh", own.clone()).await);
                    }
                }
                Ok(q) => println!("added {q}"),
                Err(e) => println!("cannot add {p}: {e:#}"),
            }
        }
    }
    println!("ready");
    let mut rev = agent.node().revision();
    let mut last = String::new();
    loop {
        tokio::select! {
            r = rev.changed() => r?,
            _ = tokio::signal::ctrl_c() => break,
        }
        let now = format!("{:?}", agent.node().my_jobs().iter().map(|j| (&j.doc_name, j.state, &j.settings, &j.message)).collect::<Vec<_>>());
        if now != last {
            println!("{now}");
            last = now;
        }
    }
    server.abort();
    Ok(())
}
