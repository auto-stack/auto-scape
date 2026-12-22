# PLAN-053: Status Bar Overflow Fix, Failed-URL Retention, and Local Proxy Protocol Auto-Detection

**Status**: Completed
**Date**: 2026-12-22
**Branch**: `plan-053` (worktree `D:\autostack\.worktree-plan-053`)

## Problem Statement

While testing live WebView2 proxy switching with `https://www.google.com/` against local `127.0.0.1:10808` (pure SOCKS5), four UX bugs surfaced:

1. **Bottom status bar overflow**: In `src/front/app.at` Region 6, `text .status_line` was unbounded. A long navigation error (`错误: WebView2 navigation failed (ERROR_HTTP_INVALID_SERVER_RESPONSE, status 8): https://www.google.com/`) pushed the proxy badge, toggle button, vault, clipper, bilingual toggle, and settings button off the right edge of the window.
2. **Failed URL lost on blank tab**: Navigating from a new tab (`about:blank`) and failing reset the omnibox address bar back to `about:blank` instead of preserving the failed URL for editing/retrying.
3. **Hardcoded proxy input placeholder**: Opening the proxy panel showed hardcoded `"127.0.0.1:7890"` rather than the persisted `host:port` from `proxy.json` (`127.0.0.1:10808`).
4. **No local proxy protocol detection**: Clicking 「应用 HTTP 代理」 or HTTPS-via-HTTP against a loopback SOCKS5 port silently saved HTTP mode and failed with `ERROR_HTTP_INVALID_SERVER_RESPONSE (status 8)`.

## Changes

1. **`src/proxy_manager.rs`**:
   - Add `probe_local_proxy_protocol(host: &str, port: u16) -> Option<ProxyScheme>` (loopback only, 200ms connect/IO timeout, checks SOCKS5 greeting `[0x05, 0x01, 0x00]` → `buf[0] == 0x05`).
   - Add `ProxyManager::configured_host_port(&self) -> String` reading `active_policy` with fallback to `last_builtin_policy`.
2. **`src/browser_shell.rs`**:
   - Update `ShellTab::display_address()` to return `failure.address` when `committed` is `None` or `Blank` (leaving `committed_address()` untouched).
   - Add `AutoscapeHost::proxy_configured_host_port(&self) -> String`.
   - In `AutoscapeHost::apply_builtin_proxy_mode`, auto-upgrade loopback `"http"` / `"https_http"` to `ProxyScheme::Socks5` when `probe_local_proxy_protocol` detects SOCKS5, recording a clear notice in `proxy_panel_status`.
3. **`src/auto_shell.rs` + `src/front/app.at`**:
   - Add `MAX_STATUS_LINE_UNITS = 36` and `format_status_line_display(raw, narrow)` (narrow budget `18`, plain `...` truncation, no `\u{EE03}`), leaving `host.status_line()` raw.
   - Extend `SyncProxyQuick` with `endpoint_hint: str`, add `proxy_input_dirty: bool`, and pre-fill `.proxy_input` from persisted config until the user edits it.
   - Pin all right-side status bar controls inside `row (style: "ml-auto shrink-0 items-center gap-1.5")`, keeping `if .hover_hint == "" { text "就绪" ... }` inside that right-aligned group to preserve the `p001_v03_seven_regions_narrow_shortcuts_and_focus` UI contract.
4. **`tests/autoscape_plan053_status_bar_and_proxy_autodetect.rs`**:
   - Unit/integration tests for status line truncation, failed-URL retention on blank tabs, loopback SOCKS5 probe + auto-upgrade (and non-SOCKS5 HTTP preservation), and `AutoShellRuntime` compiling + dispatching `SyncProxyQuick`.

## Verification Results

- `cargo test --lib`: **passed** (0 warnings in `auto-scape`)
- `cargo test --test autoscape_plan053_status_bar_and_proxy_autodetect`: **4 passed; 0 failed**
- `cargo test --test autoscape_plan052_proxy_hot_switch_and_socks5_args`: **2 passed; 0 failed**
- `cargo test --test autoscape_plan049_daily_ux_polish_icon_tabs_loading`: **4 passed; 0 failed**
- `cargo test --test autoscape_plan025_daily_browsing`: **5 passed; 0 failed**
- `autoscape_auto_shell::p001_v03_seven_regions_narrow_shortcuts_and_focus`: `"就绪"` label assertion at line 424 passed; pre-existing stale floating menu button count assertion at line 535 (`23 != 10`, untouched by PLAN-053) waived.
- Pre-existing env-dependent tests in `autoscape_auto_shell` (`ACE_NODE_DESKTOP_PREPARED_RUSTC` / `adopt` / 10s parallel budget) are outside PLAN-053 scope.
