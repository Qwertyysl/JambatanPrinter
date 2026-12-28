//! Using side: stays connected to every known host and delivers jobs from an
//! outbox, so that a job is never lost because the network was away.

use crate::config::Host;
use crate::{Inner, Node, blocking, clean_name, host, lock, wire};
use anyhow::{Context, Result, bail, ensure};
use iroh::address_lookup::EndpointInfo;
use iroh::endpoint::Connection;
use iroh::{EndpointAddr, EndpointId, TransportAddr};
use jambatan_core::pairing::PairingLink;
use jambatan_core::proto::*;
use jambatan_core::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::sync::Notify;

const OUTBOX: &str = "outbox";
const KEEP_RECORDS: u64 = 7 * 24 * 3600 * 1000;

/// A job this device has sent or is going to send.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Item {
    job: Job,
    #[serde(default)]
    hold: bool,
    /// Cancelled here; the host still has to be told.
    #[serde(default)]
    cancel: bool,
    /// The host's own time stamp of the last news, to ignore older news.
    #[serde(default)]
    news_ms: u64,
    #[serde(skip)]
    sent: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Link {
    #[default]
    Connecting,
    Online,
    /// Waiting for the owner to approve this device.
    Approval,
    Denied,
    /// The owner removed this device.
    Removed,
    Offline,
}

#[derive(Clone, Default)]
struct Live {
    link: Link,
    error: String,
    conn: Option<Connection>,
    /// Try to connect now.
    wake: Arc<Notify>,
    /// Something is in the outbox.
    work: Arc<Notify>,
    /// The host announced another address while it was connected.
    moved: Arc<Notify>,
}

#[derive(Clone, Debug, Default)]
struct Near {
    addr: Option<EndpointAddr>,
    name: Option<String>,
    asked: bool,
    /// We already tried to replace a relayed connection by this address.
    tried: bool,
}

pub struct ClientState {
    items: Mutex<BTreeMap<String, Item>>,
    live: Mutex<HashMap<String, Live>>,
    near: Mutex<HashMap<String, Near>>,
}

/// A host as shown to the user.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HostStatus {
    pub id: String,
    pub name: String,
    pub paired: bool,
    pub link: Link,
    /// `local`, `internet` or `relay` while online.
    pub via: String,
    pub error: String,
    pub last_seen_ms: u64,
    pub printers: Vec<SharedPrinter>,
    pub defaults: BTreeMap<String, Settings>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Nearby {
    pub id: String,
    pub name: String,
    pub known: bool,
}

pub struct NewJob {
    /// Chosen by the caller, or `None` for a new one.
    pub id: Option<String>,
    pub host_id: String,
    pub printer_id: String,
    /// The document. It is copied; the caller keeps the original.
    pub path: PathBuf,
    /// `None`: recognise it by its content.
    pub format: Option<DocFormat>,
    pub doc_name: String,
    pub user: String,
    pub settings: Settings,
    /// The settings are all there is; this device's standing choices for the
    /// printer are already in them or were taken out by the user.
    pub complete: bool,
    pub hold: bool,
}

impl ClientState {
    pub fn load(dir: &Path) -> Self {
        let mut items = BTreeMap::new();
        for e in std::fs::read_dir(dir.join(OUTBOX)).into_iter().flatten().flatten() {
            match store::read_json::<Item>(&e.path().join("item.json")) {
                Ok(Some(mut i)) => {
                    if i.job.state == JobState::Sending {
                        i.job.state = JobState::Waiting;
                    }
                    items.insert(i.job.id.clone(), i);
                }
                // A crash before the job was accepted from the user.
                _ => drop(std::fs::remove_dir_all(e.path())),
            }
        }
        Self { items: Mutex::new(items), live: Mutex::default(), near: Mutex::default() }
    }

    pub fn wake_all(&self) {
        for l in lock(&self.live).values() {
            l.wake.notify_one();
        }
    }
}

pub fn start(n: &Arc<Inner>) {
    for h in n.hosts.get() {
        spawn_host(n, &h.id);
    }
    let n = n.clone();
    tokio::spawn(async move {
        loop {
            let old: Vec<String> = lock(&n.client.items)
                .values()
                .filter(|i| i.job.state.is_final() && now_ms().saturating_sub(i.job.updated_ms) > KEEP_RECORDS)
                .map(|i| i.job.id.clone())
                .collect();
            for id in old {
                n.forget(&id);
            }
            tokio::time::sleep(Duration::from_secs(3600)).await;
        }
    });
}

