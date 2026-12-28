use auto_scape::autolens::{
    build_lens_notes_payload, capture_lens_region, capture_lens_region_checked,
    check_lens_privacy, LensRegion,
};
use auto_scape::downloads::{
    decide_unknown_timeout_fallback, decide_unknown_timeout_fallback_since, Client, ServiceConfig,
    UnknownTimeoutDecision,
};
use serde_json::json;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};
use tempfile::TempDir;

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

fn spawn_mock_list_server(tasks_json: serde_json::Value) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    thread::spawn(move || {
        if let Ok((mut s, _)) = listener.accept() {
            let mut buf = vec![0u8; 8192];
            let _ = s.read(&mut buf);
            let body = json!({"tasks": tasks_json, "next_cursor": null}).to_string();
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = s.write_all(resp.as_bytes());
        }
    });
    format!("http://{addr}")
}

fn dead_port_url() -> String {
    let dead_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let dead_port = dead_listener.local_addr().unwrap().port();
    drop(dead_listener);
    format!("http://127.0.0.1:{dead_port}")
}

#[test]
fn acs01_unknown_timeout_cancels_on_fresh_nonempty_file_but_ignores_zero_byte_and_stale() {
    let dir = TempDir::new().unwrap();
    let started = now_secs();
    let cfg = ServiceConfig {
        daemon_url: dead_port_url(),
        cred: "test-cred".into(),
        dir: dir.path().to_path_buf(),
        service_pid: std::process::id(),
    };
    let client = Client::new(&cfg).unwrap();

    // 1. Fresh non-empty file -> CancelBrowserTargetExists
    let target = dir.path().join("race-b.bin");
    fs::write(&target, b"already-downloaded-by-service").unwrap();
    assert_eq!(
        decide_unknown_timeout_fallback_since(&target, &client, started),
        UnknownTimeoutDecision::CancelBrowserTargetExists
    );

    // 2. Zero-byte placeholder file must NOT falsely cancel browser download!
    let empty_target = dir.path().join("empty.bin");
    fs::write(&empty_target, b"").unwrap();
    assert_eq!(
        decide_unknown_timeout_fallback_since(&empty_target, &client, started),
        UnknownTimeoutDecision::ReleaseToBrowser
    );

    // 3. Stale file from yesterday (started_at far in future) must NOT falsely cancel!
    assert_eq!(
        decide_unknown_timeout_fallback_since(&target, &client, started + 3600),
        UnknownTimeoutDecision::ReleaseToBrowser
    );
}

#[test]
fn acs01_unknown_timeout_confirms_all_active_states_and_rejects_stale_completed() {
    let dir = TempDir::new().unwrap();
    let started = now_secs();

    // Active `verifying` state (not yet on final path) -> CancelBrowserTaskConfirmed(Task)
    let target = dir.path().join("verifying.bin");
    let daemon_url = spawn_mock_list_server(json!([
        {
            "task_id": "dl-task-42",
            "state": "verifying",
            "bytes_written": 4096,
            "total_bytes": 8192,
            "managed_target": target.to_string_lossy(),
            "updated_at": started
        }
    ]));
    let cfg = ServiceConfig {
        daemon_url,
        cred: "test-cred".into(),
        dir: dir.path().to_path_buf(),
        service_pid: std::process::id(),
    };
    let client = Client::new(&cfg).unwrap();
    match decide_unknown_timeout_fallback_since(&target, &client, started) {
        UnknownTimeoutDecision::CancelBrowserTaskConfirmed(t) => {
            assert_eq!(t.task_id, "dl-task-42");
            assert_eq!(t.state, "verifying");
        }
        other => panic!("expected CancelBrowserTaskConfirmed, got {other:?}"),
    }

    // Stale historical completed task (from 1 hour before started) -> ReleaseToBrowser
    let stale_target = dir.path().join("old-report.pdf");
    let daemon_url2 = spawn_mock_list_server(json!([
        {
            "task_id": "dl-old-1",
            "state": "completed",
            "bytes_written": 100,
            "total_bytes": 100,
            "managed_target": stale_target.to_string_lossy(),
            "updated_at": started - 3600
        }
    ]));
    let cfg2 = ServiceConfig {
        daemon_url: daemon_url2,
        cred: "test-cred".into(),
        dir: dir.path().to_path_buf(),
        service_pid: std::process::id(),
    };
    let client2 = Client::new(&cfg2).unwrap();
    assert_eq!(
        decide_unknown_timeout_fallback_since(&stale_target, &client2, started),
        UnknownTimeoutDecision::ReleaseToBrowser
    );
}

