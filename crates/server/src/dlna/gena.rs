//! GENA eventing (UPnP Device Architecture 1.0, §4): TVs subscribe to a
//! service and we tell them when its evented state changes. For the
//! ContentDirectory that is `SystemUpdateID`, the library's version: a TV
//! that sees it change drops its cached folder listings.
//!
//! - `SUBSCRIBE` with `CALLBACK` and `NT: upnp:event` starts a subscription.
//!   We answer with a `SID`, then send the initial event (`SEQ: 0`) with every
//!   evented variable.
//! - `SUBSCRIBE` with a `SID` renews it, `UNSUBSCRIBE` ends it, and ones that
//!   aren't renewed expire.
//! - Library changes bump `SystemUpdateID` and subscribers get a `NOTIFY`, at
//!   most one every [`MODERATION`] (the spec's rate limit for it).
//!
//! `SystemUpdateID` starts at the server's start time (in seconds), so it
//! also changes on every restart and update: a TV asking for it afterwards
//! knows its cache is stale.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, ensure};
use api_types::ServerEvent;
use axum::body::Body;
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::broadcast::{self, error::RecvError, error::TryRecvError};
use tokio_util::sync::CancellationToken;

use super::xml::{escape, server_header};

/// Subscription length when the TV asks for none, or for longer/infinite.
const MAX_TIMEOUT: u64 = 1800;
const MIN_TIMEOUT: u64 = 60;
/// Every TV on a LAN fits; a bound keeps a misbehaving client from growing
/// the table forever.
const MAX_SUBSCRIPTIONS: usize = 64;
/// At most one `SystemUpdateID` event per subscriber this often.
pub const MODERATION: Duration = Duration::from_secs(2);
/// The initial event goes out after the `SUBSCRIBE` response; TVs may drop
/// events for a `SID` they haven't seen yet.
const INITIAL_DELAY: Duration = Duration::from_millis(200);
const SEND_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Service {
    ContentDirectory,
    ConnectionManager,
}

/// A delivery URL from a `CALLBACK` header.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Callback {
    /// `host:port` as written, for the `HOST` header.
    authority: String,
    addr: SocketAddr,
    path: String,
}

impl Callback {
    /// `http://<ip>[:port][/path]`. Only IP literals: the host must be the
    /// subscriber itself (see [`Events::subscribe`]).
    fn parse(url: &str) -> Option<Self> {
        let rest = url.strip_prefix("http://")?;
        let (authority, path) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, "/"),
        };
        let (host, port) = if let Some(v6) = authority.strip_prefix('[') {
            let (host, after) = v6.split_once(']')?;
            (host, after.strip_prefix(':'))
        } else {
            match authority.rsplit_once(':') {
                Some((h, p)) => (h, Some(p)),
                None => (authority, None),
            }
        };
        let ip: IpAddr = host.parse().ok()?;
        let port = match port {
            Some(p) => p.parse().ok()?,
            None => 80,
        };
        Some(Self {
            authority: authority.to_string(),
            addr: SocketAddr::new(ip, port),
            path: path.to_string(),
        })
    }
}

/// `<http://a/><http://b/>` → the URLs, in order (we try them in order).
fn parse_callbacks(header: &str) -> Vec<Callback> {
    header
        .split('<')
        .filter_map(|s| s.split_once('>'))
        .filter_map(|(url, _)| Callback::parse(url.trim()))
        .collect()
}

/// `Second-1800` / `Second-infinite` → seconds, within our limits.
fn parse_timeout(header: Option<&str>) -> u64 {
    header
        .and_then(|h| {
            let v = h.trim();
            v.get(..7)
                .filter(|p| p.eq_ignore_ascii_case("second-"))
                .map(|_| &v[7..])
        })
        .and_then(|secs| secs.parse::<u64>().ok())
        .unwrap_or(MAX_TIMEOUT)
        .clamp(MIN_TIMEOUT, MAX_TIMEOUT)
}

/// `::ffff:a.b.c.d` (a dual-stack socket's view of an IPv4 peer) → `a.b.c.d`.
fn canonical(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        v4 => v4,
    }
}

struct Subscription {
    service: Service,
    callbacks: Vec<Callback>,
    expires: Instant,
    /// `SEQ` of the next event: 0 for the initial one.
    seq: u32,
}

pub struct Events {
    update_id: AtomicU32,
    subs: Mutex<HashMap<String, Subscription>>,
    /// ConnectionManager's `SourceProtocolInfo` (constant).
    source_protocol_info: String,
}

