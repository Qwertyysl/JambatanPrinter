//! The part that keeps running: shares printers and delivers jobs.

use anyhow::Result;
use jambatan_agent::{Agent, PORT};
use jambatan_engine::isolated::Isolated;
use jambatan_node::{Node, Options};
use std::path::{Path, PathBuf};
use std::sync::Arc;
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
    Isolated::new(move || {
        let program = std::env::current_exe().unwrap_or_else(|_| "jambatan".into());
        let mut c = std::process::Command::new(program);
        c.arg("driver").arg(&dir).arg(if as_service { "service" } else { "user" });
        c
    })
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

/// Runs until `stop` is done, then closes connections properly so that other
/// devices notice at once.
pub async fn serve(dir: PathBuf, as_service: bool, stop: impl Future<Output = ()>) -> Result<()> {
    std::fs::create_dir_all(&dir)?;
    let node = Node::start(Options {
        dir: dir.clone(),
        backend: Some(Arc::new(drivers(&dir, as_service))),
        device_name: computer_name(),
        port: jambatan_core::proto::DEFAULT_PORT,
        force_offline: false,
    })?;
    let agent = Agent::new(node.clone(), dir)?;
    std::thread::spawn({
        let node = node.clone();
        move || keep_awake(&node)
    });
    let result = tokio::select! {
        r = agent.run(PORT) => r,
        _ = stop => Ok(()),
    };
    let _ = tokio::time::timeout(Duration::from_secs(3), node.shutdown()).await;
    result
}

/// A sleeping computer shares nothing, so it stays awake while it has
/// something to share. The screen may still go dark.
fn keep_awake(node: &Node) {
    #[cfg(windows)]
    {
        use windows::Win32::System::Power::{ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState};
        let mut now = false;
        loop {
            let want = node.config().keep_awake && node.shares_something();
            if want != now {
                // The wish belongs to this thread, which never ends.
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
            let want = node.config().keep_awake && node.shares_something();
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
            std::thread::sleep(Duration::from_secs(5));
        }
    }
}

pub fn block_on<T>(work: impl Future<Output = Result<T>>) -> Result<T> {
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
    let result = runtime.block_on(work);
    // Does not wait for a driver that hangs.
    runtime.shutdown_background();
    result
}

pub fn run_in_console() -> Result<()> {
    let _ = tracing_subscriber::fmt().with_env_filter(filter()).with_writer(std::io::stderr).try_init();
    let stop = async {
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
    block_on(serve(crate::api::user_dir(), false, stop))
}
