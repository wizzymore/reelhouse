//! SSDP: how DLNA/UPnP devices find each other. We announce ourselves on the
//! multicast group 239.255.255.250:1900 and answer `M-SEARCH` queries, always
//! pointing at our device description on the interface the asker can reach.

use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::time::Duration;

use anyhow::{Context, Result};
use socket2::{Domain, Protocol, Socket, Type};
use tokio::net::UdpSocket;
use tokio_util::sync::CancellationToken;

use super::xml::{CDS_TYPE, CMS_TYPE, DEVICE_TYPE};

const GROUP: Ipv4Addr = Ipv4Addr::new(239, 255, 255, 250);
const PORT: u16 = 1900;
const MAX_AGE: u32 = 1800;
/// Re-announce well within MAX_AGE.
const ANNOUNCE_EVERY: Duration = Duration::from_secs(600);

#[derive(Clone)]
pub struct Ssdp {
    /// `uuid:<server id>`
    udn: String,
    http_port: u16,
    server: String,
}

/// IPv4 interfaces we can be reached on: `(address, netmask)`.
fn interfaces() -> Vec<(Ipv4Addr, Ipv4Addr)> {
    if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|i| !i.is_loopback())
        .filter_map(|i| match i.addr {
            if_addrs::IfAddr::V4(a) => Some((a.ip, a.netmask)),
            _ => None,
        })
        .collect()
}

/// Our address on the same subnet as `peer` (else the first one).
fn local_ip_for(peer: Ipv4Addr) -> Option<Ipv4Addr> {
    let ifs = interfaces();
    ifs.iter()
        .find(|(ip, mask)| u32::from(*ip) & u32::from(*mask) == u32::from(peer) & u32::from(*mask))
        .or(ifs.first())
        .map(|(ip, _)| *ip)
}

impl Ssdp {
    pub fn new(server_id: &str, http_port: u16) -> Self {
        Self {
            udn: format!("uuid:{server_id}"),
            http_port,
            server: format!(
                "{}/1.0 UPnP/1.0 Reelhouse/{}",
                std::env::consts::OS,
                env!("CARGO_PKG_VERSION")
            ),
        }
    }

    /// `(NT/ST, USN)` pairs for everything we advertise.
    fn targets(&self) -> Vec<(String, String)> {
        let u = &self.udn;
        vec![
            ("upnp:rootdevice".into(), format!("{u}::upnp:rootdevice")),
            (u.clone(), u.clone()),
            (DEVICE_TYPE.into(), format!("{u}::{DEVICE_TYPE}")),
            (CDS_TYPE.into(), format!("{u}::{CDS_TYPE}")),
            (CMS_TYPE.into(), format!("{u}::{CMS_TYPE}")),
        ]
    }

    fn location(&self, ip: Ipv4Addr) -> String {
        format!("http://{ip}:{}/dlna/description.xml", self.http_port)
    }

    fn notify(&self, nt: &str, usn: &str, ip: Ipv4Addr, alive: bool) -> String {
        let mut m =
            format!("NOTIFY * HTTP/1.1\r\nHOST: {GROUP}:{PORT}\r\nNT: {nt}\r\nUSN: {usn}\r\n");
        if alive {
            m.push_str(&format!(
                "NTS: ssdp:alive\r\nCACHE-CONTROL: max-age={MAX_AGE}\r\nLOCATION: {}\r\nSERVER: {}\r\n",
                self.location(ip),
                self.server
            ));
        } else {
            m.push_str("NTS: ssdp:byebye\r\n");
        }
        m.push_str("\r\n");
        m
    }

    fn search_response(&self, st: &str, usn: &str, ip: Ipv4Addr) -> String {
        format!(
            "HTTP/1.1 200 OK\r\nCACHE-CONTROL: max-age={MAX_AGE}\r\nEXT:\r\nLOCATION: {}\r\nSERVER: {}\r\nST: {st}\r\nUSN: {usn}\r\nContent-Length: 0\r\n\r\n",
            self.location(ip),
            self.server
        )
    }

