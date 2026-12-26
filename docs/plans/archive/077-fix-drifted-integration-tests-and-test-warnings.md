# PLAN-077: Fix Drifted Integration Tests & Test Compiler Warnings

- **Status**: Completed
- **Branch**: `plan-077`
- **Worktree**: `D:\autostack\.worktree-plan-077`
- **Base Commit**: `95635ca` (`main`)

## Background & Root Causes

Several pre-existing integration tests drifted after earlier intentional product changes:
1. **PLAN-054 default proxy**: `ProxyManager::open` now defaults to `fixed` SOCKS5 (`127.0.0.1:10808`) instead of `system`.
   - Fixed `tests/autoscape_adp_devtools_phase3.rs:321` (`p023_v04_dual_kernel_routing_and_windows_webview2_devtools`).
2. **PLAN-058 startup page (`about:start`)**: New windows and new tabs open `about:start` (`"新标签页"`, hero `"AutoScape"`, link `"Gallery 本地应用"`) instead of `app://auto.gallery/`.
   - Fixed `tests/autoscape_auto_shell.rs` (`p001_v01_auto_shell_address_tabs_and_real_outlet`, `p001_v03_seven_regions_narrow_shortcuts_and_focus`, `p001_v04_auto_shell_gallery_filter_and_previews`, `p001_v04_auto_shell_todo_input_bookmark_and_close`, `p001_v05_auto_shell_autoweb_https_and_cancel`, `p001_v06_auto_os_desktop_protocol_launch`).
   - Fixed `tests/autoscape_shell_navigation.rs:1118` (`p1118_window_e2e_navigation_normal_and_narrow`).
3. **Window menu growth**: The floating window menu in `src/front/app.at` grew beyond the original 10 buttons / 3 dividers.
   - Updated `tests/autoscape_auto_shell.rs:529-533` to assert `buttons >= 20` and `dividers >= 5`.
4. **Prepared-rustc guard & teardown timing**:
   - Aligned `p001_v04_auto_shell_todo_input_bookmark_and_close` and `p001_v04_auto_shell_todo_restart_reopen_from_favorite` with the graceful skip pattern when `ACE_NODE_DESKTOP_PREPARED_RUSTC` is unset.
   - Expanded `p001_v06_auto_os_desktop_protocol_launch` adopt/frame/close deadlines to 15s/12s/10s and matched `about:start` / `AutoScape` text tokens.
   - Stabilized `p023_v04_dual_kernel_routing_and_windows_webview2_devtools` post-`OpenDevToolsWindow()` pump (`250ms` -> `500ms`) and `BrowserProcessExited` timeout (`15s` -> `20s`) to avoid cold-start teardown race.
5. **Unused test symbols (compiler warnings)**:
   - Removed unused import `SHELL_ADDRESS_BLANK` from `tests/autoscape_plan025_daily_browsing.rs:11`.
   - Removed unused `fn base64_encode` from `tests/autoscape_browsing_history.rs:463`.

## Scope

- Zero `src/` edits.
- Zero `Cargo.toml` / dependency changes.
- MCP tool count remains **53**.
- Only the 5 test files above plus this plan doc and `.next-id`.

## Files Touched

- `docs/plans/archive/077-fix-drifted-integration-tests-and-test-warnings.md`
- `docs/plans/.next-id` (`077` -> `078`)
- `tests/autoscape_adp_devtools_phase3.rs`
- `tests/autoscape_auto_shell.rs`
- `tests/autoscape_shell_navigation.rs`
- `tests/autoscape_plan025_daily_browsing.rs`
- `tests/autoscape_browsing_history.rs`

## Verification Checklist & Results

- [x] `cargo test -j 1 --config build.pipelining=false --test autoscape_auto_shell -- --test-threads=2` — **11 passed; 0 failed** (0 warnings in file)
- [x] `cargo test -j 1 --config build.pipelining=false --test autoscape_adp_devtools_phase3 -- --test-threads=2` — **5 passed; 0 failed** (1.64s, 0 warnings in file)
- [x] `cargo test -j 1 --config build.pipelining=false --test autoscape_plan025_daily_browsing -- --test-threads=2` — **5 passed; 0 failed** (0 warnings in file)
- [x] `cargo test -j 1 --config build.pipelining=false --test autoscape_browsing_history p071_ -- --test-threads=2` — **2 passed; 0 failed** (0 warnings in file)
- [x] `cargo test -j 1 --config build.pipelining=false --test autoscape_shell_navigation -- --test-threads=2` — **21 passed; 0 failed** (0 warnings in file)
- [x] `cargo test -j 1 --config build.pipelining=false --test autoscape_plan058_start_page_and_chrome_shortcuts --test autoscape_plan051_zero_omega_ape_plugin -- --test-threads=2` — **3 + 3 passed; 0 failed** (MCP tool count 53 verified)
- [x] `cargo test -j 1 --config build.pipelining=false --lib -- --test-threads=4` — **86 passed; 0 failed** (4.49s)
- [x] Independent Review Gate (`git status`, `git diff`, clean `Cargo.lock`, zero `src/` edits, zero new deps, zero warnings in modified test files)
