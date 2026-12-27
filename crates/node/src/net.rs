//! Keeps the device on the network, for as long as the program runs.

use crate::config::Internet;
use crate::{Inner, client, host, lock};
use anyhow::{Context, Result};
use iroh::address_lookup::EndpointInfo;
use iroh::endpoint::{QuicTransportConfig, presets};
use iroh::{Endpoint, RelayMap, RelayMode, RelayUrl};
use iroh_mdns_address_lookup::{DiscoveryEvent, MdnsAddressLookup};
use jambatan_core::proto::ALPN;
use n0_future::StreamExt;
use noq_proto::congestion::Bbr3Config;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant, SystemTime};

/// Name of the multicast service. Fits the 15 characters that DNS-SD allows.
const SERVICE: &str = "jambatan";

/// Starting takes a moment. Longer than this means that something hangs.
const BIND: Duration = Duration::from_secs(20);

async fn bind(n: &Inner, port: u16) -> Result<Endpoint> {
    let cfg = n.cfg.get();
    let internet = if n.force_offline { Internet::Off } else { cfg.internet };
    let builder = match internet {
        Internet::Public => Endpoint::builder(presets::N0),
        Internet::Off => Endpoint::builder(presets::Minimal).relay_mode(RelayMode::Disabled),
        Internet::Own => {
            let url: RelayUrl = cfg.relay_url.trim().parse().context("the relay address is not valid")?;
            let mut map = RelayMap::from(url);
            if !cfg.relay_token.is_empty() {
                map = map.with_auth_token(cfg.relay_token.trim());
            }
            Endpoint::builder(presets::Minimal).relay_mode(RelayMode::Custom(map))
        }
    };
    let transport = QuicTransportConfig::builder()
        // The usual control, CUBIC, takes every lost packet for a full line
        // and slows down. On weak Wi-Fi or mobile data a long document then
        // needs several times as long as the line does.
        .congestion_controller_factory(Arc::new(Bbr3Config::default()))
        .max_idle_timeout(Some(Duration::from_secs(10).try_into()?))
        .keep_alive_interval(Duration::from_secs(3))
        // A path that went silent, because the other side has a new address,
        // must not hold up a job for long.
        .default_path_keep_alive_interval(Duration::from_secs(2))
        .default_path_max_idle_timeout(Duration::from_secs(6))
        .build();
    let mut builder = builder.secret_key(n.key.clone()).transport_config(transport);
    if n.is_host() {
        builder = builder.alpns(vec![ALPN.to_vec()]);
    }
    if port != 0 {
        builder = builder.bind_addr(format!("0.0.0.0:{port}"))?;
    }
    tokio::time::timeout(BIND, builder.bind()).await.context("the network of this computer does not answer")?.map_err(Into::into)
}

/// Finds computers nearby. Two parts, because the one inside the endpoint
/// does not report a host while the endpoint itself is looking for it.
fn multicast(n: &Inner, ep: &Endpoint) -> Result<MdnsAddressLookup> {
    let mdns = |advertise| {
        MdnsAddressLookup::builder()
            .advertise(advertise)
            .service_name(SERVICE)
            .discovery_cadence(Duration::from_secs(2))
            .build(ep.id())
            .map_err(|e| anyhow::anyhow!("multicast is not available: {e}"))
    };
    // Only computers that share printers announce themselves.
    let (inside, watcher) = (mdns(n.is_host())?, mdns(false)?);
    ep.address_lookup()?.add(inside);
    Ok(watcher)
}

/// Whatever goes wrong, it builds the endpoint again, until the device is shut
/// down.
pub async fn run(n: Arc<Inner>) {
    tokio::spawn(notice_sleep(n.clone()));
    let mut wait = 1;
    loop {
        let port = if n.is_host() { n.port } else { 0 };
        let bound = match bind(&n, port).await {
            // Another program has the port; any other works too.
            Err(e) if port != 0 => {
                tracing::warn!("UDP port {port} cannot be used ({e:#}); taking another");
                bind(&n, 0).await
            }
            r => r,
        };
        let ep = match bound {
            Ok(ep) => ep,
            Err(e) => {
                tracing::warn!("no network yet: {e:#}");
                *lock(&n.net_error) = format!("{e:#}");
                n.touch();
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(wait)) => {}
                    _ = n.net_restart.notified() => {}
                }
                wait = (wait * 2).min(30);
                continue;
            }
        };
        wait = 1;
        tracing::info!(id = %ep.id(), sockets = ?ep.bound_sockets(), "on the network");
        lock(&n.net_error).clear();
        n.net.send_replace(Some(ep.clone()));
        n.touch();
        let mut tasks = tokio::task::JoinSet::new();
        tasks.spawn(watch_neighbours(n.clone(), ep.clone()));
        if n.is_host() {
            tasks.spawn(host::accept(n.clone(), ep.clone()));
        }
        tokio::select! {
            _ = n.net_restart.notified() => tracing::info!("network settings changed"),
            _ = ep.closed() => {
                if n.closing.load(Ordering::Relaxed) {
                    return;
                }
                tracing::warn!("the endpoint closed by itself")
            }
            // The accept loop only ends together with the endpoint.
            Some(_) = tasks.join_next() => tracing::warn!("a network task ended"),
        }
        n.net.send_replace(None);
        let _ = tokio::time::timeout(Duration::from_secs(3), ep.close()).await;
        tasks.abort_all();
        while tasks.join_next().await.is_some() {}
    }
}

async fn watch_neighbours(n: Arc<Inner>, ep: Endpoint) {
    // Another program may hold the multicast port. Links and the internet
    // work without it.
    let mdns = loop {
        let result = multicast(&n, &ep);
        let error = result.as_ref().err().map(|e| format!("{e:#}")).unwrap_or_default();
        if std::mem::replace(&mut *lock(&n.multicast_error), error.clone()) != error {
            if !error.is_empty() {
                tracing::warn!("computers nearby are not found by themselves: {error}");
            }
            n.touch();
        }
        match result {
            Ok(m) => break m,
            Err(_) => tokio::time::sleep(Duration::from_secs(30)).await,
        }
    };
    let mut events = mdns.subscribe().await;
    while let Some(e) = events.next().await {
        match e {
            DiscoveryEvent::Discovered { endpoint_info, .. } => client::seen(&n, &endpoint_info as &EndpointInfo),
            DiscoveryEvent::Expired { endpoint_id } => client::gone(&n, &endpoint_id.to_string()),
            _ => {}
        }
    }
    // The network loop restarts everything if this returns.
}

/// A computer that wakes up may be somewhere else. Wall-clock time that runs
/// ahead of the timer gives it away.
async fn notice_sleep(n: Arc<Inner>) {
    let step = Duration::from_secs(5);
    loop {
        let (wall, mono) = (SystemTime::now(), Instant::now());
        tokio::time::sleep(step).await;
        let slept = wall.elapsed().unwrap_or_default().max(mono.elapsed());
        if slept > step + Duration::from_secs(15) {
            tracing::info!("woke up after {} s", slept.as_secs());
            n.network_changed().await;
        }
    }
}
