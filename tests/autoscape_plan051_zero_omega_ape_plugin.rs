use auto_ape::TabInstanceStatus;
use auto_scape::auto_shell::AutoShellRuntime;
use auto_scape::browser_shell::{resolve_fixture_root, AutoscapeHost};
use auto_scape::headless::{HeadlessContextPool, HeadlessViewport, ResourceBlockPolicy};
use auto_scape::mcp_server::McpSession;
use auto_scape::proxy_manager::{ProxyConfig, ProxyPolicyOwner, ProxyScheme};
use auto_scape::zero_omega::{
    OmegaCondition, OmegaProfile, OmegaProxyServer, OmegaStore, OmegaSwitchRule,
    ZERO_OMEGA_PLUGIN_ID,
};
use serde_json::json;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};
use tempfile::TempDir;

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

#[test]
fn plan051_zero_omega_profiles_rulelist_pac_and_bak_roundtrip() {
    let dir = TempDir::new().unwrap();
    let mut store = OmegaStore::open(dir.path().to_path_buf());

    // FixedProfile with HTTPS->SOCKS5 compiles to ProtocolMap.
    store
        .upsert_profile(OmegaProfile::FixedProfile {
            name: "s5_https".into(),
            color: "#3b82f6".into(),
            fallback_proxy: None,
            proxy_for_http: None,
            proxy_for_https: Some(OmegaProxyServer {
                scheme: ProxyScheme::Socks5,
                host: "127.0.0.1".into(),
                port: 1080,
            }),
            proxy_for_ftp: None,
            bypass_list: vec!["localhost".into(), "<local>".into()],
        })
        .unwrap();
    assert!(matches!(
        store.compile_profile_to_proxy_config("s5_https").unwrap(),
        ProxyConfig::ProtocolMap { .. }
    ));

    // SwitchProfile testing all 6 condition types.
    store
        .upsert_profile(OmegaProfile::SwitchProfile {
            name: "full_switch".into(),
            color: "#8b5cf6".into(),
            default_profile_name: "direct".into(),
            rules: vec![
                OmegaSwitchRule {
                    condition: OmegaCondition::BypassCondition {
                        pattern: "<local>".into(),
                    },
                    profile_name: "direct".into(),
                },
                OmegaSwitchRule {
                    condition: OmegaCondition::FalseCondition,
                    profile_name: "s5_https".into(),
                },
                OmegaSwitchRule {
                    condition: OmegaCondition::HostWildcardCondition {
                        pattern: "*.openai.com".into(),
                    },
                    profile_name: "s5_https".into(),
                },
                OmegaSwitchRule {
                    condition: OmegaCondition::HostRegexCondition {
                        pattern: r"^api\.\w+\.dev$".into(),
                    },
                    profile_name: "s5_https".into(),
                },
                OmegaSwitchRule {
                    condition: OmegaCondition::UrlWildcardCondition {
                        pattern: "https://special.test/private/*".into(),
                    },
                    profile_name: "s5_https".into(),
                },
                OmegaSwitchRule {
                    condition: OmegaCondition::UrlRegexCondition {
                        pattern: r"/v\d+/secure".into(),
                    },
                    profile_name: "s5_https".into(),
                },
            ],
        })
        .unwrap();

    assert_eq!(
        store
            .resolve_url("full_switch", "https://platform.openai.com/docs")
            .unwrap()
            .proxy_directive,
        "SOCKS5 127.0.0.1:1080"
    );
    assert_eq!(
        store
            .resolve_url("full_switch", "https://api.acme.dev/hello")
            .unwrap()
            .proxy_directive,
        "SOCKS5 127.0.0.1:1080"
    );
    assert_eq!(
        store
            .resolve_url("full_switch", "https://special.test/private/key")
            .unwrap()
            .proxy_directive,
        "SOCKS5 127.0.0.1:1080"
    );
    assert_eq!(
        store
            .resolve_url("full_switch", "https://normal.test/v2/secure")
            .unwrap()
            .proxy_directive,
        "SOCKS5 127.0.0.1:1080"
    );
    assert_eq!(
        store
            .resolve_url("full_switch", "http://intranet/status")
            .unwrap()
            .proxy_directive,
        "DIRECT"
    );

    // RuleListProfile with AutoProxy whitelist.
    store
        .upsert_profile(OmegaProfile::RuleListProfile {
            name: "autoproxy".into(),
            color: "#f59e0b".into(),
            format: "AutoProxy".into(),
            source_url: String::new(),
            rule_list: "[AutoProxy 0.2.9]\n@@||allow.blocked.test\n||blocked.test\n".into(),
            match_profile_name: "s5_https".into(),
            default_profile_name: "direct".into(),
        })
        .unwrap();
    assert_eq!(
        store
            .resolve_url("autoproxy", "https://allow.blocked.test/")
            .unwrap()
            .proxy_directive,
        "DIRECT"
    );
    assert_eq!(
        store
            .resolve_url("autoproxy", "https://sub.blocked.test/")
            .unwrap()
            .proxy_directive,
        "SOCKS5 127.0.0.1:1080"
    );

    // VirtualProfile + cycle guard.
    store
        .upsert_profile(OmegaProfile::VirtualProfile {
            name: "virt_auto".into(),
            color: "#64748b".into(),
            default_profile_name: "autoproxy".into(),
        })
        .unwrap();
    assert_eq!(
        store
            .resolve_url("virt_auto", "https://sub.blocked.test/")
            .unwrap()
            .proxy_directive,
        "SOCKS5 127.0.0.1:1080"
    );
    store
        .upsert_profile(OmegaProfile::VirtualProfile {
            name: "cyc_a".into(),
            color: "#64748b".into(),
            default_profile_name: "cyc_b".into(),
        })
        .unwrap();
    store
        .upsert_profile(OmegaProfile::VirtualProfile {
            name: "cyc_b".into(),
            color: "#64748b".into(),
            default_profile_name: "cyc_a".into(),
        })
        .unwrap();
    assert!(store.resolve_url("cyc_a", "https://x.test/").is_err());

    // Compile SwitchProfile -> self-contained PAC script.
    match store.compile_profile_to_proxy_config("full_switch").unwrap() {
        ProxyConfig::PacScript { script, label } => {
            assert!(script.contains("function FindProxyForURL"));
            assert!(script.contains("openai.com"));
            assert!(label.contains("ZeroOmega"));
        }
        other => panic!("expected PacScript, got {other:?}"),
    }

    // Standard ZeroOmega .bak export + re-import round-trip.
    let bak = store.export_zero_omega_bak().expect("export bak");
    assert!(bak.contains("\"schemaVersion\": 2"));
    assert!(bak.contains("\"+full_switch\""));
    let dir2 = TempDir::new().unwrap();
    let mut store2 = OmegaStore::open(dir2.path().to_path_buf());
    let imported = store2.import_zero_omega_bak(&bak).expect("import bak");
    assert!(imported >= 5);
    assert!(store2.get_profile("full_switch").is_some());
    assert!(store2.get_profile("autoproxy").is_some());
}

