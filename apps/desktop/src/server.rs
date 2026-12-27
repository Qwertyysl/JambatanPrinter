//! The part that keeps running: shares printers and delivers jobs.

use anyhow::Result;
use jambatan_agent::{Agent, PORT};
use jambatan_engine::isolated::Isolated;
use jambatan_core::store;
use jambatan_node::{Config, Node, Options, Role};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Writes the log to a file that cannot grow without end.
pub fn log_to(dir: &Path) {
    let _ = std::fs::create_dir_all(dir);
    let file = dir.join("jambatan.log");
    if std::fs::metadata(&file).is_ok_and(|m| m.len() > 4 << 20) {
        let _ = std::fs::rename(&file, dir.join("jambatan.old.log"));
    }
    if let Ok(f) = std::fs::OpenOptions::new().create(true).append(true).open(&file) {
        let _ = tracing_subscriber::fmt().with_env_filter(filter()).with_ansi(false).with_writer(std::sync::Mutex::new(f)).try_init();
    }
}

fn filter() -> tracing_subscriber::EnvFilter {
    let wanted = std::env::var("JAMBATAN_LOG");
    tracing_subscriber::EnvFilter::new(wanted.as_deref().unwrap_or("warn,jambatan=info,jambatan_node=info,jambatan_engine=info,jambatan_agent=info"))
}

fn computer_name() -> String {
    let name = std::env::var(if cfg!(windows) { "COMPUTERNAME" } else { "HOSTNAME" }).ok();
    name.or_else(|| std::fs::read_to_string("/etc/hostname").ok()).map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).unwrap_or_else(|| "PC".into())
}

/// Asks printer drivers in a process of their own, see [`Isolated`].
pub fn drivers(dir: &Path, as_service: bool) -> Isolated {
    let dir = dir.join("driver");
    let mut b = Isolated::new(move || {
        let program = std::env::current_exe().unwrap_or_else(|_| "jambatan".into());
        let mut c = std::process::Command::new(program);
        c.arg("driver").arg(&dir).arg(if as_service { "service" } else { "user" });
        c
    });
    b.system = !cfg!(debug_assertions) || std::env::var_os("JAMBATAN_VIRTUAL").is_none();
    b
}

/// That process.
pub fn answer_for_drivers(dir: &Path, as_service: bool) {
    // The output goes to the log of the program that asks.
    let _ = tracing_subscriber::fmt().with_env_filter(filter()).with_ansi(false).without_time().try_init();
    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::Diagnostics::Debug::*;
        // No message box when a driver crashes.
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX);
    }
    #[cfg(debug_assertions)]
    if let Some(d) = std::env::var_os("JAMBATAN_VIRTUAL") {
        return jambatan_engine::isolated::serve(&jambatan_engine::virtual_printer::VirtualBackend::new(d.into()));
    }
    jambatan_engine::isolated::serve(&*jambatan_engine::system_backend(dir, as_service));
}

/// Runs until `stop` returns, and starts anew when the computer gets another
/// role: a client has nothing in memory that belongs to a server.
pub fn serve(dir: &Path, as_service: bool, mut stop: impl AsyncFnMut()) -> Result<()> {
    while block_on(serve_as_chosen(dir, as_service, &mut stop))? {}
    Ok(())
}

