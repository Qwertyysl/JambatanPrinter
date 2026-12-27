//! Makes shared printers look like ordinary printers to this computer.
//!
//! The operating system prints to a small IPP server on 127.0.0.1 whose
//! address never changes. Whatever happens to the network, that printer stays
//! where it is, and the node behind it delivers the job when it can.

pub mod attrs;
mod http;
mod ipp_server;
mod os;

use anyhow::{Context, Result, ensure};
use jambatan_core::{DocFormat, MediaSize, store};
use jambatan_node::{Link, NewJob, Node};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::time::Duration;
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::io::AsyncReadExt;
use tokio::net::TcpListener;

/// Where the operating system finds the printers. Fixed, because queues keep
/// the address for years.
pub const PORT: u16 = 47632;
const FIRST_RAW_PORT: u16 = 47640;

/// A shared printer that was added to this computer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Queue {
    /// Part of the address: short and safe in a URL.
    pub key: String,
    pub host_id: String,
    pub printer_id: String,
    /// Name in the operating system.
    pub os_name: String,
    /// Set when the printer's own driver runs on this computer. It sends
    /// finished printer data to this port.
    #[serde(default)]
    pub raw_port: Option<u16>,
    #[serde(default)]
    pub defaults: attrs::Defaults,
    /// The user's own paper sizes, offered next to the driver's.
    #[serde(default)]
    pub sizes: Vec<MediaSize>,
    /// What the system was told when it last read the printer.
    #[serde(default)]
    pub mark: String,
}

#[derive(Clone)]
pub struct Agent(Arc<Inner>);

pub(crate) struct Inner {
    pub node: Node,
    dir: PathBuf,
    queues: Mutex<Vec<Queue>>,
    raw: Mutex<HashMap<String, tokio::task::JoinHandle<()>>>,
    /// Hosts whose printers are added as soon as they are known, because the
    /// user connected to them for that.
    wanted: Mutex<HashSet<String>>,
    /// Printers that the system did not accept, and why.
    refused: Mutex<HashMap<String, String>>,
    /// Jobs that were announced but whose document has not arrived yet.
    pub open: Mutex<HashMap<i32, ipp_server::OpenJob>>,
    wake: tokio::sync::Notify,
    pub token: String,
    pub started: std::time::Instant,
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Of a printer that is or could be added here.
pub fn key(host: &str, printer: &str) -> String {
    blake3::hash(format!("{host}/{printer}").as_bytes()).to_hex()[..16].to_string()
}

#[derive(Deserialize)]
struct Add {
    host_id: String,
    printer_id: String,
    /// Name to show; empty takes the printer's own.
    #[serde(default)]
    name: String,
    /// Use this driver, which must be installed here, instead of the
    /// system's own IPP support.
    #[serde(default)]
    driver: Option<String>,
}

impl Agent {
    /// `dir` is the node's folder. The token for the local interface is kept
    /// there too.
    pub fn new(node: Node, dir: PathBuf) -> Result<Self> {
        let queues: Vec<Queue> = store::read_json(&dir.join("queues.json"))?.unwrap_or_default();
        let file = dir.join("local-token");
        let token = match std::fs::read_to_string(&file) {
            Ok(t) if t.len() == 64 => t,
            _ => {
                let t: String = jambatan_core::random_bytes::<32>().iter().map(|b| format!("{b:02x}")).collect();
                store::write_atomic(&file, t.as_bytes())?;
                t
            }
        };
        node.set_borrowed(queues.iter().map(|q| q.os_name.clone()).collect());
        Ok(Self(Arc::new(Inner {
            node,
            dir,
            queues: Mutex::new(queues),
            raw: Mutex::default(),
            wanted: Mutex::default(),
            refused: Mutex::default(),
            open: Mutex::default(),
            wake: tokio::sync::Notify::new(),
            token,
            started: std::time::Instant::now(),
        })))
    }

