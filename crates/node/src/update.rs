//! New versions, from the releases of this project on GitHub.
//!
//! The end of `Jambatan-Setup.exe` says which version the release holds and
//! what both of its files must look like, signed with the key that also signs
//! the Android app (`installer/sign.py` writes it). So the name of a release
//! does not matter, a look costs a few kilobytes, and files that anybody else
//! put there are refused.

use crate::{Inner, Internet, lock};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, prelude::BASE64_STANDARD};
use ring::digest;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

const MARK: &[u8] = b"\nJAMBATAN-RELEASE ";
/// Where the end of the file is looked for. The signature takes 684 letters.
const END: u64 = 4096;
const DAY: Duration = Duration::from_secs(24 * 3600);

/// Where releases are and who may sign them.
pub struct Source {
    pub url: Cow<'static, str>,
    pub key: Cow<'static, [u8]>,
}

impl Source {
    fn ours() -> Self {
        // Tests are built with an address and a key of their own.
        if let Some((url, key)) = option_env!("JAMBATAN_TEST_UPDATES").and_then(|t| t.split_once(' ')) {
            return Self { url: url.into(), key: BASE64_STANDARD.decode(key).unwrap_or_default().into() };
        }
        Self {
            url: "https://github.com/Qwertyysl/JambatanPrinter/releases/latest/download".into(),
            key: include_bytes!("../release-key.der").into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
struct File {
    size: u64,
    sha256: String,
}

/// What a release says about itself.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Release {
    pub version: String,
    windows: File,
    android: File,
}

/// What both apps show.
#[derive(Clone, Debug, Default, Serialize)]
pub struct State {
    /// A version newer than this one.
    pub newer: Option<String>,
    pub checked_ms: u64,
    pub error: String,
    pub got: u64,
    pub size: u64,
}

fn number(v: &str) -> Option<[u32; 3]> {
    let mut n = v.split('.').map(|p| p.parse().ok());
    let all = [n.next()??, n.next()??, n.next()??];
    n.next().is_none().then_some(all)
}

fn newer(a: &str, than: &str) -> bool {
    matches!((number(a), number(than)), (Some(a), Some(b)) if a > b)
}

fn is(f: &File, bytes: &[u8]) -> bool {
    let hash: String = digest::digest(&digest::SHA256, bytes).as_ref().iter().map(|b| format!("{b:02x}")).collect();
    f.size == bytes.len() as u64 && f.sha256 == hash
}

/// Reads and checks the end of the Windows file. `None` if it has no such end,
/// like the versions before 0.1.2.
fn read_end(end: &[u8], key: &[u8]) -> Result<Option<(Release, usize)>> {
    let Some(at) = end.windows(MARK.len()).rposition(|w| w == MARK) else { return Ok(None) };
    let text = std::str::from_utf8(&end[at + MARK.len()..]).context("the release is damaged")?;
    let (about, signature) = text.trim_end().split_once('\n').context("the release is damaged")?;
    let signature = BASE64_STANDARD.decode(signature).context("the release is damaged")?;
    ring::signature::UnparsedPublicKey::new(&ring::signature::RSA_PKCS1_2048_8192_SHA256, key)
        .verify(about.as_bytes(), &signature)
        .ok()
        .context("the release is not signed by the makers of Jambatan")?;
    Ok(Some((serde_json::from_str(about)?, end.len() - at)))
}

fn web(s: &Source) -> Result<reqwest::Client> {
    // Files here are public, so the key exchange needs no protection against
    // computers of the future.
    #[expect(deprecated)]
    let ring = rustls::crypto::ring::default_provider();
    // The same way for all systems: Android has no list of its own that
    // could be read from here.
    let tls = rustls::ClientConfig::builder_with_provider(Arc::new(ring))
        .with_safe_default_protocol_versions()?
        .with_root_certificates(rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() })
        .with_no_client_auth();
    Ok(reqwest::Client::builder()
        .tls_backend_preconfigured(tls)
        .https_only(s.url.starts_with("https:"))
        .user_agent("Jambatan")
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(30))
        .build()?)
}

async fn part(web: &reqwest::Client, url: &str, from: u64, to: u64) -> Result<reqwest::Response> {
    let r = web.get(url).header("Range", format!("bytes={from}-{to}")).send().await.context("GitHub cannot be reached")?;
    ensure!(r.status() == 206, "GitHub answers {}", r.status());
    Ok(r)
}

/// The latest release, if it says what it is.
pub async fn latest(s: &Source) -> Result<Option<Release>> {
    let (web, url) = (web(s)?, format!("{}/Jambatan-Setup.exe", s.url));
    let first = part(&web, &url, 0, 0).await?;
    let size = first.headers().get("content-range").and_then(|v| v.to_str().ok()?.rsplit_once('/')?.1.parse::<u64>().ok());
    let size = size.filter(|s| *s > 0).context("GitHub does not say how large the file is")?;
    let end = part(&web, &url, size.saturating_sub(END), size - 1).await?.bytes().await?;
    Ok(read_end(&end, &s.key)?.map(|(r, _)| r))
}

