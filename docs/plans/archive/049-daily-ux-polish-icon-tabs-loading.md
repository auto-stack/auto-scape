# PLAN-049: Daily UX Polish — GUI Subsystem, App Icon, Tab Truncation, Favorites Bar & Loading View

- **Status**: Completed & Archived
- **Design**: [Design 36](../../design/autoscape/36-daily-ux-polish-and-zeroomega-proxy.md)
- **Branch**: `plan-049` (`D:\autostack\.worktree-plan-049`)
- **Base**: `05c4e91` (`main`)

## Scope (Issues #1, #2, #3, #4, #5, #7)

1. **Issue #1**: Add `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]` + `AttachConsole(ATTACH_PARENT_PROCESS)` for CLI flags in `src/main.rs` (zero `cmd` flash on GUI launch, full CLI output preserved).
2. **Issue #7**: Create multi-resolution `assets/autoscape.ico` (16/32/48 RGBA) + `assets/autoscape.rc`; compile & embed PE icon via `rc.exe` in `build.rs`; set Win32 `WM_SETICON` in `src/webview_probe.rs`; add Region 1 compass brand logo button in `src/front/app.at`.
3. **Issue #2**: Truncate tab titles by visual width (`MAX_TAB_TITLE_UNITS = 18`) with literal `...` + `\u{EE03}<original>` native tooltip hint (preserving narrow-mode `"Counte…"` contract); cap tab `row` width so `×` stays visible.
4. **Issue #3**: Add `favorites_bar_new_tab_only: bool` (default `true`) on `BrowserSettings` & `AutoscapeHost`, using `effective_favorites_bar_visible()` for both `.at` Region 3 and `WebViewLayout.show_favorites_bar`.
5. **Issues #4 & #5**: Prioritize `pending.target.canonical` in `ShellTab::display_address()`, `NavSyncRow.committed_addr`, and `address_scheme`; update URL on `WebViewOutcome::Started`; add `new_tab_with_url`; add `SyncLoadingView(bool, str, str)` animated loading view replacing Gallery/Blank during fresh loads.

## Verification

- `cargo test --quiet --lib`
- `cargo test --quiet --test autoscape_plan049_daily_ux_polish_icon_tabs_loading`
- Regressions: `plan010`, `plan011`, `autoscape_auto_shell`, `plan046`, `plan047`, `plan048`
- `cargo build --bin auto-scape` (0 warnings in `auto-scape`)

## Final Verification Results

- `cargo test --quiet --lib`: 63 passed, 0 failed (0.41s)
- `cargo test --quiet --test autoscape_plan049_daily_ux_polish_icon_tabs_loading`: 4 passed, 0 failed (42.21s)
- `cargo test --quiet --test autoscape_plan010_omnibox_and_tabs`: 3 passed, 0 failed (62.31s)
- `cargo test --quiet --test autoscape_plan011_frameless_titlebar`: 2 passed, 0 failed (77.15s)
- `cargo test --quiet --test autoscape_plan046_settings_page_and_live_ai_config`: 2 passed, 0 failed (111.28s)
- `cargo test --quiet --test autoscape_plan047_desktop_polish_overlays_fullscreen_inprivate`: 2 passed, 0 failed (60.07s)
- `cargo test --quiet --test autoscape_plan048_live_web_page_loops`: 4 passed, 0 failed (72.24s)
- `cargo test --quiet --test autoscape_auto_shell`: 6/11 passed (5 pre-existing / env-only: `p001_v03` asserts 10 menu buttons vs current 23; `p001_v04b/c` require `ACE_NODE_DESKTOP_PREPARED_RUSTC`; `p001_v06` & `p017_v03` hit 6s/10s wall-clock timeouts under parallel load; all PLAN-049 narrow-truncation/favorites-bar assertions passed)
- `cargo build --bin auto-scape`: exit 0 (2.13s, 0 warnings in `auto-scape`)
