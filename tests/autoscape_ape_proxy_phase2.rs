use auto_ape::av::compile_text_str_abc;
use auto_ape::store::pack_apepkg;
use auto_ape::{EditorTabExecConfig, TabInstanceStatus};
use auto_scape::browser_shell::AutoscapeHost;
use auto_scape::proxy_manager::{
    compile_pac_script, validate_proxy_config, ProxyConfig, ProxyEndpoint, ProxyPolicyOwner,
    ProxyRule, ProxyScheme, ProxyTarget,
};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::time::{Duration, Instant};
use tempfile::TempDir;

fn build_apepkg(
    dir: &Path,
    name: &str,
    pac_atom: &str,
    payload_file: &str,
    payload_bytes: &[u8],
) -> std::path::PathBuf {
    let dec = dir.join(format!("{name}.pac.at"));
    let pay_dir = dir.join(format!("{name}_payload"));
    fs::create_dir_all(&pay_dir).unwrap();
    fs::write(&dec, pac_atom).unwrap();
    fs::write(pay_dir.join(payload_file), payload_bytes).unwrap();
    let apkg = dir.join(format!("{name}.apepkg"));
    pack_apepkg(&dec, &pay_dir, &apkg).unwrap();
    apkg
}

fn wait_for_ape_commits(host: &mut AutoscapeHost, expected: usize) -> usize {
    let mut total = 0usize;
    let deadline = Instant::now() + Duration::from_secs(5);
    while total < expected && Instant::now() < deadline {
        total += host.poll_ape_updates();
        if total < expected {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    total
}

fn http_get_raw(url: &str) -> String {
    let rest = url.strip_prefix("http://").unwrap();
    let (host_port, path) = rest
        .split_once('/')
        .map(|(h, p)| (h, format!("/{p}")))
        .unwrap_or((rest, "/".to_string()));
    let mut stream = TcpStream::connect(host_port).unwrap();
    let req = format!("GET {path} HTTP/1.1\r\nHost: {host_port}\r\nConnection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).unwrap();
    let mut buf = String::new();
    stream.read_to_string(&mut buf).unwrap();
    buf
}

fn proxy_switcher_source(socks_port: u16, http_port: u16) -> Vec<u8> {
    format!(
        r#"fn main(input str) str {{
    if input.contains("\"action\":\"hang\"") {{
        while true {{}}
    }}
    if input.contains("\"action\":\"emit_invalid\"") {{
        return "{{\"title\":\"Bad Proxy\",\"view\":{{\"kind\":\"text\",\"value\":\"bad\"}},\"host_action\":{{\"type\":\"browser.proxy.apply\",\"config\":{{\"mode\":\"fixed\",\"endpoint\":{{\"scheme\":\"socks5\",\"host\":\"127.0.0.1;evil\",\"port\":0}},\"bypass_list\":[]}}}}}}"
    }}
    if input.contains("\"action\":\"switch_socks5\"") {{
        return "{{\"title\":\"Proxy: SOCKS5\",\"view\":{{\"kind\":\"text\",\"value\":\"socks5:{socks_port}\"}},\"host_action\":{{\"type\":\"browser.proxy.apply\",\"config\":{{\"mode\":\"fixed\",\"endpoint\":{{\"scheme\":\"socks5\",\"host\":\"127.0.0.1\",\"port\":{socks_port}}},\"bypass_list\":[]}}}}}}"
    }}
    if input.contains("\"action\":\"switch_autoswitch\"") {{
        return "{{\"title\":\"Proxy: AutoSwitch\",\"view\":{{\"kind\":\"text\",\"value\":\"autoswitch\"}},\"host_action\":{{\"type\":\"browser.proxy.apply\",\"config\":{{\"mode\":\"auto_switch\",\"rules\":[{{\"pattern\":\"socks.test\",\"target\":{{\"kind\":\"fixed\",\"scheme\":\"socks5\",\"host\":\"127.0.0.1\",\"port\":{socks_port}}}}},{{\"pattern\":\"http.test\",\"target\":{{\"kind\":\"fixed\",\"scheme\":\"http\",\"host\":\"127.0.0.1\",\"port\":{http_port}}}}}],\"fallback\":{{\"kind\":\"direct\"}}}}}}}}"
    }}
    if input.contains("\"action\":\"switch_direct\"") {{
        return "{{\"title\":\"Proxy: Direct\",\"view\":{{\"kind\":\"text\",\"value\":\"direct\"}},\"host_action\":{{\"type\":\"browser.proxy.apply\",\"config\":{{\"mode\":\"direct\"}}}}}}"
    }}
    return "{{\"title\":\"Proxy Switcher\",\"view\":{{\"kind\":\"text\",\"value\":\"ready\"}}}}"
}}"#
    )
    .into_bytes()
}

fn proxy_switcher_pac(id: &str, perms: &str) -> String {
    format!(
        r#"{{
  schema: "ape.plugin/v2"
  id: "{id}"
  version: "1.0.0"
  host: "autoscape"
  permissions: {perms}
  contributes: [
    {{ id: "proxy-tab", point: "ui.editor_tab/v1", payload: "abc", file: "proxy.abc" }}
  ]
}}"#
    )
}

