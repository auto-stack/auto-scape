#![allow(dead_code)]

mod common;

use auto_scape::auto_shell::{collect_frame_texts, AutoShellRuntime};
use auto_scape::browser_shell::{resolve_fixture_root, AutoscapeHost};
use auto_scape::credential_vault::{
    build_webview_autofill_script, CredentialVault,
};
use auto_ui_runtime::ui::ace_state_bridge::AceStateValue;
use tempfile::TempDir;

#[test]
fn plan068_vault_autosave_state_machine_and_at_ui() {
    let fixture = resolve_fixture_root().expect("fixture root");
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture.clone(), cfg.path().to_path_buf());
    let mut rt = AutoShellRuntime::from_host(&host, false).expect("compile app.at");

    let tab_id = host.active_tab().id;
    let secret_pw = "SuperSecret#V2SS!2026";
    let updated_pw = "UpdatedSecret#V2SS!9999";

    // 0. Pre-login form detection does NOT pop a top banner (Chrome-clean before submit).
    assert!(host.on_login_form_detected("https://shop.v2ss.bid/login", 1, 0));
    rt.sync_from_host(&host, false).unwrap();
    let mut pre_texts = Vec::new();
    collect_frame_texts(rt.frame().unwrap().view(), &mut pre_texts);
    assert!(
        !pre_texts.iter().any(|t| t.contains("登录表单") || t.contains("手动保存") || t.contains("解锁填充")),
        "pre-login page must stay quiet with no top banner: {pre_texts:?}"
    );

    // 1. Fresh Windows profile submit shows 1-click "保存密码" banner (NO master password prompt).
    assert!(host.on_credential_submit_captured(
        tab_id,
        "https://shop.v2ss.bid/users/clientarea.php",
        "alice@v2ss.bid",
        secret_pw,
    ));
    let pending = host
        .pending_credential_save_for_active_tab()
        .expect("pending save");
    assert_eq!(pending.origin, "https://shop.v2ss.bid");
    assert_eq!(pending.username, "alice@v2ss.bid");
    assert!(!pending.is_update);
    assert!(!host.vault_save_requires_master_password());

    rt.sync_from_host(&host, false).unwrap();
    let mut texts = Vec::new();
    collect_frame_texts(rt.frame().unwrap().view(), &mut texts);
    assert!(
        texts.iter().any(|t| t.contains("是否保存 https://shop.v2ss.bid") && t.contains("alice@v2ss.bid")),
        "expected clean Chrome-style save prompt: {texts:?}"
    );
    assert!(
        texts.iter().any(|t| t.contains("保存密码")),
        "expected 1-click save button: {texts:?}"
    );
    assert!(
        !texts.iter().any(|t| t.contains("解锁并保存")),
        "fresh Windows profile must NOT demand a master password: {texts:?}"
    );
    assert!(
        !texts.iter().any(|t| t.contains(secret_pw)),
        "plaintext password leaked into UI frame!"
    );

    // 2. Clicking VaultSaveConfirm with NO master password creates DPAPI-protected vault and saves in 1 click.
    rt.dispatch_ui_event(&mut host, false, None, "VaultSaveConfirm", &[])
        .unwrap();
    assert!(host.vault().is_unlocked());
    assert!(host.vault().has_vault_file());
    assert!(host.vault().has_dpapi_key());
    assert!(host.pending_credential_save_for_active_tab().is_none());
    assert!(host
        .vault()
        .find_by_origin_and_username("https://shop.v2ss.bid", "alice@v2ss.bid")
        .is_some());

    // 3. Reopening AutoscapeHost on the same config dir auto-unlocks transparently via DPAPI.
    let reopened = AutoscapeHost::with_roots(fixture.clone(), cfg.path().to_path_buf());
    assert!(reopened.vault().is_unlocked(), "DPAPI vault must auto-unlock on startup");
    assert_eq!(
        reopened
            .vault()
            .find_by_origin_and_username("https://shop.v2ss.bid", "alice@v2ss.bid")
            .expect("persisted entry")
            .password,
        secret_pw
    );

    // 4. Re-submitting identical credential is suppressed.
    assert!(!host.on_credential_submit_captured(
        tab_id,
        "https://shop.v2ss.bid/login",
        "ALICE@v2ss.bid",
        secret_pw,
    ));
    assert!(host.pending_credential_save_for_active_tab().is_none());

    // 5. Submitting a new password for same (origin, username) sets is_update=true and updates in place.
    assert!(host.on_credential_submit_captured(
        tab_id,
        "https://shop.v2ss.bid/login",
        "alice@v2ss.bid",
        updated_pw,
    ));
    let pending = host
        .pending_credential_save_for_active_tab()
        .expect("pending update");
    assert!(pending.is_update);
    assert!(pending.existing_id.is_some());
    rt.sync_from_host(&host, false).unwrap();
    let mut upd_texts = Vec::new();
    collect_frame_texts(rt.frame().unwrap().view(), &mut upd_texts);
    assert!(
        upd_texts.iter().any(|t| t.contains("更新密码")),
        "expected update button: {upd_texts:?}"
    );
    rt.dispatch_ui_event(&mut host, false, None, "VaultSaveConfirm", &[])
        .unwrap();
    let matches = host
        .vault()
        .autofill_for_origin("https://shop.v2ss.bid")
        .unwrap();
    assert_eq!(matches.len(), 1, "must update in place, not duplicate");
    assert_eq!(matches[0].password, updated_pw);

    // 6. Legacy manual-master-password vault (no vault.dpapi.key) STILL requires master password.
    let legacy_cfg = TempDir::new().unwrap();
    let _ = CredentialVault::create_or_unlock(
        CredentialVault::vault_path(legacy_cfg.path()),
        "LegacyMaster#69",
    )
    .unwrap();
    let mut legacy_host = AutoscapeHost::with_roots(fixture.clone(), legacy_cfg.path().to_path_buf());
    assert!(!legacy_host.vault().is_unlocked());
    assert!(legacy_host.vault_save_requires_master_password());
    let legacy_tab = legacy_host.active_tab().id;
    assert!(legacy_host.on_credential_submit_captured(
        legacy_tab,
        "https://other.example.test/login",
        "bob@example.test",
        "BobPw#999",
    ));
    assert!(legacy_host.vault_confirm_pending_save(Some("WrongMaster")).is_err());
    assert!(legacy_host.pending_credential_save_for_active_tab().is_some());
    assert!(legacy_host.vault_save_error().contains("解锁失败"));
    let mut legacy_rt = AutoShellRuntime::from_host(&legacy_host, false).unwrap();
    legacy_rt.sync_from_host(&legacy_host, false).unwrap();
    let mut legacy_texts = Vec::new();
    collect_frame_texts(legacy_rt.frame().unwrap().view(), &mut legacy_texts);
    assert!(
        legacy_texts.iter().any(|t| t.contains("解锁并保存")),
        "legacy vault must still show unlock-and-save: {legacy_texts:?}"
    );
    legacy_rt
        .dispatch_ui_event(
            &mut legacy_host,
            false,
            None,
            "EditVaultSaveMaster",
            &[AceStateValue::Str("LegacyMaster#69".into())],
        )
        .unwrap();
    legacy_rt
        .dispatch_ui_event(&mut legacy_host, false, None, "VaultSaveConfirm", &[])
        .unwrap();
    assert!(legacy_host.vault().is_unlocked());
    assert!(legacy_host.pending_credential_save_for_active_tab().is_none());

    // 7. InPrivate mode never auto-unlocks DPAPI vault and never captures or prompts.
    let mut priv_host = AutoscapeHost::with_roots(fixture, cfg.path().to_path_buf())
        .with_in_private(true);
    assert!(!priv_host.vault().is_unlocked(), "InPrivate must NOT stay auto-unlocked");
    let priv_tab = priv_host.active_tab().id;
    assert!(!priv_host.on_credential_submit_captured(
        priv_tab,
        "https://shop.v2ss.bid/login",
        "alice@v2ss.bid",
        "SecretInPrivate",
    ));
    assert!(priv_host.pending_credential_save_for_active_tab().is_none());

    // 8. Zero plaintext leakage in status or audit logs.
    assert!(!host.vault_status().contains(secret_pw));
    assert!(!host.vault_status().contains(updated_pw));
    let audit_json = serde_json::to_string(host.autofill_audit()).unwrap();
    assert!(!audit_json.contains(secret_pw));
    assert!(!audit_json.contains(updated_pw));
}