/// Loads this system's file of the release into `dir` and checks it.
pub async fn fetch(s: &Source, android: bool, dir: &Path, mut progress: impl FnMut(u64, u64)) -> Result<(PathBuf, String)> {
    let release = latest(s).await?.context("the latest release has no signature")?;
    ensure!(newer(&release.version, env!("CARGO_PKG_VERSION")), "this version is the latest");
    let (name, file) = if android { ("Jambatan.apk", &release.android) } else { ("Jambatan-Setup.exe", &release.windows) };
    let mut r = web(s)?.get(format!("{}/{name}", s.url)).send().await.context("GitHub cannot be reached")?;
    ensure!(r.status() == 200, "GitHub answers {}", r.status());
    let most = file.size + if android { 0 } else { END };
    let mut all = Vec::with_capacity(most.min(100 << 20) as usize);
    while let Some(c) = r.chunk().await.context("the download stopped")? {
        all.extend_from_slice(&c);
        ensure!(all.len() as u64 <= most, "{name} is not the file that belongs to the release");
        progress(all.len() as u64, file.size);
    }
    check(&all, file, android, &s.key).with_context(|| format!("{name} is not the file that belongs to the release"))?;
    let path = dir.join(name);
    std::fs::create_dir_all(dir)?;
    std::fs::File::create(&path)?.write_all(&all)?;
    Ok((path, release.version))
}

fn check(all: &[u8], file: &File, android: bool, key: &[u8]) -> Result<()> {
    let end = if android { 0 } else { read_end(&all[all.len().saturating_sub(END as usize)..], key)?.context("no signature")?.1 };
    ensure!(is(file, &all[..all.len() - end]), "its content differs");
    Ok(())
}

/// Checks the downloaded installer again through a handle that keeps every
/// other program from changing it, until the handle is dropped.
#[cfg(windows)]
pub fn hold(path: &Path) -> Result<std::fs::File> {
    use std::io::Read;
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 1;
    let mut f = std::fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).open(path)?;
    let mut all = vec![];
    f.read_to_end(&mut all)?;
    let key = Source::ours().key;
    let (release, _) = read_end(&all[all.len().saturating_sub(END as usize)..], &key)?.context("no signature")?;
    check(&all, &release.windows, false, &key)?;
    ensure!(newer(&release.version, env!("CARGO_PKG_VERSION")), "this version is the latest");
    Ok(f)
}

/// A download by the program that also runs the result.
pub async fn fetch_ours(dir: &Path, progress: impl FnMut(u64, u64)) -> Result<PathBuf> {
    Ok(fetch(&Source::ours(), cfg!(target_os = "android"), dir, progress).await?.0)
}

/// Whether there are releases for this system.
pub const SUPPORTED: bool = cfg!(any(windows, target_os = "android")) || option_env!("JAMBATAN_TEST_UPDATES").is_some();

pub(crate) async fn look(n: &Inner) -> Result<()> {
    ensure!(SUPPORTED, "there are no releases for this system");
    let r = latest(&Source::ours()).await;
    {
        let mut s = lock(&n.update);
        s.checked_ms = jambatan_core::now_ms();
        s.error = r.as_ref().err().map(|e| format!("{e:#}")).unwrap_or_default();
        if let Ok(r) = &r {
            s.newer = r.as_ref().map(|r| r.version.clone()).filter(|v| newer(v, env!("CARGO_PKG_VERSION")));
        }
    }
    n.touch();
    r.map(drop)
}

/// For Android, where the core loads the file and the app hands it over.
pub(crate) async fn load(n: &Inner) -> Result<PathBuf> {
    let Ok(_one) = n.updating.try_lock() else { bail!("the update is being loaded already") };
    let mut shown = 0;
    let r = fetch_ours(&n.dir.join("update"), |got, size| {
        (lock(&n.update).got, lock(&n.update).size) = (got, size);
        if got == size || got > shown + (512 << 10) {
            shown = got;
            n.touch();
        }
    })
    .await;
    (lock(&n.update).got, lock(&n.update).size) = (0, 0);
    n.touch();
    r
}

