//! LAN discovery: the server announces itself, clients find it without the
//! user ever typing an IP address or port.
//!
//! Two mechanisms run side by side:
//! * **mDNS / DNS-SD** (`_reelhouse._tcp.local.`), the standard way.
//! * **UDP broadcast** on [`DISCOVERY_UDP_PORT`], a fallback for networks and
//!   Windows setups where multicast is filtered.

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use api_types::{
    DISCOVERY_PROBE, DISCOVERY_UDP_PORT, DiscoveredServer, MDNS_SERVICE_TYPE, ServerInfo,
};
use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};

/// Keeps the server visible on the LAN until dropped.
pub struct Announcer {
    daemon: ServiceDaemon,
    fullname: String,
    stop: Arc<AtomicBool>,
}

impl Announcer {
    pub fn start(info: &ServerInfo) -> Result<Self> {
        let daemon = ServiceDaemon::new().context("starting mDNS daemon")?;
        let short_id: String = info.id.chars().take(8).collect();
        let instance = format!("{} ({short_id})", info.name);
        // Never announce the machine's own host name: the OS's mDNS responder
        // already owns it, and a second claim makes macOS treat it as a name
        // conflict and rename the computer (mini.local → mini-2.local).
        let host = mdns_host(&info.id);
        let props = [
            ("id", info.id.as_str()),
            ("name", info.name.as_str()),
            ("ver", info.version.as_str()),
        ];
        let service = ServiceInfo::new(
            MDNS_SERVICE_TYPE,
            &instance,
            &host,
            "",
            info.port,
            &props[..],
        )
        .context("building mDNS service info")?
        .enable_addr_auto();
        let fullname = service.get_fullname().to_string();
        daemon
            .register(service)
            .context("registering mDNS service")?;

        let stop = Arc::new(AtomicBool::new(false));
        spawn_udp_responder(info.clone(), stop.clone());

        tracing::info!(%instance, "announcing on mDNS as {MDNS_SERVICE_TYPE}");
        Ok(Self {
            daemon,
            fullname,
            stop,
        })
    }
}

impl Drop for Announcer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.daemon.unregister(&self.fullname);
        let _ = self.daemon.shutdown();
    }
}

/// A host name unique to this server (`reelhouse-1a2b3c4d.local.`), so it can
/// never collide with the computer's own `.local` name.
pub fn mdns_host(server_id: &str) -> String {
    let short: String = server_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(8)
        .collect();
    format!("reelhouse-{}.local.", short.to_ascii_lowercase())
}

fn spawn_udp_responder(info: ServerInfo, stop: Arc<AtomicBool>) {
    thread::Builder::new()
        .name("discovery-udp".into())
        .spawn(move || {
            let socket = match UdpSocket::bind((Ipv4Addr::UNSPECIFIED, DISCOVERY_UDP_PORT)) {
                Ok(s) => s,
                Err(e) => {
                    tracing::warn!("UDP discovery responder disabled: {e}");
                    return;
                }
            };
            let _ = socket.set_read_timeout(Some(Duration::from_millis(500)));
            let reply = serde_json::to_vec(&info).expect("ServerInfo serializes");
            let mut buf = [0u8; 256];
            while !stop.load(Ordering::Relaxed) {
                match socket.recv_from(&mut buf) {
                    Ok((n, from)) if &buf[..n] == DISCOVERY_PROBE => {
                        let _ = socket.send_to(&reply, from);
                    }
                    _ => {}
                }
            }
        })
        .expect("spawning discovery thread");
}

