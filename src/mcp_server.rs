//! Built-in MCP Server for AutoScape (PLAN-028, Tier 2B).
//!
//! Exposes unified multi-kernel browser automation (`app://`, `add://`, `http(s)://` WebView2,
//! APE tool tabs) to external AI Agents over:
//! - Stdio JSON-RPC 2.0 (`--mcp-stdio`)
//! - Loopback-only HTTP + SSE (`--mcp-port <port>`, `GET /health`, `GET /sse`, `POST /mcp`)
//!
//! Zero external crate dependencies.

use crate::action_recorder::{resolve_flow_actions, ActionRecorder};
use crate::adp::{execute_adp_request, AdpRequest};
use crate::ai_guardrails::{
    is_mutating_tool, redact_storage_state, wrap_untrusted_content, GuardrailDecision,
    GuardrailEngine, StorageStateSnapshot,
};
use crate::ai_snapshot::{
    capture_host_snapshot, check_actionability, diff_snapshots, extract_som_marks_from_snapshot,
    wait_for_condition, DialogPolicy, DialogRecord, RefTarget, SemanticSnapshot, TraceRecorder,
    WaitCondition,
};
use crate::browser_shell::ShellAppKind;
use crate::copilot_plugin::{build_copilot_bundle, copilot_plugin_manifest, CopilotCommand};
use crate::headless::{ContextCreateOptions, HeadlessContextPool};
use crate::hitl_handoff::{HandoffReason, HitlHandoffManager};
use crate::page_tools::extract_reader_autodown;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub const MCP_PROTOCOL_VERSION: &str = "2024-11-05";

pub struct McpSession {
    pub pool: HeadlessContextPool,
    last_snapshots: BTreeMap<String, SemanticSnapshot>,
    next_snapshot_id: u64,
    pub dialog_policy: DialogPolicy,
    pub dialog_log: Vec<DialogRecord>,
    pub trace: TraceRecorder,
    pub guardrails: GuardrailEngine,
    pub handoff: HitlHandoffManager,
    pub recorder: ActionRecorder,
}

impl McpSession {
    pub fn new(pool: HeadlessContextPool) -> Self {
        Self {
            pool,
            last_snapshots: BTreeMap::new(),
            next_snapshot_id: 1,
            dialog_policy: DialogPolicy::default(),
            dialog_log: Vec::new(),
            trace: TraceRecorder::new(),
            guardrails: GuardrailEngine::default(),
            handoff: HitlHandoffManager::new(),
            recorder: ActionRecorder::new(),
        }
    }

