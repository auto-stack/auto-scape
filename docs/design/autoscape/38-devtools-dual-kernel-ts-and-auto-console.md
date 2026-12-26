# Design 38: Dual-Kernel Interactive DevTools Script Console (TS + Auto)

- Status: Approved (PLAN-073)
- Date: 2026-12-26
- Scope: `src/devtools_console.rs`, `src/lib.rs`, `src/adp.rs`, `src/browser_shell.rs`, `src/auto_shell.rs`, `src/front/types.at`, `src/front/app.at`
- Non-goals: Adding new crates to `Cargo.toml`; changing the MCP tool count (must stay at 53); breaking `plan023`/`plan025` DevTools contracts.

## 1. Motivation

AutoScape's built-in DevTools panel (`开发者工具 · ADP v1`) currently renders read-only JSON snapshots for its 6 domains (`elements`, `console`, `state`, `network`, `profiler`, `application`). Users cannot directly execute **TypeScript** against regular `http(s)://` WebView2 pages or **Auto** scripts/REPL commands against native `app://` / `add://` / shell pages inside DevTools.

## 2. Architecture

```
DevTools Console (Ctrl+Shift+J or Console domain in DevTools)
   │
   ├─ Language: TS / JS (WebView2 http(s):// tabs)
   │     ├─ Lexer-aware TS -> JS type stripping (strip_typescript_to_js)
   │     │    - Preserves strings, template literals, comments, object literals, ternaries
   │     │    - Strips interfaces, type aliases, import/export type, declare,
   │     │      annotations, generics, as/satisfies, modifiers, implements, non-null `!`
   │     │    - Lowers numeric/string `enum` -> `const Name = { ... };`
   │     └─ Dispatches via cdp_send_async("Runtime.evaluate", { awaitPromise, returnByValue, includeCommandLineAPI })
   │          └─ WebViewOutcome::CdpResponse resolves matching ConsoleEntry inline
   │
   ├─ Language: Auto (app://, add://, native shell tabs)
   │     ├─ Direct live-page REPL directives:
   │     │    :help, :state/.state, :texts, :buttons, :doc, :click <idx>, :dispatch <msg>, .<field>
   │     └─ Full Auto script evaluation via existing `ace_av::language_source_worker::serve`
   │          - Capabilities: AUTO_SOURCE_ADMISSION_CAP, CT_CAPABILITY, console.stdout, console.stderr
   │          - Captures decoded stdout/stderr + return value / diagnostics
   │
   └─ Persistent Snippets Store (<config_root>/devtools-snippets.json)
         - Atomic .tmp + rename persistence
         - Default seeded TS & Auto snippets
```

## 3. Protocol & Compatibility

- New ADP methods in `src/adp.rs`:
  - `adp.console.eval` (`params: { code, lang? }`)
  - `adp.console.history`
  - `adp.console.clear`
- `adp.console.snapshot` adds `eval_entries` alongside existing `nav_log`, `errors`, `preview_log_count`.
- MCP tool count stays at **53** (`adp_call` already forwards all `adp.*` methods).
- `open_devtools_entry()` and `open_dual_kernel_devtools()` remain backward-compatible with `plan023` and `plan025`.
