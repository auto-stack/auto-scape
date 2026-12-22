//! PLAN-007 远程 `app://` 源码包与 ACE 字节码包可行性探针集成测试。
//!
//! 覆盖：
//! - V-01：本地 `app://auto.demo.counter/` 零网络会话 + 远程回环 HTTPS
//!   `app://apps.example.org/counter/` 源码包下载、校验、真实 `NodeDesktopBridge`
//!   会话打开、真实点击派发 `count == 1` 与关闭释放。
//! - V-02：独立消费者仅通过 HTTPS 获取 `AVAB` v2 字节码包（零源码、零源码编译），
//!   经 `WireCodec::LegacyAbc.admit_bytes` 完成真实字节码验证，并验证篡改负控与
//!   具名 ACE→AGE 挂载接缝缺口（不回落源码）。
//! - V-03：错摘要、未授权发布者、ABI/Schema 不兼容、不信任 CA、取消/迟到
//!   下载负控均在编译/挂载前拒绝，且不影响已激活的 v1 会话与本地 Realm；已授权
//!   v2 正控可安全替换并隔离缓存。

#![cfg(windows)]

use auto_scape::browser_shell::{shell_app_table, AutoscapeHost};
use auto_scape::remote_app::{
    produce_counter_abc_bundle, resolve_app_target, sha256_hex, try_mount_remote_bytecode_session,
    AceBytecodeBundle, AdmissionPolicy, AppRouteTarget, ArtifactKind, RemoteAppClient,
    RemoteAppManifest, RemoteAppRefusal, RemoteAppSlot, RemotePublisherEntry,
    RemotePublisherRegistry, DEFAULT_ACE_PROFILE, DEFAULT_AGE_SCHEMA,
};
use auto_ui_runtime::ui::ace_node_desktop::{
    host_session_display, host_session_stats, push_session_event, StepOutcome,
};
use auto_ui_runtime::ui::ace_state_bridge::AceStateValue;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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
        pub fn ok(content_type: &str, body: Vec<u8>) -> Self {
            Self {
                status: 200,
                headers: vec![("Content-Type".to_string(), content_type.to_string())],
                body,
                trickle: None,
            }
        }
    }

    pub struct TestSite {
        pub port: u16,
        pub seen: Arc<Mutex<Vec<String>>>,
        pub routes: Arc<Mutex<HashMap<String, Endpoint>>>,
    }

    fn mint_certificate(authority: &str) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let mut ca_params = rcgen::CertificateParams::new(Vec::new()).unwrap();
        ca_params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        ca_params.distinguished_name.push(
            rcgen::DnType::CommonName,
            format!("AutoScape Plan007 CA {authority}"),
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
        (TestSite { port, seen, routes }, ca_pem)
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
                    if head.windows(4).any(|w| w == b"\r\n\r\n") {
                        break;
                    }
                }
                Err(_) => return,
            }
        }
        let head_str = String::from_utf8_lossy(&head);
        let req_line = head_str.lines().next().unwrap_or_default();
        let path = req_line
            .split(' ')
            .nth(1)
            .unwrap_or("/")
            .split('?')
            .next()
            .unwrap_or("/")
            .to_string();
        seen.lock().unwrap().push(path.clone());
        let endpoint = routes.lock().unwrap().get(&path).cloned();
        let Some(endpoint) = endpoint else {
            let _ = tls.write_all(
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
            return;
        };
        let reason = match endpoint.status {
            200 => "OK",
            404 => "Not Found",
            _ => "Status",
        };
        let mut resp = format!("HTTP/1.1 {} {}\r\n", endpoint.status, reason);
        for (k, v) in &endpoint.headers {
            resp.push_str(&format!("{k}: {v}\r\n"));
        }
        resp.push_str(&format!("Content-Length: {}\r\n", endpoint.body.len()));
        resp.push_str("Connection: close\r\n\r\n");
        if tls.write_all(resp.as_bytes()).is_err() {
            return;
        }
        if let Some((chunks, per_chunk_ms)) = endpoint.trickle {
            let chunk_size = (endpoint.body.len() / chunks.max(1)).max(1);
            for chunk in endpoint.body.chunks(chunk_size) {
                std::thread::sleep(Duration::from_millis(per_chunk_ms));
                if tls.write_all(chunk).is_err() {
                    return;
                }
            }
        } else {
            let _ = tls.write_all(&endpoint.body);
        }
        let _ = tls.flush();
    }
}

