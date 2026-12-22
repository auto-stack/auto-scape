
//! PLAN-006 `add://` 直读 AutoDown 网页与普通 HTTPS 内容转交可行性验证（V-01、V-02、V-03）。
//!
//! 全部在隔离配置目录、隔离 WebView2 profile 与本地回环受控 TLS 服务上运行；
//! 零外部网络依赖。

#![cfg(windows)]


mod common;
use ase_m0::autoweb::{sha256_hex, NavLimits};
use auto_scape::browser_shell::{resolve_fixture_root, AutoscapeHost, BookmarkRoute};
use auto_scape::webview_probe::WebViewProbeOptions;
use auto_ui_runtime::ui::autoweb_nav::AutowebNavOptions;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn scratch(tag: &str) -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix(&format!("p006-{tag}-"))
        .tempdir()
        .expect("scratch dir")
}

fn fixture_root() -> PathBuf {
    resolve_fixture_root().expect("ASE_M0_TEXT_ROOT or sibling auto-lang fixtures")
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

mod tls_site {
    use super::*;

    #[derive(Clone)]
    pub struct Endpoint {
        pub status: u16,
        pub headers: Vec<(String, String)>,
        pub body: Vec<u8>,
        pub trickle: Option<(usize, u64)>,
    }

    impl Endpoint {
        pub fn ok(content_type: &str, body: &str, extra: &[(&str, String)]) -> Self {
            let mut headers = vec![("Content-Type".to_string(), content_type.to_string())];
            for (k, v) in extra {
                headers.push(((*k).to_string(), v.clone()));
            }
            Self {
                status: 200,
                headers,
                body: body.as_bytes().to_vec(),
                trickle: None,
            }
        }
    }

    #[derive(Clone, Debug)]
    pub struct ServedRequest {
        pub path: String,
        pub accept: String,
        #[allow(dead_code)]
        pub status_served: u16,
        #[allow(dead_code)]
        pub outcome: &'static str,
    }

    pub struct TestSite {
        pub port: u16,
        pub requests: Arc<Mutex<Vec<ServedRequest>>>,
        pub seen: Arc<Mutex<Vec<String>>>,
        pub routes: Arc<Mutex<HashMap<String, Endpoint>>>,
        pub negotiate_path: Arc<Mutex<Option<(String, String, String)>>>,
    }

    fn mint_certificate(names: &[&str]) -> (Vec<u8>, Vec<u8>, Vec<u8>, String) {
        let mut ca_params = rcgen::CertificateParams::new(Vec::new()).unwrap();
        ca_params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        ca_params
            .distinguished_name
            .push(rcgen::DnType::CommonName, "AutoScape PLAN-006 Test CA");
        ca_params.key_usages = vec![
            rcgen::KeyUsagePurpose::DigitalSignature,
            rcgen::KeyUsagePurpose::KeyCertSign,
            rcgen::KeyUsagePurpose::CrlSign,
        ];
        let ca_key = rcgen::KeyPair::generate().unwrap();
        let ca_cert = ca_params.self_signed(&ca_key).unwrap();

        let san: Vec<String> = names.iter().map(|s| (*s).to_string()).collect();
        let mut server_params = rcgen::CertificateParams::new(san).unwrap();
        server_params
            .distinguished_name
            .push(rcgen::DnType::CommonName, names[0]);
        let server_key = rcgen::KeyPair::generate().unwrap();
        let spki_hash: [u8; 32] = Sha256::digest(server_key.public_key_der()).into();
        let spki_pin = base64_encode(&spki_hash);
        let server_cert = server_params
            .signed_by(&server_key, &ca_cert, &ca_key)
            .unwrap();
        (
            server_cert.der().to_vec(),
            server_key.serialize_der().to_vec(),
            ca_cert.pem().as_bytes().to_vec(),
            spki_pin,
        )
    }

    pub fn spawn(names: &[&str]) -> (TestSite, Vec<u8>, String) {
        let (cert_der, key_der, ca_pem, spki_pin) = mint_certificate(names);
        let _ = rustls::crypto::ring::default_provider().install_default();
        let config = rustls::ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(
                vec![rustls::pki_types::CertificateDer::from(cert_der)],
                rustls::pki_types::PrivateKeyDer::Pkcs8(
                    rustls::pki_types::PrivatePkcs8KeyDer::from(key_der),
                ),
            )
            .expect("test server cert");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let routes = Arc::new(Mutex::new(HashMap::new()));
        let negotiate_path: Arc<Mutex<Option<(String, String, String)>>> =
            Arc::new(Mutex::new(None));

        let config = Arc::new(config);
        let reqs_c = Arc::clone(&requests);
        let seen_c = Arc::clone(&seen);
        let routes_c = Arc::clone(&routes);
        let neg_c = Arc::clone(&negotiate_path);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { break };
                let config = Arc::clone(&config);
                let requests = Arc::clone(&reqs_c);
                let seen = Arc::clone(&seen_c);
                let routes = Arc::clone(&routes_c);
                let neg = Arc::clone(&neg_c);
                std::thread::spawn(move || serve_conn(stream, config, requests, seen, routes, neg));
            }
        });

        (
            TestSite {
                port,
                requests,
                seen,
                routes,
                negotiate_path,
            },
            ca_pem,
            spki_pin,
        )
    }

    fn serve_conn(
        stream: std::net::TcpStream,
        config: Arc<rustls::ServerConfig>,
        requests: Arc<Mutex<Vec<ServedRequest>>>,
        seen: Arc<Mutex<Vec<String>>>,
        routes: Arc<Mutex<HashMap<String, Endpoint>>>,
        negotiate_path: Arc<Mutex<Option<(String, String, String)>>>,
    ) {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
        let Ok(conn) = rustls::ServerConnection::new(config) else {
            return;
        };
        let mut tls = rustls::StreamOwned::new(conn, stream);
        let mut head = Vec::new();
        let mut buf = [0u8; 1024];
        loop {
            match tls.read(&mut buf) {
                Ok(0) => return,
                Ok(n) => {
                    head.extend_from_slice(&buf[..n]);
                    if head.windows(4).any(|w| w == b"\r\n\r\n") {
                        break;
                    }
                }
                Err(_) => return,
            }
        }
        let head = String::from_utf8_lossy(&head).to_string();
        let path = head
            .lines()
            .next()
            .unwrap_or_default()
            .split(' ')
            .nth(1)
            .unwrap_or("/")
            .to_string();
        let route_path = path.split('?').next().unwrap_or("/").to_string();
        seen.lock().unwrap().push(route_path.clone());
        let accept = head
            .lines()
            .skip(1)
            .find_map(|l| {
                let (k, v) = l.split_once(':')?;
                k.trim().eq_ignore_ascii_case("Accept").then(|| v.trim().to_string())
            })
            .unwrap_or_default();

        let neg_ep = negotiate_path
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|(p, html, ad)| {
                if *p == route_path {
                    if accept.to_ascii_lowercase().contains("text/vnd.autodown") {
                        Some(Endpoint::ok(
                            "text/vnd.autodown; charset=utf-8",
                            ad,
                            &[("Vary", "Accept".to_string())],
                        ))
                    } else {
                        Some(Endpoint::ok(
                            "text/html; charset=utf-8",
                            html,
                            &[("Vary", "Accept".to_string())],
                        ))
                    }
                } else {
                    None
                }
            });

        let endpoint = neg_ep.or_else(|| routes.lock().unwrap().get(&route_path).cloned());
        let Some(endpoint) = endpoint else {
            requests.lock().unwrap().push(ServedRequest {
                path,
                accept,
                status_served: 404,
                outcome: "served",
            });
            let _ = tls.write_all(
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
            return;
        };

        let reason = match endpoint.status {
            200 => "OK",
            302 => "Found",
            404 => "Not Found",
            _ => "Status",
        };
        let mut response = format!("HTTP/1.1 {} {}\r\n", endpoint.status, reason);
        for (k, v) in &endpoint.headers {
            response.push_str(&format!("{k}: {v}\r\n"));
        }
        response.push_str(&format!("Content-Length: {}\r\n", endpoint.body.len()));
        response.push_str("Connection: close\r\n\r\n");
        if tls.write_all(response.as_bytes()).is_err() {
            requests.lock().unwrap().push(ServedRequest {
                path,
                accept,
                status_served: endpoint.status,
                outcome: "aborted",
            });
            return;
        }
        if let Some((chunks, per_chunk_ms)) = endpoint.trickle {
            let chunk_size = (endpoint.body.len() / chunks.max(1)).max(1);
            for chunk in endpoint.body.chunks(chunk_size) {
                std::thread::sleep(Duration::from_millis(per_chunk_ms));
                if tls.write_all(chunk).is_err() {
                    requests.lock().unwrap().push(ServedRequest {
                        path,
                        accept,
                        status_served: endpoint.status,
                        outcome: "aborted",
                    });
                    return;
                }
            }
        } else if !endpoint.body.is_empty() && tls.write_all(&endpoint.body).is_err() {
            requests.lock().unwrap().push(ServedRequest {
                path,
                accept,
                status_served: endpoint.status,
                outcome: "aborted",
            });
            return;
        }
        requests.lock().unwrap().push(ServedRequest {
            path,
            accept,
            status_served: endpoint.status,
            outcome: "served",
        });
    }

    impl TestSite {
        pub fn set(&self, path: &str, endpoint: Endpoint) {
            self.routes.lock().unwrap().insert(path.to_string(), endpoint);
        }

        pub fn set_negotiate(&self, path: &str, html: &str, autodown: &str) {
            *self.negotiate_path.lock().unwrap() =
                Some((path.to_string(), html.to_string(), autodown.to_string()));
        }

        pub fn log(&self) -> Vec<ServedRequest> {
            self.requests.lock().unwrap().clone()
        }

        pub fn seen_count(&self, path: &str) -> usize {
            self.seen.lock().unwrap().iter().filter(|p| *p == path).count()
        }
    }
}