/// Browse the LAN for servers for `timeout`. Blocking; call it from a thread
/// or `spawn_blocking`.
pub fn browse(timeout: Duration) -> Vec<DiscoveredServer> {
    let udp = thread::spawn(move || browse_udp(timeout).unwrap_or_default());
    let mut found = browse_mdns(timeout).unwrap_or_else(|e| {
        tracing::warn!("mDNS browse failed: {e:#}");
        BTreeMap::new()
    });
    for server in udp.join().unwrap_or_default() {
        let entry = found
            .entry(server.id.clone())
            .or_insert_with(|| DiscoveredServer {
                urls: vec![],
                ..server.clone()
            });
        for url in server.urls {
            if !entry.urls.contains(&url) {
                entry.urls.push(url);
            }
        }
    }
    found.into_values().collect()
}

fn browse_mdns(timeout: Duration) -> Result<BTreeMap<String, DiscoveredServer>> {
    let daemon = ServiceDaemon::new()?;
    let rx = daemon.browse(MDNS_SERVICE_TYPE)?;
    let deadline = Instant::now() + timeout;
    let mut found = BTreeMap::new();
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        let Ok(event) = rx.recv_timeout(left) else {
            break;
        };
        if let ServiceEvent::ServiceResolved(svc) = event {
            let Some(id) = svc.get_property_val_str("id").map(str::to_string) else {
                continue;
            };
            let mut ips: Vec<Ipv4Addr> = svc.get_addresses_v4().into_iter().collect();
            ips.sort_by_key(|ip| (!ip.is_private(), *ip));
            let mut urls: Vec<String> = ips
                .iter()
                .map(|ip| format!("http://{ip}:{}", svc.get_port()))
                .collect();
            urls.push(format!(
                "http://{}:{}",
                svc.get_hostname().trim_end_matches('.'),
                svc.get_port()
            ));
            found.insert(
                id.clone(),
                DiscoveredServer {
                    id,
                    name: svc
                        .get_property_val_str("name")
                        .unwrap_or("Reelhouse")
                        .to_string(),
                    version: svc.get_property_val_str("ver").unwrap_or("?").to_string(),
                    urls,
                },
            );
        }
    }
    let _ = daemon.stop_browse(MDNS_SERVICE_TYPE);
    let _ = daemon.shutdown();
    Ok(found)
}

fn browse_udp(timeout: Duration) -> Result<Vec<DiscoveredServer>> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    socket.set_broadcast(true)?;
    socket.send_to(DISCOVERY_PROBE, (Ipv4Addr::BROADCAST, DISCOVERY_UDP_PORT))?;
    // Also probe loopback, so a server on this same machine is always found.
    let _ = socket.send_to(DISCOVERY_PROBE, (Ipv4Addr::LOCALHOST, DISCOVERY_UDP_PORT));

    let deadline = Instant::now() + timeout;
    let mut out: Vec<DiscoveredServer> = Vec::new();
    let mut buf = [0u8; 2048];
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        socket.set_read_timeout(Some(left.max(Duration::from_millis(1))))?;
        let Ok((n, from)) = socket.recv_from(&mut buf) else {
            break;
        };
        let Ok(info) = serde_json::from_slice::<ServerInfo>(&buf[..n]) else {
            continue;
        };
        let url = url_for(from, info.port);
        match out.iter_mut().find(|s| s.id == info.id) {
            Some(s) if !s.urls.contains(&url) => s.urls.push(url),
            Some(_) => {}
            None => out.push(DiscoveredServer {
                id: info.id,
                name: info.name,
                version: info.version,
                urls: vec![url],
            }),
        }
    }
    // Prefer LAN addresses over loopback so saved URLs work from other PCs too.
    for s in &mut out {
        s.urls.sort_by_key(|u| u.contains("127.0.0.1"));
    }
    Ok(out)
}

fn url_for(from: SocketAddr, port: u16) -> String {
    match from.ip() {
        IpAddr::V4(ip) => format!("http://{ip}:{port}"),
        IpAddr::V6(ip) => format!("http://[{ip}]:{port}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mdns_host_is_unique_and_not_the_machine_name() {
        assert_eq!(mdns_host("46E00817-df91-4d3a"), "reelhouse-46e00817.local.");
    }
}
