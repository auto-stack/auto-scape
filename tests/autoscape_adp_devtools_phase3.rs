use auto_ape::av::compile_text_str_abc;
use auto_ape::store::pack_apepkg;
use auto_ape::{EditorTabExecConfig, TabInstanceStatus};
use auto_scape::adp::{AdpRequest, DualKernelDevToolsOutcome};
use auto_scape::browser_shell::AutoscapeHost;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tempfile::TempDir;

fn fixture_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../auto-lang/experimental/ase-m0/fixtures")
}

fn build_apepkg(
    dir: &Path,
    name: &str,
    pac_atom: &str,
    payload_file: &str,
    payload_bytes: &[u8],
) -> PathBuf {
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

fn ase_devtools_source(target_tab_id: usize) -> Vec<u8> {
    format!(
        r#"fn main(input str) str {{
    if input.contains("\"action\":\"hang\"") {{
        while true {{}}
    }}
    if input.contains("\"action\":\"elements\"") {{
        return "{{\"title\":\"ASE DevTools [Elements]\",\"view\":{{\"kind\":\"text\",\"value\":\"elements\"}},\"host_action\":{{\"type\":\"adp.request\",\"request\":{{\"method\":\"adp.elements.snapshot\",\"tab_id\":{target_tab_id}}}}}}}"
    }}
    if input.contains("\"action\":\"console\"") {{
        return "{{\"title\":\"ASE DevTools [Console]\",\"view\":{{\"kind\":\"text\",\"value\":\"console\"}},\"host_action\":{{\"type\":\"adp.request\",\"request\":{{\"method\":\"adp.console.snapshot\",\"tab_id\":{target_tab_id}}}}}}}"
    }}
    if input.contains("\"action\":\"console_click0\"") {{
        return "{{\"title\":\"ASE DevTools [Dispatch]\",\"view\":{{\"kind\":\"text\",\"value\":\"dispatch\"}},\"host_action\":{{\"type\":\"adp.request\",\"request\":{{\"method\":\"adp.console.dispatch\",\"tab_id\":{target_tab_id},\"params\":{{\"click_index\":0}}}}}}}}"
    }}
    if input.contains("\"action\":\"state\"") {{
        return "{{\"title\":\"ASE DevTools [State]\",\"view\":{{\"kind\":\"text\",\"value\":\"state\"}},\"host_action\":{{\"type\":\"adp.request\",\"request\":{{\"method\":\"adp.state.snapshot\",\"tab_id\":{target_tab_id}}}}}}}"
    }}
    if input.contains("\"action\":\"network\"") {{
        return "{{\"title\":\"ASE DevTools [Network]\",\"view\":{{\"kind\":\"text\",\"value\":\"network\"}},\"host_action\":{{\"type\":\"adp.request\",\"request\":{{\"method\":\"adp.network.snapshot\",\"tab_id\":{target_tab_id}}}}}}}"
    }}
    if input.contains("\"action\":\"profiler\"") {{
        return "{{\"title\":\"ASE DevTools [Profiler]\",\"view\":{{\"kind\":\"text\",\"value\":\"profiler\"}},\"host_action\":{{\"type\":\"adp.request\",\"request\":{{\"method\":\"adp.profiler.snapshot\",\"tab_id\":{target_tab_id}}}}}}}"
    }}
    if input.contains("\"action\":\"application\"") {{
        return "{{\"title\":\"ASE DevTools [Application]\",\"view\":{{\"kind\":\"text\",\"value\":\"application\"}},\"host_action\":{{\"type\":\"adp.request\",\"request\":{{\"method\":\"adp.application.snapshot\",\"tab_id\":{target_tab_id}}}}}}}"
    }}
    return "{{\"title\":\"ASE DevTools\",\"view\":{{\"kind\":\"column\",\"children\":[{{\"kind\":\"text\",\"value\":\"ASE DevTools Ready\"}}]}}}}"
}}"#
    )
    .into_bytes()
}