/// Returns true if the role changed. Closes connections properly so that
/// other devices notice at once.
async fn serve_as_chosen(dir: &Path, as_service: bool, stop: &mut impl AsyncFnMut()) -> Result<bool> {
    std::fs::create_dir_all(dir)?;
    let role = role(dir);
    tracing::info!(?role, "starting");
    let node = Node::start(Options {
        dir: dir.into(),
        backend: (role == Role::Server).then(|| Arc::new(drivers(dir, as_service)) as _),
        device_name: computer_name(),
        port: jambatan_core::proto::DEFAULT_PORT,
        force_offline: false,
    })?;
    if node.config().role != role {
        node.call("settings.set", json!({ "role": role })).await?;
    }
    let agent = Agent::new(node.clone(), dir.into())?;
    let over = Arc::new(AtomicBool::new(false));
    std::thread::spawn({
        let (node, over) = (node.clone(), over.clone());
        move || keep_awake(&node, &over)
    });
    let mut changes = node.revision();
    let another_role = async {
        while node.config().role == role {
            let _ = changes.changed().await;
        }
        // Whoever changed it still waits for the answer.
        tokio::time::sleep(Duration::from_millis(300)).await;
    };
    let result = tokio::select! {
        r = agent.run(PORT) => r.map(|()| false),
        _ = stop() => Ok(false),
        _ = another_role => Ok(true),
    };
    over.store(true, Ordering::Relaxed);
    let _ = tokio::time::timeout(Duration::from_secs(3), node.shutdown()).await;
    result
}

/// The role that was chosen. Before there was a choice every computer was a
/// server, so one that let devices in stays one.
fn role(dir: &Path) -> Role {
    let filled = |f: &str| matches!(store::read_json::<Vec<Value>>(&dir.join(f)), Ok(Some(l)) if !l.is_empty());
    match store::read_json::<Config>(&dir.join("config.json")) {
        Ok(Some(c)) if c.role != Role::None => c.role,
        _ if filled("devices.json") => Role::Server,
        _ if filled("hosts.json") => Role::Client,
        _ => Role::None,
    }
}

/// A sleeping computer shares nothing, so it stays awake while it has
/// something to share. The screen may still go dark.
fn keep_awake(node: &Node, over: &AtomicBool) {
    #[cfg(windows)]
    {
        use windows::Win32::System::Power::{ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState};
        let mut now = false;
        while !over.load(Ordering::Relaxed) {
            let want = node.config().keep_awake && node.shares_something();
            if want != now {
                // The wish belongs to this thread and ends with it.
                let flags = if want { ES_CONTINUOUS | ES_SYSTEM_REQUIRED } else { ES_CONTINUOUS };
                unsafe { SetThreadExecutionState(flags) };
                now = want;
            }
            std::thread::sleep(Duration::from_secs(5));
        }
    }
    #[cfg(not(windows))]
    {
        // systemd's lock lasts as long as this program is running.
        let mut child: Option<std::process::Child> = None;
        loop {
            let want = !over.load(Ordering::Relaxed) && node.config().keep_awake && node.shares_something();
            match (&mut child, want) {
                (None, true) => {
                    child = std::process::Command::new("systemd-inhibit")
                        .args(["--what=sleep", "--who=Jambatan", "--why=Sharing printers", "tail", "-f", "/dev/null"])
                        .arg(format!("--pid={}", std::process::id()))
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .spawn()
                        .ok();
                    if child.is_none() {
                        return; // no systemd here
                    }
                }
                (Some(c), false) => {
                    let _ = c.kill();
                    let _ = c.wait();
                    child = None;
                }
                _ => {}
            }
            if over.load(Ordering::Relaxed) {
                return;
            }
            std::thread::sleep(Duration::from_secs(5));
        }
    }
}

fn block_on<T>(work: impl Future<Output = Result<T>>) -> Result<T> {
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
    let result = runtime.block_on(work);
    // Does not wait for a driver that hangs.
    runtime.shutdown_background();
    result
}

pub fn run_in_console() -> Result<()> {
    let _ = tracing_subscriber::fmt().with_env_filter(filter()).with_writer(std::io::stderr).try_init();
    let stop = async || {
        #[cfg(unix)]
        {
            use tokio::signal::unix::{SignalKind, signal};
            let mut term = signal(SignalKind::terminate()).expect("signals work");
            tokio::select! {
                _ = term.recv() => {}
                _ = tokio::signal::ctrl_c() => {}
            }
        }
        #[cfg(not(unix))]
        let _ = tokio::signal::ctrl_c().await;
    };
    serve(&crate::api::user_dir(), false, stop)
}