/// A host announced itself on the local network.
pub fn seen(n: &Arc<Inner>, info: &EndpointInfo) {
    tracing::debug!(id = %info.endpoint_id.fmt_short(), addrs = ?info.to_endpoint_addr().addrs, "announced");
    let id = info.endpoint_id.to_string();
    if id == n.id() {
        return;
    }
    let addr = info.to_endpoint_addr();
    {
        let mut near = lock(&n.client.near);
        let e = near.entry(id.clone()).or_default();
        if e.addr.as_ref() == Some(&addr) {
            return;
        }
        e.addr = Some(addr);
        e.tried = false;
    }
    if let Some(l) = lock(&n.client.live).get(&id) {
        if l.link == Link::Online {
            l.moved.notify_one();
        } else {
            l.wake.notify_one();
        }
    }
    n.touch();
}

/// The hosts on this network now.
pub fn near(n: &Inner) -> HashSet<String> {
    lock(&n.client.near).keys().cloned().collect()
}

pub fn gone(n: &Arc<Inner>, id: &str) {
    if lock(&n.client.near).remove(id).is_some() {
        n.touch();
    }
}

fn spawn_host(n: &Arc<Inner>, id: &str) {
    let mut live = lock(&n.client.live);
    if live.contains_key(id) {
        return;
    }
    live.insert(id.to_string(), Live::default());
    drop(live);
    tokio::spawn(keep_connected(n.clone(), id.to_string()));
}

/// Runs until the user removes the host. Gives up on nothing else.
async fn keep_connected(n: Arc<Inner>, id: String) {
    let mut wait = 1u64;
    while let Some(host) = n.host_record(&id) {
        let Some((wake, work)) = lock(&n.client.live).get(&id).map(|l| (l.wake.clone(), l.work.clone())) else { break };
        let started = Instant::now();
        let end = session(&n, &host, &work).await;
        n.set_link(&id, |l| {
            l.conn = None;
            if matches!(l.link, Link::Online | Link::Connecting | Link::Approval) {
                l.link = Link::Offline;
            }
            l.error = end.as_ref().err().map(|e| format!("{e:#}")).unwrap_or_default();
        });
        tracing::debug!(host = host.name, "session ended: {:?}", end.err());
        let link = lock(&n.client.live).get(&id).map(|l| l.link);
        let pause = match link {
            None => break,
            Some(Link::Denied | Link::Removed) => 60,
            Some(_) => {
                if started.elapsed() > Duration::from_secs(20) {
                    wait = 1;
                }
                let w = wait;
                wait = (wait * 2).min(30);
                w
            }
        };
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(pause)) => {}
            _ = wake.notified() => wait = 1,
        }
    }
    lock(&n.client.live).remove(&id);
}

