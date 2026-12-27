//! Messages between devices. One QUIC stream carries one request:
//! `u32` big-endian length, JSON header, then an optional raw body.

use crate::{Caps, Job, JobState, PrinterInfo, Settings};
use serde::{Deserialize, Serialize};

pub const ALPN: &[u8] = b"jambatan/1";
/// UDP port the host tries first, so that one firewall rule is enough.
pub const DEFAULT_PORT: u16 = 47631;
pub const MAX_HEADER: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "kebab-case")]
pub enum Request {
    /// The only call, besides `pair`, that an unknown device may make.
    Hello {
        device_name: String,
        platform: String,
        version: String,
    },
    Pair {
        #[serde(default)]
        secret: Option<String>,
        device_name: String,
        #[serde(default)]
        platform: String,
    },
    Printers,
    Submit {
        job: Box<Job>,
        /// Ask the host to hold the job until it is released.
        #[serde(default)]
        hold: bool,
        /// Wants to hear how much has arrived.
        #[serde(default)]
        tell: bool,
    },
    Jobs,
    Cancel {
        id: String,
    },
    Release {
        id: String,
        #[serde(default)]
        pin: Option<String>,
    },
    /// Print an interrupted or failed job again.
    Retry {
        id: String,
    },
    /// What the driver offers once these settings are chosen: other options
    /// may become blocked, or change by themselves.
    Options {
        printer: String,
        settings: Box<Settings>,
    },
    /// Is anybody there?
    Ping,
    Watch,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "re", rename_all = "kebab-case")]
pub enum Reply {
    Hello(HelloReply),
    Paired {
        status: PairStatus,
    },
    Printers {
        printers: Vec<SharedPrinter>,
    },
    /// Send the document from this offset. `None`: nothing more to send.
    Submit {
        offset: Option<u64>,
        job: Box<Job>,
        /// `Received` follows while the document arrives.
        #[serde(default)]
        tells: bool,
    },
    /// So much of the document has arrived.
    Received {
        bytes: u64,
    },
    Jobs {
        jobs: Vec<Job>,
    },
    Options {
        caps: Box<Caps>,
    },
    Ok,
    Error {
        code: ErrorCode,
        message: String,
    },
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct HelloReply {
    pub host_name: String,
    pub platform: String,
    pub version: String,
    /// Whether this device shares printers at all.
    pub is_host: bool,
    pub paired: bool,
    pub relay: Option<String>,
    pub addrs: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PairStatus {
    Accepted,
    /// A person at the host has to approve it.
    Pending,
    Denied,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SharedPrinter {
    pub info: PrinterInfo,
    pub caps: Caps,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "ev", rename_all = "kebab-case")]
pub enum Event {
    /// Sent every two seconds. Silence means the path is dead.
    Ping,
    /// The printer list, capabilities or states changed; ask again.
    PrintersChanged,
    Job {
        job: Box<Job>,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ErrorCode {
    Unpaired,
    Forbidden,
    NotFound,
    TooLarge,
    BadFormat,
    Quota,
    HashMismatch,
    NoSpace,
    Busy,
    #[serde(other)]
    Internal,
}

impl ErrorCode {
    /// Whether sending the same job later can succeed without anyone changing
    /// it.
    pub fn is_temporary(self) -> bool {
        matches!(self, Self::Busy | Self::NoSpace | Self::Internal | Self::HashMismatch)
    }
}

#[derive(Clone, Debug)]
pub struct RemoteError {
    pub code: ErrorCode,
    pub message: String,
}

impl std::fmt::Display for RemoteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for RemoteError {}

impl RemoteError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }
}

/// States a host may report for a job that the client still holds.
pub fn host_has_job(state: JobState) -> bool {
    !matches!(state, JobState::Waiting | JobState::Sending)
}