#[test]
fn acs01_unknown_timeout_releases_on_failed_task_and_ignores_symlink() {
    let dir = TempDir::new().unwrap();
    let target = dir.path().join("truly-missing.bin");
    let daemon_url = spawn_mock_list_server(json!([
        {
            "task_id": "dl-failed-1",
            "state": "failed",
            "bytes_written": 0,
            "total_bytes": 100,
            "managed_target": target.to_string_lossy(),
            "updated_at": now_secs()
        }
    ]));
    let cfg = ServiceConfig {
        daemon_url,
        cred: "test-cred".into(),
        dir: dir.path().to_path_buf(),
        service_pid: std::process::id(),
    };
    let client = Client::new(&cfg).unwrap();
    assert_eq!(
        decide_unknown_timeout_fallback(&target, &client),
        UnknownTimeoutDecision::ReleaseToBrowser
    );

    #[cfg(unix)]
    {
        let other = dir.path().join("other.bin");
        fs::write(&other, b"non-empty-bytes").unwrap();
        let sym = dir.path().join("sym.bin");
        std::os::unix::fs::symlink(&other, &sym).unwrap();
        let cfg2 = ServiceConfig {
            daemon_url: dead_port_url(),
            cred: "test-cred".into(),
            dir: dir.path().to_path_buf(),
            service_pid: std::process::id(),
        };
        let c2 = Client::new(&cfg2).unwrap();
        assert_eq!(
            decide_unknown_timeout_fallback(&sym, &c2),
            UnknownTimeoutDecision::ReleaseToBrowser
        );
    }
}

#[test]
fn acs21_lens_prewrite_privacy_gate_allowlist_redaction_and_concurrent_captures() {
    let dir = TempDir::new().unwrap();
    let region = LensRegion::default();

    // 1. InPrivate MUST block BEFORE creating `<storage_dir>/lens`
    let err_priv = capture_lens_region_checked(
        dir.path(),
        "https://docs.example/public",
        "Doc",
        "hello",
        region.clone(),
        "note",
        true,
    );
    assert!(err_priv.is_err());
    assert!(!dir.path().join("lens").exists());

    // 2. Comprehensive sensitive/disallowed URLs MUST block with ZERO disk touch & REDACTED errors
    for bad_url in [
        "file:///etc/passwd",
        "about:blank",
        "about:start?token=secret123",
        "chrome://settings",
        "chrome-extension://abcdef/popup.html",
        "edge://flags",
        "devtools://devtools/bundled/inspector.html",
        "mailto:alice@example.com",
        "ftp://files.example/pub",
        "data:text/html,<script>1</script>",
        "javascript:alert(1)",
        "fi\nle:///etc/passwd",
        "https://alice:SUPER_SECRET_PASS@example.com/page",
        "https://bank.example/",
        "https://login.corp.example/",
        "https://example.com/%6cogin",
        "https://example.com/user-login",
        "https://example.com?token=SUPER_SECRET_TOKEN",
        "https://example.com/?payment=1",
        "https://vault.example/oauth/callback",
    ] {
        let err = check_lens_privacy(bad_url, false).unwrap_err();
        assert!(!err.contains("SUPER_SECRET"), "error leaked raw secret: {err}");
        let res = capture_lens_region(dir.path(), bad_url, "Title", "body", region.clone(), "note");
        assert!(res.is_err(), "expected reject for {bad_url}");
        assert!(
            !dir.path().join("lens").exists(),
            "sensitive URL {bad_url} must not create lens directory"
        );
    }

    // 3. Valid public URL writes derived_svg_card with XML 1.0 sanitization & 0o600 permissions
    let snap = capture_lens_region_checked(
        dir.path(),
        "https://docs.example/architecture",
        "Arch\x01\x07 <Title>",
        "# Heading\n\nBody\x02 text",
        region.clone(),
        "Note & 'quote'\x0b",
        false,
    )
    .unwrap();
    assert_eq!(snap.artifact_kind.as_deref(), Some("derived_svg_card"));
    let svg_path = snap.artifact_path.as_ref().unwrap();
    let svg_bytes = fs::read_to_string(svg_path).unwrap();
    assert!(!svg_bytes.contains('\x01') && !svg_bytes.contains('\x0b'));
    assert!(svg_bytes.contains("&lt;Title&gt;") && svg_bytes.contains("&apos;quote&apos;"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(svg_path).unwrap().permissions().mode() & 0o777, 0o600);
    }
    let (src, att_path, att_name) = build_lens_notes_payload(&snap, "Note").unwrap();
    assert_eq!(src.locator.kind, "region");
    assert!(!att_path.is_empty() && att_name.ends_with(".svg"));

    // 4. Concurrent same-ms captures produce distinct non-colliding files (zero tmp collision!)
    let shared_dir = Arc::new(dir.path().to_path_buf());
    let handles: Vec<_> = (0..8)
        .map(|_| {
            let d = Arc::clone(&shared_dir);
            let r = region.clone();
            thread::spawn(move || {
                capture_lens_region_checked(
                    &d,
                    "https://docs.example/concurrent",
                    "Same Title",
                    "Identical body",
                    r,
                    "note",
                    false,
                )
                .unwrap()
            })
        })
        .collect();
    let mut ids = std::collections::BTreeSet::new();
    for h in handles {
        let s = h.join().unwrap();
        assert!(s.artifact_path.as_ref().unwrap().exists());
        assert!(ids.insert(s.capture_id));
    }
    assert_eq!(ids.len(), 8);
}