async fn session(n: &Arc<Inner>, host: &Host, work: &Arc<Notify>) -> Result<()> {
    let id = host.id.clone();
    let eid: EndpointId = id.parse().context("bad host id")?;
    let mut net = n.net.subscribe();
    let ep = {
        let ready = tokio::time::timeout(Duration::from_secs(60), net.wait_for(|e| e.is_some()));
        ready.await.context("no network")??.clone().expect("just checked")
    };
    n.set_link(&id, |l| {
        // After a failure it stays "not reachable" until it is, instead of
        // promising something every few seconds.
        if l.link != Link::Approval && l.error.is_empty() {
            l.link = Link::Connecting;
        }
    });
    let mut addr = EndpointAddr::new(eid);
    for a in &host.addrs {
        if let Ok(a) = a.parse() {
            addr = addr.with_ip_addr(a);
        }
    }
    if !n.force_offline
        && let Some(Ok(r)) = host.relay.as_ref().map(|r| r.parse())
    {
        addr = addr.with_relay_url(r);
    }
    if let Some(near) = lock(&n.client.near).get(&id).and_then(|n| n.addr.clone()) {
        addr = addr.with_addrs(near.addrs);
    }
    let conn = tokio::time::timeout(Duration::from_secs(10), ep.connect(addr, ALPN)).await.context("cannot be reached")??;
    let _hang_up = HangUp(conn.clone());

    let mut asking = host.asking;
    let mut secret = host.secret.clone();
    loop {
        let device_name = n.cfg.read(|c| c.device_name.clone());
        let hello = Request::Hello {
            device_name: device_name.clone(),
            platform: std::env::consts::OS.into(),
            version: env!("CARGO_PKG_VERSION").into(),
        };
        let Reply::Hello(h) = wire::ask(&conn, &hello).await? else { bail!("unexpected answer") };
        n.change_host(&id, |r| {
            host::remember(r, &h);
            if h.paired {
                r.paired = true;
                r.asking = false;
                r.secret = None;
            }
        });
        if h.paired {
            break;
        }
        if !asking {
            n.change_host(&id, |r| r.paired = false);
            n.set_link(&id, |l| l.link = Link::Removed);
            return Ok(());
        }
        let pair = Request::Pair { secret: secret.take(), device_name, platform: std::env::consts::OS.into() };
        match wire::ask(&conn, &pair).await? {
            Reply::Paired { status: PairStatus::Accepted } => continue,
            Reply::Paired { status: PairStatus::Pending } => {
                n.change_host(&id, |r| r.secret = None);
                n.set_link(&id, |l| l.link = Link::Approval);
                tokio::time::sleep(Duration::from_secs(2)).await;
                asking = n.host_record(&id).context("removed")?.asking;
            }
            _ => {
                n.change_host(&id, |r| r.asking = false);
                n.set_link(&id, |l| l.link = Link::Denied);
                return Ok(());
            }
        }
    }

    // Subscribe first and read the lists after, so that no news falls in
    // between.
    let (mut s, mut events) = conn.open_bi().await?;
    wire::send(&mut s, &Request::Watch).await?;
    s.finish()?;
    refresh(n, &id, &conn).await?;
    let Reply::Jobs { jobs } = wire::ask(&conn, &Request::Jobs).await? else { bail!("unexpected answer") };
    n.sync_jobs(&id, jobs);
    n.set_link(&id, |l| {
        l.link = Link::Online;
        l.conn = Some(conn.clone());
        l.error.clear();
    });
    tracing::info!(host = host.name, "connected");

    let _sender = AbortOnDrop(tokio::spawn(deliver(n.clone(), id.clone(), conn.clone(), work.clone())));
    // Hearing the host does not prove that it hears us. A host that announces
    // another address has probably left the old one, so it gets less time.
    let moved = lock(&n.client.live).get(&id).context("removed")?.moved.clone();
    let _pulse = AbortOnDrop(tokio::spawn({
        let conn = conn.clone();
        async move {
            loop {
                let hurry = tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(3)) => false,
                    _ = moved.notified() => true,
                };
                let limit = async {
                    if !hurry {
                        tokio::select! {
                            _ = tokio::time::sleep(Duration::from_secs(8)) => return,
                            _ = moved.notified() => {}
                        }
                    }
                    tokio::time::sleep(Duration::from_secs(2)).await;
                };
                let alive = tokio::select! {
                    r = wire::ask(&conn, &Request::Ping) => r.is_ok(),
                    _ = limit => false,
                };
                if !alive {
                    conn.close(0u32.into(), b"silent");
                    return;
                }
            }
        }
    }));
    // Frames must be read in one go, so reading lives in its own task.
    let (tx, mut rx) = tokio::sync::mpsc::channel(64);
    let _reader = AbortOnDrop(tokio::spawn(async move {
        while let Ok(e) = wire::recv::<Event>(&mut events).await {
            if tx.send(e).await.is_err() {
                break;
            }
        }
    }));
    loop {
        match tokio::time::timeout(Duration::from_secs(6), rx.recv()).await.context("connection lost")? {
            Some(Event::PrintersChanged) => refresh(n, &id, &conn).await?,
            Some(Event::Job { job }) => n.apply(&id, *job),
            Some(_) => {
                if via(&conn) == "relay" && n.found_shortcut(&id) {
                    n.set_link(&id, |l| l.wake.notify_one());
                    bail!("the host is nearby now");
                }
            }
            None => bail!("connection lost"),
        }
        if n.host_record(&id).is_none() {
            return Ok(());
        }
    }
}

