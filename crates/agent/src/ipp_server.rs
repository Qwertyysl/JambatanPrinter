//! The part of IPP/2.0 that printing systems use.

use crate::attrs::{Attrs, Offer, en, int, kw, list, name, text, uri, word, yes};
use crate::{Inner, Queue, http, lock, os};
use anyhow::{Context, Result, bail};
use bytes::Bytes;
use hyper::body::Incoming;
use ipp::attribute::{IppAttribute, IppAttributeGroup};
use ipp::model::{DelimiterTag, IppVersion, Operation, StatusCode};
use ipp::parser::IppParser;
use ipp::request::IppRequestResponse;
use ipp::value::IppValue;
use jambatan_core::*;
use jambatan_node::NewJob;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Created, but not in the outbox yet.
pub struct OpenJob {
    id: String,
    key: String,
    attrs: Attrs,
    since: Instant,
    /// Its document is being taken in.
    arriving: bool,
}

/// Forgets an open job, also when the connection ends in the middle.
struct Arriving<'a>(&'a Inner, i32);

impl Drop for Arriving<'_> {
    fn drop(&mut self) {
        lock(&self.0.open).remove(&self.1);
    }
}

/// How long the printing system sees a job as active while its host cannot be
/// reached. After that the job is ours, and later jobs are not held up.
const HAND_OVER_MS: u64 = 15_000;

pub async fn handle(n: &Inner, key: &str, body: Incoming) -> Result<Bytes> {
    let path = http::store_body(n.temp_file()?, body).await?;
    let document = path.with_extension("document");
    let r = answer(n, key, &path, &document).await;
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(&document);
    r
}

struct Refused(StatusCode, String);

async fn answer(n: &Inner, key: &str, path: &Path, document: &Path) -> Result<Bytes> {
    let (p, d) = (path.to_owned(), document.to_owned());
    let (header, attrs, size) = tokio::task::spawn_blocking(move || {
        let (h, a, rest) = IppParser::new(BufReader::new(std::fs::File::open(p)?)).parse_parts()?;
        let mut rest = rest.into_inner();
        let size = std::io::copy(&mut rest, &mut std::fs::File::create(d)?)?;
        anyhow::Ok((h, a, size))
    })
    .await??;
    let version = if header.version.0 >= 0x0200 { IppVersion::v2_0() } else { IppVersion::v1_1() };
    let op = header.operation_or_status;
    let group = |tag| attrs.first_of(tag).map(|g| g.attributes().to_vec()).unwrap_or_default();
    let (oper, job) = (group(DelimiterTag::OperationAttributes), group(DelimiterTag::JobAttributes));
    tracing::debug!(op = format!("{op:#06x}"), size, ?oper, ?job, "ipp request");

    let req = Req { n, key, op, oper, job, size, document: document.to_owned() };
    let req_job = req.job_number();
    let result = match n.queue(key) {
        _ if header.version.0 >> 8 == 0 || header.version.0 >> 8 > 2 => {
            Err(Refused(StatusCode::ServerErrorVersionNotSupported, "IPP 1.1 and 2.0 only".into()))
        }
        _ if !req.is_proper(header.request_id) => {
            Err(Refused(StatusCode::ClientErrorBadRequest, "required attributes are missing".into()))
        }
        Some(q) => req.run(&q).await,
        None => Err(Refused(StatusCode::ClientErrorNotFound, "this printer was removed from Jambatan".into())),
    };
    let (status, message, groups) = match result {
        Ok(g) => (StatusCode::SuccessfulOk, None, g),
        Err(Refused(s, m)) => {
            tracing::info!(op = format!("{op:#06x}"), "refused: {m}");
            (s, Some(m), vec![])
        }
    };
    let told = |n: &str| groups.iter().flat_map(|(_, a)| a).find(|a| a.name().as_str() == n).map(|a| a.value().to_string());
    tracing::debug!(op = format!("{op:#06x}"), size, asked = req_job, job = told("job-id"), state = told("job-state"), ?status, "ipp answer");
    let mut r = IppRequestResponse::new_response(version, status, header.request_id)?;
    if let Some(m) = message {
        r.attributes_mut().add(DelimiterTag::OperationAttributes, attr("status-message", text(cut(&m))));
    }
    for (tag, a) in groups {
        let mut g = IppAttributeGroup::new(tag);
        *g.attributes_mut() = a;
        r.attributes_mut().groups_mut().push(g);
    }
    Ok(r.to_bytes())
}