#[test]
fn p022_v01_builtin_proxy_pac_validation_and_persistence() {
    let root = TempDir::new().unwrap();
    let cfg = TempDir::new().unwrap();

    // Validation rejects injection & bad ports
    assert!(validate_proxy_config(&ProxyConfig::Fixed {
        endpoint: ProxyEndpoint {
            scheme: ProxyScheme::Socks5,
            host: "127.0.0.1;evil".into(),
            port: 1080,
        },
        bypass_list: vec![],
    })
    .is_err());
    assert!(validate_proxy_config(&ProxyConfig::Fixed {
        endpoint: ProxyEndpoint {
            scheme: ProxyScheme::Http,
            host: "127.0.0.1".into(),
            port: 0,
        },
        bypass_list: vec![],
    })
    .is_err());
    assert!(compile_pac_script(
        &[ProxyRule {
            pattern: "foo.test'); alert(1); //".into(),
            target: ProxyTarget::Direct,
        }],
        &ProxyTarget::Direct,
    )
    .is_err());

    {
        let mut host =
            AutoscapeHost::with_roots(root.path().to_path_buf(), cfg.path().to_path_buf());
        assert_eq!(
            host.proxy_manager().active_policy(),
            &auto_scape::proxy_manager::default_proxy_config()
        );
        assert_eq!(
            host.proxy_manager().webview2_proxy_args(),
            vec![
                "--proxy-server=socks5://127.0.0.1:10808".to_string(),
                "--proxy-bypass-list=localhost;127.0.0.1".to_string(),
            ]
        );

        host.set_builtin_proxy(ProxyConfig::Direct).unwrap();
        assert_eq!(
            host.proxy_manager().webview2_proxy_args(),
            vec!["--no-proxy-server".to_string()]
        );

        let auto_cfg = ProxyConfig::AutoSwitch {
            rules: vec![
                ProxyRule {
                    pattern: "socks.test".into(),
                    target: ProxyTarget::Fixed(ProxyEndpoint {
                        scheme: ProxyScheme::Socks5,
                        host: "127.0.0.1".into(),
                        port: 10808,
                    }),
                },
                ProxyRule {
                    pattern: "*.corp.internal".into(),
                    target: ProxyTarget::Fixed(ProxyEndpoint {
                        scheme: ProxyScheme::Http,
                        host: "127.0.0.1".into(),
                        port: 8080,
                    }),
                },
            ],
            fallback: ProxyTarget::Direct,
        };
        host.set_builtin_proxy(auto_cfg.clone()).unwrap();
        let args = host.proxy_manager().webview2_proxy_args();
        assert_eq!(args.len(), 1);
        assert!(args[0].starts_with("--proxy-pac-url=http://127.0.0.1:"));

        let pac_url = host.proxy_manager().pac_url().unwrap();
        let resp = http_get_raw(&pac_url);
        assert!(resp.contains("200 OK"), "unexpected PAC response: {resp}");
        assert!(resp.contains("SOCKS5 127.0.0.1:10808"));
        assert!(resp.contains("h.endsWith('.corp.internal')"));
    }

    // Reopen host with same config_root -> AutoSwitch persists from proxy.json
    let host2 = AutoscapeHost::with_roots(root.path().to_path_buf(), cfg.path().to_path_buf());
    assert!(matches!(
        host2.proxy_manager().active_policy(),
        ProxyConfig::AutoSwitch { .. }
    ));
    assert!(host2.proxy_manager().pac_url().is_some());
}

