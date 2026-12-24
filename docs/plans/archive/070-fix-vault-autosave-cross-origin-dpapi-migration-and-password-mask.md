# PLAN-070: Fix Chrome-Style Vault Auto-Save Across Cross-Origin Navigations, Legacy Vault DPAPI Auto-Upgrade, Instant Banner Reveal & Masked Password Inputs

- **Status**: Complete (Archived)
- **Branch**: `plan-070`
- **Worktree**: `D:/autostack/.worktree-plan-070`
- **Base**: `main` (`cd0bd71`)

## Problem Statement

After PLAN-069, the user reported that on `https://shop.v2ss.bid/users/clientarea.php`, AutoScape still appeared to require manually entering plaintext passwords into the vault rather than Chrome-style post-submit auto-save.

## Root Causes

1. **Legacy `vault.enc.json` without `vault.dpapi.key`**: The user's config directory already contained `vault.enc.json` (created before DPAPI support) with no `vault.dpapi.key`. As a result, `try_auto_unlock_dpapi` returned `None`, `vault_save_requires_master_password()` returned `true`, and unlocking a legacy vault never upgraded it to DPAPI auto-unlock.
2. **Unmasked password inputs**: `src/auto_shell.rs::project_element` never forwarded `password: true` or `type: "password"` to `View::input(...).password()`, and `src/front/app.at` omitted password masking on `vault_save_master_input`, `vault_master_input`, and `vault_new_pass`.
3. **Cross-origin CDP `Runtime.addBinding` race**: `install_vault_bridge` only sent `Runtime.addBinding` once fire-and-forget; `DOMContentLoaded` did not re-ensure the bridge, and `NavigationCompleted` re-ran `ExecuteScript` without re-calling `Runtime.enable` + `Runtime.addBinding`. In addition, `emitLoginSubmit` updated its 1500ms dedup state even when `send()` returned `false`.
4. **Delayed top banner reveal**: `AutoscapeHost::sync_webview_probe` applied `WebViewLayout` before draining `WebViewOutcome::CredentialSubmitCaptured`, leaving `AutoScapeWebViewHost` covering the 38 DIP banner until a subsequent tick.

## Scope & Changes

- `src/credential_vault.rs`
  - Only record `lastSubmitSig`/`lastSubmitTs` in `emitLoginSubmit` when `send(...)` returns `true`.
  - Broaden click heuristic for default `<button>` (no `type` attribute) inside a form with a visible password input and `continue|next|下一步` button text.
  - Add `CredentialVault::seal_current_passphrase_to_dpapi(&mut self)`.
  - Add `CredentialVault::archive_legacy_and_create_dpapi(vault_path)`.
- `src/webview_probe.rs`
  - Add `ensure_vault_bridge_for_current_document(webview, nonce)`.
  - Register the vault bridge script via `AddScriptToExecuteOnDocumentCreated` alongside CDP `Page.addScriptToEvaluateOnNewDocument` (if handler is available in `webview2_com`).
  - Re-ensure the vault bridge in both `DOMContentLoaded` and `NavigationCompleted`.
- `src/browser_shell.rs`
  - Auto-upgrade unlocked legacy vaults to DPAPI in `vault_unlock` (outside InPrivate).
  - Add `vault_reset_to_dpapi_and_save` (archives legacy vault to `vault.enc.json.legacy-<secs>.bak`, creates fresh DPAPI vault, immediately saves pending submission if any).
  - Re-sync `WebViewLayout` immediately in `sync_webview_probe` when drained outcomes toggle `has_vault_banner` or `has_failure_banner`.
- `src/auto_shell.rs` & `src/front/app.at`
  - Forward `password: true` / `type: "password"` to `View::input(...).password()` in `project_element`.
  - Wire `VaultResetDpapi` -> `vault_reset_dpapi`.
  - Mask `vault_save_master_input`, `vault_master_input`, and `vault_new_pass`.
  - Style the save banner with `bg-accent` tint and add 1-click `改用自动保存` button for legacy vaults.
- `tests/autoscape_plan068_vault_autosave_and_picker.rs`
  - Test password masking projection for all 3 vault inputs.
  - Test legacy vault DPAPI auto-upgrade and 1-click archive+reset+save.
  - Add real WebView2 E2E test for cross-origin navigation (`127.0.0.1` -> `localhost`) + POST + 302 redirect login form capture (mirroring `shop.v2ss.bid`).

## Security Invariants

- `SetAreHostObjectsAllowed(false)` and `SetIsWebMessageEnabled(false)` stay `false`.
- Plaintext passwords never appear in `state.report`, `vault_status`, `autofill_audit`, or picker DOM.
- Legacy `vault.enc.json` is never deleted (renamed to `.legacy-<secs>.bak`).
- MCP tool count remains 53; zero new dependencies in `Cargo.toml`.

## Verification Checklist

- [x] `cargo test --lib` — **80 passed, 0 failed** (3.55s)
- [x] `cargo test --test autoscape_plan068_vault_autosave_and_picker -- --test-threads=1` — **5 passed, 0 failed** (161.50s; includes `plan070_password_inputs_are_masked_in_projected_view`, `plan070_legacy_vault_dpapi_auto_upgrade_and_one_click_reset`, and real WebView2 `plan070_cross_origin_post_redirect_submit_capture_e2e`)
- [x] `cargo test --test autoscape_plan048_live_web_page_loops` — **4 passed, 0 failed** (5.18s)
- [x] `cargo test --test autoscape_plan041_credential_autofill_ui` — **2 passed, 0 failed** (6.10s)
- [x] `cargo test --test autoscape_plan051_zero_omega_ape_plugin` — **3 passed, 0 failed** (5.04s, 53 MCP tools unchanged)
- [x] `cargo test --test autoscape_webview_probe` — **5 passed, 0 failed** (41.99s)

## Review Gate

- All 4 root causes fixed cleanly with zero workarounds and zero new dependencies in `Cargo.toml`.
- Zero plaintext password leakage into `state.report`, `vault_status`, `autofill_audit`, or picker DOM.
- `SetAreHostObjectsAllowed(false)` and `SetIsWebMessageEnabled(false)` preserved.
- Legacy `vault.enc.json` is never deleted (renamed to `vault.enc.json.legacy-<secs>.bak`).
- Zero new compiler warnings in `auto-scape`.