impl Events {
    pub fn new(source_protocol_info: String) -> Arc<Self> {
        let start = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(1, |d| d.as_secs() as u32);
        Arc::new(Self {
            update_id: AtomicU32::new(start),
            subs: Mutex::new(HashMap::new()),
            source_protocol_info,
        })
    }

    /// The library's version, for `GetSystemUpdateID` and `Browse`.
    pub fn system_update_id(&self) -> u32 {
        self.update_id.load(Ordering::Relaxed)
    }

    fn bump(&self) {
        // ui4: wraps around after 2^32 - 1, as the spec says.
        self.update_id.fetch_add(1, Ordering::Relaxed);
    }

    fn subs(&self) -> std::sync::MutexGuard<'_, HashMap<String, Subscription>> {
        let mut subs = self.subs.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        subs.retain(|_, s| s.expires > now);
        subs
    }

    /// The evented variables of a service and their current values.
    fn properties(&self, service: Service) -> Vec<(&'static str, String)> {
        match service {
            Service::ContentDirectory => {
                vec![("SystemUpdateID", self.system_update_id().to_string())]
            }
            Service::ConnectionManager => vec![
                ("SourceProtocolInfo", self.source_protocol_info.clone()),
                ("SinkProtocolInfo", String::new()),
                ("CurrentConnectionIDs", "0".into()),
            ],
        }
    }

    fn body(&self, service: Service) -> String {
        let mut x = String::from(
            r#"<?xml version="1.0" encoding="utf-8"?><e:propertyset xmlns:e="urn:schemas-upnp-org:event-1-0">"#,
        );
        for (name, value) in self.properties(service) {
            x.push_str(&format!(
                "<e:property><{name}>{}</{name}></e:property>",
                escape(&value)
            ));
        }
        x.push_str("</e:propertyset>");
        x
    }

    /// `SUBSCRIBE` / `UNSUBSCRIBE` on a service's event URL. `peer` is the
    /// address the request came from.
    pub fn handle(
        self: &Arc<Self>,
        service: Service,
        method: &Method,
        headers: &HeaderMap,
        peer: IpAddr,
    ) -> Response {
        let header = |name: &str| {
            headers
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(str::trim)
        };
        let (sid, callback, nt) = (header("sid"), header("callback"), header("nt"));
        match method.as_str() {
            "SUBSCRIBE" => match (sid, callback, nt) {
                // A renewal carries only the SID.
                (Some(_), Some(_), _) | (Some(_), _, Some(_)) => {
                    StatusCode::BAD_REQUEST.into_response()
                }
                (Some(sid), None, None) => self.renew(service, sid, header("timeout")),
                (None, Some(callback), Some("upnp:event")) => {
                    self.subscribe(service, callback, header("timeout"), peer)
                }
                _ => StatusCode::PRECONDITION_FAILED.into_response(),
            },
            "UNSUBSCRIBE" => match (sid, callback, nt) {
                (Some(_), Some(_), _) | (Some(_), _, Some(_)) => {
                    StatusCode::BAD_REQUEST.into_response()
                }
                (Some(sid), None, None) => match self.subs().remove(sid) {
                    Some(_) => StatusCode::OK.into_response(),
                    None => StatusCode::PRECONDITION_FAILED.into_response(),
                },
                _ => StatusCode::PRECONDITION_FAILED.into_response(),
            },
            _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
        }
    }

    fn subscribe(
        self: &Arc<Self>,
        service: Service,
        callback: &str,
        timeout: Option<&str>,
        peer: IpAddr,
    ) -> Response {
        // Events only go back to the subscriber: otherwise anyone on the
        // network could make us send requests to any address.
        let peer = canonical(peer);
        let callbacks: Vec<Callback> = parse_callbacks(callback)
            .into_iter()
            .filter(|c| canonical(c.addr.ip()) == peer)
            .collect();
        if callbacks.is_empty() {
            tracing::debug!(%peer, callback, "DLNA: refused event subscription");
            return StatusCode::PRECONDITION_FAILED.into_response();
        }
        let secs = parse_timeout(timeout);
        let sid = format!("uuid:{}", uuid::Uuid::new_v4());
        {
            let mut subs = self.subs();
            if subs.len() >= MAX_SUBSCRIPTIONS {
                return StatusCode::SERVICE_UNAVAILABLE.into_response();
            }
            subs.insert(
                sid.clone(),
                Subscription {
                    service,
                    callbacks,
                    expires: Instant::now() + Duration::from_secs(secs),
                    seq: 0,
                },
            );
        }
        tracing::debug!(%peer, %sid, ?service, "DLNA: event subscription");
        let this = self.clone();
        let initial = sid.clone();
        tokio::spawn(async move {
            tokio::time::sleep(INITIAL_DELAY).await;
            this.send(&initial).await;
        });
        subscribed(&sid, secs)
    }

    fn renew(&self, service: Service, sid: &str, timeout: Option<&str>) -> Response {
        let secs = parse_timeout(timeout);
        match self.subs().get_mut(sid).filter(|s| s.service == service) {
            Some(s) => {
                s.expires = Instant::now() + Duration::from_secs(secs);
                subscribed(sid, secs)
            }
            // Unknown or expired (e.g. we restarted): the TV subscribes again.
            None => StatusCode::PRECONDITION_FAILED.into_response(),
        }
    }

    /// Send the current state to one subscriber: each of its callback URLs in
    /// turn until one accepts. A failed delivery keeps the subscription (the
    /// spec lets it run until it expires).
    async fn send(&self, sid: &str) -> bool {
        let Some((service, callbacks, seq)) = self.subs().get_mut(sid).map(|s| {
            let seq = s.seq;
            // After 2^32 - 1 comes 1: 0 only ever means "initial event".
            s.seq = s.seq.checked_add(1).unwrap_or(1);
            (s.service, s.callbacks.clone(), seq)
        }) else {
            return false;
        };
        let body = self.body(service);
        for cb in &callbacks {
            match notify(cb, sid, seq, &body).await {
                Ok(()) => return true,
                Err(e) => tracing::debug!(callback = %cb.addr, "DLNA: event not delivered: {e:#}"),
            }
        }
        false
    }

    /// Send the current state to every subscriber of `service`.
    pub async fn notify_all(&self, service: Service) {
        let sids: Vec<String> = self
            .subs()
            .iter()
            .filter(|(_, s)| s.service == service)
            .map(|(sid, _)| sid.clone())
            .collect();
        futures::future::join_all(sids.iter().map(|sid| self.send(sid))).await;
    }

    /// Turn library changes into `SystemUpdateID` events until `shutdown`.
    pub async fn run(
        self: Arc<Self>,
        mut changes: broadcast::Receiver<ServerEvent>,
        shutdown: CancellationToken,
    ) {
        let mut last_sent: Option<Instant> = None;
        loop {
            tokio::select! {
                _ = shutdown.cancelled() => return,
                r = changes.recv() => match r {
                    // Lagged: events were missed, some may have been changes.
                    Ok(ServerEvent::LibraryChanged { .. }) | Err(RecvError::Lagged(_)) => {}
                    Ok(_) => continue,
                    Err(RecvError::Closed) => return,
                },
            }
            if let Some(t) = last_sent {
                tokio::select! {
                    _ = shutdown.cancelled() => return,
                    _ = tokio::time::sleep_until((t + MODERATION).into()) => {}
                }
            }
            // Changes made while we waited are covered by this event.
            loop {
                match changes.try_recv() {
                    Ok(_) | Err(TryRecvError::Lagged(_)) => {}
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Closed) => return,
                }
            }
            // Bumped only now, so a TV browsing during the wait doesn't
            // already see the new version before the event tells it to reload.
            self.bump();
            last_sent = Some(Instant::now());
            self.notify_all(Service::ContentDirectory).await;
        }
    }
}