#[cfg(windows)]
#[test]
fn plan068_webview_submit_capture_and_username_picker_e2e() {
    use auto_scape::webview_probe::{
        close_all_on_ui_thread, probe_evidence_snapshot, sync_on_ui_thread, WebViewCommand,
        WebViewLayout, WebViewOutcome, WebViewProbeOptions,
    };
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    let _win_guard = common::real_window_lock();

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_bg = stop.clone();

    let srv = std::thread::spawn(move || {
        while !stop_bg.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let mut buf = [0u8; 4096];
                    let n = stream.read(&mut buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let path = req
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or("/");
                    let (status, body) = if path.starts_with("/dashboard") {
                        (
                            "200 OK",
                            "<!doctype html><html><head><title>Dashboard</title></head><body><h1>Welcome</h1></body></html>",
                        )
                    } else {
                        (
                            "200 OK",
                            r#"<!doctype html>
<html><head><meta charset="utf-8"><title>LoginPage</title></head>
<body>
  <form id="f" action="/dashboard" method="get">
    <input id="u" name="email" type="text" placeholder="Email">
    <input id="p" name="password" type="password" placeholder="Password">
    <button id="go" type="submit">LOGIN</button>
  </form>
</body></html>"#,
                        )
                    };
                    let resp = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes());
                    let _ = stream.flush();
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });

    // Create a hidden top-level owner HWND for the WebView2 controller.
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, PeekMessageW,
        RegisterClassW, ShowWindow, TranslateMessage, MSG, PM_REMOVE, SW_SHOWNOACTIVATE,
        WINDOW_EX_STYLE, WNDCLASSW, WNDCLASS_STYLES, WS_OVERLAPPEDWINDOW,
    };
    unsafe extern "system" fn owner_wndproc(
        hwnd: HWND,
        msg: u32,
        wp: WPARAM,
        lp: LPARAM,
    ) -> LRESULT {
        DefWindowProcW(hwnd, msg, wp, lp)
    }
    let cls_name = HSTRING::from("AutoScapePlan068TestOwner");
    unsafe {
        let wc = WNDCLASSW {
            style: WNDCLASS_STYLES(0),
            lpfnWndProc: Some(owner_wndproc),
            hInstance: HINSTANCE::default(),
            lpszClassName: PCWSTR::from_raw(cls_name.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);
    }
    let title = HSTRING::from("AutoScape");
    let owner = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR::from_raw(cls_name.as_ptr()),
            PCWSTR::from_raw(title.as_ptr()),
            WS_OVERLAPPEDWINDOW,
            0,
            0,
            900,
            700,
            None,
            None,
            None,
            None,
        )
    }
    .expect("create owner hwnd");
    unsafe {
        let _ = ShowWindow(owner, SW_SHOWNOACTIVATE);
    }

    let tmp = TempDir::new().unwrap();
    let cfg_dir = tmp.path().join("cfg");
    std::fs::create_dir_all(&cfg_dir).unwrap();
    let opts = WebViewProbeOptions {
        enabled: true,
        desktop_mode: false,
        probe_mode: true,
        profile_dir: cfg_dir.join("wv-profile"),
        runtime_dir: None,
        spki_pin: None,
        proxy_args: Vec::new(),
    };
    let layout = WebViewLayout {
        active_tab_id: 1,
        active_is_webview: true,
        permission_tab: None,
        narrow: false,
        show_favorites_bar: false,
        favorites_panel_open: false,
        open_menu: false,
        find_open: false,
        has_failure_banner: false,
        has_pending_banner: false,
        has_vault_banner: false,
        tab_strip_drag_left_dip: 0.0,
        split_active: false,
        split_primary_tab_id: None,
        split_secondary_tab_id: None,
        split_primary_is_webview: false,
        split_secondary_is_webview: false,
        split_ratio: 0.5,
        fullscreen_active: false,
        right_sidebar_dip: 0.0,
        modal_overlay_open: false,
    };

    let origin = format!("http://127.0.0.1:{port}");
    let login_url = format!("{origin}/login");
    let mut cmds = vec![WebViewCommand::Navigate {
        tab_id: 1,
        generation: 1,
        url: login_url.clone(),
    }];

    let wait_until = |cmds_ref: &mut Vec<WebViewCommand>,
                      timeout: Duration,
                      pred: &mut dyn FnMut(&WebViewOutcome) -> bool|
     -> bool {
        let dl = Instant::now() + timeout;
        while Instant::now() < dl {
            unsafe {
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            let batch = std::mem::take(cmds_ref);
            let outs = sync_on_ui_thread(&opts, batch, layout);
            for o in &outs {
                if pred(o) {
                    return true;
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    };

    // Wait for /login page commit.
    let mut loaded = false;
    assert!(wait_until(&mut cmds, Duration::from_secs(15), &mut |o| {
        if let WebViewOutcome::Committed { title, .. } = o {
            if title == "LoginPage" {
                loaded = true;
            }
        }
        if let WebViewOutcome::LoginFormDetected { password_inputs, .. } = o {
            if *password_inputs > 0 {
                return true;
            }
        }
        loaded
    }), "login page did not commit");

    // Pump briefly so CDP Runtime.addBinding + bridge script attach.
    let _ = wait_until(&mut cmds, Duration::from_millis(350), &mut |_| false);

    // Fill inputs and click LOGIN button via Eval; expect CredentialSubmitCaptured.
    cmds.push(WebViewCommand::Eval {
        tab_id: 1,
        key: "submit_form".into(),
        script: r#"(function(){
            document.getElementById('u').value = 'alice@v2ss.bid';
            document.getElementById('p').value = 'PassWord#68E2E';
            document.getElementById('go').click();
            return 'clicked';
        })()"#.into(),
    });
    let mut captured: Option<(String, String, String)> = None;
    let got_submit = wait_until(&mut cmds, Duration::from_secs(10), &mut |o| {
        if let WebViewOutcome::CredentialSubmitCaptured {
            origin,
            username,
            password,
            ..
        } = o
        {
            captured = Some((origin.clone(), username.clone(), password.clone()));
            return true;
        }
        false
    });
    assert!(got_submit, "expected CredentialSubmitCaptured from CDP bridge");
    let (cap_origin, cap_user, cap_pw) = captured.unwrap();
    assert_eq!(cap_origin, origin);
    assert_eq!(cap_user, "alice@v2ss.bid");
    assert_eq!(cap_pw, "PassWord#68E2E");

    // Confirm WebMessage stayed disabled and password never leaked into probe report JSON.
    let snap = probe_evidence_snapshot().expect("probe snapshot");
    assert_eq!(snap["security"]["web_message_enabled"], false);
    assert!(
        !snap.to_string().contains("PassWord#68E2E"),
        "password leaked into probe_evidence_snapshot!"
    );

    // Save into a real encrypted CredentialVault.
    let mut vault =
        CredentialVault::create_or_unlock(CredentialVault::vault_path(&cfg_dir), "Master#E2E")
            .unwrap();
    vault
        .add_or_update(auto_scape::credential_vault::CredentialEntry {
            id: "cred-e2e-1".into(),
            origin: cap_origin.clone(),
            username: cap_user.clone(),
            password: cap_pw.clone(),
            totp_secret: None,
            passkey_rp_id: None,
            notes: String::new(),
            updated_at_ms: 1,
        })
        .unwrap();
    let summaries = vault.matched_summaries_for_url(&login_url, 1);

    // Revisit /login and push redacted picker summaries.
    cmds.push(WebViewCommand::Navigate {
        tab_id: 1,
        generation: 2,
        url: login_url.clone(),
    });
    assert!(wait_until(&mut cmds, Duration::from_secs(10), &mut |o| {
        matches!(o, WebViewOutcome::LoginFormDetected { password_inputs, .. } if *password_inputs > 0)
    }));

    cmds.push(WebViewCommand::SyncVaultPicker {
        tab_id: 1,
        origin: origin.clone(),
        locked: false,
        has_vault_file: true,
        items: summaries,
    });
    // Wait a moment, then focus the username input so the Shadow DOM picker opens, and inspect DOM/send pick via event.
    let _ = wait_until(&mut cmds, Duration::from_millis(250), &mut |_| false);
    cmds.push(WebViewCommand::Eval {
        tab_id: 1,
        key: "check_picker".into(),
        script: r#"(function(){
            const u = document.getElementById('u');
            u.focus();
            u.dispatchEvent(new FocusEvent('focusin', { bubbles: true }));
            const host = document.querySelector('[data-autoscape-vault-picker="1"]');
            return {
                has_host: !!host,
                visible: host ? getComputedStyle(host).display : 'none',
                pw_in_html: document.documentElement.outerHTML.includes('PassWord#68E2E')
            };
        })()"#.into(),
    });
    let _ = wait_until(&mut cmds, Duration::from_millis(350), &mut |_| false);
    let ev_picker = probe_evidence_snapshot().expect("picker snapshot");
    let picker_res = &ev_picker["script_results"]["check_picker"];
    assert_eq!(picker_res["has_host"], true, "picker host missing: {picker_res}");
    assert_eq!(picker_res["visible"], "block", "picker dropdown not visible: {picker_res}");
    assert_eq!(picker_res["pw_in_html"], false, "password leaked into DOM HTML!");

    // Execute trusted autofill script via WebViewCommand::ExecuteVaultScript.
    let autofill_js = build_webview_autofill_script(&origin, &cap_user, &cap_pw, None).unwrap();
    cmds.push(WebViewCommand::ExecuteVaultScript {
        tab_id: 1,
        script: autofill_js,
    });
    let _ = wait_until(&mut cmds, Duration::from_millis(250), &mut |_| false);
    cmds.push(WebViewCommand::Eval {
        tab_id: 1,
        key: "check_filled".into(),
        script: r#"({ u: document.getElementById('u').value, p_len: document.getElementById('p').value.length, p_match: document.getElementById('p').value === 'PassWord#68E2E' })"#.into(),
    });
    let _ = wait_until(&mut cmds, Duration::from_millis(350), &mut |_| false);
    let ev_fill = probe_evidence_snapshot().expect("fill snapshot");
    let filled = &ev_fill["script_results"]["check_filled"];
    assert_eq!(filled["u"], "alice@v2ss.bid", "username not filled: {filled}");
    assert_eq!(filled["p_match"], true, "password not filled: {filled}");

    close_all_on_ui_thread();
    unsafe {
        let _ = DestroyWindow(owner);
    }
    stop.store(true, Ordering::Relaxed);
    let _ = srv.join();
}