fn ase_devtools_pac(id: &str, perms: &str) -> String {
    format!(
        r#"{{
  schema: "ape.plugin/v2"
  id: "{id}"
  version: "1.0.0"
  host: "autoscape"
  permissions: {perms}
  contributes: [
    {{ id: "devtools-tab", point: "ui.editor_tab/v1", payload: "abc", file: "devtools.abc" }}
  ]
}}"#
    )
}

#[test]
fn p023_v01_adp_permission_gate() {
    let stage = TempDir::new().unwrap();
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture_root(), cfg.path().to_path_buf())
        .with_webview_probe(auto_scape::webview_probe::WebViewProbeOptions {
            enabled: true,
            desktop_mode: true,
            profile_dir: cfg.path().join("wv"),
            ..Default::default()
        });
    let tab_id = host.active_tab().id;

    // Install WITHOUT "browser.devtools"
    let abc = compile_text_str_abc(&ase_devtools_source(tab_id)).unwrap();
    let pkg = build_apepkg(
        stage.path(),
        "no_devtools_perm",
        &ase_devtools_pac("acme.no-devtools", r#"["ui.render", "code.abc"]"#),
        "devtools.abc",
        &abc,
    );
    host.ape_host_mut().install_package(&pkg).unwrap();

    let (_idx, tid) = host
        .open_ape_tool_tab("acme.no-devtools", "devtools", serde_json::json!({}))
        .unwrap();
    host.dispatch_ape_tab_event(&tid, "elements", serde_json::json!({}))
        .unwrap();
    assert_eq!(wait_for_ape_commits(&mut host, 1), 1);

    let last = host.adp_audit().last().unwrap();
    assert!(!last.accepted);
    assert!(last.reason.contains("missing capability browser.devtools"));
}

#[test]
fn p023_v02_six_adp_domains_and_console_dispatch_on_native_app() {
    let stage = TempDir::new().unwrap();
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture_root(), cfg.path().to_path_buf())
        .with_webview_probe(auto_scape::webview_probe::WebViewProbeOptions {
            enabled: true,
            desktop_mode: true,
            profile_dir: cfg.path().join("wv"),
            ..Default::default()
        });

    // Open app://auto.demo.counter/ and step to mount live AseSessionHost
    host.navigate("app://auto.demo.counter/").unwrap();
    host.step();
    host.step();
    let counter_tab_idx = host.active_index();
    let counter_tab_id = host.active_tab().id;
    assert_eq!(host.sessions_metrics().loads, 1);

    let abc = compile_text_str_abc(&ase_devtools_source(counter_tab_id)).unwrap();
    let pkg = build_apepkg(
        stage.path(),
        "ase_devtools",
        &ase_devtools_pac(
            "autoscape.ase-devtools",
            r#"["ui.render", "code.abc", "storage.plugin", "browser.devtools"]"#,
        ),
        "devtools.abc",
        &abc,
    );
    host.ape_host_mut().install_package(&pkg).unwrap();

    let (_dt_idx, tid) = host
        .open_ape_tool_tab("autoscape.ase-devtools", "devtools", serde_json::json!({}))
        .unwrap();

    // Query all 6 Chrome-DevTools-equivalent domains via APE plugin -> ADP host_action
    for (action, expected_method, expected_key) in [
        ("elements", "adp.elements.snapshot", "has_package_vtree"),
        ("console", "adp.console.snapshot", "nav_log"),
        ("state", "adp.state.snapshot", "session_metrics"),
        ("network", "adp.network.snapshot", "proxy_status"),
        ("profiler", "adp.profiler.snapshot", "ase_metrics"),
        ("application", "adp.application.snapshot", "installed_plugins"),
    ] {
        host.dispatch_ape_tab_event(&tid, action, serde_json::json!({}))
            .unwrap();
        assert_eq!(wait_for_ape_commits(&mut host, 1), 1);
        let resp = host.adp_last_response();
        assert_eq!(resp["ok"], true, "domain {action} failed: {resp}");
        assert_eq!(resp["method"], expected_method);
        assert_eq!(resp["kernel"], "native_app");
        assert!(
            resp["data"].get(expected_key).is_some(),
            "missing key {expected_key} in {resp}"
        );
    }

    // Dispatch click_index=0 from Auto Console onto app://auto.demo.counter/
    let clicks_before = host.sessions_metrics().clicks_offered;
    host.select_tab(counter_tab_idx).unwrap();
    host.dispatch_ape_tab_event(&tid, "console_click0", serde_json::json!({}))
        .unwrap();
    assert_eq!(wait_for_ape_commits(&mut host, 1), 1);
    let disp = host.adp_last_response();
    assert_eq!(disp["ok"], true, "dispatch failed: {disp}");
    assert!(
        host.sessions_metrics().clicks_offered > clicks_before,
        "adp.console.dispatch did not drive real AseSessionHost click"
    );
}

