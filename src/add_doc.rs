//! PLAN-006 `add://` 直读 AutoDown 文档读取器（单步 HTTPS + 只读准入 + ETag 缓存）。
//!
//! 职责边界：
//! - `add://host[:port]/path[?query][#fragment]` 构造等价 HTTPS 请求，
//!   发送 `Accept: text/vnd.autodown`，不请求部署描述。
//! - `#fragment` 仅客户端保留，绝不发往服务端。
//! - 复用 `ase_m0::autoweb` 的单源 URL 解析、同源重定向校验、媒体类型准入
//!   （拒绝 `text/html`，不回落到 WebView）、只读文档准入、ETag/`304`/`no-store`
//!   缓存与 SHA-256 摘要。

use ase_m0::autoweb::{
    admit_media, admit_readonly_document, parse_web_address, sha256_hex, AddressSpelling,
    AutowebCache, CacheKey, IngestOutcome, IngestRefusal, NavLimits, Representation,
    TransportResponse, WebAddress, ACCEPT_DOCUMENT, DOCUMENT_MEDIA,
};
use auto_ui_runtime::ui::autoweb_nav::AutowebNavOptions;
use std::io::Read;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddAddress {
    pub web: WebAddress,
    pub fragment: Option<String>,
}

impl AddAddress {
    pub fn https_url(&self) -> String {
        self.web.https_url()
    }

    pub fn display_address(&self) -> String {
        match self.web.port {
            Some(port) => format!(
                "add://{}:{}{}{}",
                self.web.host,
                port,
                self.web.path,
                self.web
                    .query
                    .as_deref()
                    .map(|q| format!("?{q}"))
                    .unwrap_or_default()
            ),
            None => format!(
                "add://{}{}{}",
                self.web.host,
                self.web.path,
                self.web
                    .query
                    .as_deref()
                    .map(|q| format!("?{q}"))
                    .unwrap_or_default()
            ),
        }
    }

    pub fn origin(&self) -> String {
        self.web.origin()
    }
}

/// 严格解析 `add://` 地址；`#fragment` 仅在客户端保留，不发往服务端。
pub fn parse_add_address(input: &str) -> Result<AddAddress, String> {
    let trimmed = input.trim();
    let Some((scheme, rest)) = trimmed.split_once("://") else {
        return Err(format!("not an add:// address: {trimmed:?}"));
    };
    if !scheme.eq_ignore_ascii_case("add") {
        return Err(format!("expected add:// scheme, got {scheme:?}"));
    }
    let (before_frag, fragment) = match rest.split_once('#') {
        Some((b, f)) => (b, (!f.is_empty()).then(|| f.to_string())),
        None => (rest, None),
    };
    let https_candidate = format!("https://{before_frag}");
    let mut web = parse_web_address(&https_candidate).map_err(|e| format!("resolve: {e}"))?;
    web.spelling = AddressSpelling::Https;
    Ok(AddAddress { web, fragment })
}

#[derive(Clone, Debug)]
pub struct AddDocOutcome {
    pub display_address: String,
    pub canonical_url: String,
    pub title: String,
    pub document: String,
    pub document_sha256_hex: String,
    pub cache_reused: bool,
    pub request_count: usize,
    pub vary_accept: bool,
}

pub enum AddDocEvent {
    Outcome {
        tab_id: usize,
        generation: u64,
        address: String,
        result: Result<AddDocOutcome, String>,
    },
}

struct AddStart {
    tab_id: usize,
    generation: u64,
    address: AddAddress,
    cancel: Arc<AtomicBool>,
}

pub struct AddDocWorker {
    cmd_tx: Sender<AddStart>,
    events: Mutex<Receiver<AddDocEvent>>,
    in_flight: Arc<AtomicUsize>,
}

