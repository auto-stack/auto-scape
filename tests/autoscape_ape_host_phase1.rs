use auto_ape::av::compile_text_str_abc;
use auto_ape::store::pack_apepkg;
use auto_ape::{EditorTabExecConfig, Error as ApeError, TabInstanceStatus, UiNode};
use auto_scape::browser_shell::AutoscapeHost;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};
use tempfile::TempDir;

fn build_tool_tab_apepkg(
    dir: &Path,
    name: &str,
    pac_atom: &str,
    payload_file: &str,
    payload_bytes: &[u8],
) -> std::path::PathBuf {
    let dec = dir.join(format!("{name}.pac.at"));
    let pay_dir = dir.join(format!("{name}_payload"));
    fs::create_dir_all(&pay_dir).unwrap();
    fs::write(&dec, pac_atom).unwrap();
    fs::write(pay_dir.join(payload_file), payload_bytes).unwrap();
    let apkg = dir.join(format!("{name}.apepkg"));
    pack_apepkg(&dec, &pay_dir, &apkg).unwrap();
    apkg
}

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

fn counter_tool_at_source() -> &'static [u8] {
    br#"fn main(input str) str {
    if input.contains("\"action\":\"hang\"") {
        while true {}
    }
    if input.contains("\"action\":\"inc_b\"") {
        if input.contains("\"theme\":\"dark\"") {
            return "{\"title\":\"Tool B (dark)\",\"view\":{\"kind\":\"column\",\"children\":[{\"kind\":\"text\",\"value\":\"tab=B count=2 theme=dark\"}]},\"state\":{\"tab\":\"B\",\"count\":2}}"
        }
        return "{\"title\":\"Tool B\",\"view\":{\"kind\":\"column\",\"children\":[{\"kind\":\"text\",\"value\":\"tab=B count=2 theme=light\"}]},\"state\":{\"tab\":\"B\",\"count\":2}}"
    }
    if input.contains("\"action\":\"inc_a\"") {
        if input.contains("\"theme\":\"dark\"") {
            return "{\"title\":\"Tool A (dark)\",\"view\":{\"kind\":\"column\",\"children\":[{\"kind\":\"text\",\"value\":\"tab=A count=1 theme=dark\"}]},\"state\":{\"tab\":\"A\",\"count\":1}}"
        }
        return "{\"title\":\"Tool A\",\"view\":{\"kind\":\"column\",\"children\":[{\"kind\":\"text\",\"value\":\"tab=A count=1 theme=light\"}]},\"state\":{\"tab\":\"A\",\"count\":1}}"
    }
    if input.contains("\"theme\":\"dark\"") {
        return "{\"title\":\"Tool (dark)\",\"view\":{\"kind\":\"text\",\"value\":\"init theme=dark\"}}"
    }
    return "{\"title\":\"Tool\",\"view\":{\"kind\":\"text\",\"value\":\"init theme=light\"}}"
}"#
}

fn counter_tool_pac_abc(host: &str, perms: &str) -> String {
    format!(
        r#"{{
  schema: "ape.plugin/v2"
  id: "acme.inspector"
  version: "1.0.0"
  host: "{host}"
  permissions: {perms}
  settings: {{
    theme: {{ kind: "enum", default: "light", values: ["light", "dark"] }}
  }}
  contributes: [
    {{ id: "inspector-tab", point: "ui.editor_tab/v1", payload: "abc", file: "inspector.abc" }}
  ]
}}"#
    )
}

