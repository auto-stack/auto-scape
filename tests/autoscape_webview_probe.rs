
//! PLAN-004 Windows 系统 WebView2 最小探针集成测试（V-01、V-02、V-03）。
//!
//! 全部在隔离配置目录、隔离 WebView2 profile 与本地回环 HTTP/HTTPS 测试站上
//! 运行；零外部网络依赖。测试前先由 pre-test build 构建 `auto-scape.exe`。

#![cfg(windows)]


mod common;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn scratch(tag: &str) -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix(&format!("p004-{tag}-"))
        .tempdir()
        .expect("scratch dir")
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

struct ProbeServers {
    http_port: u16,
    https_port: u16,
    https_spki_pin: String,
    bad_https_port: u16,
    stop: Arc<AtomicBool>,
}

impl Drop for ProbeServers {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn mint_tls_server() -> (rustls::ServerConfig, String) {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let mut params =
        rcgen::CertificateParams::new(vec!["localhost".to_string(), "127.0.0.1".to_string()])
            .unwrap();
    params
        .distinguished_name
        .push(rcgen::DnType::CommonName, "localhost");
    let key = rcgen::KeyPair::generate().unwrap();
    let spki_hash: [u8; 32] = Sha256::digest(key.public_key_der()).into();
    let spki_pin = base64_encode(&spki_hash);
    let cert = params.self_signed(&key).unwrap();
    let config = rustls::ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(
            vec![rustls::pki_types::CertificateDer::from(cert.der().to_vec())],
            rustls::pki_types::PrivateKeyDer::Pkcs8(
                rustls::pki_types::PrivatePkcs8KeyDer::from(key.serialize_der()),
            ),
        )
        .unwrap();
    (config, spki_pin)
}

fn build_http_response(path: &str, tls: bool) -> (Option<u64>, Vec<u8>) {
    match path {
        "/redirect" => (
            None,
            b"HTTP/1.1 302 Found\r\nLocation: /page1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                .to_vec(),
        ),
        "/page1" => {
            let body = r#"<!doctype html>
<html><head><meta charset="utf-8"><title>Probe Page 1</title></head>
<body style="height:2200px;font-family:sans-serif;">
  <h1>Probe Page 1</h1>
  <input id="cjk-input" type="text" />
  <button id="submit-btn" onclick="document.getElementById('form-output').textContent = document.getElementById('cjk-input').value">Submit</button>
  <div id="form-output"></div>
  <a id="next-link" href="/page2">Go to Page 2</a>
</body></html>"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nVary: Accept\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            (None, resp.into_bytes())
        }
        "/page2" => {
            let body = r#"<!doctype html>
<html><head><meta charset="utf-8"><title>Probe Page 2</title></head>
<body><h1>Probe Page 2</h1></body></html>"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            (None, resp.into_bytes())
        }
        "/secure" => {
            let body = if tls {
                r#"<!doctype html>
<html><head><meta charset="utf-8"><title>Secure Page</title></head>
<body><h1>HTTPS OK</h1></body></html>"#
            } else {
                "plain"
            };
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nVary: Accept\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            (None, resp.into_bytes())
        }
        "/slow" => {
            let body = "<!doctype html><html><head><title>Slow</title></head><body>done</body></html>";
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            (Some(900), resp.into_bytes())
        }
        "/bad" => {
            let body = "<!doctype html><html><head><title>Bad</title></head><body>bad</body></html>";
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            (None, resp.into_bytes())
        }
        _ => (
            None,
            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
        ),
    }
}

fn spawn_http_server(stop: Arc<AtomicBool>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    listener.set_nonblocking(true).unwrap();
    std::thread::spawn(move || {
        while !stop.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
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
                            .unwrap_or("/");
                        let (delay_ms, resp) = build_http_response(path, false);
                        if let Some(ms) = delay_ms {
                            std::thread::sleep(Duration::from_millis(ms));
                        }
                        let _ = stream.write_all(&resp);
                        let _ = stream.flush();
                    });
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });
    port
}

