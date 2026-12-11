#![cfg(windows)]

use auto_scape::{
    auto_shell::{collect_frame_texts, find_frame_event, AutoShellRuntime},
    browser_shell::{resolve_fixture_root, AutoscapeHost},
    webview_probe::WebViewProbeOptions,
};
use auto_ui_runtime::ui::ace_state_bridge::AceStateValue;
use base64::{engine::general_purpose::STANDARD, Engine};
use rcgen::{generate_simple_self_signed, CertifiedKey};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use windows::core::HSTRING;
use windows::Win32::{
    Foundation::{HWND, LPARAM, POINT, RECT, WPARAM},
    Graphics::Gdi::ClientToScreen,
    UI::{
        HiDpi::{
            GetDpiForWindow, SetProcessDpiAwarenessContext,
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        },
        WindowsAndMessaging::{
            FindWindowExW, GetClientRect, GetWindow, GetWindowThreadProcessId, IsWindow,
            IsWindowVisible, PostMessageW, WindowFromPoint, GW_HWNDNEXT, GW_OWNER, WM_CLOSE,
            WM_LBUTTONDOWN, WM_LBUTTONUP,
        },
    },
};

const POPUP: &str = "AutoScapeSitePermission";

struct Fixture {
    origin: String,
    results: Arc<Mutex<Vec<String>>>,
    running: Arc<std::sync::atomic::AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Fixture {
    fn new(tls: &Tls, https: bool, host: &str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let origin = format!("{}://{host}:{port}", if https { "https" } else { "http" });
        let results = Arc::new(Mutex::new(Vec::new()));
        let seen = results.clone();
        let running = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let active = running.clone();
        let config = tls.config.clone();
        let thread = thread::spawn(move || {
            while active.load(std::sync::atomic::Ordering::Relaxed) {
                match listener.accept() {
                    Ok((socket, _)) => {
                        socket.set_nonblocking(false).unwrap();
                        socket
                            .set_read_timeout(Some(Duration::from_millis(500)))
                            .unwrap();
                        socket
                            .set_write_timeout(Some(Duration::from_millis(500)))
                            .unwrap();
                        let config = config.clone();
                        let seen = seen.clone();
                        thread::spawn(move || {
                            if https {
                                let conn = rustls::ServerConnection::new(config).unwrap();
                                let _ = serve(rustls::StreamOwned::new(conn, socket), &seen);
                            } else {
                                let _ = serve(socket, &seen);
                            }
                        });
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(err) => panic!("fixture listener: {err}"),
                }
            }
        });
        Self {
            origin,
            results,
            running,
            thread: Some(thread),
        }
    }

    fn url(&self, page: &str) -> String {
        format!("{}/{page}", self.origin)
    }

    fn wait(&self, deadline: Instant, marker: &str) {
        poll(
            deadline,
            || {
                self.results
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|r| r.starts_with(marker))
                    .then_some(())
            },
            || {
                format!(
                    "missing result {marker}; actual {:?}",
                    self.results.lock().unwrap()
                )
            },
        );
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.running
            .store(false, std::sync::atomic::Ordering::Relaxed);
        self.thread.take().unwrap().join().unwrap();
    }
}

struct Tls {
    config: Arc<rustls::ServerConfig>,
    pin: String,
}

impl Tls {
    fn new() -> Self {
        let CertifiedKey { cert, key_pair } =
            generate_simple_self_signed(vec!["localhost".into(), "127.0.0.1".into()]).unwrap();
        let pin = STANDARD.encode(Sha256::digest(key_pair.public_key_der()));
        let key = rustls::pki_types::PrivatePkcs8KeyDer::from(key_pair.serialize_der());
        let config = rustls::ServerConfig::builder_with_provider(
            rustls::crypto::ring::default_provider().into(),
        )
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert.der().clone()], key.into())
        .unwrap();
        Self {
            config: Arc::new(config),
            pin,
        }
    }
}

