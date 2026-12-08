#![cfg(target_os = "windows")]

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use rcgen::{CertificateParams, DistinguishedName, KeyPair, SanType};
use rustls::pki_types::PrivatePkcs8KeyDer;
use rustls::{ServerConfig, ServerConnection, StreamOwned};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use tempfile::TempDir;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    CreateCoreWebView2EnvironmentWithOptions, GetAvailableCoreWebView2BrowserVersionString,
    ICoreWebView2, ICoreWebView2Controller, ICoreWebView2DownloadOperation,
    ICoreWebView2Environment, ICoreWebView2Environment5, ICoreWebView2NavigationCompletedEventArgs,
    ICoreWebView2Profile7, ICoreWebView2_4, COREWEBVIEW2_DOWNLOAD_STATE,
    COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED, COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED,
    COREWEBVIEW2_WEB_ERROR_STATUS,
};
use webview2_com::{
    BrowserProcessExitedEventHandler, CoreWebView2EnvironmentOptions,
    CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, DownloadStartingEventHandler,
    ExecuteScriptCompletedHandler, NavigationCompletedEventHandler,
    ProfileAddBrowserExtensionCompletedHandler, StateChangedEventHandler,
};
use windows::core::{w, Interface, BOOL, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, PeekMessageW,
    RegisterClassW, TranslateMessage, CW_USEDEFAULT, MSG, PM_REMOVE, WINDOW_EX_STYLE, WNDCLASSW,
    WS_OVERLAPPEDWINDOW,
};

// ---------------------------------------------------------------------------
// Helpers: Win32 STA Window & Message Pump
// ---------------------------------------------------------------------------

unsafe extern "system" fn test_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn ensure_window_class() -> PCWSTR {
    let class_name = w!("AutoScapeProxyFeasibilityWnd");
    unsafe {
        let hinstance = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(test_wnd_proc),
            hInstance: hinstance.into(),
            lpszClassName: class_name,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);
    }
    class_name
}

fn create_hidden_window() -> HWND {
    let class_name = ensure_window_class();
    unsafe {
        let hinstance = GetModuleHandleW(None).unwrap_or_default();
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class_name,
            w!("AutoScape Proxy Feasibility"),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            800,
            600,
            None,
            None,
            Some(hinstance.into()),
            None,
        )
        .expect("CreateWindowExW failed")
    }
}

fn pump_until(timeout: Duration, mut cond: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    unsafe {
        let mut msg = MSG::default();
        while start.elapsed() < timeout {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if cond() {
                return true;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
    cond()
}

fn pump_for(dur: Duration) {
    let _ = pump_until(dur, || false);
}

fn webview2_runtime_version() -> Option<String> {
    unsafe {
        let mut ver = PWSTR::null();
        if GetAvailableCoreWebView2BrowserVersionString(PCWSTR::null(), &mut ver).is_ok()
            && !ver.is_null()
        {
            let s = ver.to_string().ok();
            CoTaskMemFree(Some(ver.0 as *const c_void));
            s
        } else {
            None
        }
    }
}

struct ComGuard;
impl ComGuard {
    fn new() -> Self {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        Self
    }
}
impl Drop for ComGuard {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}

// ---------------------------------------------------------------------------
// Helpers: Origin HTTP + HTTPS Server with SPKI Pin
// ---------------------------------------------------------------------------

struct OriginState {
    http_hits: AtomicUsize,
    https_hits: AtomicUsize,
    download_hits: AtomicUsize,
    paths: Mutex<Vec<String>>,
    download_bytes: Vec<u8>,
}

struct OriginServer {
    http_port: u16,
    https_port: u16,
    spki_pin_b64: String,
    state: Arc<OriginState>,
    stop: Arc<AtomicBool>,
}

impl Drop for OriginServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

fn spki_pin_from_cert_der(cert_der: &[u8]) -> String {
    // Extract SubjectPublicKeyInfo from X.509 certificate DER by locating the
    // RSA/ECDSA BIT STRING or using a simple ASN.1 walker for TBS -> SPKI.
    fn read_len(buf: &[u8], idx: &mut usize) -> usize {
        let b = buf[*idx];
        *idx += 1;
        if b & 0x80 == 0 {
            b as usize
        } else {
            let n = (b & 0x7f) as usize;
            let mut val = 0usize;
            for _ in 0..n {
                val = (val << 8) | (buf[*idx] as usize);
                *idx += 1;
            }
            val
        }
    }
    fn skip_tlv(buf: &[u8], idx: &mut usize) {
        *idx += 1;
        let len = read_len(buf, idx);
        *idx += len;
    }

    let mut i = 0;
    // Certificate SEQUENCE
    assert_eq!(cert_der[i], 0x30);
    i += 1;
    let _ = read_len(cert_der, &mut i);
    // TBSCertificate SEQUENCE
    assert_eq!(cert_der[i], 0x30);
    i += 1;
    let _ = read_len(cert_der, &mut i);
    // [0] EXPLICIT Version (optional, tag 0xa0)
    if cert_der[i] == 0xa0 {
        skip_tlv(cert_der, &mut i);
    }
    // serialNumber, signature, issuer, validity, subject
    for _ in 0..5 {
        skip_tlv(cert_der, &mut i);
    }
    // subjectPublicKeyInfo SEQUENCE
    let spki_start = i;
    skip_tlv(cert_der, &mut i);
    let spki = &cert_der[spki_start..i];
    let digest = Sha256::digest(spki);
    BASE64.encode(digest)
}

fn handle_origin_stream<S: Read + Write>(mut stream: S, is_tls: bool, state: Arc<OriginState>) {
    let mut reader = BufReader::new(&mut stream);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
        return;
    }
    let parts: Vec<&str> = request_line.split_whitespace().collect();
    if parts.len() < 2 {
        return;
    }
    let path = parts[1].to_string();
    let mut host = String::new();
    let mut cookie_header = String::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            if k.eq_ignore_ascii_case("host") {
                host = v.trim().to_string();
            } else if k.eq_ignore_ascii_case("cookie") {
                cookie_header = v.trim().to_string();
            }
        }
    }

    if is_tls {
        state.https_hits.fetch_add(1, Ordering::SeqCst);
    } else {
        state.http_hits.fetch_add(1, Ordering::SeqCst);
    }
    state
        .paths
        .lock()
        .unwrap()
        .push(format!("{}|{}|{}", if is_tls { "https" } else { "http" }, host, path));

    let resp = if path.starts_with("/set-cookie") {
        let body = r#"{"cookie_set":true}"#;
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nSet-Cookie: autoscape_persist=v03_ok; Path=/; Max-Age=3600\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        )
        .into_bytes()
    } else if path.starts_with("/check-cookie") {
        let body = format!(r#"{{"cookie":"{}"}}"#, cookie_header.replace('"', "'"));
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        )
        .into_bytes()
    } else if path.starts_with("/download.bin") {
        state.download_hits.fetch_add(1, Ordering::SeqCst);
        let mut hdr = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=\"probe-payload.bin\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            state.download_bytes.len()
        )
        .into_bytes();
        hdr.extend_from_slice(&state.download_bytes);
        hdr
    } else {
        let body = format!(
            r#"{{"scheme":"{}","host":"{}","path":"{}"}}"#,
            if is_tls { "https" } else { "http" },
            host,
            path
        );
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        )
        .into_bytes()
    };

    let _ = stream.write_all(&resp);
    let _ = stream.flush();
}

