use auto_scape::app_sandbox::{
    ed25519_public_key_from_seed, ed25519_sign_with_seed, sha256_hex, AppCacheManager,
    AppFsSandbox, AppSandboxDb, InstalledAppEntry, PrivilegeCap, PrivilegeGate,
    PublisherTrustStore, RemoteServiceBinding, ServiceBindingRegistry,
};
use auto_scape::remote_app::verify_signed_manifest;
use tempfile::TempDir;

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn p030_v01_fs_sandbox_containment_and_quota() {
    let dir = TempDir::new().unwrap();
    let sb = AppFsSandbox::open(dir.path(), "pub.example/demo", 64).unwrap();

    // Reject traversal, absolute, drive, and NUL paths.
    assert!(sb.write_bytes("../escape.txt", b"x").is_err());
    assert!(sb.write_bytes("/etc/passwd", b"x").is_err());
    assert!(sb.write_bytes("C:\\Windows\\system32\\a", b"x").is_err());
    assert!(sb.write_bytes("\\\\server\\share\\file", b"x").is_err());
    assert!(sb.write_bytes("a\0b.txt", b"x").is_err());

    // Normal read/write/list/remove.
    sb.write_bytes("data/note.txt", b"hello sandbox").unwrap();
    assert_eq!(sb.read_bytes("data/note.txt").unwrap(), b"hello sandbox");
    assert_eq!(sb.list_files().unwrap(), vec!["data/note.txt"]);

    // Quota rejection.
    assert!(sb.write_bytes("big.bin", &[0u8; 80]).is_err());

    // Remove works and frees quota.
    sb.remove_file("data/note.txt").unwrap();
    assert!(sb.list_files().unwrap().is_empty());
}

#[test]
fn p030_v02_sandbox_db_isolation_and_persistence() {
    let dir = TempDir::new().unwrap();
    {
        let mut db_a = AppSandboxDb::open_or_init(dir.path(), "app.alpha", "state", 1024).unwrap();
        let mut db_b = AppSandboxDb::open_or_init(dir.path(), "app.beta", "state", 1024).unwrap();
        assert!(db_a.db_path.ends_with("state.sqlite3"));
        db_a.put_kv("token", "alpha-only").unwrap();
        db_b.put_kv("token", "beta-only").unwrap();
        assert_eq!(db_a.get_kv("token"), Some("alpha-only"));
        assert_eq!(db_b.get_kv("token"), Some("beta-only"));
    }

    // Reopen verifies persistence across instances.
    let mut db_a2 = AppSandboxDb::open_or_init(dir.path(), "app.alpha", "state", 1024).unwrap();
    assert_eq!(db_a2.get_kv("token"), Some("alpha-only"));
    assert_eq!(db_a2.list_keys(), vec!["token"]);
    assert!(db_a2.db_size_bytes() > 0);
    db_a2.wipe().unwrap();
    assert!(db_a2.list_keys().is_empty());
}

#[test]
fn p030_v03_privilege_gate_deny_by_default_and_audit() {
    let mut gate = PrivilegeGate::new();
    let app = "remote.app/todo";
    assert!(gate.check(app, PrivilegeCap::ProcessSpawn, "cmd.exe").is_err());
    assert!(gate.check(app, PrivilegeCap::FsWrite, "data.txt").is_err());
    assert!(gate
        .check(app, PrivilegeCap::NetOutbound, "https://api.example.com/v1")
        .is_err());

    gate.grant(app, PrivilegeCap::FsWrite);
    gate.grant(app, PrivilegeCap::NetOutbound);
    gate.set_net_allowlist(app, vec!["*.example.com".into()]);

    assert!(gate.check(app, PrivilegeCap::FsWrite, "data.txt").is_ok());
    assert!(gate
        .check(app, PrivilegeCap::NetOutbound, "https://api.example.com/v1")
        .is_ok());
    assert!(gate
        .check(app, PrivilegeCap::NetOutbound, "https://evil.org/exfil")
        .is_err());

    assert_eq!(gate.audit_log().len(), 6);
    assert!(!gate.audit_log()[0].allowed);
    assert!(gate.audit_log()[3].allowed);
}

