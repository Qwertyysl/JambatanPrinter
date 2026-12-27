//! Framing: a length, then JSON.

use anyhow::{Context, Result, bail, ensure};
use iroh::endpoint::{Connection, RecvStream, SendStream};
use jambatan_core::proto::{MAX_HEADER, RemoteError, Reply, Request};
use serde::{Serialize, de::DeserializeOwned};
use std::time::Duration;

/// How long to wait for a peer that is supposed to answer at once.
pub const ANSWER: Duration = Duration::from_secs(20);

pub async fn send<T: Serialize>(s: &mut SendStream, msg: &T) -> Result<()> {
    let body = serde_json::to_vec(msg)?;
    ensure!(body.len() <= MAX_HEADER, "message too large");
    let mut frame = (body.len() as u32).to_be_bytes().to_vec();
    frame.extend(body);
    s.write_all(&frame).await?;
    Ok(())
}

pub async fn recv<T: DeserializeOwned>(r: &mut RecvStream) -> Result<T> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len).await?;
    let len = u32::from_be_bytes(len) as usize;
    ensure!(len <= MAX_HEADER, "message too large");
    let mut body = vec![0u8; len];
    r.read_exact(&mut body).await?;
    Ok(serde_json::from_slice(&body)?)
}

/// Receives a reply and turns an error reply into a [`RemoteError`].
pub async fn recv_reply(r: &mut RecvStream, wait: Duration) -> Result<Reply> {
    match tokio::time::timeout(wait, recv(r)).await.context("no answer")?? {
        Reply::Error { code, message } => bail!(RemoteError { code, message }),
        reply => Ok(reply),
    }
}

/// One question, one answer.
pub async fn ask(c: &Connection, req: &Request) -> Result<Reply> {
    let (mut s, mut r) = tokio::time::timeout(ANSWER, c.open_bi()).await.context("no answer")??;
    send(&mut s, req).await?;
    s.finish()?;
    recv_reply(&mut r, ANSWER).await
}
