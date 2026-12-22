//! PLAN-024 (APE Phase 4) 集成验收测试：
//! - V-01：Tier 2 独立 OS 扩展进程（`auto-scape --ape-ext-host`）零插件改动运行 Phase 2/3 插件
//! - V-02：扩展进程强杀硬崩溃隔离（`app://` 原生会话零中断 + 工具页签 `Faulted` 保留 `last_good_view` + 重启递增 epoch 恢复）
//! - V-03：在途阻塞/死循环请求遇到扩展进程强杀有界失败（零死锁）并可重启恢复
//! - V-04：纯 ABC 远程 `app://` 字节码束（`ace.avab.v2`）经 TLS 下载→校验→零源码编译挂载→点击递增值→干净关闭
//! - V-05：纯 ABC 单元篡改（`BytecodeVerifyFailed`）与版本不兼容（`IncompatibleRuntime`）Fail-Closed 拒绝

#![cfg(windows)]

use auto_ape::av::compile_text_str_abc;
use auto_ape::store::pack_apepkg;
use auto_ape::{EditorTabExecConfig, TabInstanceStatus, UiNode};
use auto_scape::ape_host::ApeExecutionTier;
use auto_scape::browser_shell::{shell_app_table, AutoscapeHost};
use auto_scape::proxy_manager::ProxyPolicyOwner;
use auto_scape::remote_app::{
    produce_remote_abc_app_bundle, resolve_app_target, sha256_hex, AceRemoteAppBundle,
    AdmissionPolicy, AppRouteTarget, ArtifactKind, RemoteAppClient, RemoteAppManifest,
    RemoteAppRefusal, RemoteAppSlot, RemotePublisherEntry, RemotePublisherRegistry,
    DEFAULT_ACE_PROFILE, DEFAULT_AGE_SCHEMA,
};
use auto_ui_runtime::ui::ace_node_desktop::{
    host_session_display, host_session_stats, push_session_event, StepOutcome,
};
use auto_ui_runtime::ui::ace_state_bridge::AceStateValue;
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tempfile::TempDir;

fn fixture_root() -> PathBuf {
    match std::env::var("ASE_M0_TEXT_ROOT") {
        Ok(p) => PathBuf::from(p),
        Err(_) => PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../auto-lang/experimental/ase-m0/fixtures"),
    }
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

fn counter_source() -> &'static str {
    r#"
node Counter {
    model {
        var count int = 0
    }
    msg {
        Dec,
        Reset,
        Inc,
    }
    view {
        col {
            text "ASE M0 Counter A"
            row {
                button "-" { onclick: .Dec }
                button "Reset" { onclick: .Reset }
                button "+" { onclick: .Inc }
            }
        }
    }
    on {
        .Dec -> { .count = .count - 1 }
        .Reset -> { .count = 0 }
        .Inc -> { .count = .count + 1 }
    }
}
"#
}

fn proxy_plugin_source() -> Vec<u8> {
    r#"fn main(input str) str {
    if input.contains("\"action\":\"hang\"") {
        while true {}
    }
    if input.contains("\"action\":\"switch_socks5\"") {
        return "{\"title\":\"Proxy: SOCKS5\",\"view\":{\"kind\":\"text\",\"value\":\"socks5:1080\"},\"host_action\":{\"type\":\"browser.proxy.apply\",\"config\":{\"mode\":\"fixed\",\"endpoint\":{\"scheme\":\"socks5\",\"host\":\"127.0.0.1\",\"port\":1080},\"bypass_list\":[]}}}"
    }
    if input.contains("\"action\":\"ping\"") {
        return "{\"title\":\"Proxy: Ping\",\"view\":{\"kind\":\"text\",\"value\":\"proxy-recovered\"}}"
    }
    return "{\"title\":\"Proxy Switcher\",\"view\":{\"kind\":\"text\",\"value\":\"ready\"}}"
}"#
    .as_bytes()
    .to_vec()
}

