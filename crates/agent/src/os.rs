//! Adds and removes printers in the operating system.

use crate::{PORT, Queue};
use anyhow::{Context, Result, bail};
use std::process::Stdio;

pub fn uri(q: &Queue, scheme: &str) -> String {
    format!("{scheme}://127.0.0.1:{PORT}/ipp/print/{}", q.key)
}

async fn run(program: &str, args: &[&str], env: &[(&str, &str)]) -> Result<String> {
    let mut c = tokio::process::Command::new(program);
    c.args(args).envs(env.iter().copied()).stdin(Stdio::null()).kill_on_drop(true);
    #[cfg(windows)]
    c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let out = tokio::time::timeout(std::time::Duration::from_secs(120), c.output())
        .await
        .context("the printing system did not answer")?
        .with_context(|| format!("cannot run {program}"))?;
    if !out.status.success() {
        let e = String::from_utf8_lossy(&out.stderr);
        bail!("the printing system refused: {}", e.trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Runs PowerShell. Values go through the environment and are never part of
/// the script, so a printer name cannot become a command.
#[cfg(windows)]
async fn powershell(script: &str, env: &[(&str, &str)]) -> Result<String> {
    let script = format!("$ErrorActionPreference = 'Stop'; [Console]::OutputEncoding = [Text.Encoding]::UTF8; {script}");
    run("powershell.exe", &["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", &script], env).await
}

/// Windows starts to send a job while the program still prints it. In a quick
/// row of jobs it now and then does so before the spool file is there, and
/// deletes the job (event 372, error 2).
#[cfg(windows)]
pub async fn spool_first(q: &Queue) -> bool {
    let name = q.os_name.clone();
    match tokio::task::spawn_blocking(move || jambatan_engine::windows::print_after_spooling(&name)).await {
        Ok(Ok(())) => true,
        r => {
            tracing::warn!("{}: Windows does not spool first: {r:?}", q.os_name);
            false
        }
    }
}

#[cfg(windows)]
pub async fn add(q: &Queue, driver: Option<&str>) -> Result<()> {
    if let (Some(d), Some(port)) = (driver, q.raw_port) {
        let port = port.to_string();
        // Printer data goes to our own port; SNMP would only ask 127.0.0.1
        // about ink that it does not have.
        return powershell(
            "$p = \"Jambatan_$env:J_PORT\"; \
             if (-not (Get-PrinterPort -Name $p -ErrorAction SilentlyContinue)) { \
             Add-PrinterPort -Name $p -PrinterHostAddress '127.0.0.1' -PortNumber $env:J_PORT }; \
             Add-Printer -Name $env:J_NAME -DriverName $env:J_DRIVER -PortName $p",
            &[("J_NAME", &q.os_name), ("J_DRIVER", d), ("J_PORT", &port)],
        )
        .await
        .map(drop);
    }
    // The first releases of Windows 10 cannot do this.
    const SCRIPT: &str = "\
        if (-not (Get-Command Add-Printer).Parameters.ContainsKey('IppURL')) { \
            throw 'This Windows is too old to add the printer. Install the updates of Windows, or print files from the window of Jambatan.' }; \
        Add-Printer -Name $env:J_NAME -IppURL $env:J_URL";
    powershell(SCRIPT, &[("J_NAME", &q.os_name), ("J_URL", &uri(q, "http"))]).await?;
    spool_first(q).await;
    Ok(())
}

#[cfg(windows)]
pub async fn remove(q: &Queue) -> Result<()> {
    let port = q.raw_port.map(|p| p.to_string()).unwrap_or_default();
    powershell(
        "Get-Printer -Name $env:J_NAME -ErrorAction SilentlyContinue | Remove-Printer; \
         if ($env:J_PORT) { Remove-PrinterPort -Name \"Jambatan_$env:J_PORT\" -ErrorAction SilentlyContinue }",
        &[("J_NAME", &q.os_name), ("J_PORT", &port)],
    )
    .await
    .map(drop)
}

/// Windows reads a printer once. Adding it again makes it look again.
///
/// Windows deletes the old port some time after its printer. A printer added
/// before that gets the dying port and never prints, so this waits, and looks
/// at the result.
#[cfg(windows)]
pub async fn refresh(q: &Queue) -> Result<()> {
    const SCRIPT: &str = "\
        $n = $env:J_NAME; \
        function Port { (Get-Printer -Name $n -ErrorAction SilentlyContinue).PortName }; \
        function Has($p) { [bool](Get-PrinterPort -Name $p -ErrorAction SilentlyContinue) }; \
        $default = (Get-CimInstance Win32_Printer -Filter 'Default=TRUE' -ErrorAction SilentlyContinue).Name -eq $n; \
        for ($try = 1; ; $try++) { \
            $old = Port; \
            if ($old) { \
                Remove-Printer -Name $n; \
                for ($i = 0; $i -lt 40 -and (Has $old); $i++) { \
                    Remove-PrinterPort -Name $old -ErrorAction SilentlyContinue; Start-Sleep -Milliseconds 500 } }; \
            Add-Printer -Name $n -IppURL $env:J_URL; \
            Start-Sleep -Seconds 2; \
            if (Has (Port)) { break }; \
            if ($try -eq 3) { throw 'Windows did not make a port for the printer' } }; \
        if ($default) { (New-Object -ComObject WScript.Network).SetDefaultPrinter($n) }; \
        \"port $old replaced by $(Port), try $try, waited $i\"";
    let said = powershell(SCRIPT, &[("J_NAME", &q.os_name), ("J_URL", &uri(q, "http"))]).await?;
    tracing::info!("{}: {}", q.os_name, said.trim());
    spool_first(q).await;
    Ok(())
}

#[cfg(unix)]
pub async fn refresh(q: &Queue) -> Result<()> {
    add(q, None).await
}

/// Printer drivers installed on this computer.
#[cfg(windows)]
pub async fn drivers() -> Result<Vec<String>> {
    let out = powershell("Get-PrinterDriver | ForEach-Object Name | Sort-Object -Unique", &[]).await?;
    Ok(out.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect())
}

/// CUPS allows no spaces in names; the readable one goes into the description.
#[cfg(unix)]
fn cups_name(q: &Queue) -> String {
    let s: String = q.os_name.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).take(80).collect();
    format!("{}_{}", s.trim_matches('_'), &q.key[..4])
}

#[cfg(unix)]
pub async fn add(q: &Queue, driver: Option<&str>) -> Result<()> {
    let (name, model) = (cups_name(q), driver.unwrap_or("everywhere"));
    let uri = match q.raw_port {
        Some(p) => format!("socket://127.0.0.1:{p}"),
        None => uri(q, "ipp"),
    };
    run("lpadmin", &["-p", &name, "-E", "-v", &uri, "-m", model, "-D", &q.os_name], &[]).await?;
    if driver.is_none() {
        // CUPS starts with one-sided whatever the printer says.
        let duplex = match q.defaults.sides.as_str() {
            "two-sided-long-edge" => "Duplex=DuplexNoTumble",
            "two-sided-short-edge" => "Duplex=DuplexTumble",
            _ => "Duplex=None",
        };
        let color = if q.defaults.color == "monochrome" { "ColorModel=Gray" } else { "ColorModel=RGB" };
        run("lpadmin", &["-p", &name, "-o", duplex, "-o", color], &[]).await?;
    }
    Ok(())
}

#[cfg(unix)]
pub async fn remove(q: &Queue) -> Result<()> {
    match run("lpadmin", &["-x", &cups_name(q)], &[]).await {
        // Removed by hand already.
        Err(e) if format!("{e:#}").contains("does not exist") => Ok(()),
        r => r.map(drop),
    }
}

#[cfg(unix)]
pub async fn drivers() -> Result<Vec<String>> {
    let out = run("lpinfo", &["-m"], &[]).await?;
    Ok(out.lines().filter_map(|l| l.split_whitespace().next()).map(str::to_string).collect())
}