struct HangUp(Connection);
impl Drop for HangUp {
    fn drop(&mut self) {
        self.0.close(0u32.into(), b"bye");
    }
}

struct AbortOnDrop(tokio::task::JoinHandle<()>);
impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

async fn refresh(n: &Arc<Inner>, id: &str, conn: &Connection) -> Result<()> {
    let Reply::Printers { printers } = wire::ask(conn, &Request::Printers).await? else { bail!("unexpected answer") };
    n.change_host(id, |h| h.printers = printers);
    Ok(())
}

/// Sends what is in the outbox for one host, oldest first.
async fn deliver(n: Arc<Inner>, host: String, conn: Connection, work: Arc<Notify>) {
    loop {
        let (mut again, mut cancelled) = (false, false);
        let todo: Vec<Item> = {
            let items = lock(&n.client.items);
            let mut v: Vec<Item> = items.values().filter(|i| i.job.host_id == host && !i.job.state.is_final()).cloned().collect();
            v.sort_by_key(|i| i.job.created_ms);
            v
        };
        for item in todo {
            let id = item.job.id.clone();
            if item.cancel {
                match wire::ask(&conn, &Request::Cancel { id: id.clone() }).await {
                    Ok(_) => n.change_item(&id, |i| i.cancel = false),
                    Err(e) if e.is::<RemoteError>() => n.change_item(&id, |i| {
                        i.cancel = false;
                        i.job.state = JobState::Cancelled;
                    }),
                    Err(_) => again = true,
                }
                continue;
            }
            if host_has_job(item.job.state) {
                continue;
            }
            if let Err(e) = upload(&n, &conn, &item).await {
                tracing::info!(job = id, "not delivered yet: {e:#}");
                if lock(&n.client.items).get(&id).is_some_and(|i| i.cancel) {
                    cancelled = true;
                    continue;
                }
                let remote = e.downcast_ref::<RemoteError>();
                if let Some(r) = remote.filter(|r| !r.code.is_temporary() && r.code != ErrorCode::Unpaired) {
                    n.change_item(&id, |i| {
                        i.job.state = JobState::Failed;
                        i.job.message = r.message.clone();
                    });
                } else {
                    n.change_item(&id, |i| {
                        if !host_has_job(i.job.state) {
                            i.job.state = JobState::Waiting;
                            i.job.message = remote.map(|r| r.message.clone()).unwrap_or_default();
                        }
                    });
                    again = true;
                }
            }
        }
        if cancelled {
            // The host has to hear of it.
            continue;
        }
        if again {
            tokio::time::sleep(Duration::from_secs(5)).await;
        } else {
            work.notified().await;
        }
    }
}

async fn upload(n: &Arc<Inner>, conn: &Connection, item: &Item) -> Result<()> {
    let id = &item.job.id;
    n.change_item(id, |i| i.job.state = JobState::Sending);
    let (mut s, mut r) = tokio::time::timeout(wire::ANSWER, conn.open_bi()).await.context("no answer")??;
    wire::send(&mut s, &Request::Submit { job: Box::new(item.job.clone()), hold: item.hold, tell: true }).await?;
    // Checking a long document takes a while; a lost connection ends the
    // waiting much earlier.
    let patience = Duration::from_secs(600);
    let mut reply = wire::recv_reply(&mut r, patience).await?;
    if let Reply::Submit { offset: Some(from), tells, .. } = reply {
        let sent = |bytes| {
            if let Some(i) = lock(&n.client.items).get_mut(id) {
                i.sent = bytes;
            }
            n.touch();
        };
        sent(from);
        let write = async {
            let mut file = tokio::fs::File::open(n.outbox(id).join("document")).await.context("the document is gone")?;
            file.seek(std::io::SeekFrom::Start(from)).await?;
            let mut at = from;
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                let k = file.read(&mut buf).await?;
                if k == 0 {
                    break;
                }
                let write = tokio::time::timeout(Duration::from_secs(30), s.write_all(&buf[..k])).await.context("the transfer stalled")?;
                if write.is_err() {
                    // The host refused in the middle; its reason follows.
                    break;
                }
                at += k as u64;
                // Megabytes may still wait in here, but older hosts do not
                // tell what has arrived.
                if !tells {
                    sent(at);
                }
            }
            let _ = s.finish();
            anyhow::Ok(())
        };
        let answer = async {
            loop {
                match wire::recv_reply(&mut r, patience).await? {
                    Reply::Received { bytes } => sent(bytes),
                    last => return anyhow::Ok(last),
                }
            }
        };
        let cancelled = async {
            while lock(&n.client.items).get(id).is_some_and(|i| !i.cancel) {
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
        };
        let both = async {
            tokio::pin!(answer);
            tokio::select! {
                a = &mut answer => a,
                w = write => {
                    w?;
                    answer.await
                }
            }
        };
        let done = tokio::select! {
            r = both => Some(r?),
            _ = cancelled => None,
        };
        let Some(last) = done else {
            // What still waits in here must not go out any more.
            let _ = s.reset(0u32.into());
            bail!("cancelled");
        };
        reply = last;
    }
    let Reply::Submit { offset: None, job, .. } = reply else { bail!("unexpected answer") };
    n.apply(&item.job.host_id, *job);
    Ok(())
}