fn devtools_plugin_source() -> Vec<u8> {
    r#"fn main(input str) str {
    if input.contains("\"action\":\"inspect_elements\"") {
        return "{\"title\":\"ASE DevTools: Elements\",\"view\":{\"kind\":\"column\",\"children\":[{\"kind\":\"text\",\"value\":\"Elements Snapshot Requested\"},{\"kind\":\"badge\",\"label\":\"adp/v1\"}]},\"host_action\":{\"type\":\"adp.request\",\"request\":{\"method\":\"adp.elements.snapshot\",\"params\":{}}}}"
    }
    return "{\"title\":\"ASE DevTools\",\"view\":{\"kind\":\"text\",\"value\":\"devtools-ready\"}}"
}"#
    .as_bytes()
    .to_vec()
}

fn ext_host_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_auto-scape"))
}

fn int_state(states: &[(String, AceStateValue)], key: &str) -> i32 {
    states
        .iter()
        .find(|(k, _)| k == key)
        .and_then(|(_, v)| match v {
            AceStateValue::Int(i) => Some(*i),
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing int state `{key}` in {states:?}"))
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
        pub fn ok(content_type: &str, body: Vec<u8>) -> Self {
            Self {
                status: 200,
                headers: vec![("Content-Type".to_string(), content_type.to_string())],
                body,
            }
        }
    }

    pub struct TestSite {
        pub port: u16,
        pub _seen: Arc<Mutex<Vec<String>>>,
        pub routes: Arc<Mutex<HashMap<String, Endpoint>>>,
    }

    fn mint_certificate(authority: &str) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let mut ca_params = rcgen::CertificateParams::new(Vec::new()).unwrap();
        ca_params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        ca_params.distinguished_name.push(
            rcgen::DnType::CommonName,
            format!("AutoScape Plan024 CA {authority}"),
        );
        ca_params.key_usages = vec![
            rcgen::KeyUsagePurpose::DigitalSignature,
            rcgen::KeyUsagePurpose::KeyCertSign,
            rcgen::KeyUsagePurpose::CrlSign,
        ];
        let ca_key = rcgen::KeyPair::generate().unwrap();
        let ca_cert = ca_params.self_signed(&ca_key).unwrap();

        let mut server_params =
            rcgen::CertificateParams::new(vec!["localhost".to_string()]).unwrap();
        server_params
            .distinguished_name
            .push(rcgen::DnType::CommonName, "localhost");
        let server_key = rcgen::KeyPair::generate().unwrap();
        let server_cert = server_params
            .signed_by(&server_key, &ca_cert, &ca_key)
            .unwrap();
        (
            server_cert.der().to_vec(),
            server_key.serialize_der().to_vec(),
            ca_cert.pem().as_bytes().to_vec(),
        )
    }

    pub fn spawn(authority: &str) -> (TestSite, Vec<u8>) {
        let (cert_der, key_der, ca_pem) = mint_certificate(authority);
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
        let seen = Arc::new(Mutex::new(Vec::new()));
        let routes = Arc::new(Mutex::new(HashMap::new()));
        let config = Arc::new(config);
        let accept_seen = Arc::clone(&seen);
        let accept_routes = Arc::clone(&routes);
        let accept_config = Arc::clone(&config);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { break };
                let config = Arc::clone(&accept_config);
                let seen = Arc::clone(&accept_seen);
                let routes = Arc::clone(&accept_routes);
                std::thread::spawn(move || serve_connection(stream, config, seen, routes));
            }
        });
        (TestSite { port, _seen: seen, routes }, ca_pem)
    }

    fn serve_connection(
        stream: std::net::TcpStream,
        config: Arc<rustls::ServerConfig>,
        seen: Arc<Mutex<Vec<String>>>,
        routes: Arc<Mutex<HashMap<String, Endpoint>>>,
    ) {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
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
                    if head.windows(4).any(|w| w == b"\r\n\r\n") || head.len() > 8192 {
                        break;
                    }
                }
                Err(_) => return,
            }
        }
        let req_line = String::from_utf8_lossy(&head);
        let path = req_line
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .unwrap_or("/")
            .to_string();
        seen.lock().unwrap().push(path.clone());
        let ep = routes.lock().unwrap().get(&path).cloned().unwrap_or(Endpoint {
            status: 404,
            headers: vec![],
            body: b"not found".to_vec(),
        });
        let mut hdr = format!(
            "HTTP/1.1 {} {}\r\nContent-Length: {}\r\nConnection: close\r\n",
            ep.status,
            if ep.status == 200 { "OK" } else { "ERR" },
            ep.body.len()
        );
        for (k, v) in &ep.headers {
            hdr.push_str(&format!("{k}: {v}\r\n"));
        }
        hdr.push_str("\r\n");
        let _ = tls.write_all(hdr.as_bytes());
        let _ = tls.write_all(&ep.body);
        let _ = tls.flush();
    }
}