impl AddDocWorker {
    pub fn spawn(options: AutowebNavOptions) -> Self {
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel::<AddStart>();
        let (event_tx, event_rx) = std::sync::mpsc::channel::<AddDocEvent>();
        let in_flight = Arc::new(AtomicUsize::new(0));
        let worker_in_flight = Arc::clone(&in_flight);
        std::thread::Builder::new()
            .name("autoscape-add-doc".to_string())
            .spawn(move || {
                let client = build_client(&options);
                let mut cache = AutowebCache::new();
                while let Ok(start) = cmd_rx.recv() {
                    worker_in_flight.store(1, Ordering::Release);
                    let result = match &client {
                        Ok(client) => fetch_add_document(
                            client,
                            &mut cache,
                            &start.address,
                            options.limits,
                            &start.cancel,
                        ),
                        Err(msg) => Err(format!("add client unavailable: {msg}")),
                    };
                    let _ = event_tx.send(AddDocEvent::Outcome {
                        tab_id: start.tab_id,
                        generation: start.generation,
                        address: start.address.display_address(),
                        result,
                    });
                    worker_in_flight.store(0, Ordering::Release);
                    auto_ui_runtime::ui::ace_node_desktop::notify_backend_completion();
                }
            })
            .expect("autoscape add-doc worker thread");
        Self {
            cmd_tx,
            events: Mutex::new(event_rx),
            in_flight,
        }
    }

    pub fn start(&self, tab_id: usize, generation: u64, address: AddAddress) -> Arc<AtomicBool> {
        let cancel = Arc::new(AtomicBool::new(false));
        let _ = self.cmd_tx.send(AddStart {
            tab_id,
            generation,
            address,
            cancel: Arc::clone(&cancel),
        });
        cancel
    }

    pub fn try_recv_event(&self) -> Option<AddDocEvent> {
        self.events.lock().ok()?.try_recv().ok()
    }

    pub fn in_flight(&self) -> usize {
        self.in_flight.load(Ordering::Acquire)
    }
}

fn build_client(options: &AutowebNavOptions) -> Result<reqwest::blocking::Client, String> {
    let mut builder = reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(5));
    if let Some(pem) = &options.extra_root_pem {
        let certificate = reqwest::Certificate::from_pem(pem)
            .map_err(|e| format!("invalid extra root PEM: {e}"))?;
        builder = builder.add_root_certificate(certificate);
    }
    builder
        .build()
        .map_err(|e| format!("reqwest client build failed: {e}"))
}

fn check_alive(cancel: &AtomicBool, started: Instant, limits: NavLimits) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("cancelled: navigation cancelled before completion".to_string());
    }
    if started.elapsed().as_millis() as u64 > limits.nav_deadline_ms {
        return Err(format!(
            "deadline: navigation exceeded deadline of {} ms",
            limits.nav_deadline_ms
        ));
    }
    Ok(())
}

pub fn derive_autodown_title(body: &str, fallback: &str) -> String {
    for line in body.lines() {
        let trimmed = line.trim();
        if let Some(heading) = trimmed.strip_prefix("# ") {
            let h = heading.trim();
            if !h.is_empty() {
                return h.to_string();
            }
        }
    }
    fallback.to_string()
}

fn status_reason(status: u16) -> String {
    match status {
        404 => "document-fetch: 404: target does not exist".to_string(),
        406 => "document-fetch: 406: no acceptable representation on this server".to_string(),
        500..=599 => format!("document-fetch: {status}: server error"),
        200..=299 => format!("document-fetch: {status}: unexpected success status (only 200 is accepted)"),
        other => format!("document-fetch: HTTP {other}"),
    }
}

