//! Sharing side: who may print, what they sent, and getting it on paper.

use crate::config::{Device, Host, SavedPreset, month_of};
use crate::{Inner, blocking, clean_name, lock, wire};
use anyhow::{Context, Result, bail, ensure};
use iroh::Endpoint;
use iroh::endpoint::{Connection, Incoming, RecvStream, SendStream};
use jambatan_core::pairing::PairingLink;
use jambatan_core::proto::*;
use jambatan_core::std_feature as f;
use jambatan_core::*;
use jambatan_engine::render::Document;
use jambatan_engine::{Cancelled, PrintRequest, SpoolState};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio::sync::{Notify, Semaphore, broadcast, watch};

const JOBS: &str = "jobs";
const PAIRING_TIME: Duration = Duration::from_secs(600);
const MAX_PENDING: usize = 20;
const MAX_JOBS_PER_DEVICE: usize = 200;
const KEEP_FAILED: u64 = 24 * 3600 * 1000;
const KEEP_RECORDS: u64 = 7 * 24 * 3600 * 1000;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Pending {
    pub id: String,
    pub name: String,
    pub platform: String,
    pub at_ms: u64,
}

pub struct HostState {
    printers: Mutex<Vec<SharedPrinter>>,
    /// The printers were read at least once. After a start this takes a while,
    /// above all while the computer itself is starting.
    listed: watch::Sender<bool>,
    /// Why there is no list, if there is none.
    list_problem: Mutex<String>,
    checked: Mutex<HashMap<String, (Instant, Option<blake3::Hash>)>>,
    /// Printers whose driver is being asked right now.
    checking: Mutex<HashSet<String>>,
    problems: Mutex<HashMap<String, Problem>>,
    jobs: Mutex<BTreeMap<String, Job>>,
    cancel: Mutex<HashMap<String, Arc<AtomicBool>>>,
    /// Printers that are being fed right now.
    busy: Mutex<HashSet<String>>,
    uploads: Mutex<HashMap<String, Arc<Upload>>>,
    pairing: Mutex<Option<(String, Instant)>>,
    pending: Mutex<Vec<Pending>>,
    denied: Mutex<HashMap<String, Instant>>,
    conns: Mutex<HashMap<String, Vec<Connection>>>,
    history: Mutex<VecDeque<HistoryEntry>>,
    events: broadcast::Sender<(Option<String>, Event)>,
    refresh: Notify,
    history_file: PathBuf,
}

/// A driver that gave no answer.
struct Problem {
    text: String,
    until: Instant,
    pause: Duration,
}

/// A newer upload of the same job stops the older one, whose connection is
/// usually dead already.
#[derive(Default)]
struct Upload {
    turn: AtomicU64,
    changed: Notify,
    lock: tokio::sync::Mutex<()>,
}

/// A printer on this computer, as shown to its owner.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Hosted {
    #[serde(flatten)]
    pub info: PrinterInfo,
    pub shared: bool,
    pub shareable: bool,
    /// What its driver did instead of answering.
    #[serde(default)]
    pub problem: String,
    pub caps: Caps,
}

impl HostState {
    pub fn load(dir: &Path) -> Self {
        let history_file = dir.join("history.jsonl");
        let history: Vec<HistoryEntry> = store::read_json_lines(&history_file);
        let mut jobs = BTreeMap::new();
        for e in std::fs::read_dir(dir.join(JOBS)).into_iter().flatten().flatten() {
            let Ok(Some(mut j)) = store::read_json::<Job>(&e.path().join("job.json")) else {
                continue;
            };
            if j.state == JobState::Printing && j.spool_id.is_none() {
                j.state = JobState::Interrupted;
                j.message = "This computer stopped while the job was printing. Check the paper, then print again or discard.".into();
                j.updated_ms = now_ms();
                let _ = store::write_json(&e.path().join("job.json"), &j);
            }
            jobs.insert(j.id.clone(), j);
        }
        Self {
            printers: Mutex::default(),
            listed: watch::Sender::new(false),
            list_problem: Mutex::default(),
            checked: Mutex::default(),
            checking: Mutex::default(),
            problems: Mutex::default(),
            jobs: Mutex::new(jobs),
            cancel: Mutex::default(),
            busy: Mutex::default(),
            uploads: Mutex::default(),
            pairing: Mutex::default(),
            pending: Mutex::default(),
            denied: Mutex::default(),
            conns: Mutex::default(),
            history: Mutex::new(history.into()),
            events: broadcast::Sender::new(1024),
            refresh: Notify::new(),
            history_file,
        }
    }
}

pub fn start(n: &Arc<Inner>) {
    tokio::spawn(watch_printers(n.clone()));
    tokio::spawn(housekeeping(n.clone()));
    // Jobs that were in the system's queue when we stopped are still there.
    let resume: Vec<Job> = lock(&n.host.jobs).values().filter(|j| j.state == JobState::Printing).cloned().collect();
    for j in resume {
        tokio::spawn(follow(n.clone(), j.id, j.printer_name, j.spool_id.unwrap_or_default()));
    }
}

// ---------------------------------------------------------------- printers

/// Printers that need a person at this screen, or that lead back to us.
fn shareable(p: &PrinterInfo) -> bool {
    !matches!(p.connection.as_str(), "file" | "local")
}

/// One driver after the other, so that one process is enough. Only when a
/// driver takes long do others go on beside it, up to three.
#[derive(Clone)]
struct Turns {
    few: Arc<Semaphore>,
    one: Arc<Semaphore>,
}

impl Turns {
    async fn wait(self) -> impl Send {
        let few = self.few.acquire_owned().await;
        let one = tokio::time::timeout(Duration::from_secs(2), self.one.acquire_owned()).await;
        (few, one)
    }
}

