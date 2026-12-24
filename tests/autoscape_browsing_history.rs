
//! PLAN-014 Windows 浏览历史集成测试（V-01 至 V-05）。
//!
//! 全部在隔离配置目录、隔离 WebView2 profile 与本地回环 HTTP 测试站上运行；
//! 零外部网络依赖，零测试内构建（运行前先构建 `auto-scape.exe`）。
//!
//! T-01 先落地可复跑 fixture（回环站路由、宿主步进、真窗脚本助手）；
//! V-01–V-05 用例随 T-02–T-04 逐个补齐。

#![cfg(windows)]


mod common;
use auto_scape::browser_shell::{resolve_fixture_root, AutoscapeHost, HistoryRoute};
use auto_scape::history_store::{HistoryLoad, HistoryStore, HISTORY_SCHEMA_VERSION};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn scratch(tag: &str) -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix(&format!("p014-{tag}-"))
        .tempdir()
        .expect("scratch dir")
}

fn fixture_root() -> PathBuf {
    resolve_fixture_root().expect("ASE_M0_TEXT_ROOT or sibling auto-lang fixtures")
}

struct LoopbackHttp {
    port: u16,
    requests: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
}

impl Drop for LoopbackHttp {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl LoopbackHttp {
    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{}", self.port, path)
    }
}

fn http_response(content_type: &str, body: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

/// 回环测试站：/page1（含指向 /page2 的真实链接与 iframe）、/page2、
/// /redir（302 → /final）、/final、/doc.at（AutoDown）、/slow（慢页）。
fn spawn_http() -> LoopbackHttp {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    listener.set_nonblocking(true).unwrap();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let stop = Arc::new(AtomicBool::new(false));
    let req_c = Arc::clone(&requests);
    let stop_c = Arc::clone(&stop);

    std::thread::spawn(move || {
        while !stop_c.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let req_c = Arc::clone(&req_c);
                    std::thread::spawn(move || {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                        let mut buf = [0u8; 2048];
                        let n = stream.read(&mut buf).unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        let req = String::from_utf8_lossy(&buf[..n]);
                        let path = req
                            .lines()
                            .next()
                            .and_then(|l| l.split(' ').nth(1))
                            .unwrap_or("/")
                            .to_string();
                        if !path.ends_with("/favicon.ico") {
                            req_c.lock().unwrap().push(path.clone());
                        }
                        let (delay_ms, resp) = match path.as_str() {
                            "/page1" => {
                                let body = "<!doctype html><html><head><meta charset=\"utf-8\"><title>History Page 1</title></head><body><h1>History Page 1</h1><a id=\"lnk\" href=\"/page2\">go page2</a><iframe src=\"/frame\"></iframe></body></html>";
                                (None, http_response("text/html; charset=utf-8", body))
                            }
                            "/page2" => {
                                let body = "<!doctype html><html><head><meta charset=\"utf-8\"><title>History Page 2</title></head><body><h1>History Page 2</h1></body></html>";
                                (None, http_response("text/html; charset=utf-8", body))
                            }
                            "/frame" => {
                                let body = "<!doctype html><html><head><title>Frame</title></head><body>frame</body></html>";
                                (None, http_response("text/html; charset=utf-8", body))
                            }
                            "/redir" => (
                                None,
                                b"HTTP/1.1 302 Found\r\nLocation: /final\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
                            ),
                            "/final" => {
                                let body = "<!doctype html><html><head><meta charset=\"utf-8\"><title>History Final</title></head><body><h1>History Final</h1></body></html>";
                                (None, http_response("text/html; charset=utf-8", body))
                            }
                            "/doc.at" => {
                                let body = "doc \"History Doc\" {\n    h1 \"AutoDown Doc\"\n    p \"read only\"\n}\n";
                                (None, http_response("text/autodown; charset=utf-8", body))
                            }
                            "/slow" => {
                                let body = "<!doctype html><html><head><title>Slow</title></head><body>Slow</body></html>";
                                (Some(15000u64), http_response("text/html; charset=utf-8", body))
                            }
                            _ => (
                                None,
                                b"HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\nConnection: close\r\n\r\nNot Found".to_vec(),
                            ),
                        };
                        if let Some(ms) = delay_ms {
                            std::thread::sleep(Duration::from_millis(ms));
                        }
                        let _ = stream.write_all(&resp);
                        let _ = stream.flush();
                    });
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
    });

    LoopbackHttp {
        port,
        requests,
        stop,
    }
}

fn step_until(host: &mut AutoscapeHost, max_ticks: usize, pred: impl Fn(&AutoscapeHost) -> bool) {
    for _ in 0..max_ticks {
        if pred(host) {
            return;
        }
        host.step();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        pred(host),
        "timed out waiting for host condition; errors: {:?}; failure: {:?}",
        host.errors,
        host.active_tab().failure
    );
}

#[allow(dead_code)]
fn run_autoscape_script(
    config_home: &std::path::Path,
    work_dir: &std::path::Path,
    evidence_path: &std::path::Path,
    script: &str,
    probe: bool,
    hold_ms: u64,
) -> serde_json::Value {
    let _win_guard = common::real_window_lock();
    let exe = PathBuf::from(env!("CARGO_BIN_EXE_auto-scape"));
    let mut cmd = Command::new(&exe);
    cmd.arg("--config-home")
        .arg(config_home)
        .arg("--fixture-root")
        .arg(fixture_root())
        .arg("--evidence")
        .arg(evidence_path)
        .arg("--hold-ms")
        .arg(hold_ms.to_string())
        .arg("--min-frames")
        .arg("2")
        .arg("--exit-on-script")
        .arg("--script")
        .arg(script);
    if probe {
        cmd.arg("--webview-probe")
            .arg("--webview-profile")
            .arg(config_home.join("wv-profile"));
    }
    let output = cmd
        .current_dir(work_dir)
        .output()
        .expect("run auto-scape");
    if !output.status.success() {
        let ev_text = std::fs::read_to_string(evidence_path).unwrap_or_default();
        panic!(
            "auto-scape failed ({:?}): stdout={} stderr={} evidence={}",
            output.status.code(),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
            ev_text
        );
    }
    let raw = std::fs::read_to_string(evidence_path).expect("read evidence");
    serde_json::from_str(&raw).expect("parse evidence")
}

fn raw_get(port: u16, path: &str) -> (u16, String) {
    use std::net::TcpStream;
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect loopback");
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let request =
        format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).unwrap();
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).unwrap();
    let text = String::from_utf8_lossy(&buf).into_owned();
    let status = text
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    (status, text)
}

/// T-01 fixture 自检：回环站各路由可达，重定向只暴露最终 Location，
/// 请求记录可用（后续 V-01/V-02 依赖该观察面）。
#[test]
fn p014_fixture_loopback_routes() {
    let started = std::time::Instant::now();
    let site = spawn_http();
    let (status, body) = raw_get(site.port, "/page1");
    let seen_dbg = site.requests.lock().unwrap().clone();
    assert_eq!(status, 200, "body: {body:?} seen: {seen_dbg:?}");
    assert!(body.contains("History Page 1"));
    assert!(body.contains("href=\"/page2\""));

    let (status, body) = raw_get(site.port, "/redir");
    assert_eq!(status, 302);
    assert!(body.contains("Location: /final"));

    let (status, body) = raw_get(site.port, "/final");
    assert_eq!(status, 200);
    assert!(body.contains("History Final"));

    let (status, body) = raw_get(site.port, "/doc.at");
    assert_eq!(status, 200);
    assert!(body.contains("text/autodown"));

    let seen = site.requests.lock().unwrap().clone();
    assert!(seen.iter().any(|p| p == "/page1"));
    assert!(seen.iter().any(|p| p == "/redir"));
    assert!(seen.iter().any(|p| p == "/final"));
    assert!(started.elapsed() < Duration::from_secs(30), "browsing-history case exceeded 30s budget: {:?}", started.elapsed());
}

// ---------------------------------------------------------------------------
// V-03：重启读回、配置隔离、双实例与坏文件/写失败收口（AC-02 · T-02）
// ---------------------------------------------------------------------------

