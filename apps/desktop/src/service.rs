//! Runs under the Windows service manager, so that printers are shared before
//! anyone logs in.

use crate::{api, server};
use anyhow::{Context, Result};
use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;
use windows_service::service::*;
use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};
use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
use windows_service::{define_windows_service, service_dispatcher};

pub const NAME: &str = "Jambatan";

define_windows_service!(entry, main);

/// Whether the service does its work, as shown in the settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Health {
    /// Runs, and starts by itself with the computer.
    Good,
    Stopped,
    /// Runs now, but would not after a restart.
    NotAutomatic,
    #[default]
    Missing,
}

pub fn health() -> Health {
    let look = || -> windows_service::Result<Health> {
        let all = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
        let ours = all.open_service(NAME, ServiceAccess::QUERY_STATUS | ServiceAccess::QUERY_CONFIG)?;
        Ok(match (ours.query_status()?.current_state, ours.query_config()?.start_type) {
            (_, t) if t != ServiceStartType::AutoStart => Health::NotAutomatic,
            (ServiceState::Running | ServiceState::StartPending, _) => Health::Good,
            _ => Health::Stopped,
        })
    };
    look().unwrap_or_default()
}

/// Makes the service, or repairs it if it is there, and starts it. Needs
/// administrator rights. An existing service is changed and not replaced:
/// Windows cannot delete one while any other program looks at it.
pub fn install() -> Result<()> {
    let info = ServiceInfo {
        name: NAME.into(),
        display_name: NAME.into(),
        service_type: ServiceType::OWN_PROCESS,
        start_type: ServiceStartType::AutoStart,
        error_control: ServiceErrorControl::Normal,
        executable_path: std::env::current_exe()?,
        launch_arguments: vec!["service".into()],
        dependencies: vec![],
        account_name: None,
        account_password: None,
    };
    let all = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE)
        .context("administrator rights are needed")?;
    let access = ServiceAccess::CHANGE_CONFIG | ServiceAccess::START | ServiceAccess::QUERY_STATUS;
    let ours = match all.open_service(NAME, access) {
        Ok(s) => {
            s.change_config(&info).context("Windows does not let the service be changed")?;
            s
        }
        Err(_) => all.create_service(&info, access).context("Windows does not accept the service")?,
    };
    ours.set_description("Shares this computer's printers with allowed devices.")?;
    let again = |s| ServiceAction { action_type: ServiceActionType::Restart, delay: Duration::from_secs(s) };
    ours.update_failure_actions(ServiceFailureActions {
        reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(86_400)),
        reboot_msg: None,
        command: None,
        actions: Some(vec![again(5), again(10), again(30)]),
    })?;
    // Also when it ends with an error instead of a crash.
    ours.set_failure_actions_on_non_crash_failures(true)?;
    if ours.query_status()?.current_state == ServiceState::Stopped {
        ours.start::<&str>(&[]).context("the service does not start")?;
    }
    for _ in 0..60 {
        if ours.query_status()?.current_state == ServiceState::Running {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    anyhow::bail!("the service does not start; its log is in {}", api::service_dir().display())
}

/// Asks the user for administrator rights and does [`install`] with them.
pub fn repair() -> Result<()> {
    elevated(&std::env::current_exe()?, "install-service")
        .with_context(|| format!("the service could not be repaired; its log is in {}", api::service_dir().display()))
}

/// Runs a program with administrator rights, which the user has to allow, and
/// waits for it.
pub fn elevated(program: &Path, args: &str) -> Result<()> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
    use windows::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
    use windows::core::{HSTRING, PCWSTR, w};
    let (exe, args) = (HSTRING::from(program), HSTRING::from(args));
    let mut i = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(exe.as_ptr()),
        lpParameters: PCWSTR(args.as_ptr()),
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut i) }.context("not allowed")?;
    let mut code = 1;
    unsafe {
        WaitForSingleObject(i.hProcess, 180_000);
        let _ = GetExitCodeProcess(i.hProcess, &mut code);
        let _ = CloseHandle(i.hProcess);
    }
    anyhow::ensure!(code == 0, "it ended with error {code}");
    Ok(())
}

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
    let (stop, stopped) = tokio::sync::watch::channel(false);
    let status = service_control_handler::register(NAME, move |c| match c {
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        ServiceControl::Stop | ServiceControl::Shutdown => {
            stop.send_replace(true);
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
    let result = server::serve(dir, true, async || {
        let _ = stopped.clone().wait_for(|s| *s).await;
    });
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