    pub fn tools_list() -> Value {
        json!({
            "tools": [
                tool_def("tabs_list", "List open tabs in the active context.", json!({"type":"object","properties":{"context_id":{"type":"string"}}})),
                tool_def("tab_open", "Open a new tab and optionally navigate to a URL (app://, add://, http(s)://).", json!({"type":"object","properties":{"context_id":{"type":"string"},"url":{"type":"string"}}})),
                tool_def("tab_select", "Select an open tab by tab_id or index.", json!({"type":"object","properties":{"context_id":{"type":"string"},"tab_id":{"type":"integer"},"index":{"type":"integer"}}})),
                tool_def("tab_close", "Close an open tab by tab_id or index.", json!({"type":"object","properties":{"context_id":{"type":"string"},"tab_id":{"type":"integer"},"index":{"type":"integer"}}})),
                tool_def("navigate", "Navigate active tab to a URL.", json!({"type":"object","required":["url"],"properties":{"context_id":{"type":"string"},"url":{"type":"string"}}})),
                tool_def("back", "Navigate back in history.", json!({"type":"object","properties":{"context_id":{"type":"string"}}})),
                tool_def("forward", "Navigate forward in history.", json!({"type":"object","properties":{"context_id":{"type":"string"}}})),
                tool_def("reload", "Reload active tab.", json!({"type":"object","properties":{"context_id":{"type":"string"}}})),
                tool_def("snapshot", "Capture a compact LLM semantic snapshot with @eN Ref IDs (supports incremental diff).", json!({"type":"object","properties":{"context_id":{"type":"string"},"diff":{"type":"boolean"}}})),
                tool_def("click", "Click an interactive element by its @eN ref_id (runs actionability check first).", json!({"type":"object","required":["ref_id"],"properties":{"context_id":{"type":"string"},"ref_id":{"type":"string"}}})),
                tool_def("type_text", "Type text into a native package input or web element.", json!({"type":"object","required":["text"],"properties":{"context_id":{"type":"string"},"message":{"type":"string"},"occurrence":{"type":"integer"},"text":{"type":"string"}}})),
                tool_def("wait_for", "Event-driven wait for text, ref_id, url_contains, or network_idle.", json!({"type":"object","properties":{"context_id":{"type":"string"},"text":{"type":"string"},"ref_id":{"type":"string"},"url_contains":{"type":"string"},"network_idle":{"type":"boolean"},"timeout_ms":{"type":"integer"}}})),
                tool_def("extract_autodown", "Distill current page or supplied HTML into clean AutoDown Markdown.", json!({"type":"object","properties":{"context_id":{"type":"string"},"html":{"type":"string"},"url":{"type":"string"}}})),
                tool_def("screenshot_som", "Generate Set-of-Marks (@eN bounding boxes) and queue WebView2 screenshot when applicable.", json!({"type":"object","properties":{"context_id":{"type":"string"},"overlay":{"type":"boolean"}}})),
                tool_def("set_dialog_policy", "Configure JS dialog handling (auto_dismiss, auto_accept, accept_with_text, queue).", json!({"type":"object","required":["mode"],"properties":{"mode":{"type":"string"},"text":{"type":"string"}}})),
                tool_def("downloads_list", "List current download tasks.", json!({"type":"object","properties":{"context_id":{"type":"string"}}})),
                tool_def("trace_export", "Export recorded tool trace steps as JSON (optionally write to path).", json!({"type":"object","properties":{"path":{"type":"string"}}})),
                tool_def("context_manage", "Create, list, or close isolated ephemeral browser contexts.", json!({"type":"object","required":["action"],"properties":{"action":{"type":"string","enum":["create","list","close"]},"context_id":{"type":"string"},"name":{"type":"string"},"ephemeral":{"type":"boolean"}}})),
                tool_def("guardrail_configure", "Configure AI security guardrails (allow/deny domains, read_only, high_risk_approval_required).", json!({"type":"object","properties":{"allow_domains":{"type":"array","items":{"type":"string"}},"deny_domains":{"type":"array","items":{"type":"string"}},"read_only":{"type":"boolean"},"high_risk_approval_required":{"type":"boolean"},"allow_internal_schemes":{"type":"boolean"}}})),
                tool_def("guardrail_approve", "Approve or deny a pending high-risk action approval_id.", json!({"type":"object","required":["approval_id","approve"],"properties":{"approval_id":{"type":"string"},"approve":{"type":"boolean"}}})),
                tool_def("storage_state_export", "Export redacted cookies/storage state snapshot (sensitive tokens masked).", json!({"type":"object","properties":{"raw_state":{"type":"object"}}})),
                tool_def("handoff_request", "Pause automation and request HITL live handoff in a visible tab (login/2FA/CAPTCHA/payment).", json!({"type":"object","required":["reason"],"properties":{"context_id":{"type":"string"},"reason":{"type":"string"},"instructions":{"type":"string"}}})),
                tool_def("handoff_resolve", "Resolve an active HITL handoff so the agent can resume.", json!({"type":"object","required":["handoff_id","action"],"properties":{"handoff_id":{"type":"string"},"action":{"type":"string","enum":["open_visible","complete","cancel"]},"note":{"type":"string"}}})),
                tool_def("recorder_control", "Start, stop, parameterize, replay, or export recorded action flows as APE manifests, TypeScript, or Auto scripts (optionally saving as a DevTools snippet/userscript).", json!({"type":"object","required":["action"],"properties":{"action":{"type":"string","enum":["start","stop","status","parameterize","export_ape","export_ts","export_auto","replay"]},"name":{"type":"string"},"seq":{"type":"integer"},"param_key":{"type":"string"},"param_name":{"type":"string"},"default_value":{"type":"string"},"bindings":{"type":"object"},"save_snippet":{"type":"boolean"},"match_pattern":{"type":"string"}}})),
                tool_def("copilot_action", "Invoke the built-in AI Copilot sidebar plugin manifest or prompt-injection-hardened bundle.", json!({"type":"object","required":["action"],"properties":{"action":{"type":"string","enum":["manifest","summarize_page","ask_page"]},"question":{"type":"string"},"page_text":{"type":"string"},"url":{"type":"string"}}})),
                tool_def("privacy_shield_status", "Inspect or toggle the live Privacy Shield (ad/tracker blocking, stripped params, HTTPS-Only mode).", json!({"type":"object","properties":{"context_id":{"type":"string"},"toggle":{"type":"boolean"}}})),
                tool_def("vault_status", "Return strictly redacted zero-knowledge vault status (never exposes plaintext passwords or TOTP secrets).", json!({"type":"object","properties":{"context_id":{"type":"string"},"origin":{"type":"string"}}})),
                tool_def("memory_index_page", "Index a page into local multilingual semantic memory (auto-skips InPrivate & sensitive URLs).", json!({"type":"object","required":["url","title","content"],"properties":{"context_id":{"type":"string"},"url":{"type":"string"},"title":{"type":"string"},"content":{"type":"string"},"kernel":{"type":"string"},"in_private":{"type":"boolean"}}})),
                tool_def("memory_search", "Search local page memory with BM25 ranking (English + CJK) and untrusted content envelopes.", json!({"type":"object","required":["query"],"properties":{"context_id":{"type":"string"},"query":{"type":"string"},"domain":{"type":"string"},"limit":{"type":"integer"}}})),
                tool_def("memory_forget", "Forget indexed memory by URL, domain, or clear_all.", json!({"type":"object","properties":{"context_id":{"type":"string"},"url":{"type":"string"},"domain":{"type":"string"},"clear_all":{"type":"boolean"}}})),
                tool_def("tabs_synthesize", "Synthesize cross-tab RAG context across supplied or open tabs.", json!({"type":"object","required":["query"],"properties":{"context_id":{"type":"string"},"query":{"type":"string"},"tabs":{"type":"array","items":{"type":"object"}}}})),
                tool_def("workspace_manage", "Create, list, or switch browser workspaces.", json!({"type":"object","required":["action"],"properties":{"context_id":{"type":"string"},"action":{"type":"string","enum":["list","create","switch"]},"id":{"type":"string"},"name":{"type":"string"}}})),
                tool_def("agent_run_workflow", "Run bounded-concurrency multi-agent browser tasks with guardrails, HITL pause, AutoDown compression, and optional memory indexing.", json!({"type":"object","required":["tasks"],"properties":{"context_id":{"type":"string"},"name":{"type":"string"},"max_concurrency":{"type":"integer"},"tasks":{"type":"array","items":{"type":"object"}}}})),
                tool_def("migration_import", "Detect Chrome/Edge/Firefox profiles, import Chromium Bookmarks JSON, or encrypt CSV passwords directly into the zero-knowledge vault.", json!({"type":"object","required":["action"],"properties":{"context_id":{"type":"string"},"action":{"type":"string","enum":["detect","bookmarks_json","passwords_csv"]},"raw":{"type":"string"},"path":{"type":"string"},"master_password":{"type":"string"}}})),
                tool_def("page_translate_bilingual", "Translate AutoDown/Markdown prose into bilingual form while preserving fenced code blocks.", json!({"type":"object","required":["markdown"],"properties":{"context_id":{"type":"string"},"markdown":{"type":"string"},"target":{"type":"string"}}})),
                tool_def("task_manager_list", "List browser shell, multi-kernel tabs, APE extensions, and AI headless contexts with estimated memory.", json!({"type":"object","properties":{"context_id":{"type":"string"}}})),
                tool_def("page_capture_full", "Capture a full-page annotated SVG (native kernels) or queue CDP full-page PNG screenshot (WebView2).", json!({"type":"object","properties":{"context_id":{"type":"string"},"path":{"type":"string"},"annotations":{"type":"array","items":{"type":"object"}}}})),
                tool_def("browser_split_view", "Control dual-pane split view (open, close, swap, set_ratio, status).", json!({"type":"object","required":["action"],"properties":{"context_id":{"type":"string"},"action":{"type":"string","enum":["open","close","swap","set_ratio","status"]},"primary_tab_id":{"type":"integer"},"secondary_tab_id":{"type":"integer"},"ratio":{"type":"number"}}})),
                tool_def("clip_save_page", "Save active page (or supplied HTML) as a purified rich AutoDown clip with optional offline media caching and AutoNotes sync.", json!({"type":"object","properties":{"context_id":{"type":"string"},"tags":{"type":"array","items":{"type":"string"}},"mode":{"type":"string","enum":["article","full_page","selection","bookmark"]},"html":{"type":"string"},"url":{"type":"string"},"note":{"type":"string"},"download_media":{"type":"boolean"},"auto_sync_notes":{"type":"boolean"}}})),
                tool_def("clip_add_highlight", "Attach a persistent highlight quote and annotation note to a saved clip.", json!({"type":"object","required":["clip_id","quote"],"properties":{"context_id":{"type":"string"},"clip_id":{"type":"string"},"quote":{"type":"string"},"note":{"type":"string"},"color":{"type":"string"}}})),
                tool_def("clip_list", "List offline clips and their highlights/sync receipts.", json!({"type":"object","properties":{"context_id":{"type":"string"},"domain":{"type":"string"}}})),
                tool_def("clip_sync_notes", "Sync a saved clip to the local AutoNotes FeaturePack (notes.fpack/1) service (with optional offline handoff fallback).", json!({"type":"object","required":["clip_id"],"properties":{"context_id":{"type":"string"},"clip_id":{"type":"string"},"cred":{"type":"string"},"notes_url":{"type":"string"},"offline_fallback":{"type":"boolean"}}})),
                tool_def("memory_hybrid_search", "Hybrid BM25 + dense semantic vector RRF search across pages, clips, highlights, and AutoLens captures.", json!({"type":"object","required":["query"],"properties":{"context_id":{"type":"string"},"query":{"type":"string"},"domain":{"type":"string"},"limit":{"type":"integer"},"mode":{"type":"string","enum":["hybrid","bm25_only","vector_only"]}}})),
                tool_def("memory_related_docs", "Find semantically related indexed pages/clips/lens captures via cosine similarity.", json!({"type":"object","required":["doc_id"],"properties":{"context_id":{"type":"string"},"doc_id":{"type":"integer"},"limit":{"type":"integer"}}})),
                tool_def("lens_extract_context", "Extract structured headings, links, fenced code blocks, keywords, and capability report from the active page.", json!({"type":"object","properties":{"context_id":{"type":"string"}}})),
                tool_def("lens_capture_region", "Capture an AutoLens region SVG snapshot, index into hybrid memory, and optionally sync to notes.fpack/1 as producer=lens.", json!({"type":"object","required":["region"],"properties":{"context_id":{"type":"string"},"region":{"type":"object"},"note":{"type":"string"},"sync_cred":{"type":"string"},"notes_url":{"type":"string"}}})),
                tool_def("history_query", "Query browsing history (optionally grouped by date bucket) or clear entries within a time range (hour/day/week/all).", json!({"type":"object","properties":{"context_id":{"type":"string"},"filter":{"type":"string"},"limit":{"type":"integer"},"grouped":{"type":"boolean"},"clear_range":{"type":"string","enum":["hour","day","week","all"]}}})),
                tool_def("top_sites_manage", "List frecency-ranked homepage Top Sites or pin/unpin/dismiss/restore shortcuts.", json!({"type":"object","required":["action"],"properties":{"context_id":{"type":"string"},"action":{"type":"string","enum":["list","pin","unpin","dismiss","restore_hidden"]},"title":{"type":"string"},"address":{"type":"string"},"limit":{"type":"integer"}}})),
                tool_def("settings_manage", "Read, update, or reset browser settings (API keys are ALWAYS redacted).", json!({"type":"object","required":["action"],"properties":{"context_id":{"type":"string"},"action":{"type":"string","enum":["get","update","reset"]},"patch":{"type":"object"}}})),
                tool_def("window_manage", "Manage window fullscreen, InPrivate status, tab reorder/duplicate, and new-window launch args.", json!({"type":"object","required":["action"],"properties":{"context_id":{"type":"string"},"action":{"type":"string","enum":["status","toggle_fullscreen","move_tab","duplicate_tab","new_window_args"]},"from":{"type":"integer"},"to":{"type":"integer"},"in_private":{"type":"boolean"},"url":{"type":"string"}}})),
                tool_def("page_live_action", "Invoke live web-page loops: selection translate/clip+highlight/AutoLens capture, login prompt status/fill/dismiss, and redacted embedding provider status.", json!({"type":"object","required":["action"],"properties":{"context_id":{"type":"string"},"action":{"type":"string","enum":["selection_translate","selection_clip_highlight","selection_lens_capture","login_prompt_status","login_prompt_fill","login_prompt_dismiss","embedding_status"]},"selection_text":{"type":"string"},"page_url":{"type":"string"},"page_title":{"type":"string"}}})),
                tool_def("proxy_manage", "Inspect, toggle, or configure built-in proxy policies including https->socks5 protocol mapping.", json!({"type":"object","required":["action"],"properties":{"context_id":{"type":"string"},"action":{"type":"string","enum":["status","toggle","set_enabled","set_direct","set_system","set_https_socks5","set_fixed"]},"enabled":{"type":"boolean"},"host_port":{"type":"string"},"scheme":{"type":"string","enum":["http","socks5"]}}})),
                tool_def("zero_omega_manage", "Manage the ZeroOmega APE proxy plugin: profiles, switch rules, AutoProxy rule lists, URL match testing, and .bak import/export.", json!({"type":"object","required":["action"],"properties":{"context_id":{"type":"string"},"action":{"type":"string","enum":["status","install_plugin","revoke_plugin","activate_profile","upsert_fixed_profile","upsert_switch_rule","remove_switch_rule","set_switch_default","upsert_rule_list","quick_add_host","test_url","import_bak","export_bak"]},"profile":{"type":"string"},"host":{"type":"string"},"port":{"type":"integer"},"scheme":{"type":"string"},"https_only":{"type":"boolean"},"condition_type":{"type":"string"},"pattern":{"type":"string"},"target_profile":{"type":"string"},"rule_index":{"type":"integer"},"rule_list":{"type":"string"},"url":{"type":"string"},"bak_json":{"type":"string"}}})),
            ]
        })
    }

