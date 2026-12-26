# Plan 073: Dual-Kernel Interactive DevTools Script Console (TS + Auto)

- Status: Completed
- Branch: `plan-073` (worktree `D:\autostack\.worktree-plan-073`)
- Design: [38-devtools-dual-kernel-ts-and-auto-console.md](../../design/autoscape/38-devtools-dual-kernel-ts-and-auto-console.md)

## Objectives

1. Execute **TypeScript** (and JavaScript) directly in DevTools against WebView2 `http(s)://` pages via a lexer-aware TS-to-JS type stripper and existing CDP `Runtime.evaluate`.
2. Execute **Auto** scripts and live page-inspection directives (`:state`, `:texts`, `:buttons`, `:doc`, `:click`, `:dispatch`, `.<field>`) directly in DevTools against native `app://` / `add://` / shell pages via `ace_av::language_source_worker::serve`.
3. Persist reusable TS/Auto snippets under `<config_root>/devtools-snippets.json`.
4. Upgrade the built-in DevTools Console UI (`Ctrl+Shift+J`) and add `adp.console.eval` / `adp.console.history` / `adp.console.clear` without increasing MCP tool count (stays **53**).

## Implementation Checklist

- [x] Step 1: Create `src/devtools_console.rs` and export in `src/lib.rs` (`ConsoleLang`, `ConsoleEntry`, `ConsoleSnippetStore`, `strip_typescript_to_js`, `eval_auto_script`).
- [x] Step 2: Wire `AutoscapeHost` (`src/browser_shell.rs`) and ADP v2 (`src/adp.rs`) with `devtools_eval_script`, pending CDP response resolution, snippets CRUD, and `adp.console.eval` / `history` / `clear`.
- [x] Step 3: Upgrade DevTools Console UI (`src/front/types.at`, `src/front/app.at`, `src/auto_shell.rs`) with `Ctrl+Shift+J`, `Auto`/`TS`/`JS` pills, input, snippets, scrollable output entries, and optional `Chromium DevTools` button.
- [x] Step 4: Add integration tests in `tests/autoscape_plan073_devtools_ts_and_auto_console.rs`.
- [x] Step 5: Verify suite, run independent review gate, archive plan, merge to `main`, clean up worktree, and rebuild release binary.

## Verification Results

All run in `D:\autostack\.worktree-plan-073` with `CARGO_TARGET_DIR=D:\autostack\auto-scape\target` and `CARGO_INCREMENTAL=0`:

- `cargo test --quiet --lib` → **82 passed; 0 failed** (7.95s)
- `cargo test --quiet --test autoscape_plan073_devtools_ts_and_auto_console` → **4 passed; 0 failed** (17.07s)
- `cargo test --quiet --test autoscape_plan025_daily_browsing` → **5 passed; 0 failed** (14.42s)
- `cargo test --quiet --test autoscape_plan051_zero_omega_ape_plugin` → **3 passed; 0 failed** (13.71s)
- `cargo test --quiet --test autoscape_plan072_evernote_web_clipper` → **4 passed; 0 failed** (16.86s)
- `cargo test --quiet --test autoscape_adp_devtools_phase3` → **4 passed; 1 pre-existing unrelated failure** (`p023_v04_dual_kernel_routing_and_windows_webview2_devtools` line 321 asserts `proxy_status["mode"] == "system"`, while `ProxyManager::open` defaults to `"fixed"` SOCKS5 `127.0.0.1:10808`).

Independent Review Gate:
- `Cargo.toml` unchanged and `Cargo.lock` restored (0 new dependencies, 0 lockfile drift).
- 0 compiler warnings in modified `auto-scape` source and test files (only pre-existing warning at `tests/autoscape_plan025_daily_browsing.rs:11:34`).
- 0 temporary `DEBUG`/`eprintln!`/`HACK`/`WORKAROUND` leftovers in diff.
- Exact MCP tool count verified at **53**.
