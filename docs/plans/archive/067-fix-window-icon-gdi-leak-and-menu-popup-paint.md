# PLAN-067: Fix Catastrophic Window-Icon GDI/USER Handle Leak & Menu Popup Paint/Z-Order

- **Status**: Done (Archived)
- **Branch**: `plan-067` (merged to `main`)

## Root Cause
In `src/webview_probe.rs`:
1. `sync_on_ui_thread` calls `ensure_frameless_titlebar(hwnd, options.desktop_mode)` on every tick.
2. Inside `ensure_frameless_titlebar`, `apply_window_icon(hwnd)` ran before the `if FRAMELESS_HOST_HWND.load(Ordering::Acquire) == raw { return; }` guard.
3. Every call allocated 2 new Win32 `HICON` handles via `CreateIconFromResourceEx` without ever calling `DestroyIcon`, leaking ~6 GDI + 2 USER handles per tick (fresh instance hit 490 GDI / 198 USER handles in 2s). Once Windows' 10,000 GDI quota is exhausted, `menu_popup_wnd_proc` GDI calls and `DefWindowProcW`'s `WM_NCPAINT` silently fail, rendering `AutoScapeMenu` over webpages as a solid white blank rectangle (while hit-testing still works).

Secondary fixes in `sync_menu_popup`:
1. Call `UpdateWindow(popup_hwnd)` immediately after showing / invalidating so the first frame paints synchronously without a 170–300ms blank delay.
2. Track `host_raised` (`wv_host.is_some() && host_visible && host_needs_update`) so `sync_menu_popup` re-raises `AutoScapeMenu` above `AutoScapeWebViewHost` when the host HWND was just moved to `HWND_TOP`.

## Checklist & Independent Review
- [x] Guard `apply_window_icon(hwnd)` with `WINDOW_ICON_HOST_HWND` and track/destroy `WINDOW_ICON_BIG` & `WINDOW_ICON_SMALL` in `apply_window_icon` and `cleanup_window_icons` (called from `uninstall_frameless_titlebar`).
- [x] Add `host_raised: bool` to `menu_popup_needs_update` and `sync_menu_popup`, call `UpdateWindow(popup_hwnd)` on `needs_pos`/`needs_repaint`, and pass `host_raised` from `apply_layout_outside_borrow`.
- [x] Update unit test `p060_menu_popup_dirty_check_and_synced_rows` with assertions for `host_raised` and `should_apply_window_icon`.
- [x] Add regression integration test `tests/autoscape_plan067_gdi_leak_and_menu_paint.rs`.
- [x] Zero workarounds or new external crates/features; zero compiler warnings in `auto-scape`.

## Verification Results
- `cargo test --lib`: **78 passed; 0 failed** (3.03s), including `p060_menu_popup_dirty_check_and_synced_rows`.
- `cargo test --test autoscape_plan067_gdi_leak_and_menu_paint -- --nocapture`: **1 passed; 0 failed** (7.30s) — `plan067: non_white=20314 gdi=22->26 user=43->43` (flat, synchronous paint with `GetUpdateRect == 0`).
- `cargo test --test autoscape_windows_browser_mvp`: **7 passed; 0 failed** (70.41s).
- `cargo test -q --test autoscape_browsing_history -- p014_v04_real_menu_click_opens_history`: **1 passed; 0 failed** (11.44s; initial run exited 9 under back-to-back load, clean rerun passed).
- `cargo build --bin auto-scape`: succeeded in 0.71s with 0 warnings in `auto-scape`.
- Release rebuild deferred because user's `auto-scape.exe` (PID 29436) was running during execution.