fn spawn_https_server(config: rustls::ServerConfig, stop: Arc<AtomicBool>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    listener.set_nonblocking(true).unwrap();
    let config = Arc::new(config);
    std::thread::spawn(move || {
        while !stop.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((stream, _)) => {
                    let config = Arc::clone(&config);
                    std::thread::spawn(move || {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                        let Ok(conn) = rustls::ServerConnection::new(config) else {
                            return;
                        };
                        let mut tls = rustls::StreamOwned::new(conn, stream);
                        let mut buf = [0u8; 2048];
                        let n = tls.read(&mut buf).unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        let req = String::from_utf8_lossy(&buf[..n]);
                        let path = req
                            .lines()
                            .next()
                            .and_then(|l| l.split(' ').nth(1))
                            .unwrap_or("/");
                        let (_delay_ms, resp) = build_http_response(path, true);
                        let _ = tls.write_all(&resp);
                        let _ = tls.flush();
                    });
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });
    port
}

impl ProbeServers {
    fn start() -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let http_port = spawn_http_server(Arc::clone(&stop));
        let (good_cfg, https_spki_pin) = mint_tls_server();
        let https_port = spawn_https_server(good_cfg, Arc::clone(&stop));
        let (bad_cfg, _) = mint_tls_server();
        let bad_https_port = spawn_https_server(bad_cfg, Arc::clone(&stop));
        Self {
            http_port,
            https_port,
            https_spki_pin,
            bad_https_port,
            stop,
        }
    }
}