/// Looks once a day, unless the user does not want it.
pub(crate) async fn watch(n: Arc<Inner>) {
    let _ = std::fs::remove_dir_all(n.dir.join("update"));
    tokio::time::sleep(Duration::from_secs(10)).await;
    loop {
        let wanted = n.cfg.read(|c| c.check_updates && c.internet != Internet::Off);
        let failed = wanted && look(&n).await.inspect_err(|e| tracing::info!("no look for a new version: {e:#}")).is_err();
        tokio::time::sleep(if failed { DAY / 12 } else { DAY }).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    /// A release made by the script that makes the real ones.
    fn release(dir: &Path, version: &str) -> Source {
        let run = |c: &mut Command| {
            let o = c.output().unwrap();
            assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
            o.stdout
        };
        let key = dir.join("key.pem");
        run(Command::new("openssl").args(["genrsa", "-out"]).arg(&key).arg("2048"));
        std::fs::write(dir.join("Jambatan-Setup.exe"), vec![7; 300_000]).unwrap();
        std::fs::write(dir.join("Jambatan.apk"), vec![9; 200_000]).unwrap();
        let sign = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../installer/sign.py");
        let python = if cfg!(windows) { "python" } else { "python3" };
        run(Command::new(python).arg(sign).arg(dir).arg(version).arg(&key));
        let der = run(Command::new("openssl").args(["rsa", "-RSAPublicKey_out", "-outform", "DER", "-in"]).arg(&key));
        Source { url: serve(dir.into()).into(), key: der.into() }
    }

    /// A small web server that knows ranges.
    fn serve(dir: PathBuf) -> String {
        use std::io::{BufRead, BufReader};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || {
            for c in l.incoming() {
                let mut c = c.unwrap();
                let lines: Vec<String> = BufReader::new(&c).lines().map_while(Result::ok).take_while(|l| !l.is_empty()).collect();
                let all = std::fs::read(dir.join(lines[0].split(['/', ' ']).nth(2).unwrap())).unwrap();
                let range = lines.iter().find_map(|l| l.to_lowercase().strip_prefix("range: bytes=").map(str::to_string));
                let (status, body, extra) = match range {
                    Some(r) => {
                        let (a, b) = r.split_once('-').unwrap();
                        let (a, b): (usize, usize) = (a.parse().unwrap(), b.parse().unwrap());
                        ("206 Partial Content", &all[a..=b], format!("Content-Range: bytes {a}-{b}/{}\r\n", all.len()))
                    }
                    None => ("200 OK", &all[..], String::new()),
                };
                let _ = write!(c, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n{extra}\r\n", body.len());
                let _ = c.write_all(body);
            }
        });
        url
    }

    #[tokio::test]
    async fn a_signed_release_is_found_and_loaded() {
        let (from, to) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let s = release(from.path(), "99.0.1");
        assert_eq!(latest(&s).await.unwrap().unwrap().version, "99.0.1");
        for android in [true, false] {
            let mut seen = 0;
            let (path, _) = fetch(&s, android, to.path(), |got, _| seen = got).await.unwrap();
            let there = std::fs::read(&path).unwrap();
            assert_eq!(seen, there.len() as u64);
            assert_eq!(there, std::fs::read(from.path().join(path.file_name().unwrap())).unwrap());
        }
    }

    #[tokio::test]
    async fn anything_else_is_refused() {
        let (from, to) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let s = release(from.path(), "99.0.1");
        let stranger = Source { url: s.url.clone(), key: include_bytes!("../release-key.der").into() };
        assert!(format!("{:#}", latest(&stranger).await.unwrap_err()).contains("not signed"));
        let refused = async |file: &str, android: bool| {
            let path = from.path().join(file);
            let good = std::fs::read(&path).unwrap();
            let mut bad = good.clone();
            bad[1000] ^= 1;
            std::fs::write(&path, bad).unwrap();
            let e = fetch(&s, android, to.path(), |_, _| {}).await.unwrap_err();
            assert!(format!("{e:#}").contains("not the file"), "{e:#}");
            assert!(!to.path().join(file).exists());
            std::fs::write(&path, good).unwrap();
        };
        refused("Jambatan.apk", true).await;
        refused("Jambatan-Setup.exe", false).await;
        // A changed version number.
        let path = from.path().join("Jambatan-Setup.exe");
        let mut all = std::fs::read(&path).unwrap();
        let at = all.windows(6).rposition(|w| w == b"99.0.1").unwrap();
        all[at + 5] = b'2';
        std::fs::write(&path, &all).unwrap();
        assert!(latest(&s).await.is_err());
        // A release without the signed end is no update.
        std::fs::write(&path, vec![7; 300_000]).unwrap();
        assert_eq!(latest(&s).await.unwrap(), None);
    }

    #[tokio::test]
    async fn an_older_release_is_not_installed() {
        let (from, to) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let s = release(from.path(), "0.0.9");
        assert!(fetch(&s, false, to.path(), |_, _| {}).await.unwrap_err().to_string().contains("latest"));
        assert!(newer("0.1.10", "0.1.9") && newer("1.0.0", "0.9.9"));
        assert!(!newer("0.1.2", "0.1.2") && !newer("0.1", "0.0.1") && !newer("x", "0.0.1"));
    }

    /// Whoever uploads the files of `dist` gets a release that apps accept.
    #[test]
    fn the_files_in_dist_belong_together() {
        let dist = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../dist");
        let key = include_bytes!("../release-key.der");
        let (setup, apk) = (std::fs::read(dist.join("Jambatan-Setup.exe")).unwrap(), std::fs::read(dist.join("Jambatan.apk")).unwrap());
        let (release, _) = read_end(&setup[setup.len() - END as usize..], key).unwrap().unwrap();
        check(&setup, &release.windows, false, key).unwrap();
        check(&apk, &release.android, true, key).unwrap();
        assert!(!newer(&release.version, env!("CARGO_PKG_VERSION")));
    }
}