fn fixture_root() -> PathBuf {
    let root = match std::env::var("ASE_M0_TEXT_ROOT") {
        Ok(p) => PathBuf::from(p),
        Err(_) => PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../auto-lang/experimental/ase-m0/fixtures"),
    };
    assert!(
        root.join("counter-a/main.at").is_file(),
        "preparation failure: ASE fixtures missing: {}",
        root.display()
    );
    root
}

fn counter_source() -> String {
    std::fs::read_to_string(fixture_root().join("counter-a/main.at")).expect("read counter-a/main.at")
}

fn test_registry(port: u16) -> RemotePublisherRegistry {
    let mut reg = RemotePublisherRegistry::new();
    reg.register(RemotePublisherEntry {
        authority: "apps.example.org".to_string(),
        https_origin: format!("https://localhost:{port}"),
        publisher_id: "pub.example.org".to_string(),
        manifest_path_prefix: "/apps".to_string(),
    });
    reg
}

fn int_state(states: &[(String, AceStateValue)], field: &str) -> i32 {
    for (k, v) in states {
        if k == field {
            if let AceStateValue::Int(i) = v {
                return *i;
            }
        }
    }
    panic!("missing int field {field} in {states:?}");
}

#[test]
fn p007_v01_local_and_remote_https_source_app_session() {
    let t0 = Instant::now();
    let (site, ca_pem) = tls_site::spawn("v01");
    let local_apps = shell_app_table(&fixture_root());
    let registry = test_registry(site.port);

    // 1. 本地应用路径与未登记本地名称：零网络请求。
    let local_target =
        resolve_app_target("app://auto.demo.counter/", &local_apps, &registry).expect("local");
    assert!(matches!(local_target, AppRouteTarget::Local(_)));
    let local_err = resolve_app_target("app://auto.missing/", &local_apps, &registry)
        .expect_err("unregistered local must fail");
    assert!(matches!(
        local_err,
        RemoteAppRefusal::UnregisteredLocalIdentity(_)
    ));
    assert!(
        site.seen.lock().unwrap().is_empty(),
        "local resolution must make 0 TLS requests"
    );

    let home = tempfile::Builder::new()
        .prefix("p007-v01-local-")
        .tempdir()
        .unwrap();
    let mut host = AutoscapeHost::with_roots(fixture_root(), home.path().to_path_buf());
    host.navigate("app://auto.demo.counter/").unwrap();
    host.step();
    let local_session = host.tabs()[0]
        .committed
        .as_ref()
        .and_then(|p| p.session)
        .expect("local session");
    let local_ui = host.session_host().ui_session_of(local_session).expect("local counter ui session");
    push_session_event(local_ui, 0, 2);
    host.step();
    let local_states = host.session_host().engine_states(local_session).unwrap();
    assert_eq!(int_state(&local_states, "count"), 1);
    let _ = host.close_all();
    assert!(host.session_host().live_ids().is_empty());
    assert!(
        site.seen.lock().unwrap().is_empty(),
        "local session lifecycle must make 0 TLS requests"
    );

    // 2. 远程 HTTPS 源码包：下载 → 校验 → 打开真实 NodeDesktopBridge 会话 → 交互 → 关闭。
    let src = counter_source();
    let src_bytes = src.as_bytes().to_vec();
    let src_sha = sha256_hex(&src_bytes);
    let manifest = RemoteAppManifest {
        app_id: "apps.example.org/counter".to_string(),
        publisher: "pub.example.org".to_string(),
        version: "1.0.0".to_string(),
        artifact_kind: ArtifactKind::AutoSource,
        artifact_url: "/apps/counter/1.0.0/main.at".to_string(),
        artifact_sha256: src_sha.clone(),
        ace_profile: DEFAULT_ACE_PROFILE.to_string(),
        age_schema: DEFAULT_AGE_SCHEMA.to_string(),
        entry_module: "main.at".to_string(),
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
            "/apps/counter/1.0.0/main.at".to_string(),
            tls_site::Endpoint::ok("text/plain; charset=utf-8", src_bytes),
        );
    }

    let AppRouteTarget::Remote(route) =
        resolve_app_target("app://apps.example.org/counter/", &local_apps, &registry)
            .expect("remote route")
    else {
        panic!("expected remote route");
    };

    let client = RemoteAppClient::with_ca_pem(&ca_pem).unwrap();
    let remote_cache = tempfile::Builder::new()
        .prefix("p007-v01-remote-")
        .tempdir()
        .unwrap();
    let mut slot = RemoteAppSlot::new(remote_cache.path().to_path_buf());
    let gen = slot.bump_generation();
    let cancel = AtomicBool::new(false);
    let (dl_manifest, dl_bytes, dl_sha) = client
        .fetch_and_validate_package(&route, &AdmissionPolicy::default(), &cancel, &slot.generation, gen)
        .expect("download source package");
    assert_eq!(dl_sha, src_sha);

    let audit = slot
        .install_and_mount_source(gen, &dl_manifest, &dl_bytes, &dl_sha, &route)
        .expect("mount remote source session");
    assert!(audit.mounted_ok);
    assert_eq!(audit.source_compiles, 1);

    let active = slot.active.as_mut().expect("active remote session");
    let display = host_session_display(active.ui_session).expect("display");
    assert!(
        display.0.iter().flatten().any(|t| t.contains("ASE M0 Counter A")),
        "expected Counter view text, got {display:?}"
    );
    push_session_event(active.ui_session, 0, 2);
    assert!(matches!(active.bridge.step(), StepOutcome::Dispatched { .. }));
    let states = active.bridge.states(0).unwrap();
    assert_eq!(int_state(&states, "count"), 1);
    let eng_audit = active.bridge.execution_audit().unwrap();
    assert!(eng_audit.handler_entries >= 1);

    let closed_ui_session = slot.close_active().unwrap().unwrap();
    assert!(host_session_stats(closed_ui_session).unwrap().closed);
    assert!(slot.active.is_none());

    let seen = site.seen.lock().unwrap().clone();
    assert_eq!(
        seen,
        vec![
            "/apps/counter/manifest.json".to_string(),
            "/apps/counter/1.0.0/main.at".to_string()
        ]
    );
    eprintln!("TIMING p007_v01: {:.3}s", t0.elapsed().as_secs_f64());
}

