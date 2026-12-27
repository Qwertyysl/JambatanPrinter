//! The local web server: printing for the operating system, and the JSON
//! interface for our own windows.

use crate::{Agent, check_loopback, ipp_server};
use anyhow::{Context, Result, ensure};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use bytes::Bytes;
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::Incoming;
use hyper::header::{AUTHORIZATION, CONTENT_TYPE, HOST, ORIGIN};
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use jambatan_core::secret_eq;
use serde_json::{Value, json};
use std::path::PathBuf;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;

const MAX_DOCUMENT: usize = 4 << 30;

pub async fn serve(a: Agent, listener: TcpListener) -> Result<()> {
    loop {
        let (s, from) = match listener.accept().await {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!("cannot accept a local connection: {e}");
                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                continue;
            }
        };
        tracing::trace!("local connection from {from}");
        let a = a.clone();
        tokio::spawn(async move {
            let service = hyper::service::service_fn(move |r| {
                let a = a.clone();
                async move { Ok::<_, std::convert::Infallible>(route(a, r).await) }
            });
            if let Err(e) = hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(s), service).await {
                tracing::debug!("local connection ended: {e}");
            }
            tracing::trace!("local connection from {from} is over");
        });
    }
}

fn plain(status: StatusCode, text: &str) -> Response<Full<Bytes>> {
    let mut r = Response::new(Full::new(Bytes::copy_from_slice(text.as_bytes())));
    *r.status_mut() = status;
    r
}

async fn route(a: Agent, r: Request<Incoming>) -> Response<Full<Bytes>> {
    let header = |n| r.headers().get(n).and_then(|v| v.to_str().ok());
    // Web pages must not reach this server, not even through a host name that
    // points to 127.0.0.1. No printing system sends an Origin.
    if check_loopback(header(HOST)).is_err() || header(ORIGIN).is_some() {
        return plain(StatusCode::FORBIDDEN, "only for programs on this computer");
    }
    let path = r.uri().path().to_string();
    if let Some(key) = path.strip_prefix("/ipp/print/").map(str::to_string) {
        if r.method() != Method::POST || header(CONTENT_TYPE).is_none_or(|t| !t.starts_with("application/ipp")) {
            return plain(StatusCode::OK, "This is a printer. Add it with Jambatan.");
        }
        return match ipp_server::handle(&a.0, &key, r.into_body()).await {
            Ok(body) => {
                let mut r = Response::new(Full::new(body));
                r.headers_mut().insert(CONTENT_TYPE, "application/ipp".parse().expect("a valid type"));
                r
            }
            Err(e) => {
                tracing::warn!("bad IPP request: {e:#}");
                plain(StatusCode::BAD_REQUEST, "bad request")
            }
        };
    }
    let Some(method) = path.strip_prefix("/api/").map(str::to_string) else {
        return plain(StatusCode::NOT_FOUND, "not found");
    };
    let given = header(AUTHORIZATION).and_then(|v| v.strip_prefix("Bearer ")).unwrap_or_default();
    if r.method() != Method::POST || !secret_eq(given.as_bytes(), a.0.token.as_bytes()) {
        return plain(StatusCode::UNAUTHORIZED, "not allowed");
    }
    let result = match api(&a, &method, r).await {
        Ok(v) => json!({ "ok": v }),
        Err(e) => json!({ "error": format!("{e:#}") }),
    };
    let mut r = plain(StatusCode::OK, &result.to_string());
    r.headers_mut().insert(CONTENT_TYPE, "application/json".parse().expect("a valid type"));
    r
}

async fn api(a: &Agent, method: &str, r: Request<Incoming>) -> Result<Value> {
    if method == "client.print" {
        // This program may run with more rights than the caller, so it never
        // opens a file for the caller. The document itself has to be sent.
        let args = r.headers().get("x-args").context("wrong arguments")?;
        let mut args: Value = serde_json::from_slice(&BASE64_STANDARD.decode(args.as_bytes())?)?;
        ensure!(args.is_object(), "wrong arguments");
        let path = store_body(a.0.temp_file()?, r.into_body()).await?;
        args["path"] = json!(path);
        let result = a.call(method, args).await;
        let _ = std::fs::remove_file(&path);
        return result;
    }
    let body = Limited::new(r.into_body(), 32 << 20).collect().await.map_err(|e| anyhow::anyhow!("{e}"))?.to_bytes();
    let p = if body.is_empty() { Value::Null } else { serde_json::from_slice(&body)? };
    a.call(method, p).await
}

/// Writes a request body to a file. On error the file is gone.
pub async fn store_body(path: PathBuf, body: Incoming) -> Result<PathBuf> {
    let r = async {
        let mut file = tokio::fs::File::create(&path).await?;
        let mut body = Limited::new(body, MAX_DOCUMENT);
        while let Some(f) = body.frame().await {
            if let Ok(d) = f.map_err(|e| anyhow::anyhow!("the transfer stopped: {e}"))?.into_data() {
                file.write_all(&d).await?;
            }
        }
        file.flush().await?;
        anyhow::Ok(())
    }
    .await;
    if let Err(e) = r {
        let _ = std::fs::remove_file(&path);
        return Err(e);
    }
    Ok(path)
}