fn run_autoscape_probe(
    tag: &str,
    script: &str,
    spki_pin: Option<&str>,
    runtime_dir: Option<&std::path::Path>,
    hold_ms: u64,
    min_frames: usize,
) -> (tempfile::TempDir, serde_json::Value) {
    let _win_guard = common::real_window_lock();
    let exe = PathBuf::from(env!("CARGO_BIN_EXE_auto-scape"));
    let temp = scratch(tag);
    let tmp = temp.path();
    let ev_path = tmp.join("evidence.json");
    let profile_dir = tmp.join("webview2-profile");
    let mut cmd = std::process::Command::new(&exe);
    cmd.arg("--webview-probe")
        .arg("--webview-profile")
        .arg(&profile_dir)
        .arg("--config-home")
        .arg(tmp.join("config"))
        .arg("--evidence")
        .arg(&ev_path)
        .arg("--script")
        .arg(script)
        .arg("--hold-ms")
        .arg(hold_ms.to_string())
        .arg("--min-frames")
        .arg(min_frames.to_string())
        .arg("--exit-on-script")
        .current_dir(tmp);
    if let Some(pin) = spki_pin {
        cmd.arg("--webview-spki-pin").arg(pin);
    }
    if let Some(dir) = runtime_dir {
        cmd.arg("--webview-runtime-dir").arg(dir);
    }
    let out = cmd.output().expect("run auto-scape webview probe");
    let ev_body = std::fs::read_to_string(&ev_path).unwrap_or_default();
    assert!(
        out.status.success(),
        "{tag}: auto-scape exited {:?}\nstdout: {}\nstderr: {}\nevidence: {}",
        out.status.code(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
        ev_body
    );
    let json: serde_json::Value = serde_json::from_str(&ev_body).unwrap();
    assert_eq!(json["shell_kind"], "auto");
    assert_eq!(json["script_completed"], true);
    assert_eq!(json["shutdown"]["done"], true);
    (temp, json)
}

#[test]
fn p004_v01a_pure_gallery_no_webview() {
    let started = Instant::now();
    let (_g_dir, gallery_ev) = run_autoscape_probe(
        "v01-gallery",
        "1:open:Counter,3:click:2,5:open:Gallery",
        None,
        None,
        8000,
        6,
    );
    let g_probe = &gallery_ev["webview_probe"];
    assert!(
        g_probe.is_null() || g_probe["webview_created"] == false,
        "pure Gallery/Counter must not create WebView2: {g_probe}"
    );
    assert!(gallery_ev["before_window_close"]["errors"]
        .as_array()
        .unwrap()
        .is_empty());
    eprintln!(
        "p004_v01a_pure_gallery_no_webview elapsed: {:.3}s",
        started.elapsed().as_secs_f64()
    );
}

#[test]
fn p004_v01b_http_redirect_cjk_and_https() {
    let started = Instant::now();
    let servers = ProbeServers::start();
    let redirect_url = format!("http://127.0.0.1:{}/redirect", servers.http_port);
    let secure_url = format!("https://localhost:{}/secure", servers.https_port);
    let script = format!(
        "1:open:{redirect_url},\
         2:wvwait:/page1,\
         3:wveval:p1:scroll_and_cjk_form,\
         4:wvwaiteval:p1,\
         5:open:{secure_url},\
         6:wvwait:/secure,\
         7:wveval:sec:check_focus,\
         8:wvwaiteval:sec"
    );
    let (_w_dir, ev) = run_autoscape_probe(
        "v01-web",
        &script,
        Some(&servers.https_spki_pin),
        None,
        9000,
        8,
    );
    let before = &ev["before_window_close"];
    assert!(before["errors"].as_array().unwrap().is_empty());
    assert_eq!(
        before["tabs"][0]["committed_address"].as_str(),
        Some(secure_url.as_str())
    );
    let status = before["status_line"].as_str().unwrap();
    assert!(!status.contains("不安全"), "HTTPS must not show insecure: {status}");

    let probe = &before["webview_probe"];
    assert_eq!(probe["webview_created"], true);
    assert!(!probe["runtime_version"].as_str().unwrap_or("").is_empty());
    assert!(probe["init_ms"].as_u64().is_some());
    assert!(probe["process_snapshots"].as_array().unwrap().len() >= 2);

    // Check redirect landed on /page1.
    let nav_log = before["nav_log"].as_array().unwrap();
    assert!(
        nav_log.iter().any(|e| e["action"] == "webview-commit"
            && e["address"].as_str().is_some_and(|a| a.ends_with("/page1"))),
        "redirect did not commit /page1: {nav_log:?}"
    );
    assert!(
        !probe["script_results"]["sec"].is_null(),
        "before_window_close must contain final completed eval key `sec` (F-01): {}",
        probe["script_results"]
    );
    let p1 = &probe["script_results"]["p1"];
    assert!(p1["scrollY"].as_i64().unwrap_or(0) > 0, "scroll failed: {p1}");
    assert_eq!(p1["inputValue"], "中文测试");
    assert_eq!(p1["formOutput"], "中文测试");
    assert_eq!(p1["hostObjectKeysCount"], 0, "hostObjects must expose zero keys: {p1}");
    assert_eq!(probe["security"]["host_objects_allowed"], false);
    assert_eq!(probe["security"]["web_message_enabled"], false);

    // Verify response metadata for PLAN-006 handoff.
    let meta = probe["response_metadata"].as_array().unwrap();
    assert!(
        meta.iter().any(|m| {
            m["url"].as_str().is_some_and(|u| u.ends_with("/secure"))
                && m["status_code"] == 200
                && m["content_type"]
                    .as_str()
                    .is_some_and(|ct| ct.contains("text/html"))
                && m["vary"] == "Accept"
        }),
        "missing HTTPS response metadata: {meta:?}"
    );
    assert_eq!(ev["webview_probe"]["closed_cleanly"], true);
    eprintln!(
        "V-01 metrics: runtime={} init_ms={} snapshots={} meta_count={}",
        probe["runtime_version"],
        probe["init_ms"],
        probe["process_snapshots"].as_array().unwrap().len(),
        meta.len()
    );
    eprintln!(
        "p004_v01b_http_redirect_cjk_and_https elapsed: {:.3}s",
        started.elapsed().as_secs_f64()
    );
}

#[test]
fn p004_v02_history_tab_switch_focus_and_close_loading() {
    let started = Instant::now();
    let servers = ProbeServers::start();
    let page1 = format!("http://127.0.0.1:{}/page1", servers.http_port);
    let slow = format!("http://127.0.0.1:{}/slow", servers.http_port);
    let script = format!(
        "1:open:{page1},\
         2:wvwait:/page1,\
         3:wveval:nav2:click_next_link,\
         4:wvwaiteval:nav2,\
         5:wvwait:/page2,\
         6:back,\
         7:wvwait:/page1,\
         8:forward,\
         9:wvwait:/page2,\
         10:refresh,\
         11:wvwait:/page2,\
         12:newtab,\
         14:selecttab:0,\
         15:closetab:1,\
         16:focusaddr,\
         18:focusweb,\
         19:wveval:foc:check_focus,\
         20:wvwaiteval:foc,\
         21:newtab,\
         22:open:{slow},\
         24:stop,\
         25:open:{slow},\
         27:closetab:1,\
         29:selecttab:0"
    );
    let (_dir, ev) = run_autoscape_probe("v02", &script, None, None, 8000, 10);
    let before = &ev["before_window_close"];
    assert!(before["errors"].as_array().unwrap().is_empty());
    assert_eq!(before["tabs"].as_array().unwrap().len(), 1);
    assert!(
        before["tabs"][0]["committed_address"]
            .as_str()
            .is_some_and(|a| a.ends_with("/page2")),
        "active tab must stay on /page2: {}",
        before["tabs"][0]
    );
    let status = before["status_line"].as_str().unwrap();
    assert!(
        status.contains("不安全"),
        "HTTP tab must show insecure marker: {status}"
    );
    let nav_log = before["nav_log"].as_array().unwrap();
    assert!(
        nav_log.iter().any(|e| {
            e["action"] == "navigate"
                && e["outcome"]
                    .as_str()
                    .is_some_and(|o| o.contains("mode Refresh"))
        }),
        "missing refresh (mode Refresh) in nav_log: {nav_log:?}"
    );
    assert!(
        nav_log.iter().any(|e| e["action"] == "stop"),
        "missing stop in nav_log: {nav_log:?}"
    );

    let probe = &before["webview_probe"];
    let callbacks = probe["callbacks"].as_array().unwrap();
    assert!(callbacks
        .iter()
        .any(|c| c["event"] == "HistoryChanged" && c["can_go_back"] == true));
    assert!(callbacks
        .iter()
        .any(|c| c["event"] == "HistoryChanged" && c["can_go_forward"] == true));

    let focus = probe["focus_transitions"].as_array().unwrap();
    assert!(
        focus
            .iter()
            .any(|f| f["event"] == "focus_host_address_bar" && f["host_hwnd_focused"] == true),
        "Ctrl+L address focus missing: {focus:?}"
    );
    assert!(
        focus
            .iter()
            .any(|f| f["event"] == "focus_webview_requested" && f["ok"] == true),
        "webview MoveFocus missing: {focus:?}"
    );
    assert_eq!(probe["script_results"]["foc"]["hostObjectKeysCount"], 0);
    assert_eq!(probe["security"]["host_objects_allowed"], false);
    assert_eq!(probe["security"]["web_message_enabled"], false);
    assert_eq!(ev["webview_probe"]["closed_cleanly"], true);
    eprintln!(
        "p004_v02_history_tab_switch_focus_and_close_loading elapsed: {:.3}s",
        started.elapsed().as_secs_f64()
    );
}

#[test]
fn p004_v03a_bad_cert_schemes_resize_and_menu_overlay() {
    let started = Instant::now();
    let servers = ProbeServers::start();
    let page1 = format!("http://127.0.0.1:{}/page1", servers.http_port);
    let bad_url = format!("https://localhost:{}/bad", servers.bad_https_port);
    let script = format!(
        "1:open:{page1},\
         2:wvwait:/page1,\
         3:open:{bad_url},\
         4:wvwaiterr:*,\
         5:wveval:appblk:trigger_app_scheme,\
         6:wvwaiteval:appblk,\
         7:wveval:addblk:trigger_add_scheme,\
         8:wvwaiteval:addblk,\
         11:resize:960x640,\
         14:menu,\
         17:hoverout"
    );
    let (_dir, ev) = run_autoscape_probe(
        "v03a",
        &script,
        Some(&servers.https_spki_pin),
        None,
        8000,
        10,
    );
    let before = &ev["before_window_close"];
    assert!(before["errors"].as_array().unwrap().is_empty());
    assert_eq!(
        before["tabs"][0]["committed_address"].as_str(),
        Some(page1.as_str()),
        "bad cert and blocked schemes must preserve committed /page1"
    );
    assert!(before["session_host"]["live"].as_array().unwrap().is_empty());
    assert!(before["session_host"]["closed"].as_array().unwrap().is_empty());
    let status = before["status_line"].as_str().unwrap();
    assert!(
        status.contains("CERTIFICATE_IS_INVALID"),
        "bad-cert failure must surface in status_line: {status}"
    );

    let probe = &before["webview_probe"];
    let failures = probe["failures"].as_array().unwrap();
    assert!(
        failures.iter().any(|f| {
            f["url"].as_str() == Some(bad_url.as_str())
                && f["web_error_status"].as_i64().unwrap_or(0) != 0
        }),
        "missing bad-cert WebErrorStatus failure: {failures:?}"
    );
    let blocked = probe["blocked_schemes"].as_array().unwrap();
    assert!(
        blocked.iter().any(|b| b["scheme"] == "app"),
        "app:// not blocked in NavigationStarting: {blocked:?}"
    );
    assert!(
        blocked.iter().any(|b| b["scheme"] == "add"),
        "add:// not blocked in NavigationStarting: {blocked:?}"
    );
    assert!(
        probe["bounds_history"].as_array().unwrap().len() >= 2,
        "expected resize bounds update: {}",
        probe["bounds_history"]
    );
    let overlay = &probe["menu_overlay_observation"];
    assert_eq!(overlay["overlaps"], true);
    assert!(!overlay["airspace_restriction"]
        .as_str()
        .unwrap_or("")
        .is_empty());
    assert_eq!(ev["webview_probe"]["closed_cleanly"], true);
    eprintln!(
        "V-03a metrics: failures={failures:?} blocked={blocked:?} bounds={} overlay={overlay}",
        probe["bounds_history"]
    );
    eprintln!(
        "p004_v03a_bad_cert_schemes_resize_and_menu_overlay elapsed: {:.3}s",
        started.elapsed().as_secs_f64()
    );
}

#[test]
fn p004_v03b_missing_runtime_keeps_gallery_usable() {
    let started = Instant::now();
    let servers = ProbeServers::start();
    let dir = scratch("missing-rt");
    let bogus_rt = dir.path().join("nonexistent-webview2-runtime");
    let page1 = format!("http://127.0.0.1:{}/page1", servers.http_port);
    let script = format!("1:open:{page1},2:wvwaiterr:missing,3:open:Counter,5:click:2");
    let (_run_dir, ev) = run_autoscape_probe(
        "v03b",
        &script,
        None,
        Some(&bogus_rt),
        6000,
        8,
    );
    let before = &ev["before_window_close"];
    assert!(before["errors"].as_array().unwrap().is_empty());
    let probe = &before["webview_probe"];
    assert_eq!(probe["webview_created"], false);
    assert!(probe["runtime_error"]
        .as_str()
        .is_some_and(|e| e.contains("missing")));
    assert_eq!(
        before["tabs"][0]["committed_address"].as_str(),
        Some("app://auto.demo.counter/")
    );
    assert!(before["nav_log"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["action"] == "webview-fail"));
    eprintln!(
        "p004_v03b_missing_runtime_keeps_gallery_usable elapsed: {:.3}s",
        started.elapsed().as_secs_f64()
    );
}