impl Inner {
    fn outbox(&self, id: &str) -> PathBuf {
        self.dir.join(OUTBOX).join(id)
    }

    /// The host was seen on this network while we talk to it through a relay.
    /// True once per address, and never while a document is on its way.
    fn found_shortcut(&self, id: &str) -> bool {
        if lock(&self.client.items).values().any(|i| i.job.host_id == id && i.job.state == JobState::Sending) {
            return false;
        }
        let mut near = lock(&self.client.near);
        let Some(e) = near.get_mut(id).filter(|e| e.addr.is_some() && !e.tried) else { return false };
        e.tried = true;
        true
    }

    fn host_record(&self, id: &str) -> Option<Host> {
        self.hosts.read(|h| h.iter().find(|h| h.id == id).cloned())
    }

    fn change_host(&self, id: &str, f: impl FnOnce(&mut Host)) {
        self.hosts.change(|h| {
            if let Some(h) = h.iter_mut().find(|h| h.id == id) {
                f(h);
            }
        });
        self.touch();
    }

    fn set_link(&self, id: &str, f: impl FnOnce(&mut Live)) {
        if let Some(l) = lock(&self.client.live).get_mut(id) {
            f(l);
        }
        self.touch();
    }

    fn conn(&self, host: &str) -> Option<Connection> {
        lock(&self.client.live).get(host).and_then(|l| l.conn.clone())
    }

    fn change_item(&self, id: &str, f: impl FnOnce(&mut Item)) {
        let mut items = lock(&self.client.items);
        let Some(i) = items.get_mut(id) else { return };
        let old = i.clone();
        f(i);
        if *i == old {
            return;
        }
        i.job.updated_ms = now_ms();
        if host_has_job(i.job.state) {
            i.job.settings = std::mem::take(&mut i.job.settings).without_secrets();
        }
        if let Err(e) = store::write_json(&self.outbox(id).join("item.json"), i) {
            tracing::error!("cannot save job {id}: {e:#}");
        }
        if host_has_job(i.job.state) && i.job.state != JobState::Failed {
            // The host has it now, or it was cancelled.
            let _ = std::fs::remove_file(self.outbox(id).join("document"));
        }
        drop(items);
        self.touch();
    }

    /// News from a host about one of our jobs.
    fn apply(&self, host: &str, news: Job) {
        let id = news.id.clone();
        self.change_item(&id, |i| {
            if i.job.host_id != host || news.updated_ms < i.news_ms {
                return;
            }
            i.news_ms = news.updated_ms;
            i.job = Job { printer_id: i.job.printer_id.clone(), created_ms: i.job.created_ms, updated_ms: i.job.updated_ms, ..news };
        });
    }

    fn sync_jobs(&self, host: &str, jobs: Vec<Job>) {
        let lost: Vec<String> = lock(&self.client.items)
            .values()
            .filter(|i| i.job.host_id == host && host_has_job(i.job.state) && !i.job.state.is_final())
            .filter(|i| jobs.iter().all(|j| j.id != i.job.id))
            .map(|i| i.job.id.clone())
            .collect();
        for j in jobs {
            self.apply(host, j);
        }
        for id in lost {
            self.change_item(&id, |i| {
                i.job.state = JobState::Failed;
                i.job.message = "the host no longer knows this job; check whether it was printed".into();
            });
        }
    }