/// 同一隔离配置正常退出后重开读回最近记录；独立配置看不到该记录；
/// 记录文件与 013 快照、收藏分离。
#[test]
fn p014_v03_restart_readback_and_config_isolation() {
    let started = std::time::Instant::now();
    let tmp = scratch("v03-restart");
    let cfg_a = tmp.path().join("cfg-a");
    let cfg_b = tmp.path().join("cfg-b");

    {
        let mut host = AutoscapeHost::with_roots(fixture_root(), cfg_a.clone());
        assert_eq!(host.history_load_state(), "missing");
        host.record_visit(HistoryRoute::App, "app", "Counter", "app://auto.counter/");
        host.record_visit(
            HistoryRoute::WebView,
            "webview",
            "History Final",
            "http://127.0.0.1:9/final",
        );
        host.close_all().expect("close_all flush");
        assert_eq!(host.history_writes_count(), 1);
    }

    // 重开读回：同一配置根恢复两条记录；查询接口按 (visited_ms, id) 倒序。
    {
        let host = AutoscapeHost::with_roots(fixture_root(), cfg_a.clone());
        assert_eq!(host.history_load_state(), "loaded");
        let records = host.history_records();
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].title, "Counter");
        assert_eq!(records[1].title, "History Final");
        assert!(records[0].id < records[1].id);
        assert_eq!(records[1].route, HistoryRoute::WebView);
        assert_eq!(records[1].display, "webview");
        let (page, has_more) = host.history_page("", None, 100);
        assert!(!has_more);
        assert_eq!(page.len(), 2);
        assert_eq!(page[0].title, "History Final");
        assert_eq!(page[1].title, "Counter");
    }

    // 独立配置根看不到 cfg-a 的记录。
    {
        let host = AutoscapeHost::with_roots(fixture_root(), cfg_b.clone());
        assert_eq!(host.history_load_state(), "missing");
        assert!(host.history_records().is_empty());
    }

    // 文件分离：history.json 独立存在；收藏与 013 快照未被历史写入触碰。
    let store = HistoryStore::new(cfg_a.clone());
    assert!(store.path().exists());
    assert!(!cfg_a.join("bookmarks.json").exists());
    match store.load() {
        HistoryLoad::Loaded(data) => {
            assert_eq!(data.version, HISTORY_SCHEMA_VERSION);
            assert_eq!(data.entries.len(), 2);
            assert_eq!(data.next_id, 3);
        }
        other => panic!("expected loaded history, got {other:?}"),
    }
    assert!(started.elapsed() < Duration::from_secs(30), "browsing-history case exceeded 30s budget: {:?}", started.elapsed());
}

/// 双实例：第二实例（未持有 SessionLock）历史只读，不得覆盖主实例；
/// 写失败保留盘上最后一份有效历史并具名诊断。
#[test]
fn p014_v03_dual_instance_and_write_failure() {
    let started = std::time::Instant::now();
    let tmp = scratch("v03-dual");
    let cfg = tmp.path().join("cfg");

    let mut h1 = AutoscapeHost::with_roots(fixture_root(), cfg.clone());
    assert!(h1.is_session_writer());
    h1.record_visit(HistoryRoute::App, "app", "Primary", "app://auto.counter/");
    // 节流合并：dirty 满 2s 后 step 触发落盘（不阻塞交互的合并窗口）。
    std::thread::sleep(Duration::from_millis(2100));
    h1.step();
    assert_eq!(h1.history_writes_count(), 1, "throttled flush lands");

    // 第二实例：锁冲突降级只读；内存可记录但不写文件。
    let mut h2 = AutoscapeHost::with_roots(fixture_root(), cfg.clone());
    assert!(!h2.is_session_writer());
    assert_eq!(h2.history_load_state(), "loaded_secondary_read_only");
    assert_eq!(h2.history_records().len(), 1);
    h2.record_visit(HistoryRoute::App, "app", "Secondary", "app://auto.clock/");
    h2.close_all().expect("secondary close_all");
    assert_eq!(h2.history_writes_count(), 0, "secondary never writes");

    // 盘上仍只有主实例的一条记录。
    match HistoryStore::new(cfg.clone()).load() {
        HistoryLoad::Loaded(data) => {
            assert_eq!(data.entries.len(), 1);
            assert_eq!(data.entries[0].title, "Primary");
        }
        other => panic!("expected primary-only history, got {other:?}"),
    }
    h1.close_all().expect("primary close_all");
    drop(h1);
    drop(h2);

    // 写失败：保留盘上最后有效内容，错误具名，dirty 保留可重试。
    let mut h3 = AutoscapeHost::with_roots(fixture_root(), cfg.clone());
    assert!(h3.is_session_writer());
    h3.record_visit(HistoryRoute::App, "app", "Unsaved", "app://auto.todo/");
    h3.set_history_save_error_override(Some("simulated disk full".to_string()));
    h3.close_all().expect("close_all with failing save");
    let err = h3.history_last_save_error().expect("named save error");
    assert!(err.contains("simulated disk full"), "got: {err}");
    match HistoryStore::new(cfg.clone()).load() {
        HistoryLoad::Loaded(data) => {
            assert_eq!(data.entries.len(), 1, "disk keeps last valid write");
        }
        other => panic!("expected last valid history, got {other:?}"),
    }
    drop(h3);

    // 故障清除后重试成功。
    let mut h4 = AutoscapeHost::with_roots(fixture_root(), cfg.clone());
    h4.record_visit(HistoryRoute::App, "app", "Recovered", "app://auto.clock/");
    h4.close_all().expect("close_all retry");
    match HistoryStore::new(cfg.clone()).load() {
        HistoryLoad::Loaded(data) => {
            assert_eq!(data.entries.len(), 2);
            assert_eq!(data.entries[1].title, "Recovered");
        }
        other => panic!("expected repaired history, got {other:?}"),
    }
    assert!(started.elapsed() < Duration::from_secs(30), "browsing-history case exceeded 30s budget: {:?}", started.elapsed());
}

/// 坏历史文件：具名诊断、内存空表可用、有效数据不被损坏；
/// 下次成功保存修复文件。
#[test]
fn p014_v03_corrupt_file_diagnosed_and_repaired() {
    let started = std::time::Instant::now();
    let tmp = scratch("v03-corrupt");
    let cfg = tmp.path().join("cfg");

    {
        let mut host = AutoscapeHost::with_roots(fixture_root(), cfg.clone());
        host.record_visit(HistoryRoute::App, "app", "Good", "app://auto.counter/");
        host.close_all().expect("seed valid history");
    }
    // 破坏文件（截断为非法 JSON）。
    let path = HistoryStore::new(cfg.clone()).path();
    std::fs::write(&path, b"{\"version\": 1, \"next_id\":").unwrap();

    {
        let mut host = AutoscapeHost::with_roots(fixture_root(), cfg.clone());
        assert_eq!(host.history_load_state(), "corrupt");
        assert!(host.history_records().is_empty());
        assert!(
            host.errors.iter().any(|e| e.contains("history:")),
            "named diagnostic: {:?}",
            host.errors
        );
        // 载入坏文件本身不覆写盘上内容。
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(raw.starts_with("{\"version\": 1,"));
        // 可继续浏览并记录；下次成功保存修复文件。
        host.record_visit(HistoryRoute::App, "app", "AfterCorrupt", "app://auto.clock/");
        host.close_all().expect("repair save");
    }
    match HistoryStore::new(cfg.clone()).load() {
        HistoryLoad::Loaded(data) => {
            assert_eq!(data.entries.len(), 1);
            assert_eq!(data.entries[0].title, "AfterCorrupt");
        }
        other => panic!("expected repaired history, got {other:?}"),
    }

    // 不支持版本：具名诊断且不损坏文件。
    std::fs::write(&path, b"{\"version\": 99, \"next_id\": 1, \"entries\": []}").unwrap();
    {
        let host = AutoscapeHost::with_roots(fixture_root(), cfg.clone());
        assert_eq!(host.history_load_state(), "unsupported_version_99");
        assert!(host.errors.iter().any(|e| e.contains("unsupported version")));
    }
    let raw = std::fs::read_to_string(&path).unwrap();
    assert!(raw.contains("\"version\": 99"), "unsupported file untouched");
    assert!(started.elapsed() < Duration::from_secs(30), "browsing-history case exceeded 30s budget: {:?}", started.elapsed());
}

// ---------------------------------------------------------------------------
// V-01/V-02 共用：受控回环 TLS 站（AutoDown 文档与重定向）与导航选项
// ---------------------------------------------------------------------------

