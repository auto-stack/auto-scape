#![cfg(windows)]

use auto_scape::browser_shell::{resolve_fixture_root, AutoscapeHost};
use auto_scape::headless::{HeadlessContextPool, HeadlessViewport, ResourceBlockPolicy};
use auto_scape::mcp_server::McpSession;
use auto_scape::privacy_shield::{
    build_fingerprint_defense_script, strip_tracking_params, HttpsOnlyMode, HttpsUpgradeDecision,
    PrivacyShield,
};
use serde_json::json;
use std::path::PathBuf;
use tempfile::TempDir;

fn fixture_root() -> PathBuf {
    resolve_fixture_root().expect("ASE fixtures root must exist")
}

#[test]
fn p033_v01_v02_v03_tracker_stripping_https_only_and_bypass() {
    let (cleaned, stripped) = strip_tracking_params(
        "https://news.example.com/story?id=7&utm_source=feed&gclid=123&fbclid=xyz#section",
    );
    assert_eq!(cleaned, "https://news.example.com/story?id=7#section");
    assert_eq!(stripped, vec!["utm_source", "gclid", "fbclid"]);

    let mut shield = PrivacyShield::default();
    let up = shield.evaluate_navigation("http://example.org/hello?mc_eid=ab");
    assert_eq!(up.url, "https://example.org/hello");
    assert!(matches!(up.https_decision, HttpsUpgradeDecision::Upgraded { .. }));

    // Loopback is never upgraded.
    let lo = shield.evaluate_navigation("http://127.0.0.1:9000/api");
    assert_eq!(lo.url, "http://127.0.0.1:9000/api");
    assert_eq!(lo.https_decision, HttpsUpgradeDecision::Keep);

    // Strict mode emits interstitial decision for non-loopback HTTP.
    shield.https_only = HttpsOnlyMode::Strict;
    assert!(matches!(
        shield.evaluate_navigation("http://insecure.example/").https_decision,
        HttpsUpgradeDecision::InterstitialRequired { .. }
    ));

    // Fingerprint defense script sanity.
    assert!(build_fingerprint_defense_script().contains("hardwareConcurrency"));
}

#[test]
fn p033_v04_host_auto_adblock_and_v05_mcp_privacy_shield() {
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture_root(), cfg.path().to_path_buf());

    // Default ad-blocker rules are auto-installed and active.
    assert!(host
        .evaluate_net_request("https://ads.doubleclick.net/tag.js", "script")
        .blocked);
    assert_eq!(host.privacy_shield().total_blocked, 1);

    // Per-site bypass disables blocking for that host only.
    assert!(!host.toggle_site_shield("ads.doubleclick.net"));
    assert!(!host
        .evaluate_net_request("https://ads.doubleclick.net/tag.js", "script")
        .blocked);
    assert!(host
        .evaluate_net_request("https://pagead2.googlesyndication.com/pagead/js", "script")
        .blocked);

    // Global toggle via host.
    assert!(!host.toggle_privacy_shield());
    assert!(!host
        .evaluate_net_request("https://www.google-analytics.com/analytics.js", "script")
        .blocked);
    assert!(host.toggle_privacy_shield());

    // MCP privacy_shield_status tool works.
    let pool = HeadlessContextPool::new(
        fixture_root(),
        cfg.path().to_path_buf(),
        true,
        HeadlessViewport::default(),
        ResourceBlockPolicy::default(),
    );
    let mut sess = McpSession::new(pool);
    let res = sess
        .handle_mcp_message(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": "privacy_shield_status", "arguments": { "toggle": true } }
        }))
        .unwrap();
    assert_eq!(res["result"]["isError"], false);
    assert_eq!(res["result"]["structuredContent"]["enabled"], false);
}
