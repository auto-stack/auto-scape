#![cfg(windows)]

use auto_scape::auto_shell::AutoShellRuntime;
use auto_scape::browser_shell::{resolve_fixture_root, AutoscapeHost};
use auto_scape::headless::{HeadlessContextPool, HeadlessViewport, ResourceBlockPolicy};
use auto_scape::mcp_server::McpSession;
use auto_scape::task_manager::{
    capture_task_manager_snapshot, task_manager_terminate_row, TaskCategory,
};
use auto_ui_runtime::ui::ace_state_bridge::AceStateValue;
use serde_json::json;
use std::path::PathBuf;
use tempfile::TempDir;

fn fixture_root() -> PathBuf {
    resolve_fixture_root().expect("ASE fixtures root must exist")
}

#[test]
fn p039_v01_v02_v03_snapshot_protections_and_actions() {
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture_root(), cfg.path().to_path_buf());
    host.new_gallery_tab(); // tab 1 active, tab 0 background
    let snap = capture_task_manager_snapshot(&host, &["default".into(), "agent-1".into()]);
    assert!(snap.rows.iter().any(|r| r.row_id == "shell:main" && !r.can_terminate));
    assert!(snap
        .rows
        .iter()
        .any(|r| r.category == TaskCategory::AiAgentContext && r.row_id == "ai:agent-1"));

    // Main shell cannot be terminated.
    assert!(task_manager_terminate_row(&mut host, "shell:main").is_err());

    // Open Task Manager via .at runtime, hibernate background tab 0, then end it.
    let mut shell = AutoShellRuntime::from_host(&host, false).expect("start shell");
    shell
        .dispatch_ui_event(&mut host, false, None, "OpenTaskManager", &[])
        .unwrap();
    assert!(host.task_manager_open());
    // row 0 = shell:main, row 1 = tab:0 (background), row 2 = tab:1 (active)
    let tab0_id = host.tabs()[0].id;
    shell
        .dispatch_ui_event(
            &mut host,
            false,
            None,
            "TaskManagerHibernate",
            &[AceStateValue::Int(1)],
        )
        .unwrap();
    assert!(host.hibernation().is_hibernated(tab0_id));

    let tabs_before = host.tabs().len();
    shell
        .dispatch_ui_event(
            &mut host,
            false,
            None,
            "TaskManagerEnd",
            &[AceStateValue::Int(1)],
        )
        .unwrap();
    assert_eq!(host.tabs().len(), tabs_before - 1);
}

#[test]
fn p039_v05_mcp_task_manager_list() {
    let cfg = TempDir::new().unwrap();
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
            "jsonrpc":"2.0","id":1,"method":"tools/call",
            "params":{"name":"task_manager_list","arguments":{}}
        }))
        .unwrap();
    assert_eq!(res["result"]["isError"], false);
    assert!(res["result"]["structuredContent"]["total_rows"].as_u64().unwrap() >= 2);
}