fn serve(mut wire: impl Read + Write, results: &Mutex<Vec<String>>) -> std::io::Result<()> {
    let mut reader = BufReader::new(&mut wire);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let path = line.split_whitespace().nth(1).unwrap_or("/").to_string();
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 || line == "\r\n" {
            break;
        }
    }
    let body = if let Some(result) = path.strip_prefix("/result/") {
        results.lock().unwrap().push(result.to_string());
        String::new()
    } else if let Some((_, frame_url)) = path.split_once("/frame?target=") {
        format!(
            r#"<!doctype html><title>Permission fixture</title>
<script>onmessage = ev => fetch("/result/frame:" + ev.data);</script>
<iframe allow="microphone" src="{frame_url}"></iframe>"#
        )
    } else if let Some(key) = path.strip_prefix("/child/") {
        format!(
            r#"<!doctype html><title>Permission iframe</title>
<script>{MEDIA}
media("microphone").then(result => parent.postMessage("{key}:" + result, "*"));
</script>"#
        )
    } else if path.starts_with("/blank") {
        results
            .lock()
            .unwrap()
            .push(path.trim_start_matches('/').to_string());
        "<!doctype html><title>Next document</title>".to_string()
    } else {
        let key = path.trim_start_matches('/');
        let sequence = match key {
            "triplet" => r#"["camera","microphone","location","camera"]"#,
            "notification" => r#"["notification"]"#,
            _ => r#"["camera"]"#,
        };
        format!(
            r#"<!doctype html><title>Permission fixture</title>
<script>{MEDIA}
const locate = () => new Promise(resolve => navigator.geolocation.getCurrentPosition(
    () => resolve("allow"), err => resolve("geo" + err.code), {{timeout: 750}}));
const pause = () => new Promise(resolve => setTimeout(resolve, 150));
(async () => {{
    await pause();
    for (const [index, kind] of {sequence}.entries()) {{
        const result = kind === "notification" ? await Notification.requestPermission()
            : kind === "location" ? await locate() : await media(kind);
        await fetch("/result/{key}:" + index + ":" + kind + ":" + result);
        await pause();
    }}
}})();
</script>"#
        )
    };
    write!(wire, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())?;
    wire.flush()
}

const MEDIA: &str = r#"
async function media(kind) {
    try {
        const stream = await navigator.mediaDevices.getUserMedia({[kind === "camera" ? "video" : "audio"]:true});
        const result = stream.getTracks()[0]?.readyState === "live" ? "allow" : "no-track";
        stream.getTracks().forEach(track => track.stop());
        return result;
    } catch (err) { return err.name; }
}
"#;

struct Browser {
    child: Child,
    log: PathBuf,
    evidence: PathBuf,
}

impl Browser {
    fn start(
        root: &Path,
        tag: &str,
        profile: &Path,
        tls: &Tls,
        narrow: bool,
        script: &str,
    ) -> Self {
        let evidence = root.join(format!("{tag}.json"));
        let log = root.join(format!("{tag}.log"));
        let output = File::create(&log).unwrap();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_auto-scape"));
        cmd.args([
            "--config-home",
            root.join(format!("{tag}-config")).to_str().unwrap(),
        ])
        .arg("--webview-profile")
        .arg(profile)
        .arg("--evidence")
        .arg(&evidence)
        .args(["--script", script])
        .env(
            "AUTO_VM_WINDOW",
            if narrow { "520x700" } else { "1100x760" },
        )
        // An exact pin for the isolated loopback fixture, and synthetic
        // hardware. Chromium still asks the real host permission handler.
        .env(
            "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS",
            format!(
                "--ignore-certificate-errors-spki-list={} --use-fake-device-for-media-stream",
                tls.pin
            ),
        )
        .stdout(Stdio::from(output.try_clone().unwrap()))
        .stderr(Stdio::from(output));
        Self {
            child: cmd.spawn().unwrap(),
            evidence,
            log,
        }
    }

    fn window(&self, name: &str) -> Option<HWND> {
        let title = HSTRING::from(name);
        let mut previous = None;
        loop {
            let window = unsafe { FindWindowExW(None, previous, None, &title) }.ok()?;
            let mut pid = 0;
            unsafe {
                GetWindowThreadProcessId(window, Some(&mut pid));
            }
            if pid == self.child.id() && unsafe { IsWindowVisible(window).as_bool() } {
                return Some(window);
            }
            previous = Some(window);
        }
    }