    /// Opens the local ports and serves until the program ends.
    pub async fn run(&self, port: u16) -> Result<()> {
        let listener = bind(port).await?;
        for q in lock(&self.0.queues).clone() {
            self.0.listen_raw(&q);
            // Printers added by 0.1.1 do not have it. The spooler may start
            // after this program.
            #[cfg(windows)]
            if q.raw_port.is_none() {
                tokio::spawn(async move {
                    for _ in 0..6 {
                        if os::spool_first(&q).await {
                            break;
                        }
                        tokio::time::sleep(std::time::Duration::from_secs(10)).await;
                    }
                });
            }
        }
        tokio::select! {
            r = http::serve(self.clone(), listener) => r,
            _ = self.0.add_wanted() => unreachable!("never ends"),
        }
    }

    pub fn node(&self) -> &Node {
        &self.0.node
    }

    /// The methods of the node, and those about printers added to this
    /// computer.
    pub async fn call(&self, method: &str, p: Value) -> Result<Value> {
        let n = &self.0;
        Ok(match method {
            "queue.list" => {
                let all = lock(&n.queues).clone();
                let list = all.into_iter().map(|q| {
                    // Still usable, but the system shows old values.
                    let outdated = q.raw_port.is_none() && n.offer(&q).is_ok_and(|o| o.mark() != q.mark);
                    let mut v = serde_json::to_value(q)?;
                    v["outdated"] = outdated.into();
                    Ok(v)
                });
                Value::Array(list.collect::<Result<_>>()?)
            }
            "queue.refresh" => {
                let sizes = p.get("sizes").filter(|s| !s.is_null()).map(|s| serde_json::from_value(s.clone())).transpose()?;
                serde_json::to_value(n.refresh(p["key"].as_str().context("wrong arguments")?, sizes).await?)?
            }
            // Like `client.pair`, and puts the printers on this computer's list.
            "queue.connect" => {
                let r = n.node.call("client.pair", p).await?;
                lock(&n.refused).clear();
                lock(&n.wanted).insert(r["id"].as_str().context("wrong answer")?.to_string());
                n.wake.notify_one();
                r
            }
            // By address: what the system said when it did not accept a printer.
            "queue.refused" => json!(*lock(&n.refused)),
            "queue.add" => serde_json::to_value(n.add(serde_json::from_value(p)?).await?)?,
            "queue.remove" => {
                n.remove(p["key"].as_str().context("wrong arguments")?).await?;
                Value::Null
            }
            "queue.drivers" => json!(os::drivers().await?),
            "client.remove_host" => {
                let id = p["id"].as_str().context("wrong arguments")?.to_string();
                let gone: Vec<Queue> = lock(&n.queues).iter().filter(|q| q.host_id == id).cloned().collect();
                for q in gone {
                    if let Err(e) = n.remove(&q.key).await {
                        tracing::warn!("cannot remove {}: {e:#}", q.os_name);
                    }
                }
                n.node.call(method, p).await?
            }
            _ => n.node.call(method, p).await?,
        })
    }
}

async fn bind(port: u16) -> Result<TcpListener> {
    let mut tries = 0;
    loop {
        match TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await {
            // The program that ran before may still be closing.
            Err(_) if port != 0 && tries < 30 => tries += 1,
            r => return r.with_context(|| format!("port {port} on this computer is used by another program")),
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

impl Inner {
    pub fn queue(&self, key: &str) -> Option<Queue> {
        lock(&self.queues).iter().find(|q| q.key == key).cloned()
    }

    pub fn offer(&self, q: &Queue) -> Result<attrs::Offer> {
        let hosts = self.node.hosts();
        let host = hosts.iter().find(|h| h.id == q.host_id).context("the host was removed")?;
        let p = host.printers.iter().find(|p| p.info.id == q.printer_id).context("this printer is no longer shared")?;
        Ok(attrs::Offer::new(&p.caps, &host.defaults.get(&q.printer_id).cloned().unwrap_or_default(), &q.sizes))
    }

    fn save(&self, change: impl FnOnce(&mut Vec<Queue>)) -> Result<()> {
        let mut q = lock(&self.queues);
        change(&mut q);
        self.node.set_borrowed(q.iter().map(|q| q.os_name.clone()).collect());
        store::write_json(&self.dir.join("queues.json"), &*q)
    }

    async fn add_wanted(self: &Arc<Self>) {
        let mut changes = self.node.revision();
        loop {
            tokio::select! {
                _ = changes.changed() => {}
                _ = self.wake.notified() => {}
            }
            let wanted = lock(&self.wanted).clone();
            for h in self.node.hosts() {
                if !wanted.contains(&h.id) || h.link != Link::Online || h.printers.is_empty() {
                    continue;
                }
                // The host may still be asking a driver what its printer can do.
                if h.printers.iter().all(|p| !p.caps.media.is_empty()) {
                    lock(&self.wanted).remove(&h.id);
                }
                for p in h.printers {
                    let key = key(&h.id, &p.info.id);
                    if p.caps.media.is_empty() || self.queue(&key).is_some() || lock(&self.refused).contains_key(&key) {
                        continue;
                    }
                    let a = Add { host_id: h.id.clone(), printer_id: p.info.id, name: String::new(), driver: None };
                    if let Err(e) = self.add(a).await {
                        tracing::warn!("{} was not added to this computer: {e:#}", p.info.name);
                    }
                }
            }
        }
    }

    /// Adds a printer to the system and remembers what went wrong.
    async fn add(self: &Arc<Self>, a: Add) -> Result<Queue> {
        let key = key(&a.host_id, &a.printer_id);
        let result = self.try_add(a).await;
        match &result {
            Ok(_) => drop(lock(&self.refused).remove(&key)),
            Err(e) => drop(lock(&self.refused).insert(key, format!("{e:#}"))),
        }
        self.node.touch();
        result
    }

    async fn try_add(self: &Arc<Self>, a: Add) -> Result<Queue> {
        let hosts = self.node.hosts();
        let host = hosts.iter().find(|h| h.id == a.host_id).context("this computer is not in the list")?;
        let printer = host.printers.iter().find(|p| p.info.id == a.printer_id).context("this printer is no longer shared")?;
        let name = if a.name.trim().is_empty() { format!("{} ({})", printer.info.name, host.name) } else { a.name.trim().to_string() };
        // Characters that printing systems do not accept in a name.
        let name: String = name.chars().map(|c| if matches!(c, '\\' | ',' | '!' | '"' | '/') || c.is_control() { ' ' } else { c }).take(200).collect();
        let key = key(&a.host_id, &a.printer_id);
        if let Some(old) = self.queue(&key) {
            self.remove(&old.key).await?;
        }
        let raw_port = a.driver.as_ref().map(|_| {
            let used: Vec<u16> = lock(&self.queues).iter().filter_map(|q| q.raw_port).collect();
            (FIRST_RAW_PORT..).find(|p| !used.contains(p)).expect("fewer than 17000 printers")
        });
        let q = Queue { key, host_id: a.host_id, printer_id: a.printer_id, os_name: name, raw_port, defaults: Default::default(), sizes: vec![], mark: String::new() };
        let q = self.offered(q)?;
        // Known before the system asks what the printer can do.
        self.save(|l| l.push(q.clone()))?;
        self.listen_raw(&q);
        if let Err(e) = os::add(&q, a.driver.as_deref()).await {
            self.forget(&q.key)?;
            return Err(e);
        }
        Ok(q)
    }

    fn offered(&self, q: Queue) -> Result<Queue> {
        let o = self.offer(&q)?;
        Ok(Queue { defaults: o.defaults(), mark: o.mark(), ..q })
    }

    /// Makes the system read the printer anew, after the host's settings or
    /// the user's own paper sizes changed.
    async fn refresh(&self, key: &str, sizes: Option<Vec<MediaSize>>) -> Result<Queue> {
        let old = self.queue(key).context("this printer was not added here")?;
        let mut q = old.clone();
        if let Some(s) = sizes {
            let hosts = self.node.hosts();
            let printer = hosts.iter().filter(|h| h.id == q.host_id).flat_map(|h| &h.printers).find(|p| p.info.id == q.printer_id);
            let printer = printer.context("this printer is no longer shared")?;
            if let Some(problem) = s.iter().find_map(|s| printer.caps.media_problem(s)) {
                anyhow::bail!(problem);
            }
            anyhow::ensure!(s.len() <= 50, "too many paper sizes");
            q.sizes = s;
        }
        let q = self.offered(q)?;
        let put = |new: Queue| self.save(|l| l.iter_mut().filter(|x| x.key == key).for_each(|x| *x = new.clone()));
        put(q.clone())?;
        if q.raw_port.is_none()
            && let Err(e) = os::refresh(&q).await
        {
            put(old)?;
            return Err(e);
        }
        Ok(q)
    }

    async fn remove(&self, key: &str) -> Result<()> {
        let q = self.queue(key).context("this printer was not added here")?;
        os::remove(&q).await?;
        self.forget(key)
    }

    fn forget(&self, key: &str) -> Result<()> {
        if let Some(t) = lock(&self.raw).remove(key) {
            t.abort();
        }
        self.save(|l| l.retain(|q| q.key != key))
    }

    pub fn temp_file(&self) -> Result<PathBuf> {
        let dir = self.dir.join("incoming");
        std::fs::create_dir_all(&dir)?;
        Ok(dir.join(jambatan_core::new_id()))
    }

    /// Accepts what a printer driver on this computer sends.
    fn listen_raw(self: &Arc<Self>, q: &Queue) {
        let Some(port) = q.raw_port else { return };
        let (n, q) = (self.clone(), q.clone());
        let key = q.key.clone();
        let task = tokio::spawn(async move {
            let listener = loop {
                match bind(port).await {
                    Ok(l) => break l,
                    Err(e) => tracing::warn!("{e:#}"),
                }
                tokio::time::sleep(std::time::Duration::from_secs(10)).await;
            };
            while let Ok((mut s, _)) = listener.accept().await {
                let (n, q) = (n.clone(), q.clone());
                tokio::spawn(async move {
                    if let Err(e) = n.take_raw(&q, &mut s).await {
                        tracing::warn!("raw job for {} failed: {e:#}", q.os_name);
                    }
                });
            }
        });
        lock(&self.raw).insert(key, task);
    }

    async fn take_raw(&self, q: &Queue, s: &mut tokio::net::TcpStream) -> Result<()> {
        let path = self.temp_file()?;
        let r = async {
            let mut file = tokio::fs::File::create(&path).await?;
            let mut limited = s.take(4 << 30);
            let size = tokio::io::copy(&mut limited, &mut file).await?;
            file.sync_all().await?;
            // Some port monitors connect only to see whether anyone is there.
            if size == 0 {
                return Ok(());
            }
            let (name, user) = pjl_names(&path);
            self.node
                .submit(NewJob {
                    id: None,
                    host_id: q.host_id.clone(),
                    printer_id: q.printer_id.clone(),
                    path: path.clone(),
                    format: Some(DocFormat::Raw),
                    doc_name: name.unwrap_or_else(|| "Document".into()),
                    user: user.unwrap_or_default(),
                    settings: Default::default(),
                    complete: false,
                    hold: false,
                })
                .await
                .map(drop)
        }
        .await;
        let _ = std::fs::remove_file(&path);
        r
    }
}

/// Many drivers write the document name into a PJL header.
fn pjl_names(path: &std::path::Path) -> (Option<String>, Option<String>) {
    let mut head = vec![0u8; 4096];
    let n = std::fs::File::open(path).and_then(|mut f| std::io::Read::read(&mut f, &mut head)).unwrap_or(0);
    let text = String::from_utf8_lossy(&head[..n]);
    let find = |keys: &[&str]| {
        text.lines().filter(|l| l.starts_with("@PJL")).find_map(|l| {
            let upper = l.to_ascii_uppercase();
            keys.iter().any(|k| upper.contains(k)).then(|| l.split('"').nth(1).map(str::to_string)).flatten()
        })
    };
    (find(&["JOB NAME", "SET JOBNAME", "DOCNAME"]), find(&["SET USERNAME"]))
}

pub(crate) fn check_loopback(host: Option<&str>) -> Result<()> {
    let name = host.unwrap_or("localhost");
    let name = name.rsplit_once(':').map_or(name, |(h, p)| if p.chars().all(|c| c.is_ascii_digit()) { h } else { name });
    ensure!(matches!(name, "127.0.0.1" | "localhost" | "[::1]"), "only for programs on this computer");
    Ok(())
}