#[test]
fn p023_v03_autodown_doc_inspection_and_non_node_dispatch_refusal() {
    let stage = TempDir::new().unwrap();
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture_root(), cfg.path().to_path_buf())
        .with_webview_probe(auto_scape::webview_probe::WebViewProbeOptions {
            enabled: true,
            desktop_mode: true,
            profile_dir: cfg.path().join("wv"),
            ..Default::default()
        });
    let gallery_tab_id = host.active_tab().id;

    // Elements snapshot works cleanly on native shell (Gallery)
    let elem = host.adp_execute_builtin(AdpRequest {
        method: "adp.elements.snapshot".into(),
        tab_id: Some(gallery_tab_id),
        params: serde_json::Value::Null,
    });
    assert!(elem.ok);
    assert_eq!(elem.kernel, "native_shell");

    // Console dispatch refused on non-Node tab
    let bad_disp = host.adp_execute_builtin(AdpRequest {
        method: "adp.console.dispatch".into(),
        tab_id: Some(gallery_tab_id),
        params: serde_json::json!({"click_index": 0}),
    });
    assert!(!bad_disp.ok);
    assert!(bad_disp.err.contains("requires a native app:// tab"));

    // Chromium DevTools call refused on non-WebView tab
    let bad_wv = host.adp_execute_builtin(AdpRequest {
        method: "adp.webview.open_devtools".into(),
        tab_id: Some(gallery_tab_id),
        params: serde_json::Value::Null,
    });
    assert!(!bad_wv.ok);
    assert!(bad_wv.err.contains("not a WebView2 page"));

    // Unknown method cleanly rejected
    let unk = host.adp_execute_builtin(AdpRequest {
        method: "adp.nonexistent".into(),
        tab_id: None,
        params: serde_json::Value::Null,
    });
    assert!(!unk.ok);
    assert!(unk.err.contains("unknown ADP method"));
    let _ = stage;
}