    fn wait_window(&self, deadline: Instant, name: &str) -> HWND {
        poll(
            deadline,
            || self.window(name),
            || {
                format!(
                    "window {name} unavailable; {}",
                    fs::read_to_string(&self.log).unwrap_or_default()
                )
            },
        )
    }

    fn click(&self, deadline: Instant, action: usize) {
        let popup = self.wait_window(deadline, POPUP);
        let owner = self.wait_window(deadline, "AutoScape");
        let webview = self.wait_window(deadline, "AutoScapeWebViewHost");
        let mut client = RECT::default();
        let scale = unsafe { GetDpiForWindow(popup) } as f64 / 96.0;
        let local = unsafe {
            GetClientRect(popup, &mut client).unwrap();
            // Bottom padding plus the remaining rows and half of this row.
            POINT {
                x: client.right / 2,
                y: client.bottom - ((8.0 + (2.5 - action as f64) * 30.0) * scale).round() as i32,
            }
        };
        let mut point = local;
        unsafe {
            assert!(ClientToScreen(popup, &mut point).as_bool());
            assert_eq!(GetWindow(popup, GW_OWNER).unwrap(), owner);
            let mut window = popup;
            while window != webview {
                window = GetWindow(window, GW_HWNDNEXT)
                    .expect("trusted popup must be stacked over the WebView surface");
            }
            let hit = WindowFromPoint(point);
            eprintln!("permission action {action} hit={hit:?} popup={popup:?}");
            let pos = LPARAM(((local.y << 16) | local.x) as isize);
            // Use the cross-process HWND's actual input handler. This also
            // works on a build host whose foreground app covers this window.
            PostMessageW(Some(popup), WM_LBUTTONDOWN, WPARAM(1), pos).unwrap();
            PostMessageW(Some(popup), WM_LBUTTONUP, WPARAM(0), pos).unwrap();
        }
    }