use ase_m0::autoweb::{sha256_hex, NavLimits};
use auto_scape::webview_probe::{WebViewOutcome, WebViewProbeOptions};
use auto_ui_runtime::ui::autoweb_nav::AutowebNavOptions;
use sha2::{Digest, Sha256};
use std::collections::HashMap;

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
    }

    impl Endpoint {
        pub fn ok(content_type: &str, body: &str) -> Self {
            Self {
                status: 200,
                headers: vec![("Content-Type".to_string(), content_type.to_string())],
                body: body.as_bytes().to_vec(),
            }
        }

        pub fn redirect(location: &str) -> Self {
            Self {
                status: 302,
                headers: vec![("Location".to_string(), location.to_string())],
                body: Vec::new(),
            }
        }
    }

    pub struct TestSite {
        pub port: u16,
        pub routes: Arc<Mutex<HashMap<String, Endpoint>>>,
    }

    fn mint_certificate(names: &[&str]) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let mut ca_params = rcgen::CertificateParams::new(Vec::new()).unwrap();
        ca_params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        ca_params
            .distinguished_name
            .push(rcgen::DnType::CommonName, "AutoScape PLAN-014 Test CA");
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
        let _spki_hash: [u8; 32] = Sha256::digest(server_key.public_key_der()).into();
        let server_cert = server_params
            .signed_by(&server_key, &ca_cert, &ca_key)
            .unwrap();
        (
            server_cert.der().to_vec(),
            server_key.serialize_der().to_vec(),
            ca_cert.pem().as_bytes().to_vec(),
        )
    }

    pub fn spawn(names: &[&str]) -> (TestSite, Vec<u8>) {
        let (cert_der, key_der, ca_pem) = mint_certificate(names);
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
        let routes = Arc::new(Mutex::new(HashMap::new()));

        let config = Arc::new(config);
        let routes_c = Arc::clone(&routes);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { break };
                let config = Arc::clone(&config);
                let routes = Arc::clone(&routes_c);
                std::thread::spawn(move || serve_conn(stream, config, routes));
            }
        });

        (TestSite { port, routes }, ca_pem)
    }

    fn serve_conn(
        stream: std::net::TcpStream,
        config: Arc<rustls::ServerConfig>,
        routes: Arc<Mutex<HashMap<String, Endpoint>>>,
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
        let Some(endpoint) = routes.lock().unwrap().get(&route_path).cloned() else {
            let _ = tls.write_all(
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
            return;
        };
        let reason = match endpoint.status {
            200 => "OK",
            302 => "Found",
            _ => "Status",
        };
        let mut response = format!("HTTP/1.1 {} {}\r\n", endpoint.status, reason);
        for (k, v) in &endpoint.headers {
            response.push_str(&format!("{k}: {v}\r\n"));
        }
        response.push_str(&format!("Content-Length: {}\r\n", endpoint.body.len()));
        response.push_str("Connection: close\r\n\r\n");
        let _ = tls.write_all(response.as_bytes());
        let _ = tls.write_all(&endpoint.body);
    }

    impl TestSite {
        pub fn set(&self, path: &str, endpoint: Endpoint) {
            self.routes.lock().unwrap().insert(path.to_string(), endpoint);
        }
    }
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

// ---------------------------------------------------------------------------
// V-01：本地应用 / Gallery / add:// / AutoWeb HTTPS 文档的真实访问提交（AC-01）
// ---------------------------------------------------------------------------

/// 本地应用与 Gallery 入口按成功提交计入全局历史；about:blank、刷新、
/// 后退/前进与失败导航不生成记录。
#[test]
fn p014_v01_local_app_gallery_blank_and_failures() {
    let started = std::time::Instant::now();
    let tmp = scratch("v01-local");
    let mut host = AutoscapeHost::with_roots(fixture_root(), tmp.path().join("cfg"));

    host.navigate("app://auto.demo.counter/").unwrap();
    step_until(&mut host, 600, |h| {
        h.active_tab().pending.is_none()
            && h.active_tab().committed_address() == Some("app://auto.demo.counter/")
    });
    assert_eq!(host.history_records().len(), 1);
    let rec = &host.history_records()[0];
    assert_eq!(rec.route, HistoryRoute::App);
    assert_eq!(rec.display, "app");
    assert_eq!(rec.address, "app://auto.demo.counter/");
    assert!(!rec.title.is_empty());

    host.navigate("app://auto.gallery/").unwrap();
    step_until(&mut host, 600, |h| {
        h.active_tab().pending.is_none()
            && h.active_tab().committed_address() == Some("app://auto.gallery/")
    });
    assert_eq!(host.history_records().len(), 2);
    assert_eq!(host.history_records()[1].display, "gallery");

    // 新建页签 about:blank 不生成记录。
    host.new_tab();
    for _ in 0..5 {
        host.step();
    }
    assert_eq!(host.history_records().len(), 2, "about:blank not recorded");

    // 刷新 / 后退 / 前进不生成新记录。
    host.select_tab(0).unwrap();
    host.refresh().unwrap();
    step_until(&mut host, 600, |h| h.active_tab().pending.is_none());
    host.back().unwrap();
    step_until(&mut host, 600, |h| h.active_tab().pending.is_none());
    host.forward().unwrap();
    step_until(&mut host, 600, |h| h.active_tab().pending.is_none());
    assert_eq!(host.history_records().len(), 2, "refresh/back/forward not recorded");

    // 失败导航不生成记录。
    let refused = host.navigate("app://nonexistent.app/");
    assert!(refused.is_err(), "unknown app must be refused");
    for _ in 0..5 {
        host.step();
    }
    assert_eq!(host.history_records().len(), 2, "failed nav not recorded");
    assert!(started.elapsed() < Duration::from_secs(30), "browsing-history case exceeded 30s budget: {:?}", started.elapsed());
}

/// `add://` 直读与 AutoWeb HTTPS 只读文档（含服务端重定向）按最终提交
/// 计入全局历史，路由与展示类型可辨。
#[test]
fn p014_v01_add_and_autoweb_doc_recorded() {
    let started = std::time::Instant::now();
    let (site, ca_pem) = tls_site::spawn(&["localhost"]);
    site.set(
        "/doc",
        tls_site::Endpoint::ok("text/vnd.autodown; charset=utf-8", "# History Doc\n\nread only\n"),
    );
    site.set("/redir", tls_site::Endpoint::redirect("/doc"));

    let tmp = scratch("v01-add");
    let mut host = AutoscapeHost::with_roots(fixture_root(), tmp.path().join("cfg"))
        .with_autoweb_options(nav_options(ca_pem, 64 * 1024));

    let add_url = format!("add://localhost:{}/doc", site.port);
    host.navigate(&add_url).unwrap();
    step_until(&mut host, 600, |h| {
        h.active_tab().pending.is_none()
            && h.active_tab().committed_address() == Some(add_url.as_str())
    });
    assert_eq!(host.history_records().len(), 1);
    let rec = &host.history_records()[0];
    assert_eq!(rec.route, HistoryRoute::AddDoc);
    assert_eq!(rec.display, "adddoc");
    assert_eq!(rec.address, add_url);

    // add:// 服务端重定向：同次导航只记一条。
    let redir_url = format!("add://localhost:{}/redir", site.port);
    host.navigate(&redir_url).unwrap();
    step_until(&mut host, 600, |h| {
        h.active_tab().pending.is_none()
            && h.active_tab().committed_address() == Some(redir_url.as_str())
    });
    assert_eq!(host.history_records().len(), 2, "redirect records once");
    assert_eq!(host.history_records()[1].address, redir_url);

    // AutoWeb HTTPS 只读文档（非 WebView 路径）：部署描述 + 文档两跳。
    let doc_body = "# History Doc\n\nread only\n";
    let descriptor = format!(
        r#"{{"protocolVersion":1,"appId":"auto.demo.guide","release":"1.0.0","title":"History Doc","entry":{{"kind":"autodown","href":"./guide.ad","sha256":"{}"}},"assets":[],"services":[]}}"#,
        sha256_hex(doc_body.as_bytes())
    );
    site.set(
        "/guide/",
        tls_site::Endpoint::ok("application/vnd.autoweb.deployment+json", &descriptor),
    );
    site.set(
        "/guide/guide.ad",
        tls_site::Endpoint::ok("text/vnd.autodown; charset=utf-8", doc_body),
    );
    let https_url = format!("https://localhost:{}/guide/", site.port);
    host.navigate(&https_url).unwrap();
    step_until(&mut host, 600, |h| {
        h.active_tab().pending.is_none()
            && h.active_tab().committed_address() == Some(https_url.as_str())
    });
    assert_eq!(host.history_records().len(), 3);
    let rec = &host.history_records()[2];
    assert_eq!(rec.route, HistoryRoute::AutowebLegacy);
    assert_eq!(rec.display, "webdoc");
    assert_eq!(rec.address, https_url);
    assert!(started.elapsed() < Duration::from_secs(30), "browsing-history case exceeded 30s budget: {:?}", started.elapsed());
}

// ---------------------------------------------------------------------------
// V-02：WebView2 事件门控与导航负控（AC-01 · CPU 注入同一边界）
// ---------------------------------------------------------------------------

fn wv_options(tmp: &tempfile::TempDir) -> WebViewProbeOptions {
    WebViewProbeOptions {
        enabled: true,
        profile_dir: tmp.path().join("wv-profile"),
        ..Default::default()
    }
}

/// WebView2 提交事件：新顶层导航与页内新文档导航入库；同文档 StateUpdated、
/// 段内遍历（BackOrForward）、刷新（Reload/Refresh）、后退（Reopen）、
/// 迟到事件与失败导航均不生成记录；AutoDown 转交只记一条。
#[test]
fn p014_v02_webview_event_gating() {
    let started = std::time::Instant::now();
    let tmp = scratch("v02-gating");
    let mut host = AutoscapeHost::with_roots(fixture_root(), tmp.path().join("cfg"))
        .with_webview_probe(wv_options(&tmp));

    // 1. 宿主发起的新顶层导航（pending New）→ 记录。
    host.navigate("https://one.test/").unwrap();
    let tab_id = host.active_tab().id;
    let g1 = host.active_tab().nav_generation;
    host.apply_webview_outcome(WebViewOutcome::Committed {
        tab_id,
        generation: g1,
        url: "https://one.test/".to_string(),
        title: "One".to_string(),
        can_go_back: false,
        can_go_forward: false,
        nav_kind: auto_scape::webview_probe::NAV_KIND_NEW_DOCUMENT,
    });
    assert_eq!(host.history_records().len(), 1);
    assert_eq!(host.history_records()[0].display, "webview");
    assert_eq!(host.history_records()[0].route, HistoryRoute::WebView);

    // 2. 同文档 StateUpdated（地址/标题就地更新）→ 不生成记录。
    host.apply_webview_outcome(WebViewOutcome::StateUpdated {
        tab_id,
        url: Some("https://one.test/#frag".to_string()),
        title: Some("One v2".to_string()),
        can_go_back: None,
        can_go_forward: None,
    });
    assert_eq!(host.history_records().len(), 1, "StateUpdated not recorded");
    assert_eq!(host.history_records()[0].address, "https://one.test/");

    // 3. 页内链接点击（in-page 新文档导航）→ 记录最终地址一次。
    host.apply_webview_outcome(WebViewOutcome::Committed {
        tab_id,
        generation: g1,
        url: "https://one.test/two".to_string(),
        title: "Two".to_string(),
        can_go_back: true,
        can_go_forward: false,
        nav_kind: auto_scape::webview_probe::NAV_KIND_NEW_DOCUMENT,
    });
    assert_eq!(host.history_records().len(), 2);
    assert_eq!(host.history_records()[1].address, "https://one.test/two");

    // 4. WebView2 段内遍历（鼠标侧键等，无宿主 pending）→ 不生成记录。
    host.apply_webview_outcome(WebViewOutcome::Committed {
        tab_id,
        generation: g1,
        url: "https://one.test/".to_string(),
        title: "One".to_string(),
        can_go_back: false,
        can_go_forward: true,
        nav_kind: auto_scape::webview_probe::NAV_KIND_BACK_OR_FORWARD,
    });
    assert_eq!(host.history_records().len(), 2, "traversal not recorded");

    // 5. 页内刷新（Reload）→ 不生成记录。
    host.apply_webview_outcome(WebViewOutcome::Committed {
        tab_id,
        generation: g1,
        url: "https://one.test/".to_string(),
        title: "One".to_string(),
        can_go_back: false,
        can_go_forward: true,
        nav_kind: auto_scape::webview_probe::NAV_KIND_RELOAD,
    });
    assert_eq!(host.history_records().len(), 2, "reload not recorded");

    // 6. 宿主刷新（pending Refresh）→ 不生成记录。
    host.refresh().unwrap();
    let g_refresh = host.active_tab().nav_generation;
    host.apply_webview_outcome(WebViewOutcome::Committed {
        tab_id,
        generation: g_refresh,
        url: "https://one.test/".to_string(),
        title: "One".to_string(),
        can_go_back: false,
        can_go_forward: true,
        nav_kind: auto_scape::webview_probe::NAV_KIND_RELOAD,
    });
    assert_eq!(host.history_records().len(), 2, "host refresh not recorded");

    // 7. 宿主后退（pending Reopen + GoBack）→ 不生成记录。
    host.back().unwrap();
    let g_back = host.active_tab().nav_generation;
    host.apply_webview_outcome(WebViewOutcome::Committed {
        tab_id,
        generation: g_back,
        url: "https://one.test/two".to_string(),
        title: "Two".to_string(),
        can_go_back: true,
        can_go_forward: false,
        nav_kind: auto_scape::webview_probe::NAV_KIND_BACK_OR_FORWARD,
    });
    assert_eq!(host.history_records().len(), 2, "host back not recorded");

    // 8. 迟到提交（代次不匹配）→ 具名丢弃，不生成记录。
    host.apply_webview_outcome(WebViewOutcome::Committed {
        tab_id,
        generation: 999,
        url: "https://stale.test/".to_string(),
        title: "Stale".to_string(),
        can_go_back: false,
        can_go_forward: false,
        nav_kind: auto_scape::webview_probe::NAV_KIND_NEW_DOCUMENT,
    });
    assert_eq!(host.history_records().len(), 2, "stale completion not recorded");

    // 9. 失败导航 → 不生成记录。
    host.navigate("https://fail.test/").unwrap();
    let g_fail = host.active_tab().nav_generation;
    host.apply_webview_outcome(WebViewOutcome::Failed {
        tab_id,
        generation: g_fail,
        url: "https://fail.test/".to_string(),
        message: "connection refused".to_string(),
        web_error_status: -1,
    });
    assert_eq!(host.history_records().len(), 2, "failed nav not recorded");

    // 10. HTTPS 交 AutoDown 渲染（MIME 转交）→ 同次导航只记一条，展示类型可辨。
    host.navigate("https://docs.test/guide").unwrap();
    let g_handoff = host.active_tab().nav_generation;
    host.apply_webview_outcome(WebViewOutcome::AutoDownHandoff {
        tab_id,
        generation: g_handoff,
        url: "https://docs.test/guide".to_string(),
        title: "Guide".to_string(),
        body: "# Guide\n".to_string(),
        sha256_hex: "ab".repeat(32),
        redirect_urls: vec!["https://docs.test/guide".to_string()],
        status_code: 200,
        content_type: "text/vnd.autodown; charset=utf-8".to_string(),
        vary: None,
    });
    assert_eq!(host.history_records().len(), 3, "handoff records once");
    let rec = &host.history_records()[2];
    assert_eq!(rec.display, "webdoc");
    assert_eq!(rec.route, HistoryRoute::WebView);
    assert_eq!(rec.address, "https://docs.test/guide");

    let titles: Vec<&str> = host
        .history_records()
        .iter()
        .map(|r| r.title.as_str())
        .collect();
    assert_eq!(titles, vec!["One", "Two", "Guide"]);
    assert!(started.elapsed() < Duration::from_secs(30), "browsing-history case exceeded 30s budget: {:?}", started.elapsed());
}

/// 会话恢复重开不生成新记录（V-02「恢复」负控）。
#[test]
fn p014_v02_session_restore_not_recorded() {
    let started = std::time::Instant::now();
    let tmp = scratch("v02-restore");
    let cfg = tmp.path().join("cfg");

    {
        let mut host = AutoscapeHost::with_roots(fixture_root(), cfg.clone());
        host.navigate("app://auto.demo.counter/").unwrap();
        step_until(&mut host, 600, |h| {
            h.active_tab().pending.is_none()
                && h.active_tab().committed_address() == Some("app://auto.demo.counter/")
        });
        assert_eq!(host.history_records().len(), 1);
        host.close_all().expect("checkpoint + flush");
    }

    let mut host = AutoscapeHost::with_roots(fixture_root(), cfg.clone());
    assert_eq!(host.history_load_state(), "loaded");
    assert_eq!(host.history_records().len(), 1);
    assert!(host.recovery_candidate().is_some(), "recovery candidate");
    host.restore_session().unwrap();
    step_until(&mut host, 600, |h| {
        h.active_tab().pending.is_none()
            && h.active_tab().committed_address() == Some("app://auto.demo.counter/")
    });
    assert_eq!(
        host.history_records().len(),
        1,
        "session restore reopen not recorded"
    );
    assert!(started.elapsed() < Duration::from_secs(30), "browsing-history case exceeded 30s budget: {:?}", started.elapsed());
}

// ---------------------------------------------------------------------------
// V-01/V-02 真窗：真实 WebView2 顶层导航、页内链接点击、重定向与负控
// ---------------------------------------------------------------------------

/// 真窗 + 隔离 WebView2 profile：地址栏打开普通网页、真实点击页内链接、
/// 重定向只记最终地址；iframe/刷新/后退/前进/关闭待提交慢页均不生成记录；
/// 退出后历史跨重启读回。
#[test]
fn p014_v01_real_window_web_commits() {
    let started = std::time::Instant::now();
    let tmp = scratch("v01-real");
    let cfg = tmp.path().join("cfg");
    let ev = tmp.path().join("evidence.json");
    let site = spawn_http();
    let page1 = site.url("/page1");
    let page2 = site.url("/page2");
    let redir = site.url("/redir");
    let final_url = site.url("/final");
    let slow = site.url("/slow");

    let script = format!(
        "2:open:{page1},5:wvwait:History Page 1,7:wveval:clk:document.getElementById('lnk').click(),10:wvwait:History Page 2,40:open:{redir},45:wvwait:History Final,50:refresh,55:wvwait:History Final,60:back,65:wvwait:History Page 2,70:forward,75:wvwait:History Final,80:newtab,85:open:{slow},90:closetab:1,95:selecttab:0"
    );
    let j = run_autoscape_script(&cfg, tmp.path(), &ev, &script, true, 9000);
    assert_eq!(j["script_completed"], true, "evidence: {j}");

    let records = j["history"]["records"].as_array().expect("history records");
    let titles: Vec<&str> = records
        .iter()
        .map(|r| r["title"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(
        titles,
        vec!["History Page 1", "History Page 2", "History Final"],
        "records: {records:?} nav_log: {:?} callbacks: {:?}",
        j["nav_log"],
        j["webview_probe"]["callbacks"]
    );
    let addresses: Vec<&str> = records
        .iter()
        .map(|r| r["address"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(addresses, vec![page1.as_str(), page2.as_str(), final_url.as_str()]);
    for rec in records {
        assert_eq!(rec["display"].as_str().unwrap(), "webview");
        assert_eq!(rec["route"].as_str().unwrap(), "web_view");
        let addr = rec["address"].as_str().unwrap();
        assert!(!addr.contains("/frame"), "iframe not recorded: {addr}");
        assert!(!addr.contains("/slow"), "pending closed tab not recorded: {addr}");
        assert!(!addr.contains("/redir"), "redirect source not recorded: {addr}");
    }

    // 正常退出强制 flush：跨重启读回同三条记录。
    match HistoryStore::new(cfg.clone()).load() {
        HistoryLoad::Loaded(data) => {
            assert_eq!(data.entries.len(), 3);
            assert_eq!(data.entries[2].address, final_url);
        }
        other => panic!("expected persisted history, got {other:?}"),
    }
    assert!(started.elapsed() < Duration::from_secs(30), "browsing-history case exceeded 30s budget: {:?}", started.elapsed());
}

// ---------------------------------------------------------------------------
// V-04：历史页交互（AC-03 · T-04）
// ---------------------------------------------------------------------------

use auto_scape::auto_shell::{install_auto_shell, AutoShellRuntime, AutoscapeAutoWindow};
use auto_scape::browser_shell::{install_shell_host, with_shell_host};
use auto_ui_runtime::ui::Component;

/// 三点菜单/Ctrl+H 打开原生历史页：重复打开聚焦已有页签、历史页本身不
/// 入库、搜索/空结果、按原路由新页签重开、删除单条、清空须确认。
#[test]
fn p014_v04_history_page_open_search_open_delete() {
    let started = std::time::Instant::now();
    let tmp = scratch("v04-page");
    let cfg = tmp.path().join("cfg");
    let mut host = AutoscapeHost::with_roots(fixture_root(), cfg.clone());

    host.navigate("app://auto.demo.counter/").unwrap();
    step_until(&mut host, 600, |h| {
        h.active_tab().pending.is_none()
            && h.active_tab().committed_address() == Some("app://auto.demo.counter/")
    });
    host.record_visit(HistoryRoute::WebView, "webview", "Example Page", "https://example.test/");
    host.record_visit(HistoryRoute::AddDoc, "adddoc", "Guide Doc", "add://localhost:9/guide");
    assert_eq!(host.history_records().len(), 3);

    let rt = AutoShellRuntime::from_host(&host, false).expect("init shell");
    install_auto_shell(rt);
    install_shell_host(host);

    // Ctrl+H（Auto/地址栏聚焦路径，.at bind → cmd_kind → 宿主）。
    let mut win = AutoscapeAutoWindow;
    let msg = win.key_message("Ctrl+H").expect("Ctrl+H binding");
    win.on(msg);
    with_shell_host(|h| {
        assert!(AutoscapeHost::tab_is_history(h.active_tab()), "history tab active");
        assert_eq!(
            h.active_tab().committed_address(),
            Some("app://auto.history/")
        );
        // 历史页本身不生成记录。
        assert_eq!(h.history_records().len(), 3);
        // 初次加载最近一页，按 (visited_ms, id) 倒序。
        let view: Vec<&str> = h
            .history_view_records()
            .iter()
            .map(|r| r.title.as_str())
            .collect();
        assert_eq!(view, vec!["Guide Doc", "Example Page", "Counter"]);
    })
    .expect("shell host");

    // 投影：.at 历史页渲染标题与记录。
    let texts = auto_scape::auto_shell::with_auto_shell(|rt| {
        let frame = rt.frame().expect("frame");
        let mut texts = Vec::new();
        auto_scape::auto_shell::collect_frame_texts(frame.view(), &mut texts);
        texts
    })
    .expect("shell runtime");
    assert!(texts.iter().any(|t| t.contains("浏览历史")), "texts: {texts:?}");
    assert!(texts.iter().any(|t| t.contains("Example Page")), "texts: {texts:?}");

    // 重复打开聚焦已有历史页签（不新增页签）。
    let tabs_before = with_shell_host(|h| h.tabs().len()).unwrap();
    let msg = win.key_message("Ctrl+H").expect("Ctrl+H binding");
    win.on(msg);
    let tabs_after = with_shell_host(|h| h.tabs().len()).unwrap();
    assert_eq!(tabs_before, tabs_after, "reopen focuses existing history tab");

    // WebView 聚焦路径：宿主弹出菜单命令（与 Win32 浮层同一 MenuCommand 边界）。
    with_shell_host(|h| {
        h.apply_webview_outcome(WebViewOutcome::MenuCommand("open_history".to_string()));
        assert!(AutoscapeHost::tab_is_history(h.active_tab()));
    })
    .unwrap();
    let tabs_after_menu = with_shell_host(|h| h.tabs().len()).unwrap();
    assert_eq!(tabs_before, tabs_after_menu);

    // 搜索：标题/地址过滤 + 空结果。
    with_shell_host(|h| {
        h.history_search("example".to_string());
        assert_eq!(h.history_view_records().len(), 1);
        assert_eq!(h.history_view_records()[0].title, "Example Page");
        h.history_search("zzz-no-match".to_string());
        assert!(h.history_view_records().is_empty(), "empty result");
        h.history_search(String::new());
        assert_eq!(h.history_view_records().len(), 3);
    })
    .unwrap();

    // 打开记录：新页签按原路由重开（本地应用），历史页保持可继续查询。
    with_shell_host(|h| {
        let id = h
            .history_records()
            .iter()
            .find(|r| r.title == "Counter")
            .unwrap()
            .id;
        h.history_open_record(id).unwrap();
    })
    .unwrap();
    step_until_global(600, |h| {
        h.active_tab().pending.is_none()
            && h.active_tab().committed_address() == Some("app://auto.demo.counter/")
    });
    with_shell_host(|h| {
        assert!(!AutoscapeHost::tab_is_history(h.active_tab()), "record opens in new tab");
        assert!(
            h.tabs().iter().any(AutoscapeHost::tab_is_history),
            "history tab kept for continued querying"
        );
        // 历史重开计为新访问。
        assert_eq!(h.history_records().len(), 4);
    })
    .unwrap();

    // 删除单条（稳定行 id）。
    with_shell_host(|h| {
        let id = h
            .history_records()
            .iter()
            .find(|r| r.title == "Example Page")
            .unwrap()
            .id;
        assert!(h.history_delete_record(id));
        assert!(h.history_records().iter().all(|r| r.title != "Example Page"));
    })
    .unwrap();

    // 清空须确认：先取消再一次确认。
    with_shell_host(|h| {
        h.history_clear_request();
        assert!(h.history_clear_confirm());
        h.history_clear_cancel();
        assert!(!h.history_clear_confirm());
        assert!(!h.history_records().is_empty(), "cancel keeps records");
        h.history_clear_request();
        h.history_clear_confirmed();
        assert!(h.history_records().is_empty());
        assert!(h.history_view_records().is_empty());
    })
    .unwrap();

    with_shell_host(|h| h.close_all().unwrap()).unwrap();
    assert!(started.elapsed() < Duration::from_secs(30), "browsing-history case exceeded 30s budget: {:?}", started.elapsed());
}

fn step_until_global(max_ticks: usize, pred: impl Fn(&AutoscapeHost) -> bool) {
    for _ in 0..max_ticks {
        let done = with_shell_host(|h| pred(h)).unwrap_or(false);
        if done {
            return;
        }
        with_shell_host(|h| {
            h.step();
        });
        std::thread::sleep(Duration::from_millis(10));
    }
    let ok = with_shell_host(|h| pred(h)).unwrap_or(false);
    assert!(ok, "timed out waiting for global host condition");
}

/// 多页列表：初次最近一页（100 条），可继续查看较早记录，排序稳定。
#[test]
fn p014_v04_history_pagination() {
    let started = std::time::Instant::now();
    let tmp = scratch("v04-pages");
    let mut host = AutoscapeHost::with_roots(fixture_root(), tmp.path().join("cfg"));
    for i in 0..105 {
        host.record_visit(
            HistoryRoute::WebView,
            "webview",
            &format!("Page {i:03}"),
            &format!("https://paging.test/{i}"),
        );
    }
    host.open_history();
    assert_eq!(host.history_view_records().len(), 100, "first page");
    assert!(host.history_view_has_more());
    assert_eq!(host.history_view_records()[0].title, "Page 104");
    host.history_load_more();
    assert_eq!(host.history_view_records().len(), 105);
    assert!(!host.history_view_has_more());
    assert_eq!(host.history_view_records()[104].title, "Page 000");
    // 稳定排序：同时间戳按 id 次序。
    let mut sorted = host.history_view_records().to_vec();
    sorted.sort_by(|a, b| (b.visited_ms, b.id).cmp(&(a.visited_ms, a.id)));
    assert_eq!(host.history_view_records(), sorted.as_slice());
    host.close_all().expect("flush");
    assert!(started.elapsed() < Duration::from_secs(30), "browsing-history case exceeded 30s budget: {:?}", started.elapsed());
}

// ---------------------------------------------------------------------------
// V-05：删除与清空的作用域（AC-04 · T-04）
// ---------------------------------------------------------------------------

/// 两条同址记录中删指定行；取消一次清空再确认清空；读回并重启确认；
/// 收藏、当前页签回退与 013 恢复候选仍可使用。
#[test]
fn p014_v05_delete_clear_scope_and_persistence() {
    let started = std::time::Instant::now();
    let tmp = scratch("v05-scope");
    let cfg = tmp.path().join("cfg");

    {
        let mut host = AutoscapeHost::with_roots(fixture_root(), cfg.clone());
        host.navigate("app://auto.demo.counter/").unwrap();
        step_until(&mut host, 600, |h| {
            h.active_tab().pending.is_none()
                && h.active_tab().committed_address() == Some("app://auto.demo.counter/")
        });
        host.record_visit(HistoryRoute::WebView, "webview", "Same", "https://same.test/");
        host.record_visit(HistoryRoute::WebView, "webview", "Same", "https://same.test/");
        assert_eq!(host.history_records().len(), 3);
        // 收藏当前页（Counter）。
        host.add_favorite().unwrap();
        assert_eq!(host.bookmarks().len(), 1);

        // 两条同址记录中删指定行：按稳定 id 删除较旧一条，较新一条保留。
        let same_ids: Vec<u64> = host
            .history_records()
            .iter()
            .filter(|r| r.address == "https://same.test/")
            .map(|r| r.id)
            .collect();
        assert_eq!(same_ids.len(), 2);
        assert!(host.history_delete_record(same_ids[0]));
        let remaining: Vec<u64> = host
            .history_records()
            .iter()
            .filter(|r| r.address == "https://same.test/")
            .map(|r| r.id)
            .collect();
        assert_eq!(remaining, vec![same_ids[1]], "only the targeted row deleted");

        // 取消一次清空，再确认清空。
        host.history_clear_request();
        host.history_clear_cancel();
        assert_eq!(host.history_records().len(), 2, "cancel keeps records");
        host.history_clear_request();
        host.history_clear_confirmed();
        assert!(host.history_records().is_empty());

        // 页签回退/前进仍可使用（历史清空不动页签导航栈）。
        host.back().unwrap();
        step_until(&mut host, 600, |h| {
            h.active_tab().pending.is_none()
                && h.active_tab().committed_address() == Some("about:start")
        });
        host.forward().unwrap();
        step_until(&mut host, 600, |h| {
            h.active_tab().pending.is_none()
                && h.active_tab().committed_address() == Some("app://auto.demo.counter/")
        });
        host.close_all().expect("flush cleared history");
    }

    // 重启读回：历史为空（清空已持久化）；收藏与 013 快照分离且仍可用。
    {
        let host = AutoscapeHost::with_roots(fixture_root(), cfg.clone());
        assert!(host.history_records().is_empty(), "cleared history persists");
        assert_eq!(host.bookmarks().len(), 1, "bookmarks untouched by history clear");
        assert_eq!(host.bookmarks()[0].address, "app://auto.demo.counter/");
        assert!(
            host.recovery_candidate().is_some(),
            "013 session candidate still usable"
        );
    }
    assert!(started.elapsed() < Duration::from_secs(30), "browsing-history case exceeded 30s budget: {:?}", started.elapsed());
}

// ---------------------------------------------------------------------------
// V-04 复审修复（F-01/F-02）：ADD/WebView 路由重开 + 真实浮层菜单点击
// ---------------------------------------------------------------------------

/// F-01：从历史页打开 ADD 与 WebView 记录，核地址、呈现类型与打开路由。
#[test]
fn p014_v04_history_reopen_add_and_webview_routes() {
    let started = std::time::Instant::now();

    // ADD 路由：真实 add:// 文档入历史后按原路由重开。
    let (site, ca_pem) = tls_site::spawn(&["localhost"]);
    site.set(
        "/doc",
        tls_site::Endpoint::ok("text/vnd.autodown; charset=utf-8", "# Reopen Doc\n"),
    );
    let tmp = scratch("v04-reopen-add");
    let mut host = AutoscapeHost::with_roots(fixture_root(), tmp.path().join("cfg"))
        .with_autoweb_options(nav_options(ca_pem, 64 * 1024));
    let add_url = format!("add://localhost:{}/doc", site.port);
    host.navigate(&add_url).unwrap();
    step_until(&mut host, 600, |h| {
        h.active_tab().pending.is_none()
            && h.active_tab().committed_address() == Some(add_url.as_str())
    });
    assert_eq!(host.history_records().len(), 1);
    host.open_history();
    let add_id = host.history_records()[0].id;
    host.history_open_record(add_id).unwrap();
    step_until(&mut host, 600, |h| {
        h.active_tab().pending.is_none()
            && h.active_tab().committed_address() == Some(add_url.as_str())
    });
    assert!(
        !AutoscapeHost::tab_is_history(host.active_tab()),
        "ADD record reopens in a new tab"
    );
    assert_eq!(host.history_records().len(), 2, "reopen counts as a visit");
    let rec = &host.history_records()[1];
    assert_eq!(rec.route, HistoryRoute::AddDoc);
    assert_eq!(rec.display, "adddoc");
    assert_eq!(rec.address, add_url);

    // WebView 路由：注入提交入历史后按原路由重开（CPU 注入同一边界）。
    let tmp2 = scratch("v04-reopen-web");
    let mut host = AutoscapeHost::with_roots(fixture_root(), tmp2.path().join("cfg"))
        .with_webview_probe(wv_options(&tmp2));
    host.navigate("https://reopen.test/page").unwrap();
    let tab_id = host.active_tab().id;
    let g1 = host.active_tab().nav_generation;
    host.apply_webview_outcome(WebViewOutcome::Committed {
        tab_id,
        generation: g1,
        url: "https://reopen.test/page".to_string(),
        title: "Reopen Page".to_string(),
        can_go_back: false,
        can_go_forward: false,
        nav_kind: auto_scape::webview_probe::NAV_KIND_NEW_DOCUMENT,
    });
    assert_eq!(host.history_records().len(), 1);
    host.open_history();
    let web_id = host.history_records()[0].id;
    host.history_open_record(web_id).unwrap();
    let new_tab = host.active_tab();
    assert!(
        new_tab.pending.as_ref().is_some_and(|p| p.is_webview),
        "WebView record reopens via the WebView route"
    );
    let new_tab_id = new_tab.id;
    let g2 = new_tab.nav_generation;
    host.apply_webview_outcome(WebViewOutcome::Committed {
        tab_id: new_tab_id,
        generation: g2,
        url: "https://reopen.test/page".to_string(),
        title: "Reopen Page".to_string(),
        can_go_back: false,
        can_go_forward: false,
        nav_kind: auto_scape::webview_probe::NAV_KIND_NEW_DOCUMENT,
    });
    assert_eq!(
        host.active_tab().committed_address(),
        Some("https://reopen.test/page")
    );
    assert_eq!(host.history_records().len(), 2, "reopen counts as a visit");
    let rec = &host.history_records()[1];
    assert_eq!(rec.route, HistoryRoute::WebView);
    assert_eq!(rec.display, "webview");
    assert_eq!(rec.address, "https://reopen.test/page");
    assert!(started.elapsed() < Duration::from_secs(30), "browsing-history case exceeded 30s budget: {:?}", started.elapsed());
}

fn find_menu_popup_hwnd() -> Option<windows::Win32::Foundation::HWND> {
    use windows::core::BOOL;
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowTextW, IsWindowVisible};

    struct Search(Option<HWND>);
    unsafe extern "system" fn cb(hwnd: HWND, lp: LPARAM) -> BOOL {
        let s = &mut *(lp.0 as *mut Search);
        if !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }
        let mut buf = [0u16; 64];
        let len = GetWindowTextW(hwnd, &mut buf);
        if len > 0 && String::from_utf16_lossy(&buf[..len as usize]) == "AutoScapeMenu" {
            s.0 = Some(hwnd);
            return BOOL(0);
        }
        BOOL(1)
    }
    let mut search = Search(None);
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut search as *mut Search as isize));
    }
    search.0
}

