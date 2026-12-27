//! For scripts and for trying things without the window.

use crate::background;
use anyhow::{Result, bail, ensure};
use jambatan_node::HostStatus;
use serde_json::{Value, json};

const HELP: &str = "\
Jambatan shares printers with other computers and phones.

  jambatan                         open the window
  jambatan serve                   run in this console
  jambatan status
  jambatan printers                printers of other computers
  jambatan link                    a link that lets one device in
  jambatan pair <link>             use the printers of another computer
  jambatan print <file> [<printer>] [settings as JSON]
  jambatan remove-printers         take all shared printers off this computer's list
  jambatan call <method> [JSON]    any other function";

pub fn run(args: &[&str]) -> Result<()> {
    if matches!(args[0], "help" | "--help" | "-h" | "/?") {
        println!("{HELP}");
        return Ok(());
    }
    let known = ["status", "printers", "link", "pair", "print", "call", "remove-printers"];
    ensure!(known.contains(&args[0]), "unknown command “{}”\n\n{HELP}", args[0]);
    let api = background::ensure()?;
    let show = |v: Value| println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
    match args {
        ["status"] => show(api.call("status", Value::Null)?),
        ["link"] => println!("{}", api.call("host.pair_begin", Value::Null)?["link"].as_str().unwrap_or_default()),
        ["pair", link] => show(api.call("client.pair", json!({ "target": link }))?),
        ["printers"] => {
            for h in api.get::<Vec<HostStatus>>("client.hosts")? {
                for p in &h.printers {
                    println!("{} – {} ({:?})", p.info.name, h.name, h.link);
                }
            }
        }
        ["print", file, rest @ ..] => {
            let hosts = api.get::<Vec<HostStatus>>("client.hosts")?;
            let want = rest.first().copied().unwrap_or_default().to_lowercase();
            let all: Vec<_> = hosts.iter().flat_map(|h| h.printers.iter().map(move |p| (h, p))).collect();
            let hit: Vec<_> = all.iter().filter(|(_, p)| p.info.name.to_lowercase().contains(&want)).collect();
            let (h, p) = match hit[..] {
                [one] => *one,
                [] => bail!("no such printer"),
                _ => bail!("which printer? {}", hit.iter().map(|x| x.1.info.name.as_str()).collect::<Vec<_>>().join(", ")),
            };
            let settings: Value = rest.get(1).map_or(Ok(json!({})), |s| serde_json::from_str(s))?;
            let file = std::path::Path::new(file);
            show(api.print(file, &json!({
                "host_id": h.id, "printer_id": p.info.id, "settings": settings, "user": user(),
                "doc_name": file.file_name().map(|n| n.to_string_lossy()),
            }))?);
        }
        ["remove-printers"] => {
            for q in api.get::<Vec<jambatan_agent::Queue>>("queue.list")? {
                api.call("queue.remove", json!({ "key": q.key }))?;
            }
        }
        ["call", method] => show(api.call(method, Value::Null)?),
        ["call", method, v] => show(api.call(method, serde_json::from_str(v)?)?),
        _ => bail!("{HELP}"),
    }
    Ok(())
}

/// The name written next to a print job.
pub fn user() -> String {
    std::env::var(if cfg!(windows) { "USERNAME" } else { "USER" }).unwrap_or_default()
}
