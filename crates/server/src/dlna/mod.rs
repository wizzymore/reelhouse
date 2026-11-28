//! DLNA / UPnP media server, so TVs (LG, Samsung, Sony…), consoles and other
//! DLNA players can browse the library with their built-in media player and
//! play the original files: no transcoding, so 4K HDR / Dolby Vision reach the
//! TV untouched.
//!
//! - `ssdp`: discovery (multicast announcements + search answers).
//! - this module: device description and the ContentDirectory /
//!   ConnectionManager SOAP services under `/dlna`.
//! - `content`: how the library maps to folders (DIDL-Lite).

mod content;
mod ssdp;
mod xml;

use axum::Router;
use axum::body::Body;
use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, post};
use tokio_util::sync::CancellationToken;

use crate::api::{ApiError, ApiResult};
use crate::state::AppState;
use crate::stream::serve_file;
use content::{DLNA_FEATURES, ObjectId};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/description.xml", get(description))
        .route(
            "/cds.xml",
            get(|| async { xml_response(xml::CDS_SCPD.to_string()) }),
        )
        .route(
            "/cms.xml",
            get(|| async { xml_response(xml::CMS_SCPD.to_string()) }),
        )
        .route("/icon.png", get(icon))
        .route("/cds/control", post(cds_control))
        .route("/cms/control", post(cms_control))
        .route("/cds/events", any(events))
        .route("/cms/events", any(events))
        .route("/media/{id}", get(media))
}

/// Start announcing on the LAN; stops (with a goodbye) on `shutdown`. Await
/// the handle after cancelling so the goodbye is actually sent.
pub fn start(
    server_id: &str,
    http_port: u16,
    shutdown: CancellationToken,
) -> tokio::task::JoinHandle<()> {
    let ssdp = ssdp::Ssdp::new(server_id, http_port);
    tokio::spawn(async move {
        if let Err(e) = ssdp.run(shutdown).await {
            tracing::warn!("DLNA discovery disabled: {e:#}");
        }
    })
}

fn xml_response(body: String) -> Response {
    (
        [(header::CONTENT_TYPE, "text/xml; charset=\"utf-8\"")],
        body,
    )
        .into_response()
}

async fn description(State(s): State<AppState>) -> Response {
    let info = s.info();
    xml_response(xml::device_description(&info.name, &info.id, &info.version))
}

async fn icon() -> Response {
    (
        [(header::CONTENT_TYPE, "image/png")],
        &include_bytes!("../../../../client/src-tauri/icons/128x128.png")[..],
    )
        .into_response()
}

/// `urn:…:ContentDirectory:1#Browse` → `Browse`.
fn soap_action(headers: &HeaderMap) -> String {
    headers
        .get("soapaction")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim_matches('"').rsplit('#').next())
        .unwrap_or_default()
        .to_string()
}

fn soap_ok(service: &str, action: &str, args: &[(&str, String)]) -> Response {
    let mut body = format!(r#"<u:{action}Response xmlns:u="{service}">"#);
    for (name, value) in args {
        body.push_str(&format!("<{name}>{}</{name}>", xml::escape(value)));
    }
    body.push_str(&format!("</u:{action}Response>"));
    xml_response(xml::soap_envelope(&body))
}

fn soap_error(code: u16, description: &str) -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        [(header::CONTENT_TYPE, "text/xml; charset=\"utf-8\"")],
        xml::soap_fault(code, description),
    )
        .into_response()
}

/// Base URL for links in responses: the address the client reached us on.
fn base_url(s: &AppState, headers: &HeaderMap) -> String {
    match headers.get(header::HOST).and_then(|h| h.to_str().ok()) {
        Some(host) => format!("http://{host}"),
        None => format!("http://{}:{}", s.info().hostname, s.info().port),
    }
}

/// Changes whenever something is added, so clients refresh cached listings.
fn system_update_id(s: &AppState) -> u32 {
    s.db.recently_added(1)
        .ok()
        .and_then(|v| v.first().map(|i| i.added_at as u32))
        .unwrap_or(0)
}

async fn cds_control(State(s): State<AppState>, headers: HeaderMap, body: String) -> Response {
    let action = soap_action(&headers);
    match action.as_str() {
        "Browse" => browse(&s, &headers, &body),
        "GetSystemUpdateID" => soap_ok(
            xml::CDS_TYPE,
            &action,
            &[("Id", system_update_id(&s).to_string())],
        ),
        "GetSearchCapabilities" => {
            soap_ok(xml::CDS_TYPE, &action, &[("SearchCaps", String::new())])
        }
        "GetSortCapabilities" => soap_ok(xml::CDS_TYPE, &action, &[("SortCaps", String::new())]),
        _ => soap_error(401, "Invalid Action"),
    }
}

