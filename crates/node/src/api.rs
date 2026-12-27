//! One JSON interface for every window: the desktop app, the command line and
//! the Android app all call the same methods.

use crate::config::{Config, Internet, Rules};
use crate::{Inner, NewJob, Node, blocking};
use anyhow::{Context, Result, bail, ensure};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use jambatan_core::*;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

fn args<T: DeserializeOwned>(p: Value) -> Result<T> {
    serde_json::from_value(p).context("wrong arguments")
}

#[derive(Deserialize)]
struct Id {
    id: String,
}

#[derive(Deserialize)]
struct Release {
    id: String,
    #[serde(default)]
    pin: Option<String>,
}

#[derive(Deserialize)]
struct Share {
    id: String,
    on: bool,
}

#[derive(Deserialize)]
struct DeviceSet {
    id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    rules: Option<Rules>,
}

#[derive(Deserialize)]
struct Data {
    printer_id: String,
    #[serde(default)]
    name: String,
    /// Base64.
    data: String,
}

#[derive(Deserialize)]
struct Pair {
    target: String,
}

#[derive(Deserialize)]
struct Defaults {
    host_id: String,
    printer_id: String,
    settings: Settings,
}

#[derive(Deserialize)]
struct Print {
    host_id: String,
    printer_id: String,
    path: PathBuf,
    #[serde(default)]
    doc_name: String,
    #[serde(default)]
    user: String,
    #[serde(default)]
    settings: Settings,
    #[serde(default)]
    complete: bool,
    #[serde(default)]
    hold: bool,
}