#[test]
fn plan051_zero_omega_ape_plugin_sandbox_apply_and_revoke_revert() {
    let fixture = resolve_fixture_root().expect("fixture root");
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture, cfg.path().to_path_buf());

    // Baseline builtin policy = Direct.
    host.set_builtin_proxy(ProxyConfig::Direct).unwrap();
    assert_eq!(host.proxy_manager().owner(), &ProxyPolicyOwner::Builtin);

    // Install & authorize official ZeroOmega APE plugin.
    let pid = host
        .install_builtin_zero_omega_plugin()
        .expect("install builtin zero-omega plugin");
    assert_eq!(pid, ZERO_OMEGA_PLUGIN_ID);
    assert!(host.zero_omega_plugin_installed());

    // Open its real APE tool tab and dispatch activate_auto_switch on AV worker.
    let (_idx, tid) = host
        .open_ape_tool_tab(ZERO_OMEGA_PLUGIN_ID, "zero-omega", json!({}))
        .expect("open zero-omega APE tab");
    host.dispatch_ape_tab_event(&tid, "activate_auto_switch", json!({}))
        .expect("dispatch activate_auto_switch");
    assert_eq!(wait_for_ape_commits(&mut host, 1), 1);

    let snap = host.ape_host().tab_snapshot(&tid).unwrap();
    assert_eq!(snap.status, TabInstanceStatus::Active, "tab failed: {snap:?}");
    assert_eq!(
        host.proxy_manager().owner(),
        &ProxyPolicyOwner::ApePlugin(ZERO_OMEGA_PLUGIN_ID.into())
    );
    assert!(matches!(
        host.proxy_manager().active_policy(),
        ProxyConfig::PacScript { .. }
    ));

    // Fetch live PAC script from host-owned LocalPacServer.
    let pac_url = host.proxy_manager().pac_url().expect("pac url");
    let pac_resp = http_get_raw(&pac_url);
    assert!(pac_resp.contains("FindProxyForURL"), "unexpected PAC: {pac_resp}");
    assert!(pac_resp.contains("github.com"));
    assert!(pac_resp.contains("githubusercontent.com"));
    let read_shared = || auto_omega::OmegaStore::try_open(cfg.path().to_path_buf()).unwrap().unwrap();
    let url = "https://release-assets.githubusercontent.com/example";
    assert!(matches!(read_shared().route(url), Ok(auto_omega::OmegaRoute::Proxy(_))));

    // Revoking plugin automatically reverts to baseline Direct policy.
    host.revoke_ape_plugin(ZERO_OMEGA_PLUGIN_ID).unwrap();
    assert!(!host.zero_omega_plugin_installed());
    assert_eq!(host.proxy_manager().owner(), &ProxyPolicyOwner::Builtin);
    assert_eq!(host.proxy_manager().active_policy(), &ProxyConfig::Direct);
    assert_eq!(read_shared().route(url).unwrap(), auto_omega::OmegaRoute::Direct);
}