fn browse(s: &AppState, headers: &HeaderMap, body: &str) -> Response {
    let arg = |name| xml::element(body, name).unwrap_or_default();
    let Some(id) = ObjectId::parse(&arg("ObjectID")) else {
        return soap_error(701, "No such object");
    };
    let start: usize = arg("StartingIndex").parse().unwrap_or(0);
    let count: usize = arg("RequestedCount").parse().unwrap_or(0);

    let entries = match arg("BrowseFlag").as_str() {
        "BrowseMetadata" => content::metadata(&s.db, &id).map(|e| e.map(|e| vec![e])),
        _ => content::children(&s.db, &id),
    };
    let entries = match entries {
        Ok(Some(e)) => e,
        Ok(None) => return soap_error(701, "No such object"),
        Err(e) => {
            tracing::warn!("DLNA browse failed: {e:#}");
            return soap_error(501, "Action Failed");
        }
    };
    let total = entries.len();
    let page: Vec<_> = entries
        .into_iter()
        .skip(start)
        .take(if count == 0 { usize::MAX } else { count })
        .collect();
    let returned = page.len();
    let audiobooks = match content::audiobook_libraries(&s.db) {
        Ok(a) => a,
        Err(e) => {
            tracing::warn!("DLNA browse failed: {e:#}");
            return soap_error(501, "Action Failed");
        }
    };
    let didl = content::didl(&page, &base_url(s, headers), &audiobooks);
    soap_ok(
        xml::CDS_TYPE,
        "Browse",
        &[
            ("Result", didl),
            ("NumberReturned", returned.to_string()),
            ("TotalMatches", total.to_string()),
            ("UpdateID", system_update_id(s).to_string()),
        ],
    )
}

async fn cms_control(headers: HeaderMap) -> Response {
    let action = soap_action(&headers);
    match action.as_str() {
        "GetProtocolInfo" => {
            // Everything `content::mime` can return: some players only show
            // items whose type is listed here.
            let source = [
                "video/x-matroska",
                "video/mp4",
                "video/webm",
                "video/x-msvideo",
                "video/vnd.dlna.mpeg-tts",
                "video/x-ms-wmv",
                "video/x-flv",
                "video/mpeg",
                "video/ogg",
                "audio/mpeg",
                "audio/mp4",
                "audio/flac",
                "audio/ogg",
                "audio/wav",
                "audio/aiff",
                "audio/x-ms-wma",
                "audio/aac",
                "audio/x-matroska",
            ]
            .map(|m| format!("http-get:*:{m}:*"))
            .join(",");
            soap_ok(
                xml::CMS_TYPE,
                &action,
                &[("Source", source), ("Sink", String::new())],
            )
        }
        "GetCurrentConnectionIDs" => {
            soap_ok(xml::CMS_TYPE, &action, &[("ConnectionIDs", "0".into())])
        }
        "GetCurrentConnectionInfo" => soap_ok(
            xml::CMS_TYPE,
            &action,
            &[
                ("RcsID", "-1".into()),
                ("AVTransportID", "-1".into()),
                ("ProtocolInfo", String::new()),
                ("PeerConnectionManager", String::new()),
                ("PeerConnectionID", "-1".into()),
                ("Direction", "Output".into()),
                ("Status", "OK".into()),
            ],
        ),
        _ => soap_error(401, "Invalid Action"),
    }
}

/// GENA eventing. Some TVs subscribe before browsing; we accept the
/// subscription (the library rarely changes while browsing) without sending
/// events.
async fn events(method: Method) -> Response {
    match method.as_str() {
        "SUBSCRIBE" => Response::builder()
            .status(StatusCode::OK)
            .header("SID", format!("uuid:{}", uuid::Uuid::new_v4()))
            .header("TIMEOUT", "Second-1800")
            .body(Body::empty())
            .unwrap_or_default(),
        "UNSUBSCRIBE" => StatusCode::OK.into_response(),
        _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
    }
}

/// The original file with the headers DLNA renderers look for. Byte ranges
/// (and HEAD) come from `serve_file`.
async fn media(
    State(s): State<AppState>,
    Path(id): Path<i64>,
    req: Request,
) -> ApiResult<Response> {
    let files =
        s.db.item_files(id)?
            .ok_or_else(|| ApiError::not_found("item"))?;
    let mime = files.info.as_ref().map_or("video/mpeg", |i| {
        content::mime(&i.container, i.video.is_none())
    });
    let mut res = serve_file(files.path, req).await;
    let h = res.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    h.insert(
        "contentFeatures.dlna.org",
        HeaderValue::from_static(DLNA_FEATURES),
    );
    h.insert(
        "transferMode.dlna.org",
        HeaderValue::from_static("Streaming"),
    );
    Ok(res)
}