#[derive(Deserialize)]
struct Poll {
    since: u64,
    #[serde(default)]
    timeout_ms: u64,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Period {
    from_ms: u64,
    to_ms: u64,
}

impl Node {
    pub async fn call(&self, method: &str, p: Value) -> Result<Value> {
        let n = &self.0;
        // Methods without arguments may be called with `null`.
        let p = if p.is_null() { json!({}) } else { p };
        if method.starts_with("host.") {
            ensure!(n.is_host(), "this device does not share printers");
        }
        Ok(match method {
            "status" => status(n),
            "problems" => json!({ "text": problems(n) }),
            "events.poll" => {
                let a: Poll = args(p)?;
                let mut rev = self.revision();
                let wait = Duration::from_millis(a.timeout_ms.min(60_000));
                let _ = tokio::time::timeout(wait, rev.wait_for(|r| *r != a.since)).await;
                let now = *rev.borrow();
                json!({ "rev": now })
            }
            "net.changed" => {
                n.network_changed().await;
                Value::Null
            }
            "settings.get" => serde_json::to_value(n.cfg.get())?,
            "settings.set" => {
                set_config(n, p)?;
                Value::Null
            }

            "update.state" => serde_json::to_value(crate::lock(&n.update).clone())?,
            "update.check" => {
                crate::update::look(n).await?;
                serde_json::to_value(crate::lock(&n.update).clone())?
            }
            "update.fetch" => json!({ "path": crate::update::load(n).await? }),
            "host.printers" => serde_json::to_value(n.hosted())?,
            "host.refresh" => {
                n.refresh_printers();
                Value::Null
            }
            "host.share" => {
                let a: Share = args(p)?;
                n.cfg.change(|c| c.shared.insert(a.id, a.on));
                n.printers_shared_changed();
                Value::Null
            }
            "host.defaults_set" => {
                let a: Data = args(p)?;
                let data = BASE64_STANDARD.decode(a.data)?;
                let (b, name) = printer(n, &a.printer_id)?;
                let changed = blocking(move || b.set_defaults(&name, &data)).await?;
                if changed {
                    n.refresh_printers();
                }
                json!({ "changed": changed })
            }
            "host.preset_add" => {
                let a: Data = args(p)?;
                ensure!(!a.name.trim().is_empty(), "the preset needs a name");
                printer(n, &a.printer_id)?;
                json!({ "id": n.preset_add(&a.printer_id, &a.name, &BASE64_STANDARD.decode(a.data)?)? })
            }
            "host.preset_remove" => {
                n.preset_remove(&args::<Id>(p)?.id);
                Value::Null
            }
            "host.pair_begin" => {
                let l = n.pair_begin().await?;
                json!({ "link": l.to_link(), "name": l.name, "minutes": 10 })
            }
            "host.pair_end" => {
                n.pair_end();
                Value::Null
            }
            "host.pending" => serde_json::to_value(n.pending())?,
            "host.approve" => {
                n.approve(&args::<Id>(p)?.id)?;
                Value::Null
            }
            "host.deny" => {
                n.deny(&args::<Id>(p)?.id);
                Value::Null
            }
            "host.devices" => Value::Array(
                n.devices
                    .get()
                    .into_iter()
                    .map(|d| {
                        let mut v = serde_json::to_value(&d)?;
                        v["online"] = n.device_online(&d.id).into();
                        v["pages_used"] = n.pages_used(&d.id).into();
                        Ok(v)
                    })
                    .collect::<Result<_>>()?,
            ),
            "host.device_set" => {
                let a: DeviceSet = args(p)?;
                n.devices.change(|d| {
                    let d = d.iter_mut().find(|d| d.id == a.id).context("no such device")?;
                    if let Some(name) = a.name {
                        d.name = crate::clean_name(&name);
                    }
                    if let Some(r) = a.rules {
                        d.rules = r;
                    }
                    anyhow::Ok(())
                })?;
                n.printers_shared_changed();
                Value::Null
            }
            "host.revoke" => {
                n.revoke(&args::<Id>(p)?.id);
                Value::Null
            }
            "host.jobs" => serde_json::to_value(n.host_jobs())?,
            "host.job_cancel" => {
                n.job_cancel(&args::<Id>(p)?.id, None).await?;
                Value::Null
            }
            "host.job_release" => {
                let a: Release = args(p)?;
                n.job_release(&a.id, None, a.pin.as_deref())?;
                Value::Null
            }
            "host.job_retry" => {
                n.job_retry(&args::<Id>(p)?.id, None)?;
                Value::Null
            }
            "host.job_discard" => {
                n.job_discard(&args::<Id>(p)?.id)?;
                Value::Null
            }
            "host.report" => report(n, args(p)?)?,

            "client.nearby" => serde_json::to_value(n.nearby())?,
            "client.pair" => json!({ "id": n.pair(&args::<Pair>(p)?.target)? }),
            "client.hosts" => serde_json::to_value(n.host_list())?,
            "client.remove_host" => {
                n.remove_host(&args::<Id>(p)?.id);
                Value::Null
            }
            "client.defaults_set" => {
                let a: Defaults = args(p)?;
                n.set_defaults(&a.host_id, &a.printer_id, a.settings);
                Value::Null
            }
            "client.options" => {
                let a: Defaults = args(p)?;
                serde_json::to_value(n.printer_options(&a.host_id, &a.printer_id, a.settings).await?)?
            }
            "client.print" => {
                let a: Print = args(p)?;
                let doc_name = if a.doc_name.trim().is_empty() {
                    a.path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default()
                } else {
                    a.doc_name
                };
                let job = n
                    .submit(NewJob {
                        id: None,
                        host_id: a.host_id,
                        printer_id: a.printer_id,
                        path: a.path,
                        format: None,
                        doc_name,
                        user: a.user,
                        settings: a.settings,
                        complete: a.complete,
                        hold: a.hold,
                    })
                    .await?;
                serde_json::to_value(job)?
            }
            "client.jobs" => Value::Array(
                n.my_jobs()
                    .into_iter()
                    .map(|(j, sent)| {
                        let mut v = serde_json::to_value(j)?;
                        v["sent"] = sent.into();
                        Ok(v)
                    })
                    .collect::<Result<_>>()?,
            ),
            "client.job_cancel" => {
                n.my_cancel(&args::<Id>(p)?.id)?;
                Value::Null
            }
            "client.job_retry" => {
                n.my_retry(&args::<Id>(p)?.id).await?;
                Value::Null
            }
            "client.job_release" => {
                n.my_release(&args::<Id>(p)?.id).await?;
                Value::Null
            }
            "client.job_discard" => {
                n.my_discard(&args::<Id>(p)?.id)?;
                Value::Null
            }
            other => bail!("unknown method “{other}”"),
        })
    }
}

fn status(n: &Inner) -> Value {
    let (relay, addrs) = n.reachable_at();
    let (listed, no_printers) = n.list_state();
    json!({
        "id": n.id(),
        "name": n.cfg.read(|c| c.device_name.clone()),
        "version": env!("CARGO_PKG_VERSION"),
        "is_host": n.is_host(),
        "online": n.endpoint().is_some(),
        "relay": relay,
        "addrs": addrs,
        "error": crate::lock(&n.net_error).clone(),
        "multicast_error": crate::lock(&n.multicast_error).clone(),
        "printers_read": listed,
        "printers_error": no_printers,
        "pending": n.pending().len(),
    })
}

/// What someone needs to know to help. Goes nowhere by itself.
fn problems(n: &Inner) -> String {
    let mut text = format!("{:#}\n", status(n));
    for p in n.hosted() {
        let i = &p.info;
        text += &format!(
            "{} | {} | {} | {:?} | {} papers, {} settings | {}\n",
            i.name, i.model, i.connection, i.state, p.caps.media.len(), p.caps.features.len(), p.problem
        );
    }
    let log = std::fs::read(n.dir.join("jambatan.log")).unwrap_or_default();
    text + &String::from_utf8_lossy(&log[log.len().saturating_sub(16 << 10)..])
}

fn printer(n: &Inner, id: &str) -> Result<(Arc<dyn jambatan_engine::Backend>, String)> {
    let p = n.hosted().into_iter().find(|p| p.info.id == id).context("no such printer")?;
    Ok((n.backend.clone().context("no printing system")?, p.info.name))
}

/// Changes only the given fields.
fn set_config(n: &Inner, p: Value) -> Result<()> {
    let old = n.cfg.get();
    let mut v = serde_json::to_value(&old)?;
    for (k, new) in p.as_object().context("wrong arguments")? {
        ensure!(v.get(k).is_some(), "unknown setting “{k}”");
        v[k] = new.clone();
    }
    let mut new: Config = args(v)?;
    new.device_name = crate::clean_name(&new.device_name);
    ensure!(!new.device_name.is_empty(), "the name must not be empty");
    ensure!((1..=4096).contains(&new.max_job_mb), "the size limit must be between 1 and 4096 MB");
    if new.internet == Internet::Own {
        let url = new.relay_url.trim();
        ensure!(url.starts_with("https://") || url.starts_with("http://"), "the relay address must start with https://");
        url.parse::<iroh::RelayUrl>().context("the relay address is not valid")?;
    }
    let net = |c: &Config| (c.internet, c.relay_url.clone(), c.relay_token.clone());
    let restart = net(&old) != net(&new);
    n.cfg.change(|c| *c = new);
    if restart {
        n.net_restart.notify_one();
    }
    n.printers_shared_changed();
    Ok(())
}

fn report(n: &Inner, p: Period) -> Result<Value> {
    let to = if p.to_ms == 0 { u64::MAX } else { p.to_ms };
    let rows: Vec<HistoryEntry> = n.history().into_iter().filter(|h| (p.from_ms..=to).contains(&h.at_ms)).collect();
    let mut csv = String::from("time_ms,printer,device,user,document,pages,colour,state,cost\n");
    for h in &rows {
        let state = serde_json::to_value(h.state)?;
        let fields = [
            h.at_ms.to_string(),
            cell(&h.printer_name),
            cell(&h.device_name),
            cell(&h.user),
            cell(&h.doc_name),
            h.pages.to_string(),
            if h.color { "yes" } else { "no" }.into(),
            state.as_str().unwrap_or_default().into(),
            format!("{:.2}", h.cost),
        ];
        csv.push_str(&fields.join(","));
        csv.push('\n');
    }
    Ok(json!({
        "rows": rows,
        "pages": rows.iter().map(|h| h.pages as u64).sum::<u64>(),
        "color_pages": rows.iter().filter(|h| h.color).map(|h| h.pages as u64).sum::<u64>(),
        "cost": rows.iter().map(|h| h.cost).sum::<f64>(),
        "csv": csv,
    }))
}

/// Quotes a cell. Names come from other people, and a spreadsheet would run a
/// cell that starts like a formula.
fn cell(s: &str) -> String {
    let guard = if s.starts_with(['=', '+', '-', '@', '\t', '\r']) { "'" } else { "" };
    format!("\"{guard}{}\"", s.replace('"', "\"\""))
}

#[cfg(test)]
mod tests {
    use super::cell;

    #[test]
    fn report_cells_cannot_become_formulas() {
        assert_eq!(cell("=1+1"), "\"'=1+1\"");
        assert_eq!(cell("a \"b\", c"), "\"a \"\"b\"\", c\"");
    }
}
