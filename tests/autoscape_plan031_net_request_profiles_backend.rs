use auto_scape::ape_host::CAP_BROWSER_NET_REQUEST;
use auto_scape::net_request::{
    ad_blocker_plugin_manifest, default_ad_blocker_rules, NetRequestAction, NetRequestEngine,
    NetRequestRule, ADBLOCK_PLUGIN_ID,
};
use auto_scape::site_permissions::PermissionKind;
use auto_scape::web_engine::{
    windows_webview2_capabilities, EnginePlatformKind, ProfileManager, StubWebEngineBackend,
    WebEngineBackend, WindowCoordinator,
};
use std::collections::{BTreeMap, BTreeSet};
use tempfile::TempDir;

#[test]
fn p031_v01_net_request_permission_priority_rollback_and_adblocker() {
    let mut engine = NetRequestEngine::new();
    let no_perms = BTreeSet::new();
    assert!(engine
        .install_plugin_rules("untrusted.ext", &no_perms, default_ad_blocker_rules())
        .is_err());

    let mut perms = BTreeSet::new();
    perms.insert(CAP_BROWSER_NET_REQUEST.to_string());

    // Official Ad & Tracker Blocker plugin manifest & default rule pack.
    let manifest = ad_blocker_plugin_manifest();
    assert_eq!(manifest["id"], ADBLOCK_PLUGIN_ID);
    engine
        .install_plugin_rules(ADBLOCK_PLUGIN_ID, &perms, default_ad_blocker_rules())
        .unwrap();
    let ad = engine.evaluate("https://ads.doubleclick.net/pagead/js", "script");
    assert!(ad.blocked);
    assert_eq!(ad.matched_plugin.as_deref(), Some(ADBLOCK_PLUGIN_ID));
    assert!(!engine.evaluate("https://docs.rust-lang.org/", "document").blocked);

    // Header modification + redirect + rollback safety.
    let mut add = BTreeMap::new();
    add.insert("DNT".into(), "1".into());
    engine
        .install_plugin_rules(
            "privacy.headers",
            &perms,
            vec![
                NetRequestRule {
                    id: 1,
                    priority: 50,
                    url_filter: "example.com".into(),
                    resource_types: vec!["document".into()],
                    action: NetRequestAction::ModifyHeaders {
                        add,
                        remove: vec!["X-Track".into()],
                    },
                    enabled: true,
                },
                NetRequestRule {
                    id: 2,
                    priority: 10,
                    url_filter: "http://legacy.example.com".into(),
                    resource_types: Vec::new(),
                    action: NetRequestAction::Redirect {
                        to: "https://example.com".into(),
                    },
                    enabled: true,
                },
            ],
        )
        .unwrap();
    let mod_res = engine.evaluate("http://legacy.example.com/a", "document");
    assert_eq!(mod_res.add_headers.get("DNT").map(String::as_str), Some("1"));
    assert_eq!(mod_res.remove_headers, vec!["X-Track"]);
    assert_eq!(mod_res.redirect_to.as_deref(), Some("https://example.com"));

    // Replace with buggy rule then roll back.
    engine
        .install_plugin_rules(
            "privacy.headers",
            &perms,
            vec![NetRequestRule {
                id: 99,
                priority: 999,
                url_filter: "example.com".into(),
                resource_types: Vec::new(),
                action: NetRequestAction::Block,
                enabled: true,
            }],
        )
        .unwrap();
    assert!(engine.evaluate("https://example.com/", "document").blocked);
    engine.rollback_or_disable_plugin("privacy.headers");
    assert!(!engine.evaluate("https://example.com/", "document").blocked);

    // Revoke removes all rules.
    assert!(engine.revoke_plugin(ADBLOCK_PLUGIN_ID) >= 5);
    assert!(!engine.evaluate("https://ads.doubleclick.net/x", "script").blocked);
}

#[test]
fn p031_v02_profiles_in_private_and_multi_window_lifecycle() {
    let dir = TempDir::new().unwrap();
    let mut profiles = ProfileManager::new(dir.path().to_path_buf());
    let mut windows = WindowCoordinator::new();

    let work = profiles.create_profile("work", "Work Profile").unwrap();
    profiles.switch_active("work").unwrap();
    assert_eq!(profiles.active_profile_id(), "work");

    let w1 = windows.open_window(&work, "Work Window");
    let mut incog = profiles.spawn_in_private("InPrivate");
    incog.ephemeral_history.push("https://secret.example".into());
    let incog_id = incog.id.clone();
    profiles.get_mut(&incog_id).unwrap().ephemeral_cookies.insert("s".into(), "1".into());
    let w2 = windows.open_window(&incog, "Private Window");

    assert_eq!(windows.list_windows().len(), 2);
    assert!(w2.in_private);
    windows.focus_window(w1.window_id).unwrap();
    assert!(windows.list_windows().iter().find(|w| w.window_id == w1.window_id).unwrap().focused);

    // Closing last InPrivate window purges the ephemeral profile automatically.
    let purged = windows.close_window(w2.window_id, &mut profiles).unwrap();
    assert!(purged);
    assert!(profiles.get(&incog_id).is_none());

    // Closing standard window preserves the profile.
    assert!(!windows.close_window(w1.window_id, &mut profiles).unwrap());
    assert!(profiles.get("work").is_some());
    assert!(profiles.close_or_delete_profile("default").is_err());
}

#[test]
fn p031_v03_extended_site_permissions_preserve_legacy_numbers() {
    assert_eq!(PermissionKind::Camera.number(), 0);
    assert_eq!(PermissionKind::Microphone.number(), 1);
    assert_eq!(PermissionKind::Location.number(), 2);
    assert_eq!(PermissionKind::Notifications.number(), 3);
    assert_eq!(PermissionKind::Clipboard.number(), 4);
    assert_eq!(PermissionKind::Autoplay.number(), 5);
    assert_eq!(PermissionKind::Popups.number(), 6);
    assert_eq!(PermissionKind::PersistentStorage.number(), 7);
    assert_eq!(PermissionKind::Notifications.label(), "通知");
    assert_eq!(PermissionKind::Clipboard.label(), "剪贴板");
}

#[test]
fn p031_v04_web_engine_backend_and_autoos_seam() {
    let mut backend = StubWebEngineBackend::new(EnginePlatformKind::MacOsWkWebView);
    assert_eq!(backend.platform_kind(), EnginePlatformKind::MacOsWkWebView);
    assert!(backend.capabilities().supports_cdp);
    assert!(windows_webview2_capabilities().supports_print_to_pdf);
    backend.navigate("https://example.com").unwrap();
    backend.set_zoom(1.25).unwrap();
    backend.set_muted(true).unwrap();
    assert!(backend.set_zoom(10.0).is_err());
    backend.go_back().unwrap();
    assert_eq!(backend.current_url(), "about:blank");
    backend.go_forward().unwrap();
    assert_eq!(backend.current_url(), "https://example.com");
    backend.close().unwrap();
    assert!(backend.navigate("https://after-close.example").is_err());

    let coord = WindowCoordinator::new();
    assert!(coord.autoos_surface.seam_plan.contains("PLAN-005"));
    assert!(!coord.autoos_surface.external_compositor_ready);
}