#[test]
fn shared_omega_profile_tracks_browser_and_downloads_after_restart() {
    use auto_omega::{OmegaRoute, OmegaStore, ProxyEndpoint};
    let fixture = resolve_fixture_root().expect("fixture root");
    let cfg = TempDir::new().unwrap();
    let root = || cfg.path().to_path_buf();
    let route = |url| OmegaStore::try_open(root()).unwrap().unwrap().route(url).unwrap();
    let github = "https://github.com/example";
    let direct = "https://pacs.auto-lang.cn/index";
    let mut store = OmegaStore::open(root());
    store.set_active_profile("auto_switch").unwrap();
    let mut host = AutoscapeHost::with_roots(fixture.clone(), root());
    assert!(matches!(host.proxy_manager().active_policy(), ProxyConfig::PacScript { .. }));
    host.apply_builtin_proxy_mode("socks5", "127.0.0.1:12345").unwrap();
    let proxy = OmegaRoute::Proxy(ProxyEndpoint {
        scheme: ProxyScheme::Socks5, host: "127.0.0.1".into(), port: 12345,
    });
    assert_eq!(route(direct), proxy);
    host.zero_omega_activate_profile("auto_switch").unwrap();
    assert_eq!(route(github), proxy);
    assert_eq!(route(direct), OmegaRoute::Direct);
    host.set_proxy_enabled(false).unwrap();
    assert_eq!(route(github), OmegaRoute::Direct);
    drop(host);
    let mut host = AutoscapeHost::with_roots(fixture, root());
    assert!(!host.proxy_enabled());
    host.toggle_proxy_enabled().unwrap();
    assert_eq!(route(github), proxy);
    host.apply_builtin_proxy_mode("direct", "").unwrap();
    assert_eq!(route(github), OmegaRoute::Direct);
    host.apply_builtin_proxy_mode("system", "").unwrap();
    assert_eq!(route(github), OmegaRoute::System);
}

#[test]
fn plan051_at_ui_and_mcp_zero_omega_manage() {
    let fixture = resolve_fixture_root().expect("fixture root");
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture.clone(), cfg.path().to_path_buf());
    let mut rt = AutoShellRuntime::from_host(&host, false).expect("init auto shell");

    rt.dispatch_ui_event(&mut host, false, None, "InstallZeroOmega", &[])
        .expect("install via ui");
    assert!(host.zero_omega_plugin_installed());
    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "OmegaSelectProfile",
        &[auto_ui_runtime::ui::ace_state_bridge::AceStateValue::Str("auto_switch".into())],
    )
    .expect("select auto_switch via ui");
    assert_eq!(host.zero_omega().active_profile(), "auto_switch");

    // MCP: 53 tools including zero_omega_manage.
    let mcp_cfg = TempDir::new().unwrap();
    let pool = HeadlessContextPool::new(
        fixture,
        mcp_cfg.path().to_path_buf(),
        true,
        HeadlessViewport::default(),
        ResourceBlockPolicy::default(),
    );
    let mut sess = McpSession::new(pool);
    let tools = sess
        .handle_mcp_message(&json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}))
        .unwrap();
    let list = tools["result"]["tools"].as_array().unwrap();
    assert_eq!(list.len(), 53, "expected 53 MCP tools");
    assert!(list.iter().any(|t| t["name"] == "zero_omega_manage"));

    sess.handle_mcp_message(&json!({
        "jsonrpc":"2.0","id":2,"method":"tools/call",
        "params":{"name":"zero_omega_manage","arguments":{"action":"install_plugin"}}
    }))
    .unwrap();
    sess.handle_mcp_message(&json!({
        "jsonrpc":"2.0","id":3,"method":"tools/call",
        "params":{"name":"zero_omega_manage","arguments":{
            "action":"upsert_switch_rule",
            "profile":"auto_switch",
            "condition_type":"HostWildcardCondition",
            "pattern":"*.rust-lang.org",
            "target_profile":"proxy"
        }}
    }))
    .unwrap();
    let test_resp = sess
        .handle_mcp_message(&json!({
            "jsonrpc":"2.0","id":4,"method":"tools/call",
            "params":{"name":"zero_omega_manage","arguments":{
                "action":"test_url",
                "profile":"auto_switch",
                "url":"https://doc.rust-lang.org/book/"
            }}
        }))
        .unwrap();
    assert!(test_resp.to_string().contains("SOCKS5 127.0.0.1:10808"));
    let rev_resp = sess
        .handle_mcp_message(&json!({
            "jsonrpc":"2.0","id":5,"method":"tools/call",
            "params":{"name":"zero_omega_manage","arguments":{"action":"revoke_plugin"}}
        }))
        .unwrap();
    assert!(rev_resp.to_string().contains("\"plugin_installed\":false"));
}
