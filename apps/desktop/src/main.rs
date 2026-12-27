//! Jambatan for desktop computers. One program with several jobs:
//!
//! * without arguments: the window
//! * `background`: the icon next to the clock; shares and prints while the
//!   window is closed, unless the Windows service does that already
//! * `service`: started by Windows, works before anyone logs in
//! * `install-service`: makes that service, for the installer
//! * `update`: loads the latest release and installs it
//! * `serve`: the same in a console, for Linux and for looking at the log
//! * `driver`: started by the above to ask printer drivers
//! * `print`, `printers`, `status`: for scripts
#![cfg_attr(windows, windows_subsystem = "windows")]

mod api;
mod background;
mod cli;
mod lang;
mod server;
#[cfg(windows)]
mod service;
mod ui;
mod update;

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    #[cfg(windows)]
    if !matches!(args[..], [] | ["window" | "open", ..] | ["background"] | ["service"] | ["driver", ..]) {
        // A window program has no console of its own; use the caller's.
        use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
        let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
    }
    let result = match args[..] {
        [] | ["window"] => ui::run(""),
        // A page, or a link from another computer.
        ["window" | "open", what] => ui::run(what),
        ["background"] => background::run(),
        #[cfg(windows)]
        ["service"] => service::run(),
        #[cfg(windows)]
        ["install-service"] => service::install(),
        ["update"] => update::install(|_, _| {}),
        ["serve"] => server::run_in_console(),
        ["driver", dir, whose] => {
            server::answer_for_drivers(dir.as_ref(), whose == "service");
            Ok(())
        }
        _ => cli::run(&args),
    };
    match result {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e:#}");
            tracing::error!("{e:#}");
            std::process::ExitCode::FAILURE
        }
    }
}