#[test]
fn p024_t1_tier2_ext_host_process_runs_plugins_in_separate_os_pid() {
    let root = TempDir::new().unwrap();
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture_root(), cfg.path().to_path_buf());
    let (epoch, ext_pid) = host
        .enable_tier2_extension_host(ext_host_bin())
        .expect("spawn Tier 2 extension host process");
    assert_eq!(epoch, 1);
    assert_ne!(ext_pid, std::process::id(), "ext host must run in separate OS PID");
    assert_eq!(host.ape_host().execution_tier(), ApeExecutionTier::Tier2ExtensionHostProcess);
    assert!(host.ape_ext_host_alive());

    // Zero plugin changes: unchanged Phase 2 Proxy + Phase 3 DevTools .apepkg plugins
    let proxy_abc = compile_text_str_abc(&proxy_plugin_source()).unwrap();
    let proxy_pac = r#"{
  schema: "ape.plugin/v2"
  id: "autoscape.proxy-switcher"
  version: "1.0.0"
  host: "autoscape"
  permissions: ["ui.render", "code.abc", "browser.proxy"]
  contributes: [
    { id: "proxy-tab", point: "ui.editor_tab/v1", payload: "abc", file: "proxy.abc" }
  ]
}"#;
    let proxy_apkg = build_apepkg(root.path(), "proxy", proxy_pac, "proxy.abc", &proxy_abc);
    host.ape_host_mut().sideload(&proxy_apkg).unwrap();

    let devtools_abc = compile_text_str_abc(&devtools_plugin_source()).unwrap();
    let devtools_pac = r#"{
  schema: "ape.plugin/v2"
  id: "autoscape.ase-devtools"
  version: "1.0.0"
  host: "autoscape"
  permissions: ["ui.render", "code.abc", "browser.devtools"]
  contributes: [
    { id: "devtools-tab", point: "ui.editor_tab/v1", payload: "abc", file: "devtools.abc" }
  ]
}"#;
    let devtools_apkg = build_apepkg(
        root.path(),
        "devtools",
        devtools_pac,
        "devtools.abc",
        &devtools_abc,
    );
    host.ape_host_mut().sideload(&devtools_apkg).unwrap();

    // Open and drive both plugins inside the isolated OS child process
    let (_p_idx, proxy_tab_id) = host
        .open_ape_tool_tab("autoscape.proxy-switcher", "proxy", serde_json::json!({}))
        .unwrap();
    host.dispatch_ape_tab_event(&proxy_tab_id, "switch_socks5", serde_json::json!({}))
        .unwrap();
    assert_eq!(wait_for_ape_commits(&mut host, 1), 1);
    assert!(matches!(
        host.proxy_manager().owner(),
        ProxyPolicyOwner::ApePlugin(id) if id == "autoscape.proxy-switcher"
    ));

    let (_d_idx, dt_tab_id) = host
        .open_ape_tool_tab("autoscape.ase-devtools", "devtools", serde_json::json!({}))
        .unwrap();
    host.dispatch_ape_tab_event(&dt_tab_id, "inspect_elements", serde_json::json!({}))
        .unwrap();
    assert_eq!(wait_for_ape_commits(&mut host, 1), 1);
    assert_eq!(host.adp_audit().len(), 1);
    assert!(host.adp_audit()[0].accepted);

    let snap = host.ape_host().tab_snapshot(&dt_tab_id).unwrap();
    assert_eq!(snap.status, TabInstanceStatus::Active);
    assert_eq!(snap.title, "ASE DevTools: Elements");
    let _ = host.close_all();
}

