use auto_scape::browser_shell::{resolve_fixture_root, AutoscapeHost};
#[cfg(windows)]
use auto_scape::webview_probe::build_webview2_browser_args;
use tempfile::TempDir;

#[test]
fn plan052_scheme_prefix_stripping_and_zero_omega_port_sync() {
    let fixture = resolve_fixture_root().expect("fixture root");
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture, cfg.path().to_path_buf());

    // User pastes `http://127.0.0.1:10808` into HTTPS->SOCKS5 mode.
    host.apply_builtin_proxy_mode("https_socks5", "http://127.0.0.1:10808")
        .expect("strip http:// prefix");
    assert_eq!(
        host.proxy_manager().webview2_proxy_args(),
        vec![
            "--proxy-server=https=socks5://127.0.0.1:10808",
            "--proxy-bypass-list=localhost;127.0.0.1",
        ]
    );
    let resolved = host
        .zero_omega()
        .resolve_url("proxy", "https://www.google.com/")
        .expect("resolve google.com via synced proxy profile");
    assert_eq!(resolved.proxy_directive, "SOCKS5 127.0.0.1:10808");

    // User pastes `socks5://127.0.0.1:10808/` into global SOCKS5 mode.
    host.apply_builtin_proxy_mode("socks5", "socks5://127.0.0.1:10808/")
        .expect("strip socks5:// and trailing slash");
    assert_eq!(
        host.proxy_manager().webview2_proxy_args(),
        vec![
            "--proxy-server=socks5://127.0.0.1:10808",
            "--proxy-bypass-list=localhost;127.0.0.1",
        ]
    );
    let resolved2 = host
        .zero_omega()
        .resolve_url("proxy", "http://example.com/")
        .expect("resolve http via global fallback synced proxy profile");
    assert_eq!(resolved2.proxy_directive, "SOCKS5 127.0.0.1:10808");
}

#[cfg(windows)]
#[test]
fn plan052_webview2_browser_args_socks5_quic_dns_and_quoting() {
    let base = "--disable-features=msWebOOUI";

    // Global SOCKS5 adds --disable-quic, quotes bypass list, and forces remote DNS.
    let global_args = build_webview2_browser_args(
        base,
        &[
            "--proxy-server=socks5://127.0.0.1:10808".into(),
            "--proxy-bypass-list=localhost;127.0.0.1".into(),
        ],
    );
    assert!(global_args.contains("--proxy-server=socks5://127.0.0.1:10808"));
    assert!(global_args.contains("--proxy-bypass-list=\"localhost;127.0.0.1\""));
    assert!(global_args.contains("--disable-quic"));
    assert!(
        global_args.contains("--host-resolver-rules=\"MAP * ~NOTFOUND , EXCLUDE 127.0.0.1, EXCLUDE localhost\""),
        "unexpected global args: {global_args}"
    );

    // Scoped `https=socks5://...` disables QUIC and quotes bypass list, without breaking HTTP DNS.
    let scoped_args = build_webview2_browser_args(
        base,
        &[
            "--proxy-server=https=socks5://127.0.0.1:10808".into(),
            "--proxy-bypass-list=localhost;127.0.0.1".into(),
        ],
    );
    assert!(scoped_args.contains("--disable-quic"));
    assert!(!scoped_args.contains("MAP * ~NOTFOUND"));

    // Direct mode does not add --disable-quic or host-resolver-rules.
    let direct_args = build_webview2_browser_args(base, &["--no-proxy-server".into()]);
    assert!(!direct_args.contains("--disable-quic"));
    assert!(!direct_args.contains("MAP * ~NOTFOUND"));
}
