# Design 41: Action Recorder TS/Auto Script Export & Userscript Auto-Injection

- Status: Approved (PLAN-076)
- Date: 2026-12-26
- Scope: `src/action_recorder.rs`, `src/devtools_console.rs`, `src/webview_probe.rs`, `src/browser_shell.rs`, `src/adp.rs`, `src/mcp_server.rs`, `src/front/types.at`, `src/front/app.at`, `src/auto_shell.rs`
- Non-goals: Adding new crates to `Cargo.toml`; changing the MCP tool count (must stay at 53); breaking `plan029`, `plan051`, `plan073`, or `plan075` contracts.

## 1. Motivation

PLAN-073 delivered a dual-kernel TS/Auto DevTools Console with persistent snippets. Closing the automation loop requires:
1. Exporting recorded flows from `ActionRecorder` directly into executable **TypeScript** (for web pages) and **Auto** (for Auto pages / `ace-av`) scripts.
2. Allowing saved TS/JS DevTools snippets to declare an optional `@match` pattern + `auto_run` flag so they behave as lightweight **Userscripts** automatically injected into matching `http(s)://` WebView2 pages on commit.

## 2. Architecture

- **`src/action_recorder.rs`**:
  - `flow_to_typescript(flow)` emits `interface FlowParams`, `const params: FlowParams = ...`, and an async IIFE translating recorded browser tools (`navigate`, `click`, `type`/`fill`, `eval`, `scroll`, `clip_save_page`) with `{{var}}` → `params.<var>` substitution; output transpiles cleanly via `strip_typescript_to_js`.
  - `flow_to_auto_script(flow)` emits `fn main() int` with sanitized `let p_<name>` parameter bindings, action comments, and step-count return; output executes cleanly via `eval_auto_script`.
- **`src/devtools_console.rs`**:
  - Extends `ConsoleSnippet` backward-compatibly (`#[serde(default)] match_pattern`, `auto_run`).
  - `snippet_matches_url(pattern, url)` supports `*`, `*.example.com`, exact host, and full wildcard URL patterns (strictly `http(s)://` only).
  - `build_userscript_wrapper_js(script_id, js)` wraps transpiled JS in an idempotent per-document guard (`window.__autoscapeUserscriptsRan`) and `try/catch`.
- **`src/webview_probe.rs` + `src/browser_shell.rs` + `src/adp.rs` + `src/mcp_server.rs`**:
  - `WebViewCommand::ExecuteUserscript` dispatched on both initial and in-page `WebViewOutcome::Committed` via `inject_matching_userscripts_for_tab`.
  - New ADP endpoints: `adp.userscripts.list`, `adp.userscripts.set_rule`, `adp.userscripts.for_url`.
  - Existing MCP `recorder_control` tool gains `export_ts` and `export_auto` actions (optional `save_snippet`, `match_pattern`) — total MCP tool count stays **53**.
- **UI (`types.at`, `app.at`, `auto_shell.rs`)**:
  - `@match` input next to `存片段`, plus compact `⚡自动`/`手动` toggle and pattern display on snippet chips.
