# Plan 076: Action Recorder TS/Auto Script Export & Userscript Auto-Injection

- Status: Completed
- Branch: `plan-076` (worktree `D:\autostack\.worktree-plan-076`)
- Design: [41-recorder-script-export-and-userscripts.md](../../design/autoscape/41-recorder-script-export-and-userscripts.md)

## Objectives

1. Export recorded flows in `src/action_recorder.rs` as executable **TypeScript** (`flow_to_typescript`) and **Auto** (`flow_to_auto_script`) scripts with `{{var}}` parameterization.
2. Extend `ConsoleSnippetStore` in `src/devtools_console.rs` with backward-compatible `match_pattern` and `auto_run` userscript rules, wildcard URL matching, and idempotent JS wrapper generation.
3. Wire `WebViewCommand::ExecuteUserscript` on WebView2 commit, `adp.userscripts.*`, and `recorder_control` `export_ts`/`export_auto` (MCP tool count stays **53**).
4. Add `@match` input and `⚡自动`/`手动` userscript toggle in the DevTools Console UI.

## Implementation Checklist

- [x] Step 1: TS & Auto exporters + unit tests in `src/action_recorder.rs`.
- [x] Step 2: Userscript `@match` / `auto_run` support + unit tests in `src/devtools_console.rs`.
- [x] Step 3: WebView2, host, ADP, and MCP wiring (`src/webview_probe.rs`, `src/browser_shell.rs`, `src/adp.rs`, `src/mcp_server.rs`).
- [x] Step 4: DevTools snippets `@match` & auto-run UI (`src/front/types.at`, `src/front/app.at`, `src/auto_shell.rs`).
- [x] Step 5: Integration tests in `tests/autoscape_plan076_recorder_export_and_userscripts.rs`.
- [x] Step 6: Verify suite, independent review gate, archive plan, merge to `main`, clean up worktree, and rebuild release binary.

## Notable Fix During Verification

- Fixed `strip_typescript_to_js` in `src/devtools_console.rs`: removed `"=>"` from `brace_is_obj` detection so arrow function block bodies (`() => { ... }`) are parsed as statements rather than object literals and variable type annotations inside them are stripped cleanly.

## Verification Results

All run in `D:\autostack\.worktree-plan-076` with `CARGO_TARGET_DIR=D:\autostack\auto-scape\target`, `CARGO_INCREMENTAL=0`, `-j 1 --config build.pipelining=false`, and `-- --test-threads=2`:

- `cargo test --quiet --lib` → **86 passed; 0 failed** (5.67s)
- `autoscape_plan029_guardrails_hitl_copilot` → **2 passed; 0 failed** (0.30s)
- `autoscape_plan051_zero_omega_ape_plugin` → **3 passed; 0 failed** (92.00s)
- `autoscape_plan073_devtools_ts_and_auto_console` → **4 passed; 0 failed** (18.79s)
- `autoscape_plan075_devtools_network_and_state_timetravel` → **4 passed; 0 failed** (16.41s)
- `autoscape_plan076_recorder_export_and_userscripts` → **4 passed; 0 failed** (14.55s)

Independent Review Gate:
- `Cargo.toml` unchanged and `Cargo.lock` restored on `plan-076` (0 new dependencies, 0 lockfile drift).
- 0 compiler warnings in `auto-scape`.
- 0 `eprintln!`/debug/workaround leftovers in diff.
- Exact MCP tool count verified at **53**.