    fn forget(&self, id: &str) {
        lock(&self.client.items).remove(id);
        let _ = std::fs::remove_dir_all(self.outbox(id));
        self.touch();
    }

    pub fn host_list(&self) -> Vec<HostStatus> {
        let live = lock(&self.client.live).clone();
        self.hosts
            .get()
            .into_iter()
            .map(|h| {
                let l = live.get(&h.id).cloned().unwrap_or_default();
                HostStatus {
                    via: l.conn.as_ref().map(via).unwrap_or_default(),
                    link: l.link,
                    error: l.error,
                    id: h.id,
                    name: h.name,
                    paired: h.paired,
                    last_seen_ms: h.last_seen_ms,
                    printers: h.printers,
                    defaults: h.defaults,
                }
            })
            .collect()
    }

    /// Hosts on this network. The first call asks each for its name; later
    /// calls have it.
    pub fn nearby(self: &Arc<Self>) -> Vec<Nearby> {
        let known: Vec<String> = self.hosts.read(|h| h.iter().map(|h| h.id.clone()).collect());
        let mut near = lock(&self.client.near);
        for (id, e) in near.iter_mut().filter(|(_, e)| !e.asked) {
            e.asked = true;
            let (n, id, addr) = (self.clone(), id.clone(), e.addr.clone());
            tokio::spawn(async move {
                let r = ask_name(&n, addr).await;
                if let Some(e) = lock(&n.client.near).get_mut(&id) {
                    match r {
                        Ok(name) => e.name = Some(name),
                        Err(_) => e.asked = false,
                    }
                }
                n.touch();
            });
        }
        let mut v: Vec<Nearby> = near
            .iter()
            .filter_map(|(id, e)| Some(Nearby { id: id.clone(), name: e.name.clone()?, known: known.contains(id) }))
            .collect();
        v.sort_by(|a, b| a.name.cmp(&b.name));
        v
    }

    /// Adds a host from a pairing link, or a nearby host by its id. The rest
    /// happens in the background and shows up in [`Inner::host_list`].
    pub fn pair(self: &Arc<Self>, target: &str) -> Result<String> {
        let link = if target.parse::<EndpointId>().is_ok() {
            let name = lock(&self.client.near).get(target).and_then(|e| e.name.clone()).unwrap_or_default();
            PairingLink { host_id: target.into(), secret: String::new(), name, relay: None, addrs: vec![] }
        } else {
            PairingLink::parse(target)?
        };
        let id = link.host_id.parse::<EndpointId>().context("this pairing code is damaged")?.to_string();
        ensure!(id != self.id(), "this is the code of this device itself");
        self.hosts.change(|hosts| {
            let i = hosts.iter().position(|h| h.id == id).unwrap_or_else(|| {
                hosts.push(Host { id: id.clone(), added_ms: now_ms(), ..Default::default() });
                hosts.len() - 1
            });
            let h = &mut hosts[i];
            if !link.name.is_empty() {
                h.name = clean_name(&link.name);
            }
            h.relay = link.relay.or(h.relay.take());
            if !link.addrs.is_empty() {
                h.addrs = link.addrs;
            }
            h.secret = Some(link.secret).filter(|s| !s.is_empty());
            h.asking = true;
        });
        spawn_host(self, &id);
        self.set_link(&id, |l| {
            if l.link != Link::Online {
                l.link = Link::Connecting;
            }
            l.error.clear();
            l.wake.notify_one();
        });
        Ok(id)
    }

    pub fn remove_host(&self, id: &str) {
        self.hosts.change(|h| h.retain(|h| h.id != id));
        if let Some(l) = lock(&self.client.live).get(id) {
            if let Some(c) = &l.conn {
                c.close(0u32.into(), b"bye");
            }
            l.wake.notify_one();
        }
        let jobs: Vec<String> =
            lock(&self.client.items).values().filter(|i| i.job.host_id == id).map(|i| i.job.id.clone()).collect();
        for j in jobs {
            self.forget(&j);
        }
        self.touch();
    }

    pub fn set_defaults(&self, host: &str, printer: &str, s: Settings) {
        self.change_host(host, |h| {
            if s == Settings::default() {
                h.defaults.remove(printer);
            } else {
                h.defaults.insert(printer.into(), s);
            }
        });
    }