fn click_menu_item(
    menu_hwnd: windows::Win32::Foundation::HWND,
    child_pid: u32,
    screen_x: i32,
    screen_y: i32,
    local_x: i32,
    local_y: i32,
) {
    use windows::Win32::Foundation::{LPARAM, POINT, WPARAM};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
        MOUSEINPUT,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindow, GetWindowThreadProcessId, SendMessageW, SetCursorPos, WindowFromPoint,
        GW_HWNDNEXT, GW_OWNER, WM_LBUTTONDOWN, WM_LBUTTONUP,
    };
    let hit = unsafe { WindowFromPoint(POINT { x: screen_x, y: screen_y }) };
    let mut hit_pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hit, Some(&mut hit_pid));
    }
    if hit_pid == child_pid {
        assert_eq!(
            hit, menu_hwnd,
            "AutoScapeMenu must sit strictly above AutoScape and WebView2 at ({screen_x}, {screen_y})"
        );
        let _ = unsafe { SetCursorPos(screen_x, screen_y) };
        std::thread::sleep(Duration::from_millis(30));
        let make = |flags| INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: 0,
                    dy: 0,
                    mouseData: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        let inputs = [make(MOUSEEVENTF_LEFTDOWN), make(MOUSEEVENTF_LEFTUP)];
        let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
        if sent == 0 {
            let lp = LPARAM((((local_y & 0xffff) << 16) | (local_x & 0xffff)) as isize);
            unsafe {
                let _ = SendMessageW(menu_hwnd, WM_LBUTTONDOWN, Some(WPARAM(1)), Some(lp));
                let _ = SendMessageW(menu_hwnd, WM_LBUTTONUP, Some(WPARAM(0)), Some(lp));
            }
        }
    } else {
        if let Ok(owner) = unsafe { GetWindow(menu_hwnd, GW_OWNER) } {
            let mut cur = unsafe { GetWindow(menu_hwnd, GW_HWNDNEXT) };
            let mut found_owner_below = false;
            while let Ok(w) = cur {
                if w == owner {
                    found_owner_below = true;
                    break;
                }
                cur = unsafe { GetWindow(w, GW_HWNDNEXT) };
            }
            assert!(
                found_owner_below,
                "AutoScapeMenu must precede owner HWND in Z-order"
            );
        }
        let lp = LPARAM((((local_y & 0xffff) << 16) | (local_x & 0xffff)) as isize);
        unsafe {
            let _ = SendMessageW(menu_hwnd, WM_LBUTTONDOWN, Some(WPARAM(1)), Some(lp));
            let _ = SendMessageW(menu_hwnd, WM_LBUTTONUP, Some(WPARAM(0)), Some(lp));
        }
    }
}

