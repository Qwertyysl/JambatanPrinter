//! A Jambatan device. It can share its printers, use printers of others, or
//! both, under one identity: an Ed25519 key that stays the same wherever the
//! device is and whatever its address becomes.

pub mod api;
mod client;
pub mod config;
mod host;
mod net;
pub mod update;
mod wire;

use anyhow::{Context, Result};
use client::ClientState;
pub use config::{Config, Device, Internet, Role, Rules};
use config::{Host, SavedPreset};
use host::HostState;
use iroh::{Endpoint, SecretKey};
use jambatan_core::{Job, store};
use jambatan_engine::Backend;
use serde::{Serialize, de::DeserializeOwned};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::sync::{Notify, watch};

pub use client::{HostStatus, Link, Nearby, NewJob};
pub use host::{Hosted, Pending};

pub struct Options {
    /// Folder for the key, settings, queue and history.
    pub dir: PathBuf,
    /// `None` on devices that only use printers.
    pub backend: Option<Arc<dyn Backend>>,
    pub device_name: String,
    /// UDP port to try first. 0 picks any.
    pub port: u16,
    /// Overrides the saved internet setting. Used by tests.
    pub force_offline: bool,
}

/// Cheap to clone; all clones are the same device.
#[derive(Clone)]
pub struct Node(pub(crate) Arc<Inner>);

pub(crate) struct Inner {
    pub dir: PathBuf,
    pub key: SecretKey,
    pub backend: Option<Arc<dyn Backend>>,
    pub port: u16,
    pub force_offline: bool,
    pub cfg: Saved<Config>,
    pub devices: Saved<Vec<Device>>,
    pub hosts: Saved<Vec<Host>>,
    pub presets: Saved<Vec<SavedPreset>>,
    pub host: HostState,
    pub client: ClientState,
    pub net: watch::Sender<Option<Endpoint>>,
    pub net_error: Mutex<String>,
    /// Why computers nearby are not found by themselves.
    pub multicast_error: Mutex<String>,
    /// See [`Node::set_borrowed`].
    pub borrowed: Mutex<Vec<String>>,
    pub update: Mutex<update::State>,
    /// Held while an update is being loaded.
    pub updating: tokio::sync::Mutex<()>,
    /// Rebuild the connection to the network.
    pub net_restart: Notify,
    /// The network is not to come back.
    pub closing: AtomicBool,
    /// Goes up whenever something a person could see has changed.
    rev: watch::Sender<u64>,
}

/// A value that is written to its file whenever it changes.
pub(crate) struct Saved<T> {
    file: PathBuf,
    value: Mutex<T>,
}

impl<T: Clone + PartialEq + Serialize + DeserializeOwned + Default> Saved<T> {
    fn load(file: PathBuf) -> Result<Self> {
        let value = match store::read_json(&file) {
            Ok(v) => v.unwrap_or_default(),
            Err(e) => {
                // Keep the damaged file for inspection and carry on, because a
                // printer that stops sharing over one bad file helps nobody.
                let aside = file.with_extension("damaged");
                tracing::error!("{e:#}; moved to {}", aside.display());
                std::fs::rename(&file, aside)?;
                T::default()
            }
        };
        Ok(Self { file, value: Mutex::new(value) })
    }

    pub fn get(&self) -> T {
        lock(&self.value).clone()
    }

    pub fn read<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        f(&lock(&self.value))
    }

    /// Applies a change and saves it. Returns what `f` returns.
    pub fn change<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        let mut v = lock(&self.value);
        let old = v.clone();
        let r = f(&mut v);
        if *v != old
            && let Err(e) = store::write_json(&self.file, &*v)
        {
            tracing::error!("cannot save {}: {e:#}", self.file.display());
        }
        r
    }
}

/// A panic elsewhere must not stop printing, so poisoning is ignored.
pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Runs something slow away from the network tasks.
pub(crate) async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f).await.context("the operation crashed")?
}

fn load_key(dir: &Path) -> Result<SecretKey> {
    let file = dir.join("key");
    match std::fs::read(&file) {
        Ok(b) => {
            let b: [u8; 32] = b.try_into().ok().context("the key file is damaged")?;
            Ok(SecretKey::from_bytes(&b))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let bytes = jambatan_core::random_bytes::<32>();
            store::write_atomic(&file, &bytes)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600))?;
            }
            Ok(SecretKey::from_bytes(&bytes))
        }
        Err(e) => Err(e).context("cannot read the key file"),
    }
}