#[test]
fn p023_v04_dual_kernel_routing_and_windows_webview2_devtools() {
    let stage = TempDir::new().unwrap();
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture_root(), cfg.path().to_path_buf())
        .with_webview_probe(auto_scape::webview_probe::WebViewProbeOptions {
            enabled: true,
            desktop_mode: true,
            profile_dir: cfg.path().join("wv"),
            ..Default::default()
        });

    host.navigate("app://auto.demo.counter/").unwrap();
    host.step();
    let app_tab_id = host.active_tab().id;

    let abc = compile_text_str_abc(&ase_devtools_source(app_tab_id)).unwrap();
    let pkg = build_apepkg(
        stage.path(),
        "ase_devtools_dual",
        &ase_devtools_pac(
            "autoscape.ase-devtools",
            r#"["ui.render", "code.abc", "storage.plugin", "browser.devtools"]"#,
        ),
        "devtools.abc",
        &abc,
    );
    host.ape_host_mut().install_package(&pkg).unwrap();

    // 1. Native app:// tab -> DualKernelDevToolsOutcome::NativeAdp & opens APE DevTools tab
    let outcome = host
        .open_dual_kernel_devtools(Some("autoscape.ase-devtools"))
        .unwrap();
    match outcome {
        DualKernelDevToolsOutcome::NativeAdp {
            tab_index,
            ape_tab_id,
            snapshot,
        } => {
            assert!(tab_index.is_some());
            assert!(ape_tab_id.is_some());
            assert!(snapshot.ok);
            assert_eq!(snapshot.kernel, "native_app");
        }
        other => panic!("expected NativeAdp, got {other:?}"),
    }

    // 2. WebView2 https:// tab -> DualKernelDevToolsOutcome::ChromiumDevTools with cross-engine context
    let _wv_tab_id = host.new_tab();
    host.navigate("https://example.com/").unwrap();
    let wv_tab_id = host.active_tab().id;
    let wv_gen = host.active_tab().pending.as_ref().unwrap().generation;
    host.apply_webview_outcome(auto_scape::webview_probe::WebViewOutcome::Committed {
        tab_id: wv_tab_id,
        generation: wv_gen,
        url: "https://example.com/".into(),
        title: "Example Domain".into(),
        can_go_back: false,
        can_go_forward: false,
        nav_kind: auto_scape::webview_probe::NAV_KIND_NEW_DOCUMENT,
    });
    let wv_outcome = host
        .open_dual_kernel_devtools(Some("autoscape.ase-devtools"))
        .unwrap();
    match wv_outcome {
        DualKernelDevToolsOutcome::ChromiumDevTools {
            url, proxy_status, ..
        } => {
            assert!(url.contains("example.com"), "unexpected url {url}");
            // PLAN-054: ProxyManager::open defaults to fixed SOCKS5 (127.0.0.1:10808).
            assert_eq!(proxy_status["mode"], "fixed");
        }
        other => panic!("expected ChromiumDevTools, got {other:?}"),
    }

    // 3. Direct Windows WebView2 OpenDevToolsWindow() verification on Evergreen
    #[cfg(target_os = "windows")]
    {
        use std::sync::{Arc, Mutex};
        use webview2_com::Microsoft::Web::WebView2::Win32::{
            CreateCoreWebView2EnvironmentWithOptions, ICoreWebView2, ICoreWebView2Controller,
            ICoreWebView2Environment, ICoreWebView2Environment5,
        };
        use webview2_com::{
            BrowserProcessExitedEventHandler, CoreWebView2EnvironmentOptions,
            CreateCoreWebView2ControllerCompletedHandler,
            CreateCoreWebView2EnvironmentCompletedHandler,
        };
        use windows::core::{w, Interface, HSTRING, PCWSTR};
        use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
        use windows::Win32::System::Com::{
            CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED,
        };
        use windows::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, PeekMessageW,
            RegisterClassW, TranslateMessage, CW_USEDEFAULT, MSG, PM_REMOVE, WINDOW_EX_STYLE,
            WNDCLASSW, WS_OVERLAPPEDWINDOW,
        };

        unsafe extern "system" fn wp(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            DefWindowProcW(h, m, w, l)
        }
        fn pump_until(timeout: Duration, mut pred: impl FnMut() -> bool) -> bool {
            let t0 = Instant::now();
            unsafe {
                let mut msg = MSG::default();
                while t0.elapsed() < timeout {
                    while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                    if pred() {
                        return true;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
            pred()
        }

        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let cls = w!("P023DevToolsWnd");
        let hinst = unsafe { GetModuleHandleW(None).unwrap_or_default() };
        unsafe {
            let _ = RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(wp),
                hInstance: hinst.into(),
                lpszClassName: cls,
                ..Default::default()
            });
        }
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                cls,
                w!("P023"),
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
        let udf = TempDir::new().unwrap();
        let udf_w = HSTRING::from(udf.path().to_string_lossy().as_ref());
        let env_res: Arc<Mutex<Option<ICoreWebView2Environment>>> = Arc::new(Mutex::new(None));
        let er2 = env_res.clone();
        let eh = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |_, env| {
            *er2.lock().unwrap() = env;
            Ok(())
        }));
        unsafe {
            let opts: webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2EnvironmentOptions =
                CoreWebView2EnvironmentOptions::default().into();
            CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &udf_w, &opts, &eh).unwrap();
        }
        assert!(pump_until(Duration::from_secs(20), || env_res.lock().unwrap().is_some()));
        let env = env_res.lock().unwrap().take().unwrap();
        let exited = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let ex2 = exited.clone();
        if let Ok(env5) = env.cast::<ICoreWebView2Environment5>() {
            let mut tok = 0i64;
            let bh = BrowserProcessExitedEventHandler::create(Box::new(move |_, _| {
                ex2.store(true, std::sync::atomic::Ordering::SeqCst);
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
        let open_res = unsafe { wv.OpenDevToolsWindow() };
        assert!(open_res.is_ok(), "OpenDevToolsWindow failed: {:?}", open_res);
        // Pump briefly so the DevTools window request processes cleanly, then close
        let _ = pump_until(Duration::from_millis(500), || false);
        unsafe {
            let _ = ctrl.Close();
        }
        drop(wv);
        drop(ctrl);
        assert!(pump_until(Duration::from_secs(20), || {
            exited.load(std::sync::atomic::Ordering::SeqCst)
        }));
        drop(env);
        unsafe {
            let _ = DestroyWindow(hwnd);
            CoUninitialize();
        }
    }
}

#[test]
fn p023_v05_devtools_fault_isolation_and_revoke_blocks_adp() {
    let stage = TempDir::new().unwrap();
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture_root(), cfg.path().to_path_buf())
        .with_webview_probe(auto_scape::webview_probe::WebViewProbeOptions {
            enabled: true,
            desktop_mode: true,
            profile_dir: cfg.path().join("wv"),
            ..Default::default()
        });
    host.ape_host_mut().set_exec_config(EditorTabExecConfig {
        max_steps: 20_000,
        max_frames: 32,
        max_slot_bytes: 2 * 1024 * 1024,
        wall_ms: 80,
    });

    host.navigate("app://auto.demo.counter/").unwrap();
    host.step();
    let counter_idx = host.active_index();
    let counter_tab_id = host.active_tab().id;

    let abc = compile_text_str_abc(&ase_devtools_source(counter_tab_id)).unwrap();
    let pkg = build_apepkg(
        stage.path(),
        "ase_devtools_iso",
        &ase_devtools_pac(
            "autoscape.ase-devtools",
            r#"["ui.render", "code.abc", "storage.plugin", "browser.devtools"]"#,
        ),
        "devtools.abc",
        &abc,
    );
    host.ape_host_mut().install_package(&pkg).unwrap();

    let (_idx, tid) = host
        .open_ape_tool_tab("autoscape.ase-devtools", "devtools", serde_json::json!({}))
        .unwrap();
    host.dispatch_ape_tab_event(&tid, "elements", serde_json::json!({}))
        .unwrap();
    assert_eq!(wait_for_ape_commits(&mut host, 1), 1);
    let good_view = host.ape_host().tab_snapshot(&tid).unwrap().view.clone();

    // Infinite loop inside DevTools plugin faults ONLY the DevTools tab & keeps last_good_view
    host.dispatch_ape_tab_event(&tid, "hang", serde_json::json!({}))
        .unwrap();
    assert_eq!(wait_for_ape_commits(&mut host, 1), 1);
    let faulted = host.ape_host().tab_snapshot(&tid).unwrap();
    assert_eq!(faulted.status, TabInstanceStatus::Faulted);
    assert_eq!(faulted.view, good_view);

    // Target Counter app:// remains completely healthy & interactive
    host.select_tab(counter_idx).unwrap();
    let clicks_before = host.sessions_metrics().clicks_offered;
    host.click(0).unwrap();
    host.step();
    assert!(host.sessions_metrics().clicks_offered > clicks_before);

    // Revoking DevTools plugin immediately marks tab Faulted and blocks future ADP open
    host.revoke_ape_plugin("autoscape.ase-devtools").unwrap();
    assert!(host
        .open_dual_kernel_devtools(Some("autoscape.ase-devtools"))
        .is_err());
}