/// F-02：真实网页上点 Win32 浮层菜单「浏览历史」→ 打开原生历史页；
/// 历史页本身不生成记录。
#[test]
fn p014_v04_real_menu_click_opens_history() {
    let _win_guard = common::real_window_lock();
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::HiDpi::{
        SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let started = std::time::Instant::now();
    let site = spawn_http();
    let page1 = site.url("/page1");
    let tmp = scratch("v04-menu");
    let cfg = tmp.path().join("cfg");
    let ev_path = tmp.path().join("evidence.json");
    let exe = PathBuf::from(env!("CARGO_BIN_EXE_auto-scape"));
    let script = format!("1:open:{page1},3:wvwait:History Page 1,5:menu,40:selecttab:1");
    let mut cmd = Command::new(&exe);
    cmd.arg("--webview-probe")
        .arg("--webview-profile")
        .arg(cfg.join("wv-profile"))
        .arg("--config-home")
        .arg(&cfg)
        .arg("--fixture-root")
        .arg(fixture_root())
        .arg("--evidence")
        .arg(&ev_path)
        .arg("--script")
        .arg(&script)
        .arg("--hold-ms")
        .arg("8000")
        .arg("--min-frames")
        .arg("50")
        .arg("--exit-on-script");
    let mut child = cmd.current_dir(tmp.path()).spawn().expect("spawn auto-scape");

    let deadline = std::time::Instant::now() + Duration::from_secs(6);
    let mut clicked = false;
    while std::time::Instant::now() < deadline {
        if let Some(menu_hwnd) = find_menu_popup_hwnd() {
            if let Some((l, top, r, bottom)) =
                auto_scape::webview_probe::menu_popup_item_screen_rect(menu_hwnd, "open_history")
            {
                let mut rc = RECT::default();
                if r > l && top < bottom && unsafe { GetWindowRect(menu_hwnd, &mut rc) }.is_ok() {
                    let cx = (l + r) / 2;
                    let cy = (top + bottom) / 2;
                    click_menu_item(menu_hwnd, child.id(), cx, cy, cx - rc.left, cy - rc.top);
                    clicked = true;
                    break;
                }
            }
        }
        if child.try_wait().unwrap().is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let status = child.wait().expect("wait auto-scape");
    assert!(clicked, "failed to find and click AutoScapeMenu popup");
    assert!(status.success(), "exit {status}");

    let raw = std::fs::read_to_string(&ev_path).expect("read evidence");
    let j: serde_json::Value = serde_json::from_str(&raw).expect("parse evidence");
    assert_eq!(j["script_completed"], true, "evidence: {j}");
    let obs = &j["webview_probe"]["menu_overlay_observation"];
    assert_eq!(obs["last_clicked_command"], "open_history", "obs: {obs}");
    // 历史页已打开且为活动页签；历史页本身不生成记录。
    let tabs = j["tabs"].as_array().expect("tabs");
    assert!(
        tabs.iter().any(|t| t["committed_address"] == "app://auto.history/"),
        "history tab open: {tabs:?}"
    );
    let records = j["history"]["records"].as_array().expect("records");
    assert_eq!(records.len(), 1, "history page itself not recorded: {records:?}");
    assert_eq!(records[0]["address"], page1.as_str());
    assert!(started.elapsed() < Duration::from_secs(30), "browsing-history case exceeded 30s budget: {:?}", started.elapsed());
}

// ---------------------------------------------------------------------------
// PLAN-071: History page empty / refresh / 105-item sync & scroll projection
// ---------------------------------------------------------------------------

fn view_has_scrollable_wrapping_text<M: Clone + std::fmt::Debug>(
    view: &auto_ui_runtime::ui::View<M>,
    needle: &str,
    under_scrollable: bool,
) -> bool {
    use auto_ui_runtime::ui::View;
    match view {
        View::Text { content, .. } => under_scrollable && content.contains(needle),
        View::Scrollable { child, .. } => view_has_scrollable_wrapping_text(child, needle, true),
        View::Column { children, .. }
        | View::Row { children, .. }
        | View::List {
            items: children, ..
        }
        | View::Grid {
            cells: children, ..
        } => children
            .iter()
            .any(|c| view_has_scrollable_wrapping_text(c, needle, under_scrollable)),
        View::Container { child, .. } => {
            view_has_scrollable_wrapping_text(child, needle, under_scrollable)
        }
        View::MouseArea { content, .. } => {
            view_has_scrollable_wrapping_text(content, needle, under_scrollable)
        }
        _ => false,
    }
}

#[test]
fn p071_navigate_and_tab_switch_populate_history_view() {
    let tmp = scratch("p071-nav");
    let cfg = tmp.path().join("cfg");
    let zhihu_title = "(1 封私信 / 2 条消息) 首页 - 知乎";

    let mut host = AutoscapeHost::with_roots(fixture_root(), cfg.clone());
    host.record_visit(HistoryRoute::WebView, "webview", "Alpha", "https://alpha.test/");
    host.record_visit(HistoryRoute::WebView, "webview", "Beta", "https://beta.test/");
    host.record_visit(HistoryRoute::WebView, "webview", "Gamma", "https://gamma.test/");
    host.record_visit(HistoryRoute::WebView, "webview", "Delta", "https://delta.test/");
    host.record_visit(HistoryRoute::WebView, "webview", zhihu_title, "https://www.zhihu.com/");
    assert_eq!(host.history_records().len(), 5);

    // 1. Navigate without trailing slash via address bar / omnibox path.
    host.navigate("app://auto.history")
        .expect("app://auto.history without trailing slash should resolve");
    step_until(&mut host, 600, |h| {
        h.active_tab().pending.is_none() && AutoscapeHost::tab_is_history(h.active_tab())
    });
    assert_eq!(
        host.history_view_records().len(),
        5,
        "navigating directly to app://auto.history must populate history_view_records"
    );
    let rt = AutoShellRuntime::from_host(&host, false).expect("init shell");
    let frame = rt.frame().expect("frame");
    let mut texts = Vec::new();
    auto_scape::auto_shell::collect_frame_texts(frame.view(), &mut texts);
    assert!(texts.iter().any(|t| t.contains("浏览历史")), "texts: {texts:?}");
    assert!(
        texts.iter().any(|t| t.contains(zhihu_title)),
        "expected CJK history title in frame: {texts:?}"
    );
    assert!(
        !texts.iter().any(|t| t.contains("无匹配记录")),
        "history page must not display empty state: {texts:?}"
    );

    // 2. Switch away to new tab, record a 6th visit, switch back -> refreshed!
    host.new_tab();
    host.record_visit(HistoryRoute::WebView, "webview", "New Site", "https://new.test/");
    assert_eq!(host.history_records().len(), 6);
    host.select_tab(0).expect("select history tab");
    assert_eq!(
        host.history_view_records().len(),
        6,
        "switching back to History tab must refresh history_view_records"
    );
    assert_eq!(host.history_view_records()[0].title, "New Site");

    // 3. Session restore of a History tab populates history_view_records.
    // Make History tab active before closing so restore activates it.
    host.close_all().expect("flush session and history");

    let mut host2 = AutoscapeHost::with_roots(fixture_root(), cfg);
    assert!(host2.recovery_candidate().is_some(), "expected recovery candidate");
    host2.restore_session().expect("restore session");
    step_until(&mut host2, 600, |h| {
        h.active_tab().pending.is_none() && AutoscapeHost::tab_is_history(h.active_tab())
    });
    assert_eq!(
        host2.history_view_records().len(),
        6,
        "restoring a History tab must populate history_view_records"
    );
    host2.close_all().expect("close restored host");
}

#[test]
fn p071_history_105_items_sync_and_scrollable_projection() {
    use auto_scape::auto_shell::project_auto_view;
    use auto_ui_runtime::ui::View;

    let tmp = scratch("p071-105");
    let cfg = tmp.path().join("cfg");
    let mut host = AutoscapeHost::with_roots(fixture_root(), cfg);
    for i in 0..105 {
        let title = if i % 3 == 0 {
            format!("(1 封私信 / {i} 条消息) 首页 - 知乎")
        } else if i % 3 == 1 {
            format!("YouTube 视频 #{i} —  rust/auto")
        } else {
            format!("Example Docs Page {i:03}")
        };
        let host_idx = i % 6;
        let url = format!("https://site{host_idx}.example.com/watch?v=item_{i}&tab=history&p={i}");
        host.record_visit(HistoryRoute::WebView, "webview", &title, &url);
    }

    let mut rt = AutoShellRuntime::from_host(&host, false).expect("init shell");
    host.open_history();
    let t0 = std::time::Instant::now();
    rt.sync_from_host(&host, false)
        .expect("sync_from_host with 100 visible history items must succeed");
    let elapsed = t0.elapsed();
    eprintln!("[p071] sync_from_host(100 items) took {elapsed:?}");

    let frame = rt.frame().expect("frame");
    let mut texts = Vec::new();
    auto_scape::auto_shell::collect_frame_texts(frame.view(), &mut texts);
    assert!(texts.iter().any(|t| t.contains("浏览历史")), "texts missing title");
    assert!(
        texts.iter().any(|t| t.contains("Example Docs Page 104")),
        "missing newest item in frame"
    );
    assert!(
        texts.iter().any(|t| t.contains("加载更早记录")),
        "missing load-more button"
    );
    assert!(
        !texts.iter().any(|t| t.contains("无匹配记录")),
        "must not display empty state"
    );

    let outlet = View::text("OUTLET_SENTINEL");
    let projected = project_auto_view(&frame, &outlet);
    assert!(
        view_has_scrollable_wrapping_text(&projected, "Example Docs Page 104", false),
        "history list must be wrapped inside a View::Scrollable"
    );

    // Trigger an update while already on the History tab (search filter -> full list).
    let t1 = std::time::Instant::now();
    host.history_search("site0".to_string());
    rt.sync_from_host(&host, false).expect("search sync ok");
    host.history_search(String::new());
    rt.sync_from_host(&host, false).expect("clear search sync ok");
    eprintln!("[p071] search + clear sync took {:?}", t1.elapsed());

    // Switch to a gallery/outlet tab and verify OUTLET_SENTINEL is NOT wrapped in Scrollable.
    host.new_tab();
    host.navigate("app://auto.demo.counter/").unwrap();
    step_until(&mut host, 600, |h| {
        h.active_tab().pending.is_none()
            && h.active_tab().committed_address() == Some("app://auto.demo.counter/")
    });
    rt.sync_from_host(&host, false).expect("outlet tab sync ok");
    let frame_outlet = rt.frame().expect("outlet frame");
    let projected_outlet = project_auto_view(&frame_outlet, &outlet);
    assert!(
        !view_has_scrollable_wrapping_text(&projected_outlet, "OUTLET_SENTINEL", false),
        "<outlet> must NOT be wrapped in a View::Scrollable"
    );

    host.close_all().expect("close");
}