    fn close(mut self, deadline: Instant) -> Value {
        let main = self.wait_window(deadline, "AutoScape");
        unsafe {
            PostMessageW(Some(main), WM_CLOSE, WPARAM(0), LPARAM(0)).unwrap();
        }
        let status = poll(
            deadline,
            || self.child.try_wait().unwrap(),
            || {
                format!(
                    "browser did not close: {}",
                    fs::read_to_string(&self.log).unwrap_or_default()
                )
            },
        );
        assert!(
            status.success(),
            "browser exit {status}: {}",
            fs::read_to_string(&self.log).unwrap_or_default()
        );
        serde_json::from_slice(&fs::read(&self.evidence).unwrap()).unwrap()
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

fn poll<T>(
    deadline: Instant,
    mut f: impl FnMut() -> Option<T>,
    failure: impl FnOnce() -> String,
) -> T {
    loop {
        if let Some(value) = f() {
            return value;
        }
        if Instant::now() >= deadline {
            panic!("{}", failure());
        }
        thread::sleep(Duration::from_millis(12));
    }
}

fn events(evidence: &Value) -> &[Value] {
    evidence["webview_probe"]["site_permissions"]
        .as_array()
        .expect("permission events")
}

fn measured(case: &str, f: impl FnOnce(Instant)) {
    let start = Instant::now();
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    f(start + Duration::from_millis(9100));
    let elapsed = start.elapsed();
    eprintln!("{case} {:.3}s", elapsed.as_secs_f64());
    assert!(elapsed <= Duration::from_secs(10));
}

#[test]
fn default_window_three_real_apis_and_per_request_allow() {
    measured(
        "default_window_three_real_apis_and_per_request_allow",
        |deadline| {
            let run = tempfile::tempdir().unwrap();
            let tls = Tls::new();
            let fixture = Fixture::new(&tls, true, "127.0.0.1");
            let url = fixture.url("triplet");
            let audit = run.path().join("profile");
            let browser = Browser::start(
                run.path(),
                "normal",
                &audit,
                &tls,
                false,
                &format!("1:open:{url}"),
            );
            browser.click(deadline, 0);
            fixture.wait(deadline, "triplet:0:camera:allow");
            browser.click(deadline, 2);
            fixture.wait(deadline, "triplet:1:microphone:NotAllowedError");
            browser.click(deadline, 0);
            fixture.wait(deadline, "triplet:2:location:");
            assert!(!fixture
                .results
                .lock()
                .unwrap()
                .iter()
                .any(|r| r == "triplet:2:location:geo1"));
            browser.click(deadline, 0);
            fixture.wait(deadline, "triplet:3:camera:allow");
            let evidence = browser.close(deadline);
            let prompts: Vec<_> = events(&evidence)
                .iter()
                .filter(|ev| ev["event"] == "queued")
                .collect();
            assert_eq!(prompts.len(), 4, "{evidence}");
            assert!(prompts
                .iter()
                .all(|prompt| prompt["key"]["origin"] == fixture.origin));
            assert_eq!(
                prompts
                    .iter()
                    .map(|p| p["key"]["kind"].as_str().unwrap())
                    .collect::<Vec<_>>(),
                ["camera", "microphone", "location", "camera"]
            );
            assert_ne!(prompts[0]["request_id"], prompts[3]["request_id"]);
            let rules = fs::read_to_string(audit.join("autoscape-site-permissions.json")).unwrap();
            assert!(
                rules.contains("microphone") && rules.contains("deny") && !rules.contains("camera")
            );
        },
    );
}

fn revoke_from_rendered_shell(profile: &Path, config: &Path, origin: &str) {
    auto_host_runtime::runtime_globals::set_ui_host_install_hook(auto_ui_runtime::install_ui_host_capabilities);
    auto_ui_runtime::install_ui_host_capabilities();
    let mut host = AutoscapeHost::with_roots(resolve_fixture_root().unwrap(), config.to_path_buf())
        .with_webview_probe(WebViewProbeOptions {
            enabled: true,
            profile_dir: profile.to_path_buf(),
            ..Default::default()
        });
    let mut shell = AutoShellRuntime::from_host(&host, true).unwrap();
    shell
        .dispatch_ui_event(
            &mut host,
            true,
            None,
            "MenuToggle",
            &[AceStateValue::Str("window".into())],
        )
        .unwrap();
    let frame = shell.frame().unwrap();
    let open = find_frame_event(
        frame.view(),
        "onclick",
        "OpenSitePermissions",
        Some("站点权限"),
    )
    .unwrap();
    shell
        .dispatch_ui_event(&mut host, true, Some(frame.revision), &open.message, &[])
        .unwrap();
    let frame = shell.frame().unwrap();
    let mut texts = Vec::new();
    collect_frame_texts(frame.view(), &mut texts);
    assert!(texts.iter().any(|text| text == origin), "{texts:?}");
    assert!(
        texts.iter().any(|text| text == "摄像头 · 允许"),
        "{texts:?}"
    );
    let revoke = find_frame_event(
        frame.view(),
        "onclick",
        "RevokeSitePermission",
        Some("撤销"),
    )
    .unwrap();
    let args = revoke
        .args
        .iter()
        .map(AceStateValue::from)
        .collect::<Vec<_>>();
    shell
        .dispatch_ui_event(
            &mut host,
            true,
            Some(frame.revision),
            &revoke.message,
            &args,
        )
        .unwrap();
    let frame = shell.frame().unwrap();
    assert!(find_frame_event(
        frame.view(),
        "onclick",
        "RevokeSitePermission",
        Some("撤销")
    )
    .is_none());
}

fn seed_allow(profile: &Path, origin: &str) {
    fs::create_dir(profile).unwrap();
    fs::write(profile.join("autoscape-site-permissions.json"), serde_json::to_vec(&serde_json::json!({
        "version": 1, "rules": [{ "key": { "origin": origin, "kind": "camera" }, "decision": "allow" }],
    })).unwrap()).unwrap();
}

#[test]
fn narrow_window_saves_allow_site() {
    measured("narrow_window_saves_allow_site", |deadline| {
        let run = tempfile::tempdir().unwrap();
        let tls = Tls::new();
        let fixture = Fixture::new(&tls, true, "localhost");
        let profile = run.path().join("profile");
        let browser = Browser::start(
            run.path(),
            "choose",
            &profile,
            &tls,
            true,
            &format!("1:open:{}", fixture.url("choose")),
        );
        browser.click(deadline, 1);
        fixture.wait(deadline, "choose:0:camera:allow");
        assert!(events(&browser.close(deadline))
            .iter()
            .any(|entry| entry["reason"] == "site_allow"));
        let rules: Value = serde_json::from_slice(
            &fs::read(profile.join("autoscape-site-permissions.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            rules,
            serde_json::json!({
                "version": 1, "rules": [{ "key": { "origin": fixture.origin, "kind": "camera" }, "decision": "allow" }],
            })
        );
    });
}

#[test]
fn remembered_allow_is_loaded_in_fresh_process() {
    measured("remembered_allow_is_loaded_in_fresh_process", |deadline| {
        let run = tempfile::tempdir().unwrap();
        let tls = Tls::new();
        let fixture = Fixture::new(&tls, true, "localhost");
        let profile = run.path().join("profile");
        seed_allow(&profile, &fixture.origin);
        let browser = Browser::start(
            run.path(),
            "restart",
            &profile,
            &tls,
            true,
            &format!("1:open:{}", fixture.url("restart")),
        );
        fixture.wait(deadline, "restart:0:camera:allow");
        assert!(browser.window(POPUP).is_none());
        assert!(events(&browser.close(deadline))
            .iter()
            .any(
                |entry| entry["event"] == "saved_rule" && entry["key"]["origin"] == fixture.origin
            ));
    });
}

#[test]
fn revoking_from_settings_reprompts_the_site() {
    measured("revoking_from_settings_reprompts_the_site", |deadline| {
        let run = tempfile::tempdir().unwrap();
        let tls = Tls::new();
        let fixture = Fixture::new(&tls, true, "localhost");
        let profile = run.path().join("profile");
        seed_allow(&profile, &fixture.origin);
        revoke_from_rendered_shell(&profile, &run.path().join("settings"), &fixture.origin);
        let browser = Browser::start(
            run.path(),
            "revoked",
            &profile,
            &tls,
            true,
            &format!("1:open:{}", fixture.url("revoked")),
        );
        browser.click(deadline, 2);
        fixture.wait(deadline, "revoked:0:camera:NotAllowedError");
        assert!(events(&browser.close(deadline))
            .iter()
            .any(|entry| entry["reason"] == "site_deny"));
    });
}

fn check_rule_scope(case: &str, other_host: Option<&str>, deadline: Instant) {
    let run = tempfile::tempdir().unwrap();
    let tls = Tls::new();
    let original = Fixture::new(&tls, true, "localhost");
    let other = other_host.map(|host| Fixture::new(&tls, true, host));
    let original_profile = run.path().join("first-profile");
    let second_profile = run.path().join("second-profile");
    seed_allow(&original_profile, &original.origin);
    let (site, profile) = match &other {
        Some(site) => (site, original_profile),
        None => (&original, second_profile),
    };
    let script = format!("1:open:{}", site.url(case));
    let browser = Browser::start(run.path(), case, &profile, &tls, false, &script);
    browser.click(deadline, 0);
    site.wait(deadline, &format!("{case}:0:camera:allow"));
    let evidence = browser.close(deadline);
    assert!(
        events(&evidence)
            .iter()
            .any(|entry| entry["event"] == "queued" && entry["key"]["origin"] == site.origin),
        "{evidence}"
    );
}

#[test]
fn remembered_allow_does_not_cross_ports() {
    measured("remembered_allow_does_not_cross_ports", |deadline| {
        check_rule_scope("other-port", Some("localhost"), deadline)
    });
}

#[test]
fn remembered_allow_does_not_cross_hosts() {
    measured("remembered_allow_does_not_cross_hosts", |deadline| {
        check_rule_scope("other-host", Some("127.0.0.1"), deadline)
    });
}

#[test]
fn remembered_allow_does_not_cross_profiles() {
    measured("remembered_allow_does_not_cross_profiles", |deadline| {
        check_rule_scope("other-profile", None, deadline)
    });
}

#[test]
fn cross_origin_frame_cannot_receive_permission() {
    measured("cross_origin_frame_cannot_receive_permission", |deadline| {
        let run = tempfile::tempdir().unwrap();
        let tls = Tls::new();
        let top = Fixture::new(&tls, true, "localhost");
        let frame = Fixture::new(&tls, true, "localhost");
        let profile = run.path().join("profile");
        let target = top.url(&format!("frame?target={}", frame.url("child/cross")));
        let script = format!("1:open:{target}");
        let browser = Browser::start(run.path(), "cross", &profile, &tls, false, &script);
        top.wait(deadline, "frame:cross:NotAllowedError");
        let evidence = browser.close(deadline);
        assert!(
            events(&evidence)
                .iter()
                .any(|entry| entry["reason"] == "subframe"),
            "{evidence}"
        );
        assert!(!events(&evidence)
            .iter()
            .any(|entry| entry["event"] == "queued"));
    });
}

#[test]
fn http_cannot_receive_permission() {
    measured("http_cannot_receive_permission", |deadline| {
        let run = tempfile::tempdir().unwrap();
        let tls = Tls::new();
        let http = Fixture::new(&tls, false, "localhost");
        let browser = Browser::start(
            run.path(),
            "http",
            &run.path().join("profile"),
            &tls,
            false,
            &format!("1:open:{}", http.url("http")),
        );
        http.wait(deadline, "http:0:camera:NotAllowedError");
        let evidence = browser.close(deadline);
        assert!(
            events(&evidence)
                .iter()
                .any(|entry| entry["reason"] == "unsupported_kind_or_origin"),
            "{evidence}"
        );
        assert!(!events(&evidence)
            .iter()
            .any(|entry| entry["event"] == "queued"));
    });
}

fn seed_legacy_engine_rules(profile_path: &Path, origin: &str) {
    use std::sync::mpsc;
    use webview2_com::{Microsoft::Web::WebView2::Win32::*, *};
    use windows::{
        core::{w, Interface},
        Win32::{
            Foundation::{CloseHandle, WAIT_OBJECT_0},
            System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED},
            System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE},
            UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_POPUP},
        },
    };

    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
        let hwnd = CreateWindowExW(
            Default::default(),
            w!("STATIC"),
            w!("Permission fixture setup"),
            WS_POPUP,
            0,
            0,
            20,
            20,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        let folder = HSTRING::from(profile_path.to_str().unwrap());
        let (tx, rx) = mpsc::channel();
        CreateCoreWebView2EnvironmentWithOptions(
            None,
            &folder,
            None,
            &CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |status, env| {
                tx.send((status, env)).unwrap();
                Ok(())
            })),
        )
        .unwrap();
        let (status, env) = wait_with_pump(rx).unwrap();
        status.unwrap();
        let env = env.unwrap();
        let (tx, rx) = mpsc::channel();
        env.CreateCoreWebView2Controller(
            hwnd,
            &CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |status, ctrl| {
                tx.send((status, ctrl)).unwrap();
                Ok(())
            })),
        )
        .unwrap();
        let (status, ctrl) = wait_with_pump(rx).unwrap();
        status.unwrap();
        let ctrl = ctrl.unwrap();
        let webview = ctrl.CoreWebView2().unwrap();
        let mut pid = 0;
        webview.BrowserProcessId(&mut pid).unwrap();
        let process = OpenProcess(PROCESS_SYNCHRONIZE, false, pid).unwrap();
        let profile = webview
            .cast::<ICoreWebView2_13>()
            .unwrap()
            .Profile()
            .unwrap()
            .cast::<ICoreWebView2Profile4>()
            .unwrap();
        let origin = HSTRING::from(origin);
        for kind in [
            COREWEBVIEW2_PERMISSION_KIND_CAMERA,
            COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS,
        ] {
            let (tx, rx) = mpsc::channel();
            profile
                .SetPermissionState(
                    kind,
                    &origin,
                    COREWEBVIEW2_PERMISSION_STATE_ALLOW,
                    &SetPermissionStateCompletedHandler::create(Box::new(move |status| {
                        tx.send(status).unwrap();
                        Ok(())
                    })),
                )
                .unwrap();
            wait_with_pump(rx).unwrap().unwrap();
        }
        drop(profile);
        drop(webview);
        ctrl.Close().unwrap();
        drop(ctrl);
        drop(env);
        DestroyWindow(hwnd).unwrap();
        CoUninitialize();
        let stopped = WaitForSingleObject(process, 2500);
        CloseHandle(process).unwrap();
        assert_eq!(stopped, WAIT_OBJECT_0, "fixture profile was still in use");
    }
}

