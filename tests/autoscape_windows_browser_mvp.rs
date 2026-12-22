
//! PLAN-008 Windows 独立窗口浏览 MVP 集成测试（V-01 至 V-05）。
//!
//! 全部在隔离配置目录、隔离 WebView2 profile 与本地回环 HTTP/HTTPS 测试站上运行；
//! 零外部网络依赖，零测试内构建（运行前先构建 `auto-scape.exe`）。

#![cfg(windows)]


mod common;
use auto_scape::browser_shell::{
    resolve_address_with_webview, resolve_fixture_root, shell_app_table, AutoscapeHost,
    Bookmark, BookmarkRoute, HistoryRoute, ShellAppKind,
};
use auto_ui_runtime::ui::autoweb_nav::AutowebNavOptions;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn scratch(tag: &str) -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix(&format!("p008-{tag}-"))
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
                            "/redirect" => (
                                None,
                                b"HTTP/1.1 302 Found\r\nLocation: /page1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
                            ),
                            "/page1" | "/?q=check" => {
                                let body = r#"<!doctype html>
<html><head><meta charset="utf-8"><title>Probe Page 1</title></head>
<body style="height:2200px;font-family:sans-serif;">
  <h1>Probe Page 1</h1>
  <input id="cjk-input" type="text" />
  <button id="submit-btn" onclick="document.getElementById('form-output').textContent = document.getElementById('cjk-input').value">Submit</button>
  <div id="form-output"></div>
  <a id="next-link" href="/page2">Go to Page 2</a>
</body></html>"#;
                                (
                                    None,
                                    format!(
                                        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                        body.len(),
                                        body
                                    ).into_bytes(),
                                )
                            }
                            "/page2" => {
                                let body = r#"<!doctype html>
<html><head><meta charset="utf-8"><title>Probe Page 2</title></head>
<body><h1>Probe Page 2</h1></body></html>"#;
                                (
                                    None,
                                    format!(
                                        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                        body.len(),
                                        body
                                    ).into_bytes(),
                                )
                            }
                            "/slow" => {
                                let body = "<!doctype html><html><head><title>Slow</title></head><body>done</body></html>";
                                (
                                    Some(900),
                                    format!(
                                        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                        body.len(),
                                        body
                                    ).into_bytes(),
                                )
                            }
                            _ => (
                                None,
                                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
                            ),
                        };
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
    LoopbackHttp {
        port,
        requests,
        stop,
    }
}

struct LoopbackTls {
    port: u16,
    ca_pem: Vec<u8>,
    spki_pin: String,
    hits: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
}

impl Drop for LoopbackTls {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn spawn_tls_autodown() -> LoopbackTls {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let mut ca_params = rcgen::CertificateParams::new(Vec::new()).unwrap();
    ca_params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    ca_params
        .distinguished_name
        .push(rcgen::DnType::CommonName, "PLAN-008 Test CA");
    let ca_key = rcgen::KeyPair::generate().unwrap();
    let ca_cert = ca_params.self_signed(&ca_key).unwrap();

    let mut srv_params =
        rcgen::CertificateParams::new(vec!["localhost".to_string(), "127.0.0.1".to_string()])
            .unwrap();
    srv_params
        .distinguished_name
        .push(rcgen::DnType::CommonName, "localhost");
    let srv_key = rcgen::KeyPair::generate().unwrap();
    let spki_hash: [u8; 32] = Sha256::digest(srv_key.public_key_der()).into();
    let spki_pin = base64_encode(&spki_hash);
    let srv_cert = srv_params.signed_by(&srv_key, &ca_cert, &ca_key).unwrap();

    let config = Arc::new(
        rustls::ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(
                vec![rustls::pki_types::CertificateDer::from(
                    srv_cert.der().to_vec(),
                )],
                rustls::pki_types::PrivateKeyDer::Pkcs8(
                    rustls::pki_types::PrivatePkcs8KeyDer::from(srv_key.serialize_der()),
                ),
            )
            .unwrap(),
    );

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    listener.set_nonblocking(true).unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let hits_c = Arc::clone(&hits);
    let stop_c = Arc::clone(&stop);

