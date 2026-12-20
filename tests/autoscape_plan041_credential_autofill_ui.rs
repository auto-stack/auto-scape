use auto_scape::auto_shell::AutoShellRuntime;
use auto_scape::browser_shell::{resolve_fixture_root, AutoscapeHost};
use auto_scape::credential_vault::{
    build_login_form_probe_script, build_webview_autofill_script,
};
use auto_ui_runtime::ui::ace_state_bridge::AceStateValue;
use tempfile::TempDir;

#[test]
fn plan041_vault_ui_origin_guard_and_zero_leak() {
    let cfg = TempDir::new().unwrap();
    let fixture = resolve_fixture_root().expect("fixture root");
    let mut host = AutoscapeHost::with_roots(fixture, cfg.path().to_path_buf());

    // 1. Locked state hides match count.
    assert_eq!(host.vault_badge_text(), "🔑 锁");
    assert!(!host.vault().is_unlocked());
    assert!(host.vault_matched_entries().is_empty());

    // 2. Unlock via host and add credential for exact HTTPS origin.
    host.vault_unlock("MasterPass!2026").unwrap();
    assert_eq!(host.vault_badge_text(), "🔑");
    let secret_pw = "ULTRA_SECRET_PW_9988";
    let secret_totp = "JBSWY3DPEHPK3PXP";
    let entry_id = host
        .vault_add_for_active_origin(
            Some("https://auth.example.com/login"),
            "alice@example.com",
            secret_pw,
            Some(secret_totp),
        )
        .unwrap();

    // Active tab is app://auto.gallery/ so autofill MUST reject origin mismatch.
    assert!(host.vault_autofill_active_tab(&entry_id).is_err());

    // TOTP preview returns 6-digit numeric code + remaining seconds.
    let totp_code = host.vault_generate_totp_preview(&entry_id).unwrap();
    assert_eq!(totp_code.len(), 6);
    assert!(totp_code.chars().all(|c| c.is_ascii_digit()));
    assert!(host.vault_totp_preview().contains(&totp_code));

    // Script safety invariants.
    let script = build_webview_autofill_script(
        "https://auth.example.com/login",
        "alice@example.com",
        secret_pw,
        Some(&totp_code),
    )
    .unwrap();
    assert!(script.contains("window.location.origin !== expectedOrigin"));
    assert!(script.contains("origin_mismatch"));
    assert!(script.contains("HTMLInputElement.prototype"));
    let probe = build_login_form_probe_script();
    assert!(probe.contains("password_inputs"));
    assert!(probe.contains("otp_inputs"));

    // Zero plaintext leakage across audit/status/nav_log.
    let audit_dbg = format!("{:?}", host.autofill_audit());
    assert!(!audit_dbg.contains(secret_pw));
    assert!(!audit_dbg.contains(secret_totp));
    assert!(!host.vault_status().contains(secret_pw));
    assert!(!host.vault_status().contains(secret_totp));

    // Auto-lock clears unlocked state and restores locked badge.
    host.vault_mut().set_auto_lock_timeout(1);
    host.vault_mut().touch_activity(100);
    assert!(host.vault_mut().check_auto_lock(2_000));
    assert_eq!(host.vault_badge_text(), "🔑 锁");
}

#[test]
fn plan041_at_shell_dispatches_vault_messages() {
    let cfg = TempDir::new().unwrap();
    let fixture = resolve_fixture_root().expect("fixture root");
    let mut host = AutoscapeHost::with_roots(fixture, cfg.path().to_path_buf());
    let mut rt = AutoShellRuntime::from_host(&host, false).unwrap();

    rt.dispatch_ui_event(&mut host, false, None, "ToggleVaultPanel", &[])
        .unwrap();
    assert!(host.vault_panel_open());

    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "EditVaultMaster",
        &[AceStateValue::Str("ShellMaster!9".into())],
    )
    .unwrap();
    rt.dispatch_ui_event(&mut host, false, None, "VaultUnlock", &[])
        .unwrap();
    assert!(host.vault().is_unlocked());

    rt.dispatch_ui_event(&mut host, false, None, "VaultLock", &[])
        .unwrap();
    assert!(!host.vault().is_unlocked());

    rt.dispatch_ui_event(&mut host, false, None, "CloseVaultPanel", &[])
        .unwrap();
    assert!(!host.vault_panel_open());
}