    pub fn handle_mcp_message(&mut self, msg: &Value) -> Option<Value> {
        let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
        let id = msg.get("id").cloned();

        // Notifications have no `id` and expect no reply.
        if method.starts_with("notifications/") || id.is_none() {
            return None;
        }
        let id = id.unwrap();

        match method {
            "initialize" => Some(jsonrpc_ok(
                id,
                json!({
                    "protocolVersion": MCP_PROTOCOL_VERSION,
                    "capabilities": { "tools": {} },
                    "serverInfo": {
                        "name": "autoscape",
                        "version": env!("CARGO_PKG_VERSION"),
                    },
                }),
            )),
            "ping" => Some(jsonrpc_ok(id, json!({}))),
            "tools/list" => Some(jsonrpc_ok(id, Self::tools_list())),
            "tools/call" => {
                let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));
                let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
                let (ok, payload, err_msg) = self.call_tool(name, &args);
                if ok {
                    let text = serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".into());
                    Some(jsonrpc_ok(
                        id,
                        json!({
                            "content": [{ "type": "text", "text": text }],
                            "structuredContent": payload,
                            "isError": false,
                        }),
                    ))
                } else {
                    Some(jsonrpc_ok(
                        id,
                        json!({
                            "content": [{ "type": "text", "text": err_msg }],
                            "isError": true,
                        }),
                    ))
                }
            }
            other => Some(jsonrpc_err(id, -32601, format!("unknown MCP method: {other}"))),
        }
    }

    fn current_url(&mut self, context_id: &str) -> String {
        self.pool
            .with_context_mut(context_id, |ctx| {
                ctx.host.active_tab().committed_address().unwrap_or("").to_string()
            })
            .unwrap_or_default()
    }

    fn call_tool(&mut self, name: &str, args: &Value) -> (bool, Value, String) {
        let context_id = args
            .get("context_id")
            .and_then(|v| v.as_str())
            .unwrap_or("default")
            .to_string();
        let before_url = self.current_url(&context_id);
        let started = Instant::now();
        let mut diff_text: Option<String> = None;

        // HITL pause gate: block mutating/navigation tools while human handoff is active.
        if self.handoff.is_context_paused(&context_id)
            && (is_mutating_tool(name) || matches!(name, "navigate" | "tab_open"))
        {
            let err = format!(
                "context `{context_id}` is paused for HITL live handoff; resolve handoff before calling `{name}`"
            );
            self.trace.record(
                &context_id,
                name,
                args.clone(),
                false,
                0,
                before_url.clone(),
                before_url,
                None,
                Some(err.clone()),
            );
            return (false, Value::Null, err);
        }

        // Guardrail check (allowlist/denylist, read_only, high-risk approval gate).
        let approval_id = args.get("approval_id").and_then(|v| v.as_str());
        match self.guardrails.check_tool_call(name, &before_url, args, approval_id) {
            GuardrailDecision::Allow => {}
            GuardrailDecision::Deny { reason } => {
                self.trace.record(
                    &context_id,
                    name,
                    args.clone(),
                    false,
                    0,
                    before_url.clone(),
                    before_url,
                    None,
                    Some(reason.clone()),
                );
                return (false, Value::Null, reason);
            }
            GuardrailDecision::RequireApproval {
                approval_id,
                risk_category,
                reason,
            } => {
                let msg = format!(
                    "guardrail approval required ({}): {reason} [approval_id={approval_id}]",
                    risk_category.as_str()
                );
                self.trace.record(
                    &context_id,
                    name,
                    args.clone(),
                    false,
                    0,
                    before_url.clone(),
                    before_url,
                    None,
                    Some(msg.clone()),
                );
                return (false, Value::Null, msg);
            }
        }

        let res: Result<Value, String> = match name {
            "tabs_list" => self.route_adp(&context_id, "tabs.list", args),
            "tab_open" => self.route_adp(&context_id, "tabs.open", args),
            "tab_select" => self.route_adp(&context_id, "tabs.select", args),
            "tab_close" => self.route_adp(&context_id, "tabs.close", args),
            "navigate" => self.route_adp(&context_id, "page.navigate", args),
            "back" => self.route_adp(&context_id, "page.back", args),
            "forward" => self.route_adp(&context_id, "page.forward", args),
            "reload" => self.route_adp(&context_id, "page.reload", args),
            "snapshot" => {
                let want_diff = args.get("diff").and_then(|v| v.as_bool()).unwrap_or(false);
                let sid = self.next_snapshot_id;
                self.next_snapshot_id += 1;
                self.pool
                    .with_context_mut(&context_id, |ctx| {
                        ctx.host.poll_ape_updates();
                        let _ = ctx.host.step();
                        capture_host_snapshot(&ctx.host, sid)
                    })
                    .map(|snap| {
                        let diff = if want_diff {
                            self.last_snapshots
                                .get(&context_id)
                                .map(|prev| diff_snapshots(prev, &snap))
                        } else {
                            None
                        };
                        if let Some(d) = &diff {
                            diff_text = Some(d.compact_diff.clone());
                        }
                        self.last_snapshots.insert(context_id.clone(), snap.clone());
                        json!({
                            "snapshot": snap,
                            "diff": diff,
                        })
                    })
            }
            "click" => {
                let ref_id = args.get("ref_id").and_then(|v| v.as_str()).unwrap_or("").trim();
                if ref_id.is_empty() {
                    Err("click requires arguments.ref_id".into())
                } else {
                    if !self.last_snapshots.contains_key(&context_id) {
                        let sid = self.next_snapshot_id;
                        self.next_snapshot_id += 1;
                        if let Ok(s) = self
                            .pool
                            .with_context_mut(&context_id, |ctx| capture_host_snapshot(&ctx.host, sid))
                        {
                            self.last_snapshots.insert(context_id.clone(), s);
                        }
                    }
                    let node_opt = self
                        .last_snapshots
                        .get(&context_id)
                        .and_then(|s| s.find_ref(ref_id))
                        .cloned();
                    match node_opt {
                        None => Err(format!("ref_id `{ref_id}` not found in latest snapshot")),
                        Some(node) => {
                            let check = check_actionability(&node);
                            if !check.actionable {
                                Err(format!("element not actionable: {}", check.reasons.join("; ")))
                            } else {
                                let target = node.target.clone();
                                let action_res = self.pool.with_context_mut(&context_id, |ctx| {
                                    match target {
                                        RefTarget::AppButton { click_index } => {
                                            ctx.host.click(click_index)?;
                                            let _ = ctx.host.step();
                                            Ok(json!({ "clicked": ref_id, "click_index": click_index }))
                                        }
                                        RefTarget::CatalogApp { canonical } => {
                                            ctx.host.navigate(&canonical)?;
                                            let _ = ctx.host.step();
                                            Ok(json!({ "clicked": ref_id, "navigated": canonical }))
                                        }
                                        RefTarget::ApeAction { ape_tab_id, action } => {
                                            ctx.host.dispatch_ape_tab_event(
                                                &ape_tab_id,
                                                &action,
                                                Value::Null,
                                            )?;
                                            ctx.host.poll_ape_updates();
                                            Ok(json!({ "clicked": ref_id, "ape_action": action }))
                                        }
                                        RefTarget::WebSelector { selector } => {
                                            let req_id = ctx.host.cdp_send_async(
                                                None,
                                                "Runtime.evaluate",
                                                json!({
                                                    "expression": format!(
                                                        "(() => {{ const el = document.querySelector({}); if (el) {{ el.click(); return true; }} return false; }})()",
                                                        serde_json::to_string(&selector).unwrap_or_else(|_| "\"\"".into())
                                                    )
                                                }),
                                            )?;
                                            Ok(json!({ "clicked": ref_id, "cdp_request_id": req_id }))
                                        }
                                        RefTarget::DocBlock { .. } | RefTarget::TextOnly => {
                                            Err(format!("ref_id `{ref_id}` is not clickable"))
                                        }
                                    }
                                });
                                match action_res {
                                    Ok(Ok(val)) => {
                                        let sid = self.next_snapshot_id;
                                        self.next_snapshot_id += 1;
                                        if let Ok(after) = self.pool.with_context_mut(&context_id, |ctx| {
                                            capture_host_snapshot(&ctx.host, sid)
                                        }) {
                                            if let Some(prev) = self.last_snapshots.get(&context_id) {
                                                diff_text = Some(diff_snapshots(prev, &after).compact_diff);
                                            }
                                            self.last_snapshots.insert(context_id.clone(), after);
                                        }
                                        Ok(val)
                                    }
                                    Ok(Err(e)) | Err(e) => Err(e),
                                }
                            }
                        }
                    }
                }
            }
            "type_text" => {
                let text = args.get("text").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let message = args.get("message").and_then(|v| v.as_str()).unwrap_or("SetInput").to_string();
                let occurrence = args.get("occurrence").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                self.pool
                    .with_context_mut(&context_id, |ctx| {
                        ctx.host.package_input(&message, occurrence, Some(text.clone()))
                    })
                    .and_then(|r| r.map(|_| json!({ "typed": text, "message": message })))
            }
            "wait_for" => {
                let timeout_ms = args.get("timeout_ms").and_then(|v| v.as_u64()).unwrap_or(2_000);
                let cond = if let Some(r) = args.get("ref_id").and_then(|v| v.as_str()) {
                    WaitCondition::RefExists(r.to_string())
                } else if let Some(t) = args.get("text").and_then(|v| v.as_str()) {
                    WaitCondition::TextContains(t.to_string())
                } else if let Some(u) = args.get("url_contains").and_then(|v| v.as_str()) {
                    WaitCondition::UrlContains(u.to_string())
                } else if args.get("network_idle").and_then(|v| v.as_bool()).unwrap_or(false) {
                    WaitCondition::NetworkIdle
                } else {
                    WaitCondition::NetworkIdle
                };
                let sid_ref = &mut self.next_snapshot_id;
                self.pool
                    .with_context_mut(&context_id, |ctx| wait_for_condition(&mut ctx.host, &cond, timeout_ms, sid_ref))
                    .map(|outcome| {
                        self.last_snapshots.insert(context_id.clone(), outcome.snapshot.clone());
                        serde_json::to_value(outcome).unwrap_or(json!({}))
                    })
            }
            "extract_autodown" => {
                if let Some(raw_html) = args.get("html").and_then(|v| v.as_str()) {
                    let src = args.get("url").and_then(|v| v.as_str()).unwrap_or("about:blank");
                    let art = extract_reader_autodown(src, raw_html);
                    let env = wrap_untrusted_content(src, &art.autodown_body);
                    Ok(json!({
                        "title": art.title,
                        "source_url": art.source_url,
                        "word_count": art.word_count,
                        "autodown": art.autodown_body,
                        "untrusted_envelope": env,
                    }))
                } else {
                    self.pool
                        .with_context_mut(&context_id, |ctx| {
                            let tab = ctx.host.active_tab();
                            if let Some(web) = tab.committed.as_ref().and_then(|p| p.web.as_ref()) {
                                let env = wrap_untrusted_content(&web.address, &web.body);
                                Ok(json!({
                                    "title": web.title,
                                    "source_url": web.address,
                                    "autodown": web.body,
                                    "untrusted_envelope": env,
                                }))
                            } else if matches!(
                                tab.committed.as_ref().map(|p| &p.target.kind),
                                Some(ShellAppKind::WebView)
                            ) {
                                ctx.host.enter_reader_mode()?;
                                Ok(json!({ "status": "reader_extraction_queued" }))
                            } else {
                                let snap = capture_host_snapshot(&ctx.host, 0);
                                let env = wrap_untrusted_content(&snap.url, &snap.compact_text);
                                Ok(json!({
                                    "title": snap.title,
                                    "source_url": snap.url,
                                    "autodown": snap.compact_text,
                                    "untrusted_envelope": env,
                                }))
                            }
                        })
                        .and_then(|r| r)
                }
            }
            "screenshot_som" => {
                let overlay = args.get("overlay").and_then(|v| v.as_bool()).unwrap_or(true);
                let sid = self.next_snapshot_id;
                self.next_snapshot_id += 1;
                self.pool.with_context_mut(&context_id, |ctx| {
                    let snap = capture_host_snapshot(&ctx.host, sid);
                    let marks = extract_som_marks_from_snapshot(&snap);
                    let is_wv = matches!(
                        ctx.host.active_tab().committed.as_ref().map(|p| &p.target.kind),
                        Some(ShellAppKind::WebView)
                    );
                    let cdp_req_id = if is_wv {
                        ctx.host
                            .cdp_send_async(None, "Page.captureScreenshot", json!({ "format": "png" }))
                            .ok()
                    } else {
                        None
                    };
                    json!({
                        "kernel": snap.kernel,
                        "overlay": overlay,
                        "marks": marks,
                        "cdp_screenshot_request_id": cdp_req_id,
                    })
                })
            }
            "set_dialog_policy" => {
                let mode = args.get("mode").and_then(|v| v.as_str()).unwrap_or("auto_dismiss");
                let policy = match mode {
                    "auto_accept" => DialogPolicy::AutoAccept,
                    "auto_dismiss" => DialogPolicy::AutoDismiss,
                    "accept_with_text" => DialogPolicy::AcceptWithText(
                        args.get("text").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    ),
                    "queue" => DialogPolicy::Queue,
                    other => return (false, Value::Null, format!("unknown dialog policy `{other}`")),
                };
                self.dialog_policy = policy.clone();
                Ok(json!({ "policy": policy }))
            }
            "downloads_list" => self.pool.with_context_mut(&context_id, |ctx| {
                let panel = ctx.host.downloads_panel();
                let tasks: Vec<Value> = panel
                    .tasks
                    .iter()
                    .map(|t| json!({ "name": t.file_name(), "state": t.label() }))
                    .collect();
                json!({ "tasks": tasks, "available": panel.available })
            }),
            "trace_export" => {
                if let Some(path_s) = args.get("path").and_then(|v| v.as_str()) {
                    match self.trace.export_to_file(Path::new(path_s)) {
                        Ok(bytes) => Ok(json!({
                            "path": path_s,
                            "bytes": bytes,
                            "steps_count": self.trace.steps().len(),
                        })),
                        Err(err) => Err(err.to_string()),
                    }
                } else {
                    Ok(self.trace.export_json())
                }
            }
            "context_manage" => {
                let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("list");
                match action {
                    "list" => Ok(json!({ "contexts": self.pool.list_contexts() })),
                    "create" => {
                        let opts = ContextCreateOptions {
                            name: args.get("name").and_then(|v| v.as_str()).map(str::to_string),
                            ephemeral: args.get("ephemeral").and_then(|v| v.as_bool()).unwrap_or(true),
                            viewport: None,
                            resource_block: None,
                        };
                        self.pool
                            .create_context(opts)
                            .map(|s| serde_json::to_value(s).unwrap_or(json!({})))
                    }
                    "close" => {
                        let cid = args.get("context_id").and_then(|v| v.as_str()).unwrap_or("");
                        self.last_snapshots.remove(cid);
                        self.pool
                            .close_context(cid)
                            .map(|()| json!({ "closed": cid }))
                    }
                    other => Err(format!("unknown context_manage action `{other}`")),
                }
            }
            "guardrail_configure" => {
                let mut pol = self.guardrails.policy.clone();
                if let Some(arr) = args.get("allow_domains").and_then(|v| v.as_array()) {
                    pol.allow_domains = arr.iter().filter_map(|v| v.as_str().map(str::to_string)).collect();
                }
                if let Some(arr) = args.get("deny_domains").and_then(|v| v.as_array()) {
                    pol.deny_domains = arr.iter().filter_map(|v| v.as_str().map(str::to_string)).collect();
                }
                if let Some(ro) = args.get("read_only").and_then(|v| v.as_bool()) {
                    pol.read_only = ro;
                }
                if let Some(hr) = args.get("high_risk_approval_required").and_then(|v| v.as_bool()) {
                    pol.high_risk_approval_required = hr;
                }
                if let Some(internal) = args.get("allow_internal_schemes").and_then(|v| v.as_bool()) {
                    pol.allow_internal_schemes = internal;
                }
                self.guardrails.update_policy(pol.clone());
                Ok(json!({ "policy": pol, "pending_approvals": self.guardrails.pending_approvals() }))
            }
            "guardrail_approve" => {
                let aid = args.get("approval_id").and_then(|v| v.as_str()).unwrap_or("");
                let approve = args.get("approve").and_then(|v| v.as_bool()).unwrap_or(false);
                self.guardrails
                    .resolve_approval(aid, approve)
                    .map(|req| serde_json::to_value(req).unwrap_or(json!({})))
            }
            "storage_state_export" => {
                let raw: StorageStateSnapshot = args
                    .get("raw_state")
                    .and_then(|v| serde_json::from_value(v.clone()).ok())
                    .unwrap_or_default();
                let redacted = redact_storage_state(&raw);
                Ok(serde_json::to_value(redacted).unwrap_or(json!({})))
            }
            "handoff_request" => {
                let reason = HandoffReason::parse(
                    args.get("reason").and_then(|v| v.as_str()).unwrap_or("user_attention"),
                );
                let instructions = args
                    .get("instructions")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Complete the required step in the visible tab and resolve handoff.");
                let tab_index = self
                    .pool
                    .with_context_mut(&context_id, |ctx| ctx.host.active_index())
                    .unwrap_or(0);
                let req = self.handoff.request_handoff(
                    &context_id,
                    tab_index,
                    &before_url,
                    reason,
                    instructions,
                );
                Ok(serde_json::to_value(req).unwrap_or(json!({})))
            }
            "handoff_resolve" => {
                let hid = args.get("handoff_id").and_then(|v| v.as_str()).unwrap_or("");
                let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("complete");
                let note = args.get("note").and_then(|v| v.as_str());
                let res = match action {
                    "open_visible" => self.handoff.mark_visible_tab_opened(hid),
                    "complete" => self.handoff.complete_handoff(hid, note),
                    "cancel" => self.handoff.cancel_handoff(hid, note),
                    other => Err(format!("unknown handoff_resolve action `{other}`")),
                };
                res.map(|r| serde_json::to_value(r).unwrap_or(json!({})))
            }
            "recorder_control" => {
                let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("status");
                match action {
                    "start" => {
                        let flow_name = args.get("name").and_then(|v| v.as_str()).unwrap_or("recorded-flow");
                        self.recorder.start(flow_name);
                        Ok(json!({ "recording": true, "name": flow_name }))
                    }
                    "stop" => self
                        .recorder
                        .stop()
                        .map(|f| serde_json::to_value(f).unwrap_or(json!({}))),
                    "status" => Ok(json!({
                        "recording": self.recorder.is_recording(),
                        "flow": self.recorder.current_flow(),
                    })),
                    "parameterize" => {
                        let seq = args.get("seq").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                        let key = args.get("param_key").and_then(|v| v.as_str()).unwrap_or("text");
                        let pname = args.get("param_name").and_then(|v| v.as_str()).unwrap_or("value");
                        let defv = args.get("default_value").and_then(|v| v.as_str()).unwrap_or("");
                        self.recorder
                            .parameterize_field(seq, key, pname, defv, "")
                            .map(|()| json!({ "parameterized": pname, "seq": seq }))
                    }
                    "export_ape" => self.recorder.export_ape_plugin_manifest(),
                    "export_ts" => {
                        let script = self.recorder.export_typescript();
                        let save = args
                            .get("save_snippet")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false);
                        let pat = args
                            .get("match_pattern")
                            .and_then(|v| v.as_str())
                            .unwrap_or("");
                        script.map(|code| {
                            let saved_id = if save {
                                let name = self
                                    .recorder
                                    .current_flow()
                                    .map(|f| f.name)
                                    .unwrap_or_else(|| "Recorded TS Flow".into());
                                self.pool
                                    .with_context_mut(&context_id, |ctx| {
                                        ctx.host
                                            .devtools_save_recorded_snippet(
                                                &name,
                                                crate::devtools_console::ConsoleLang::TypeScript,
                                                &code,
                                                pat,
                                            )
                                            .ok()
                                            .map(|s| s.id)
                                    })
                                    .ok()
                                    .flatten()
                            } else {
                                None
                            };
                            json!({
                                "lang": "ts",
                                "script": code,
                                "saved_snippet_id": saved_id,
                            })
                        })
                    }
                    "export_auto" => {
                        let script = self.recorder.export_auto_script();
                        let save = args
                            .get("save_snippet")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false);
                        script.map(|code| {
                            let saved_id = if save {
                                let name = self
                                    .recorder
                                    .current_flow()
                                    .map(|f| f.name)
                                    .unwrap_or_else(|| "Recorded Auto Flow".into());
                                self.pool
                                    .with_context_mut(&context_id, |ctx| {
                                        ctx.host
                                            .devtools_save_recorded_snippet(
                                                &name,
                                                crate::devtools_console::ConsoleLang::Auto,
                                                &code,
                                                "",
                                            )
                                            .ok()
                                            .map(|s| s.id)
                                    })
                                    .ok()
                                    .flatten()
                            } else {
                                None
                            };
                            json!({
                                "lang": "auto",
                                "script": code,
                                "saved_snippet_id": saved_id,
                            })
                        })
                    }
                    "replay" => {
                        let Some(flow) = self.recorder.current_flow() else {
                            return (false, Value::Null, "no recorded flow available".into());
                        };
                        let bindings: BTreeMap<String, String> = args
                            .get("bindings")
                            .and_then(|v| v.as_object())
                            .map(|m| {
                                m.iter()
                                    .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                                    .collect()
                            })
                            .unwrap_or_default();
                        resolve_flow_actions(&flow, &bindings)
                            .map(|steps| json!({ "flow": flow.name, "resolved_steps": steps }))
                    }
                    other => Err(format!("unknown recorder_control action `{other}`")),
                }
            }
            "copilot_action" => {
                let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("manifest");
                match action {
                    "manifest" => Ok(copilot_plugin_manifest()),
                    "summarize_page" => {
                        let url = args
                            .get("url")
                            .and_then(|v| v.as_str())
                            .unwrap_or(&before_url)
                            .to_string();
                        let text = args
                            .get("page_text")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        let bundle = build_copilot_bundle(&CopilotCommand::SummarizePage {
                            url,
                            page_text: text,
                        });
                        Ok(serde_json::to_value(bundle).unwrap_or(json!({})))
                    }
                    "ask_page" => {
                        let url = args
                            .get("url")
                            .and_then(|v| v.as_str())
                            .unwrap_or(&before_url)
                            .to_string();
                        let text = args
                            .get("page_text")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        let q = args
                            .get("question")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        let bundle = build_copilot_bundle(&CopilotCommand::AskPage {
                            url,
                            page_text: text,
                            question: q,
                        });
                        Ok(serde_json::to_value(bundle).unwrap_or(json!({})))
                    }
                    other => Err(format!("unknown copilot_action `{other}`")),
                }
            }
            "privacy_shield_status" => {
                let do_toggle = args.get("toggle").and_then(|v| v.as_bool()).unwrap_or(false);
                self.pool.with_context_mut(&context_id, |ctx| {
                    if do_toggle {
                        let _ = ctx.host.toggle_privacy_shield();
                    }
                    let s = ctx.host.privacy_shield();
                    json!({
                        "enabled": s.enabled,
                        "https_only": s.https_only,
                        "strip_trackers": s.strip_trackers,
                        "total_blocked": s.total_blocked,
                        "total_trackers_stripped": s.total_trackers_stripped,
                        "badge": s.badge_text(),
                    })
                })
            }
            "vault_status" => {
                let origin = args
                    .get("origin")
                    .and_then(|v| v.as_str())
                    .unwrap_or(&before_url)
                    .to_string();
                let exists = self
                    .pool
                    .with_context_mut(&context_id, |ctx| {
                        crate::credential_vault::CredentialVault::vault_path(ctx.host.store().root())
                            .exists()
                    })
                    .unwrap_or(false);
                Ok(json!({
                    "vault_initialized": exists,
                    "locked": true,
                    "origin": origin,
                    "secrets_exposed": false,
                }))
            }
            "memory_index_page" => {
                let url = args.get("url").and_then(|v| v.as_str()).unwrap_or("");
                let title = args.get("title").and_then(|v| v.as_str()).unwrap_or("");
                let content = args.get("content").and_then(|v| v.as_str()).unwrap_or("");
                let kernel = args.get("kernel").and_then(|v| v.as_str()).unwrap_or("web");
                let in_private = args.get("in_private").and_then(|v| v.as_bool()).unwrap_or(false);
                self.pool
                    .with_context_mut(&context_id, |ctx| {
                        ctx.host
                            .page_memory_mut()
                            .index_document(url, title, kernel, content, in_private)
                    })
                    .and_then(|r| r)
                    .map(|doc_id| json!({ "indexed": doc_id.is_some(), "doc_id": doc_id }))
            }
            "memory_search" => {
                let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
                let domain = args.get("domain").and_then(|v| v.as_str());
                let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(5) as usize;
                self.pool.with_context_mut(&context_id, |ctx| {
                    let hits = ctx.host.page_memory().search(query, domain, limit, true);
                    json!({ "query": query, "hits": hits })
                })
            }
            "memory_forget" => {
                let url = args.get("url").and_then(|v| v.as_str());
                let domain = args.get("domain").and_then(|v| v.as_str());
                let clear_all = args.get("clear_all").and_then(|v| v.as_bool()).unwrap_or(false);
                self.pool.with_context_mut(&context_id, |ctx| {
                    if clear_all {
                        ctx.host.page_memory_mut().clear_all();
                        json!({ "cleared_all": true })
                    } else if let Some(u) = url {
                        json!({ "removed": ctx.host.page_memory_mut().forget_url(u) })
                    } else if let Some(d) = domain {
                        json!({ "removed_count": ctx.host.page_memory_mut().forget_domain(d) })
                    } else {
                        json!({ "removed": false })
                    }
                })
            }
            "tabs_synthesize" => {
                let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
                let provided: Vec<(String, String, String)> = args
                    .get("tabs")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .map(|t| {
                                (
                                    t.get("url").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                                    t.get("title").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                                    t.get("content").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                                )
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let syn = crate::page_memory::synthesize_open_tabs(&provided, query);
                Ok(serde_json::to_value(syn).unwrap_or(json!({})))
            }
            "workspace_manage" => {
                let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("list");
                self.pool
                    .with_context_mut(&context_id, |ctx| match action {
                        "list" => Ok(json!({
                            "active": ctx.host.workspaces().active_id(),
                            "workspaces": ctx.host.workspaces().list(),
                        })),
                        "create" => {
                            let id = args.get("id").and_then(|v| v.as_str()).unwrap_or("");
                            let name = args.get("name").and_then(|v| v.as_str()).unwrap_or(id);
                            ctx.host
                                .create_workspace(id, name, "folder", "#0ea5e9")
                                .map(|w| serde_json::to_value(w).unwrap_or(json!({})))
                        }
                        "switch" => {
                            let id = args.get("id").and_then(|v| v.as_str()).unwrap_or("default");
                            ctx.host
                                .switch_workspace(id)
                                .map(|w| serde_json::to_value(w).unwrap_or(json!({})))
                        }
                        other => Err(format!("unknown workspace_manage action `{other}`")),
                    })
                    .and_then(|r| r)
            }
            "agent_run_workflow" => {
                let wf_name = args.get("name").and_then(|v| v.as_str()).unwrap_or("mcp-workflow");
                let max_c = args.get("max_concurrency").and_then(|v| v.as_u64()).unwrap_or(2) as usize;
                let raw_tasks = args.get("tasks").cloned().unwrap_or_else(|| json!([]));
                let tasks: Vec<crate::agent_orchestrator::WorkflowTaskSpec> =
                    match serde_json::from_value(raw_tasks) {
                        Ok(t) => t,
                        Err(e) => return (false, Value::Null, format!("invalid workflow tasks: {e}")),
                    };
                let fix_root = crate::browser_shell::resolve_fixture_root()
                    .unwrap_or_else(|| std::path::PathBuf::from("."));
                let cfg_root = std::env::temp_dir().join(format!("autoscape-wf-{}", std::process::id()));
                let cfg = crate::agent_orchestrator::WorkflowRunConfig {
                    max_concurrency: max_c,
                    ephemeral_contexts: true,
                    respect_guardrails: true,
                    budget_ms: 30_000,
                };
                let report = crate::agent_orchestrator::AgentOrchestrator::run_workflow(
                    wf_name,
                    tasks,
                    cfg,
                    fix_root,
                    cfg_root,
                    &mut self.guardrails,
                    &self.handoff,
                    None,
                );
                Ok(serde_json::to_value(report).unwrap_or(json!({})))
            }
            "migration_import" => {
                let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("detect");
                match action {
                    "detect" => {
                        let profiles = crate::browser_migration::detect_installed_browsers();
                        Ok(json!({ "profiles": profiles }))
                    }
                    "bookmarks_json" => {
                        let raw = if let Some(s) = args.get("raw").and_then(|v| v.as_str()) {
                            s.to_string()
                        } else if let Some(p) = args.get("path").and_then(|v| v.as_str()) {
                            match std::fs::read_to_string(p) {
                                Ok(t) => t,
                                Err(e) => return (false, Value::Null, e.to_string()),
                            }
                        } else {
                            return (false, Value::Null, "bookmarks_json requires raw or path".into());
                        };
                        crate::browser_migration::parse_chromium_bookmarks_json(&raw)
                            .map(|r| serde_json::to_value(r).unwrap_or(json!({})))
                    }
                    "passwords_csv" => {
                        let raw = args.get("raw").and_then(|v| v.as_str()).unwrap_or("");
                        let pw = args.get("master_password").and_then(|v| v.as_str()).unwrap_or("");
                        let vpath = self
                            .pool
                            .with_context_mut(&context_id, |ctx| {
                                crate::credential_vault::CredentialVault::vault_path(
                                    ctx.host.store().root(),
                                )
                            })
                            .unwrap_or_else(|_| std::env::temp_dir().join("vault.enc.json"));
                        crate::browser_migration::import_passwords_csv_to_vault(raw, &vpath, pw)
                            .map(|r| json!({
                                "imported": r.imported,
                                "skipped_invalid_origin": r.skipped_invalid_origin,
                                "skipped_empty": r.skipped_empty,
                                "secrets_exposed": false,
                            }))
                    }
                    other => Err(format!("unknown migration_import action `{other}`")),
                }
            }
            "page_translate_bilingual" => {
                let md = args.get("markdown").and_then(|v| v.as_str()).unwrap_or("");
                let target = crate::bilingual_translate::LangCode::parse(
                    args.get("target").and_then(|v| v.as_str()).unwrap_or("zh-CN"),
                );
                let target = if target == crate::bilingual_translate::LangCode::Auto {
                    crate::bilingual_translate::LangCode::ZhCn
                } else {
                    target
                };
                crate::bilingual_translate::translate_autodown_bilingual(
                    md,
                    target,
                    &crate::bilingual_translate::OfflineGlossaryTranslator,
                )
                .map(|doc| serde_json::to_value(doc).unwrap_or(json!({})))
            }
            "task_manager_list" => {
                let ctx_ids: Vec<String> = self
                    .pool
                    .list_contexts()
                    .into_iter()
                    .map(|c| c.id)
                    .collect();
                self.pool.with_context_mut(&context_id, |ctx| {
                    let snap = crate::task_manager::capture_task_manager_snapshot(&ctx.host, &ctx_ids);
                    serde_json::to_value(snap).unwrap_or(json!({}))
                })
            }
            "page_capture_full" => {
                let annotations: Vec<crate::page_capture::CaptureAnnotation> = args
                    .get("annotations")
                    .and_then(|v| serde_json::from_value(v.clone()).ok())
                    .unwrap_or_default();
                let explicit_path = args.get("path").and_then(|v| v.as_str()).map(Path::new);
                self.pool
                    .with_context_mut(&context_id, |ctx| {
                        if let Some(p) = explicit_path {
                            ctx.host.capture_full_page_to_path(p, &annotations)
                        } else {
                            ctx.host.capture_full_page_default()
                        }
                    })
                    .and_then(|r| r)
                    .map(|rec| serde_json::to_value(rec).unwrap_or(json!({})))
            }
            "browser_split_view" => {
                let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("status");
                self.pool
                    .with_context_mut(&context_id, |ctx| -> Result<Value, String> {
                        match action {
                            "open" => {
                                if let (Some(pid), Some(sid)) = (
                                    args.get("primary_tab_id").and_then(|v| v.as_u64()),
                                    args.get("secondary_tab_id").and_then(|v| v.as_u64()),
                                ) {
                                    ctx.host.split_open_tabs(pid as usize, sid as usize)?;
                                } else if !ctx.host.split_view().active {
                                    ctx.host.toggle_split_view()?;
                                }
                            }
                            "close" => ctx.host.split_close(),
                            "swap" => ctx.host.swap_split_panes(),
                            "set_ratio" => {
                                let r = args.get("ratio").and_then(|v| v.as_f64()).unwrap_or(0.5) as f32;
                                ctx.host.set_split_ratio(r);
                            }
                            "status" => {}
                            other => return Err(format!("unknown split view action `{other}`")),
                        }
                        let sv = ctx.host.split_view();
                        Ok(json!({
                            "active": sv.active,
                            "primary_tab_id": sv.primary_tab_id,
                            "secondary_tab_id": sv.secondary_tab_id,
                            "ratio": sv.ratio,
                            "summary": sv.summary(),
                        }))
                    })
                    .and_then(|r| r)
            }
            "clip_save_page" => {
                let tags: Vec<String> = args
                    .get("tags")
                    .and_then(|v| serde_json::from_value(v.clone()).ok())
                    .unwrap_or_default();
                let mode = args
                    .get("mode")
                    .and_then(|v| v.as_str())
                    .map(crate::web_clipper::ClipMode::from_str_lossy)
                    .unwrap_or(crate::web_clipper::ClipMode::Article);
                let html_opt = args.get("html").and_then(|v| v.as_str()).map(str::to_string);
                let url_opt = args.get("url").and_then(|v| v.as_str()).map(str::to_string);
                let note = args.get("note").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let download_media = args
                    .get("download_media")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                let auto_sync_notes = args
                    .get("auto_sync_notes")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                self.pool
                    .with_context_mut(&context_id, |ctx| {
                        let prev_auto = ctx.host.clip_auto_sync_notes();
                        ctx.host.set_clip_auto_sync_notes(auto_sync_notes);
                        let res = if let Some(raw_html) = html_opt.as_deref() {
                            let snap = crate::ai_snapshot::capture_host_snapshot(&ctx.host, 0);
                            let url = url_opt
                                .as_deref()
                                .filter(|s| !s.trim().is_empty())
                                .unwrap_or_else(|| {
                                    if snap.url.trim().is_empty() {
                                        "https://local.clip/"
                                    } else {
                                        snap.url.as_str()
                                    }
                                });
                            ctx.host.clip_from_html(
                                url,
                                raw_html,
                                mode,
                                "",
                                "",
                                "",
                                &note,
                                tags,
                                download_media,
                                0,
                            )
                        } else {
                            ctx.host.clip_active_page(tags)
                        };
                        ctx.host.set_clip_auto_sync_notes(prev_auto);
                        res
                    })
                    .and_then(|r| r)
                    .map(|c| serde_json::to_value(c).unwrap_or(json!({})))
            }
            "clip_add_highlight" => {
                let clip_id = args.get("clip_id").and_then(|v| v.as_str()).unwrap_or("");
                let quote = args.get("quote").and_then(|v| v.as_str()).unwrap_or("");
                let note = args.get("note").and_then(|v| v.as_str()).unwrap_or("");
                let color = args.get("color").and_then(|v| v.as_str()).unwrap_or("yellow");
                self.pool
                    .with_context_mut(&context_id, |ctx| ctx.host.add_highlight_to_clip(clip_id, quote, note, color))
                    .and_then(|r| r)
                    .map(|hl| serde_json::to_value(hl).unwrap_or(json!({})))
            }
            "clip_list" => {
                let domain = args.get("domain").and_then(|v| v.as_str());
                self.pool.with_context_mut(&context_id, |ctx| {
                    let list = ctx.host.clipper().list_clips(domain);
                    serde_json::to_value(list).unwrap_or(json!([]))
                })
            }
            "clip_sync_notes" => {
                let clip_id = args.get("clip_id").and_then(|v| v.as_str()).unwrap_or("");
                let cred = args.get("cred").and_then(|v| v.as_str()).unwrap_or("");
                let notes_url = args.get("notes_url").and_then(|v| v.as_str());
                let offline_fallback = args
                    .get("offline_fallback")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                self.pool
                    .with_context_mut(&context_id, |ctx| {
                        if let Some(u) = notes_url {
                            ctx.host.set_notes_fp_url(u);
                        }
                        if offline_fallback {
                            ctx.host.sync_clip_with_offline_fallback(clip_id, cred)
                        } else {
                            ctx.host.sync_clip_to_notes_fp(clip_id, cred)
                        }
                    })
                    .and_then(|r| r)
                    .map(|rec| serde_json::to_value(rec).unwrap_or(json!({})))
            }
            "memory_hybrid_search" => {
                let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
                let domain = args.get("domain").and_then(|v| v.as_str());
                let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(5) as usize;
                let mode = match args.get("mode").and_then(|v| v.as_str()).unwrap_or("hybrid") {
                    "bm25_only" => crate::hybrid_memory::HybridSearchMode::Bm25Only,
                    "vector_only" => crate::hybrid_memory::HybridSearchMode::VectorOnly,
                    _ => crate::hybrid_memory::HybridSearchMode::Hybrid,
                };
                self.pool.with_context_mut(&context_id, |ctx| {
                    let hits = ctx.host.search_hybrid_memory(query, domain, limit, mode);
                    serde_json::to_value(hits).unwrap_or(json!([]))
                })
            }
            "memory_related_docs" => {
                let doc_id = args.get("doc_id").and_then(|v| v.as_u64()).unwrap_or(0);
                let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(5) as usize;
                self.pool.with_context_mut(&context_id, |ctx| {
                    let hits = ctx.host.page_memory().find_related(doc_id, limit);
                    serde_json::to_value(hits).unwrap_or(json!([]))
                })
            }
            "lens_extract_context" => self.pool.with_context_mut(&context_id, |ctx| {
                let snap = ctx.host.lens_extract_active_context();
                serde_json::to_value(snap).unwrap_or(json!({}))
            }),
            "lens_capture_region" => {
                let region: crate::autolens::LensRegion = args
                    .get("region")
                    .and_then(|v| serde_json::from_value(v.clone()).ok())
                    .unwrap_or_default();
                let note = args.get("note").and_then(|v| v.as_str()).unwrap_or("");
                let sync_cred = args.get("sync_cred").and_then(|v| v.as_str());
                let notes_url = args.get("notes_url").and_then(|v| v.as_str());
                self.pool
                    .with_context_mut(&context_id, |ctx| {
                        if let Some(u) = notes_url {
                            ctx.host.set_notes_fp_url(u);
                        }
                        ctx.host.lens_capture_active_region(region, note, sync_cred)
                    })
                    .and_then(|r| r)
                    .map(|snap| serde_json::to_value(snap).unwrap_or(json!({})))
            }
            "history_query" => {
                let clear_key = args.get("clear_range").and_then(|v| v.as_str());
                let filter = args.get("filter").and_then(|v| v.as_str()).unwrap_or("");
                let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(50) as usize;
                let grouped = args.get("grouped").and_then(|v| v.as_bool()).unwrap_or(false);
                self.pool
                    .with_context_mut(&context_id, |ctx| -> Result<Value, String> {
                        if let Some(k) = clear_key {
                            let range = crate::history_store::HistoryClearRange::from_key(k)
                                .ok_or_else(|| format!("unknown clear_range `{k}`"))?;
                            let removed = ctx.host.history_clear_range(range);
                            return Ok(json!({"removed": removed, "range": k}));
                        }
                        let now_ms = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_millis() as u64;
                        if grouped {
                            let buckets = ctx.host.history_grouped_buckets(filter, limit, now_ms);
                            Ok(serde_json::to_value(
                                buckets
                                    .into_iter()
                                    .map(|(label, items)| json!({"label": label, "items": items}))
                                    .collect::<Vec<_>>(),
                            )
                            .unwrap_or(json!([])))
                        } else {
                            let (rows, has_more) = ctx.host.history_page(filter, None, limit);
                            Ok(json!({"items": rows, "has_more": has_more}))
                        }
                    })
                    .and_then(|r| r)
            }
            "top_sites_manage" => {
                let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("list");
                let title = args.get("title").and_then(|v| v.as_str()).unwrap_or("");
                let address = args.get("address").and_then(|v| v.as_str()).unwrap_or("");
                let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(8) as usize;
                self.pool
                    .with_context_mut(&context_id, |ctx| -> Result<Value, String> {
                        match action {
                            "list" => {}
                            "pin" => ctx.host.pin_top_site(title, address)?,
                            "unpin" => {
                                let _ = ctx.host.unpin_top_site(address);
                            }
                            "dismiss" => {
                                let _ = ctx.host.dismiss_top_site(address);
                            }
                            "restore_hidden" => {
                                let _ = ctx.host.restore_dismissed_top_sites();
                            }
                            other => return Err(format!("unknown top_sites action `{other}`")),
                        }
                        let sites = ctx.host.top_sites(limit);
                        Ok(json!({
                            "sites": sites,
                            "hidden_count": ctx.host.dismissed_top_sites_count(),
                        }))
                    })
                    .and_then(|r| r)
            }
            "settings_manage" => {
                let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("get");
                let patch = args.get("patch").cloned().unwrap_or(json!({}));
                self.pool
                    .with_context_mut(&context_id, |ctx| -> Result<Value, String> {
                        match action {
                            "get" => {}
                            "reset" => ctx.host.reset_settings_to_defaults()?,
                            "update" => {
                                let mut next = ctx.host.settings().clone();
                                if let Some(t) = patch.get("theme").and_then(|v| v.as_str()) {
                                    next.theme = crate::settings_store::ThemeMode::from_key(t);
                                }
                                if let Some(s) = patch.get("default_search_engine").and_then(|v| v.as_str()) {
                                    next.default_search_engine = s.to_string();
                                }
                                if let Some(l) = patch.get("bilingual_target_lang").and_then(|v| v.as_str()) {
                                    next.bilingual_target_lang = l.to_string();
                                }
                                if let Some(h) = patch.get("https_only").and_then(|v| v.as_bool()) {
                                    next.https_only = h;
                                }
                                if let Some(p) = patch.get("privacy_shield_enabled").and_then(|v| v.as_bool()) {
                                    next.privacy_shield_enabled = p;
                                }
                                if let Some(f) = patch.get("favorites_bar_new_tab_only").and_then(|v| v.as_bool()) {
                                    next.favorites_bar_new_tab_only = f;
                                }
                                if let Some(v) = patch.get("vault_auto_lock_secs").and_then(|v| v.as_u64()) {
                                    next.vault_auto_lock_secs = v;
                                }
                                if let Some(n) = patch.get("notes_fp_url").and_then(|v| v.as_str()) {
                                    next.notes_fp_url = n.to_string();
                                }
                                if let Some(d) = patch.get("download_dir").and_then(|v| v.as_str()) {
                                    next.download_dir = d.to_string();
                                }
                                if let Some(u) = patch.get("ai_base_url").and_then(|v| v.as_str()) {
                                    next.ai.base_url = u.to_string();
                                }
                                if let Some(m) = patch.get("ai_model").and_then(|v| v.as_str()) {
                                    next.ai.model = m.to_string();
                                }
                                if let Some(k) = patch.get("ai_api_key").and_then(|v| v.as_str()) {
                                    next.ai.api_key = k.to_string();
                                }
                                if let Some(u) = patch.get("embedding_url").and_then(|v| v.as_str()) {
                                    next.ai.embedding_url = u.to_string();
                                }
                                if let Some(m) = patch.get("embedding_model").and_then(|v| v.as_str()) {
                                    next.ai.embedding_model = m.to_string();
                                }
                                ctx.host.apply_and_save_settings(next)?;
                            }
                            other => return Err(format!("unknown settings action `{other}`")),
                        }
                        Ok(serde_json::to_value(ctx.host.redacted_settings()).unwrap_or(json!({})))
                    })
                    .and_then(|r| r)
            }
            "window_manage" => {
                let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("status");
                self.pool
                    .with_context_mut(&context_id, |ctx| -> Result<Value, String> {
                        let extra_args = match action {
                            "status" => Vec::new(),
                            "toggle_fullscreen" => {
                                ctx.host.toggle_fullscreen();
                                Vec::new()
                            }
                            "move_tab" => {
                                let from = args.get("from").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                                let to = args.get("to").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                                ctx.host.move_tab(from, to)?;
                                Vec::new()
                            }
                            "duplicate_tab" => {
                                ctx.host.duplicate_active_tab()?;
                                Vec::new()
                            }
                            "new_window_args" => {
                                let priv_mode = args.get("in_private").and_then(|v| v.as_bool()).unwrap_or(false);
                                let url = args.get("url").and_then(|v| v.as_str());
                                crate::browser_shell::AutoscapeHost::build_new_window_args(priv_mode, url)
                            }
                            other => return Err(format!("unknown window action `{other}`")),
                        };
                        Ok(json!({
                            "in_private": ctx.host.is_in_private(),
                            "fullscreen": ctx.host.is_fullscreen(),
                            "tab_count": ctx.host.tabs().len(),
                            "active_index": ctx.host.active_index(),
                            "launch_args": extra_args,
                        }))
                    })
                    .and_then(|r| r)
            }
            "page_live_action" => {
                let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("login_prompt_status");
                let sel_text = args.get("selection_text").and_then(|v| v.as_str()).unwrap_or("");
                let page_url = args.get("page_url").and_then(|v| v.as_str()).unwrap_or("");
                let page_title = args.get("page_title").and_then(|v| v.as_str()).unwrap_or("");
                self.pool
                    .with_context_mut(&context_id, |ctx| -> Result<Value, String> {
                        match action {
                            "selection_translate" => {
                                let out = ctx.host.handle_context_selection_action(
                                    "translate",
                                    sel_text,
                                    page_url,
                                    page_title,
                                )?;
                                Ok(json!({ "ok": true, "action": action, "result": out }))
                            }
                            "selection_clip_highlight" => {
                                let clip_id = ctx.host.handle_context_selection_action(
                                    "clip_highlight",
                                    sel_text,
                                    page_url,
                                    page_title,
                                )?;
                                Ok(json!({ "ok": true, "action": action, "clip_id": clip_id }))
                            }
                            "selection_lens_capture" => {
                                let summary = ctx.host.handle_context_selection_action(
                                    "lens_capture",
                                    sel_text,
                                    page_url,
                                    page_title,
                                )?;
                                Ok(json!({ "ok": true, "action": action, "summary": summary }))
                            }
                            "login_prompt_status" => Ok(json!({
                                "visible": ctx.host.login_prompt_visible(),
                                "origin": ctx.host.login_prompt_origin(),
                                "password_inputs": ctx.host.login_prompt_password_inputs(),
                                "otp_inputs": ctx.host.login_prompt_otp_inputs(),
                                "matched_count": ctx.host.login_prompt_matched_count(),
                                "vault_locked": !ctx.host.vault().is_unlocked(),
                            })),
                            "login_prompt_fill" => {
                                let outcome = ctx.host.login_prompt_fill_or_open_vault()?;
                                Ok(json!({
                                    "ok": true,
                                    "outcome": outcome,
                                    "visible": ctx.host.login_prompt_visible(),
                                }))
                            }
                            "login_prompt_dismiss" => {
                                ctx.host.dismiss_login_prompt();
                                Ok(json!({
                                    "ok": true,
                                    "visible": ctx.host.login_prompt_visible(),
                                }))
                            }
                            "embedding_status" => {
                                let cfg = ctx.host.page_memory().embedding_config();
                                Ok(json!({
                                    "configured": cfg.is_some(),
                                    "endpoint_url": cfg.map(|c| c.endpoint_url.as_str()).unwrap_or(""),
                                    "model": cfg.map(|c| c.model.as_str()).unwrap_or("local_semantic_128"),
                                    "last_backend": ctx.host.page_memory().last_embedding_backend(),
                                }))
                            }
                            other => Err(format!("unknown page_live_action `{other}`")),
                        }
                    })
                    .and_then(|r| r)
            }
            "proxy_manage" => {
                let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("status");
                let host_port = args.get("host_port").and_then(|v| v.as_str()).unwrap_or("");
                self.pool
                    .with_context_mut(&context_id, |ctx| -> Result<Value, String> {
                        match action {
                            "status" => {}
                            "toggle" => {
                                ctx.host.toggle_proxy_enabled()?;
                            }
                            "set_enabled" => {
                                let en = args.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true);
                                ctx.host.set_proxy_enabled(en)?;
                            }
                            "set_direct" => {
                                ctx.host.apply_builtin_proxy_mode("direct", "")?;
                            }
                            "set_system" => {
                                ctx.host.apply_builtin_proxy_mode("system", "")?;
                            }
                            "set_https_socks5" => {
                                ctx.host.apply_builtin_proxy_mode("https_socks5", host_port)?;
                            }
                            "set_fixed" => {
                                let scheme = args.get("scheme").and_then(|v| v.as_str()).unwrap_or("socks5");
                                ctx.host.apply_builtin_proxy_mode(scheme, host_port)?;
                            }
                            other => return Err(format!("unknown proxy_manage action `{other}`")),
                        }
                        Ok(ctx.host.proxy_manager().status_json())
                    })
                    .and_then(|r| r)
            }
            "zero_omega_manage" => {
                let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("status");
                self.pool
                    .with_context_mut(&context_id, |ctx| -> Result<Value, String> {
                        match action {
                            "status" => Ok(json!({
                                "plugin_installed": ctx.host.zero_omega_plugin_installed(),
                                "omega": ctx.host.zero_omega().summary_json(),
                                "proxy": ctx.host.proxy_manager().status_json(),
                            })),
                            "install_plugin" => {
                                let pid = ctx.host.install_builtin_zero_omega_plugin()?;
                                Ok(json!({ "ok": true, "plugin_id": pid }))
                            }
                            "revoke_plugin" => {
                                ctx.host.revoke_ape_plugin(crate::zero_omega::ZERO_OMEGA_PLUGIN_ID)?;
                                Ok(json!({
                                    "ok": true,
                                    "plugin_installed": ctx.host.zero_omega_plugin_installed(),
                                    "proxy": ctx.host.proxy_manager().status_json(),
                                }))
                            }
                            "activate_profile" => {
                                let profile = args.get("profile").and_then(|v| v.as_str()).unwrap_or("system");
                                let rev = ctx.host.zero_omega_activate_profile(profile)?;
                                Ok(json!({
                                    "ok": true,
                                    "revision": rev,
                                    "active_profile": ctx.host.zero_omega().active_profile(),
                                    "proxy": ctx.host.proxy_manager().status_json(),
                                }))
                            }
                            "upsert_fixed_profile" => {
                                let name = args.get("profile").and_then(|v| v.as_str()).unwrap_or("proxy").to_string();
                                let host = args.get("host").and_then(|v| v.as_str()).unwrap_or("127.0.0.1").to_string();
                                let port = args.get("port").and_then(|v| v.as_u64()).unwrap_or(1080) as u16;
                                let scheme = match args.get("scheme").and_then(|v| v.as_str()).unwrap_or("socks5") {
                                    "http" => crate::proxy_manager::ProxyScheme::Http,
                                    "https" => crate::proxy_manager::ProxyScheme::Https,
                                    "socks4" => crate::proxy_manager::ProxyScheme::Socks4,
                                    _ => crate::proxy_manager::ProxyScheme::Socks5,
                                };
                                let https_only = args.get("https_only").and_then(|v| v.as_bool()).unwrap_or(false);
                                let srv = crate::zero_omega::OmegaProxyServer { scheme, host, port };
                                let prof = crate::zero_omega::OmegaProfile::FixedProfile {
                                    name: name.clone(),
                                    color: "#3b82f6".into(),
                                    fallback_proxy: (!https_only).then(|| srv.clone()),
                                    proxy_for_http: None,
                                    proxy_for_https: https_only.then_some(srv),
                                    proxy_for_ftp: None,
                                    bypass_list: vec!["localhost".into(), "127.0.0.1".into(), "<local>".into()],
                                };
                                ctx.host.zero_omega_mut().upsert_profile(prof)?;
                                Ok(json!({ "ok": true, "profile": name }))
                            }
                            "upsert_switch_rule" => {
                                let sw_name = args.get("profile").and_then(|v| v.as_str()).unwrap_or("auto_switch");
                                let cond_type = args.get("condition_type").and_then(|v| v.as_str()).unwrap_or("HostWildcardCondition");
                                let pattern = args.get("pattern").and_then(|v| v.as_str()).unwrap_or("").to_string();
                                let target = args.get("target_profile").and_then(|v| v.as_str()).unwrap_or("proxy").to_string();
                                let cond = match cond_type {
                                    "HostRegexCondition" => crate::zero_omega::OmegaCondition::HostRegexCondition { pattern },
                                    "UrlWildcardCondition" => crate::zero_omega::OmegaCondition::UrlWildcardCondition { pattern },
                                    "UrlRegexCondition" => crate::zero_omega::OmegaCondition::UrlRegexCondition { pattern },
                                    "BypassCondition" => crate::zero_omega::OmegaCondition::BypassCondition { pattern },
                                    "FalseCondition" => crate::zero_omega::OmegaCondition::FalseCondition,
                                    _ => crate::zero_omega::OmegaCondition::HostWildcardCondition { pattern },
                                };
                                let mut prof = ctx.host.zero_omega().get_profile(sw_name).cloned().unwrap_or_else(|| {
                                    crate::zero_omega::OmegaProfile::SwitchProfile {
                                        name: sw_name.to_string(),
                                        color: "#8b5cf6".into(),
                                        default_profile_name: "direct".into(),
                                        rules: Vec::new(),
                                    }
                                });
                                if let crate::zero_omega::OmegaProfile::SwitchProfile { ref mut rules, .. } = prof {
                                    rules.insert(0, crate::zero_omega::OmegaSwitchRule { condition: cond, profile_name: target });
                                }
                                ctx.host.zero_omega_mut().upsert_profile(prof)?;
                                Ok(json!({ "ok": true, "profile": sw_name }))
                            }
                            "remove_switch_rule" => {
                                let sw_name = args.get("profile").and_then(|v| v.as_str()).unwrap_or("auto_switch");
                                let idx = args.get("rule_index").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                                let removed = ctx.host.zero_omega_mut().remove_switch_rule(sw_name, idx)?;
                                Ok(json!({ "ok": true, "removed": removed }))
                            }
                            "set_switch_default" => {
                                let sw_name = args.get("profile").and_then(|v| v.as_str()).unwrap_or("auto_switch");
                                let target = args.get("target_profile").and_then(|v| v.as_str()).unwrap_or("direct");
                                ctx.host.zero_omega_mut().set_switch_default_profile(sw_name, target)?;
                                Ok(json!({ "ok": true, "default_profile": target }))
                            }
                            "upsert_rule_list" => {
                                let name = args.get("profile").and_then(|v| v.as_str()).unwrap_or("gfwlist").to_string();
                                let rule_list = args.get("rule_list").and_then(|v| v.as_str()).unwrap_or("").to_string();
                                let target = args.get("target_profile").and_then(|v| v.as_str()).unwrap_or("proxy").to_string();
                                ctx.host.zero_omega_mut().upsert_profile(crate::zero_omega::OmegaProfile::RuleListProfile {
                                    name: name.clone(),
                                    color: "#f59e0b".into(),
                                    format: "AutoProxy".into(),
                                    source_url: String::new(),
                                    rule_list,
                                    match_profile_name: target,
                                    default_profile_name: "direct".into(),
                                })?;
                                Ok(json!({ "ok": true, "profile": name }))
                            }
                            "quick_add_host" => {
                                let target = args.get("target_profile").and_then(|v| v.as_str()).unwrap_or("proxy");
                                let added = ctx.host.zero_omega_quick_add_active_host(target)?;
                                Ok(json!({ "ok": true, "pattern": added }))
                            }
                            "test_url" => {
                                let url = args.get("url").and_then(|v| v.as_str()).unwrap_or("https://example.com/");
                                let prof = args.get("profile").and_then(|v| v.as_str()).unwrap_or_else(|| ctx.host.zero_omega().active_profile());
                                let m = ctx.host.zero_omega().resolve_url(prof, url)?;
                                Ok(serde_json::to_value(m).unwrap_or(json!({})))
                            }
                            "export_bak" => {
                                let bak = ctx.host.zero_omega().export_zero_omega_bak()?;
                                Ok(json!({ "ok": true, "bak_json": bak }))
                            }
                            "import_bak" => {
                                let raw = args.get("bak_json").and_then(|v| v.as_str()).unwrap_or("");
                                let count = ctx.host.zero_omega_mut().import_zero_omega_bak(raw)?;
                                Ok(json!({ "ok": true, "imported": count }))
                            }
                            other => Err(format!("unknown zero_omega_manage action `{other}`")),
                        }
                    })
                    .and_then(|r| r)
            }
            other => Err(format!("unknown MCP tool `{other}`")),
        };

        let after_url = self.current_url(&context_id);
        let elapsed_ms = started.elapsed().as_millis() as u64;
        match res {
            Ok(payload) => {
                if !matches!(
                    name,
                    "recorder_control"
                        | "guardrail_configure"
                        | "guardrail_approve"
                        | "handoff_request"
                        | "handoff_resolve"
                        | "trace_export"
                ) {
                    self.recorder.record(name, &after_url, args);
                }
                self.trace.record(
                    &context_id,
                    name,
                    args.clone(),
                    true,
                    elapsed_ms,
                    before_url,
                    after_url,
                    diff_text,
                    None,
                );
                (true, payload, String::new())
            }
            Err(err) => {
                self.trace.record(
                    &context_id,
                    name,
                    args.clone(),
                    false,
                    elapsed_ms,
                    before_url,
                    after_url,
                    diff_text,
                    Some(err.clone()),
                );
                (false, Value::Null, err)
            }
        }
    }

    fn route_adp(&mut self, context_id: &str, method: &str, args: &Value) -> Result<Value, String> {
        let tab_id = args
            .get("tab_id")
            .and_then(|v| v.as_u64())
            .map(|v| v as usize);
        let req = AdpRequest {
            method: method.to_string(),
            tab_id,
            params: args.clone(),
        };
        let res = self
            .pool
            .with_context_mut(context_id, |ctx| execute_adp_request(&mut ctx.host, &req))?;
        if res.ok {
            Ok(res.data)
        } else {
            Err(res.err)
        }
    }
}

