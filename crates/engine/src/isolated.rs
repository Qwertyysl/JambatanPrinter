//! Keeps printer drivers out of this process.
//!
//! A driver is a library of the printer's maker that runs inside whoever asks
//! it something. If it hangs or crashes, so does its caller. So a child
//! process does the asking, one call at a time, and is replaced when it does
//! not answer. Questions and answers are lines of JSON.

use crate::{Backend, Cancelled, PrintOutcome, PrintRequest, SpoolState};
use anyhow::{Context, Result, anyhow, bail};
use jambatan_core::{Caps, DocFormat, PrinterInfo, Settings};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Marks an answer, because a driver may write to the output as well.
const MARK: &str = "\u{1}answer ";
const CANCEL: &str = "cancel";
/// A cancelled job may finish the page it is at.
const CANCEL_TIME: Duration = Duration::from_secs(15);
/// How long the child waits for another question.
const LINGER: Duration = Duration::from_secs(10);

#[derive(Serialize, Deserialize)]
enum Ask {
    List,
    Caps { printer: String },
    CapsWith { printer: String, settings: Settings, preset: Option<Vec<u8>> },
    Print {
        printer: String,
        document: PathBuf,
        format: DocFormat,
        doc_name: String,
        settings: Settings,
        preset: Option<Vec<u8>>,
        output: Option<PathBuf>,
    },
    SpoolState { printer: String, spool_id: u32 },
    Cancel { printer: String, spool_id: u32 },
    UserDefaults { printer: String },
    SetDefaults { printer: String, data: Vec<u8> },
}

#[derive(Serialize, Deserialize)]
enum Answer {
    Ok(Value),
    Failed(String),
    Cancelled,
}

// ------------------------------------------------------------------ child

/// The child process: answers until the other side is gone.
pub fn serve(backend: &dyn Backend) {
    let cancelled = Arc::new(AtomicBool::new(false));
    let (send, asks) = channel();
    std::thread::spawn({
        let cancelled = cancelled.clone();
        move || {
            for line in std::io::stdin().lock().lines() {
                match line {
                    Ok(l) if l == CANCEL => cancelled.store(true, Ordering::SeqCst),
                    Ok(l) => drop(send.send(l)),
                    Err(_) => break,
                }
            }
            // Nobody is left to answer, and a driver may hang for ever.
            die();
        }
    });
    for line in asks {
        let answer = match serde_json::from_str(&line).map_err(Into::into).and_then(|a| act(backend, a, &cancelled)) {
            Ok(v) => Answer::Ok(v),
            Err(e) if e.is::<Cancelled>() => Answer::Cancelled,
            Err(e) => Answer::Failed(format!("{e:#}")),
        };
        cancelled.store(false, Ordering::SeqCst);
        let text = serde_json::to_string(&answer).unwrap_or_default();
        let mut out = std::io::stdout().lock();
        // On a line of its own, whatever the driver wrote before.
        if writeln!(out, "\n{MARK}{text}").and_then(|_| out.flush()).is_err() {
            break;
        }
    }
}

/// Ends this process without asking the libraries in it.
fn die() -> ! {
    #[cfg(windows)]
    unsafe {
        use ::windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
        let _ = TerminateProcess(GetCurrentProcess(), 0);
    }
    std::process::exit(0)
}

fn act(b: &dyn Backend, ask: Ask, cancelled: &AtomicBool) -> Result<Value> {
    Ok(match ask {
        Ask::List => serde_json::to_value(b.list()?)?,
        Ask::Caps { printer } => serde_json::to_value(b.caps(&printer)?)?,
        Ask::CapsWith { printer, settings, preset } => serde_json::to_value(b.caps_with(&printer, &settings, preset.as_deref())?)?,
        Ask::Print { printer, document, format, doc_name, settings, preset, output } => serde_json::to_value(b.print(&PrintRequest {
            printer: &printer,
            document: &document,
            format,
            doc_name: &doc_name,
            settings: &settings,
            preset: preset.as_deref(),
            output,
            cancelled,
        })?)?,
        Ask::SpoolState { printer, spool_id } => serde_json::to_value(b.spool_state(&printer, spool_id)?)?,
        Ask::Cancel { printer, spool_id } => serde_json::to_value(b.cancel(&printer, spool_id)?)?,
        Ask::UserDefaults { printer } => serde_json::to_value(b.user_defaults(&printer)?)?,
        Ask::SetDefaults { printer, data } => serde_json::to_value(b.set_defaults(&printer, &data)?)?,
    })
}

// ----------------------------------------------------------------- parent

struct Worker {
    child: Child,
    input: ChildStdin,
    answers: Receiver<String>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Worker {
    fn start(mut command: Command) -> Result<Self> {
        command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000); // no console window
        }
        let mut child = command.spawn().context("cannot start the part that talks to printer drivers")?;
        let input = child.stdin.take().context("no input")?;
        let output = child.stdout.take().context("no output")?;
        let (send, answers) = channel();
        std::thread::spawn(move || {
            let mut output = BufReader::new(output);
            let mut line = Vec::new();
            while matches!(output.read_until(b'\n', &mut line), Ok(n) if n > 0) {
                let text = String::from_utf8_lossy(&line);
                match text.trim_end().strip_prefix(MARK) {
                    Some(a) => drop(send.send(a.to_string())),
                    None if text.trim().is_empty() => {}
                    None => tracing::info!("driver: {}", text.trim()),
                }
                line.clear();
            }
        });
        Ok(Self { child, input, answers })
    }
}