fn cut(m: &str) -> &str {
    m.char_indices().nth(200).map_or(m, |(i, _)| &m[..i])
}

fn attr(n: &str, v: IppValue) -> IppAttribute {
    IppAttribute::with_name(n, v).expect("short names")
}

/// The number the printing system knows a job by. Computed, so that it stays
/// right when this program restarts.
fn number(id: &str) -> i32 {
    (u32::from_str_radix(&id[..8], 16).unwrap_or(1) & 0x7fff_ffff).max(1) as i32
}

fn ipp_state(j: &Job) -> (i32, &'static str) {
    let handed_over = now_ms().saturating_sub(j.created_ms) > HAND_OVER_MS;
    match j.state {
        JobState::Waiting | JobState::Sending if handed_over => (9, "queued-in-device"),
        JobState::Waiting | JobState::Sending => (5, "job-transforming"),
        // It is on the host, which looks after it from here on.
        JobState::Queued | JobState::Held | JobState::Printing | JobState::Interrupted | JobState::Done => {
            (9, "job-completed-successfully")
        }
        JobState::Failed => (8, "aborted-by-system"),
        JobState::Cancelled => (7, "job-canceled-by-user"),
    }
}

struct Req<'a> {
    n: &'a Inner,
    key: &'a str,
    op: i16,
    oper: Attrs,
    job: Attrs,
    size: u64,
    document: PathBuf,
}

type Groups = Vec<(DelimiterTag, Attrs)>;

fn failed(e: anyhow::Error) -> Refused {
    Refused(StatusCode::ClientErrorNotPossible, format!("{e:#}"))
}