async fn watch_printers(n: Arc<Inner>) {
    let turns = Turns { few: Arc::new(Semaphore::new(3)), one: Arc::new(Semaphore::new(1)) };
    let told = n.backend.as_ref().is_some_and(|b| {
        let n = Arc::downgrade(&n);
        b.watch(Box::new(move || {
            if let Some(n) = n.upgrade() {
                n.host.refresh.notify_one();
            }
        }))
    });
    loop {
        let problem = match list_printers(&n, &turns).await {
            Ok(()) => String::new(),
            Err(e) => {
                // Keep the last list: the spooler may be restarting.
                tracing::warn!("cannot read the printers: {e:#}");
                format!("{e:#}")
            }
        };
        let old = std::mem::replace(&mut *lock(&n.host.list_problem), problem.clone());
        if old != problem {
            n.touch();
        }
        kick_all(&n);
        // Every look at the printers wakes the process with the drivers, so a
        // system that tells about changes is left alone.
        let active = lock(&n.host.jobs).values().any(|j| matches!(j.state, JobState::Queued | JobState::Printing));
        let mut pause = Duration::from_secs(if told && !active { 300 } else { 5 });
        for p in lock(&n.host.problems).values() {
            pause = pause.min(p.until.saturating_duration_since(Instant::now()) + Duration::from_secs(1));
        }
        tokio::select! {
            _ = tokio::time::sleep(pause) => {}
            _ = n.host.refresh.notified() => {
                // Changes come in groups.
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        }
    }
}

/// Puts the names on the list at once. What each printer can do follows when
/// its driver has answered, so that one bad driver does not hide the others.
async fn list_printers(n: &Arc<Inner>, turns: &Turns) -> Result<()> {
    let backend = n.backend.clone().context("no printing system")?;
    let mut infos = blocking(move || backend.list()).await?;
    let borrowed = lock(&n.borrowed).clone();
    for i in infos.iter_mut().filter(|i| borrowed.contains(&i.name)) {
        i.connection = "local".into();
    }
    let presets = n.presets.get();
    let changed = {
        let mut now = lock(&n.host.printers);
        let fresh: Vec<SharedPrinter> = infos
            .iter()
            .map(|info| {
                let mut caps = now.iter().find(|p| p.info.id == info.id).map(|p| p.caps.clone()).unwrap_or_default();
                caps.presets = presets.iter().filter(|p| p.printer_id == info.id).map(|p| p.preset.clone()).collect();
                SharedPrinter { info: info.clone(), caps }
            })
            .collect();
        let changed = *now != fresh;
        *now = fresh;
        changed
    };
    if changed {
        printers_changed(n);
    }
    for info in infos.into_iter().filter(shareable) {
        let wait = lock(&n.host.problems).get(&info.id).is_some_and(|p| Instant::now() < p.until);
        if wait || !lock(&n.host.checking).insert(info.id.clone()) {
            continue;
        }
        let (n, turns) = (n.clone(), turns.clone());
        tokio::spawn(async move {
            let _turn = turns.wait().await;
            if let Err(e) = check_printer(&n, &info).await {
                tracing::warn!(printer = info.name, "cannot read what it can do: {e:#}");
                let mut all = lock(&n.host.problems);
                let pause = all.get(&info.id).map_or(Duration::from_secs(15), |p| (p.pause * 2).min(Duration::from_secs(600)));
                all.insert(info.id.clone(), Problem { text: format!("{e:#}"), until: Instant::now() + pause, pause });
                drop(all);
                n.touch();
            }
            let done = {
                let mut c = lock(&n.host.checking);
                c.remove(&info.id);
                c.is_empty()
            };
            if done {
                n.host.listed.send_replace(true);
            }
        });
    }
    if lock(&n.host.checking).is_empty() {
        n.host.listed.send_replace(true);
    }
    Ok(())
}

async fn check_printer(n: &Arc<Inner>, info: &PrinterInfo) -> Result<()> {
    let (backend, name) = (n.backend.clone().context("no printing system")?, info.name.clone());
    let (b, p) = (backend.clone(), name.clone());
    let print = blocking(move || b.user_defaults(&p)).await?.map(|d| blake3::hash(&d));
    // The driver is asked again when the owner changed its settings, and now
    // and then in case it was updated.
    let limit = Duration::from_secs(if print.is_some() { 600 } else { 30 });
    let age = lock(&n.host.checked).get(&info.id).copied();
    if !age.is_some_and(|(at, p)| at.elapsed() < limit && p == print) {
        let mut caps = blocking(move || backend.caps(&name)).await?;
        lock(&n.host.checked).insert(info.id.clone(), (Instant::now(), print));
        let changed = {
            let mut all = lock(&n.host.printers);
            all.iter_mut().find(|p| p.info.id == info.id).is_some_and(|p| {
                caps.presets = std::mem::take(&mut p.caps.presets);
                let changed = p.caps != caps;
                p.caps = caps;
                changed
            })
        };
        if changed {
            printers_changed(n);
        }
    }
    if lock(&n.host.problems).remove(&info.id).is_some() {
        n.touch();
    }
    Ok(())
}

fn printers_changed(n: &Inner) {
    let _ = n.host.events.send((None, Event::PrintersChanged));
    n.touch();
}

impl Inner {
    pub fn hosted(&self) -> Vec<Hosted> {
        let shared = self.cfg.read(|c| c.shared.clone());
        let problems: HashMap<_, _> = lock(&self.host.problems).iter().map(|(id, p)| (id.clone(), p.text.clone())).collect();
        lock(&self.host.printers)
            .iter()
            .map(|p| {
                let shareable = shareable(&p.info);
                Hosted {
                    shared: shareable && shared.get(&p.info.id).copied().unwrap_or(true),
                    shareable,
                    problem: problems.get(&p.info.id).cloned().unwrap_or_default(),
                    info: p.info.clone(),
                    caps: p.caps.clone(),
                }
            })
            .collect()
    }

    fn printers_for(&self, d: &Device) -> Vec<SharedPrinter> {
        self.hosted()
            .into_iter()
            .filter(|p| p.shared && d.rules.printers.as_ref().is_none_or(|l| l.contains(&p.info.id)))
            .map(|p| SharedPrinter {
                // Where a printer is plugged in is nobody else's business.
                info: PrinterInfo { port: String::new(), ..p.info },
                caps: p.caps,
            })
            .collect()
    }

    /// Whether the printers were read, and what went wrong if they were not.
    pub fn list_state(&self) -> (bool, String) {
        (*self.host.listed.borrow(), lock(&self.host.list_problem).clone())
    }

    pub fn refresh_printers(&self) {
        lock(&self.host.checked).clear();
        lock(&self.host.problems).values_mut().for_each(|p| p.until = Instant::now());
        self.host.refresh.notify_one();
    }

    pub fn device(&self, id: &str) -> Option<Device> {
        self.devices.read(|d| d.iter().find(|d| d.id == id).cloned())
    }

    pub fn printers_shared_changed(&self) {
        printers_changed(self);
    }

    // ------------------------------------------------------------- pairing

    /// Starts accepting one device that has seen the returned link.
    pub async fn pair_begin(&self) -> Result<PairingLink> {
        // A link without addresses would lead nowhere.
        let mut net = self.net.subscribe();
        if !matches!(tokio::time::timeout(Duration::from_secs(20), net.wait_for(|e| e.is_some())).await, Ok(Ok(_))) {
            bail!("this computer has no network yet: {}", lock(&self.net_error));
        }
        let secret: String = random_bytes::<16>().iter().map(|b| format!("{b:02x}")).collect();
        *lock(&self.host.pairing) = Some((secret.clone(), Instant::now() + PAIRING_TIME));
        let (relay, addrs) = self.reachable_at();
        Ok(PairingLink { host_id: self.id(), secret, name: self.cfg.read(|c| c.device_name.clone()), relay, addrs })
    }

    pub fn pair_end(&self) {
        *lock(&self.host.pairing) = None;
    }

    pub fn pending(&self) -> Vec<Pending> {
        let mut p = lock(&self.host.pending);
        // Devices ask again every few seconds while they wait.
        p.retain(|p| now_ms().saturating_sub(p.at_ms) < 60_000);
        p.clone()
    }

    pub fn approve(&self, id: &str) -> Result<()> {
        let p = {
            let mut list = lock(&self.host.pending);
            let i = list.iter().position(|p| p.id == id).context("this device is no longer waiting")?;
            list.remove(i)
        };
        self.add_device(id, &p.name, &p.platform);
        Ok(())
    }

    pub fn deny(&self, id: &str) {
        lock(&self.host.pending).retain(|p| p.id != id);
        lock(&self.host.denied).insert(id.into(), Instant::now());
        self.touch();
    }

    fn add_device(&self, id: &str, name: &str, platform: &str) {
        self.devices.change(|d| {
            if d.iter().all(|d| d.id != id) {
                d.push(Device {
                    id: id.into(),
                    name: clean_name(name),
                    platform: clean_name(platform),
                    added_ms: now_ms(),
                    last_seen_ms: now_ms(),
                    ..Default::default()
                });
            }
        });
        lock(&self.host.pending).retain(|p| p.id != id);
        self.touch();
    }

    /// Removes a device and hangs up on it at once.
    pub fn revoke(&self, id: &str) {
        self.devices.change(|d| d.retain(|d| d.id != id));
        for c in lock(&self.host.conns).remove(id).unwrap_or_default() {
            c.close(1u32.into(), b"removed");
        }
        self.touch();
    }

    pub fn device_online(&self, id: &str) -> bool {
        lock(&self.host.conns).get(id).is_some_and(|c| c.iter().any(|c| c.close_reason().is_none()))
    }

    pub fn reachable_at(&self) -> (Option<String>, Vec<String>) {
        let Some(ep) = self.endpoint() else { return (None, vec![]) };
        let a = ep.addr();
        let relay = a.relay_urls().next().map(|u| u.to_string());
        // Private addresses first: the other device is most likely nearby.
        let mut ips: Vec<_> = a.ip_addrs().copied().collect();
        ips.sort_by_key(|a| match a.ip() {
            std::net::IpAddr::V4(v) => !v.is_private() as u8,
            _ => 2,
        });
        (relay, ips.iter().take(6).map(|a| a.to_string()).collect())
    }

    fn pair_request(&self, id: &str, secret: Option<&str>, name: &str, platform: &str) -> PairStatus {
        if self.device(id).is_some() {
            return PairStatus::Accepted;
        }
        if let Some(s) = secret {
            let mut open = lock(&self.host.pairing);
            let good = open.as_ref().is_some_and(|(want, until)| Instant::now() < *until && secret_eq(want.as_bytes(), s.as_bytes()));
            if good {
                // One code, one device.
                *open = None;
                drop(open);
                self.add_device(id, name, platform);
                return PairStatus::Accepted;
            }
            // An old or used code still lets the owner decide.
        }
        if lock(&self.host.denied).get(id).is_some_and(|t| t.elapsed() < Duration::from_secs(300)) {
            return PairStatus::Denied;
        }
        let mut list = lock(&self.host.pending);
        let known = list.iter().position(|p| p.id == id);
        let new = known.is_none();
        match known {
            Some(i) => list[i].at_ms = now_ms(),
            None if list.len() < MAX_PENDING => list.push(Pending {
                id: id.into(),
                name: clean_name(name),
                platform: clean_name(platform),
                at_ms: now_ms(),
            }),
            None => {}
        }
        drop(list);
        if new {
            self.touch();
        }
        PairStatus::Pending
    }

    // ---------------------------------------------------------------- jobs

    /// Every job on this computer, newest first. Release codes stay secret.
    pub fn host_jobs(&self) -> Vec<Job> {
        let mut v: Vec<Job> = lock(&self.host.jobs).values().cloned().map(|j| Job { pin: None, settings: j.settings.clone().without_secrets(), ..j }).collect();
        v.sort_by_key(|j| std::cmp::Reverse(j.created_ms));
        v
    }

    fn preset_file(&self, id: &str) -> PathBuf {
        self.dir.join("presets").join(id)
    }

    /// What the driver offers next to these settings.
    pub async fn options(&self, printer_id: &str, settings: Settings) -> Result<Caps> {
        let p = self.hosted().into_iter().find(|p| p.info.id == printer_id).context("no such printer")?;
        let backend = self.backend.clone().context("no printing system")?;
        let preset = settings.preset.as_ref().and_then(|id| self.preset_data(printer_id, id));
        let caps = blocking(move || backend.caps_with(&p.info.name, &settings, preset.as_deref())).await?;
        Ok(Caps { presets: p.caps.presets, ..caps })
    }

    fn preset_data(&self, printer_id: &str, id: &str) -> Option<Vec<u8>> {
        // Only ids from our own list, so that nobody can name another file.
        let known = self.presets.read(|p| p.iter().any(|p| p.preset.id == id && p.printer_id == printer_id));
        known.then(|| std::fs::read(self.preset_file(id)).ok()).flatten()
    }

    pub fn preset_add(&self, printer_id: &str, name: &str, data: &[u8]) -> Result<String> {
        let id = new_id();
        store::write_atomic(&self.preset_file(&id), data)?;
        self.presets.change(|p| {
            p.push(SavedPreset { printer_id: printer_id.into(), preset: Preset { id: id.clone(), name: clean_name(name) } })
        });
        self.host.refresh.notify_one();
        Ok(id)
    }

    pub fn preset_remove(&self, id: &str) {
        let known = self.presets.change(|p| {
            let before = p.len();
            p.retain(|p| p.preset.id != id);
            p.len() != before
        });
        if known {
            let _ = std::fs::remove_file(self.preset_file(id));
        }
        self.host.refresh.notify_one();
    }

    fn job_dir(&self, id: &str) -> PathBuf {
        self.dir.join(JOBS).join(id)
    }

    fn document(&self, id: &str) -> PathBuf {
        self.job_dir(id).join("document")
    }

    /// Changes a job, saves it and tells everyone who may know.
    fn update(&self, id: &str, change: impl FnOnce(&mut Job)) -> Option<Job> {
        let job = {
            let mut jobs = lock(&self.host.jobs);
            let j = jobs.get_mut(id)?;
            let old = j.clone();
            change(j);
            if *j == old {
                return Some(old);
            }
            j.updated_ms = now_ms().max(old.updated_ms + 1);
            self.save_job(j, JOBS);
            j.clone()
        };
        let _ = self.host.events.send((Some(job.device_id.clone()), Event::Job { job: Box::new(job.clone()) }));
        self.touch();
        Some(job)
    }

    fn finish(&self, id: &str, state: JobState, message: &str) {
        let Some(job) = self.update(id, |j| {
            j.state = state;
            j.message = message.into();
            if state != JobState::Failed {
                j.settings = std::mem::take(&mut j.settings).without_secrets();
            }
        }) else {
            return;
        };
        lock(&self.host.cancel).remove(id);
        if state != JobState::Failed {
            let _ = std::fs::remove_file(self.document(id));
        }
        let pages = job.pages.saturating_mul(job.copies());
        let (mono, color) = self.cfg.read(|c| (c.cost_mono, c.cost_color));
        let printed = state == JobState::Done;
        let entry = HistoryEntry {
            job_id: job.id,
            at_ms: now_ms(),
            printer_id: job.printer_id,
            printer_name: job.printer_name,
            device_id: job.device_id,
            device_name: job.device_name,
            user: job.user,
            doc_name: job.doc_name,
            pages: if printed { pages } else { 0 },
            color: job.color,
            state,
            cost: if printed { pages as f64 * if job.color { color } else { mono } } else { 0.0 },
        };
        if let Err(e) = store::append_json_line(&self.host.history_file, &entry) {
            tracing::error!("cannot write the history: {e:#}");
        }
        lock(&self.host.history).push_back(entry);
        self.touch();
    }

    pub fn history(&self) -> Vec<HistoryEntry> {
        lock(&self.host.history).iter().cloned().collect()
    }

    /// Pages used this month, counting jobs that are still on their way.
    pub fn pages_used(&self, device: &str) -> u32 {
        let month = month_of(now_ms());
        let done: u32 = lock(&self.host.history)
            .iter()
            .rev()
            .take_while(|h| month_of(h.at_ms) == month)
            .filter(|h| h.device_id == device)
            .map(|h| h.pages)
            .sum();
        let open: u32 = lock(&self.host.jobs)
            .values()
            .filter(|j| j.device_id == device && matches!(j.state, JobState::Queued | JobState::Held | JobState::Printing))
            .map(|j| j.pages.saturating_mul(j.copies()))
            .sum();
        done.saturating_add(open)
    }

    /// `device`: whose job it must be; `None` for the owner of the printer.
    fn job_of(&self, id: &str, device: Option<&str>) -> Result<Job> {
        lock(&self.host.jobs)
            .get(id)
            .filter(|j| device.is_none_or(|d| d == j.device_id))
            .cloned()
            .ok_or_else(|| RemoteError::new(ErrorCode::NotFound, "the job no longer exists").into())
    }

    pub async fn job_cancel(self: &Arc<Self>, id: &str, device: Option<&str>) -> Result<()> {
        let job = self.job_of(id, device)?;
        match (job.state, job.spool_id) {
            (JobState::Printing, Some(spool)) => {
                let backend = self.backend.clone().context("no printing system")?;
                let name = job.printer_name.clone();
                blocking(move || backend.cancel(&name, spool)).await?;
                self.finish(id, JobState::Cancelled, "");
            }
            (JobState::Printing, None) => {
                if let Some(c) = lock(&self.host.cancel).get(id) {
                    c.store(true, Ordering::Relaxed);
                }
            }
            (s, _) if s.is_final() => {}
            _ => self.finish(id, JobState::Cancelled, ""),
        }
        Ok(())
    }

    pub fn job_release(self: &Arc<Self>, id: &str, device: Option<&str>, pin: Option<&str>) -> Result<()> {
        let job = self.job_of(id, device)?;
        ensure!(job.state == JobState::Held, "the job is not waiting to be released");
        if let (Some(given), Some(want)) = (pin, &job.pin) {
            ensure!(secret_eq(given.trim().as_bytes(), want.as_bytes()), RemoteError::new(ErrorCode::Forbidden, "wrong code"));
        }
        self.update(id, |j| {
            j.state = JobState::Queued;
            j.pin = None;
            j.message.clear();
        });
        self.kick(&job.printer_id);
        Ok(())
    }

    pub fn job_retry(self: &Arc<Self>, id: &str, device: Option<&str>) -> Result<()> {
        let job = self.job_of(id, device)?;
        ensure!(matches!(job.state, JobState::Failed | JobState::Interrupted), "the job cannot be printed again");
        ensure!(self.document(id).exists(), "the document was already deleted; please send it again");
        self.update(id, |j| {
            j.state = JobState::Queued;
            j.message.clear();
            j.warnings.clear();
            j.spool_id = None;
        });
        self.kick(&job.printer_id);
        Ok(())
    }

    /// Forgets a job that has nothing left to do.
    pub fn job_discard(&self, id: &str) -> Result<()> {
        let job = self.job_of(id, None)?;
        ensure!(job.state.is_final() || job.state == JobState::Interrupted, "the job is still active");
        if job.state == JobState::Interrupted {
            self.finish(id, JobState::Cancelled, "");
        }
        lock(&self.host.jobs).remove(id);
        let _ = std::fs::remove_dir_all(self.job_dir(id));
        self.touch();
        Ok(())
    }

    /// Gives the printer its next job unless it is being fed already.
    fn kick(self: &Arc<Self>, printer_id: &str) {
        let Some(printer) = lock(&self.host.printers).iter().find(|p| p.info.id == printer_id).cloned() else {
            // Unplugged for now. The printer watcher kicks again.
            return;
        };
        if !lock(&self.host.busy).insert(printer_id.to_string()) {
            return;
        }
        let waits = |j: &Job| j.printer_id == printer_id && j.state == JobState::Queued;
        let next = lock(&self.host.jobs)
            .values()
            .filter(|j| waits(j))
            .min_by_key(|j| j.created_ms)
            .map(|j| j.id.clone());
        let Some(id) = next else {
            lock(&self.host.busy).remove(printer_id);
            // One that came since the look found the printer busy.
            if lock(&self.host.jobs).values().any(waits) {
                self.kick(printer_id);
            }
            return;
        };
        let (n, pid) = (self.clone(), printer_id.to_string());
        tokio::spawn(async move {
            print(&n, &id, &printer).await;
            lock(&n.host.busy).remove(&pid);
            n.kick(&pid);
        });
    }
}

fn kick_all(n: &Arc<Inner>) {
    let ids: HashSet<String> = lock(&n.host.jobs)
        .values()
        .filter(|j| j.state == JobState::Queued)
        .map(|j| j.printer_id.clone())
        .collect();
    for id in ids {
        n.kick(&id);
    }
}

async fn print(n: &Arc<Inner>, id: &str, printer: &SharedPrinter) {
    let stop = Arc::new(AtomicBool::new(false));
    lock(&n.host.cancel).insert(id.into(), stop.clone());
    // On disk before any paper moves, so that a crash is noticed.
    let Some(job) = n.update(id, |j| {
        j.state = JobState::Printing;
        j.printer_name = printer.info.name.clone();
        j.message.clear();
    }) else {
        return;
    };
    let backend = n.backend.clone().expect("only hosts print");
    let document = n.document(id);
    let preset = job.settings.preset.as_ref().map(|p| n.preset_data(&printer.info.id, p));
    let missing = matches!(preset, Some(None));
    let j = job.clone();
    let result = blocking(move || {
        backend.print(&PrintRequest {
            printer: &j.printer_name,
            document: &document,
            format: j.format,
            doc_name: &j.doc_name,
            settings: &j.settings,
            preset: preset.as_ref().and_then(|p| p.as_deref()),
            output: None,
            cancelled: &stop,
        })
    })
    .await;
    match result {
        Err(e) if e.is::<Cancelled>() => n.finish(id, JobState::Cancelled, ""),
        Err(e) => {
            tracing::warn!(job = id, "printing failed: {e:#}");
            n.finish(id, JobState::Failed, &format!("{e:#}"));
        }
        Ok(mut out) => {
            if missing {
                out.warnings.push("the preset no longer exists; the usual settings were used".into());
            }
            n.update(id, |j| {
                j.spool_id = out.spool_id;
                j.warnings = out.warnings;
            });
            match out.spool_id {
                Some(s) => {
                    tokio::spawn(follow(n.clone(), id.into(), job.printer_name, s));
                }
                None => n.finish(id, JobState::Done, ""),
            }
        }
    }
}

/// Watches a job in the system's own queue until it leaves.
async fn follow(n: Arc<Inner>, id: String, printer: String, spool: u32) {
    let mut wait = Duration::from_millis(300);
    loop {
        let (b, p) = (n.backend.clone().expect("only hosts print"), printer.clone());
        let state = blocking(move || b.spool_state(&p, spool)).await;
        if lock(&n.host.jobs).get(&id).is_none_or(|j| j.state != JobState::Printing) {
            return;
        }
        match state {
            Ok(SpoolState::Finished) => return n.finish(&id, JobState::Done, ""),
            Ok(SpoolState::Deleted) => return n.finish(&id, JobState::Cancelled, "Removed from the printer's queue"),
            Ok(SpoolState::Active(m)) => {
                n.update(&id, |j| j.message = m);
            }
            // The spooler may be restarting; keep watching.
            Err(e) => tracing::debug!("cannot follow job: {e:#}"),
        }
        tokio::time::sleep(wait).await;
        wait = (wait * 2).min(Duration::from_secs(2));
    }
}

async fn housekeeping(n: Arc<Inner>) {
    loop {
        let now = now_ms();
        let jobs: Vec<Job> = lock(&n.host.jobs).values().cloned().collect();
        for j in jobs {
            let age = now.saturating_sub(j.updated_ms);
            let stale_upload = j.state == JobState::Sending && age > KEEP_FAILED;
            if stale_upload || (j.state.is_final() && age > KEEP_RECORDS) {
                lock(&n.host.jobs).remove(&j.id);
                let _ = std::fs::remove_dir_all(n.job_dir(&j.id));
                n.touch();
            } else if j.state == JobState::Failed && age > KEEP_FAILED {
                let _ = std::fs::remove_file(n.document(&j.id));
            }
        }
        lock(&n.host.denied).retain(|_, t| t.elapsed() < Duration::from_secs(300));
        lock(&n.host.uploads).retain(|_, u| Arc::strong_count(u) > 1);
        tokio::time::sleep(Duration::from_secs(600)).await;
    }
}

// ------------------------------------------------------------- connections

pub async fn accept(n: Arc<Inner>, ep: Endpoint) {
    // Strangers may knock, but not crowd out the others.
    let strangers = Arc::new(Semaphore::new(32));
    while let Some(incoming) = ep.accept().await {
        let (n, strangers) = (n.clone(), strangers.clone());
        tokio::spawn(async move {
            if let Err(e) = serve(&n, incoming, strangers).await {
                tracing::debug!("connection ended: {e:#}");
            }
        });
    }
}

async fn serve(n: &Arc<Inner>, incoming: Incoming, strangers: Arc<Semaphore>) -> Result<()> {
    let conn = tokio::time::timeout(Duration::from_secs(15), incoming).await.context("handshake took too long")??;
    let id = conn.remote_id().to_string();
    let _seat = match n.device(&id) {
        Some(_) => None,
        None => Some(strangers.try_acquire_owned().context("too many unknown devices")?),
    };
    {
        let mut c = lock(&n.host.conns);
        let list = c.entry(id.clone()).or_default();
        list.retain(|c| c.close_reason().is_none());
        list.push(conn.clone());
    }
    n.touch();
    let requests = Arc::new(Semaphore::new(16));
    let opened = Instant::now();
    loop {
        let known = n.device(&id).is_some();
        if !known && opened.elapsed() > Duration::from_secs(900) {
            conn.close(2u32.into(), b"not approved");
            break;
        }
        let Ok((send, recv)) = conn.accept_bi().await else { break };
        let turn = requests.clone().acquire_owned().await?;
        let (n, id, conn) = (n.clone(), id.clone(), conn.clone());
        tokio::spawn(async move {
            let _turn = turn;
            if let Err(e) = answer(&n, &id, &conn, send, recv).await {
                tracing::debug!(device = id, "request failed: {e:#}");
            }
        });
    }
    let mut c = lock(&n.host.conns);
    if let Some(list) = c.get_mut(&id) {
        list.retain(|c| c.close_reason().is_none());
        if list.is_empty() {
            c.remove(&id);
        }
    }
    drop(c);
    n.touch();
    Ok(())
}

async fn answer(n: &Arc<Inner>, id: &str, conn: &Connection, mut send: SendStream, mut recv: RecvStream) -> Result<()> {
    let req: Request = tokio::time::timeout(wire::ANSWER, wire::recv(&mut recv)).await.context("no request")??;
    if matches!(req, Request::Printers | Request::Options { .. } | Request::Submit { .. }) {
        let mut listed = n.host.listed.subscribe();
        let _ = tokio::time::timeout(wire::ANSWER / 2, listed.wait_for(|l| *l)).await;
    }
    let reply = match (req, n.device(id)) {
        (Request::Hello { device_name, platform, .. }, device) => {
            if device.is_some() {
                n.devices.change(|d| {
                    if let Some(d) = d.iter_mut().find(|d| d.id == id) {
                        d.last_seen_ms = now_ms();
                        d.platform = clean_name(&platform);
                        if d.name.is_empty() {
                            d.name = clean_name(&device_name);
                        }
                    }
                });
            }
            let (relay, addrs) = if device.is_some() { n.reachable_at() } else { (None, vec![]) };
            Ok(Reply::Hello(HelloReply {
                host_name: n.cfg.read(|c| c.device_name.clone()),
                platform: std::env::consts::OS.into(),
                version: env!("CARGO_PKG_VERSION").into(),
                is_host: true,
                paired: device.is_some(),
                relay,
                addrs,
            }))
        }
        (Request::Pair { secret, device_name, platform }, _) => {
            Ok(Reply::Paired { status: n.pair_request(id, secret.as_deref(), &device_name, &platform) })
        }
        (Request::Ping, _) => Ok(Reply::Ok),
        (_, None) => Err(RemoteError::new(ErrorCode::Unpaired, "this device is not approved yet").into()),
        (Request::Printers, Some(d)) => Ok(Reply::Printers { printers: n.printers_for(&d) }),
        (Request::Jobs, Some(_)) => Ok(Reply::Jobs {
            jobs: lock(&n.host.jobs).values().filter(|j| j.device_id == id && host_has_job(j.state)).cloned().collect(),
        }),
        (Request::Options { printer, settings }, Some(d)) => {
            if n.printers_for(&d).iter().any(|p| p.info.id == printer) {
                n.options(&printer, *settings).await.map(|caps| Reply::Options { caps: Box::new(caps) })
            } else {
                Err(RemoteError::new(ErrorCode::NotFound, "this printer is not shared").into())
            }
        }
        (Request::Cancel { id: job }, Some(_)) => n.job_cancel(&job, Some(id)).await.map(|_| Reply::Ok),
        (Request::Release { id: job, pin }, Some(_)) => n.job_release(&job, Some(id), pin.as_deref()).map(|_| Reply::Ok),
        (Request::Retry { id: job }, Some(_)) => n.job_retry(&job, Some(id)).map(|_| Reply::Ok),
        (Request::Submit { job, hold, tell }, Some(d)) => submit(n, d, *job, hold, tell, &mut send, &mut recv).await,
        (Request::Watch, Some(_)) => return watch(n, id, conn, send).await,
    };
    let reply = reply.unwrap_or_else(|e| match e.downcast::<RemoteError>() {
        Ok(r) => Reply::Error { code: r.code, message: r.message },
        Err(e) => Reply::Error { code: ErrorCode::Internal, message: format!("{e:#}") },
    });
    wire::send(&mut send, &reply).await?;
    send.finish()?;
    // Wait until the other side has read it.
    let _ = tokio::time::timeout(wire::ANSWER, send.stopped()).await;
    Ok(())
}

async fn watch(n: &Arc<Inner>, id: &str, conn: &Connection, mut send: SendStream) -> Result<()> {
    let mut events = n.host.events.subscribe();
    let mut ping = tokio::time::interval(Duration::from_secs(2));
    loop {
        let ev = tokio::select! {
            _ = ping.tick() => Event::Ping,
            _ = conn.closed() => return Ok(()),
            e = events.recv() => match e {
                Ok((None, e)) => e,
                Ok((Some(d), e)) if d == id => e,
                Ok(_) => continue,
                // Too slow: the client asks for everything again.
                Err(broadcast::error::RecvError::Lagged(_)) => bail!("client fell behind"),
                Err(_) => return Ok(()),
            },
        };
        tokio::time::timeout(Duration::from_secs(10), wire::send(&mut send, &ev)).await.context("client is stuck")??;
    }
}

fn refuse<T>(code: ErrorCode, message: impl Into<String>) -> Result<T> {
    Err(RemoteError::new(code, message).into())
}

async fn submit(
    n: &Arc<Inner>,
    device: Device,
    asked: Job,
    hold: bool,
    tell: bool,
    send: &mut SendStream,
    recv: &mut RecvStream,
) -> Result<Reply> {
    if !is_valid_id(&asked.id) || asked.hash.len() != 64 || asked.size == 0 {
        return refuse(ErrorCode::BadFormat, "the request is not valid");
    }
    let id = asked.id.clone();
    let known = lock(&n.host.jobs).get(&id).cloned();
    if let Some(j) = &known {
        if j.device_id != device.id {
            return refuse(ErrorCode::Forbidden, "this job belongs to another device");
        }
        if host_has_job(j.state) {
            // Sent before; the answer got lost.
            return Ok(Reply::Submit { offset: None, job: Box::new(j.clone()), tells: tell });
        }
    }
    if !lock(&n.host.printers).iter().any(|p| p.info.id == asked.printer_id) {
        // Unplugged, or Windows is still starting. The job waits for it.
        return refuse(ErrorCode::Busy, "the printer is not connected to the computer now");
    }
    let Some(printer) = n.printers_for(&device).into_iter().find(|p| p.info.id == asked.printer_id) else {
        return refuse(ErrorCode::NotFound, "this printer is not shared with this device");
    };
    let limit = n.cfg.read(|c| c.max_job_mb) * 1024 * 1024;
    if asked.size > limit {
        return refuse(ErrorCode::TooLarge, format!("the document is larger than {} MB", limit / 1024 / 1024));
    }
    if asked.format == DocFormat::Raw && !device.rules.allow_raw {
        return refuse(ErrorCode::Forbidden, "this device may not send raw printer data");
    }
    let open = lock(&n.host.jobs).values().filter(|j| j.device_id == device.id && !j.state.is_final()).count();
    if open >= MAX_JOBS_PER_DEVICE {
        return refuse(ErrorCode::Busy, "too many jobs are waiting");
    }

    let job = Job {
        host_id: n.id(),
        printer_name: printer.info.name.clone(),
        doc_name: clean_name(&asked.doc_name),
        user: clean_name(&asked.user),
        device_id: device.id.clone(),
        device_name: device.name.clone(),
        state: JobState::Sending,
        // Times come from this computer's clock.
        created_ms: known.map_or_else(now_ms, |k| k.created_ms),
        updated_ms: now_ms(),
        pages: 0,
        color: false,
        message: String::new(),
        warnings: vec![],
        pin: None,
        spool_id: None,
        ..asked
    };

    // One writer at a time. A newer connection takes over from an older one.
    let up = lock(&n.host.uploads).entry(id.clone()).or_default().clone();
    let my_turn = up.turn.fetch_add(1, Ordering::SeqCst) + 1;
    up.changed.notify_waiters();
    let _writing = up.lock.lock().await;
    if let Some(j) = lock(&n.host.jobs).get(&id).filter(|j| host_has_job(j.state)) {
        return Ok(Reply::Submit { offset: None, job: Box::new(j.clone()), tells: tell });
    }
    n.save_job(&job, JOBS);
    lock(&n.host.jobs).insert(id.clone(), job.clone());

    let path = n.document(&id);
    let mut file = tokio::fs::OpenOptions::new().create(true).append(true).open(&path).await?;
    let mut have = file.metadata().await?.len();
    if have > job.size {
        file.set_len(0).await?;
        have = 0;
    }
    if have < job.size {
        wire::send(send, &Reply::Submit { offset: Some(have), job: Box::new(job.clone()), tells: tell }).await?;
        let mut buf = vec![0u8; 64 * 1024];
        let mut told = Instant::now();
        while have < job.size {
            let want = buf.len().min((job.size - have) as usize);
            let newer = async {
                while up.turn.load(Ordering::SeqCst) == my_turn {
                    let _ = tokio::time::timeout(Duration::from_millis(500), up.changed.notified()).await;
                }
            };
            let got = tokio::select! {
                r = tokio::time::timeout(Duration::from_secs(30), recv.read(&mut buf[..want])) => r.context("the transfer stalled")??,
                _ = newer => bail!("another connection took over"),
            };
            let Some(k) = got else { bail!("the transfer stopped early") };
            if let Err(e) = file.write_all(&buf[..k]).await {
                return refuse(ErrorCode::NoSpace, format!("this computer cannot store the document: {e}"));
            }
            have += k as u64;
            if tell && told.elapsed() >= Duration::from_millis(500) {
                wire::send(send, &Reply::Received { bytes: have }).await?;
                told = Instant::now();
            }
        }
    }
    file.flush().await?;
    file.sync_all().await?;
    drop(file);

    let drop_job = || {
        lock(&n.host.jobs).remove(&id);
        let _ = std::fs::remove_dir_all(n.job_dir(&id));
    };
    let checked = match check(path, job).await {
        Ok(j) => j,
        Err(e) => {
            drop_job();
            return Err(e);
        }
    };
    match rules(n, &device, &printer, checked, hold) {
        Ok(job) => {
            let done = n.update(&id, |j| *j = job).context("the job vanished")?;
            n.kick(&done.printer_id);
            Ok(Reply::Submit { offset: None, job: Box::new(done), tells: tell })
        }
        Err(e) => {
            drop_job();
            Err(e)
        }
    }
}

/// Makes sure the document arrived whole and is what it claims to be.
async fn check(path: PathBuf, mut job: Job) -> Result<Job> {
    blocking(move || {
        let mut h = blake3::Hasher::new();
        h.update_reader(std::fs::File::open(&path)?)?;
        if h.finalize().to_hex().as_str() != job.hash {
            return refuse(ErrorCode::HashMismatch, "the document was damaged on the way");
        }
        if job.format == DocFormat::Raw {
            job.pages = 1;
            return Ok(job);
        }
        let mut head = vec![0u8; 2048];
        let k = std::io::Read::read(&mut std::fs::File::open(&path)?, &mut head)?;
        let Some(format) = DocFormat::sniff(&head[..k]) else {
            return refuse(ErrorCode::BadFormat, "this kind of file cannot be printed");
        };
        job.format = format;
        let doc = match Document::open(&path, format) {
            Ok(d) => d,
            Err(e) => return refuse(ErrorCode::BadFormat, format!("{e:#}")),
        };
        let pages = match parse_pages(&job.settings.pages, doc.page_count()) {
            Ok(p) => p,
            Err(e) => return refuse(ErrorCode::BadFormat, format!("{e:#}")),
        };
        job.pages = pages.len() as u32;
        // Enough to tell colour from black for the records.
        job.color = doc.has_color(&pages[..pages.len().min(100)]);
        Ok(job)
    })
    .await
}

/// Applies the owner's rules for this device.
fn rules(n: &Inner, d: &Device, p: &SharedPrinter, mut job: Job, hold: bool) -> Result<Job> {
    let r = &d.rules;
    let total = job.pages.saturating_mul(job.copies());
    if let Some(max) = r.max_pages.filter(|m| total > *m) {
        return refuse(ErrorCode::Quota, format!("{total} pages is more than the limit of {max} per job"));
    }
    if let Some(quota) = r.quota_pages {
        let used = n.pages_used(&d.id);
        if used.saturating_add(total) > quota {
            return refuse(ErrorCode::Quota, format!("only {} of {quota} pages are left this month", quota.saturating_sub(used)));
        }
    }
    if let Some(m) = &job.settings.media
        && let Some(problem) = p.caps.media_problem(m)
        && job.format != DocFormat::Raw
    {
        return refuse(ErrorCode::BadFormat, problem);
    }
    if r.force_mono && p.caps.has_option(f::COLOR, f::COLOR_OFF) {
        job.settings.features.insert(f::COLOR.into(), f::COLOR_OFF.into());
    }
    if r.force_duplex && p.caps.has_option(f::DUPLEX, f::LONG_EDGE) {
        let short = job.settings.features.get(f::DUPLEX).is_some_and(|v| v == f::SHORT_EDGE);
        if !short {
            job.settings.features.insert(f::DUPLEX.into(), f::LONG_EDGE.into());
        }
    }
    let mono = job.settings.features.get(f::COLOR).or(p.caps.feature(f::COLOR).and_then(|c| c.default.as_ref()));
    if mono.is_some_and(|c| c == f::COLOR_OFF) {
        job.color = false;
    }
    if hold || r.hold || n.cfg.read(|c| c.hold_all) {
        job.state = JobState::Held;
        job.pin = Some(format!("{:06}", u32::from_be_bytes(random_bytes::<4>()) % 1_000_000));
    } else {
        job.state = JobState::Queued;
    }
    Ok(job)
}

/// Used by the client side to keep a host record fresh.
pub fn remember(h: &mut Host, r: &HelloReply) {
    if !r.host_name.is_empty() {
        h.name = clean_name(&r.host_name);
    }
    if r.paired {
        h.relay = r.relay.clone().or(h.relay.take());
        if !r.addrs.is_empty() {
            h.addrs = r.addrs.iter().take(8).cloned().collect();
        }
    }
    h.last_seen_ms = now_ms();
}