    /// Answers for an `M-SEARCH` request, if it is one we should answer.
    fn answer(&self, request: &str, peer: Ipv4Addr) -> Vec<String> {
        let mut lines = request.lines();
        if !lines.next().is_some_and(|l| l.starts_with("M-SEARCH")) {
            return vec![];
        }
        let header = |name: &str| {
            request.lines().find_map(|l| {
                let (k, v) = l.split_once(':')?;
                k.trim()
                    .eq_ignore_ascii_case(name)
                    .then(|| v.trim().trim_matches('"').to_string())
            })
        };
        if header("MAN").as_deref() != Some("ssdp:discover") {
            return vec![];
        }
        let Some(st) = header("ST") else {
            return vec![];
        };
        let Some(ip) = local_ip_for(peer) else {
            return vec![];
        };
        self.targets()
            .into_iter()
            .filter(|(nt, _)| st == "ssdp:all" || *nt == st)
            .map(|(nt, usn)| self.search_response(&nt, &usn, ip))
            .collect()
    }

    async fn announce(&self, sender: &Socket, alive: bool) {
        for (ip, _) in interfaces() {
            if sender.set_multicast_if_v4(&ip).is_err() {
                continue;
            }
            for (nt, usn) in self.targets() {
                let msg = self.notify(&nt, &usn, ip, alive);
                let _ = sender.send_to(msg.as_bytes(), &SocketAddrV4::new(GROUP, PORT).into());
            }
        }
    }

    /// Run until `shutdown`; then say goodbye.
    pub async fn run(self, shutdown: CancellationToken) -> Result<()> {
        let listener = listen_socket()?;
        let sender = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
        sender.set_multicast_ttl_v4(4)?;
        sender.set_multicast_loop_v4(true)?;
        sender.bind(&SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)).into())?;

        // A few announcements at start-up: UDP may drop one.
        for delay in [0u64, 1, 3] {
            tokio::time::sleep(Duration::from_secs(delay)).await;
            self.announce(&sender, true).await;
        }
        tracing::info!("DLNA: announced as {DEVICE_TYPE}");

        let mut tick = tokio::time::interval(ANNOUNCE_EVERY);
        tick.tick().await; // the first tick fires immediately
        let mut buf = [0u8; 2048];
        loop {
            tokio::select! {
                _ = shutdown.cancelled() => {
                    self.announce(&sender, false).await;
                    return Ok(());
                }
                _ = tick.tick() => self.announce(&sender, true).await,
                r = listener.recv_from(&mut buf) => {
                    let Ok((n, SocketAddr::V4(peer))) = r else { continue };
                    let request = String::from_utf8_lossy(&buf[..n]);
                    for reply in self.answer(&request, *peer.ip()) {
                        let _ = listener.send_to(reply.as_bytes(), peer).await;
                    }
                }
            }
        }
    }
}

/// UDP 1900, shared with any other SSDP software on the machine, joined to
/// the multicast group on every IPv4 interface.
fn listen_socket() -> Result<UdpSocket> {
    let s = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    s.set_reuse_address(true)?;
    #[cfg(unix)]
    s.set_reuse_port(true)?;
    s.bind(&SocketAddr::from((Ipv4Addr::UNSPECIFIED, PORT)).into())
        .context("binding UDP port 1900")?;
    let mut joined = 0;
    for (ip, _) in interfaces() {
        if s.join_multicast_v4(&GROUP, &ip).is_ok() {
            joined += 1;
        }
    }
    anyhow::ensure!(
        joined > 0,
        "could not join the SSDP multicast group on any interface"
    );
    s.set_nonblocking(true)?;
    Ok(UdpSocket::from_std(s.into())?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_searches() {
        let ssdp = Ssdp::new("abc", 7480);
        let search = |st: &str| {
            format!(
                "M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: {st}\r\n\r\n"
            )
        };
        let peer = Ipv4Addr::new(192, 168, 1, 50);
        // Only meaningful where the machine has an IPv4 interface.
        if local_ip_for(peer).is_none() {
            return;
        }
        assert_eq!(ssdp.answer(&search("ssdp:all"), peer).len(), 5);
        let r = ssdp.answer(&search(DEVICE_TYPE), peer);
        assert_eq!(r.len(), 1);
        assert!(r[0].contains("USN: uuid:abc::urn:schemas-upnp-org:device:MediaServer:1"));
        assert!(r[0].contains("/dlna/description.xml"));
        assert!(
            ssdp.answer(&search("urn:other:device:Printer:1"), peer)
                .is_empty()
        );
        assert!(ssdp.answer("NOTIFY * HTTP/1.1\r\n\r\n", peer).is_empty());
    }
}