#[test]
fn p022_v02_browser_proxy_permission_gate() {
    let root = TempDir::new().unwrap();
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(root.path().to_path_buf(), cfg.path().to_path_buf());
    host.set_builtin_proxy(ProxyConfig::Direct).unwrap();

    // Plugin does NOT declare "browser.proxy"
    let abc = compile_text_str_abc(&proxy_switcher_source(1080, 8080)).unwrap();
    let pkg = build_apepkg(
        root.path(),
        "no_proxy_perm",
        &proxy_switcher_pac("acme.no-proxy", r#"["ui.render", "code.abc"]"#),
        "proxy.abc",
        &abc,
    );
    host.ape_host_mut().install_package(&pkg).unwrap();

    let (_idx, tid) = host
        .open_ape_tool_tab("acme.no-proxy", "proxy", serde_json::json!({}))
        .unwrap();
    host.dispatch_ape_tab_event(&tid, "switch_socks5", serde_json::json!({}))
        .unwrap();
    assert_eq!(wait_for_ape_commits(&mut host, 1), 1);

    // Must be refused; active policy remains Builtin Direct
    assert_eq!(host.proxy_manager().active_policy(), &ProxyConfig::Direct);
    assert_eq!(host.proxy_manager().owner(), &ProxyPolicyOwner::Builtin);
    let last_audit = host.proxy_manager().audit_log().last().unwrap();
    assert!(!last_audit.accepted);
    assert!(last_audit.reason.contains("missing capability browser.proxy"));
}

#[test]
fn p022_v03_ape_proxy_plugin_policy_fault_retention_and_revoke_revert() {
    let root = TempDir::new().unwrap();
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(root.path().to_path_buf(), cfg.path().to_path_buf());
    host.ape_host_mut().set_exec_config(EditorTabExecConfig {
        max_steps: 20_000,
        max_frames: 32,
        max_slot_bytes: 2 * 1024 * 1024,
        wall_ms: 80,
    });
    host.set_builtin_proxy(ProxyConfig::Direct).unwrap();

    let abc = compile_text_str_abc(&proxy_switcher_source(10808, 8081)).unwrap();
    let pkg = build_apepkg(
        root.path(),
        "proxy_switcher",
        &proxy_switcher_pac(
            "autoscape.proxy-switcher",
            r#"["ui.render", "code.abc", "storage.plugin", "browser.proxy"]"#,
        ),
        "proxy.abc",
        &abc,
    );
    host.ape_host_mut().install_package(&pkg).unwrap();

    let (_idx, tid) = host
        .open_ape_tool_tab("autoscape.proxy-switcher", "proxy", serde_json::json!({}))
        .unwrap();

    // 1. Switch to SOCKS5 via APE plugin
    host.dispatch_ape_tab_event(&tid, "switch_socks5", serde_json::json!({}))
        .unwrap();
    assert_eq!(wait_for_ape_commits(&mut host, 1), 1);
    let snap = host.ape_host().tab_snapshot(&tid).unwrap();
    assert_eq!(
        snap.status,
        TabInstanceStatus::Active,
        "tab faulted: {:?}, audit={:?}",
        snap,
        host.proxy_manager().audit_log()
    );
    assert_eq!(
        host.proxy_manager().owner(),
        &ProxyPolicyOwner::ApePlugin("autoscape.proxy-switcher".into()),
        "snap={:?}, audit={:?}",
        snap,
        host.proxy_manager().audit_log()
    );
    assert_eq!(
        host.proxy_manager().webview2_proxy_args(),
        vec!["--proxy-server=socks5://127.0.0.1:10808".to_string()]
    );

    // 2. Switch to AutoSwitch via APE plugin
    host.dispatch_ape_tab_event(&tid, "switch_autoswitch", serde_json::json!({}))
        .unwrap();
    assert_eq!(wait_for_ape_commits(&mut host, 1), 1);
    assert!(matches!(
        host.proxy_manager().active_policy(),
        ProxyConfig::AutoSwitch { .. }
    ));
    let last_good_pac_url = host.proxy_manager().pac_url().unwrap();

    // 3. Invalid config emitted by plugin -> rejected; AutoSwitch policy remains intact!
    host.dispatch_ape_tab_event(&tid, "emit_invalid", serde_json::json!({}))
        .unwrap();
    assert_eq!(wait_for_ape_commits(&mut host, 1), 1);
    assert_eq!(
        host.proxy_manager().pac_url().as_deref(),
        Some(last_good_pac_url.as_str())
    );
    assert!(!host.proxy_manager().audit_log().last().unwrap().accepted);

    // 4. Infinite loop -> tab faults retaining last_good_view, network policy stays intact!
    host.dispatch_ape_tab_event(&tid, "hang", serde_json::json!({}))
        .unwrap();
    assert_eq!(wait_for_ape_commits(&mut host, 1), 1);
    assert_eq!(
        host.ape_host().tab_snapshot(&tid).unwrap().status,
        TabInstanceStatus::Faulted
    );
    assert!(matches!(
        host.proxy_manager().active_policy(),
        ProxyConfig::AutoSwitch { .. }
    ));

    // 5. Revoke plugin -> reverts proxy back to Builtin Direct!
    host.revoke_ape_plugin("autoscape.proxy-switcher").unwrap();
    assert_eq!(host.proxy_manager().owner(), &ProxyPolicyOwner::Builtin);
    assert_eq!(host.proxy_manager().active_policy(), &ProxyConfig::Direct);
}

#[cfg(target_os = "windows")]
#[test]
fn p022_v04_windows_webview2_e2e_driven_by_ape_proxy_plugin() {
    use base64::engine::general_purpose::STANDARD as BASE64;
    use base64::Engine as _;
    use rcgen::{CertificateParams, DistinguishedName, KeyPair, SanType};
    use rustls::pki_types::PrivatePkcs8KeyDer;
    use rustls::{ServerConfig, ServerConnection, StreamOwned};
    use sha2::{Digest, Sha256};
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread;
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        CreateCoreWebView2EnvironmentWithOptions, ICoreWebView2, ICoreWebView2Controller,
        ICoreWebView2Environment, ICoreWebView2Environment5,
        ICoreWebView2NavigationCompletedEventArgs,
    };
    use webview2_com::{
        BrowserProcessExitedEventHandler, CoreWebView2EnvironmentOptions,
        CreateCoreWebView2ControllerCompletedHandler,
        CreateCoreWebView2EnvironmentCompletedHandler, ExecuteScriptCompletedHandler,
        NavigationCompletedEventHandler,
    };
    use windows::core::{w, Interface, BOOL, HSTRING, PCWSTR};
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, PeekMessageW,
        RegisterClassW, TranslateMessage, CW_USEDEFAULT, MSG, PM_REMOVE, WINDOW_EX_STYLE,
        WNDCLASSW, WS_OVERLAPPEDWINDOW,
    };

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wp: WPARAM,
        lp: LPARAM,
    ) -> LRESULT {
        DefWindowProcW(hwnd, msg, wp, lp)
    }

    fn pump_until(timeout: Duration, mut cond: impl FnMut() -> bool) -> bool {
        let t0 = Instant::now();
        unsafe {
            let mut msg = MSG::default();
            while t0.elapsed() < timeout {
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

    fn spki_pin_from_cert_der(cert_der: &[u8]) -> String {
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
        i += 1;
        let _ = read_len(cert_der, &mut i);
        i += 1;
        let _ = read_len(cert_der, &mut i);
        if cert_der[i] == 0xa0 {
            skip_tlv(cert_der, &mut i);
        }
        for _ in 0..5 {
            skip_tlv(cert_der, &mut i);
        }
        let s = i;
        skip_tlv(cert_der, &mut i);
        BASE64.encode(Sha256::digest(&cert_der[s..i]))
    }

    fn relay(mut a: TcpStream, mut b: TcpStream) {
        let _ = a.set_nonblocking(false);
        let _ = b.set_nonblocking(false);
        let (Ok(mut a2), Ok(mut b2)) = (a.try_clone(), b.try_clone()) else {
            return;
        };
        let t = thread::spawn(move || {
            let _ = std::io::copy(&mut a, &mut b2);
            let _ = b2.shutdown(std::net::Shutdown::Write);
        });
        let _ = std::io::copy(&mut b, &mut a2);
        let _ = a2.shutdown(std::net::Shutdown::Write);
        let _ = t.join();
    }

    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }

    // 1. Start Origin HTTPS server
    let _ = rustls::crypto::ring::default_provider().install_default();
    let mut params = CertificateParams::default();
    params.distinguished_name = DistinguishedName::new();
    params.subject_alt_names = vec![
        SanType::DnsName("socks.test".try_into().unwrap()),
        SanType::DnsName("http.test".try_into().unwrap()),
        SanType::DnsName("direct.test".try_into().unwrap()),
    ];
    let kp = KeyPair::generate().unwrap();
    let cert = params.self_signed(&kp).unwrap();
    let spki_pin = spki_pin_from_cert_der(cert.der().as_ref());
    let tls_cfg = Arc::new(
        ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(
                vec![cert.der().clone()],
                PrivatePkcs8KeyDer::from(kp.serialize_der()).into(),
            )
            .unwrap(),
    );
    let origin_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    origin_listener.set_nonblocking(true).unwrap();
    let origin_port = origin_listener.local_addr().unwrap().port();
    let origin_hits = Arc::new(AtomicUsize::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    {
        let oh = origin_hits.clone();
        let st = stop.clone();
        let cfg = tls_cfg.clone();
        thread::spawn(move || {
            while !st.load(Ordering::Relaxed) {
                match origin_listener.accept() {
                    Ok((stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let oh2 = oh.clone();
                        let cfg2 = cfg.clone();
                        thread::spawn(move || {
                            if let Ok(conn) = ServerConnection::new(cfg2) {
                                let mut tls = StreamOwned::new(conn, stream);
                                let mut r = BufReader::new(&mut tls);
                                let mut req_line = String::new();
                                if r.read_line(&mut req_line).unwrap_or(0) == 0 {
                                    return;
                                }
                                let path = req_line.split_whitespace().nth(1).unwrap_or("/");
                                let mut cookie = String::new();
                                loop {
                                    let mut line = String::new();
                                    if r.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
                                        break;
                                    }
                                    if let Some((k, v)) = line.trim().split_once(':') {
                                        if k.eq_ignore_ascii_case("cookie") {
                                            cookie = v.trim().to_string();
                                        }
                                    }
                                }
                                oh2.fetch_add(1, Ordering::SeqCst);
                                let resp = if path.starts_with("/set") {
                                    let b = r#"{"ok":true}"#;
                                    format!(
                                        "HTTP/1.1 200 OK\r\nSet-Cookie: p022=ape_proxy; Path=/; Max-Age=3600\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                        b.len(),
                                        b
                                    )
                                } else {
                                    let b = format!(r#"{{"cookie":"{cookie}"}}"#);
                                    format!(
                                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                        b.len(),
                                        b
                                    )
                                };
                                let _ = tls.write_all(resp.as_bytes());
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
    }

    // 2. Start SOCKS5 & HTTP CONNECT proxies
    let socks_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    socks_listener.set_nonblocking(true).unwrap();
    let socks_port = socks_listener.local_addr().unwrap().port();
    let socks_hits = Arc::new(AtomicUsize::new(0));
    {
        let sh = socks_hits.clone();
        let st = stop.clone();
        thread::spawn(move || {
            while !st.load(Ordering::Relaxed) {
                match socks_listener.accept() {
                    Ok((mut c, _)) => {
                        let _ = c.set_nonblocking(false);
                        let sh2 = sh.clone();
                        thread::spawn(move || {
                            let mut h = [0u8; 2];
                            if c.read_exact(&mut h).is_err() || h[0] != 5 {
                                return;
                            }
                            let mut m = vec![0u8; h[1] as usize];
                            if c.read_exact(&mut m).is_err() || c.write_all(&[5, 0]).is_err() {
                                return;
                            }
                            let mut req = [0u8; 4];
                            if c.read_exact(&mut req).is_err() {
                                return;
                            }
                            match req[3] {
                                1 => {
                                    let mut b = [0u8; 4];
                                    let _ = c.read_exact(&mut b);
                                }
                                3 => {
                                    let mut l = [0u8; 1];
                                    if c.read_exact(&mut l).is_err() {
                                        return;
                                    }
                                    let mut d = vec![0u8; l[0] as usize];
                                    let _ = c.read_exact(&mut d);
                                }
                                _ => return,
                            }
                            let mut pb = [0u8; 2];
                            if c.read_exact(&mut pb).is_err() {
                                return;
                            }
                            let p = u16::from_be_bytes(pb);
                            sh2.fetch_add(1, Ordering::SeqCst);
                            if let Ok(u) = TcpStream::connect(format!("127.0.0.1:{p}")) {
                                let _ = c.write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 0]);
                                relay(c, u);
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
    }

    let http_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    http_listener.set_nonblocking(true).unwrap();
    let http_port = http_listener.local_addr().unwrap().port();
    let http_hits = Arc::new(AtomicUsize::new(0));
    {
        let hh = http_hits.clone();
        let st = stop.clone();
        thread::spawn(move || {
            while !st.load(Ordering::Relaxed) {
                match http_listener.accept() {
                    Ok((mut c, _)) => {
                        let _ = c.set_nonblocking(false);
                        let hh2 = hh.clone();
                        thread::spawn(move || {
                            let mut buf = Vec::new();
                            let mut tmp = [0u8; 2048];
                            let end = loop {
                                let n = match c.read(&mut tmp) {
                                    Ok(0) | Err(_) => return,
                                    Ok(n) => n,
                                };
                                buf.extend_from_slice(&tmp[..n]);
                                if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                                    break p + 4;
                                }
                            };
                            let line = String::from_utf8_lossy(&buf[..end])
                                .lines()
                                .next()
                                .unwrap_or("")
                                .to_string();
                            let mut parts = line.split_whitespace();
                            let method = parts.next().unwrap_or("");
                            let target = parts.next().unwrap_or("");
                            if method.eq_ignore_ascii_case("CONNECT") {
                                let p: u16 = target
                                    .split_once(':')
                                    .and_then(|(_, p)| p.parse().ok())
                                    .unwrap_or(443);
                                hh2.fetch_add(1, Ordering::SeqCst);
                                if let Ok(u) = TcpStream::connect(format!("127.0.0.1:{p}")) {
                                    let _ = c.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n");
                                    relay(c, u);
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
    }

    // 3. Drive AutoscapeHost with APE Proxy plugin -> AutoSwitch
    let root = TempDir::new().unwrap();
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(root.path().to_path_buf(), cfg.path().to_path_buf());
    let abc = compile_text_str_abc(&proxy_switcher_source(socks_port, http_port)).unwrap();
    let pkg = build_apepkg(
        root.path(),
        "proxy_switcher_e2e",
        &proxy_switcher_pac(
            "autoscape.proxy-switcher",
            r#"["ui.render", "code.abc", "storage.plugin", "browser.proxy"]"#,
        ),
        "proxy.abc",
        &abc,
    );
    host.ape_host_mut().install_package(&pkg).unwrap();
    let (_idx, tid) = host
        .open_ape_tool_tab("autoscape.proxy-switcher", "proxy", serde_json::json!({}))
        .unwrap();
    host.dispatch_ape_tab_event(&tid, "switch_autoswitch", serde_json::json!({}))
        .unwrap();
    assert_eq!(wait_for_ape_commits(&mut host, 1), 1);

    // Helper to launch WebView2, navigate, eval JS, and close awaiting BrowserProcessExited
    let run_wv_session = |udf: &Path, proxy_args: &[String], urls: &[(&str, bool)]| -> Vec<String> {
        let class_name = w!("P022WvWnd");
        let hinst = unsafe { GetModuleHandleW(None).unwrap_or_default() };
        unsafe {
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wnd_proc),
                hInstance: hinst.into(),
                lpszClassName: class_name,
                ..Default::default()
            };
            let _ = RegisterClassW(&wc);
        }
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class_name,
                w!("P022"),
                WS_OVERLAPPEDWINDOW,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                640,
                480,
                None,
                None,
                Some(hinst.into()),
                None,
            )
            .unwrap()
        };
        let opts = CoreWebView2EnvironmentOptions::default();
        let mut args_str = format!(
            "--host-resolver-rules=\"MAP socks.test 127.0.0.1,MAP http.test 127.0.0.1,MAP direct.test 127.0.0.1\" --ignore-certificate-errors-spki-list={spki_pin}"
        );
        for a in proxy_args {
            args_str.push(' ');
            args_str.push_str(a);
        }
        unsafe {
            opts.set_additional_browser_arguments(args_str);
        }
        let env_res: Arc<Mutex<Option<ICoreWebView2Environment>>> = Arc::new(Mutex::new(None));
        let er2 = env_res.clone();
        let eh = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |_, env| {
            *er2.lock().unwrap() = env;
            Ok(())
        }));
        let udf_w = HSTRING::from(udf.to_string_lossy().as_ref());
        unsafe {
            let com_opts: webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2EnvironmentOptions = opts.into();
            CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &udf_w, &com_opts, &eh).unwrap();
        }
        assert!(pump_until(Duration::from_secs(20), || env_res.lock().unwrap().is_some()));
        let env = env_res.lock().unwrap().take().unwrap();
        let exited = Arc::new(AtomicBool::new(false));
        let ex2 = exited.clone();
        if let Ok(env5) = env.cast::<ICoreWebView2Environment5>() {
            let mut tok = 0i64;
            let bh = BrowserProcessExitedEventHandler::create(Box::new(move |_, _| {
                ex2.store(true, Ordering::SeqCst);
                Ok(())
            }));
            unsafe {
                let _ = env5.add_BrowserProcessExited(&bh, &mut tok);
            }
        }
        let ctrl_res: Arc<Mutex<Option<ICoreWebView2Controller>>> = Arc::new(Mutex::new(None));
        let cr2 = ctrl_res.clone();
        let ch = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |_, c| {
            *cr2.lock().unwrap() = c;
            Ok(())
        }));
        unsafe {
            env.CreateCoreWebView2Controller(hwnd, &ch).unwrap();
        }
        assert!(pump_until(Duration::from_secs(20), || ctrl_res.lock().unwrap().is_some()));
        let ctrl = ctrl_res.lock().unwrap().take().unwrap();
        unsafe {
            let _ = ctrl.SetBounds(RECT {
                left: 0,
                top: 0,
                right: 640,
                bottom: 480,
            });
        }
        let wv: ICoreWebView2 = unsafe { ctrl.CoreWebView2().unwrap() };

        let mut bodies = Vec::new();
        for (url, read_body) in urls {
            let done: Arc<Mutex<Option<bool>>> = Arc::new(Mutex::new(None));
            let d2 = done.clone();
            let mut tok = 0i64;
            let nh = NavigationCompletedEventHandler::create(Box::new(
                move |_, args: Option<ICoreWebView2NavigationCompletedEventArgs>| {
                    let mut ok = BOOL(0);
                    if let Some(a) = args {
                        unsafe {
                            let _ = a.IsSuccess(&mut ok);
                        }
                    }
                    *d2.lock().unwrap() = Some(ok.as_bool());
                    Ok(())
                },
            ));
            unsafe {
                wv.add_NavigationCompleted(&nh, &mut tok).unwrap();
                let u_w = HSTRING::from(*url);
                wv.Navigate(&u_w).unwrap();
            }
            assert!(pump_until(Duration::from_secs(15), || done.lock().unwrap().is_some()));
            assert_eq!(done.lock().unwrap().take(), Some(true), "nav failed: {url}");
            unsafe {
                let _ = wv.remove_NavigationCompleted(tok);
            }
            if *read_body {
                let bdone: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
                let bd2 = bdone.clone();
                let sh = ExecuteScriptCompletedHandler::create(Box::new(move |_, res| {
                    *bd2.lock().unwrap() = Some(res);
                    Ok(())
                }));
                unsafe {
                    wv.ExecuteScript(&HSTRING::from("document.body.innerText"), &sh).unwrap();
                }
                assert!(pump_until(Duration::from_secs(10), || bdone.lock().unwrap().is_some()));
                let val = bdone.lock().unwrap().take().unwrap();
                bodies.push(val);
            }
        }

        unsafe {
            let _ = ctrl.Close();
        }
        drop(wv);
        drop(ctrl);
        assert!(
            pump_until(Duration::from_secs(15), || exited.load(Ordering::SeqCst)),
            "BrowserProcessExited timeout"
        );
        drop(env);
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        bodies
    };

    let udf = TempDir::new().unwrap();
    let args1 = host.proxy_manager().webview2_proxy_args();
    run_wv_session(
        udf.path(),
        &args1,
        &[
            (&format!("https://socks.test:{origin_port}/set"), false),
            (&format!("https://http.test:{origin_port}/ping"), false),
            (&format!("https://direct.test:{origin_port}/ping"), false),
        ],
    );
    assert!(socks_hits.load(Ordering::SeqCst) >= 1, "socks.test did not hit SOCKS5");
    assert!(http_hits.load(Ordering::SeqCst) >= 1, "http.test did not hit HTTP proxy");
    assert!(origin_hits.load(Ordering::SeqCst) >= 3);

    // 4. Switch to Direct via APE plugin, rebuild on SAME UDF -> cookie persists & 0 new proxy hits!
    host.dispatch_ape_tab_event(&tid, "switch_direct", serde_json::json!({}))
        .unwrap();
    assert_eq!(wait_for_ape_commits(&mut host, 1), 1);
    let args2 = host.proxy_manager().webview2_proxy_args();
    assert_eq!(args2, vec!["--no-proxy-server".to_string()]);

    let socks_before = socks_hits.load(Ordering::SeqCst);
    let http_before = http_hits.load(Ordering::SeqCst);
    let bodies = run_wv_session(
        udf.path(),
        &args2,
        &[(&format!("https://socks.test:{origin_port}/check"), true)],
    );
    assert!(
        bodies[0].contains("p022=ape_proxy"),
        "persistent cookie lost across APE proxy switch: {}",
        bodies[0]
    );
    assert_eq!(socks_hits.load(Ordering::SeqCst), socks_before);
    assert_eq!(http_hits.load(Ordering::SeqCst), http_before);

    stop.store(true, Ordering::SeqCst);
    unsafe {
        CoUninitialize();
    }
}
