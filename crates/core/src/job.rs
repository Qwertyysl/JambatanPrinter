use crate::Settings;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DocFormat {
    Pdf,
    Jpeg,
    Png,
    PwgRaster,
    /// Printer language made by a driver on the client. Sent to the printer
    /// as it is.
    Raw,
}

impl DocFormat {
    pub fn mime(self) -> &'static str {
        match self {
            Self::Pdf => "application/pdf",
            Self::Jpeg => "image/jpeg",
            Self::Png => "image/png",
            Self::PwgRaster => "image/pwg-raster",
            Self::Raw => "application/octet-stream",
        }
    }

    pub fn from_mime(mime: &str) -> Option<Self> {
        Some(match mime.split(';').next()?.trim().to_ascii_lowercase().as_str() {
            "application/pdf" => Self::Pdf,
            "image/jpeg" | "image/jpg" => Self::Jpeg,
            "image/png" => Self::Png,
            "image/pwg-raster" => Self::PwgRaster,
            _ => return None,
        })
    }

    /// Recognises a document by its first bytes. File names and declared types
    /// are not trusted.
    pub fn sniff(head: &[u8]) -> Option<Self> {
        let pdf_at = head.windows(5).take(1024).any(|w| w == b"%PDF-");
        if head.starts_with(b"\xff\xd8\xff") {
            Some(Self::Jpeg)
        } else if head.starts_with(b"\x89PNG\r\n\x1a\n") {
            Some(Self::Png)
        } else if head.starts_with(b"RaS2") {
            Some(Self::PwgRaster)
        } else if pdf_at {
            Some(Self::Pdf)
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum JobState {
    /// On the client, not yet accepted by the host.
    Waiting,
    /// Being transferred.
    Sending,
    /// On the host, waiting for the printer.
    Queued,
    /// On the host, waiting for a person to release it.
    Held,
    Printing,
    Done,
    Failed,
    Cancelled,
    /// The host stopped while printing. Paper may have come out, so a person
    /// decides whether to print again.
    Interrupted,
}

impl JobState {
    /// Nothing more will happen without a person.
    pub fn is_final(self) -> bool {
        matches!(self, Self::Done | Self::Failed | Self::Cancelled)
    }
}

/// A print job. The same record is used on both sides; the client's copy
/// follows the host once the job is accepted.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Job {
    pub id: String,
    pub host_id: String,
    pub printer_id: String,
    #[serde(default)]
    pub printer_name: String,
    #[serde(default)]
    pub doc_name: String,
    pub format: DocFormat,
    pub size: u64,
    /// BLAKE3 of the document, in hex.
    pub hash: String,
    #[serde(default)]
    pub settings: Settings,
    pub state: JobState,
    /// Filled in by the host from the connection, never from the message.
    #[serde(default)]
    pub device_id: String,
    #[serde(default)]
    pub device_name: String,
    #[serde(default)]
    pub user: String,
    pub created_ms: u64,
    #[serde(default)]
    pub updated_ms: u64,
    #[serde(default)]
    pub pages: u32,
    #[serde(default)]
    pub color: bool,
    /// Plain-language reason for the current state.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub message: String,
    /// Settings the driver changed or refused.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// Release code for a held job. Only the device that sent it ever sees it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spool_id: Option<u32>,
}

impl Job {
    pub fn copies(&self) -> u32 {
        self.settings.copies.unwrap_or(1).max(1)
    }
}

/// One line of the print history. Holds no document content.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub job_id: String,
    pub at_ms: u64,
    pub printer_id: String,
    pub printer_name: String,
    pub device_id: String,
    pub device_name: String,
    #[serde(default)]
    pub user: String,
    pub doc_name: String,
    /// Pages × copies.
    pub pages: u32,
    pub color: bool,
    pub state: JobState,
    #[serde(default)]
    pub cost: f64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_are_recognised_by_content() {
        assert_eq!(DocFormat::sniff(b"%PDF-1.7\n"), Some(DocFormat::Pdf));
        assert_eq!(DocFormat::sniff(b"\xef\xbb\xbf%PDF-1.4"), Some(DocFormat::Pdf));
        assert_eq!(DocFormat::sniff(b"RaS2...."), Some(DocFormat::PwgRaster));
        assert_eq!(DocFormat::sniff(b"\xff\xd8\xff\xe0"), Some(DocFormat::Jpeg));
        assert_eq!(DocFormat::sniff(b"MZ\x90\0"), None);
        assert_eq!(DocFormat::sniff(b""), None);
    }
}
