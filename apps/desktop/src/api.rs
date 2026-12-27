//! Talks to the part of Jambatan that keeps running, over this computer's
//! own loopback interface.

use anyhow::{Context, Result, bail};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Where the Windows service keeps its data.
#[cfg(windows)]
pub fn service_dir() -> PathBuf {
    PathBuf::from(std::env::var_os("ProgramData").unwrap_or_else(|| r"C:\ProgramData".into())).join("Jambatan")
}

/// Where data lives when Jambatan runs for one person.
pub fn user_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("JAMBATAN_DIR") {
        return d.into();
    }
    #[cfg(windows)]
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    #[cfg(target_os = "macos")]
    let base = std::env::home_dir().map(|h| h.join("Library/Application Support"));
    #[cfg(all(unix, not(target_os = "macos")))]
    let base = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| std::env::home_dir().map(|h| h.join(".local/share")));
    base.unwrap_or_else(std::env::temp_dir).join(if cfg!(windows) { "Jambatan" } else { "jambatan" })
}

#[derive(Clone)]
pub struct Api {
    token: String,
    #[cfg_attr(not(windows), allow(dead_code))]
    /// The Windows service answers, not this person's own background program.
    pub service: bool,
}

impl Api {
    /// Finds the running part, if there is one.
    pub fn find() -> Option<Self> {
        let places = [
            #[cfg(windows)]
            (service_dir(), true),
            (user_dir(), false),
        ];
        places.into_iter().find_map(|(dir, service)| {
            let token = std::fs::read_to_string(dir.join("local-token")).ok()?.trim().to_string();
            let api = Self { token, service };
            api.call("status", Value::Null).is_ok().then_some(api)
        })
    }

    pub fn call(&self, method: &str, args: Value) -> Result<Value> {
        let body = args.to_string();
        self.send(method, "", &mut body.as_bytes(), body.len() as u64, Duration::from_secs(150))
    }

    pub fn get<T: DeserializeOwned>(&self, method: &str) -> Result<T> {
        Ok(serde_json::from_value(self.call(method, Value::Null)?)?)
    }

    /// Hands over a document together with how to print it.
    pub fn print(&self, file: &Path, args: &Value) -> Result<Value> {
        let mut f = std::fs::File::open(file).with_context(|| format!("{}", file.display()))?;
        let len = f.metadata()?.len();
        let extra = format!("x-args: {}\r\n", BASE64_STANDARD.encode(args.to_string()));
        self.send("client.print", &extra, &mut f, len, Duration::from_secs(600))
    }

    fn send(&self, method: &str, extra: &str, body: &mut dyn Read, len: u64, wait: Duration) -> Result<Value> {
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, jambatan_agent::PORT));
        let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(2)).context("Jambatan is not running")?;
        s.set_read_timeout(Some(wait))?;
        s.set_write_timeout(Some(Duration::from_secs(60)))?;
        write!(
            s,
            "POST /api/{method} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\n\
             Content-Length: {len}\r\nConnection: close\r\n{extra}\r\n",
            jambatan_agent::PORT,
            self.token
        )?;
        std::io::copy(&mut body.take(len), &mut s)?;
        let mut answer = Vec::new();
        s.read_to_end(&mut answer)?;
        let at = answer.windows(4).position(|w| w == b"\r\n\r\n").context("no answer")? + 4;
        let status = std::str::from_utf8(&answer[..at])?.split_whitespace().nth(1).unwrap_or_default();
        if status != "200" {
            bail!("Jambatan refused: {}", String::from_utf8_lossy(&answer[at..]));
        }
        let mut v: Value = serde_json::from_slice(&answer[at..])?;
        match v["error"].as_str() {
            Some(e) => bail!("{e}"),
            None => Ok(v["ok"].take()),
        }
    }
}