#[test]
fn p021_v01_host_isolation_and_admission() {
    let root = TempDir::new().unwrap();
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(root.path().to_path_buf(), cfg.path().to_path_buf());

    let abc = compile_text_str_abc(counter_tool_at_source()).unwrap();

    // 1. Cross-host ("autoedit") package rejected by autoscape registry
    let edit_pkg = build_tool_tab_apepkg(
        root.path(),
        "wrong_host",
        &counter_tool_pac_abc("autoedit", r#"["ui.render", "code.abc"]"#),
        "inspector.abc",
        &abc,
    );
    assert!(matches!(
        host.ape_host_mut().install_package(&edit_pkg),
        Err(ApeError::Compatibility(_))
    ));

    // 2. Missing ui.render permission rejected at pack/admission
    let no_ui_pac = root.path().join("no_ui.pac.at");
    let no_ui_pay = root.path().join("no_ui_pay");
    fs::create_dir_all(&no_ui_pay).unwrap();
    fs::write(&no_ui_pac, counter_tool_pac_abc("autoscape", r#"["code.abc"]"#)).unwrap();
    fs::write(no_ui_pay.join("inspector.abc"), &abc).unwrap();
    assert!(matches!(
        pack_apepkg(&no_ui_pac, &no_ui_pay, &root.path().join("no_ui.apepkg")),
        Err(ApeError::Permission(_))
    ));

    // 3. Abc without code.abc permission rejected at pack/admission
    let no_code_pac = root.path().join("no_code.pac.at");
    let no_code_pay = root.path().join("no_code_pay");
    fs::create_dir_all(&no_code_pay).unwrap();
    fs::write(&no_code_pac, counter_tool_pac_abc("autoscape", r#"["ui.render"]"#)).unwrap();
    fs::write(no_code_pay.join("inspector.abc"), &abc).unwrap();
    assert!(matches!(
        pack_apepkg(&no_code_pac, &no_code_pay, &root.path().join("no_code.apepkg")),
        Err(ApeError::Permission(_))
    ));

    // 4. Third-party source payload rejected (first-party unsigned source is ok, signed third-party source is refused)
    let third_party_src = r#"{
  schema: "ape.plugin/v2"
  id: "acme.third"
  version: "1.0.0"
  publisher: "thirdparty"
  host: "autoscape"
  permissions: ["ui.render"]
  contributes: [
    { id: "tab", point: "ui.editor_tab/v1", payload: "source", file: "main.at" }
  ]
}"#;
    let tp_pkg = build_tool_tab_apepkg(
        root.path(),
        "tp_src",
        third_party_src,
        "main.at",
        counter_tool_at_source(),
    );
    assert!(matches!(
        host.ape_host_mut().install_package(&tp_pkg),
        Err(ApeError::Permission(_))
    ));

    // 5. Valid autoscape .apepkg with ui.render + code.abc + storage.plugin succeeds
    let ok_pkg = build_tool_tab_apepkg(
        root.path(),
        "ok",
        &counter_tool_pac_abc("autoscape", r#"["ui.render", "code.abc", "storage.plugin"]"#),
        "inspector.abc",
        &abc,
    );
    let cat = host.ape_host_mut().install_package(&ok_pkg).unwrap();
    assert_eq!(cat.summaries().len(), 1);
}

#[test]
fn p021_v02_dual_tool_tabs_independent_state_and_shared_settings() {
    let root = TempDir::new().unwrap();
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(root.path().to_path_buf(), cfg.path().to_path_buf());

    // Worker runs on a dedicated background thread distinct from UI/test thread
    let worker_tid = host.ape_host().worker_thread_id().unwrap();
    assert_ne!(worker_tid, std::thread::current().id());

    let abc = compile_text_str_abc(counter_tool_at_source()).unwrap();
    let ok_pkg = build_tool_tab_apepkg(
        root.path(),
        "inspector",
        &counter_tool_pac_abc("autoscape", r#"["ui.render", "code.abc", "storage.plugin"]"#),
        "inspector.abc",
        &abc,
    );
    host.ape_host_mut().install_package(&ok_pkg).unwrap();

    // Open TWO native tool tabs from the same plugin
    let (idx_a, tid_a) = host
        .open_ape_tool_tab("acme.inspector", "inspector", serde_json::json!({"tab": "A"}))
        .unwrap();
    let (idx_b, tid_b) = host
        .open_ape_tool_tab("acme.inspector", "inspector", serde_json::json!({"tab": "B"}))
        .unwrap();
    assert_ne!(idx_a, idx_b);
    assert_ne!(tid_a, tid_b);
    assert_eq!(host.ape_host().open_tab_count(), 2);

    // Dispatch independent events to tab A and tab B
    host.dispatch_ape_tab_event(&tid_a, "inc_a", serde_json::json!({})).unwrap();
    host.dispatch_ape_tab_event(&tid_b, "inc_b", serde_json::json!({})).unwrap();
    assert_eq!(wait_for_ape_commits(&mut host, 2), 2);

    let snap_a = host.ape_host().tab_snapshot(&tid_a).unwrap();
    let snap_b = host.ape_host().tab_snapshot(&tid_b).unwrap();
    assert_eq!(snap_a.title, "Tool A");
    assert_eq!(snap_b.title, "Tool B");
    assert_eq!(
        snap_a.view,
        Some(UiNode::Column {
            children: vec![UiNode::Text {
                value: "tab=A count=1 theme=light".into()
            }]
        })
    );
    assert_eq!(
        snap_b.view,
        Some(UiNode::Column {
            children: vec![UiNode::Text {
                value: "tab=B count=2 theme=light".into()
            }]
        })
    );

    // Shared plugin-level setting change ("theme" = "dark") propagates to BOTH tabs
    host.ape_host_mut()
        .set_plugin_setting("acme.inspector", "theme", serde_json::json!("dark"))
        .unwrap();
    host.dispatch_ape_tab_event(&tid_a, "inc_a", serde_json::json!({})).unwrap();
    host.dispatch_ape_tab_event(&tid_b, "inc_b", serde_json::json!({})).unwrap();
    assert_eq!(wait_for_ape_commits(&mut host, 2), 2);

    assert_eq!(host.ape_host().tab_snapshot(&tid_a).unwrap().title, "Tool A (dark)");
    assert_eq!(host.ape_host().tab_snapshot(&tid_b).unwrap().title, "Tool B (dark)");
}

#[test]
fn p021_v03_stale_generation_drop_and_single_tab_reclamation() {
    let root = TempDir::new().unwrap();
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(root.path().to_path_buf(), cfg.path().to_path_buf());

    let abc = compile_text_str_abc(counter_tool_at_source()).unwrap();
    let ok_pkg = build_tool_tab_apepkg(
        root.path(),
        "inspector",
        &counter_tool_pac_abc("autoscape", r#"["ui.render", "code.abc", "storage.plugin"]"#),
        "inspector.abc",
        &abc,
    );
    host.ape_host_mut().install_package(&ok_pkg).unwrap();

    let (idx_a, tid_a) = host
        .open_ape_tool_tab("acme.inspector", "inspector", serde_json::json!({"tab": "A"}))
        .unwrap();
    let (_idx_b, tid_b) = host
        .open_ape_tool_tab("acme.inspector", "inspector", serde_json::json!({"tab": "B"}))
        .unwrap();
    assert_eq!(host.ape_host().open_tab_count(), 2);

    // Dispatch event on tab A, then immediately close tab A via Shell close_tab before/while worker finishes
    host.dispatch_ape_tab_event(&tid_a, "inc_a", serde_json::json!({})).unwrap();
    host.close_tab(idx_a).unwrap();
    assert_eq!(host.ape_host().open_tab_count(), 1);
    assert!(host.ape_host().tab_snapshot(&tid_a).is_none());

    // Pump worker results: stale result for closed tab A is dropped without error
    std::thread::sleep(Duration::from_millis(40));
    assert_eq!(host.poll_ape_updates(), 0);

    // Tab B remains completely unaffected
    host.dispatch_ape_tab_event(&tid_b, "inc_b", serde_json::json!({})).unwrap();
    assert_eq!(wait_for_ape_commits(&mut host, 1), 1);
    assert_eq!(host.ape_host().tab_snapshot(&tid_b).unwrap().title, "Tool B");
}

#[test]
fn p021_v04_over_budget_fault_isolation_and_last_good_view() {
    let root = TempDir::new().unwrap();
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(root.path().to_path_buf(), cfg.path().to_path_buf());

    host.ape_host_mut().set_exec_config(EditorTabExecConfig {
        max_steps: 20_000,
        max_frames: 32,
        max_slot_bytes: 2 * 1024 * 1024,
        wall_ms: 80,
    });

    let abc = compile_text_str_abc(counter_tool_at_source()).unwrap();
    let ok_pkg = build_tool_tab_apepkg(
        root.path(),
        "inspector",
        &counter_tool_pac_abc("autoscape", r#"["ui.render", "code.abc", "storage.plugin"]"#),
        "inspector.abc",
        &abc,
    );
    host.ape_host_mut().install_package(&ok_pkg).unwrap();

    let (_idx_a, tid_a) = host
        .open_ape_tool_tab("acme.inspector", "inspector", serde_json::json!({"tab": "A"}))
        .unwrap();
    let (_idx_b, tid_b) = host
        .open_ape_tool_tab("acme.inspector", "inspector", serde_json::json!({"tab": "B"}))
        .unwrap();

    // Establish a known good view on tab A
    host.dispatch_ape_tab_event(&tid_a, "inc_a", serde_json::json!({})).unwrap();
    assert_eq!(wait_for_ape_commits(&mut host, 1), 1);
    let last_good = host.ape_host().tab_snapshot(&tid_a).unwrap().view.clone();
    assert!(last_good.is_some());

    // Trigger infinite loop ("hang") on tab A -> over-budget fault, must retain last_good_view!
    host.dispatch_ape_tab_event(&tid_a, "hang", serde_json::json!({})).unwrap();
    assert_eq!(wait_for_ape_commits(&mut host, 1), 1);

    let faulted_a = host.ape_host().tab_snapshot(&tid_a).unwrap();
    assert_eq!(faulted_a.status, TabInstanceStatus::Faulted);
    assert!(!faulted_a.err.is_empty());
    assert_eq!(faulted_a.view, last_good);

    // Tab B stays Active and responsive!
    host.dispatch_ape_tab_event(&tid_b, "inc_b", serde_json::json!({})).unwrap();
    assert_eq!(wait_for_ape_commits(&mut host, 1), 1);
    let snap_b = host.ape_host().tab_snapshot(&tid_b).unwrap();
    assert_eq!(snap_b.status, TabInstanceStatus::Active);
    assert_eq!(snap_b.title, "Tool B");
}

#[test]
fn p021_v05_revoke_and_uninstall_reconciliation() {
    let root = TempDir::new().unwrap();
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(root.path().to_path_buf(), cfg.path().to_path_buf());

    let abc = compile_text_str_abc(counter_tool_at_source()).unwrap();
    let ok_pkg = build_tool_tab_apepkg(
        root.path(),
        "inspector",
        &counter_tool_pac_abc("autoscape", r#"["ui.render", "code.abc", "storage.plugin"]"#),
        "inspector.abc",
        &abc,
    );
    host.ape_host_mut().install_package(&ok_pkg).unwrap();

    let (_idx_a, tid_a) = host
        .open_ape_tool_tab("acme.inspector", "inspector", serde_json::json!({}))
        .unwrap();
    assert_eq!(
        host.ape_host().tab_snapshot(&tid_a).unwrap().status,
        TabInstanceStatus::Active
    );

    // Revoke marks active tool tab Faulted cleanly
    host.ape_host_mut().revoke("acme.inspector").unwrap();
    let after_revoke = host.ape_host().tab_snapshot(&tid_a).unwrap();
    assert_eq!(after_revoke.status, TabInstanceStatus::Faulted);
    assert!(after_revoke.err.contains("retired or revoked"));

    // Uninstall also succeeds cleanly
    host.ape_host_mut().uninstall("acme.inspector").unwrap();
    assert_eq!(host.ape_host().metrics_snapshot().unwrap().plugins.len(), 0);
}