    /// Accepts a job for delivery. Once this returns, the job survives
    /// restarts and network outages on its own.
    pub async fn submit(self: &Arc<Self>, new: NewJob) -> Result<Job> {
        let host = self.host_record(&new.host_id).context("this computer is not in the list")?;
        let printer = host.printers.iter().find(|p| p.info.id == new.printer_id).cloned().context("this printer is no longer shared")?;
        let settings = match host.defaults.get(&new.printer_id) {
            Some(own) if !new.complete => own.merged_with(&new.settings),
            _ => new.settings,
        };
        if let Some(m) = &settings.media
            && new.format != Some(DocFormat::Raw)
            && let Some(problem) = printer.caps.media_problem(m)
        {
            bail!(problem);
        }
        let id = new.id.unwrap_or_else(new_id);
        ensure!(is_valid_id(&id), "the job id is not valid");
        let dir = self.outbox(&id);
        let target = dir.join("document");
        let (path, asked) = (new.path, new.format);
        let copied = blocking(move || {
            std::fs::create_dir_all(target.parent().context("no folder")?)?;
            let mut from = std::fs::File::open(&path).context("cannot open the document")?;
            let mut to = std::fs::File::create(&target)?;
            let mut hash = blake3::Hasher::new();
            let mut buf = vec![0u8; 256 * 1024];
            let (mut size, mut format) = (0u64, asked);
            loop {
                let k = std::io::Read::read(&mut from, &mut buf)?;
                if k == 0 {
                    break;
                }
                if size == 0 && format.is_none() {
                    format = Some(DocFormat::sniff(&buf[..k]).context("only PDF, JPEG and PNG files can be printed")?);
                }
                hash.update(&buf[..k]);
                std::io::Write::write_all(&mut to, &buf[..k])?;
                size += k as u64;
            }
            to.sync_all()?;
            ensure!(size > 0, "the document is empty");
            Ok((size, hash.finalize().to_hex().to_string(), format.context("unknown format")?))
        })
        .await;
        let (size, hash, format) = match copied {
            Ok(c) => c,
            Err(e) => {
                let _ = std::fs::remove_dir_all(&dir);
                return Err(e);
            }
        };
        let job = Job {
            id: id.clone(),
            host_id: host.id.clone(),
            printer_id: new.printer_id,
            printer_name: printer.info.name,
            doc_name: clean_name(&new.doc_name),
            format,
            size,
            hash,
            settings,
            state: JobState::Waiting,
            device_id: self.id(),
            device_name: String::new(),
            user: clean_name(&new.user),
            created_ms: now_ms(),
            updated_ms: now_ms(),
            pages: 0,
            color: false,
            message: String::new(),
            warnings: vec![],
            pin: None,
            spool_id: None,
        };
        let item = Item { job: job.clone(), hold: new.hold, cancel: false, news_ms: 0, sent: 0 };
        store::write_json(&dir.join("item.json"), &item)?;
        lock(&self.client.items).insert(id, item);
        if let Some(l) = lock(&self.client.live).get(&host.id) {
            l.work.notify_one();
            l.wake.notify_one();
        }
        self.touch();
        Ok(job)
    }

    /// This device's jobs, newest first, with bytes sent so far.
    pub fn my_jobs(&self) -> Vec<(Job, u64)> {
        let mut v: Vec<_> = lock(&self.client.items).values()
            .map(|i| (Job { settings: i.job.settings.clone().without_secrets(), ..i.job.clone() }, i.sent))
            .collect();
        v.sort_by_key(|(j, _)| std::cmp::Reverse(j.created_ms));
        v
    }

    pub fn my_job(&self, id: &str) -> Option<Job> {
        lock(&self.client.items).get(id).map(|i| i.job.clone())
    }

    pub fn my_cancel(&self, id: &str) -> Result<()> {
        let job = self.my_job(id).context("the job no longer exists")?;
        if job.state.is_final() {
            return Ok(());
        }
        self.change_item(id, |i| {
            if i.job.state == JobState::Waiting {
                i.job.state = JobState::Cancelled;
            } else {
                i.cancel = true;
                i.job.message = "Cancelling…".into();
            }
        });
        if let Some(l) = lock(&self.client.live).get(&job.host_id) {
            l.work.notify_one();
        }
        Ok(())
    }

