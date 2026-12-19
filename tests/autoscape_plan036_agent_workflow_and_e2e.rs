#![cfg(windows)]

use auto_scape::agent_orchestrator::{
    AgentOrchestrator, WorkflowAction, WorkflowRunConfig, WorkflowTaskSpec,
};
use auto_scape::ai_guardrails::{GuardrailEngine, GuardrailPolicy};
use auto_scape::auto_shell::AutoShellRuntime;
use auto_scape::browser_shell::{resolve_fixture_root, AutoscapeHost};
use auto_scape::headless::{HeadlessContextPool, HeadlessViewport, ResourceBlockPolicy};
use auto_scape::hitl_handoff::{HandoffReason, HitlHandoffManager};
use auto_scape::mcp_server::McpSession;
use auto_scape::page_memory::PageMemoryIndex;
use auto_ui_runtime::ui::ace_state_bridge::AceStateValue;
use serde_json::json;
use std::path::PathBuf;
use tempfile::TempDir;

fn fixture_root() -> PathBuf {
    resolve_fixture_root().expect("ASE fixtures root must exist")
}

#[test]
fn p036_v01_v02_v03_parallel_workflow_guardrails_hitl_and_memory() {
    let cfg_dir = TempDir::new().unwrap();
    let mut guardrails = GuardrailEngine::new(GuardrailPolicy {
        deny_domains: vec!["blocked.example".into()],
        ..Default::default()
    });
    let mut handoff = HitlHandoffManager::new();
    handoff.request_handoff(
        "wf-t3",
        0,
        "https://auth.example/login",
        HandoffReason::LoginRequired,
        "Sign in manually",
    );
    let mut mem = PageMemoryIndex::open(cfg_dir.path());

    let dirty_html = format!(
        "<html><head><style>body{{color:red}}</style><script>ad()</script></head><body><nav>menu</nav><article><h1>AutoScape Engine</h1><p>Parallel distillation saves massive LLM tokens.</p></article><footer>{}</footer></body></html>",
        "noise ".repeat(60)
    );

    let tasks = vec![
        WorkflowTaskSpec {
            task_id: "t1".into(),
            url: "app://auto.demo.counter/".into(),
            goal: "Increment counter".into(),
            raw_html: None,
            actions: vec![
                WorkflowAction::ClickButtonByName { name: "+".into() },
                WorkflowAction::ExtractAutoDown,
            ],
            extract_autodown: true,
            index_to_memory: true,
        },
        WorkflowTaskSpec {
            task_id: "t2".into(),
            url: "https://article.example/news".into(),
            goal: "Distill article".into(),
            raw_html: Some(dirty_html),
            actions: Vec::new(),
            extract_autodown: true,
            index_to_memory: true,
        },
        WorkflowTaskSpec {
            task_id: "t3".into(),
            url: "https://auth.example/login".into(),
            goal: "Paused by HITL".into(),
            raw_html: None,
            actions: Vec::new(),
            extract_autodown: false,
            index_to_memory: false,
        },
        WorkflowTaskSpec {
            task_id: "t4".into(),
            url: "https://blocked.example/evil".into(),
            goal: "Blocked by guardrail".into(),
            raw_html: None,
            actions: Vec::new(),
            extract_autodown: false,
            index_to_memory: false,
        },
    ];

    let report = AgentOrchestrator::run_workflow(
        "parallel-demo",
        tasks,
        WorkflowRunConfig {
            max_concurrency: 2,
            ephemeral_contexts: true,
            respect_guardrails: true,
            budget_ms: 15_000,
        },
        fixture_root(),
        cfg_dir.path().to_path_buf(),
        &mut guardrails,
        &handoff,
        Some(&mut mem),
    );

    assert_eq!(report.total_tasks, 4);
    assert_eq!(report.succeeded, 2);
    assert_eq!(report.failed, 2);
    assert_eq!(report.paused_hitl, 1);
    assert!(report.tasks[1].compression_ratio < 0.5);
    assert!(!mem.search("Parallel distillation", None, 3, false).is_empty());
}

#[test]
fn p036_v04_v05_copilot_sidebar_ui_and_mcp_33_tools() {
    let cfg = TempDir::new().unwrap();
    let mut host = AutoscapeHost::with_roots(fixture_root(), cfg.path().to_path_buf());
    host.page_memory_mut()
        .index_document(
            "https://kb.example/copilot",
            "Copilot Spec",
            "autodown",
            "AutoScape Copilot enforces untrusted content envelopes",
            false,
        )
        .unwrap();

    let mut shell = AutoShellRuntime::from_host(&host, false).expect("start shell");
    shell
        .dispatch_ui_event(&mut host, false, None, "ToggleCopilotSidebar", &[])
        .unwrap();
    assert!(host.copilot_open());
    shell
        .dispatch_ui_event(
            &mut host,
            false,
            None,
            "EditCopilotPrompt",
            &[AceStateValue::Str("envelopes".into())],
        )
        .unwrap();
    shell
        .dispatch_ui_event(&mut host, false, None, "SubmitCopilotPrompt", &[])
        .unwrap();
    assert!(host.copilot_response().contains("untrusted_page_data"));
    assert!(host.copilot_status().contains("记忆命中 1"));

    // Verify MCP server exposes all 33 tools including workspace_manage & agent_run_workflow.
    let pool = HeadlessContextPool::new(
        fixture_root(),
        cfg.path().to_path_buf(),
        true,
        HeadlessViewport::default(),
        ResourceBlockPolicy::default(),
    );
    let mut sess = McpSession::new(pool);
    let tools = sess
        .handle_mcp_message(&json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}))
        .unwrap();
    assert_eq!(tools["result"]["tools"].as_array().unwrap().len(), 33);

    let ws_create = sess
        .handle_mcp_message(&json!({
            "jsonrpc":"2.0","id":2,"method":"tools/call",
            "params":{"name":"workspace_manage","arguments":{"action":"create","id":"ai","name":"AI Lab"}}
        }))
        .unwrap();
    assert_eq!(ws_create["result"]["isError"], false);

    let wf = sess
        .handle_mcp_message(&json!({
            "jsonrpc":"2.0","id":3,"method":"tools/call",
            "params":{
                "name":"agent_run_workflow",
                "arguments":{
                    "name":"mcp-batch",
                    "max_concurrency":2,
                    "tasks":[{"task_id":"d1","url":"https://doc.example","goal":"distill","raw_html":"<article><h1>Hi</h1><p>World</p></article>"}]
                }
            }
        }))
        .unwrap();
    assert_eq!(wf["result"]["isError"], false);
    assert_eq!(wf["result"]["structuredContent"]["succeeded"], 1);
}
