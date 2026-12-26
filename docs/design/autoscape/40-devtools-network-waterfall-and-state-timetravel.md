# Design 40: Live DevTools Network Waterfall & AutoUI State Time-Travel Diff

- Status: Approved (PLAN-075)
- Date: 2026-12-26
- Scope: `src/devtools_console.rs`, `src/webview_probe.rs`, `src/browser_shell.rs`, `src/adp.rs`, `src/front/types.at`, `src/front/app.at`, `src/auto_shell.rs`
- Non-goals: Adding new crates to `Cargo.toml`; changing the MCP tool count (must stay at 53); breaking `plan025`, `plan051`, `plan066`, `plan073`, or `plan074` contracts.

## 1. Motivation

After PLAN-073 delivered the dual-kernel TS/Auto DevTools Console, the `Network` and `State` tabs inside AutoScape's built-in DevTools still only render static snapshots. Users cannot inspect live HTTP requests, filter failures, proxy a failing domain via ZeroOmega in one click, or observe structured diffs across AutoUI state transitions.

## 2. Architecture

### Live Network Waterfall + ZeroOmega Integration
- `NetworkFailureReceivers` in `src/webview_probe.rs` additionally subscribes to `Network.responseReceived` and tracks `{ url, method, resource_type, started_at, status, mime_type }` per in-flight request.
- `responseReceived`, `loadingFinished`, and `loadingFailed` emit `WebViewOutcome::NetworkEntryObserved` (preserving existing `ResourceLoadFailed` emission untouched).
- `DevToolsNetworkLog` (bounded at 200 entries) merges updates in place by `(tab_id, request_id)` and supports substring filtering and `failed_only`.
- One-click `"代理域名"` action validates non-loopback hosts and calls `zero_omega_add_switch_rule("host_wildcard", "*.{host}", "proxy")`.

### AutoUI State Time-Travel & Diff
- `DevToolsStateTimeline` (bounded at 64 snapshots) records `BTreeMap<String, String>` snapshots per tab and computes sorted `StateFieldDiff` records (`Added`, `Changed`, `Removed`) against the previous snapshot on the same tab.
- Snapshots are recorded manually (`记录快照` / `adp.state.snapshot_capture`), on initial DevTools `state` open when empty, and automatically after `AutoscapeHost::click(...)` succeeds.

## 3. Protocol Compatibility

- `adp.network.snapshot` preserves all legacy fields and adds `entries`, `total_logged`.
- `adp.state.snapshot` preserves all legacy fields and adds `timeline`.
- New ADP methods: `adp.network.clear`, `adp.network.proxy_domain`, `adp.state.snapshot_capture`, `adp.state.timeline`.
- MCP tool count remains **53**.
