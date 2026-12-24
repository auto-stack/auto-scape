# PLAN-068: Chrome-Style Vault Auto-Save Password Prompt & In-Page Username Picker Autofill

- **Status**: Done (Archived)
- **Branch**: `plan-068` (merged to `main`)

## Checklist & Independent Review
- [x] Extend `src/credential_vault.rs` (`PendingCredentialSave` zeroized on `Drop`, `has_vault_file`, `find_by_origin_and_username`, improved autofill username selector, `build_vault_document_bridge_script`, `build_vault_picker_update_script`, unit tests).
- [x] Add private CDP `Runtime.addBinding` + `Page.addScriptToEvaluateOnNewDocument` vault bridge in `src/webview_probe.rs` (keeping `IsWebMessageEnabled == false` & `AreHostObjectsAllowed == false`), `WebViewCommand::{ExecuteVaultScript, SyncVaultPicker}`, `WebViewOutcome::{CredentialSubmitCaptured, VaultPickCredential, VaultUnlockRequested}`, `WebViewLayout::has_vault_banner` (`+38 DIP`), and dismiss open menu on WebView2 `GotFocus`.
- [x] Wire `AutoscapeHost` auto-save & picker logic in `src/browser_shell.rs` (fixing `vault_autofill_active_tab` to use `ExecuteVaultScript`, surviving post-login redirects, skipping InPrivate & identical creds).
- [x] Move vault/login prompt out of the clipped status bar into a dedicated top infobar banner in `src/front/app.at` & `src/auto_shell.rs`, with inline master-password unlock & save and `onenter: .VaultUnlock`.
- [x] Add `tests/autoscape_plan068_vault_autosave_and_picker.rs` (CPU state machine + real WebView2 E2E test).
- [x] Zero workarounds, zero new external crates/features, MCP tool count unchanged (53), zero compiler warnings in `auto-scape`, zero plaintext password leakage in `state.report`, `vault_status`, `autofill_audit`, or picker payloads.

## Verification Results
- `cargo test --lib`: **79 passed; 0 failed** (2.87s), including `credential_vault::tests::plan068_find_by_origin_username_and_bridge_scripts`.
- `cargo test --test autoscape_plan068_vault_autosave_and_picker -- --nocapture`: **2 passed; 0 failed** (13.25s) — real WebView2 captured submit via CDP bridge with `web_message_enabled == false`, rendered Shadow DOM username picker with zero passwords in DOM, and populated both username & password via `ExecuteVaultScript`.
- `cargo test --test autoscape_plan048_live_web_page_loops`: **4 passed; 0 failed** (4.79s).
- `cargo test --test autoscape_plan051_zero_omega_ape_plugin`: **3 passed; 0 failed** (5.44s, 53 MCP tools intact).
- `cargo test --test autoscape_webview_probe`: **5 passed; 0 failed** (38.78s).
- `cargo test --test autoscape_windows_browser_mvp`: **7 passed; 0 failed** (73.07s).
- `cargo build --bin auto-scape`: succeeded in 0.69s with 0 warnings in `auto-scape`.