#[test]
fn plan070_password_inputs_are_masked_in_projected_view() {
    use auto_scape::auto_shell::{project_auto_view, ShellAutoMsg};
    use auto_ui_runtime::ui::View;

    fn collect_inputs(view: &View<ShellAutoMsg>, out: &mut Vec<(String, bool)>) {
        match view {
            View::Input {
                placeholder,
                password,
                ..
            } => out.push((placeholder.clone(), *password)),
            View::Row { children, .. } | View::Column { children, .. } => {
                for c in children {
                    collect_inputs(c, out);
                }
            }
            View::Grid { cells, .. } => {
                for c in cells {
                    collect_inputs(c, out);
                }
            }
            View::MouseArea { content, .. } => collect_inputs(content, out),
            _ => {}
        }
    }

    let fixture = resolve_fixture_root().expect("fixture root");
    let cfg = TempDir::new().unwrap();
    let _ = CredentialVault::create_or_unlock(
        CredentialVault::vault_path(cfg.path()),
        "LegacyMaster#70",
    )
    .unwrap();
    let mut host = AutoscapeHost::with_roots(fixture, cfg.path().to_path_buf());
    let tab_id = host.active_tab().id;
    let mut rt = AutoShellRuntime::from_host(&host, false).expect("compile app.at");

    // 1. Legacy vault pending save banner + locked vault side panel.
    assert!(host.on_credential_submit_captured(
        tab_id,
        "https://shop.v2ss.bid/users/clientarea.php",
        "alice@v2ss.bid",
        "Pw#70",
    ));
    host.toggle_vault_panel();
    rt.sync_from_host(&host, false).unwrap();
    let outlet = View::col().build();
    let projected = project_auto_view(&rt.frame().unwrap(), &outlet);
    let mut inputs = Vec::new();
    collect_inputs(&projected, &mut inputs);
    assert_eq!(
        inputs
            .iter()
            .find(|(p, _)| p == "输入保险库主密码…")
            .map(|(_, pw)| *pw),
        Some(true),
        "vault_save_master_input must be masked: {inputs:?}"
    );
    assert_eq!(
        inputs
            .iter()
            .find(|(p, _)| p == "输入主密码解锁...")
            .map(|(_, pw)| *pw),
        Some(true),
        "vault_master_input must be masked: {inputs:?}"
    );

    // 2. Unlocked vault panel manual add password field.
    host.vault_unlock("LegacyMaster#70").unwrap();
    rt.sync_from_host(&host, false).unwrap();
    let projected_unlocked = project_auto_view(&rt.frame().unwrap(), &outlet);
    let mut inputs_unlocked = Vec::new();
    collect_inputs(&projected_unlocked, &mut inputs_unlocked);
    assert_eq!(
        inputs_unlocked
            .iter()
            .find(|(p, _)| p == "密码")
            .map(|(_, pw)| *pw),
        Some(true),
        "vault_new_pass must be masked: {inputs_unlocked:?}"
    );
}

