//! Runs under the Windows service manager, so that printers are shared before
//! anyone logs in.

use crate::{api, server};
use anyhow::Result;
use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;
use windows_service::service::*;
use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
use windows_service::{define_windows_service, service_dispatcher};

const NAME: &str = "Jambatan";

define_windows_service!(entry, main);

pub fn run() -> Result<()> {
    Ok(service_dispatcher::start(NAME, entry)?)
}

fn main(_: Vec<OsString>) {
    let dir = api::service_dir();
    server::log_to(&dir);
    if let Err(e) = serve(&dir) {
        tracing::error!("the service stopped: {e:#}");
    }
}

fn serve(dir: &Path) -> Result<()> {
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let stop = std::sync::Mutex::new(Some(stop));
    let status = service_control_handler::register(NAME, move |c| match c {
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        ServiceControl::Stop | ServiceControl::Shutdown => {
            drop(stop.lock().ok().and_then(|mut s| s.take()));
            ServiceControlHandlerResult::NoError
        }
        _ => ServiceControlHandlerResult::NotImplemented,
    })?;
    let report = |state, exit| {
        status.set_service_status(ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: state,
            controls_accepted: if state == ServiceState::Running { ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN } else { ServiceControlAccept::empty() },
            exit_code: ServiceExitCode::Win32(exit),
            checkpoint: 0,
            wait_hint: Duration::from_secs(10),
            process_id: None,
        })
    };
    report(ServiceState::Running, 0)?;
    lock_down(dir);
    let result = server::runtime()?.block_on(server::serve(dir.into(), true, async {
        let _ = stopped.await;
    }));
    // Another exit code than 0 makes Windows start it again.
    report(ServiceState::Stopped, result.is_err() as u32)?;
    result
}

/// The folder holds this computer's private key and other people's documents.
/// Only the token for the window may be read by whoever is logged in.
fn lock_down(dir: &Path) {
    let token = dir.join("local-token");
    let _ = std::fs::create_dir_all(dir);
    let icacls = |path: &Path, args: &[&str]| {
        use std::os::windows::process::CommandExt;
        let r = std::process::Command::new("icacls.exe").arg(path).args(args).arg("/Q").creation_flags(0x0800_0000).output();
        if !r.as_ref().is_ok_and(|o| o.status.success()) {
            tracing::error!("cannot protect {}: {r:?}", path.display());
        }
    };
    // Well-known groups by number, because their names are translated:
    // SYSTEM, Administrators, people logged in at this computer.
    icacls(dir, &["/setowner", "*S-1-5-32-544"]);
    icacls(dir, &["/inheritance:r", "/grant:r", "*S-1-5-18:(OI)(CI)F", "*S-1-5-32-544:(OI)(CI)F"]);
    if !token.exists() {
        // Made here so that it has its permissions before anyone needs it.
        let t: String = jambatan_core::random_bytes::<32>().iter().map(|b| format!("{b:02x}")).collect();
        let _ = std::fs::write(&token, t);
    }
    icacls(&token, &["/grant:r", "*S-1-5-4:R"]);
}