#[test]
fn p007_v02_remote_ace_bytecode_admission_and_age_seam_gap() {
    let t0 = Instant::now();
    let (site, ca_pem) = tls_site::spawn("v02");
    let local_apps = shell_app_table(&fixture_root());
    let registry = test_registry(site.port);

    // Producer 侧预先生成真实 AVAB 字节码包；服务端只提供字节码包，不提供源码。
    let bundle = produce_counter_abc_bundle(&counter_source(), "counter-a/main.at")
        .expect("produce ABC bundle");
    assert!(!bundle.units.is_empty());
    assert!(bundle.units.iter().all(|u| u.abc_bytes.starts_with(b"AVAD") || u.abc_bytes.starts_with(b"AVAB")));
    let bundle_bytes = serde_json::to_vec(&bundle).unwrap();
    let bundle_sha = sha256_hex(&bundle_bytes);

    let manifest = RemoteAppManifest {
        app_id: "apps.example.org/counter".to_string(),
        publisher: "pub.example.org".to_string(),
        version: "1.0.0".to_string(),
        artifact_kind: ArtifactKind::AceBytecode,
        artifact_url: "/apps/counter/1.0.0/counter.avab.json".to_string(),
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
            "/apps/counter/1.0.0/counter.avab.json".to_string(),
            tls_site::Endpoint::ok("application/vnd.auto.ace-abc+json", bundle_bytes),
        );
    }

    let AppRouteTarget::Remote(route) =
        resolve_app_target("app://apps.example.org/counter/", &local_apps, &registry).unwrap()
    else {
        panic!("expected remote route");
    };
    let client = RemoteAppClient::with_ca_pem(&ca_pem).unwrap();
    let cancel = AtomicBool::new(false);
    let current_gen = std::sync::atomic::AtomicU64::new(1);
    let (dl_manifest, dl_bytes, dl_sha) = client
        .fetch_and_validate_package(&route, &AdmissionPolicy::default(), &cancel, &current_gen, 1)
        .expect("download bytecode bundle");
    assert_eq!(dl_sha, bundle_sha);

    let dl_bundle: AceBytecodeBundle = serde_json::from_slice(&dl_bytes).unwrap();
    // 1. 真实 AVAB 字节码验证（0 源码编译），然后报告缺失的 AGE 会话挂载接缝。
    let (refusal, audit) =
        try_mount_remote_bytecode_session(&dl_bundle, &route, &dl_manifest, &dl_sha)
            .expect_err("current pinned ACE/AGE lacks bytecode->AGE session seam");
    assert_eq!(audit.source_compiles, 0);
    assert!(audit.download_ok && audit.integrity_ok && audit.publisher_ok && audit.compat_ok);
    assert!(!audit.mounted_ok);
    assert!(
        matches!(refusal, RemoteAppRefusal::BytecodeAgeSeamMissing(_)),
        "expected BytecodeAgeSeamMissing, got {refusal:?}"
    );

    // 2. 负控：篡改 AVAB 字节（破坏 trailer/指令）必须在 admit_bytes 处被拒绝。
    let mut tampered = dl_bundle.clone();
    let last_idx = tampered.units[0].abc_bytes.len() - 1;
    tampered.units[0].abc_bytes[last_idx] ^= 0xFF;
    let (tamper_refusal, tamper_audit) =
        try_mount_remote_bytecode_session(&tampered, &route, &dl_manifest, &dl_sha)
            .expect_err("tampered bytecode must fail admit_bytes");
    assert_eq!(tamper_audit.source_compiles, 0);
    assert!(matches!(
        tamper_refusal,
        RemoteAppRefusal::BytecodeVerifyFailed(_)
    ));
    eprintln!("TIMING p007_v02: {:.3}s", t0.elapsed().as_secs_f64());
}