impl Node {
    /// Starts the device. Must be called inside a Tokio runtime. Never waits
    /// for the network: that part starts by itself and keeps trying.
    pub fn start(o: Options) -> Result<Self> {
        store::create_private_dir(&o.dir)?;
        let key = load_key(&o.dir)?;
        let cfg = Saved::<Config>::load(o.dir.join("config.json"))?;
        cfg.change(|c| {
            if c.device_name.is_empty() {
                c.device_name = clean_name(&o.device_name);
            }
        });
        let inner = Arc::new(Inner {
            host: HostState::load(&o.dir),
            client: ClientState::load(&o.dir),
            devices: Saved::load(o.dir.join("devices.json"))?,
            hosts: Saved::load(o.dir.join("hosts.json"))?,
            presets: Saved::load(o.dir.join("presets.json"))?,
            cfg,
            key,
            backend: o.backend,
            port: o.port,
            force_offline: o.force_offline,
            dir: o.dir,
            net: watch::Sender::new(None),
            net_error: Mutex::default(),
            multicast_error: Mutex::default(),
            borrowed: Mutex::default(),
            update: Mutex::default(),
            updating: tokio::sync::Mutex::default(),
            net_restart: Notify::new(),
            closing: AtomicBool::new(false),
            rev: watch::Sender::new(1),
        });
        tokio::spawn(net::run(inner.clone()));
        if update::SUPPORTED && !inner.force_offline {
            tokio::spawn(update::watch(inner.clone()));
        }
        if inner.backend.is_some() {
            host::start(&inner);
        }
        client::start(&inner);
        Ok(Self(inner))
    }

    pub fn id(&self) -> String {
        self.0.id()
    }

    /// Changes whenever something visible changed.
    pub fn revision(&self) -> watch::Receiver<u64> {
        self.0.rev.subscribe()
    }

    /// Names of printers in this system that lead to another computer through
    /// us. They are never shared onwards.
    pub fn set_borrowed(&self, names: Vec<String>) {
        *lock(&self.0.borrowed) = names;
    }

    /// Makes whoever shows this device look again.
    pub fn touch(&self) {
        self.0.touch();
    }

    /// The system says that the network is different now.
    pub async fn network_changed(&self) {
        self.0.network_changed().await;
    }

    pub async fn shutdown(&self) {
        self.0.closing.store(true, Ordering::Relaxed);
        self.cut().await;
    }

    /// Drops all connections at once, like a broken network. The device comes
    /// back by itself.
    pub async fn cut(&self) {
        let ep = self.0.net.borrow().clone();
        if let Some(ep) = ep {
            ep.close().await;
        }
    }

    /// Whether there are printers here and devices that may use them.
    pub fn shares_something(&self) -> bool {
        self.0.hosted().iter().any(|p| p.shared) && self.0.devices.read(|d| !d.is_empty())
    }

    pub fn config(&self) -> Config {
        self.0.cfg.get()
    }
}

impl Inner {
    pub fn id(&self) -> String {
        self.key.public().to_string()
    }

    pub fn is_host(&self) -> bool {
        self.backend.is_some()
    }

    pub fn touch(&self) {
        self.rev.send_modify(|r| *r += 1);
    }

    pub fn endpoint(&self) -> Option<Endpoint> {
        self.net.borrow().clone()
    }

    pub async fn network_changed(&self) {
        if let Some(ep) = self.endpoint() {
            ep.network_change().await;
        }
        self.client.wake_all();
    }

    pub fn save_job(&self, job: &Job, folder: &str) {
        let file = self.dir.join(folder).join(&job.id).join("job.json");
        if let Err(e) = store::write_json(&file, job) {
            tracing::error!("cannot save job {}: {e:#}", job.id);
        }
    }
}

/// Names come from other people: one line, reasonable length.
pub(crate) fn clean_name(s: &str) -> String {
    let s: String = s.chars().filter(|c| !c.is_control()).take(120).collect();
    s.trim().to_string()
}
