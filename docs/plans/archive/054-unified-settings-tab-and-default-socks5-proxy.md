# PLAN-054: Unified Settings Tab (Chrome-Style) & Default SOCKS5 127.0.0.1:10808 Proxy

**Status**: Completed
**Date**: 2026-12-22
**Branch**: `plan-054` (worktree `D:\autostack\.worktree-plan-054`)

## Problem Statement

1. **Working proxy combination not default**: The verified working proxy (`socks5://127.0.0.1:10808`, bypass `localhost, 127.0.0.1`) is only in the user's local `proxy.json`; fresh runs and ZeroOmega's default `"proxy"` profile still fall back to `System` / port `1080` and UI default `127.0.0.1:7890`.
2. **Full-screen overlays hide loading pages**: Opening Proxy, Extensions, Browsing Data, or Site Permissions used `modal_overlay_open` full-screen overlays instead of dedicated tabs. Typing a URL (e.g. `google.com`) loaded the webpage silently behind the overlay with no visible feedback until the user hunted for the small "关闭" button.

## Changes (Option 1 — Pure Chrome Unified Paradigm)

1. **Default SOCKS5 `127.0.0.1:10808` (`src/proxy_manager.rs`, `src/zero_omega.rs`, `src/front/app.at`)**:
   - Add `DEFAULT_PROXY_HOST`, `DEFAULT_PROXY_PORT`, `DEFAULT_PROXY_HOST_PORT`, and `default_proxy_config()`.
   - Switch `ProxyManager::open` missing/corrupt/invalid fallbacks to `default_proxy_config()`.
   - Switch ZeroOmega's default `"proxy"` profile to global SOCKS5 `127.0.0.1:10808`.
   - Add `"default"` mode in `AutoscapeHost::apply_builtin_proxy_mode` and a one-click **"默认代理 (SOCKS5 127.0.0.1:10808)"** button in Settings → 网络与代理.
   - Update UI default `proxy_input` / placeholder to `127.0.0.1:10808` and `proxy_badge` default to `代理: SOCKS5`.
2. **Unified Settings Tab (`src/browser_shell.rs`)**:
   - Add section address aliases (`app://auto.settings/proxy`, `app://auto.settings/extensions`, `app://auto.extensions/`, `app://auto.settings/privacy`, `app://auto.settings/permissions`) resolving to `ShellAppKind::Settings`.
   - Replace legacy overlay flags (`proxy_panel_open`, `extensions_panel_open`, `browsing_panel`, `site_permission_panel`) with single `settings_section: String` (`general | proxy | extensions | privacy | permissions`).
   - Route `open_settings`, `open_proxy_panel`, `open_extensions_panel`, `open_browsing_data`, `open_site_permissions` into the single dedicated `app://auto.settings/` tab (reusing it if already open).
   - Remove proxy/extensions/browsing/site_permissions from `modal_overlay_open` so navigating in the address bar immediately leaves Settings and renders the target page in the foreground.
3. **AutoUI Bridge & View (`src/auto_shell.rs`, `src/front/app.at`)**:
   - Sync `settings_section` via `SyncSettingsSection(str)` and handle `SelectSettingsSection(str)`.
   - Remove the 4 standalone full-screen overlay view branches in `src/front/app.at` and place all 5 sections inside `else if .show_settings` with a Chrome-style section tab strip.
4. **Tests**:
   - Update legacy default-proxy expectations in `autoscape_ape_proxy_phase2.rs`, `autoscape_plan050_builtin_proxy_https_socks5_and_toggle.rs`, `autoscape_plan051_zero_omega_ape_plugin.rs`.
   - Add `tests/autoscape_plan054_unified_settings_tab_and_default_proxy.rs`.

## Verification Results

- `cargo test --lib`: **passed** (0 warnings in `auto-scape`)
- `cargo test --test autoscape_plan054_unified_settings_tab_and_default_proxy`: **4 passed; 0 failed**
- `cargo test --test autoscape_plan053_status_bar_and_proxy_autodetect`: **4 passed; 0 failed**
- `cargo test --test autoscape_plan052_proxy_hot_switch_and_socks5_args`: **2 passed; 0 failed**
- `cargo test --test autoscape_plan051_zero_omega_ape_plugin`: **3 passed; 0 failed**
- `cargo test --test autoscape_plan050_builtin_proxy_https_socks5_and_toggle`: **2 passed; 0 failed**
- `cargo test --test autoscape_plan046_settings_page_and_live_ai_config`: **2 passed; 0 failed**
- `cargo test --test autoscape_plan025_daily_browsing`: **5 passed; 0 failed**
- `cargo test --test autoscape_ape_proxy_phase2`: **4 passed; 0 failed**
- `cargo test --test autoscape_browsing_data p019_v03_`: **4 passed; 0 failed** (assertions updated to check specifically that no `WebViewCommand::ClearBrowsingData` reaches the engine, avoiding false positives from `CancelSitePermissions` on tab switch).
- Also fixed `activate_tab_index` in `src/browser_shell.rs` so switching tabs away from Settings no longer calls `close_site_permissions()` before updating `self.active` (prevents out-of-bounds panic on tab close and accidental Settings tab closure on tab switch).
- Also updated `src/auto_shell.rs` so navigating to a non-Settings URL from a Settings tab immediately displays the dynamic loading view instead of leaving Settings visible during load.