fn fetch_add_document(
    client: &reqwest::blocking::Client,
    cache: &mut AutowebCache,
    address: &AddAddress,
    limits: NavLimits,
    cancel: &AtomicBool,
) -> Result<AddDocOutcome, String> {
    let started = Instant::now();
    let origin = address.origin();
    let mut url = address.web.clone();
    let mut hops = 0usize;
    let mut request_count = 0usize;
    let hard_cap = limits.document_bytes.saturating_add(1);

    loop {
        check_alive(cancel, started, limits)?;
        if url.origin() != origin {
            return Err(format!(
                "document-fetch: redirect target {:?} is cross-origin (base origin {origin}); refused",
                url.https_url()
            ));
        }

        let key = CacheKey {
            url: url.https_url(),
            representation: Representation::Document,
        };
        let conditional = cache.conditional_headers(&key);
        let sent_match = conditional.iter().any(|(k, _)| *k == "If-None-Match");

        let mut builder = client
            .get(url.https_url())
            .header("Accept", ACCEPT_DOCUMENT)
            .timeout(Duration::from_millis(limits.request_timeout_ms));
        for (k, v) in &conditional {
            builder = builder.header(*k, v);
        }

        request_count += 1;
        let mut response = builder.send().map_err(|err| {
            if err.is_timeout() {
                "document-fetch: request timed out".to_string()
            } else {
                format!("document-fetch: transport error: {err}")
            }
        })?;

        let status = response.status().as_u16();
        let headers: Vec<(String, String)> = response
            .headers()
            .iter()
            .filter_map(|(k, v)| Some((k.as_str().to_string(), v.to_str().ok()?.to_string())))
            .collect();
        let header_get = |name: &str| -> String {
            headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.clone())
                .unwrap_or_default()
        };

        if status != 304 && (300..400).contains(&status) {
            let location = header_get("Location");
            if location.is_empty() {
                return Err(format!(
                    "document-fetch: redirect status {status} without a Location header"
                ));
            }
            hops += 1;
            if hops > limits.max_hops {
                return Err(format!(
                    "document-fetch: redirect chain exceeds {} hops",
                    limits.max_hops
                ));
            }
            let next = url.resolve(&location).map_err(|r| r.message())?;
            url = next;
            continue;
        }

        if status != 200 && status != 304 {
            return Err(status_reason(status));
        }

        let mut body = Vec::new();
        if status == 200 {
            let ct = header_get("Content-Type");
            admit_media(&ct, DOCUMENT_MEDIA, true).map_err(|r| r.message())?;
            let mut buffer = [0u8; 16 * 1024];
            loop {
                if cancel.load(Ordering::Relaxed) {
                    return Err("cancelled: request cancelled mid-flight".to_string());
                }
                match response.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(read) => {
                        body.extend_from_slice(&buffer[..read]);
                        if body.len() > limits.document_bytes {
                            return Err(format!(
                                "document-media: representation exceeds limit: {} > {} bytes",
                                body.len().min(hard_cap),
                                limits.document_bytes
                            ));
                        }
                    }
                    Err(err) => {
                        return Err(if err.kind() == std::io::ErrorKind::TimedOut {
                            "document-fetch: request timed out".to_string()
                        } else {
                            format!("document-fetch: transport error: read body: {err}")
                        });
                    }
                }
            }
            let text = std::str::from_utf8(&body)
                .map_err(|e| format!("document-admission: document is not valid UTF-8: {e}"))?;
            admit_readonly_document(text).map_err(|r| r.message())?;
        }

        let vary_accept = header_get("Vary")
            .split(',')
            .any(|v| v.trim().eq_ignore_ascii_case("Accept"));
        let transport_resp = TransportResponse {
            status,
            headers,
            body: body.clone(),
        };
        let (final_bytes, cache_reused) = match cache.ingest(&key, &transport_resp, sent_match) {
            Ok(IngestOutcome::Reused) => {
                let entry = cache.entry(&key).expect("reuse implies entry");
                let resp_etag = transport_resp.header_get("ETag");
                let etag_matches = entry
                    .etag
                    .as_deref()
                    .is_some_and(|cached| cached.eq_ignore_ascii_case(resp_etag));
                if !resp_etag.is_empty() && !etag_matches {
                    return Err(format!(
                        "document-fetch: 304 ETag {resp_etag:?} does not identify the cached representation"
                    ));
                }
                (entry.body.clone(), true)
            }
            Ok(IngestOutcome::Stored { .. }) | Ok(IngestOutcome::FreshNotStored) => (body, false),
            Err(IngestRefusal(reason)) => return Err(format!("document-fetch: {reason}")),
        };

        let document = String::from_utf8(final_bytes.clone())
            .map_err(|e| format!("document-admission: document is not valid UTF-8: {e}"))?;
        let document_sha256_hex = sha256_hex(&final_bytes);
        let title = derive_autodown_title(&document, &address.web.host);
        return Ok(AddDocOutcome {
            display_address: address.display_address(),
            canonical_url: url.https_url(),
            title,
            document,
            document_sha256_hex,
            cache_reused,
            request_count,
            vary_accept,
        });
    }
}