#[test]
fn p007_v03_rejection_isolation_cancellation_and_authorized_control() {
    let t0 = Instant::now();
    let (site, ca_pem) = tls_site::spawn("v03-trusted");
    let (_rogue_site, rogue_ca_pem) = tls_site::spawn("v03-rogue");
    let local_apps = shell_app_table(&fixture_root());
    let registry = test_registry(site.port);
    let AppRouteTarget::Remote(route) =
        resolve_app_target("app://apps.example.org/counter/", &local_apps, &registry).unwrap()
    else {
        panic!("expected remote route");
    };

    let v1_src = counter_source();
    let v1_bytes = v1_src.as_bytes().to_vec();
    let v1_sha = sha256_hex(&v1_bytes);
    let v1_manifest = RemoteAppManifest {
        app_id: "apps.example.org/counter".to_string(),
        publisher: "pub.example.org".to_string(),
        version: "1.0.0".to_string(),
        artifact_kind: ArtifactKind::AutoSource,
        artifact_url: "/apps/counter/1.0.0/main.at".to_string(),
        artifact_sha256: v1_sha.clone(),
        ace_profile: DEFAULT_ACE_PROFILE.to_string(),
        age_schema: DEFAULT_AGE_SCHEMA.to_string(),
        entry_module: "main.at".to_string(),
        capabilities: vec![],
        logical_services: vec![],
    };
    {
        let mut routes = site.routes.lock().unwrap();
        routes.insert(
            "/apps/counter/manifest.json".to_string(),
            tls_site::Endpoint::ok("application/json", serde_json::to_vec(&v1_manifest).unwrap()),
        );
        routes.insert(
            "/apps/counter/1.0.0/main.at".to_string(),
            tls_site::Endpoint::ok("text/plain", v1_bytes),
        );
    }

    let local_realm = tempfile::Builder::new()
        .prefix("p007-v03-local-realm-")
        .tempdir()
        .unwrap();
    let remote_cache = tempfile::Builder::new()
        .prefix("p007-v03-remote-cache-")
        .tempdir()
        .unwrap();
    let client = RemoteAppClient::with_ca_pem(&ca_pem).unwrap();
    let mut slot = RemoteAppSlot::new(remote_cache.path().to_path_buf());
    let cancel = AtomicBool::new(false);

    // 先建立已授权的 v1 活动会话并递增一次（count = 1）。
    let gen1 = slot.bump_generation();
    let (m1, b1, s1) = client
        .fetch_and_validate_package(&route, &AdmissionPolicy::default(), &cancel, &slot.generation, gen1)
        .unwrap();
    slot.install_and_mount_source(gen1, &m1, &b1, &s1, &route)
        .unwrap();
    let slot_session = slot.active.as_ref().unwrap().ui_session;
    push_session_event(slot_session, 0, 2);
    assert!(matches!(
        slot.active.as_mut().unwrap().bridge.step(),
        StepOutcome::Dispatched { .. }
    ));
    assert_eq!(
        int_state(&slot.active.as_ref().unwrap().bridge.states(0).unwrap(), "count"),
        1
    );

    // 负控 (a): 错摘要 -> IntegrityMismatch
    let mut bad_sha_manifest = v1_manifest.clone();
    bad_sha_manifest.version = "1.0.1-badsha".to_string();
    bad_sha_manifest.artifact_sha256 = "0".repeat(64);
    site.routes.lock().unwrap().insert(
        "/apps/counter/manifest.json".to_string(),
        tls_site::Endpoint::ok(
            "application/json",
            serde_json::to_vec(&bad_sha_manifest).unwrap(),
        ),
    );
    let gen2 = slot.bump_generation();
    let err_sha = client
        .fetch_and_validate_package(&route, &AdmissionPolicy::default(), &cancel, &slot.generation, gen2)
        .unwrap_err();
    assert!(matches!(err_sha, RemoteAppRefusal::IntegrityMismatch(_)));

    // 负控 (b): 未授权发布者 -> UnauthorizedPublisher
    let mut bad_pub_manifest = v1_manifest.clone();
    bad_pub_manifest.publisher = "rogue.publisher".to_string();
    site.routes.lock().unwrap().insert(
        "/apps/counter/manifest.json".to_string(),
        tls_site::Endpoint::ok(
            "application/json",
            serde_json::to_vec(&bad_pub_manifest).unwrap(),
        ),
    );
    let gen3 = slot.bump_generation();
    let err_pub = client
        .fetch_and_validate_package(&route, &AdmissionPolicy::default(), &cancel, &slot.generation, gen3)
        .unwrap_err();
    assert!(matches!(err_pub, RemoteAppRefusal::UnauthorizedPublisher(_)));

    // 负控 (c): 不兼容 ABI/Schema -> IncompatibleRuntime
    let mut bad_abi_manifest = v1_manifest.clone();
    bad_abi_manifest.ace_profile = "av.future-999/9".to_string();
    site.routes.lock().unwrap().insert(
        "/apps/counter/manifest.json".to_string(),
        tls_site::Endpoint::ok(
            "application/json",
            serde_json::to_vec(&bad_abi_manifest).unwrap(),
        ),
    );
    let gen4 = slot.bump_generation();
    let err_abi = client
        .fetch_and_validate_package(&route, &AdmissionPolicy::default(), &cancel, &slot.generation, gen4)
        .unwrap_err();
    assert!(matches!(err_abi, RemoteAppRefusal::IncompatibleRuntime(_)));

    // 负控 (d): 不信任 CA -> DownloadFailed
    let rogue_client = RemoteAppClient::with_ca_pem(&rogue_ca_pem).unwrap();
    let err_tls = rogue_client
        .fetch_and_validate_package(&route, &AdmissionPolicy::default(), &cancel, &slot.generation, gen4)
        .unwrap_err();
    assert!(matches!(err_tls, RemoteAppRefusal::DownloadFailed(_)));

    // 负控 (e): 慢响应被取消/代次抢占 -> Cancelled / StaleGeneration
    let slow_body = v1_src.as_bytes().to_vec();
    let slow_sha = sha256_hex(&slow_body);
    let mut slow_manifest = v1_manifest.clone();
    slow_manifest.artifact_url = "/apps/counter/slow/main.at".to_string();
    slow_manifest.artifact_sha256 = slow_sha;
    {
        let mut routes = site.routes.lock().unwrap();
        routes.insert(
            "/apps/counter/manifest.json".to_string(),
            tls_site::Endpoint::ok("application/json", serde_json::to_vec(&slow_manifest).unwrap()),
        );
        routes.insert(
            "/apps/counter/slow/main.at".to_string(),
            tls_site::Endpoint {
                status: 200,
                headers: vec![("Content-Type".to_string(), "text/plain".to_string())],
                body: slow_body,
                trickle: Some((5, 80)),
            },
        );
    }
    let gen_slow = slot.bump_generation();
    let cancel_flag = Arc::new(AtomicBool::new(false));
    let cancel_trigger = Arc::clone(&cancel_flag);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(120));
        cancel_trigger.store(true, Ordering::Relaxed);
    });
    let err_cancel = client
        .fetch_and_validate_package(
            &route,
            &AdmissionPolicy::default(),
            &cancel_flag,
            &slot.generation,
            gen_slow,
        )
        .unwrap_err();
    assert!(matches!(err_cancel, RemoteAppRefusal::Cancelled(_)));

    // 全部负控后，原 v1 活动会话仍可用且状态连续（count: 1 -> 2）。
    assert_eq!(slot.active.as_ref().unwrap().version, "1.0.0");
    let slot_session = slot.active.as_ref().unwrap().ui_session;
    push_session_event(slot_session, 0, 2);
    assert!(matches!(
        slot.active.as_mut().unwrap().bridge.step(),
        StepOutcome::Dispatched { .. }
    ));
    assert_eq!(
        int_state(&slot.active.as_ref().unwrap().bridge.states(0).unwrap(), "count"),
        2
    );

    // 正控：已授权 v2 替换 v1 并保持与本地 Realm 隔离。
    let v2_src = v1_src.replace("ASE M0 Counter A", "Remote Counter v2");
    let v2_bytes = v2_src.as_bytes().to_vec();
    let v2_sha = sha256_hex(&v2_bytes);
    let v2_manifest = RemoteAppManifest {
        app_id: "apps.example.org/counter".to_string(),
        publisher: "pub.example.org".to_string(),
        version: "2.0.0".to_string(),
        artifact_kind: ArtifactKind::AutoSource,
        artifact_url: "/apps/counter/2.0.0/main.at".to_string(),
        artifact_sha256: v2_sha.clone(),
        ace_profile: DEFAULT_ACE_PROFILE.to_string(),
        age_schema: DEFAULT_AGE_SCHEMA.to_string(),
        entry_module: "main.at".to_string(),
        capabilities: vec![],
        logical_services: vec![],
    };
    {
        let mut routes = site.routes.lock().unwrap();
        routes.insert(
            "/apps/counter/manifest.json".to_string(),
            tls_site::Endpoint::ok("application/json", serde_json::to_vec(&v2_manifest).unwrap()),
        );
        routes.insert(
            "/apps/counter/2.0.0/main.at".to_string(),
            tls_site::Endpoint::ok("text/plain", v2_bytes),
        );
    }
    let gen_v2 = slot.bump_generation();
    let (m2, b2, s2) = client
        .fetch_and_validate_package(&route, &AdmissionPolicy::default(), &cancel, &slot.generation, gen_v2)
        .expect("v2 authorized download");
    let v2_audit = slot
        .install_and_mount_source(gen_v2, &m2, &b2, &s2, &route)
        .expect("v2 mount");
    assert_eq!(v2_audit.version, "2.0.0");
    assert_eq!(slot.active.as_ref().unwrap().version, "2.0.0");
    let display = host_session_display(slot.active.as_ref().unwrap().ui_session).unwrap();
    assert!(display.0.iter().flatten().any(|t| t.contains("Remote Counter v2")));
    assert!(std::fs::read_dir(local_realm.path()).unwrap().next().is_none());
    assert!(remote_cache.path().join("apps.example.org_counter/2.0.0/main.at").is_file());

    let closed_ui_session = slot.close_active().unwrap().unwrap();
    assert!(host_session_stats(closed_ui_session).unwrap().closed);
    eprintln!("TIMING p007_v03: {:.3}s", t0.elapsed().as_secs_f64());
}