impl Req<'_> {
    fn get(&self, n: &str) -> Option<&IppValue> {
        self.oper.iter().chain(&self.job).find(|a| a.name().as_str() == n).map(|a| a.value())
    }

    /// RFC 8011, 4.1: what every request must start with.
    fn is_proper(&self, id: i32) -> bool {
        let at = |i: usize, n: &str| self.oper.get(i).is_some_and(|a| a.name().as_str() == n);
        id > 0
            && at(0, "attributes-charset")
            && at(1, "attributes-natural-language")
            && ["printer-uri", "job-uri"].iter().any(|n| self.get(n).is_some())
    }

    async fn run(&self, q: &Queue) -> Result<Groups, Refused> {
        let is = |o: Operation| self.op == o as i16;
        if is(Operation::GetPrinterAttributes) {
            Ok(vec![(DelimiterTag::PrinterAttributes, self.wanted(self.printer(q)))])
        } else if is(Operation::PrintJob) {
            let j = self.submit(q, new_id(), &self.job).await.map_err(failed)?;
            Ok(vec![(DelimiterTag::JobAttributes, self.job_attrs(q, &j))])
        } else if is(Operation::ValidateJob) {
            self.n.offer(q).map_err(failed)?;
            Ok(vec![])
        } else if is(Operation::CreateJob) {
            let id = new_id();
            let no = number(&id);
            {
                let mut open = lock(&self.n.open);
                open.retain(|_, o| o.arriving || o.since.elapsed().as_secs() < 3600);
                let attrs = self.job.iter().chain(&self.oper).cloned().collect();
                open.insert(no, OpenJob { id, key: self.key.into(), attrs, since: Instant::now(), arriving: false });
            }
            Ok(vec![(DelimiterTag::JobAttributes, self.state_attrs(no, 3, "job-incoming", ""))])
        } else if is(Operation::SendDocument) {
            if self.get("last-document").is_none() {
                return Err(Refused(StatusCode::ClientErrorBadRequest, "last-document is missing".into()));
            }
            let no = self.job_number().context("no job").map_err(failed)?;
            if self.size == 0 {
                // An empty last document only closes the job.
                let mut open = lock(&self.n.open);
                if open.get(&no).is_some_and(|o| o.arriving) {
                    return Ok(vec![(DelimiterTag::JobAttributes, self.state_attrs(no, 3, "job-incoming", ""))]);
                }
                open.remove(&no);
                drop(open);
                return self.find(q, no).map(|j| vec![(DelimiterTag::JobAttributes, self.job_attrs(q, &j))]);
            }
            // It stays open until it is in the outbox: the system asks about it
            // in the meantime, and Windows cancels a job that is not known.
            let open = lock(&self.n.open).get_mut(&no).filter(|o| o.key == self.key && !o.arriving).map(|o| {
                o.arriving = true;
                (o.id.clone(), std::mem::take(&mut o.attrs))
            });
            let (id, attrs) = open.ok_or_else(|| Refused(StatusCode::ServerErrorMultipleDocumentJobsNotSupported, "one document per job".into()))?;
            let _arriving = Arriving(self.n, no);
            let j = self.submit(q, id, &attrs).await.map_err(failed)?;
            if lock(&self.n.open).remove(&no).is_none() {
                // Cancelled in the meantime.
                self.n.node.my_cancel(&j.id).map_err(failed)?;
                return self.find(q, no).map(|j| vec![(DelimiterTag::JobAttributes, self.job_attrs(q, &j))]);
            }
            Ok(vec![(DelimiterTag::JobAttributes, self.job_attrs(q, &j))])
        } else if is(Operation::GetJobAttributes) {
            let no = self.job_number().context("no job").map_err(failed)?;
            if lock(&self.n.open).contains_key(&no) {
                return Ok(vec![(DelimiterTag::JobAttributes, self.state_attrs(no, 3, "job-incoming", ""))]);
            }
            let j = self.find(q, no)?;
            Ok(vec![(DelimiterTag::JobAttributes, self.wanted(self.job_attrs(q, &j)))])
        } else if is(Operation::GetJobs) {
            let done = self.get("which-jobs").and_then(word) == Some("completed");
            let limit = match self.get("limit") {
                Some(IppValue::Integer(l)) => *l as usize,
                _ => 100,
            };
            let jobs = self.n.node.my_jobs().into_iter().filter(|j| {
                j.host_id == q.host_id && j.printer_id == q.printer_id && (ipp_state(j).0 >= 7) == done
            });
            let short = self.get("requested-attributes").is_none();
            let attrs = |j: &Job| {
                let mut a = self.wanted(self.job_attrs(q, j));
                if short {
                    a.retain(|a| matches!(a.name().as_str(), "job-id" | "job-uri"));
                }
                (DelimiterTag::JobAttributes, a)
            };
            Ok(jobs.take(limit).map(|j| attrs(&j)).collect())
        } else if is(Operation::CancelJob) {
            let no = self.job_number().context("no job").map_err(failed)?;
            tracing::info!(job = no, "cancelled by the printing system");
            if lock(&self.n.open).remove(&no).is_some() {
                return Ok(vec![]);
            }
            let j = self.find(q, no)?;
            if ipp_state(&j).0 >= 7 {
                return Err(Refused(StatusCode::ClientErrorNotPossible, "the job is finished".into()));
            }
            self.n.node.my_cancel(&j.id).map_err(failed)?;
            Ok(vec![])
        } else if is(Operation::CancelMyJobs) || is(Operation::CloseJob) || is(Operation::IdentifyPrinter) {
            Ok(vec![])
        } else {
            Err(Refused(StatusCode::ServerErrorOperationNotSupported, "not supported".into()))
        }
    }

    fn job_number(&self) -> Option<i32> {
        match self.get("job-id") {
            Some(IppValue::Integer(i)) => Some(*i),
            _ => self.get("job-uri").and_then(word)?.rsplit('/').next()?.parse().ok(),
        }
    }

    fn find(&self, q: &Queue, no: i32) -> Result<Job, Refused> {
        self.n
            .node
            .my_jobs()
            .into_iter()
            .find(|j| number(&j.id) == no && j.host_id == q.host_id && j.printer_id == q.printer_id)
            .ok_or_else(|| Refused(StatusCode::ClientErrorNotFound, "no such job".into()))
    }

    async fn submit(&self, q: &Queue, id: String, attrs: &[IppAttribute]) -> Result<Job> {
        if self.size == 0 {
            bail!("the document is empty");
        }
        let mut head = vec![0u8; 2048];
        let k = std::io::Read::read(&mut std::fs::File::open(&self.document)?, &mut head)?;
        let format = DocFormat::sniff(&head[..k]).context("this kind of document cannot be printed")?;
        let settings = self.n.offer(q)?.settings(attrs, format != DocFormat::PwgRaster, &q.defaults);
        let find = |n: &str| {
            let a = self.oper.iter().chain(attrs).find(|a| a.name().as_str() == n)?;
            match a.value() {
                IppValue::NameWithoutLanguage(v) => Some(v.as_str().to_string()),
                IppValue::NameWithLanguage { name, .. } => Some(name.as_str().to_string()),
                _ => None,
            }
        };
        self.n
            .node
            .submit(NewJob {
                id: Some(id),
                host_id: q.host_id.clone(),
                printer_id: q.printer_id.clone(),
                path: self.document.clone(),
                format: Some(format),
                doc_name: find("job-name").or_else(|| find("document-name")).unwrap_or_else(|| "Document".into()),
                user: find("requesting-user-name").unwrap_or_default(),
                settings,
                complete: false,
                hold: false,
            })
            .await
    }

    fn state_attrs(&self, no: i32, state: i32, reason: &str, message: &str) -> Attrs {
        let mut a = vec![
            attr("job-id", int(no)),
            attr("job-uri", uri(&format!("ipp://127.0.0.1:{}/ipp/print/{}/{no}", crate::PORT, self.key))),
            attr("job-state", en(state)),
            attr("job-state-reasons", kw(reason)),
        ];
        if !message.is_empty() {
            a.push(attr("job-state-message", text(message)));
        }
        a
    }

    fn up_time(&self, ms: u64) -> i32 {
        // Seconds since this program started, never less than one.
        let start = now_ms().saturating_sub(self.n.started.elapsed().as_millis() as u64);
        (ms.saturating_sub(start) / 1000 + 1) as i32
    }

    fn job_attrs(&self, q: &Queue, j: &Job) -> Attrs {
        let (state, reason) = ipp_state(j);
        let mut a = self.state_attrs(number(&j.id), state, reason, &j.message);
        a.push(attr("job-printer-uri", uri(&os::uri(q, "ipp"))));
        a.push(attr("job-name", name(&j.doc_name)));
        a.push(attr("job-originating-user-name", name(if j.user.is_empty() { "unknown" } else { &j.user })));
        a.push(attr("job-printer-up-time", int(self.up_time(now_ms()))));
        a.push(attr("time-at-creation", int(self.up_time(j.created_ms))));
        a.push(attr("time-at-processing", int(self.up_time(j.created_ms))));
        a.push(attr("time-at-completed", if state >= 7 { int(self.up_time(j.updated_ms)) } else { IppValue::NoValue }));
        a.push(attr("job-impressions-completed", int(if state == 9 { j.pages as i32 } else { 0 })));
        a.push(attr("job-media-sheets-completed", int(if state == 9 { j.pages as i32 } else { 0 })));
        a
    }

    /// Only what was asked for.
    fn wanted(&self, a: Attrs) -> Attrs {
        let Some(v) = self.get("requested-attributes") else { return a };
        let words: Vec<&str> = match v {
            IppValue::Array(l) => l.iter().filter_map(word).collect(),
            v => word(v).into_iter().collect(),
        };
        // Group names; sending a little more than asked is allowed.
        if words.iter().any(|w| matches!(*w, "all" | "printer-description" | "job-template" | "job-description")) {
            if words.contains(&"all") && !words.contains(&"media-col-database") {
                return a.into_iter().filter(|x| x.name().as_str() != "media-col-database").collect();
            }
            return a;
        }
        a.into_iter().filter(|x| words.contains(&x.name().as_str())).collect()
    }

    fn printer(&self, q: &Queue) -> Attrs {
        let hosts = self.n.node.hosts();
        let host = hosts.iter().find(|h| h.id == q.host_id);
        let p = host.and_then(|h| h.printers.iter().find(|p| p.info.id == q.printer_id));
        let own = host.and_then(|h| h.defaults.get(&q.printer_id).cloned()).unwrap_or_default();
        let blank = Caps { max_copies: 1, ..Default::default() };
        let offer = Offer::new(p.map_or(&blank, |p| &p.caps), &own, &q.sizes);
        let online = host.is_some_and(|h| h.link == jambatan_node::Link::Online);
        let model = p.map(|p| p.info.model.as_str()).filter(|m| !m.is_empty()).unwrap_or("Shared printer");
        let state = p.map(|p| p.info.state).unwrap_or_default();
        let (reason, message) = match state {
            _ if p.is_none() => ("none", "No longer shared"),
            // Never “stopped”: jobs are accepted and wait here.
            _ if !online => ("none", "The other computer is offline; jobs will wait"),
            PrinterState::PaperOut => ("media-empty-warning", "Out of paper"),
            PrinterState::PaperJam => ("media-jam-warning", "Paper jam"),
            PrinterState::Attention => ("other-warning", "Needs attention"),
            PrinterState::Offline => ("other-warning", "The printer is off or not connected"),
            PrinterState::Paused => ("other-warning", "Paused"),
            _ => ("none", ""),
        };
        let caps_time = 1;
        let u = os::uri(q, "ipp");
        let uuid = {
            let h = blake3::hash(q.key.as_bytes()).to_hex();
            format!("urn:uuid:{}-{}-5{}-a{}-{}", &h[..8], &h[8..12], &h[13..16], &h[17..20], &h[20..32])
        };
        let ops = [
            Operation::PrintJob,
            Operation::ValidateJob,
            Operation::CreateJob,
            Operation::SendDocument,
            Operation::CancelJob,
            Operation::GetJobAttributes,
            Operation::GetJobs,
            Operation::GetPrinterAttributes,
            Operation::CancelMyJobs,
            Operation::CloseJob,
            Operation::IdentifyPrinter,
        ];
        let kws = |v: &[&str]| list(v.iter().map(|k| kw(k)));
        let charset = IppValue::new_charset("utf-8").expect("valid");
        let lang = IppValue::new_natural_language("en").expect("valid");
        let mut a = vec![
            attr("printer-uri-supported", uri(&u)),
            attr("uri-authentication-supported", kw("requesting-user-name")),
            attr("uri-security-supported", kw("none")),
            attr("printer-name", name(&q.os_name)),
            attr("printer-info", text(&q.os_name)),
            attr("printer-make-and-model", text(model)),
            attr("printer-location", text(host.map_or("", |h| h.name.as_str()))),
            attr("printer-device-id", text(&format!("MFG:Jambatan;MDL:{};CMD:PDF,PWGRaster,JPEG;", model.replace([';', ':'], " ")))),
            attr("printer-uuid", uri(&uuid)),
            attr("printer-state", en(3)),
            attr("printer-state-reasons", kw(reason)),
            attr("printer-state-message", text(message)),
            attr("printer-state-change-time", int(caps_time)),
            attr("printer-config-change-time", int(caps_time)),
            attr("printer-is-accepting-jobs", yes(p.is_some())),
            attr("printer-up-time", int(self.up_time(now_ms()))),
            attr("printer-more-info", uri(&os::uri(q, "http"))),
            attr("printer-geo-location", IppValue::NoValue),
            attr("printer-organization", text("")),
            attr("printer-organizational-unit", text("")),
            attr("queued-job-count", int(0)),
            // Required numbers that a shared printer cannot know.
            attr("pages-per-minute", int(1)),
            attr("pages-per-minute-color", int(1)),
            attr("charset-configured", charset.clone()),
            attr("charset-supported", charset),
            attr("natural-language-configured", lang.clone()),
            attr("generated-natural-language-supported", lang),
            attr("ipp-versions-supported", kws(&["1.1", "2.0"])),
            attr("ipp-features-supported", kws(&["ipp-everywhere"])),
            attr("operations-supported", list(ops.map(|o| en(o as i32)))),
            attr("multiple-document-jobs-supported", yes(false)),
            attr("multiple-operation-time-out", int(3600)),
            attr("multiple-operation-time-out-action", kw("abort-job")),
            attr("identify-actions-supported", kw("display")),
            attr("identify-actions-default", kw("display")),
            attr("job-ids-supported", yes(true)),
            attr("which-jobs-supported", kws(&["completed", "not-completed"])),
            attr("preferred-attributes-supported", yes(false)),
            attr("printer-get-attributes-supported", kw("document-format")),
            attr(
                "job-creation-attributes-supported",
                kws(&[
                    "copies", "finishings", "media", "media-col", "multiple-document-handling", "orientation-requested",
                    "output-bin", "page-ranges", "print-color-mode", "print-quality", "print-scaling", "printer-resolution", "sides",
                ]),
            ),
        ];
        a.extend(offer.attributes());
        a
    }
}