fn subscribed(sid: &str, secs: u64) -> Response {
    Response::builder()
        .status(StatusCode::OK)
        .header("SID", sid)
        .header("TIMEOUT", format!("Second-{secs}"))
        .header("SERVER", server_header())
        .body(Body::empty())
        .unwrap_or_default()
}

/// One `NOTIFY` request; Ok when the TV answers 200.
async fn notify(cb: &Callback, sid: &str, seq: u32, body: &str) -> Result<()> {
    let request = format!(
        "NOTIFY {path} HTTP/1.1\r\nHOST: {host}\r\nCONTENT-TYPE: text/xml; charset=\"utf-8\"\r\n\
         CONTENT-LENGTH: {len}\r\nNT: upnp:event\r\nNTS: upnp:propchange\r\nSID: {sid}\r\nSEQ: {seq}\r\n\
         CONNECTION: close\r\n\r\n{body}",
        path = cb.path,
        host = cb.authority,
        len = body.len(),
    );
    tokio::time::timeout(SEND_TIMEOUT, async {
        let mut stream = TcpStream::connect(cb.addr).await?;
        stream.write_all(request.as_bytes()).await?;
        // The status line is all we need.
        let mut answer = Vec::new();
        let mut buf = [0u8; 256];
        while !answer.contains(&b'\n') && answer.len() < 4096 {
            let n = stream.read(&mut buf).await?;
            if n == 0 {
                break;
            }
            answer.extend_from_slice(&buf[..n]);
        }
        let answer = String::from_utf8_lossy(&answer);
        let status = answer.lines().next().unwrap_or_default();
        ensure!(
            status.split_whitespace().nth(1) == Some("200"),
            "answered {status:?}"
        );
        Ok(())
    })
    .await
    .context("timed out")?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;
    use tokio::net::TcpListener;

    const LOCAL: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.insert(*k, v.parse().unwrap());
        }
        h
    }

    fn method(m: &str) -> Method {
        Method::from_bytes(m.as_bytes()).unwrap()
    }

    /// A fake TV: accepts one NOTIFY, answers 200, returns the request.
    async fn receive(listener: &TcpListener) -> String {
        let (mut s, _) = tokio::time::timeout(Duration::from_secs(5), listener.accept())
            .await
            .expect("no NOTIFY arrived")
            .unwrap();
        let mut got = Vec::new();
        let mut buf = [0u8; 1024];
        while !String::from_utf8_lossy(&got).contains("</e:propertyset>") {
            let n = s.read(&mut buf).await.unwrap();
            assert!(n > 0, "connection closed early");
            got.extend_from_slice(&buf[..n]);
        }
        s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
            .await
            .unwrap();
        String::from_utf8(got).unwrap()
    }

    #[test]
    fn parses_headers() {
        let cbs = parse_callbacks("<http://192.168.1.9:1234/notify?x=1> <http://[::1]/e>");
        assert_eq!(cbs.len(), 2);
        assert_eq!(cbs[0].addr, "192.168.1.9:1234".parse().unwrap());
        assert_eq!(cbs[0].path, "/notify?x=1");
        assert_eq!(cbs[0].authority, "192.168.1.9:1234");
        assert_eq!(cbs[1].addr, "[::1]:80".parse().unwrap());
        assert!(parse_callbacks("<https://1.2.3.4/>").is_empty());
        assert!(
            parse_callbacks("<http://tv.local/>").is_empty(),
            "IP literals only"
        );

        assert_eq!(parse_timeout(Some("Second-300")), 300);
        assert_eq!(parse_timeout(Some("second-infinite")), MAX_TIMEOUT);
        assert_eq!(parse_timeout(Some("Second-5")), MIN_TIMEOUT);
        assert_eq!(parse_timeout(None), MAX_TIMEOUT);
        assert_eq!(
            canonical("::ffff:192.168.1.9".parse().unwrap()),
            "192.168.1.9".parse::<IpAddr>().unwrap()
        );
    }

    #[tokio::test]
    async fn subscribe_notify_renew_unsubscribe() {
        let tv = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let callback = format!("<http://{}/events>", tv.local_addr().unwrap());
        let events = Events::new("http-get:*:video/mp4:*".into());
        let cds = Service::ContentDirectory;

        let res = events.handle(
            cds,
            &method("SUBSCRIBE"),
            &headers(&[
                ("callback", &callback),
                ("nt", "upnp:event"),
                ("timeout", "Second-300"),
            ]),
            LOCAL,
        );
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.headers()["timeout"], "Second-300");
        let sid = res.headers()["sid"].to_str().unwrap().to_string();
        assert!(sid.starts_with("uuid:"));

        // The initial event: SEQ 0, current version.
        let first = receive(&tv).await;
        let id = events.system_update_id();
        assert!(first.starts_with("NOTIFY /events HTTP/1.1\r\n"), "{first}");
        assert!(first.contains(&format!("SID: {sid}\r\n")));
        assert!(first.contains("SEQ: 0\r\n"));
        assert!(first.contains("NTS: upnp:propchange\r\n"));
        assert!(first.contains(&format!("<SystemUpdateID>{id}</SystemUpdateID>")));

        // A change: SEQ 1, new version.
        events.bump();
        let (_, second) = tokio::join!(events.notify_all(cds), receive(&tv));
        assert!(second.contains("SEQ: 1\r\n"));
        assert!(second.contains(&format!(
            "<SystemUpdateID>{}</SystemUpdateID>",
            id.wrapping_add(1)
        )));
        // ConnectionManager subscribers don't get ContentDirectory events.
        events.notify_all(Service::ConnectionManager).await;

        let renew = |sid: &str, service| {
            events
                .handle(
                    service,
                    &method("SUBSCRIBE"),
                    &headers(&[("sid", sid)]),
                    LOCAL,
                )
                .status()
        };
        assert_eq!(renew(&sid, cds), StatusCode::OK);
        assert_eq!(
            renew(&sid, Service::ConnectionManager),
            StatusCode::PRECONDITION_FAILED
        );
        assert_eq!(renew("uuid:unknown", cds), StatusCode::PRECONDITION_FAILED);
        // SID together with CALLBACK is malformed.
        let both = events.handle(
            cds,
            &method("SUBSCRIBE"),
            &headers(&[("sid", &sid), ("callback", &callback)]),
            LOCAL,
        );
        assert_eq!(both.status(), StatusCode::BAD_REQUEST);

        let unsubscribe = |sid: &str| {
            events
                .handle(
                    cds,
                    &method("UNSUBSCRIBE"),
                    &headers(&[("sid", sid)]),
                    LOCAL,
                )
                .status()
        };
        assert_eq!(unsubscribe(&sid), StatusCode::OK);
        assert_eq!(unsubscribe(&sid), StatusCode::PRECONDITION_FAILED);
        assert_eq!(renew(&sid, cds), StatusCode::PRECONDITION_FAILED);
    }

    #[tokio::test]
    async fn connection_manager_initial_event() {
        let tv = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let callback = format!("<http://{}/>", tv.local_addr().unwrap());
        let events = Events::new("http-get:*:audio/mpeg:*".into());
        let res = events.handle(
            Service::ConnectionManager,
            &method("SUBSCRIBE"),
            &headers(&[("callback", &callback), ("nt", "upnp:event")]),
            LOCAL,
        );
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.headers()["timeout"], format!("Second-{MAX_TIMEOUT}"));
        let event = receive(&tv).await;
        assert!(event.contains("<SourceProtocolInfo>http-get:*:audio/mpeg:*</SourceProtocolInfo>"));
        assert!(event.contains("<CurrentConnectionIDs>0</CurrentConnectionIDs>"));
        assert!(!event.contains("SystemUpdateID"));
    }

    #[tokio::test]
    async fn refuses_bad_subscriptions() {
        let events = Events::new(String::new());
        let subscribe = |pairs: &[(&'static str, &str)], peer: IpAddr| {
            events
                .handle(
                    Service::ContentDirectory,
                    &method("SUBSCRIBE"),
                    &headers(pairs),
                    peer,
                )
                .status()
        };
        let cb = "<http://127.0.0.1:9/>";
        // Callback on another host than the subscriber.
        assert_eq!(
            subscribe(
                &[("callback", cb), ("nt", "upnp:event")],
                "192.168.1.20".parse().unwrap()
            ),
            StatusCode::PRECONDITION_FAILED
        );
        // Missing or wrong NT, missing CALLBACK.
        assert_eq!(
            subscribe(&[("callback", cb)], LOCAL),
            StatusCode::PRECONDITION_FAILED
        );
        assert_eq!(
            subscribe(&[("callback", cb), ("nt", "other")], LOCAL),
            StatusCode::PRECONDITION_FAILED
        );
        assert_eq!(
            subscribe(&[("nt", "upnp:event")], LOCAL),
            StatusCode::PRECONDITION_FAILED
        );
        // A dual-stack socket's view of the same IPv4 peer is fine.
        assert_eq!(
            subscribe(
                &[("callback", cb), ("nt", "upnp:event")],
                "::ffff:127.0.0.1".parse().unwrap()
            ),
            StatusCode::OK
        );
        assert_eq!(
            events
                .handle(
                    Service::ContentDirectory,
                    &method("GET"),
                    &HeaderMap::new(),
                    LOCAL
                )
                .status(),
            StatusCode::METHOD_NOT_ALLOWED
        );
    }

    #[tokio::test]
    async fn library_changes_become_events() {
        let tv = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let callback = format!("<http://{}/>", tv.local_addr().unwrap());
        let events = Events::new(String::new());
        let res = events.handle(
            Service::ContentDirectory,
            &method("SUBSCRIBE"),
            &headers(&[("callback", &callback), ("nt", "upnp:event")]),
            LOCAL,
        );
        assert_eq!(res.status(), StatusCode::OK);
        let before = events.system_update_id();
        assert!(receive(&tv).await.contains("SEQ: 0\r\n"));

        let (tx, rx) = broadcast::channel(16);
        let shutdown = CancellationToken::new();
        let task = tokio::spawn(events.clone().run(rx, shutdown.clone()));
        // A burst of changes: one event.
        for library_id in [1, 2, 1] {
            tx.send(ServerEvent::LibraryChanged { library_id }).unwrap();
        }
        let event = receive(&tv).await;
        assert!(event.contains("SEQ: 1\r\n"));
        let after = events.system_update_id();
        assert_ne!(after, before);
        assert!(event.contains(&format!("<SystemUpdateID>{after}</SystemUpdateID>")));
        shutdown.cancel();
        task.await.unwrap();
    }
}
