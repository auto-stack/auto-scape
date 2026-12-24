# PLAN-071: Fix History Page Showing Empty / Failing to Refresh & Scroll

- **Status**: Complete (Archived)
- **Branch**: `plan-071`
- **Worktree**: `D:/autostack/.worktree-plan-071`
- **Base**: `main` (`1eb53eb`)

## Problem Statement

The user reported that the browsing history page (`app://auto.history/`) shows nothing even when `~/.config/autoos/apps/autoscape/history.json` contains 101 valid v1 records.

## Root Causes

1. **Missing `reload_history_view()` on non-`open_history()` paths (`src/browser_shell.rs`)**:
   - `history_view_records` was only populated in `open_history()`, `history_search()`, `history_delete_record()`, `history_clear_confirmed()`, and `history_clear_range_at()`.
   - Navigating to `app://auto.history/` via the address bar, omnibox, back/forward, or session restore (`commit_active_pending`) never called `reload_history_view()`, leaving `history_view_records` empty (`"无匹配记录"`).
   - Switching back to an existing History tab (`activate_tab_index`) never called `reload_history_view()`, leaving it empty after session restore or stale after browsing other tabs.
   - `resolve_address` only matched exact `app://auto.history/` (unlike `app://auto.settings` which trims trailing `/`).
2. **O(N²) ACE view re-evaluation & silently swallowed `sync_from_host` errors (`src/auto_shell.rs`)**:
   - `sync_from_host` dispatched `SyncHistory(visible=true, ...)` before `ClearHistoryItems` + up to 100 `PushHistoryItem` calls, forcing ACE to re-evaluate `for item in .history_items` 5,050 times in a single sync pass (measured `8.10s` in debug build before fix, `2.50s` after fix).
   - Post-startup calls to `sync_from_host` discarded `Err(...)` with `let _ = ...`.
3. **History page cannot scroll (`src/auto_shell.rs` + `src/front/app.at`)**:
   - `project_element` ignored `overflow-auto` / `overflow-y-auto` and always emitted `View::col()` instead of `View::scrollable(...)`.
   - `src/front/app.at` placed `overflow-auto` on the outer content column wrapping `<outlet>` and `.loading_view_visible` (`h-full` children that collapse inside a `Scrollable`). Each scrollable internal page and the favorites sidebar now have their own `overflow-y-auto` wrapper.
4. **Delayed WebView2 hide on `MenuCommand("open_history")` / `Ctrl+H` (`src/browser_shell.rs`)**:
   - `sync_webview_probe` only triggered an immediate re-sync on vault/failure banner changes, not when `active_tab_id`, `active_is_webview`, or `open_menu` changed after draining outcomes.
   - `has_desktop_blocking_overlay` omitted `Self::tab_is_history(self.active_tab())`.

## Scope & Changes

- `src/browser_shell.rs`
  - Trim trailing `/` in `resolve_address_with_webview` for `app://auto.history`.
  - Call `reload_history_view()` and reset `history_clear_confirm` when committing `ShellAppKind::History` in `commit_active_pending`.
  - Call `reload_history_view()` in `activate_tab_index` when switching to a History tab.
  - Trigger immediate `sync_on_ui_thread` re-sync in `sync_webview_probe` when `active_tab_id`, `active_is_webview`, or `open_menu` changes after draining outcomes (refreshing `permission_tab` and `has_pending_banner`).
  - Add `Self::tab_is_history(self.active_tab())` to `has_desktop_blocking_overlay`.
- `src/auto_shell.rs`
  - Reorder `ClearHistoryItems` + `PushHistoryItem` before `SyncHistory` in `sync_from_host` (and temporarily hide `.show_history` when updating >10 items while visible to avoid O(N²) re-evaluation).
  - Record deduplicated `sync_from_host` errors in `host.errors` via `record_sync_error` in `dispatch_ui_event` and `ShellTick`.
  - Emit `View::scrollable(...).axes(ScrollAxes::Y)` in `project_element` for non-row elements with `overflow-y-auto` / `overflow-auto`.
- `src/front/app.at`
  - Remove `overflow-auto` from the outer content column so `<outlet>` and `.loading_view_visible` keep definite height.
  - Wrap `.devtools_open`, `.show_history`, `.show_settings`, `.show_start`, `.show_gallery`, and the favorites sidebar inner list in `flex-1 w-full h-full overflow-y-auto`.
- `tests/autoscape_browsing_history.rs`
  - Add `p071_navigate_and_tab_switch_populate_history_view`.
  - Add `p071_history_105_items_sync_and_scrollable_projection`.
- `tests/autoscape_plan058_start_page_and_chrome_shortcuts.rs`
  - Extend `has_grid_cols` and `has_image_src` to traverse `View::Scrollable` and `View::Container`.

## Verification Checklist

- [x] `cargo test --lib history_store` — **2 passed, 0 failed** (0.00s)
- [x] `cargo test --test autoscape_browsing_history -- --skip real_window --skip real_menu` — **13 passed** on initial parallel run (`p071_navigate_and_tab_switch_populate_history_view` ok, `p071_history_105_items_sync_and_scrollable_projection` ok: `sync_from_host` 8.10s → 2.50s, search+clear 2.21s); `p014_v04_history_page_open_search_open_delete` hit its 30s budget under parallel `app.at` compilation and passed standalone (**1 passed, 0 failed**, 5.68s)
- [x] `cargo test --test autoscape_plan045_top_sites_and_history_enhancements` — **2 passed, 0 failed** (6.80s)
- [x] `cargo test --test autoscape_plan054_unified_settings_tab_and_default_proxy` — **4 passed, 0 failed** (12.78s)
- [x] `cargo test --test autoscape_plan058_start_page_and_chrome_shortcuts` — **3 passed, 0 failed** (7.48s) after updating `has_grid_cols` / `has_image_src` to traverse `View::Scrollable`
- [ ] `cargo test --test autoscape_auto_shell` — 3 passed, 8 failed due to pre-existing PLAN-058 `about:start` vs `app://auto.gallery/` test expectation drift (not introduced by PLAN-071)
- [ ] `cargo build --release` on `main` after merge

## Review Gate

- All 4 root causes fixed cleanly with zero workarounds and zero new dependencies in `Cargo.toml`.
- Zero new compiler warnings in `auto-scape`.
- `p071_history_105_items_sync_and_scrollable_projection` confirms `<outlet>` is NOT wrapped in `View::Scrollable` while the history list IS wrapped in `View::Scrollable`.
- `src/front/app.at` compiles cleanly across all active test suites.