fn start_origin_server() -> OriginServer {
    let _ = rustls::crypto::ring::default_provider().install_default();

    let mut params = CertificateParams::default();
    params.distinguished_name = DistinguishedName::new();
    params.subject_alt_names = vec![
        SanType::DnsName("localhost".try_into().unwrap()),
        SanType::DnsName("origin.test".try_into().unwrap()),
        SanType::DnsName("socks.test".try_into().unwrap()),
        SanType::DnsName("http.test".try_into().unwrap()),
        SanType::DnsName("direct.test".try_into().unwrap()),
        SanType::IpAddress(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)),
    ];
    let key_pair = KeyPair::generate().unwrap();
    let cert = params.self_signed(&key_pair).unwrap();
    let cert_der = cert.der().clone();
    let spki_pin_b64 = spki_pin_from_cert_der(cert_der.as_ref());
    let key_der = PrivatePkcs8KeyDer::from(key_pair.serialize_der());

    let tls_config = Arc::new(
        ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(vec![cert_der], key_der.into())
            .unwrap(),
    );

    let http_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    http_listener.set_nonblocking(true).unwrap();
    let http_port = http_listener.local_addr().unwrap().port();

    let https_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    https_listener.set_nonblocking(true).unwrap();
    let https_port = https_listener.local_addr().unwrap().port();

    let download_bytes = b"AUTOSCAPE-PLAN020-DOWNLOAD-PROBE-PAYLOAD-1234567890".to_vec();
    let state = Arc::new(OriginState {
        http_hits: AtomicUsize::new(0),
        https_hits: AtomicUsize::new(0),
        download_hits: AtomicUsize::new(0),
        paths: Mutex::new(Vec::new()),
        download_bytes,
    });
    let stop = Arc::new(AtomicBool::new(false));

    let s1 = state.clone();
    let st1 = stop.clone();
    thread::spawn(move || {
        while !st1.load(Ordering::SeqCst) {
            match http_listener.accept() {
                Ok((stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let sc = s1.clone();
                    thread::spawn(move || handle_origin_stream(stream, false, sc));
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });

    let s2 = state.clone();
    let st2 = stop.clone();
    thread::spawn(move || {
        while !st2.load(Ordering::SeqCst) {
            match https_listener.accept() {
                Ok((stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let sc = s2.clone();
                    let cfg = tls_config.clone();
                    thread::spawn(move || {
                        if let Ok(conn) = ServerConnection::new(cfg) {
                            let tls_stream = StreamOwned::new(conn, stream);
                            handle_origin_stream(tls_stream, true, sc);
                        }
                    });
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });

    OriginServer {
        http_port,
        https_port,
        spki_pin_b64,
        state,
        stop,
    }
}

// ---------------------------------------------------------------------------
// Helpers: Local RFC 1928 SOCKS5 Proxy & HTTP/CONNECT Proxy & PAC Server
// ---------------------------------------------------------------------------

struct ProxyStats {
    connections: AtomicUsize,
    targets: Mutex<Vec<String>>,
}

struct LocalProxy {
    port: u16,
    stats: Arc<ProxyStats>,
    stop: Arc<AtomicBool>,
}

impl Drop for LocalProxy {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

fn relay_bidirectional(mut a: TcpStream, mut b: TcpStream) {
    let _ = a.set_nonblocking(false);
    let _ = b.set_nonblocking(false);
    let mut a2 = match a.try_clone() {
        Ok(s) => s,
        Err(_) => return,
    };
    let mut b2 = match b.try_clone() {
        Ok(s) => s,
        Err(_) => return,
    };
    let t1 = thread::spawn(move || {
        let _ = std::io::copy(&mut a, &mut b2);
        let _ = b2.shutdown(std::net::Shutdown::Write);
    });
    let _ = std::io::copy(&mut b, &mut a2);
    let _ = a2.shutdown(std::net::Shutdown::Write);
    let _ = t1.join();
}

fn map_target(host: &str, port: u16, origin_http: u16, origin_https: u16) -> String {
    if port == origin_http || port == origin_https {
        format!("127.0.0.1:{}", port)
    } else {
        format!("{}:{}", host, port)
    }
}

fn start_socks5_proxy(origin_http: u16, origin_https: u16) -> LocalProxy {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let stats = Arc::new(ProxyStats {
        connections: AtomicUsize::new(0),
        targets: Mutex::new(Vec::new()),
    });
    let stop = Arc::new(AtomicBool::new(false));

    let st_stats = stats.clone();
    let st_stop = stop.clone();
    thread::spawn(move || {
        while !st_stop.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((mut client, _)) => {
                    let _ = client.set_nonblocking(false);
                    let stats_c = st_stats.clone();
                    thread::spawn(move || {
                        let mut hdr = [0u8; 2];
                        if client.read_exact(&mut hdr).is_err() || hdr[0] != 0x05 {
                            return;
                        }
                        let mut methods = vec![0u8; hdr[1] as usize];
                        if client.read_exact(&mut methods).is_err() {
                            return;
                        }
                        if client.write_all(&[0x05, 0x00]).is_err() {
                            return;
                        }
                        let mut req = [0u8; 4];
                        if client.read_exact(&mut req).is_err() || req[0] != 0x05 || req[1] != 0x01 {
                            return;
                        }
                        let host = match req[3] {
                            0x01 => {
                                let mut ip = [0u8; 4];
                                if client.read_exact(&mut ip).is_err() {
                                    return;
                                }
                                format!("{}.{}.{}.{}", ip[0], ip[1], ip[2], ip[3])
                            }
                            0x03 => {
                                let mut len = [0u8; 1];
                                if client.read_exact(&mut len).is_err() {
                                    return;
                                }
                                let mut name = vec![0u8; len[0] as usize];
                                if client.read_exact(&mut name).is_err() {
                                    return;
                                }
                                String::from_utf8_lossy(&name).to_string()
                            }
                            0x04 => {
                                let mut ip = [0u8; 16];
                                if client.read_exact(&mut ip).is_err() {
                                    return;
                                }
                                "::1".to_string()
                            }
                            _ => return,
                        };
                        let mut port_buf = [0u8; 2];
                        if client.read_exact(&mut port_buf).is_err() {
                            return;
                        }
                        let target_port = u16::from_be_bytes(port_buf);
                        stats_c.connections.fetch_add(1, Ordering::SeqCst);
                        stats_c
                            .targets
                            .lock()
                            .unwrap()
                            .push(format!("{}:{}", host, target_port));

                        let dial_addr = map_target(&host, target_port, origin_http, origin_https);
                        match TcpStream::connect(&dial_addr) {
                            Ok(upstream) => {
                                let _ = client.write_all(&[0x05, 0x00, 0x00, 0x01, 127, 0, 0, 1, 0, 0]);
                                relay_bidirectional(client, upstream);
                            }
                            Err(_) => {
                                let _ = client.write_all(&[0x05, 0x05, 0x00, 0x01, 0, 0, 0, 0, 0, 0]);
                            }
                        }
                    });
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });

    LocalProxy { port, stats, stop }
}

fn start_http_proxy(origin_http: u16, origin_https: u16) -> LocalProxy {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let stats = Arc::new(ProxyStats {
        connections: AtomicUsize::new(0),
        targets: Mutex::new(Vec::new()),
    });
    let stop = Arc::new(AtomicBool::new(false));

    let st_stats = stats.clone();
    let st_stop = stop.clone();
    thread::spawn(move || {
        while !st_stop.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((mut client, _)) => {
                    let _ = client.set_nonblocking(false);
                    let stats_c = st_stats.clone();
                    thread::spawn(move || {
                        let mut buf = Vec::new();
                        let mut tmp = [0u8; 4096];
                        let header_end = loop {
                            let n = match client.read(&mut tmp) {
                                Ok(0) | Err(_) => return,
                                Ok(n) => n,
                            };
                            buf.extend_from_slice(&tmp[..n]);
                            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                                break pos + 4;
                            }
                            if buf.len() > 65536 {
                                return;
                            }
                        };
                        let head = String::from_utf8_lossy(&buf[..header_end]);
                        let first_line = head.lines().next().unwrap_or("");
                        let parts: Vec<&str> = first_line.split_whitespace().collect();
                        if parts.len() < 2 {
                            return;
                        }
                        let method = parts[0];
                        let target = parts[1];
                        stats_c.connections.fetch_add(1, Ordering::SeqCst);
                        stats_c
                            .targets
                            .lock()
                            .unwrap()
                            .push(format!("{} {}", method, target));

                        if method.eq_ignore_ascii_case("CONNECT") {
                            let (host, tport) = target.split_once(':').unwrap_or((target, "443"));
                            let p: u16 = tport.parse().unwrap_or(443);
                            let dial = map_target(host, p, origin_http, origin_https);
                            if let Ok(upstream) = TcpStream::connect(&dial) {
                                let _ = client.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n");
                                if !buf[header_end..].is_empty() {
                                    let mut u = upstream.try_clone().unwrap();
                                    let _ = u.write_all(&buf[header_end..]);
                                }
                                relay_bidirectional(client, upstream);
                            }
                        } else {
                            // Absolute-form HTTP request: GET http://host:port/path HTTP/1.1
                            let stripped = target
                                .strip_prefix("http://")
                                .unwrap_or(target);
                            let (host_port, rest) = stripped
                                .split_once('/')
                                .map(|(h, r)| (h, format!("/{}", r)))
                                .unwrap_or((stripped, "/".to_string()));
                            let (host, p) = host_port
                                .split_once(':')
                                .map(|(h, p)| (h, p.parse::<u16>().unwrap_or(80)))
                                .unwrap_or((host_port, 80));
                            let dial = map_target(host, p, origin_http, origin_https);
                            if let Ok(mut upstream) = TcpStream::connect(&dial) {
                                let mut out = format!("{} {} HTTP/1.1\r\n", method, rest);
                                for line in head.lines().skip(1) {
                                    if line.is_empty() {
                                        continue;
                                    }
                                    if line.to_ascii_lowercase().starts_with("proxy-connection:") {
                                        continue;
                                    }
                                    out.push_str(line);
                                    out.push_str("\r\n");
                                }
                                out.push_str("Connection: close\r\n\r\n");
                                let _ = upstream.write_all(out.as_bytes());
                                let _ = upstream.write_all(&buf[header_end..]);
                                relay_bidirectional(client, upstream);
                            }
                        }
                    });
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });

    LocalProxy { port, stats, stop }
}

struct PacServer {
    port: u16,
    hits: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
}

impl Drop for PacServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

fn start_pac_server(socks_port: u16, http_port: u16) -> PacServer {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let hits = Arc::new(AtomicUsize::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let pac_body = format!(
        "function FindProxyForURL(url, host) {{\n  if (host === 'socks.test') return 'SOCKS5 127.0.0.1:{}';\n  if (host === 'http.test') return 'PROXY 127.0.0.1:{}';\n  return 'DIRECT';\n}}\n",
        socks_port, http_port
    );

    let h = hits.clone();
    let s = stop.clone();
    thread::spawn(move || {
        while !s.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    h.fetch_add(1, Ordering::SeqCst);
                    let mut buf = [0u8; 1024];
                    let _ = stream.read(&mut buf);
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/x-ns-proxy-autoconfig\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        pac_body.len(),
                        pac_body
                    );
                    let _ = stream.write_all(resp.as_bytes());
                    let _ = stream.flush();
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });

    PacServer { port, hits, stop }
}

fn unused_local_port() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    l.local_addr().unwrap().port()
}

// ---------------------------------------------------------------------------
// Helpers: WebView2 Probe Harness
// ---------------------------------------------------------------------------

struct ProbeSession {
    hwnd: HWND,
    env: ICoreWebView2Environment,
    controller: ICoreWebView2Controller,
    webview: ICoreWebView2,
    browser_pid: u32,
    exited: Arc<AtomicBool>,
}

impl ProbeSession {
    fn launch(
        udf: &Path,
        extra_args: &str,
        enable_extensions: bool,
    ) -> Result<Self, String> {
        let hwnd = create_hidden_window();
        let options = CoreWebView2EnvironmentOptions::default();
        unsafe {
            options.set_additional_browser_arguments(extra_args.to_string());
            if enable_extensions {
                options.set_are_browser_extensions_enabled(true);
            }
        }

        let env_res: Arc<Mutex<Option<Result<ICoreWebView2Environment, i32>>>> =
            Arc::new(Mutex::new(None));
        let env_res_c = env_res.clone();
        let handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(
            move |hr, env| {
                let val = match (hr, env) {
                    (Ok(()), Some(e)) => Ok(e),
                    (Err(e), _) => Err(e.code().0),
                    (Ok(()), None) => Err(-1),
                };
                *env_res_c.lock().unwrap() = Some(val);
                Ok(())
            },
        ));

        let udf_w = HSTRING::from(udf.to_string_lossy().as_ref());
        unsafe {
            let opt_iface: webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2EnvironmentOptions =
                options.into();
            CreateCoreWebView2EnvironmentWithOptions(
                PCWSTR::null(),
                &udf_w,
                &opt_iface,
                &handler,
            )
            .map_err(|e| format!("CreateCoreWebView2EnvironmentWithOptions err: 0x{:08X}", e.code().0 as u32))?;
        }

        if !pump_until(Duration::from_secs(20), || env_res.lock().unwrap().is_some()) {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            return Err("timeout waiting for CreateCoreWebView2EnvironmentWithOptions".into());
        }

        let env = match env_res.lock().unwrap().take().unwrap() {
            Ok(e) => e,
            Err(code) => {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                return Err(format!("env completed HRESULT=0x{:08X}", code as u32));
            }
        };

        let exited = Arc::new(AtomicBool::new(false));
        let exited_c = exited.clone();
        if let Ok(env5) = env.cast::<ICoreWebView2Environment5>() {
            let mut token = 0i64;
            let exit_handler = BrowserProcessExitedEventHandler::create(Box::new(move |_env, _args| {
                exited_c.store(true, Ordering::SeqCst);
                Ok(())
            }));
            unsafe {
                let _ = env5.add_BrowserProcessExited(&exit_handler, &mut token);
            }
        }

        let ctrl_res: Arc<Mutex<Option<Result<ICoreWebView2Controller, i32>>>> =
            Arc::new(Mutex::new(None));
        let ctrl_res_c = ctrl_res.clone();
        let ctrl_handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
            move |hr, ctrl| {
                let val = match (hr, ctrl) {
                    (Ok(()), Some(c)) => Ok(c),
                    (Err(e), _) => Err(e.code().0),
                    (Ok(()), None) => Err(-1),
                };
                *ctrl_res_c.lock().unwrap() = Some(val);
                Ok(())
            },
        ));
        unsafe {
            env.CreateCoreWebView2Controller(hwnd, &ctrl_handler)
                .map_err(|e| format!("CreateCoreWebView2Controller err: 0x{:08X}", e.code().0 as u32))?;
        }

        if !pump_until(Duration::from_secs(20), || ctrl_res.lock().unwrap().is_some()) {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            return Err("timeout waiting for CreateCoreWebView2Controller".into());
        }

        let controller = match ctrl_res.lock().unwrap().take().unwrap() {
            Ok(c) => c,
            Err(code) => {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                return Err(format!("controller completed HRESULT=0x{:08X}", code as u32));
            }
        };

        unsafe {
            let _ = controller.SetBounds(RECT {
                left: 0,
                top: 0,
                right: 800,
                bottom: 600,
            });
        }
        let webview = unsafe { controller.CoreWebView2().map_err(|e| e.to_string())? };
        let mut browser_pid = 0u32;
        unsafe {
            let _ = webview.BrowserProcessId(&mut browser_pid);
        }

        Ok(Self {
            hwnd,
            env,
            controller,
            webview,
            browser_pid,
            exited,
        })
    }

    fn navigate_wait(&self, url: &str, timeout: Duration) -> Result<(bool, i32), String> {
        let done: Arc<Mutex<Option<(bool, i32)>>> = Arc::new(Mutex::new(None));
        let done_c = done.clone();
        let mut token = 0i64;
        let handler = NavigationCompletedEventHandler::create(Box::new(
            move |_wv, args: Option<ICoreWebView2NavigationCompletedEventArgs>| {
                if let Some(a) = args {
                    unsafe {
                        let mut ok_b = BOOL(0);
                        let _ = a.IsSuccess(&mut ok_b);
                        let mut st = COREWEBVIEW2_WEB_ERROR_STATUS(0);
                        let _ = a.WebErrorStatus(&mut st);
                        *done_c.lock().unwrap() = Some((ok_b.as_bool(), st.0));
                    }
                } else {
                    *done_c.lock().unwrap() = Some((false, -1));
                }
                Ok(())
            },
        ));
        unsafe {
            self.webview
                .add_NavigationCompleted(&handler, &mut token)
                .map_err(|e| e.to_string())?;
            let url_w = HSTRING::from(url);
            self.webview.Navigate(&url_w).map_err(|e| e.to_string())?;
        }
        let finished = pump_until(timeout, || done.lock().unwrap().is_some());
        unsafe {
            let _ = self.webview.remove_NavigationCompleted(token);
        }
        if !finished {
            return Err(format!("navigation timeout for {}", url));
        }
        let out = done.lock().unwrap().take().unwrap();
        Ok(out)
    }

    fn eval_js(&self, script: &str) -> Result<String, String> {
        let done: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let done_c = done.clone();
        let handler = ExecuteScriptCompletedHandler::create(Box::new(move |_hr, res| {
            *done_c.lock().unwrap() = Some(res);
            Ok(())
        }));
        unsafe {
            let w = HSTRING::from(script);
            self.webview
                .ExecuteScript(&w, &handler)
                .map_err(|e| e.to_string())?;
        }
        if !pump_until(Duration::from_secs(10), || done.lock().unwrap().is_some()) {
            return Err("ExecuteScript timeout".into());
        }
        let out = done.lock().unwrap().take().unwrap();
        Ok(out)
    }

    fn close_and_wait_exit(self, timeout: Duration) -> (bool, u128) {
        let t0 = Instant::now();
        let exited = self.exited.clone();
        let hwnd = self.hwnd;
        unsafe {
            let _ = self.controller.Close();
        }
        let env = self.env;
        drop(self.webview);
        drop(self.controller);
        let ok = pump_until(timeout, || exited.load(Ordering::SeqCst));
        drop(env);
        let elapsed = t0.elapsed().as_millis();
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        pump_for(Duration::from_millis(50));
        (ok, elapsed)
    }
}

fn artifact_report_path() -> PathBuf {
    PathBuf::from(r"D:\autostack\plan-artifacts\auto-scape\plan-020\feasibility-report.json")
}

fn update_report(section: &str, data: Value) {
    let p = artifact_report_path();
    if let Some(parent) = p.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let mut root: BTreeMap<String, Value> = fs::read_to_string(&p)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    root.insert(section.to_string(), data);
    let _ = fs::write(&p, serde_json::to_string_pretty(&root).unwrap());
}

fn read_windows_system_proxy_registry() -> Value {
    let out = Command::new("reg")
        .args([
            "query",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings",
        ])
        .output();
    match out {
        Ok(o) => {
            let txt = String::from_utf8_lossy(&o.stdout);
            let mut proxy_enable = String::new();
            let mut proxy_server = String::new();
            let mut auto_config_url = String::new();
            for line in txt.lines() {
                let t = line.trim();
                if t.starts_with("ProxyEnable") {
                    proxy_enable = t.to_string();
                } else if t.starts_with("ProxyServer") {
                    proxy_server = t.to_string();
                } else if t.starts_with("AutoConfigURL") {
                    auto_config_url = t.to_string();
                }
            }
            json!({
                "queried": true,
                "proxy_enable": proxy_enable,
                "proxy_server": proxy_server,
                "auto_config_url": auto_config_url,
            })
        }
        Err(e) => json!({ "queried": false, "error": e.to_string() }),
    }
}

// ---------------------------------------------------------------------------
// V-01: Routing, Priority, System Proxy & Extension Proxy API
// ---------------------------------------------------------------------------

#[test]
fn v01_proxy_routing_and_priority() {
    let _com = ComGuard::new();
    let runtime_ver = webview2_runtime_version().expect("WebView2 Evergreen runtime must be installed");
    let origin = start_origin_server();
    let socks = start_socks5_proxy(origin.http_port, origin.https_port);
    let http_p = start_http_proxy(origin.http_port, origin.https_port);
    let pac = start_pac_server(socks.port, http_p.port);
    let sys_reg = read_windows_system_proxy_registry();

    let host_rules = concat!(
        "MAP origin.test 127.0.0.1,",
        "MAP socks.test 127.0.0.1,",
        "MAP http.test 127.0.0.1,",
        "MAP direct.test 127.0.0.1"
    );
    let common_tls_and_host = format!(
        "--host-resolver-rules=\"{}\" --ignore-certificate-errors-spki-list={}",
        host_rules, origin.spki_pin_b64
    );

    // 1. Direct control (--no-proxy-server)
    let udf_direct = TempDir::new().unwrap();
    let s_direct = ProbeSession::launch(
        udf_direct.path(),
        &format!("--no-proxy-server {}", common_tls_and_host),
        false,
    )
    .unwrap();
    let (ok_d, st_d) = s_direct
        .navigate_wait(&format!("https://origin.test:{}/ping?mode=direct", origin.https_port), Duration::from_secs(15))
        .unwrap();
    assert!(ok_d, "direct HTTPS failed status={}", st_d);
    assert_eq!(socks.stats.connections.load(Ordering::SeqCst), 0);
    assert_eq!(http_p.stats.connections.load(Ordering::SeqCst), 0);
    assert!(origin.state.https_hits.load(Ordering::SeqCst) >= 1);
    let _ = s_direct.close_and_wait_exit(Duration::from_secs(10));

    // 2. Named SOCKS5 proxy
    let udf_socks = TempDir::new().unwrap();
    let s_socks = ProbeSession::launch(
        udf_socks.path(),
        &format!(
            "--proxy-server=socks5://127.0.0.1:{} {}",
            socks.port, common_tls_and_host
        ),
        false,
    )
    .unwrap();
    let (ok_s1, st_s1) = s_socks
        .navigate_wait(&format!("http://origin.test:{}/ping?mode=socks_http", origin.http_port), Duration::from_secs(15))
        .unwrap();
    let (ok_s2, st_s2) = s_socks
        .navigate_wait(&format!("https://origin.test:{}/ping?mode=socks_https", origin.https_port), Duration::from_secs(15))
        .unwrap();
    assert!(ok_s1 && ok_s2, "SOCKS5 failed: http=({},{}), https=({},{})", ok_s1, st_s1, ok_s2, st_s2);
    let socks_hits = socks.stats.connections.load(Ordering::SeqCst);
    assert!(socks_hits >= 2, "expected >=2 SOCKS5 connections, got {}", socks_hits);
    let _ = s_socks.close_and_wait_exit(Duration::from_secs(10));

    // 3. Named HTTP proxy (HTTP + HTTPS CONNECT)
    let udf_http = TempDir::new().unwrap();
    let s_http = ProbeSession::launch(
        udf_http.path(),
        &format!(
            "--proxy-server=http://127.0.0.1:{} {}",
            http_p.port, common_tls_and_host
        ),
        false,
    )
    .unwrap();
    let (ok_h1, st_h1) = s_http
        .navigate_wait(&format!("http://origin.test:{}/ping?mode=http_plain", origin.http_port), Duration::from_secs(15))
        .unwrap();
    let (ok_h2, st_h2) = s_http
        .navigate_wait(&format!("https://origin.test:{}/ping?mode=http_connect", origin.https_port), Duration::from_secs(15))
        .unwrap();
    assert!(ok_h1 && ok_h2, "HTTP proxy failed: plain=({},{}), connect=({},{})", ok_h1, st_h1, ok_h2, st_h2);
    let http_hits = http_p.stats.connections.load(Ordering::SeqCst);
    assert!(http_hits >= 2, "expected >=2 HTTP proxy connections, got {}", http_hits);
    let _ = s_http.close_and_wait_exit(Duration::from_secs(10));

    // 4. PAC URL auto-switch (socks.test -> SOCKS5, http.test -> HTTP, direct.test -> DIRECT)
    let socks_before_pac = socks.stats.connections.load(Ordering::SeqCst);
    let http_before_pac = http_p.stats.connections.load(Ordering::SeqCst);
    let origin_https_before_pac = origin.state.https_hits.load(Ordering::SeqCst);

    let udf_pac = TempDir::new().unwrap();
    let s_pac = ProbeSession::launch(
        udf_pac.path(),
        &format!(
            "--proxy-pac-url=http://127.0.0.1:{}/proxy.pac {}",
            pac.port, common_tls_and_host
        ),
        false,
    )
    .unwrap();
    let (ok_p1, _) = s_pac
        .navigate_wait(&format!("https://socks.test:{}/pac-socks", origin.https_port), Duration::from_secs(15))
        .unwrap();
    let (ok_p2, _) = s_pac
        .navigate_wait(&format!("https://http.test:{}/pac-http", origin.https_port), Duration::from_secs(15))
        .unwrap();
    let (ok_p3, _) = s_pac
        .navigate_wait(&format!("https://direct.test:{}/pac-direct", origin.https_port), Duration::from_secs(15))
        .unwrap();
    assert!(ok_p1 && ok_p2 && ok_p3, "PAC navigations failed");
    let pac_socks_delta = socks.stats.connections.load(Ordering::SeqCst) - socks_before_pac;
    let pac_http_delta = http_p.stats.connections.load(Ordering::SeqCst) - http_before_pac;
    let pac_origin_delta = origin.state.https_hits.load(Ordering::SeqCst) - origin_https_before_pac;
    assert!(pac_socks_delta >= 1, "PAC did not route socks.test to SOCKS5");
    assert!(pac_http_delta >= 1, "PAC did not route http.test to HTTP proxy");
    assert!(pac_origin_delta >= 3, "PAC origin HTTPS hits unexpected: {}", pac_origin_delta);
    let _ = s_pac.close_and_wait_exit(Duration::from_secs(10));

    // 5. Priority test: --proxy-server + --proxy-pac-url together -> observe which wins
    let socks_before_prio = socks.stats.connections.load(Ordering::SeqCst);
    let http_before_prio = http_p.stats.connections.load(Ordering::SeqCst);
    let udf_prio = TempDir::new().unwrap();
    let s_prio = ProbeSession::launch(
        udf_prio.path(),
        &format!(
            "--proxy-server=http://127.0.0.1:{} --proxy-pac-url=http://127.0.0.1:{}/proxy.pac {}",
            http_p.port, pac.port, common_tls_and_host
        ),
        false,
    )
    .unwrap();
    let (ok_prio, _) = s_prio
        .navigate_wait(&format!("https://socks.test:{}/prio", origin.https_port), Duration::from_secs(15))
        .unwrap();
    assert!(ok_prio);
    let prio_socks_delta = socks.stats.connections.load(Ordering::SeqCst) - socks_before_prio;
    let prio_http_delta = http_p.stats.connections.load(Ordering::SeqCst) - http_before_prio;
    let priority_winner = if prio_http_delta > 0 && prio_socks_delta == 0 {
        "--proxy-server overrides --proxy-pac-url"
    } else if prio_socks_delta > 0 {
        "--proxy-pac-url overrides --proxy-server"
    } else {
        "neither"
    };
    let _ = s_prio.close_and_wait_exit(Duration::from_secs(10));

    // 6. Extension chrome.proxy API probe via ICoreWebView2Profile7::AddBrowserExtension
    let ext_dir = TempDir::new().unwrap();
    fs::write(
        ext_dir.path().join("manifest.json"),
        r#"{
  "manifest_version": 3,
  "name": "ProxyProbe",
  "version": "1.0",
  "permissions": ["proxy"],
  "background": { "service_worker": "bg.js" }
}"#,
    )
    .unwrap();
    fs::write(
        ext_dir.path().join("bg.js"),
        "console.log('chrome.proxy available:', typeof chrome !== 'undefined' && !!chrome.proxy);",
    )
    .unwrap();

    let udf_ext = TempDir::new().unwrap();
    let s_ext = ProbeSession::launch(udf_ext.path(), &common_tls_and_host, true).unwrap();
    let ext_result = unsafe {
        match s_ext.webview.cast::<webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_13>() {
            Ok(wv13) => match wv13.Profile() {
                Ok(prof) => match prof.cast::<ICoreWebView2Profile7>() {
                    Ok(prof7) => {
                        let done: Arc<Mutex<Option<(i32, Option<String>)>>> = Arc::new(Mutex::new(None));
                        let done_c = done.clone();
                        let h = ProfileAddBrowserExtensionCompletedHandler::create(Box::new(
                            move |hr, ext| {
                                let code = hr.err().map(|e| e.code().0).unwrap_or(0);
                                let id = ext.and_then(|e| {
                                    let mut id_ptr = PWSTR::null();
                                    if e.Id(&mut id_ptr).is_ok() && !id_ptr.is_null() {
                                        let s = id_ptr.to_string().ok();
                                        CoTaskMemFree(Some(id_ptr.0 as *const c_void));
                                        s
                                    } else {
                                        None
                                    }
                                });
                                *done_c.lock().unwrap() = Some((code, id));
                                Ok(())
                            },
                        ));
                        let path_w = HSTRING::from(ext_dir.path().to_string_lossy().as_ref());
                        let call_res = prof7.AddBrowserExtension(&path_w, &h);
                        if let Err(e) = call_res {
                            format!("AddBrowserExtension immediate Err 0x{:08X}", e.code().0 as u32)
                        } else if pump_until(Duration::from_secs(10), || done.lock().unwrap().is_some()) {
                            let (code, id) = done.lock().unwrap().take().unwrap();
                            format!("AddBrowserExtension callback hr=0x{:08X} id={:?}", code as u32, id)
                        } else {
                            "AddBrowserExtension callback timeout".into()
                        }
                    }
                    Err(e) => format!("ICoreWebView2Profile7 cast Err 0x{:08X}", e.code().0 as u32),
                },
                Err(e) => format!("Profile() Err 0x{:08X}", e.code().0 as u32),
            },
            Err(e) => format!("ICoreWebView2_13 cast Err 0x{:08X}", e.code().0 as u32),
        }
    };
    let _ = s_ext.close_and_wait_exit(Duration::from_secs(10));

    let report = json!({
        "webview2_runtime_version": runtime_ver,
        "system_proxy_registry": sys_reg,
        "direct_ok": ok_d,
        "socks5_connections": socks_hits,
        "http_proxy_connections": http_hits,
        "pac_fetches": pac.hits.load(Ordering::SeqCst),
        "pac_socks_delta": pac_socks_delta,
        "pac_http_delta": pac_http_delta,
        "priority_winner": priority_winner,
        "prio_socks_delta": prio_socks_delta,
        "prio_http_delta": prio_http_delta,
        "extension_proxy_probe": ext_result,
    });
    println!("V-01 REPORT: {}", serde_json::to_string_pretty(&report).unwrap());
    update_report("v01", report);
}

// ---------------------------------------------------------------------------
// V-02: Failure Modes (No Silent Fallback) & Loopback Exception
// ---------------------------------------------------------------------------

#[test]
fn v02_failure_modes_and_loopback_exception() {
    let _com = ComGuard::new();
    let origin = start_origin_server();
    let socks = start_socks5_proxy(origin.http_port, origin.https_port);
    let dead_port1 = unused_local_port();
    let dead_port2 = unused_local_port();
    let dead_pac_port = unused_local_port();

    let host_rules = "MAP origin.test 127.0.0.1";
    let tls_and_host = format!(
        "--host-resolver-rules=\"{}\" --ignore-certificate-errors-spki-list={}",
        host_rules, origin.spki_pin_b64
    );

    // 1. Dead SOCKS5 proxy -> must fail, 0 origin hits
    let udf1 = TempDir::new().unwrap();
    let s1 = ProbeSession::launch(
        udf1.path(),
        &format!("--proxy-server=socks5://127.0.0.1:{} {}", dead_port1, tls_and_host),
        false,
    )
    .unwrap();
    let (ok_dead_socks, st_dead_socks) = s1
        .navigate_wait(&format!("https://origin.test:{}/dead-socks", origin.https_port), Duration::from_secs(15))
        .unwrap();
    assert!(!ok_dead_socks, "dead SOCKS5 unexpectedly succeeded!");
    assert_eq!(origin.state.https_hits.load(Ordering::SeqCst), 0, "dead SOCKS5 leaked direct!");
    let _ = s1.close_and_wait_exit(Duration::from_secs(10));

    // 2. Dead HTTP proxy -> must fail, 0 origin hits
    let udf2 = TempDir::new().unwrap();
    let s2 = ProbeSession::launch(
        udf2.path(),
        &format!("--proxy-server=http://127.0.0.1:{} {}", dead_port2, tls_and_host),
        false,
    )
    .unwrap();
    let (ok_dead_http, st_dead_http) = s2
        .navigate_wait(&format!("https://origin.test:{}/dead-http", origin.https_port), Duration::from_secs(15))
        .unwrap();
    assert!(!ok_dead_http, "dead HTTP proxy unexpectedly succeeded!");
    assert_eq!(origin.state.https_hits.load(Ordering::SeqCst), 0, "dead HTTP proxy leaked direct!");
    let _ = s2.close_and_wait_exit(Duration::from_secs(10));

    // 3. Unreachable PAC URL -> measure Chromium fallback behavior
    let udf3 = TempDir::new().unwrap();
    let s3 = ProbeSession::launch(
        udf3.path(),
        &format!("--proxy-pac-url=http://127.0.0.1:{}/missing.pac {}", dead_pac_port, tls_and_host),
        false,
    )
    .unwrap();
    let (ok_dead_pac, st_dead_pac) = s3
        .navigate_wait(&format!("https://origin.test:{}/dead-pac", origin.https_port), Duration::from_secs(15))
        .unwrap();
    let dead_pac_origin_hits = origin.state.https_hits.load(Ordering::SeqCst);
    let _ = s3.close_and_wait_exit(Duration::from_secs(10));

    // 4. Loopback behavior: 127.0.0.1 without vs with --proxy-bypass-list=<-loopback>
    let udf4 = TempDir::new().unwrap();
    let s4 = ProbeSession::launch(
        udf4.path(),
        &format!("--proxy-server=socks5://127.0.0.1:{} --ignore-certificate-errors-spki-list={}", socks.port, origin.spki_pin_b64),
        false,
    )
    .unwrap();
    let (ok_lb_default, _) = s4
        .navigate_wait(&format!("https://127.0.0.1:{}/lb-default", origin.https_port), Duration::from_secs(15))
        .unwrap();
    let socks_hits_lb_default = socks.stats.connections.load(Ordering::SeqCst);
    let _ = s4.close_and_wait_exit(Duration::from_secs(10));

    let udf5 = TempDir::new().unwrap();
    let s5 = ProbeSession::launch(
        udf5.path(),
        &format!(
            "--proxy-server=socks5://127.0.0.1:{} --proxy-bypass-list=<-loopback> --ignore-certificate-errors-spki-list={}",
            socks.port, origin.spki_pin_b64
        ),
        false,
    )
    .unwrap();
    let (ok_lb_optin, _) = s5
        .navigate_wait(&format!("https://127.0.0.1:{}/lb-optin", origin.https_port), Duration::from_secs(15))
        .unwrap();
    let socks_hits_lb_optin_delta = socks.stats.connections.load(Ordering::SeqCst) - socks_hits_lb_default;
    let _ = s5.close_and_wait_exit(Duration::from_secs(10));

    let report = json!({
        "dead_socks5": { "ok": ok_dead_socks, "web_error_status": st_dead_socks, "direct_leak_hits": 0 },
        "dead_http": { "ok": ok_dead_http, "web_error_status": st_dead_http, "direct_leak_hits": 0 },
        "dead_pac": { "ok": ok_dead_pac, "web_error_status": st_dead_pac, "direct_fallback_hits": dead_pac_origin_hits },
        "loopback_127_default": { "ok": ok_lb_default, "socks_hits": socks_hits_lb_default },
        "loopback_127_with_minus_loopback": { "ok": ok_lb_optin, "socks_hits_delta": socks_hits_lb_optin_delta },
    });
    println!("V-02 REPORT: {}", serde_json::to_string_pretty(&report).unwrap());
    update_report("v02", report);
}

// ---------------------------------------------------------------------------
// V-03: Same-UDF Login Persistence, Second-Holder Conflict & Teardown Rebuild
// ---------------------------------------------------------------------------

#[test]
fn v03_same_udf_persistence_and_teardown() {
    let _com = ComGuard::new();
    let origin = start_origin_server();
    let socks = start_socks5_proxy(origin.http_port, origin.https_port);
    let http_p = start_http_proxy(origin.http_port, origin.https_port);
    let udf = TempDir::new().unwrap();

    let common = format!(
        "--host-resolver-rules=\"MAP origin.test 127.0.0.1\" --ignore-certificate-errors-spki-list={}",
        origin.spki_pin_b64
    );

    // 1. Env 1 on UDF with SOCKS5 -> set cookie
    let s1 = ProbeSession::launch(
        udf.path(),
        &format!("--proxy-server=socks5://127.0.0.1:{} {}", socks.port, common),
        false,
    )
    .unwrap();
    let pid1 = s1.browser_pid;
    let (ok_set, _) = s1
        .navigate_wait(&format!("https://origin.test:{}/set-cookie", origin.https_port), Duration::from_secs(15))
        .unwrap();
    assert!(ok_set);
    let cookie_s1 = s1.eval_js("document.cookie").unwrap();
    assert!(cookie_s1.contains("autoscape_persist=v03_ok"), "cookie not set in s1: {}", cookie_s1);

    // 2. Concurrent second holder on SAME UDF with DIFFERENT proxy args -> record error!
    let second_holder_result = match ProbeSession::launch(
        udf.path(),
        &format!("--proxy-server=http://127.0.0.1:{} {}", http_p.port, common),
        false,
    ) {
        Ok(s2_unexpected) => {
            let pid2 = s2_unexpected.browser_pid;
            let _ = s2_unexpected.close_and_wait_exit(Duration::from_secs(5));
            format!("unexpected_ok pid={}", pid2)
        }
        Err(e) => e,
    };

    // 3. Close Env 1 and wait for BrowserProcessExited
    let (exited_ok, teardown_ms) = s1.close_and_wait_exit(Duration::from_secs(15));
    assert!(exited_ok, "BrowserProcessExited did not fire within 15s");

    // 4. Rebuild Env 3 on SAME UDF with HTTP proxy -> cookie persists & traffic routes via HTTP proxy
    let http_before = http_p.stats.connections.load(Ordering::SeqCst);
    let socks_before = socks.stats.connections.load(Ordering::SeqCst);
    let s3 = ProbeSession::launch(
        udf.path(),
        &format!("--proxy-server=http://127.0.0.1:{} {}", http_p.port, common),
        false,
    )
    .unwrap();
    let pid3 = s3.browser_pid;
    let (ok_chk, _) = s3
        .navigate_wait(&format!("https://origin.test:{}/check-cookie", origin.https_port), Duration::from_secs(15))
        .unwrap();
    assert!(ok_chk);
    let body_chk = s3.eval_js("document.body.innerText").unwrap();
    assert!(
        body_chk.contains("autoscape_persist=v03_ok"),
        "cookie did NOT persist across UDF rebuild: {}",
        body_chk
    );
    let http_delta = http_p.stats.connections.load(Ordering::SeqCst) - http_before;
    let socks_delta = socks.stats.connections.load(Ordering::SeqCst) - socks_before;
    assert!(http_delta >= 1, "rebuilt UDF did not route via new HTTP proxy");
    assert_eq!(socks_delta, 0, "rebuilt UDF still hit old SOCKS5 proxy!");
    let _ = s3.close_and_wait_exit(Duration::from_secs(10));

    let report = json!({
        "pid1": pid1,
        "pid3": pid3,
        "second_holder_different_proxy_result": second_holder_result,
        "browser_process_exited_ok": exited_ok,
        "teardown_ms": teardown_ms,
        "cookie_persisted_in_env3": true,
        "env3_http_proxy_delta": http_delta,
        "env3_socks5_delta": socks_delta,
    });
    println!("V-03 REPORT: {}", serde_json::to_string_pretty(&report).unwrap());
    update_report("v03", report);
}

// ---------------------------------------------------------------------------
// V-04: Downstream Download Attribution under Active Proxy
// ---------------------------------------------------------------------------

#[test]
fn v04_download_attribution() {
    let _com = ComGuard::new();
    let origin = start_origin_server();
    let socks = start_socks5_proxy(origin.http_port, origin.https_port);
    let http_p = start_http_proxy(origin.http_port, origin.https_port);
    let pac = start_pac_server(socks.port, http_p.port);

    let udf = TempDir::new().unwrap();
    let dl_dir = TempDir::new().unwrap();
    let dest_path = dl_dir.path().join("probe-payload.bin");
    let dest_str = dest_path.to_string_lossy().to_string();

    let s = ProbeSession::launch(
        udf.path(),
        &format!(
            "--proxy-pac-url=http://127.0.0.1:{}/proxy.pac --host-resolver-rules=\"MAP http.test 127.0.0.1\" --ignore-certificate-errors-spki-list={}",
            pac.port, origin.spki_pin_b64
        ),
        false,
    )
    .unwrap();

    let dl_done = Arc::new(AtomicBool::new(false));
    let dl_ok = Arc::new(AtomicBool::new(false));
    let dl_done_c = dl_done.clone();
    let dl_ok_c = dl_ok.clone();
    let dest_c = dest_str.clone();

    let mut token = 0i64;
    let dl_handler = DownloadStartingEventHandler::create(Box::new(move |_wv, args| {
        if let Some(a) = args {
            unsafe {
                let p_w = HSTRING::from(dest_c.as_str());
                let _ = a.SetResultFilePath(&p_w);
                let _ = a.SetHandled(true);
                if let Ok(op) = a.DownloadOperation() {
                    let done2 = dl_done_c.clone();
                    let ok2 = dl_ok_c.clone();
                    let mut st_tok = 0i64;
                    let st_h = StateChangedEventHandler::create(Box::new(
                        move |sender: Option<ICoreWebView2DownloadOperation>, _unk| {
                            if let Some(op) = sender {
                                let mut st = COREWEBVIEW2_DOWNLOAD_STATE(0);
                                if op.State(&mut st).is_ok() {
                                    if st == COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED {
                                        ok2.store(true, Ordering::SeqCst);
                                        done2.store(true, Ordering::SeqCst);
                                    } else if st == COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED {
                                        ok2.store(false, Ordering::SeqCst);
                                        done2.store(true, Ordering::SeqCst);
                                    }
                                }
                            }
                            Ok(())
                        },
                    ));
                    let _ = op.add_StateChanged(&st_h, &mut st_tok);
                }
            }
        }
        Ok(())
    }));

    unsafe {
        let wv4: ICoreWebView2_4 = s.webview.cast().unwrap();
        wv4.add_DownloadStarting(&dl_handler, &mut token).unwrap();
        let url_w = HSTRING::from(format!("https://http.test:{}/download.bin", origin.https_port));
        s.webview.Navigate(&url_w).unwrap();
    }

    assert!(
        pump_until(Duration::from_secs(20), || dl_done.load(Ordering::SeqCst)),
        "download did not finish in 20s"
    );
    assert!(dl_ok.load(Ordering::SeqCst), "download interrupted");
    let got_bytes = fs::read(&dest_path).expect("downloaded file missing");
    assert_eq!(got_bytes, origin.state.download_bytes);
    let http_dl_hits = http_p.stats.connections.load(Ordering::SeqCst);
    assert!(http_dl_hits >= 1, "download did not route through PAC-selected HTTP proxy");
    let _ = s.close_and_wait_exit(Duration::from_secs(10));

    let report = json!({
        "download_completed": true,
        "bytes_matched": got_bytes.len(),
        "http_proxy_connections": http_dl_hits,
        "socks5_connections": socks.stats.connections.load(Ordering::SeqCst),
    });
    println!("V-04 REPORT: {}", serde_json::to_string_pretty(&report).unwrap());
    update_report("v04", report);
}