#[cfg(windows)]
#[test]
fn plan070_legacy_vault_dpapi_auto_upgrade_and_one_click_reset() {
    let fixture = resolve_fixture_root().expect("fixture root");

    // Case A: Unlocking a legacy vault once seals the passphrase to DPAPI forever.
    let cfg_upgrade = TempDir::new().unwrap();
    let _ = CredentialVault::create_or_unlock(
        CredentialVault::vault_path(cfg_upgrade.path()),
        "LegacyMaster#Upgrade70",
    )
    .unwrap();
    let mut host = AutoscapeHost::with_roots(fixture.clone(), cfg_upgrade.path().to_path_buf());
    assert!(!host.vault().is_unlocked());
    assert!(!host.vault().has_dpapi_key());
    assert!(host.vault_save_requires_master_password());
    let tab_id = host.active_tab().id;
    assert!(host.on_credential_submit_captured(
        tab_id,
        "https://shop.v2ss.bid/users/clientarea.php",
        "upgrade@v2ss.bid",
        "UpgradeSecret#70",
    ));
    let mut rt = AutoShellRuntime::from_host(&host, false).unwrap();
    rt.sync_from_host(&host, false).unwrap();
    rt.dispatch_ui_event(
        &mut host,
        false,
        None,
        "EditVaultSaveMaster",
        &[AceStateValue::Str("LegacyMaster#Upgrade70".into())],
    )
    .unwrap();
    rt.dispatch_ui_event(&mut host, false, None, "VaultSaveConfirm", &[])
        .unwrap();
    assert!(host.vault().has_dpapi_key(), "unlocking legacy vault must seal DPAPI key");
    assert!(host.pending_credential_save_for_active_tab().is_none());

    // Restarted host on same dir must auto-unlock transparently with the saved entry intact.
    let restarted = AutoscapeHost::with_roots(fixture.clone(), cfg_upgrade.path().to_path_buf());
    assert!(restarted.vault().is_unlocked(), "upgraded vault must auto-unlock on restart");
    assert!(!restarted.vault_save_requires_master_password());
    let entries = restarted
        .vault()
        .autofill_for_origin("https://shop.v2ss.bid")
        .unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].username, "upgrade@v2ss.bid");
    assert_eq!(entries[0].password, "UpgradeSecret#70");

    // Case B: One-click VaultResetDpapi archives legacy vault and saves captured credential.
    let cfg_reset = TempDir::new().unwrap();
    let legacy_path = CredentialVault::vault_path(cfg_reset.path());
    let _ = CredentialVault::create_or_unlock(legacy_path.clone(), "ForgottenMaster#70").unwrap();
    let mut host_reset = AutoscapeHost::with_roots(fixture.clone(), cfg_reset.path().to_path_buf());
    assert!(host_reset.vault_save_requires_master_password());
    let reset_tab = host_reset.active_tab().id;
    assert!(host_reset.on_credential_submit_captured(
        reset_tab,
        "https://shop.v2ss.bid/users/clientarea.php",
        "reset@v2ss.bid",
        "ResetSecret#70",
    ));
    let mut rt_reset = AutoShellRuntime::from_host(&host_reset, false).unwrap();
    rt_reset.sync_from_host(&host_reset, false).unwrap();
    rt_reset
        .dispatch_ui_event(&mut host_reset, false, None, "VaultResetDpapi", &[])
        .unwrap();
    assert!(host_reset.vault().is_unlocked());
    assert!(host_reset.vault().has_dpapi_key());
    assert!(host_reset.pending_credential_save_for_active_tab().is_none());
    let has_backup = std::fs::read_dir(cfg_reset.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .any(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name.starts_with("vault.enc.json.legacy-") && name.ends_with(".bak")
        });
    assert!(has_backup, "legacy vault.enc.json must be backed up, never deleted");
    let saved = host_reset
        .vault()
        .autofill_for_origin("https://shop.v2ss.bid")
        .unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].username, "reset@v2ss.bid");
    assert_eq!(saved[0].password, "ResetSecret#70");

    let restarted_reset = AutoscapeHost::with_roots(fixture, cfg_reset.path().to_path_buf());
    assert!(restarted_reset.vault().is_unlocked());
    assert!(!restarted_reset.vault_save_requires_master_password());
    let saved2 = restarted_reset
        .vault()
        .autofill_for_origin("https://shop.v2ss.bid")
        .unwrap();
    assert_eq!(saved2.len(), 1);
    assert_eq!(saved2[0].username, "reset@v2ss.bid");
}