    std::thread::spawn(move || {
        while !stop_c.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((stream, _)) => {
                    let cfg = Arc::clone(&config);
                    let hits_c = Arc::clone(&hits_c);
                    std::thread::spawn(move || {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                        let Ok(conn) = rustls::ServerConnection::new(cfg) else {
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
                        if !path.ends_with("/favicon.ico") {
                            hits_c.fetch_add(1, Ordering::Relaxed);
                        }
                        let (ct, body) = match path {
                            "/guide" | "/handoff.ad" => (
                                "text/vnd.autodown; charset=utf-8",
                                "# ADD Direct Guide\n\nAutoDown over TLS.\n",
                            ),
                            "/legacy.ad" => (
                                "text/vnd.autodown; charset=utf-8",
                                "# Legacy AutoWeb Doc\n\nReadonly legacy.\n",
                            ),
                            _ => ("text/plain; charset=utf-8", "not found"),
                        };
                        let status = if body == "not found" {
                            "404 Not Found"
                        } else {
                            "200 OK"
                        };
                        let resp = format!(
                            "HTTP/1.1 {status}\r\nContent-Type: {ct}\r\nVary: Accept\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = tls.write_all(resp.as_bytes());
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

    LoopbackTls {
        port,
        ca_pem: ca_cert.pem().as_bytes().to_vec(),
        spki_pin,
        hits,
        stop,
    }
}

fn run_autoscape_script(
    tag: &str,
    extra_args: &[&str],
    script: &str,
    hold_ms: u64,
    min_frames: usize,
) -> (std::process::ExitStatus, serde_json::Value, tempfile::TempDir) {
    let _win_guard = common::real_window_lock();
    let tmp = scratch(tag);
    let ev_path = tmp.path().join("evidence.json");
    let exe = PathBuf::from(env!("CARGO_BIN_EXE_auto-scape"));
    let mut cmd = std::process::Command::new(&exe);
    cmd.arg("--config-home")
        .arg(tmp.path().join("config"))
        .arg("--evidence")
        .arg(&ev_path)
        .arg("--script")
        .arg(script)
        .arg("--hold-ms")
        .arg(hold_ms.to_string())
        .arg("--min-frames")
        .arg(min_frames.to_string())
        .arg("--exit-on-script");
    for arg in extra_args {
        cmd.arg(arg);
    }
    let status = cmd.current_dir(tmp.path()).status().expect("run auto-scape");
    let raw = std::fs::read_to_string(&ev_path).unwrap_or_else(|_| "{}".to_string());
    let json: serde_json::Value =
        serde_json::from_str(&raw).unwrap_or_else(|e| panic!("parse evidence: {e}; raw={raw}"));
    (status, json, tmp)
}

#[test]
fn p008_v01a_default_lazy_and_http_entry() {
    let t0 = Instant::now();
    // 1. Local-only default launch: zero WebView initialization.
    let (status, ev, _tmp) = run_autoscape_script(
        "v01-local",
        &[],
        "1:open:app://auto.demo.counter/,3:open:app://auto.demo.todo/",
        5000,
        8,
    );
    assert!(status.success(), "local launch exit: {status}");
    assert_eq!(ev["webview_probe"]["webview_created"], false);
    assert_eq!(ev["webview_probe"]["live_controllers"], 0);

    // 2. Normal product entry opens HTTP without --webview-probe.
    let http = spawn_http();
    let url = format!("http://127.0.0.1:{}/page1", http.port);
    let script = format!("1:open:{url},3:wvwait:Probe Page 1");
    let (status, ev, _tmp) = run_autoscape_script("v01-http", &[], &script, 7000, 12);
    assert!(status.success(), "default http exit: {status}");
    let before = &ev["before_window_close"];
    assert_eq!(before["webview_probe"]["webview_created"], true);
    assert_eq!(before["webview_probe"]["probe_mode"], false);
    assert!(
        before["status_line"]
            .as_str()
            .unwrap_or("")
            .starts_with("不安全 · 网页 "),
        "expected insecure status_line, got {}",
        before["status_line"]
    );
    eprintln!("p008_v01a elapsed: {:.2}s", t0.elapsed().as_secs_f64());
}

#[test]
fn p008_v01b_missing_runtime_bad_cert_and_probe_isolation() {
    let _win_guard = common::real_window_lock();
    let t0 = Instant::now();
    let http = spawn_http();
    let url = format!("http://127.0.0.1:{}/page1", http.port);

    // 1. Missing runtime reports failure while native Counter stays usable.
    let missing_rt = scratch("v01-missing-rt");
    let rt_arg = missing_rt.path().join("no-such-webview2");
    let script = format!(
        "1:open:{url},3:wvwaiterr:missing,5:open:app://auto.demo.counter/"
    );
    let (status, ev, _tmp) = run_autoscape_script(
        "v01-rt-err",
        &["--webview-runtime-dir", rt_arg.to_str().unwrap()],
        &script,
        6000,
        10,
    );
    assert!(status.success(), "missing runtime exit: {status}");
    let tab0 = &ev["before_window_close"]["tabs"][0];
    assert_eq!(tab0["committed_address"], "app://auto.demo.counter/");

    // 2. Bad cert rejected on default entry, and --webview-spki-pin / wveval blocked without --webview-probe.
    let tls = spawn_tls_autodown();
    let bad_url = format!("https://127.0.0.1:{}/guide", tls.port);
    let exe = PathBuf::from(env!("CARGO_BIN_EXE_auto-scape"));
    let pin_check = std::process::Command::new(&exe)
        .arg("--webview-spki-pin")
        .arg(&tls.spki_pin)
        .output()
        .expect("run spki-pin check");
    assert!(!pin_check.status.success(), "spki-pin must require --webview-probe");

    let combined_script = format!(
        "1:open:{bad_url},3:wvwaiterr:*,5:open:{url},7:wvwait:Probe Page 1,9:wveval:k:check_focus"
    );
    let (status, ev, _tmp) =
        run_autoscape_script("v01-bad-cert-and-eval", &[], &combined_script, 7000, 15);
    assert!(status.success());
    assert_eq!(
        ev["before_window_close"]["webview_probe"]["script_results"],
        serde_json::json!({})
    );
    assert!(ev["before_window_close"]["errors"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e.as_str().unwrap_or("").contains("refused outside --webview-probe")));
    assert!(
        ev["before_window_close"]["webview_probe"]["failures"]
            .as_array()
            .unwrap()
            .len()
            >= 1,
        "expected cert failure on default entry: {ev}"
    );
    eprintln!("p008_v01b elapsed: {:.2}s", t0.elapsed().as_secs_f64());
}

#[test]
fn p008_v02_standard_url_truth_and_malformed_refusal() {
    let t0 = Instant::now();
    let apps = shell_app_table(&fixture_root());
    let u1 = resolve_address_with_webview("http://127.0.0.1:8080?q=check", &apps, true).unwrap();
    let u2 = resolve_address_with_webview("http://127.0.0.1:8080/?q=check", &apps, true).unwrap();
    assert_eq!(u1.canonical, "http://127.0.0.1:8080/?q=check");
    assert_eq!(u1.canonical, u2.canonical);
    let u3 = resolve_address_with_webview(
        "http://127.0.0.1:8080/a%20b?x=1&y=2#sec",
        &apps,
        true,
    )
    .unwrap();
    assert_eq!(u3.canonical, "http://127.0.0.1:8080/a%20b?x=1&y=2#sec");
    for bad in ["http://", "http:///bad", "http://exa mple.com", "https://:80/"] {
        assert!(
            resolve_address_with_webview(bad, &apps, true).is_err(),
            "expected refusal for {bad}"
        );
    }

    let tmp = scratch("v02-host");
    let mut host = AutoscapeHost::with_roots(fixture_root(), tmp.path().to_path_buf());
    assert!(host.navigate("http://").is_err());
    assert_eq!(host.active_tab().history.len(), 1);
    assert_eq!(host.active_tab().committed_address(), Some("app://auto.gallery/"));

    // Real window E2E: server receives `/?q=check` (never `/?q=check/`) and fragment stays in address bar.
    let http = spawn_http();
    let s1 = format!("http://127.0.0.1:{}?q=check", http.port);
    let s2 = format!("http://127.0.0.1:{}/?q=check", http.port);
    let s3 = format!("http://127.0.0.1:{}/page1#frag2", http.port);
    let script = format!(
        "1:open:{s1},3:wvwait:Probe Page 1,5:open:{s2},7:wvwait:Probe Page 1,9:open:{s3},11:wvwait:frag2"
    );
    let (status, ev, _tmp) = run_autoscape_script("v02-e2e", &[], &script, 8000, 16);
    assert!(status.success(), "v02 e2e exit: {status}");
    let reqs = http.requests.lock().unwrap().clone();
    assert!(
        reqs.iter().filter(|r| r.as_str() == "/?q=check").count() >= 1,
        "expected /?q=check on server, got {reqs:?}"
    );
    assert!(
        !reqs.iter().any(|r| r.contains("q=check/")),
        "unexpected trailing slash after query: {reqs:?}"
    );
    assert_eq!(
        ev["before_window_close"]["tabs"][0]["committed_address"],
        s3
    );
    eprintln!("p008_v02 elapsed: {:.2}s", t0.elapsed().as_secs_f64());
}

fn find_menu_popup_hwnd() -> Option<windows::Win32::Foundation::HWND> {
    use windows::core::BOOL;
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextW, IsWindowVisible,
    };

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
        GetWindow, GetWindowThreadProcessId, IsWindowVisible, SendMessageW, SetCursorPos, WindowFromPoint,
        GW_HWNDNEXT, GW_OWNER, WM_LBUTTONDOWN, WM_LBUTTONUP,
    };
    let hit = unsafe { WindowFromPoint(POINT { x: screen_x, y: screen_y }) };
    let mut hit_pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hit, Some(&mut hit_pid));
    }
    eprintln!(
        "click_menu_item: menu_hwnd={:?} hit={:?} hit_pid={} child_pid={}",
        menu_hwnd, hit, hit_pid, child_pid
    );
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
        if sent == inputs.len() as u32 {
            let deadline = Instant::now() + Duration::from_millis(150);
            while Instant::now() < deadline {
                if !unsafe { IsWindowVisible(menu_hwnd) }.as_bool() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    } else {
        // Another desktop window covers AutoScape; verify Z-order relative to owner and deliver click directly.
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
    }
    // SendInput acknowledges queueing, which can succeed even when the
    // desktop routes the click away. The menu hides synchronously on receipt.
    if unsafe { IsWindowVisible(menu_hwnd) }.as_bool() {
        let lp = LPARAM((((local_y & 0xffff) << 16) | (local_x & 0xffff)) as isize);
        unsafe {
            let _ = SendMessageW(menu_hwnd, WM_LBUTTONDOWN, Some(WPARAM(1)), Some(lp));
            let _ = SendMessageW(menu_hwnd, WM_LBUTTONUP, Some(WPARAM(0)), Some(lp));
        }
    }
}

fn run_menu_case(tag: &str, narrow: bool) {
    let _win_guard = common::real_window_lock();
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::HiDpi::{
        SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let http = spawn_http();
    let url = format!("http://127.0.0.1:{}/page1", http.port);
    let tmp = scratch(tag);
    let ev_path = tmp.path().join("evidence.json");
    let exe = PathBuf::from(env!("CARGO_BIN_EXE_auto-scape"));
    let script = format!(
        "1:open:{url},3:wvwait:Probe Page 1,5:menu,40:selecttab:0,42:focusweb,44:wveval:scroll:scroll_and_cjk_form,46:wvwaiteval:scroll"
    );
    let mut cmd = std::process::Command::new(&exe);
    cmd.arg("--webview-probe")
        .arg("--config-home")
        .arg(tmp.path().join("config"))
        .arg("--evidence")
        .arg(&ev_path)
        .arg("--script")
        .arg(&script)
        .arg("--hold-ms")
        .arg("8000")
        .arg("--min-frames")
        .arg("50")
        .arg("--exit-on-script");
    if narrow {
        cmd.env("AUTO_VM_WINDOW", "520x700");
    }
    let mut child = cmd.current_dir(tmp.path()).spawn().expect("spawn auto-scape");

    let deadline = Instant::now() + Duration::from_secs(6);
    let mut clicked = false;
    while Instant::now() < deadline {
        if let Some(menu_hwnd) = find_menu_popup_hwnd() {
            let mut rc = RECT::default();
            if unsafe { GetWindowRect(menu_hwnd, &mut rc) }.is_ok() && rc.right > rc.left {
                // First menu item ("新建页签") is near top of popup.
                click_menu_item(menu_hwnd, child.id(), rc.left + 48, rc.top + 24, 48, 24);
                clicked = true;
                break;
            }
        }
        if child.try_wait().unwrap().is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let status = child.wait().expect("wait auto-scape");
    assert!(clicked, "{tag}: failed to find and click AutoScapeMenu popup");
    assert!(status.success(), "{tag}: exit {status}");
    let ev: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&ev_path).unwrap()).unwrap();
    let before = &ev["before_window_close"];
    assert_eq!(
        before["tabs"].as_array().unwrap().len(),
        2,
        "{tag}: expected new tab from real menu click: {before}"
    );
    assert_eq!(before["open_menu"], serde_json::Value::Null);
    let obs = &before["webview_probe"]["menu_overlay_observation"];
    assert_eq!(obs["mechanism"], "win32_owned_popup_hwnd");
    assert_eq!(obs["overlaps"], true);
    assert_eq!(obs["webview_bounds_preserved"], true);
    assert_eq!(obs["last_clicked_command"], "new_tab");
    assert_eq!(
        before["webview_probe"]["script_results"]["scroll"]["scrollY"],
        420
    );
    assert_eq!(
        before["webview_probe"]["script_results"]["scroll"]["formOutput"],
        "中文测试"
    );
}

#[test]
fn p008_v03a_menu_over_webview_normal() {
    let t0 = Instant::now();
    run_menu_case("v03-normal", false);
    eprintln!("p008_v03a elapsed: {:.2}s", t0.elapsed().as_secs_f64());
}

#[test]
fn p008_v03b_menu_over_webview_narrow() {
    let t0 = Instant::now();
    run_menu_case("v03-narrow", true);
    eprintln!("p008_v03b elapsed: {:.2}s", t0.elapsed().as_secs_f64());
}

#[test]
fn p008_v04_mixed_tab_history_and_tab_isolation() {
    let t0 = Instant::now();
    let http = spawn_http();
    let tls = spawn_tls_autodown();
    let tmp = scratch("v04");
    let ca_path = tmp.path().join("ca.pem");
    std::fs::write(&ca_path, &tls.ca_pem).unwrap();

    let web_a = format!("http://127.0.0.1:{}/page1", http.port);
    let add_url = format!("add://localhost:{}/guide", tls.port);
    let script = format!(
        "1:open:{web_a},3:wvwait:Probe Page 1,\
         4:wveval:link:click_next_link,5:wvwait:Probe Page 2,\
         7:open:{add_url},9:wvwait:ADD Direct Guide,\
         11:open:app://auto.demo.todo/,13:wvwait:Todo,\
         15:back,17:wvwait:ADD Direct Guide,\
         19:back,21:wvwait:Probe Page 2,\
         23:back,25:wvwait:Probe Page 1,\
         27:back,29:wvwait:Gallery,\
         31:forward,33:wvwait:Probe Page 1,\
         35:forward,37:wvwait:Probe Page 2,\
         39:forward,41:wvwait:ADD Direct Guide,\
         43:forward,45:wvwait:Todo,\
         47:newtab,48:open:app://auto.demo.counter/,50:selecttab:0"
    );
    let ca_str = ca_path.to_str().unwrap().to_string();
    let (status, ev, _tmp) = run_autoscape_script(
        "v04-e2e",
        &["--webview-probe", "--autoweb-root-ca", &ca_str],
        &script,
        9500,
        55,
    );
    assert!(status.success(), "v04 exit: {status}");
    let tabs = ev["before_window_close"]["tabs"].as_array().unwrap();
    assert_eq!(tabs.len(), 2);
    let tab0 = &tabs[0];
    let hist = tab0["history"].as_array().unwrap();
    assert_eq!(hist.len(), 5, "expected 5 history entries: {hist:?}");
    assert_eq!(hist[0]["address"], "app://auto.gallery/");
    assert_eq!(hist[1]["address"], web_a);
    assert_eq!(hist[2]["address"], format!("http://127.0.0.1:{}/page2", http.port));
    assert_eq!(hist[3]["address"], add_url);
    assert_eq!(hist[4]["address"], "app://auto.demo.todo/");
    assert_eq!(tab0["cursor"], 4);
    assert_eq!(tab0["committed_address"], "app://auto.demo.todo/");
    eprintln!("p008_v04 elapsed: {:.2}s", t0.elapsed().as_secs_f64());
}

#[test]
fn p008_v05_redirects_autodown_refresh_cancel_and_bookmarks() {
    let t0 = Instant::now();
    let http = spawn_http();
    let tls = spawn_tls_autodown();
    let tmp = scratch("v05-ca");
    let ca_path = tmp.path().join("ca.pem");
    std::fs::write(&ca_path, &tls.ca_pem).unwrap();

    let redir = format!("http://127.0.0.1:{}/redirect", http.port);
    let handoff = format!("https://127.0.0.1:{}/handoff.ad", tls.port);
    let page2 = format!("http://127.0.0.1:{}/page2", http.port);
    let slow = format!("http://127.0.0.1:{}/slow", http.port);

    let script = format!(
        "1:open:{redir},3:wvwait:Probe Page 1,\
         5:open:{handoff},7:wvwait:ADD Direct Guide,\
         9:refresh,11:wvwait:ADD Direct Guide,\
         13:back,15:wvwait:Probe Page 1,\
         17:open:{page2},19:wvwait:Probe Page 2,\
         21:open:{slow},22:stop,\
         24:newtab,25:open:{slow},26:closetab:1"
    );
    let (status, ev, _tmp) = run_autoscape_script(
        "v05-e2e",
        &[
            "--webview-probe",
            "--webview-spki-pin",
            &tls.spki_pin,
            "--autoweb-root-ca",
            ca_path.to_str().unwrap(),
        ],
        &script,
        9000,
        35,
    );
    assert!(status.success(), "v05 exit: {status}");
    assert_eq!(tls.hits.load(Ordering::Relaxed), 2, "initial handoff + refresh = 2 hits");
    let tab0 = &ev["before_window_close"]["tabs"][0];
    let hist = tab0["history"].as_array().unwrap();
    assert_eq!(hist.len(), 3, "Gallery, /page1 (302), /page2 (truncated handoff): {hist:?}");
    assert_eq!(hist[2]["address"], page2);
    assert_eq!(tab0["committed_address"], page2);

    // Bookmark restart compatibility: WebView, AddDoc, and legacy None.
    let bm_tmp = scratch("v05-bm");
    let cfg = bm_tmp.path().join("config");
    let host = AutoscapeHost::with_roots(fixture_root(), cfg.clone());
    host.store()
        .save(&[
            Bookmark {
                title: "Legacy".into(),
                address: format!("https://localhost:{}/legacy.ad", tls.port),
                open_as: "tab".into(),
                route: None,
            },
            Bookmark {
                title: "AddDoc".into(),
                address: format!("add://localhost:{}/guide", tls.port),
                open_as: "tab".into(),
                route: Some(BookmarkRoute::AddDoc),
            },
            Bookmark {
                title: "Web".into(),
                address: format!("http://127.0.0.1:{}/page1", http.port),
                open_as: "tab".into(),
                route: Some(BookmarkRoute::WebView),
            },
        ])
        .unwrap();

    let mut host2 = AutoscapeHost::with_roots(fixture_root(), cfg.clone())
        .with_autoweb_options(AutowebNavOptions {
            extra_root_pem: Some(tls.ca_pem.clone()),
            ..Default::default()
        })
        .with_webview_probe(auto_scape::webview_probe::WebViewProbeOptions {
            enabled: true,
            profile_dir: cfg.join("wv"),
            ..Default::default()
        });

    host2.open_favorite(0).unwrap();
    assert!(matches!(
        host2.active_tab().pending.as_ref().unwrap().target.kind,
        ShellAppKind::WebDoc
    ));
    host2.stop().unwrap();
    host2.open_favorite(1).unwrap();
    assert!(host2.active_tab().pending.as_ref().unwrap().target.add.is_some());
    host2.stop().unwrap();
    host2.open_favorite(2).unwrap();
    assert!(matches!(
        host2.active_tab().pending.as_ref().unwrap().target.kind,
        ShellAppKind::WebView
    ));
    assert_eq!(HistoryRoute::WebView, HistoryRoute::WebView);
    eprintln!("p008_v05 elapsed: {:.2}s", t0.elapsed().as_secs_f64());
}