/// Another backend, in a child process.
pub struct Isolated {
    /// Makes the command that ends up in [`serve`].
    command: Box<dyn Fn() -> Command + Send + Sync>,
    /// Waits for the next question. More are started when several questions
    /// come at once, and are not kept.
    idle: Arc<Mutex<Idle>>,
    /// How long a driver may think.
    pub patience: Duration,
    /// The child asks the printers of this system, not pretended ones.
    pub system: bool,
}

struct Idle {
    worker: Option<Worker>,
    since: Instant,
    /// A thread is there to end it.
    minded: bool,
}

impl Idle {
    /// Keeps `w` for the next question, but not for long: drivers take
    /// memory, and most of the time nobody has a question.
    fn keep(this: &Arc<Mutex<Self>>, w: Worker) {
        let mut idle = lock(this);
        (idle.worker, idle.since) = (Some(w), Instant::now());
        if idle.minded {
            return;
        }
        let shared = this.clone();
        let mind = move || {
            loop {
                let mut idle = lock(&shared);
                let left = LINGER.saturating_sub(idle.since.elapsed());
                if idle.worker.is_none() || left.is_zero() {
                    idle.minded = false;
                    let old = idle.worker.take();
                    drop(idle);
                    drop(old);
                    return;
                }
                drop(idle);
                std::thread::sleep(left);
            }
        };
        idle.minded = std::thread::Builder::new().stack_size(128 << 10).spawn(mind).is_ok();
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Isolated {
    pub fn new(command: impl Fn() -> Command + Send + Sync + 'static) -> Self {
        Self { command: Box::new(command), idle: Arc::new(Mutex::new(Idle { worker: None, since: Instant::now(), minded: false })), patience: Duration::from_secs(30), system: false }
    }

    fn ask<T: DeserializeOwned>(&self, ask: &Ask, stop: Option<&AtomicBool>) -> Result<T> {
        let line = serde_json::to_string(ask)?;
        let kept = lock(&self.idle).worker.take();
        // The kept one may have died since the last question.
        let kept = kept.and_then(|mut w| matches!(w.child.try_wait(), Ok(None)).then_some(w));
        let mut w = kept.map_or_else(|| Worker::start((self.command)()), Ok)?;
        writeln!(w.input, "{line}").and_then(|_| w.input.flush()).context("the printer's driver crashed")?;
        let started = Instant::now();
        let mut stopping: Option<Instant> = None;
        let answer = loop {
            match w.answers.recv_timeout(Duration::from_millis(200)) {
                Ok(a) => break a,
                Err(RecvTimeoutError::Disconnected) if stopping.is_some() => return Err(Cancelled.into()),
                Err(RecvTimeoutError::Disconnected) => bail!("the printer's driver crashed"),
                Err(RecvTimeoutError::Timeout) => {}
            }
            match stop {
                // Printing takes as long as it takes, until someone cancels.
                Some(s) if s.load(Ordering::Relaxed) => match stopping {
                    None => {
                        stopping = Some(Instant::now());
                        let _ = writeln!(w.input, "{CANCEL}").and_then(|_| w.input.flush());
                    }
                    Some(t) if t.elapsed() > CANCEL_TIME => return Err(Cancelled.into()),
                    Some(_) => {}
                },
                Some(_) => {}
                None if started.elapsed() > self.patience => {
                    bail!("the printer's driver did not answer for {} seconds", self.patience.as_secs())
                }
                None => {}
            }
        };
        let answer = serde_json::from_str(&answer).context("unexpected answer")?;
        // A cancel that came too late must not hit the next question.
        if stopping.is_none() {
            Idle::keep(&self.idle, w);
        }
        match answer {
            Answer::Ok(v) => Ok(serde_json::from_value(v)?),
            Answer::Failed(e) => Err(anyhow!(e)),
            Answer::Cancelled => Err(Cancelled.into()),
        }
    }
}

impl Backend for Isolated {
    fn list(&self) -> Result<Vec<PrinterInfo>> {
        self.ask(&Ask::List, None)
    }
    fn caps(&self, printer: &str) -> Result<Caps> {
        self.ask(&Ask::Caps { printer: printer.into() }, None)
    }
    fn caps_with(&self, printer: &str, settings: &Settings, preset: Option<&[u8]>) -> Result<Caps> {
        self.ask(&Ask::CapsWith { printer: printer.into(), settings: settings.clone(), preset: preset.map(<[u8]>::to_vec) }, None)
    }
    fn print(&self, r: &PrintRequest<'_>) -> Result<PrintOutcome> {
        let ask = Ask::Print {
            printer: r.printer.into(),
            document: r.document.into(),
            format: r.format,
            doc_name: r.doc_name.into(),
            settings: r.settings.clone(),
            preset: r.preset.map(<[u8]>::to_vec),
            output: r.output.clone(),
        };
        self.ask(&ask, Some(r.cancelled))
    }
    fn spool_state(&self, printer: &str, spool_id: u32) -> Result<SpoolState> {
        self.ask(&Ask::SpoolState { printer: printer.into(), spool_id }, None)
    }
    fn cancel(&self, printer: &str, spool_id: u32) -> Result<()> {
        self.ask(&Ask::Cancel { printer: printer.into(), spool_id }, None)
    }
    fn user_defaults(&self, printer: &str) -> Result<Option<Vec<u8>>> {
        self.ask(&Ask::UserDefaults { printer: printer.into() }, None)
    }
    fn watch(&self, changed: Box<dyn Fn() + Send>) -> bool {
        self.system && crate::watch_system(changed)
    }
    fn set_defaults(&self, printer: &str, data: &[u8]) -> Result<bool> {
        self.ask(&Ask::SetDefaults { printer: printer.into(), data: data.into() }, None)
    }
}
