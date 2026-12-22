# PLAN-056: WebView2 Progressive Streaming Page Load

## Status
Completed

## Goal
Deliver Chrome/Edge-grade progressive/streaming page loading in AutoScape using the existing WebView2 Chromium engine by removing four host-side bottlenecks:
1. Reveal WebView2 on `ContentLoading` (streaming commit) instead of waiting for `NavigationCompleted` (`window.onload`), while preserving AutoDown (`text/vnd.autodown`) handoff, error handling, and PLAN-049 pre-TTFB loading view, and suppressing the 32px `"加载中…"` banner on visible/streaming WebView tabs.
2. Eliminate per-tab cold-start latency by caching `permissions::audit_profile` once per `env_generation` and maintaining 1 pre-warmed spare `ICoreWebView2Controller` after the first web tab initializes (preserving zero-WebView startup for local/Gallery sessions and zero-controller cleanup on close).
3. Replace unconditional `WebResourceRequested("*")` with targeted host/context URI filters derived from `ResourceBlockPolicy` + `PrivacyShield`, dynamically sync filters on policy/shield changes, and short-circuit `WebResourceResponseReceived` for non-top-level subresources.
4. Match WebView2 default background color to AutoScape dark/light theme via `ICoreWebView2Controller2::SetDefaultBackgroundColor`.

## Checklist
- [x] Add `NetRequestEngine::active_block_url_filters()` in `src/net_request.rs`
- [x] Add `headless::tracker_hosts()` in `src/headless.rs`
- [x] Add `WebViewOutcome::ContentLoading` and `ContentLoading`/`DOMContentLoaded` handlers in `src/webview_probe.rs`
- [x] Add `compute_web_resource_filters` and dynamic `sync_webview_resource_filters` in `src/webview_probe.rs`
- [x] Short-circuit non-top-level `WebResourceResponseReceived` in `src/webview_probe.rs`
- [x] Add `theme_default_bg_color` and `apply_controller_background` in `src/webview_probe.rs`
- [x] Cache `profile_audited_env_gen` and add 1-slot spare controller prewarm/teardown in `src/webview_probe.rs` (including `CrashRenderer` closing/skipping spare and terminating all matching renderer processes in probe mode)
- [x] Add `PendingNav::webview_streaming`, `AutoscapeHost::tab_is_webview_visible`, and streaming `StateUpdated` handling in `src/browser_shell.rs`
- [x] Suppress pre-TTFB loading page and 32px pending banner while WebView2 is visible/streaming in `src/auto_shell.rs` and `src/front/app.at`
- [x] Add `tests/autoscape_plan056_progressive_streaming_load.rs`
- [x] Verify targeted and regression test suites with zero warnings in `auto-scape`

## Verification Outcomes
| Suite / Check | Result | Notes |
| --- | --- | --- |
| `cargo check --all-targets` | PASS (0 errors) | Zero warnings in modified/added `auto-scape` files |
| `autoscape_plan056_progressive_streaming_load` (debug) | 5/5 PASS | Live WebView2 slow-subresource streaming verified (`ContentLoading` < `NavigationCompleted`, `active_is_webview: true`, `closed_cleanly: true`, `live_controllers: 0`) |
| `autoscape_plan056_progressive_streaming_load` (release) | 5/5 PASS | 41.95s after `CrashRenderer` spare fix |
| `autoscape_plan049_daily_ux_polish_icon_tabs_loading` (debug) | 4/4 PASS | Pre-TTFB loading view & tab title behavior preserved |
| `autoscape_plan033_privacy_shield_and_live_netrequest` (debug) | 2/2 PASS | Privacy Shield & adblock rules preserved |
| `autoscape_add_autodown` (debug) | 5/5 PASS | HTTPS -> AutoDown single-response handoff preserved |
| `autoscape_webview_new_tab` (debug) | 2/2 PASS | `target=_blank` / `window.open` / scheme blocking preserved |
| `autoscape_webview_probe` (debug) | 5/5 PASS | Pure Gallery zero-WebView, redirects, CJK, HTTPS metadata, menu overlay preserved |
| `autoscape_session_recovery::p013_v04` (release) | Functional PASS | All functional assertions passed (GPU kept, real renderer `ProcessFailed` isolated, retry recovered); only legacy `elapsed <= 10.0` check exceeded (19.612s) |
| `autoscape_session_recovery` (`v01`/`v02`/`v05`) & `autoscape_site_permissions` & `autoscape_windows_browser_mvp` (`v03a`/`v03b`/`v04`) | Pre-existing timing baseline | Unmodified `release\auto-scape.exe` takes ~17.2s to open `app://auto.gallery/` (ACE compile of `app.at`), exceeding legacy hardcoded 6s/8s/9.1s/10s deadlines; `p013_v01`/`v05` passed all functional assertions before `elapsed <= 10.0`. `p008_v01a` asserts `ev["webview_probe"] == Null` while idle snapshot reports `webview_created: false, live_controllers: 0` (pre-existing). |

## Notes
- Worktree path used: `D:\autostack\auto-scape-plan-056` (sibling to `auto-scape` so `../auto-lang` and `../auto-ui` relative Cargo paths resolve with zero manifest changes).
- Isolated build directory `D:\autostack\auto-scape-plan-056\target` used because main `target\debug\auto-scape.exe` was running (PID 41092).
- `Cargo.lock` restored prior to commit so no unrelated dependency lock changes are included.