#[test]
fn p024_t2_tier2_hard_crash_isolation_preserves_shell_and_last_good_view_and_recovers() {
    let root = TempDir::new().unwrap();
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture_root(), cfg.path().to_path_buf());
    let (epoch1, pid1) = host
        .enable_tier2_extension_host(ext_host_bin())
        .expect("spawn Tier 2 ext host");
    assert_eq!(epoch1, 1);

    // 1. Open native app://auto.demo.counter/ tab alongside a Tier 2 APE tool tab
    host.navigate("app://auto.demo.counter/").unwrap();
    host.step();
    let app_session = host.tabs()[0].committed.as_ref().unwrap().session.unwrap();
    let app_ui = host.session_host().ui_session_of(app_session).expect("counter ui session");
    push_session_event(app_ui, 0, 2); // + -> count = 1
    host.step();
    assert_eq!(
        int_state(&host.session_host().engine_states(app_session).unwrap(), "count"),
        1
    );

    let proxy_abc = compile_text_str_abc(&proxy_plugin_source()).unwrap();
    let proxy_pac = r#"{
  schema: "ape.plugin/v2"
  id: "autoscape.proxy-switcher"
  version: "1.0.0"
  host: "autoscape"
  permissions: ["ui.render", "code.abc", "browser.proxy"]
  contributes: [
    { id: "proxy-tab", point: "ui.editor_tab/v1", payload: "abc", file: "proxy.abc" }
  ]
}"#;
    let proxy_apkg = build_apepkg(root.path(), "proxy", proxy_pac, "proxy.abc", &proxy_abc);
    host.ape_host_mut().sideload(&proxy_apkg).unwrap();

    let (_idx, tab_id) = host
        .open_ape_tool_tab("autoscape.proxy-switcher", "proxy", serde_json::json!({}))
        .unwrap();
    host.dispatch_ape_tab_event(&tab_id, "switch_socks5", serde_json::json!({}))
        .unwrap();
    assert_eq!(wait_for_ape_commits(&mut host, 1), 1);

    let last_good = host.ape_host().tab_snapshot(&tab_id).unwrap();
    assert_eq!(last_good.status, TabInstanceStatus::Active);
    assert_eq!(
        last_good.view,
        Some(UiNode::Text {
            value: "socks5:1080".into()
        })
    );

    // 2. Simulate hard process crash (TerminateProcess / child.kill) in extension host
    let killed_pid = host
        .ape_host_mut()
        .force_kill_extension_host_for_test()
        .expect("kill child ext host");
    assert_eq!(killed_pid, pid1);
    assert!(!host.ape_ext_host_alive());

    // Shell poll transitions active APE tool tabs to Faulted while preserving last_good_view
    host.poll_ape_updates();
    let faulted = host.ape_host().tab_snapshot(&tab_id).unwrap();
    assert_eq!(faulted.status, TabInstanceStatus::Faulted);
    assert_eq!(
        faulted.view, last_good.view,
        "Faulted tab must retain last_good_view after hard extension host crash"
    );
    assert!(
        faulted.err.contains("crashed"),
        "expected crash error, got {:?}",
        faulted.err
    );

    // 3. AutoScape shell switches back to native app:// tab and stays completely unaffected
    host.select_tab(0).unwrap();
    host.step();
    let app_ui = host.session_host().ui_session_of(app_session).expect("counter ui session");
    push_session_event(app_ui, 0, 2); // + -> count = 2
    host.step();
    assert_eq!(
        int_state(&host.session_host().engine_states(app_session).unwrap(), "count"),
        2
    );

    // 4. Restart Extension Host -> new epoch, new OS PID, tab recovers on next event
    let (epoch2, pid2) = host
        .restart_ape_extension_host()
        .expect("restart ext host");
    assert_eq!(epoch2, 2);
    assert_ne!(pid2, pid1);
    assert!(host.ape_ext_host_alive());

    host.dispatch_ape_tab_event(&tab_id, "ping", serde_json::json!({}))
        .expect("dispatch on recovered ext host");
    assert_eq!(wait_for_ape_commits(&mut host, 1), 1);
    let recovered = host.ape_host().tab_snapshot(&tab_id).unwrap();
    assert_eq!(recovered.status, TabInstanceStatus::Active);
    assert_eq!(
        recovered.view,
        Some(UiNode::Text {
            value: "proxy-recovered".into()
        })
    );
    let _ = host.close_all();
}