#[test]
fn p030_v04_signed_remote_manifest_ed25519_and_digest() {
    let seed = [0x42u8; 32];
    let pubkey = ed25519_public_key_from_seed(&seed);
    let mut trust = PublisherTrustStore::new();
    trust
        .pin_publisher_hex("trusted.pub", &to_hex(&pubkey))
        .unwrap();

    let artifact = b"AVAB-bytecode-payload";
    let digest = sha256_hex(artifact);
    let manifest = format!(r#"{{"app_id":"trusted.pub/demo","version":"1.2.0","sha256":"{digest}"}}"#);
    let sig = ed25519_sign_with_seed(&seed, manifest.as_bytes());
    let sig_hex = to_hex(&sig);

    assert!(verify_signed_manifest(
        &trust,
        "trusted.pub",
        manifest.as_bytes(),
        &sig_hex,
        Some(artifact),
        Some(&digest),
    )
    .is_ok());

    // Tampered manifest fails.
    assert!(verify_signed_manifest(
        &trust,
        "trusted.pub",
        b"tampered",
        &sig_hex,
        Some(artifact),
        Some(&digest),
    )
    .is_err());

    // Tampered artifact fails digest.
    assert!(verify_signed_manifest(
        &trust,
        "trusted.pub",
        manifest.as_bytes(),
        &sig_hex,
        Some(b"corrupted"),
        Some(&digest),
    )
    .is_err());

    // Untrusted publisher fails.
    assert!(verify_signed_manifest(
        &trust,
        "unknown.pub",
        manifest.as_bytes(),
        &sig_hex,
        None,
        None,
    )
    .is_err());
}

#[test]
fn p030_v05_cache_quota_eviction_and_update_check() {
    let mut cache = AppCacheManager::new(100, 150);
    assert!(cache
        .install_or_swap(InstalledAppEntry {
            app_id: "too.big".into(),
            version: "1.0.0".into(),
            sha256: "aaa".into(),
            size_bytes: 120,
            last_used_ms: 1,
        })
        .is_err());

    let e1 = cache
        .install_or_swap(InstalledAppEntry {
            app_id: "app.one".into(),
            version: "1.0.0".into(),
            sha256: "sha1".into(),
            size_bytes: 80,
            last_used_ms: 10,
        })
        .unwrap();
    assert!(e1.is_empty());

    let e2 = cache
        .install_or_swap(InstalledAppEntry {
            app_id: "app.two".into(),
            version: "2.0.0".into(),
            sha256: "sha2".into(),
            size_bytes: 90,
            last_used_ms: 20,
        })
        .unwrap();
    assert_eq!(e2, vec!["app.one"]);
    assert_eq!(cache.total_used_bytes(), 90);

    let upd = cache.check_update("app.two", "2.1.0", "sha2-new");
    assert!(upd.update_available);
    assert!(upd.digest_changed);
    let same = cache.check_update("app.two", "2.0.0", "sha2");
    assert!(!same.update_available);
}

#[test]
fn p030_v06_remote_service_binding_https_and_leases() {
    let mut reg = ServiceBindingRegistry::new();

    // Plaintext HTTP rejected when loopback flag is false.
    assert!(reg
        .register(RemoteServiceBinding {
            app_id: "app.todo".into(),
            service_name: "todo.store".into(),
            endpoint_url: "http://api.example.com/todo".into(),
            expected_origin: "http://api.example.com".into(),
            allow_loopback_http: false,
            timeout_ms: 5000,
            max_retries: 2,
        })
        .is_err());

    // Origin mismatch rejected.
    assert!(reg
        .register(RemoteServiceBinding {
            app_id: "app.todo".into(),
            service_name: "todo.store".into(),
            endpoint_url: "https://other.example.com/todo".into(),
            expected_origin: "https://api.example.com".into(),
            allow_loopback_http: false,
            timeout_ms: 5000,
            max_retries: 2,
        })
        .is_err());

    // Valid HTTPS binding & lease lifecycle.
    reg.register(RemoteServiceBinding {
        app_id: "app.todo".into(),
        service_name: "todo.store".into(),
        endpoint_url: "https://api.example.com/todo".into(),
        expected_origin: "https://api.example.com".into(),
        allow_loopback_http: false,
        timeout_ms: 5000,
        max_retries: 2,
    })
    .unwrap();

    assert!(reg.acquire_lease("app.todo", "unknown").is_err());
    let lease = reg.acquire_lease("app.todo", "todo.store").unwrap();
    assert_eq!(reg.active_lease_count(), 1);
    assert!(reg.release_lease(&lease.lease_id));
    assert_eq!(reg.active_lease_count(), 0);
}
