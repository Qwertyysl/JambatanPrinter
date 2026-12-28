//! Keeps the device on the network, for as long as the program runs.

use crate::config::Internet;
use crate::{Inner, client, host, lock};
use anyhow::{Context, Result};
use iroh::address_lookup::{AddressLookup, EndpointData, EndpointInfo, Error as AddressLookupError, Item};
use iroh::endpoint::{QuicTransportConfig, presets};
use iroh::{Endpoint, EndpointId, RelayMap, RelayMode, RelayUrl, Watcher};
use iroh_mdns_address_lookup::{DiscoveryEvent, MdnsAddressLookup};
use jambatan_core::proto::ALPN;
use n0_future::{StreamExt, boxed::BoxStream};
use noq_proto::congestion::Bbr3Config;
use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Arc, Mutex};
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

/// The part of the multicast inside the endpoint: it announces a host and
/// finds one by its key. It can be replaced while the endpoint is running.
#[derive(Clone, Debug, Default)]
struct Inside(Arc<Mutex<(Option<MdnsAddressLookup>, Option<EndpointData>)>>);

impl Inside {
    fn replace(&self, new: MdnsAddressLookup) {
        let mut now = lock(&self.0);
        if let Some(data) = &now.1 {
            new.publish(data);
        }
        now.0 = Some(new);
    }
}

impl AddressLookup for Inside {
    fn publish(&self, data: &EndpointData) {
        let mut now = lock(&self.0);
        if let Some(m) = &now.0 {
            m.publish(data);
        }
        now.1 = Some(data.clone());
    }

    fn resolve(&self, id: EndpointId) -> Option<BoxStream<Result<Item, AddressLookupError>>> {
        lock(&self.0).0.as_ref()?.resolve(id)
    }
}

/// One address of this computer on each network it is on. A cable and Wi-Fi
/// can be two networks, with a printer on each.
async fn own_addresses() -> Vec<Ipv4Addr> {
    let state = netwatch::interfaces::State::new().await;
    let mut all: Vec<Ipv4Addr> = state
        .interfaces
        .values()
        .filter(|i| i.is_up())
        .flat_map(|i| i.addrs())
        .filter_map(|a| match a.addr() {
            IpAddr::V4(a) => Some(a),
            IpAddr::V6(_) => None,
        })
        // A new address is not ready at once.
        .filter(|a| !a.is_loopback() && std::net::UdpSocket::bind((*a, 0)).is_ok())
        .collect();
    all.sort();
    all.dedup();
    all
}

/// Finds computers nearby. Two parts, because the one inside the endpoint
/// does not report a host while the endpoint itself is looking for it.
fn multicast(n: &Inner, ep: &Endpoint, inside: &Inside, on: &[Ipv4Addr]) -> Result<MdnsAddressLookup> {
    let mdns = |advertise| {
        MdnsAddressLookup::builder()
            .advertise(advertise)
            .service_name(SERVICE)
            .discovery_cadence(Duration::from_secs(2))
            .interfaces(on.to_vec())
            .build(ep.id())
            .map_err(|e| anyhow::anyhow!("multicast is not available: {e}"))
    };
    // Only computers that share printers announce themselves.
    let (new, watcher) = (mdns(n.is_host())?, mdns(false)?);
    inside.replace(new);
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
        tasks.spawn({
            let (n, ep) = (n.clone(), ep.clone());
            async move {
                if let Err(e) = watch_neighbours(n, ep).await {
                    tracing::warn!("looking for computers nearby ended: {e:#}");
                }
            }
        });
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

/// How long a host that was there before may take to answer again.
const SILENT: Duration = Duration::from_secs(15);

async fn watch_neighbours(n: Arc<Inner>, ep: Endpoint) -> Result<()> {
    let inside = Inside::default();
    ep.address_lookup()?.add(inside.clone());
    let mut moves = ep.watch_addr();
    let mut on: Option<Vec<Ipv4Addr>> = None;
    let mut watcher = None;
    let mut events = None;
    // Hosts that the watcher before this one knew, until this one finds them.
    let mut silent: HashSet<String> = HashSet::new();
    let mut silent_until = Instant::now();
    // An address that has just come may not be ready yet: a second look.
    let mut second = true;
    loop {
        let own = own_addresses().await;
        let mut wait = Duration::from_secs(if std::mem::take(&mut second) { 4 } else { 3600 });
        if on.as_ref() != Some(&own) {
            let result = multicast(&n, &ep, &inside, &own);
            // Another program may hold the multicast port. Links and the
            // internet work without it.
            let error = result.as_ref().err().map(|e| format!("{e:#}")).unwrap_or_default();
            if std::mem::replace(&mut *lock(&n.multicast_error), error.clone()) != error {
                if !error.is_empty() {
                    tracing::warn!("computers nearby are not found by themselves: {error}");
                }
                n.touch();
            }
            match result {
                Ok(m) => {
                    tracing::info!("looking for computers nearby from {own:?}");
                    events = Some(m.subscribe().await);
                    watcher = Some(m);
                    on = Some(own);
                    silent = client::near(&n);
                    silent_until = Instant::now() + SILENT;
                }
                Err(_) => {
                    on = None;
                    wait = Duration::from_secs(30);
                }
            }
        }
        let mut look = Instant::now() + wait;
        loop {
            tokio::select! {
                e = async { events.as_mut()?.next().await }, if watcher.is_some() => match e {
                    Some(DiscoveryEvent::Discovered { endpoint_info, .. }) => {
                        silent.remove(&endpoint_info.endpoint_id.to_string());
                        client::seen(&n, &endpoint_info as &EndpointInfo);
                    }
                    Some(DiscoveryEvent::Expired { endpoint_id }) => client::gone(&n, &endpoint_id.to_string()),
                    Some(_) => {}
                    // The network loop restarts everything if this returns.
                    None => return Ok(()),
                },
                r = moves.updated() => {
                    r?;
                    // Several addresses often change together.
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    (look, second) = (Instant::now(), true);
                }
                _ = tokio::time::sleep_until(silent_until.into()), if !silent.is_empty() => {
                    silent.drain().for_each(|id| client::gone(&n, &id));
                }
                _ = tokio::time::sleep_until(look.into()) => break,
            }
        }
    }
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
