use auto_scape::autolens::{
    build_lens_notes_payload, capture_lens_region, capture_lens_region_checked,
    check_lens_privacy, LensRegion,
};
use auto_scape::downloads::{
    decide_unknown_timeout_fallback, Client, ServiceConfig, UnknownTimeoutDecision,
};
use serde_json::json;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread;
use tempfile::TempDir;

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

#[test]
fn acs01_unknown_timeout_cancels_when_service_already_landed_target() {
    let dir = TempDir::new().unwrap();
    let target = dir.path().join("race-b.bin");
    fs::write(&target, b"already-downloaded-by-service").unwrap();

    // Unreachable daemon port: local file check must STILL prevent browser duplicate fallback
    let dead_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let dead_port = dead_listener.local_addr().unwrap().port();
    drop(dead_listener);

    let cfg = ServiceConfig {
        daemon_url: format!("http://127.0.0.1:{dead_port}"),
        cred: "test-cred".into(),
        dir: dir.path().to_path_buf(),
        service_pid: std::process::id(),
    };
    let client = Client::new(&cfg).unwrap();
    assert_eq!(
        decide_unknown_timeout_fallback(&target, &client),
        UnknownTimeoutDecision::CancelBrowserTargetExists
    );
}

#[test]
fn acs01_unknown_timeout_cancels_when_list_confirms_active_or_completed_task() {
    let dir = TempDir::new().unwrap();
    let target = dir.path().join("in-flight.bin");
    let daemon_url = spawn_mock_list_server(json!([
        {
            "task_id": "dl-task-42",
            "state": "running",
            "bytes_written": 4096,
            "total_bytes": 8192,
            "managed_target": target.to_string_lossy(),
            "updated_at": 1700000000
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
        UnknownTimeoutDecision::CancelBrowserTaskConfirmed("dl-task-42".into())
    );
}

#[test]
fn acs01_unknown_timeout_releases_only_when_no_file_and_no_service_task() {
    let dir = TempDir::new().unwrap();
    let target = dir.path().join("truly-missing.bin");
    let daemon_url = spawn_mock_list_server(json!([
        {
            "task_id": "dl-failed-1",
            "state": "failed",
            "bytes_written": 0,
            "total_bytes": 100,
            "managed_target": target.to_string_lossy(),
            "updated_at": 1700000000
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

    // Symlink at target_path must NOT fool the regular-file check
    #[cfg(unix)]
    {
        let other = dir.path().join("other.bin");
        fs::write(&other, b"x").unwrap();
        let sym = dir.path().join("sym.bin");
        std::os::unix::fs::symlink(&other, &sym).unwrap();
        let dead_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let dead_port = dead_listener.local_addr().unwrap().port();
        drop(dead_listener);
        let cfg2 = ServiceConfig {
            daemon_url: format!("http://127.0.0.1:{dead_port}"),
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
fn acs21_lens_prewrite_privacy_gate_zero_disk_touch_and_derived_svg_card() {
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
    assert!(
        !dir.path().join("lens").exists(),
        "InPrivate capture must not create lens directory"
    );

    // 2. Sensitive URLs MUST block BEFORE creating `<storage_dir>/lens`
    for bad_url in [
        "file:///etc/passwd",
        "about:blank",
        "chrome://settings",
        "edge://flags",
        "data:text/html,<script>1</script>",
        "javascript:alert(1)",
        "https://alice:secret@example.com/page",
        "https://bank.example/login",
        "https://vault.example/oauth/callback",
    ] {
        assert!(check_lens_privacy(bad_url, false).is_err(), "expected reject for {bad_url}");
        let res = capture_lens_region(dir.path(), bad_url, "Title", "body", region.clone(), "note");
        assert!(res.is_err(), "expected capture_lens_region reject for {bad_url}");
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
        region,
        "Note & 'quote'\x0b",
        false,
    )
    .unwrap();
    assert_eq!(snap.artifact_kind.as_deref(), Some("derived_svg_card"));
    let svg_path = snap.artifact_path.as_ref().unwrap();
    assert!(svg_path.exists());
    let svg_bytes = fs::read_to_string(svg_path).unwrap();
    assert!(!svg_bytes.contains('\x01'));
    assert!(!svg_bytes.contains('\x07'));
    assert!(!svg_bytes.contains('\x02'));
    assert!(!svg_bytes.contains('\x0b'));
    assert!(svg_bytes.contains("&lt;Title&gt;"));
    assert!(svg_bytes.contains("&apos;quote&apos;"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(svg_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "lens derived svg card must be 0600");
    }

    let (src, att_path, att_name) = build_lens_notes_payload(&snap, "Note").unwrap();
    assert_eq!(src.locator.kind, "region");
    assert!(!att_path.is_empty() && att_name.ends_with(".svg"));
}