    pub fn my_discard(&self, id: &str) -> Result<()> {
        let job = self.my_job(id).context("the job no longer exists")?;
        ensure!(job.state.is_final(), "the job is still active");
        self.forget(id);
        Ok(())
    }

    pub async fn my_retry(&self, id: &str) -> Result<()> {
        let job = self.my_job(id).context("the job no longer exists")?;
        ensure!(matches!(job.state, JobState::Failed | JobState::Interrupted), "the job cannot be printed again");
        if self.outbox(id).join("document").exists() {
            // It never left this device.
            self.change_item(id, |i| {
                i.job.state = JobState::Waiting;
                i.job.message.clear();
                i.news_ms = 0;
            });
            if let Some(l) = lock(&self.client.live).get(&job.host_id) {
                l.work.notify_one();
                l.wake.notify_one();
            }
            return Ok(());
        }
        let conn = self.conn(&job.host_id).context("the host is not connected")?;
        wire::ask(&conn, &Request::Retry { id: id.into() }).await.map(drop)
    }

    /// What the driver on the host offers next to these settings. Without a
    /// connection: what it offered last time.
    pub async fn printer_options(&self, host_id: &str, printer_id: &str, settings: Settings) -> Result<Caps> {
        if let Some(conn) = self.conn(host_id) {
            let ask = Request::Options { printer: printer_id.into(), settings: Box::new(settings) };
            match tokio::time::timeout(Duration::from_secs(10), wire::ask(&conn, &ask)).await {
                Ok(Ok(Reply::Options { caps })) => return Ok(*caps),
                Ok(Err(e)) => tracing::debug!("the host did not tell its options: {e:#}"),
                _ => {}
            }
        }
        let hosts = self.host_list();
        let host = hosts.iter().find(|h| h.id == host_id).context("no such computer")?;
        let p = host.printers.iter().find(|p| p.info.id == printer_id).context("this printer is no longer shared")?;
        Ok(p.caps.clone())
    }

    pub async fn my_release(&self, id: &str) -> Result<()> {
        let job = self.my_job(id).context("the job no longer exists")?;
        let conn = self.conn(&job.host_id).context("the host is not connected")?;
        wire::ask(&conn, &Request::Release { id: id.into(), pin: None }).await.map(drop)
    }
}

fn via(c: &Connection) -> String {
    let paths = c.paths();
    let Some(p) = paths.iter().find(|p| p.is_selected()) else { return String::new() };
    match p.remote_addr() {
        TransportAddr::Relay(_) => "relay",
        TransportAddr::Ip(a) => match a.ip().to_canonical() {
            std::net::IpAddr::V4(v) if v.is_private() || v.is_link_local() || v.is_loopback() => "local",
            std::net::IpAddr::V6(v) if v.is_unique_local() || v.is_unicast_link_local() || v.is_loopback() => "local",
            _ => "internet",
        },
        _ => "",
    }
    .into()
}

async fn ask_name(n: &Inner, addr: Option<EndpointAddr>) -> Result<String> {
    let ep = n.endpoint().context("no network")?;
    let addr = addr.context("no address")?;
    let conn = tokio::time::timeout(Duration::from_secs(8), ep.connect(addr, ALPN)).await??;
    let _hang_up = HangUp(conn.clone());
    let hello = Request::Hello {
        // Say who we are only when the user asks to be let in.
        device_name: String::new(),
        platform: std::env::consts::OS.into(),
        version: env!("CARGO_PKG_VERSION").into(),
    };
    match wire::ask(&conn, &hello).await? {
        Reply::Hello(h) if h.is_host => Ok(clean_name(&h.host_name)),
        _ => bail!("not a host"),
    }
}

impl Node {
    pub fn hosts(&self) -> Vec<HostStatus> {
        self.0.host_list()
    }

    pub async fn submit(&self, new: NewJob) -> Result<Job> {
        self.0.submit(new).await
    }

    pub fn my_job(&self, id: &str) -> Option<Job> {
        self.0.my_job(id)
    }

    pub fn my_jobs(&self) -> Vec<Job> {
        self.0.my_jobs().into_iter().map(|j| j.0).collect()
    }

    pub fn my_cancel(&self, id: &str) -> Result<()> {
        self.0.my_cancel(id)
    }
}