#[cfg(windows)]
#[test]
fn plan070_cross_origin_post_redirect_submit_capture_e2e() {
    use auto_scape::webview_probe::{
        close_all_on_ui_thread, probe_evidence_snapshot, sync_on_ui_thread, WebViewCommand,
        WebViewLayout, WebViewOutcome, WebViewProbeOptions,
    };
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    let _win_guard = common::real_window_lock();

    // Origin A: 127.0.0.1 landing page
    let listener_a = TcpListener::bind("127.0.0.1:0").expect("bind origin A");
    listener_a.set_nonblocking(true).unwrap();
    let port_a = listener_a.local_addr().unwrap().port();

    // Origin B: localhost mirror of shop.v2ss.bid POST + 302 redirect login form
    let listener_b = TcpListener::bind("127.0.0.1:0").expect("bind origin B");
    listener_b.set_nonblocking(true).unwrap();
    let port_b = listener_b.local_addr().unwrap().port();

    let stop = Arc::new(AtomicBool::new(false));
    let stop_a = stop.clone();
    let srv_a = std::thread::spawn(move || {
        while !stop_a.load(Ordering::Relaxed) {
            match listener_a.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let mut buf = [0u8; 4096];
                    let _ = stream.read(&mut buf);
                    let body = "<!doctype html><html><head><title>OriginA</title></head><body><h1>Landing</h1></body></html>";
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes());
                    let _ = stream.flush();
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });

    let stop_b = stop.clone();
    let srv_b = std::thread::spawn(move || {
        while !stop_b.load(Ordering::Relaxed) {
            match listener_b.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let mut buf = [0u8; 8192];
                    let n = stream.read(&mut buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let first_line = req.lines().next().unwrap_or("");
                    let mut parts = first_line.split_whitespace();
                    let method = parts.next().unwrap_or("GET");
                    let path = parts.next().unwrap_or("/");
                    let resp = if method.eq_ignore_ascii_case("POST")
                        && path.starts_with("/users/dologin.php")
                    {
                        "HTTP/1.1 302 Found\r\nLocation: /users/dashboard.php\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
                    } else if path.starts_with("/users/dashboard.php") {
                        let body = "<!doctype html><html><head><title>DashboardB</title></head><body><h1>Logged In</h1></body></html>";
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        )
                    } else {
                        let body = r#"<!doctype html>
<html><head><meta charset="utf-8"><title>ClientAreaLogin</title></head>
<body>
  <form id="signinform" method="post" action="/users/dologin.php" role="form">
    <input type="hidden" name="token" value="csrf-test" />
    <input id="inputEmail" type="email" name="username" placeholder="Enter email">
    <input id="inputPassword" type="password" name="password" placeholder="Password" autocomplete="off">
    <button id="login" type="submit">Login</button>
  </form>
</body></html>"#;
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        )
                    };
                    let _ = stream.write_all(resp.as_bytes());
                    let _ = stream.flush();
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });

    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, PeekMessageW,
        RegisterClassW, ShowWindow, TranslateMessage, MSG, PM_REMOVE, SW_SHOWNOACTIVATE,
        WINDOW_EX_STYLE, WNDCLASSW, WNDCLASS_STYLES, WS_OVERLAPPEDWINDOW,
    };
    unsafe extern "system" fn owner_wndproc_070(
        hwnd: HWND,
        msg: u32,
        wp: WPARAM,
        lp: LPARAM,
    ) -> LRESULT {
        DefWindowProcW(hwnd, msg, wp, lp)
    }
    let cls_name = HSTRING::from("AutoScapePlan070TestOwner");
    unsafe {
        let wc = WNDCLASSW {
            style: WNDCLASS_STYLES(0),
            lpfnWndProc: Some(owner_wndproc_070),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: HINSTANCE::default(),
            hIcon: Default::default(),
            hCursor: Default::default(),
            hbrBackground: Default::default(),
            lpszMenuName: PCWSTR::null(),
            lpszClassName: PCWSTR::from_raw(cls_name.as_ptr()),
        };
        let _ = RegisterClassW(&wc);
    }
    let title_h = HSTRING::from("AutoScape");
    let owner = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR::from_raw(cls_name.as_ptr()),
            PCWSTR::from_raw(title_h.as_ptr()),
            WS_OVERLAPPEDWINDOW,
            120,
            120,
            900,
            640,
            None,
            None,
            None,
            None,
        )
    }
    .expect("create owner hwnd");
    unsafe {
        let _ = ShowWindow(owner, SW_SHOWNOACTIVATE);
    }

    let profile_dir = TempDir::new().unwrap();
    let opts = WebViewProbeOptions {
        enabled: true,
        profile_dir: profile_dir.path().join("wv2"),
        runtime_dir: None,
        spki_pin: None,
        probe_mode: true,
        desktop_mode: false,
        proxy_args: Vec::new(),
    };
    let layout = WebViewLayout {
        active_tab_id: 1,
        active_is_webview: true,
        permission_tab: None,
        narrow: false,
        show_favorites_bar: false,
        favorites_panel_open: false,
        open_menu: false,
        find_open: false,
        has_failure_banner: false,
        has_pending_banner: false,
        has_vault_banner: false,
        tab_strip_drag_left_dip: 200.0,
        split_active: false,
        split_primary_tab_id: None,
        split_secondary_tab_id: None,
        split_primary_is_webview: false,
        split_secondary_is_webview: false,
        split_ratio: 0.5,
        fullscreen_active: false,
        right_sidebar_dip: 0.0,
        modal_overlay_open: false,
    };

    let wait_until = |cmds_ref: &mut Vec<WebViewCommand>,
                      timeout: Duration,
                      pred: &mut dyn FnMut(&WebViewOutcome) -> bool|
     -> bool {
        let dl = Instant::now() + timeout;
        while Instant::now() < dl {
            unsafe {
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            let batch = std::mem::take(cmds_ref);
            let outs = sync_on_ui_thread(&opts, batch, layout);
            for o in &outs {
                if pred(o) {
                    return true;
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    };

    let url_a = format!("http://127.0.0.1:{port_a}/landing");
    let origin_b = format!("http://localhost:{port_b}");
    let url_b = format!("{origin_b}/users/clientarea.php");
    let secret_pw = "V2SS#CrossOrigin70";

    // 1. Navigate to Origin A first.
    let mut cmds = vec![WebViewCommand::Navigate {
        tab_id: 1,
        generation: 1,
        url: url_a,
    }];
    assert!(
        wait_until(&mut cmds, Duration::from_secs(15), &mut |o| {
            matches!(o, WebViewOutcome::Committed { title, .. } if title == "OriginA")
        }),
        "Origin A did not commit"
    );

    // 2. Cross-origin navigation to Origin B (http://localhost:<port_b>/users/clientarea.php).
    cmds.push(WebViewCommand::Navigate {
        tab_id: 1,
        generation: 2,
        url: url_b,
    });
    let mut saw_b_commit = false;
    assert!(
        wait_until(&mut cmds, Duration::from_secs(15), &mut |o| {
            if let WebViewOutcome::Committed { title, .. } = o {
                if title == "ClientAreaLogin" {
                    saw_b_commit = true;
                }
            }
            if let WebViewOutcome::LoginFormDetected { password_inputs, .. } = o {
                if *password_inputs > 0 && saw_b_commit {
                    return true;
                }
            }
            saw_b_commit
        }),
        "Origin B login page did not commit"
    );

    // Pump briefly so DOMContentLoaded + NavigationCompleted bridge ensure complete.
    let _ = wait_until(&mut cmds, Duration::from_millis(400), &mut |_| false);

    // 3. Submit POST form -> 302 redirect to /users/dashboard.php.
    cmds.push(WebViewCommand::Eval {
        tab_id: 1,
        key: "submit_post_form".into(),
        script: format!(
            r#"(function(){{
                document.getElementById('inputEmail').value = 'zhaopuming@gmail.com';
                document.getElementById('inputPassword').value = '{secret_pw}';
                document.getElementById('login').click();
                return 'clicked';
            }})()"#
        ),
    });

    let mut captured: Option<(String, String, String)> = None;
    let got_submit = wait_until(&mut cmds, Duration::from_secs(10), &mut |o| {
        if let WebViewOutcome::CredentialSubmitCaptured {
            origin,
            username,
            password,
            ..
        } = o
        {
            captured = Some((origin.clone(), username.clone(), password.clone()));
            return true;
        }
        false
    });
    assert!(
        got_submit,
        "expected CredentialSubmitCaptured across cross-origin POST+302"
    );
    let (cap_origin, cap_user, cap_pw) = captured.unwrap();
    assert_eq!(cap_origin, origin_b);
    assert_eq!(cap_user, "zhaopuming@gmail.com");
    assert_eq!(cap_pw, secret_pw);

    let snap = probe_evidence_snapshot().expect("probe snapshot");
    assert_eq!(snap["security"]["web_message_enabled"], false);
    assert!(
        !snap.to_string().contains(secret_pw),
        "password leaked into probe_evidence_snapshot!"
    );

    close_all_on_ui_thread();
    unsafe {
        let _ = DestroyWindow(owner);
    }
    stop.store(true, Ordering::Relaxed);
    let _ = srv_a.join();
    let _ = srv_b.join();
}