#[test]
fn legacy_engine_grants_are_erased_before_the_first_page() {
    measured(
        "legacy_engine_grants_are_erased_before_the_first_page",
        |deadline| {
            let run = tempfile::tempdir().unwrap();
            let tls = Tls::new();
            let site = Fixture::new(&tls, true, "localhost");
            let profile = run.path().join("legacy");
            seed_legacy_engine_rules(&profile, &site.origin);
            let script = format!("1:open:{}", site.url("notification"));
            let browser = Browser::start(run.path(), "legacy", &profile, &tls, false, &script);
            site.wait(deadline, "notification:0:notification:denied");
            let evidence = browser.close(deadline);
            let events = events(&evidence);
            assert!(
                events
                    .iter()
                    .any(|entry| entry["event"] == "old_engine_rules" && entry["count"] == 2),
                "{evidence}"
            );
            assert!(
                events
                    .iter()
                    .any(|entry| entry["reason"] == "unsupported_kind_or_origin"),
                "{evidence}"
            );
            assert!(!events.iter().any(|entry| entry["event"] == "queued"));
        },
    );
}

fn check_invalidation(action: &str, reason: &str, deadline: Instant) {
    let run = tempfile::tempdir().unwrap();
    let tls = Tls::new();
    let fixture = Fixture::new(&tls, true, "localhost");
    let url = fixture.url("pending");
    let next = fixture.url("blank-next");
    let action = if action == "navigate" {
        format!("open:{next}")
    } else {
        action.to_string()
    };
    let script = format!("1:open:{url},2:wvwait:Permission fixture,34:{action},42:open:{next}");
    let browser = Browser::start(
        run.path(),
        "invalidate",
        &run.path().join("profile"),
        &tls,
        true,
        &script,
    );
    let popup = browser.wait_window(deadline, POPUP);
    let active = browser.wait_window(deadline, "AutoScape");
    // Press inside the first action. Its release arrives after the tab/event
    // invalidates the request and its HWND has left the screen.
    let scale = unsafe { GetDpiForWindow(popup) } as f64 / 96.0;
    let y = (66.0 * scale).round() as i32;
    let point = LPARAM(((y << 16) | 24) as isize);
    unsafe {
        PostMessageW(Some(popup), WM_LBUTTONDOWN, WPARAM(1), point).unwrap();
    }
    fixture.wait(deadline, "blank-next");
    poll(
        deadline,
        || browser.window(POPUP).is_none().then_some(()),
        || "expired popup stayed visible".to_string(),
    );
    if unsafe { IsWindow(Some(popup)) }.as_bool() {
        let _ = unsafe { PostMessageW(Some(popup), WM_LBUTTONUP, WPARAM(0), point) };
    }
    assert_eq!(browser.window("AutoScape"), Some(active));
    let evidence = browser.close(deadline);
    let queued: Vec<_> = events(&evidence)
        .iter()
        .filter(|entry| entry["event"] == "queued")
        .collect();
    assert_eq!(queued.len(), 1, "{evidence}");
    let completed: Vec<_> = events(&evidence)
        .iter()
        .filter(|entry| entry["event"] == "completed")
        .collect();
    assert_eq!(completed.len(), 1, "{evidence}");
    assert_eq!(completed[0]["request_id"], queued[0]["request_id"]);
    assert_eq!(completed[0]["decision"], "deny");
    assert_eq!(completed[0]["reason"], reason);
}

#[test]
fn navigation_invalidates_one_pending_deferral() {
    measured("navigation_invalidates_one_pending_deferral", |deadline| {
        check_invalidation("navigate", "host_navigation_or_close", deadline)
    });
}

#[test]
fn tab_switch_invalidates_one_pending_deferral() {
    measured("tab_switch_invalidates_one_pending_deferral", |deadline| {
        check_invalidation("newtab", "tab_inactive", deadline)
    });
}

#[test]
fn closing_tab_invalidates_one_pending_deferral() {
    measured("closing_tab_invalidates_one_pending_deferral", |deadline| {
        check_invalidation("closetab:0", "tab_inactive", deadline)
    });
}
