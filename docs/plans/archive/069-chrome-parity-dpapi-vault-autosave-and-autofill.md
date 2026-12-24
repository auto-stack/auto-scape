# PLAN-069: Chrome-Parity Password Save & Autofill UX (Windows DPAPI Auto-Key + Post-Submit-Only Save Banner)

- **Status**: Done (Archived)
- **Branch**: `plan-069` (merged to `main`)

## Checklist & Independent Review
- [x] Add Windows DPAPI auto-key (`CryptProtectData`/`CryptUnprotectData`, `vault.dpapi.key`) and improved bridge capture/picker in `src/credential_vault.rs` + unit test `plan069_dpapi_seal_unseal_and_auto_unlock`.
- [x] Wire seamless DPAPI auto-unlock on startup, InPrivate lock guard, `vault_save_requires_master_password()`, 1-click `vault_confirm_pending_save`, and post-submit-only `has_vault_banner` in `src/browser_shell.rs`.
- [x] Update `VaultSaveSyncRow.locked` in `src/auto_shell.rs` and remove pre-login top banner in `src/front/app.at` (keeping `LoginPrompt*` handlers for `plan048`/MCP compatibility).
- [x] Update `tests/autoscape_plan068_vault_autosave_and_picker.rs` to verify 1-click DPAPI save, restart auto-unlock, update-in-place, InPrivate isolation, and legacy manual-master-password vault fallback.
- [x] Zero workarounds, zero new external crates/features, MCP tool count unchanged (53), zero compiler warnings in `auto-scape`.

## Verification Results
- `cargo test --lib`: **80 passed; 0 failed** (2.97s), including `credential_vault::tests::plan069_dpapi_seal_unseal_and_auto_unlock`.
- `cargo test --test autoscape_plan068_vault_autosave_and_picker -- --nocapture`: **2 passed; 0 failed** (40.12s).
- `cargo test --test autoscape_plan041_credential_autofill_ui`: **2 passed; 0 failed** (5.76s).
- `cargo test --test autoscape_plan048_live_web_page_loops`: **4 passed; 0 failed** (5.06s).
- `cargo test --test autoscape_plan051_zero_omega_ape_plugin`: **3 passed; 0 failed** (4.69s, 53 MCP tools intact).
- `cargo test --test autoscape_webview_probe`: **5 passed; 0 failed** (34.96s).
- `cargo build --bin auto-scape`: succeeded in 0.70s with 0 warnings in `auto-scape`.