#[test]
fn p024_t3_tier2_inflight_request_fails_cleanly_on_crash_without_deadlock() {
    let root = TempDir::new().unwrap();
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture_root(), cfg.path().to_path_buf());
    host.enable_tier2_extension_host(ext_host_bin())
        .expect("spawn Tier 2 ext host");

    host.ape_host_mut().set_exec_config(EditorTabExecConfig {
        max_steps: 50_000_000,
        max_frames: 64,
        max_slot_bytes: 16 * 1024 * 1024,
        wall_ms: 30_000,
    });

    let proxy_abc = compile_text_str_abc(&proxy_plugin_source()).unwrap();
    let proxy_pac = r#"{
  schema: "ape.plugin/v2"
  id: "autoscape.proxy-switcher"
  version: "1.0.0"
  host: "autoscape"
  permissions: ["ui.render", "code.abc"]
  contributes: [
    { id: "proxy-tab", point: "ui.editor_tab/v1", payload: "abc", file: "proxy.abc" }
  ]
}"#;
    let proxy_apkg = build_apepkg(root.path(), "proxy-hang", proxy_pac, "proxy.abc", &proxy_abc);
    host.ape_host_mut().sideload(&proxy_apkg).unwrap();

    let (_idx, tab_id) = host
        .open_ape_tool_tab("autoscape.proxy-switcher", "proxy", serde_json::json!({}))
        .unwrap();
    let expected_good = Some(UiNode::Text {
        value: "ready".into(),
    });
    assert_eq!(
        host.ape_host().tab_snapshot(&tab_id).unwrap().view,
        expected_good
    );

    // Send long-running infinite loop into child process, then kill child mid-flight
    host.dispatch_ape_tab_event(&tab_id, "hang", serde_json::json!({}))
        .unwrap();
    std::thread::sleep(Duration::from_millis(80));

    let t0 = Instant::now();
    host.ape_host_mut()
        .force_kill_extension_host_for_test()
        .expect("kill child mid-flight");
    let commits = wait_for_ape_commits(&mut host, 1);
    assert!(
        t0.elapsed() < Duration::from_secs(3),
        "in-flight Tier 2 crash recovery must not hang (took {:?})",
        t0.elapsed()
    );
    assert!(commits >= 1);

    let snap = host.ape_host().tab_snapshot(&tab_id).unwrap();
    assert_eq!(snap.status, TabInstanceStatus::Faulted);
    assert_eq!(snap.view, expected_good);

    // Restart and confirm recovery
    let (epoch2, _) = host.restart_ape_extension_host().unwrap();
    assert_eq!(epoch2, 2);
    host.dispatch_ape_tab_event(&tab_id, "ping", serde_json::json!({}))
        .unwrap();
    assert_eq!(wait_for_ape_commits(&mut host, 1), 1);
    assert_eq!(
        host.ape_host().tab_snapshot(&tab_id).unwrap().status,
        TabInstanceStatus::Active
    );
    let _ = host.close_all();
}

