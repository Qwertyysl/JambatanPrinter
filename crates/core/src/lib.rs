//! Types shared by every part of JambatanPrinter: what a printer can do, what
//! the user asked for, the life of a job, and the messages between devices.

pub mod job;
pub mod pairing;
pub mod printer;
pub mod proto;
pub mod store;

pub use job::*;
pub use printer::*;

use std::time::{SystemTime, UNIX_EPOCH};

/// Milliseconds since the Unix epoch.
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// `N` random bytes from the operating system.
pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).expect("the operating system must provide random numbers");
    b
}

/// A random 128-bit identifier in hex.
pub fn new_id() -> String {
    data_encoding::HEXLOWER.encode(&random_bytes::<16>())
}

/// Identifiers come from other devices and end up in file names.
pub fn is_valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Compares secrets without leaking where they differ.
pub fn secret_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}