use tls_site::Endpoint;

fn step_until(host: &mut AutoscapeHost, mut pred: impl FnMut(&AutoscapeHost) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(6);
    while !pred(host) && Instant::now() < deadline {
        host.step();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(pred(host), "timed out waiting for host condition");
}

fn nav_options(ca_pem: Vec<u8>, doc_limit: usize) -> AutowebNavOptions {
    let mut limits = NavLimits::default();
    limits.request_timeout_ms = 3000;
    limits.nav_deadline_ms = 5000;
    limits.document_bytes = doc_limit;
    AutowebNavOptions {
        extra_root_pem: Some(ca_pem),
        limits,
    }
}

#[test]
fn p006_v01_add_direct_autodown_window() {
    let _win_guard = common::real_window_lock();
    let started = Instant::now();
    let (site, ca_pem, _pin) = tls_site::spawn(&["localhost"]);
    let body = "# ADD Direct Guide\n\nDirect AutoDown document via `add://`.\n\n- Zero descriptor\n- Native viewport\n";
    site.set(
        "/guide",
        Endpoint::ok(
            "text/vnd.autodown; charset=utf-8",
            body,
            &[("Vary", "Accept".to_string())],
        ),
    );

    let temp = scratch("v01");
    let tmp = temp.path();
    let ca_path = tmp.join("ca.pem");
    std::fs::write(&ca_path, &ca_pem).unwrap();
    let ev_path = tmp.join("evidence.json");
    let add_url = format!("add://localhost:{}/guide?v=1#sec1", site.port);
    let script = format!("1:open:{add_url},2:wvwait:ADD Direct Guide");

    let exe = PathBuf::from(env!("CARGO_BIN_EXE_auto-scape"));
    let out = std::process::Command::new(&exe)
        .arg("--autoweb-root-ca")
        .arg(&ca_path)
        .arg("--config-home")
        .arg(tmp.join("config"))
        .arg("--evidence")
        .arg(&ev_path)
        .arg("--script")
        .arg(&script)
        .arg("--hold-ms")
        .arg("7000")
        .arg("--min-frames")
        .arg("8")
        .arg("--exit-on-script")
        .current_dir(tmp)
        .output()
        .expect("run auto-scape");

    let ev_body = std::fs::read_to_string(&ev_path).unwrap_or_default();
    assert!(
        out.status.success(),
        "auto-scape failed {:?}\nstdout: {}\nstderr: {}\nev: {}",
        out.status.code(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
        ev_body
    );
    let json: serde_json::Value = serde_json::from_str(&ev_body).unwrap();
    assert_eq!(json["shell_kind"], "auto");
    assert_eq!(json["script_completed"], true);
    assert!(json["frames_rendered"].as_u64().unwrap_or(0) >= 8);

    let before = &json["before_window_close"];
    assert!(before["errors"].as_array().unwrap().is_empty());
    assert!(before["session_host"]["live"].as_array().unwrap().is_empty());
    let expected_canonical = format!("add://localhost:{}/guide?v=1", site.port);
    assert_eq!(
        before["tabs"][0]["committed_address"].as_str(),
        Some(expected_canonical.as_str())
    );
    assert_eq!(
        before["tabs"][0]["committed_web"]["sha256"].as_str(),
        Some(sha256_hex(body.as_bytes()).as_str())
    );
    assert_eq!(
        before["tabs"][0]["committed_web"]["body_bytes"].as_u64(),
        Some(body.len() as u64)
    );

    let reqs = site.log();
    assert_eq!(reqs.len(), 1, "add:// must issue exactly 1 GET (no descriptor): {reqs:?}");
    assert_eq!(reqs[0].path, "/guide?v=1");
    assert_eq!(reqs[0].accept, "text/vnd.autodown");

    eprintln!(
        "p006_v01_add_direct_autodown_window elapsed: {:.3}s",
        started.elapsed().as_secs_f64()
    );
}

#[test]
fn p006_v02a_add_negative_controls() {
    let started = Instant::now();
    let (site, ca_pem, _) = tls_site::spawn(&["localhost"]);
    let (rogue_site, _, _) = tls_site::spawn(&["localhost"]);
    let (wrong_host_site, wrong_ca_pem, _) = tls_site::spawn(&["other.example"]);

    let good_body = "# Baseline Doc\n\nValid AutoDown.\n";
    site.set("/good", Endpoint::ok("text/vnd.autodown", good_body, &[]));
    site.set(
        "/html",
        Endpoint::ok("text/html; charset=utf-8", "<html><body>Hi</body></html>", &[]),
    );
    site.set(
        "/huge",
        Endpoint::ok("text/vnd.autodown", &"A".repeat(4096), &[]),
    );
    site.set(
        "/unsafe",
        Endpoint::ok("text/vnd.autodown", "# Bad\n\n<script>alert(1)</script>\n", &[]),
    );
    site.set(
        "/xorigin",
        Endpoint {
            status: 302,
            headers: vec![("Location".to_string(), "https://other.example/x".to_string())],
            body: Vec::new(),
            trickle: None,
        },
    );
    site.set(
        "/downgrade",
        Endpoint {
            status: 302,
            headers: vec![("Location".to_string(), "http://localhost/x".to_string())],
            body: Vec::new(),
            trickle: None,
        },
    );
    rogue_site.set("/good", Endpoint::ok("text/vnd.autodown", good_body, &[]));
    wrong_host_site.set("/good", Endpoint::ok("text/vnd.autodown", good_body, &[]));

    let dir = scratch("v02a");
    let mut host = AutoscapeHost::with_roots(fixture_root(), dir.path().to_path_buf())
        .with_autoweb_options(nav_options(ca_pem.clone(), 1024));

    let good_url = format!("add://localhost:{}/good", site.port);
    host.navigate(&good_url).unwrap();
    step_until(&mut host, |h| {
        h.active_tab().pending.is_none()
            && h.active_tab().committed_address() == Some(good_url.as_str())
    });

    for (path, expected_err) in [
        ("/html", "HTML"),
        ("/huge", "exceeds limit"),
        ("/unsafe", "raw HTML"),
        ("/xorigin", "cross-origin"),
        ("/downgrade", "not https"),
    ] {
        let bad_url = format!("add://localhost:{}{path}", site.port);
        host.navigate(&bad_url).unwrap();
        step_until(&mut host, |h| h.active_tab().pending.is_none());
        let fail = host
            .active_tab()
            .failure
            .as_ref()
            .expect("expected failure");
        assert!(
            fail.message.contains(expected_err),
            "path {path} expected {expected_err:?}, got {:?}",
            fail.message
        );
        assert_eq!(
            host.active_tab().committed_address(),
            Some(good_url.as_str()),
            "committed page must remain on baseline after {path}"
        );
    }

    // Rogue CA must fail TLS verification.
    let rogue_url = format!("add://localhost:{}/good", rogue_site.port);
    host.navigate(&rogue_url).unwrap();
    step_until(&mut host, |h| h.active_tab().pending.is_none());
    assert!(host.active_tab().failure.is_some(), "rogue CA must fail");
    assert_eq!(host.active_tab().committed_address(), Some(good_url.as_str()));

    // Wrong-host SAN must fail hostname verification even if CA were trusted.
    let mut both_ca = ca_pem;
    both_ca.extend_from_slice(&wrong_ca_pem);
    let mut host2 = AutoscapeHost::with_roots(fixture_root(), dir.path().to_path_buf())
        .with_autoweb_options(nav_options(both_ca, 1024));
    let wrong_url = format!("add://localhost:{}/good", wrong_host_site.port);
    host2.navigate(&wrong_url).unwrap();
    step_until(&mut host2, |h| h.active_tab().pending.is_none());
    assert!(host2.active_tab().failure.is_some(), "wrong SAN must fail");

    eprintln!(
        "p006_v02a_add_negative_controls elapsed: {:.3}s",
        started.elapsed().as_secs_f64()
    );
}

#[test]
fn p006_v02b_add_slow_cancel_close_and_preempt() {
    let started = Instant::now();
    let (site, ca_pem, _) = tls_site::spawn(&["localhost"]);
    site.set("/fast", Endpoint::ok("text/vnd.autodown", "# Fast\n\nOk.\n", &[]));
    site.set(
        "/slow",
        Endpoint {
            status: 200,
            headers: vec![("Content-Type".to_string(), "text/vnd.autodown".to_string())],
            body: "# Slow\n\nTrickle body.\n".repeat(120).into_bytes(),
            trickle: Some((20, 60)),
        },
    );

    let dir = scratch("v02b");
    let mut host = AutoscapeHost::with_roots(fixture_root(), dir.path().to_path_buf())
        .with_autoweb_options(nav_options(ca_pem, 64 * 1024));

    let fast_url = format!("add://localhost:{}/fast", site.port);
    let slow_url = format!("add://localhost:{}/slow", site.port);

    host.navigate(&fast_url).unwrap();
    step_until(&mut host, |h| h.active_tab().pending.is_none());
    assert_eq!(host.active_tab().committed_address(), Some(fast_url.as_str()));

    // 1. Stop mid-flight.
    host.navigate(&slow_url).unwrap();
    let wait_seen = Instant::now();
    while site.seen_count("/slow") < 1 && wait_seen.elapsed() < Duration::from_secs(2) {
        host.step();
        std::thread::sleep(Duration::from_millis(5));
    }
    host.stop().unwrap();
    step_until(&mut host, |h| h.web_in_flight() == 0);
    assert_eq!(host.active_tab().committed_address(), Some(fast_url.as_str()));

    // 2. Preempt on same tab.
    host.navigate(&slow_url).unwrap();
    host.step();
    host.navigate("Gallery").unwrap();
    step_until(&mut host, |h| {
        h.active_tab().pending.is_none() && h.web_in_flight() == 0
    });
    assert_eq!(
        host.active_tab().committed_address(),
        Some("app://auto.gallery/")
    );

    // 3. Close tab while slow add:// is in flight.
    host.new_tab();
    host.navigate(&slow_url).unwrap();
    host.step();
    host.close_tab(1).unwrap();
    step_until(&mut host, |h| h.web_in_flight() == 0);
    assert_eq!(host.tabs().len(), 1);
    assert_eq!(
        host.active_tab().committed_address(),
        Some("app://auto.gallery/")
    );

    eprintln!(
        "p006_v02b_add_slow_cancel_close_and_preempt elapsed: {:.3}s",
        started.elapsed().as_secs_f64()
    );
}

#[test]
fn p006_v03a_legacy_autoweb_and_bookmarks_roundtrip() {
    let started = Instant::now();
    let (site, ca_pem, _) = tls_site::spawn(&["localhost"]);
    let doc_body = "# Legacy Doc\n\nFrom PLAN-1119.\n";
    let doc_sha = sha256_hex(doc_body.as_bytes());
    let desc = format!(
        r#"{{"protocolVersion":1,"appId":"auto.demo.legacy","release":"1.0.0","title":"Legacy Doc","entry":{{"kind":"autodown","href":"./doc.ad","sha256":"{doc_sha}"}},"assets":[],"services":[]}}"#
    );
    site.set(
        "/legacy.html",
        Endpoint::ok("application/vnd.autoweb.deployment+json", &desc, &[]),
    );
    site.set("/doc.ad", Endpoint::ok("text/vnd.autodown", doc_body, &[]));
    site.set(
        "/add-doc",
        Endpoint::ok("text/vnd.autodown", "# Add Doc\n\nDirect.\n", &[]),
    );

    let dir = scratch("v03a");
    let config_dir = dir.path().to_path_buf();

    // Seed legacy bookmarks.json: one https:// missing `route`, one missing `open_as`.
    let legacy_https = format!("https://localhost:{}/legacy.html", site.port);
    let legacy_json = serde_json::json!([
        { "title": "Legacy HTTPS", "address": legacy_https },
        { "title": "Legacy Autoweb", "address": format!("autoweb://localhost:{}/legacy.html", site.port), "open_as": "tab" }
    ]);
    std::fs::write(
        config_dir.join("bookmarks.json"),
        serde_json::to_string_pretty(&legacy_json).unwrap(),
    )
    .unwrap();

    let mut host = AutoscapeHost::with_roots(fixture_root(), config_dir.clone())
        .with_autoweb_options(nav_options(ca_pem.clone(), 64 * 1024))
        .with_webview_probe(WebViewProbeOptions {
            enabled: true,
            desktop_mode: false,
            probe_mode: false,
            profile_dir: config_dir.join("wv-profile"),
            runtime_dir: None,
            spki_pin: None,
            ..Default::default()
        });

    assert_eq!(host.bookmarks().len(), 2);
    assert_eq!(host.bookmarks()[0].open_as, "tab");
    assert_eq!(host.bookmarks()[0].route, None);

    // Opening legacy https:// bookmark (even with `.html` suffix and webview enabled) must keep
    // PLAN-1119 AutoWeb readonly routing, NOT silently become a WebView site.
    host.open_favorite(0).unwrap();
    step_until(&mut host, |h| h.active_tab().pending.is_none());
    let committed_web = host
        .active_tab()
        .committed
        .as_ref()
        .and_then(|p| p.web.as_ref())
        .expect("legacy https bookmark must commit WebDocPage");
    assert_eq!(committed_web.title, "Legacy Doc");

    // Legacy `autoweb://` address continues to resolve as WebDoc even with webview enabled.
    let aw_url = format!("autoweb://localhost:{}/legacy.html", site.port);
    host.navigate(&aw_url).unwrap();
    step_until(&mut host, |h| h.active_tab().pending.is_none());
    assert_eq!(host.active_tab().committed_address(), Some(aw_url.as_str()));

    // Save an `add://` bookmark and verify round-trip across restart.
    let add_url = format!("add://localhost:{}/add-doc", site.port);
    host.navigate(&add_url).unwrap();
    step_until(&mut host, |h| h.active_tab().pending.is_none());
    host.add_favorite().unwrap();

    // Also verify WebView bookmark route serializes and reloads cleanly.
    let mut bms = host.bookmarks().to_vec();
    bms.push(auto_scape::browser_shell::Bookmark {
        title: "Normal Web".into(),
        address: "https://localhost/normal.html".into(),
        open_as: "tab".into(),
        route: Some(BookmarkRoute::WebView),
    });
    host.store().save(&bms).unwrap();

    let reloaded = AutoscapeHost::with_roots(fixture_root(), config_dir);
    assert!(reloaded.errors.is_empty(), "errors: {:?}", reloaded.errors);
    assert_eq!(reloaded.bookmarks().len(), 4);
    assert_eq!(reloaded.bookmarks()[2].route, Some(BookmarkRoute::AddDoc));
    assert_eq!(reloaded.bookmarks()[3].route, Some(BookmarkRoute::WebView));

    eprintln!(
        "p006_v03a_legacy_autoweb_and_bookmarks_roundtrip elapsed: {:.3}s",
        started.elapsed().as_secs_f64()
    );
}

#[test]
fn p006_v03b_https_negotiation_and_webview_autodown_handoff() {
    let _win_guard = common::real_window_lock();
    let started = Instant::now();
    let (site, ca_pem, spki_pin) = tls_site::spawn(&["localhost", "127.0.0.1"]);
    let html_neg = "<!doctype html><html><head><title>HTML Negotiated</title></head><body><h1>HTML</h1></body></html>";
    let ad_neg = "# AutoDown Negotiated\n\nServed via `Accept: text/vnd.autodown`.\n";
    site.set_negotiate("/negotiate", html_neg, ad_neg);

    let handoff_doc = "# HTTPS AutoDown Handoff\n\nSingle-response handoff from WebView2 `GetContent`.\n";
    site.set(
        "/autodown-redir",
        Endpoint {
            status: 302,
            headers: vec![("Location".to_string(), "/autodown-doc".to_string())],
            body: Vec::new(),
            trickle: None,
        },
    );
    site.set(
        "/autodown-doc",
        Endpoint::ok(
            "text/vnd.autodown; charset=utf-8",
            handoff_doc,
            &[("Vary", "Accept".to_string())],
        ),
    );

    let temp = scratch("v03b");
    let tmp = temp.path();
    let ca_path = tmp.join("ca.pem");
    std::fs::write(&ca_path, &ca_pem).unwrap();
    let ev_path = tmp.join("evidence.json");
    let profile_dir = tmp.join("wv-profile");

    let https_neg = format!("https://localhost:{}/negotiate", site.port);
    let add_neg = format!("add://localhost:{}/negotiate", site.port);
    let https_redir = format!("https://localhost:{}/autodown-redir", site.port);
    let script = format!(
        "1:open:{https_neg},\
         2:wvwait:/negotiate,\
         3:open:{add_neg},\
         4:wvwait:AutoDown Negotiated,\
         5:open:{https_redir},\
         6:wvwait:HTTPS AutoDown Handoff"
    );

    let exe = PathBuf::from(env!("CARGO_BIN_EXE_auto-scape"));
    let out = std::process::Command::new(&exe)
        .arg("--webview-probe")
        .arg("--webview-profile")
        .arg(&profile_dir)
        .arg("--webview-spki-pin")
        .arg(&spki_pin)
        .arg("--autoweb-root-ca")
        .arg(&ca_path)
        .arg("--config-home")
        .arg(tmp.join("config"))
        .arg("--evidence")
        .arg(&ev_path)
        .arg("--script")
        .arg(&script)
        .arg("--hold-ms")
        .arg("9000")
        .arg("--min-frames")
        .arg("8")
        .arg("--exit-on-script")
        .current_dir(tmp)
        .output()
        .expect("run auto-scape");

    let ev_body = std::fs::read_to_string(&ev_path).unwrap_or_default();
    assert!(
        out.status.success(),
        "auto-scape failed {:?}\nstdout: {}\nstderr: {}\nev: {}",
        out.status.code(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
        ev_body
    );
    let json: serde_json::Value = serde_json::from_str(&ev_body).unwrap();
    assert_eq!(json["script_completed"], true);

    let before = &json["before_window_close"];
    assert!(before["errors"].as_array().unwrap().is_empty());
    assert!(before["session_host"]["live"].as_array().unwrap().is_empty());

    let expected_final = format!("https://localhost:{}/autodown-doc", site.port);
    assert_eq!(
        before["tabs"][0]["committed_address"].as_str(),
        Some(expected_final.as_str())
    );
    assert_eq!(
        before["tabs"][0]["committed_web"]["sha256"].as_str(),
        Some(sha256_hex(handoff_doc.as_bytes()).as_str())
    );

    let probe = &before["webview_probe"];
    let handoffs = probe["handoff_events"].as_array().unwrap();
    assert_eq!(handoffs.len(), 1, "expected 1 handoff event: {handoffs:?}");
    assert_eq!(handoffs[0]["admitted"], true);
    assert_eq!(handoffs[0]["single_response_consumed"], true);
    assert_eq!(handoffs[0]["status_code"], 200);
    assert_eq!(handoffs[0]["vary"], "Accept");
    assert_eq!(
        handoffs[0]["cookie_ownership"],
        "webview2_profile_isolated_from_add_client"
    );

    // Single-response verification: /autodown-doc was fetched ONLY ONCE by the server!
    let doc_hits = site
        .log()
        .into_iter()
        .filter(|r| r.path == "/autodown-doc")
        .count();
    assert_eq!(
        doc_hits, 1,
        "HTTPS -> AutoDown handoff must consume the same single response without re-fetching"
    );

    eprintln!(
        "p006_v03b_https_negotiation_and_webview_autodown_handoff elapsed: {:.3}s",
        started.elapsed().as_secs_f64()
    );
}