#[test]
fn p024_t4_pure_abc_remote_app_mounts_and_dispatches_with_zero_source_compile() {
    let (site, ca_pem) = tls_site::spawn("abc-v2");
    let local_apps = shell_app_table(&fixture_root());
    let mut registry = RemotePublisherRegistry::new();
    registry.register(RemotePublisherEntry {
        authority: "apps.example.org".to_string(),
        https_origin: format!("https://localhost:{}", site.port),
        publisher_id: "pub.example.org".to_string(),
        manifest_path_prefix: "/apps/".to_string(),
    });

    // Producer builds pure ABC bundle (AceRemoteAppBundle v2) with zero .at source text inside
    let bundle = produce_remote_abc_app_bundle(counter_source(), "counter-a/main.at")
        .expect("produce AceRemoteAppBundle");
    let bundle_bytes = serde_json::to_vec(&bundle).unwrap();
    let bundle_text = String::from_utf8_lossy(&bundle_bytes);
    assert!(
        !bundle_text.contains("model {") && !bundle_text.contains("onclick:"),
        "pure ABC remote app bundle must carry zero .at source code"
    );
    let bundle_sha = sha256_hex(&bundle_bytes);

    let manifest = RemoteAppManifest {
        app_id: "apps.example.org/counter".to_string(),
        publisher: "pub.example.org".to_string(),
        version: "2.0.0".to_string(),
        artifact_kind: ArtifactKind::AceBytecode,
        artifact_url: "/apps/counter/2.0.0/counter.avab.v2.json".to_string(),
        artifact_sha256: bundle_sha.clone(),
        ace_profile: DEFAULT_ACE_PROFILE.to_string(),
        age_schema: DEFAULT_AGE_SCHEMA.to_string(),
        entry_module: "counter-a/main.at".to_string(),
        capabilities: vec!["ac.runtime.text.v1".to_string()],
        logical_services: vec![],
    };
    {
        let mut routes = site.routes.lock().unwrap();
        routes.insert(
            "/apps/counter/manifest.json".to_string(),
            tls_site::Endpoint::ok("application/json", serde_json::to_vec(&manifest).unwrap()),
        );
        routes.insert(
            "/apps/counter/2.0.0/counter.avab.v2.json".to_string(),
            tls_site::Endpoint::ok("application/vnd.auto.ace-abc+json", bundle_bytes),
        );
    }

    let AppRouteTarget::Remote(route) =
        resolve_app_target("app://apps.example.org/counter/", &local_apps, &registry).unwrap()
    else {
        panic!("expected remote route");
    };
    let client = RemoteAppClient::with_ca_pem(&ca_pem).unwrap();
    let cache = TempDir::new().unwrap();
    let mut slot = RemoteAppSlot::new(cache.path().to_path_buf());
    let gen = slot.bump_generation();
    let cancel = AtomicBool::new(false);

    let (dl_manifest, dl_bytes, dl_sha) = client
        .fetch_and_validate_package(
            &route,
            &AdmissionPolicy::default(),
            &cancel,
            &slot.generation,
            gen,
        )
        .expect("download pure ABC remote bundle");
    assert_eq!(dl_sha, bundle_sha);

    let audit = slot
        .install_and_mount_bytecode(gen, &dl_manifest, &dl_bytes, &dl_sha, &route)
        .expect("mount pure ABC remote app with 0 source compiles");
    assert!(audit.mounted_ok);
    assert_eq!(audit.source_compiles, 0);
    assert_eq!(audit.artifact_kind, ArtifactKind::AceBytecode);

    let active = slot.active.as_mut().expect("active pure-ABC session");
    let eng_audit0 = active.bridge.execution_audit().unwrap();
    assert_eq!(eng_audit0.compile_count, 0, "consumer compile_count must be 0");

    let display = host_session_display(active.ui_session).expect("display");
    assert!(
        display.0.iter().flatten().any(|t| t.contains("ASE M0 Counter A")),
        "expected pure-ABC view text, got {display:?}"
    );

    // Target 2 = "+" -> Inc handler
    push_session_event(active.ui_session, 0, 2);
    assert!(matches!(active.bridge.step(), StepOutcome::Dispatched { .. }));
    let states = active.bridge.states(0).unwrap();
    assert_eq!(int_state(&states, "count"), 1);

    let eng_audit1 = active.bridge.execution_audit().unwrap();
    assert_eq!(eng_audit1.compile_count, 0);
    assert!(eng_audit1.handler_entries >= 1);

    let closed_ui_session = slot.close_active().unwrap().unwrap();
    assert!(host_session_stats(closed_ui_session).unwrap().closed);
}

