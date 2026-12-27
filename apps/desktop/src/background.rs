//! The program that stays when the window is closed. On Windows it shows an
//! icon next to the clock. If the Windows service is there, it only does what
//! a service cannot: read this person's own printer settings.

use crate::api::{Api, user_dir};
use crate::server;
use anyhow::{Context, Result};
use jambatan_node::Hosted;
use serde_json::{Value, json};
use std::time::Duration;

/// Makes sure that the running part runs, and returns the way to it.
pub fn ensure() -> Result<Api> {
    if let Some(a) = Api::find() {
        return Ok(a);
    }
    start_program("background", None)?;
    for _ in 0..100 {
        std::thread::sleep(Duration::from_millis(150));
        if let Some(a) = Api::find() {
            return Ok(a);
        }
    }
    anyhow::bail!("the background part of Jambatan does not start; its log is in {}", user_dir().display())
}

pub fn start_program(what: &str, page: Option<&str>) -> Result<()> {
    let mut c = std::process::Command::new(std::env::current_exe()?);
    c.arg(what).args(page).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    #[cfg(unix)]
    {
        // It has to outlive the window.
        use std::os::unix::process::CommandExt;
        c.process_group(0);
    }
    c.spawn().context("cannot start Jambatan's background part")?;
    Ok(())
}

pub fn run() -> Result<()> {
    let dir = user_dir();
    std::fs::create_dir_all(&dir)?;
    let lock = std::fs::File::create(dir.join("background.lock"))?;
    if lock.try_lock().is_err() {
        return Ok(()); // it runs already
    }
    server::log_to(&dir);
    std::thread::spawn(server_when_needed);
    std::thread::spawn(look_after);
    #[cfg(windows)]
    tray::run()?;
    #[cfg(not(windows))]
    loop {
        std::thread::sleep(Duration::from_secs(3600));
    }
    #[cfg(windows)]
    Ok(())
}

/// Serves from here while nobody else does. The service may be installed or
/// removed at any time.
fn server_when_needed() {
    loop {
        if Api::find().is_none() {
            let r = server::runtime().map_err(Into::into).and_then(|r| r.block_on(server::serve(user_dir(), false, std::future::pending())));
            if let Err(e) = r {
                tracing::warn!("{e:#}");
            }
        }
        std::thread::sleep(Duration::from_secs(5));
    }
}

/// Opens the window when a new device asks to be let in, and hands this
/// person's printer settings to the service.
fn look_after() {
    let mut seen: Vec<String> = vec![];
    let mut rev = 0;
    loop {
        std::thread::sleep(Duration::from_secs(2));
        let Some(api) = Api::find() else { continue };
        while let Ok(r) = api.call("events.poll", json!({ "since": rev, "timeout_ms": 30_000 })) {
            rev = r["rev"].as_u64().unwrap_or_default();
            let pending: Vec<jambatan_node::Pending> = api.get("host.pending").unwrap_or_default();
            if pending.iter().any(|p| !seen.contains(&p.id)) {
                let _ = start_program("window", Some("share"));
            }
            seen = pending.into_iter().map(|p| p.id).collect();
            if api.service {
                hand_over_settings(&api);
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    }
}

/// Windows keeps printer settings per person. The service prints with those
/// of whoever uses this computer, so that the paper looks the same as when
/// they print from here.
fn hand_over_settings(api: &Api) {
    use base64::Engine;
    let own = jambatan_engine::system_backend(&user_dir().join("driver"), false);
    for p in api.get::<Vec<Hosted>>("host.printers").unwrap_or_default() {
        if let Ok(Some(d)) = own.user_defaults(&p.info.name) {
            let data = base64::prelude::BASE64_STANDARD.encode(d);
            let r: Result<Value> = api.call("host.defaults_set", json!({ "printer_id": p.info.id, "data": data }));
            if let Err(e) = r {
                tracing::info!("settings of {} not handed over: {e:#}", p.info.name);
            }
        }
    }
}

#[cfg(windows)]
mod tray {
    use super::start_program;
    use crate::lang::{self, t};
    use anyhow::Result;
    use std::sync::Arc;
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
    use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, GetMessageW, MSG, TranslateMessage};

    pub fn run() -> Result<()> {
        lang::set("");
        let png = image::load_from_memory(include_bytes!("../assets/icon.png"))?.to_rgba8();
        let small = image::imageops::resize(&png, 32, 32, image::imageops::FilterType::Lanczos3);
        let menu = Menu::new();
        let open = MenuItem::with_id("share", t("Buka Jambatan", "Open Jambatan"), true, None);
        let jobs = MenuItem::with_id("jobs", t("Kerja cetak", "Print jobs"), true, None);
        let quit = MenuItem::with_id("quit", t("Keluar", "Quit"), true, None);
        menu.append_items(&[&open, &jobs, &PredefinedMenuItem::separator(), &quit])?;
        let _icon = TrayIconBuilder::new()
            .with_tooltip(t("Jambatan – printer dikongsi", "Jambatan – sharing printers"))
            .with_icon(Icon::from_rgba(small.into_raw(), 32, 32)?)
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .build()?;
        MenuEvent::set_event_handler(Some(Arc::new(|e: MenuEvent| match e.id.0.as_str() {
            "quit" => std::process::exit(0),
            page => drop(start_program("window", Some(page))),
        })));
        TrayIconEvent::set_event_handler(Some(|e| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                let _ = start_program("window", Some("share"));
            }
        }));
        let mut m = MSG::default();
        while unsafe { GetMessageW(&mut m, None, 0, 0) }.as_bool() {
            unsafe {
                let _ = TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
        Ok(())
    }
}
