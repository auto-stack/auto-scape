use auto_scape::proxy_manager::{ProxyConfig, ProxyScheme};
#[cfg(windows)]
use auto_scape::webview_probe::{build_webview2_browser_args, should_commit_navigation};
use auto_scape::zero_omega::{OmegaProfile, OmegaProxyServer, OmegaStore};
use tempfile::TempDir;

#[cfg(windows)]
#[test]
fn plan064_should_commit_navigation_semantics() {
    assert!(should_commit_navigation(true, 200));
    assert!(should_commit_navigation(true, 0));
    assert!(should_commit_navigation(false, 403));
    assert!(should_commit_navigation(false, 404));
    assert!(should_commit_navigation(false, 503));
    assert!(!should_commit_navigation(false, 0));
}

#[cfg(windows)]
#[test]
fn plan064_pac_url_enables_disable_quic_without_host_resolver_override() {
    let base = "--disable-features=msWebOOUI";
    let args = build_webview2_browser_args(
        base,
        &["--proxy-pac-url=http://127.0.0.1:1913/proxy.pac?rev=1".into()],
    );
    assert!(args.contains("--proxy-pac-url=http://127.0.0.1:1913/proxy.pac?rev=1"));
    assert!(args.contains("--disable-quic"), "expected --disable-quic: {args}");
    assert!(!args.contains("MAP * ~NOTFOUND"), "unexpected host resolver override: {args}");
}

#[test]
fn plan064_fixed_profile_pac_matches_wss_and_ws() {
    let dir = TempDir::new().unwrap();
    let mut store = OmegaStore::open(dir.path().to_path_buf());
    store
        .upsert_profile(OmegaProfile::FixedProfile {
            name: "proto_proxy".into(),
            color: "#3b82f6".into(),
            fallback_proxy: None,
            proxy_for_http: Some(OmegaProxyServer {
                scheme: ProxyScheme::Http,
                host: "127.0.0.1".into(),
                port: 10809,
            }),
            proxy_for_https: Some(OmegaProxyServer {
                scheme: ProxyScheme::Socks5,
                host: "127.0.0.1".into(),
                port: 10808,
            }),
            proxy_for_ftp: None,
            bypass_list: vec!["localhost".into()],
        })
        .unwrap();

    assert_eq!(
        store
            .resolve_url("proto_proxy", "wss://gateway.reddit.com/")
            .unwrap()
            .proxy_directive,
        "SOCKS5 127.0.0.1:10808"
    );
    assert_eq!(
        store
            .resolve_url("proto_proxy", "ws://stream.example.com/")
            .unwrap()
            .proxy_directive,
        "PROXY 127.0.0.1:10809"
    );

    store
        .upsert_profile(OmegaProfile::SwitchProfile {
            name: "sw_ws".into(),
            color: "#8b5cf6".into(),
            default_profile_name: "proto_proxy".into(),
            rules: Vec::new(),
        })
        .unwrap();
    match store.compile_profile_to_proxy_config("sw_ws").unwrap() {
        ProxyConfig::PacScript { script, .. } => {
            assert!(
                script.contains("url.indexOf('wss:') === 0"),
                "PAC missing wss: check: {script}"
            );
            assert!(
                script.contains("url.indexOf('ws:') === 0"),
                "PAC missing ws: check: {script}"
            );
        }
        other => panic!("expected PacScript, got {other:?}"),
    }
}