#[test]
fn p024_t5_pure_abc_tamper_and_version_mismatch_rejected_fail_closed() {
    let route = auto_scape::remote_app::RemoteAppRoute {
        canonical: "app://apps.example.org/counter/".to_string(),
        app_id: "apps.example.org/counter".to_string(),
        authority: "apps.example.org".to_string(),
        route: "counter".to_string(),
        https_origin: "https://localhost:4443".to_string(),
        manifest_url: "https://localhost:4443/apps/counter/manifest.json".to_string(),
        expected_publisher: "pub.example.org".to_string(),
    };
    let manifest = RemoteAppManifest {
        app_id: "apps.example.org/counter".to_string(),
        publisher: "pub.example.org".to_string(),
        version: "2.0.0".to_string(),
        artifact_kind: ArtifactKind::AceBytecode,
        artifact_url: "/apps/counter/2.0.0/counter.avab.v2.json".to_string(),
        artifact_sha256: "deadbeef".to_string(),
        ace_profile: DEFAULT_ACE_PROFILE.to_string(),
        age_schema: DEFAULT_AGE_SCHEMA.to_string(),
        entry_module: "counter-a/main.at".to_string(),
        capabilities: vec![],
        logical_services: vec![],
    };

    let bundle = produce_remote_abc_app_bundle(counter_source(), "counter-a/main.at").unwrap();
    let cache = TempDir::new().unwrap();
    let mut slot = RemoteAppSlot::new(cache.path().to_path_buf());

    // 1. Flip 1 byte in AVAB payload -> BytecodeVerifyFailed
    let mut tampered: AceRemoteAppBundle = bundle.clone();
    let last_idx = tampered.program.units[0].abc_bytes.len() - 1;
    tampered.program.units[0].abc_bytes[last_idx] ^= 0xFF;
    let tampered_bytes = serde_json::to_vec(&tampered).unwrap();
    let g1 = slot.bump_generation();
    let err1 = slot
        .install_and_mount_bytecode(g1, &manifest, &tampered_bytes, "tampered", &route)
        .expect_err("tampered ABC must fail closed");
    assert!(
        matches!(err1, RemoteAppRefusal::BytecodeVerifyFailed(_)),
        "expected BytecodeVerifyFailed, got {err1:?}"
    );
    assert!(slot.active.is_none());

    // 2. Unsupported bundle version -> IncompatibleRuntime
    let mut wrong_ver = bundle;
    wrong_ver.format_version = "ace.avab.v99".to_string();
    let wrong_bytes = serde_json::to_vec(&wrong_ver).unwrap();
    let g2 = slot.bump_generation();
    let err2 = slot
        .install_and_mount_bytecode(g2, &manifest, &wrong_bytes, "wrong-ver", &route)
        .expect_err("wrong format_version must fail closed");
    assert!(
        matches!(err2, RemoteAppRefusal::IncompatibleRuntime(_)),
        "expected IncompatibleRuntime, got {err2:?}"
    );
    assert!(slot.active.is_none());
}