fn tool_def(name: &str, description: &str, input_schema: Value) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": input_schema,
    })
}

fn jsonrpc_ok(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn jsonrpc_err(id: Value, code: i32, message: String) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// Runs MCP over newline-delimited stdio JSON-RPC 2.0 until EOF.
pub fn run_mcp_stdio(
    session: &mut McpSession,
    reader: impl BufRead,
    mut writer: impl Write,
) -> std::io::Result<()> {
    for line in reader.lines() {
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(trimmed) {
            Ok(msg) => session.handle_mcp_message(&msg),
            Err(err) => Some(jsonrpc_err(Value::Null, -32700, format!("parse error: {err}"))),
        };
        if let Some(resp) = reply {
            let encoded = serde_json::to_string(&resp).unwrap_or_else(|_| "{}".into());
            writeln!(writer, "{encoded}")?;
            writer.flush()?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Loopback HTTP + SSE MCP Server
// ---------------------------------------------------------------------------

pub struct McpHttpServer {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl McpHttpServer {
    pub fn start(port: u16, session: Arc<Mutex<McpSession>>) -> std::io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", port))?;
        listener.set_nonblocking(true)?;
        let addr = listener.local_addr()?;
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);

        let handle = thread::Builder::new()
            .name("autoscape-mcp-http".into())
            .spawn(move || {
                while !stop_bg.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((stream, _peer)) => {
                            let sess = Arc::clone(&session);
                            let _ = thread::spawn(move || {
                                let _ = handle_mcp_http(stream, sess);
                            });
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(10));
                        }
                        Err(_) => break,
                    }
                }
            })?;

        Ok(Self {
            addr,
            stop,
            handle: Some(handle),
        })
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn http_url(&self) -> String {
        format!("http://{}/mcp", self.addr)
    }

    pub fn sse_url(&self) -> String {
        format!("http://{}/sse", self.addr)
    }

    pub fn should_stop(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    pub fn shutdown(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for McpHttpServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn handle_mcp_http(mut stream: TcpStream, session: Arc<Mutex<McpSession>>) -> std::io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut reader = BufReader::new(stream.try_clone()?);

    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(());
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("/");

    let mut content_length = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse().unwrap_or(0);
            }
        }
    }

    match (method, path) {
        ("GET", "/health") => write_http(&mut stream, 200, "OK", "application/json", "{\"ok\":true,\"server\":\"autoscape-mcp\"}"),
        ("GET", "/sse") => {
            write!(
                stream,
                "HTTP/1.1 200 OK\r\n\
                 Content-Type: text/event-stream\r\n\
                 Cache-Control: no-cache\r\n\
                 Connection: close\r\n\r\n\
                 event: endpoint\ndata: /mcp\n\n"
            )?;
            stream.flush()
        }
        ("POST", "/mcp") => {
            if content_length > 4 * 1024 * 1024 {
                return write_http(&mut stream, 413, "Payload Too Large", "application/json", "{\"error\":\"payload too large\"}");
            }
            let mut buf = vec![0u8; content_length];
            reader.read_exact(&mut buf)?;
            let text = String::from_utf8_lossy(&buf);
            let reply = match serde_json::from_str::<Value>(&text) {
                Ok(msg) => {
                    let Ok(mut guard) = session.lock() else {
                        return write_http(&mut stream, 500, "Error", "application/json", "{\"error\":\"lock poisoned\"}");
                    };
                    guard.handle_mcp_message(&msg)
                }
                Err(err) => Some(jsonrpc_err(Value::Null, -32700, format!("parse error: {err}"))),
            };
            match reply {
                Some(resp) => {
                    let body = serde_json::to_string(&resp).unwrap_or_else(|_| "{}".into());
                    write_http(&mut stream, 200, "OK", "application/json; charset=utf-8", &body)
                }
                None => write_http(&mut stream, 202, "Accepted", "application/json", "{}"),
            }
        }
        _ => write_http(&mut stream, 404, "Not Found", "application/json", "{\"error\":\"not found\"}"),
    }
}

fn write_http(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    content_type: &str,
    body: &str,
) -> std::io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status} {reason}\r\n\
         Content-Type: {content_type}\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\r\n{}",
        body.len(),
        body
    )?;
    stream.flush()
}
