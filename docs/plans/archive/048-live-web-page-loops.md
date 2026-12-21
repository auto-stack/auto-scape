# PLAN-048: Live Web Page Loops (网页活体闭环)

- **Status**: Completed & Archived
- **Branch**: `plan-048` (`D:\autostack\.worktree-plan-048`)
- **Base**: `4e0e7c8` (`main`)
- **Depends on**: PLAN-041 (Credential Autofill), PLAN-043 (Web Clipper), PLAN-044 (AutoLens & Hybrid Memory), PLAN-046 (Settings & Live AI Config), PLAN-047 (Desktop Polish & InPrivate)

## Goals

Close the three remaining "live web page" feedback loops inside AutoScape:

1. **WebView2 Selection Right-Click Context Menu**:
   - When text is selected on a WebView2 page, inject 3 custom menu items in `ContextMenuRequestedEventHandler`:
     - `划词翻译 (AutoScape)` (`action = "translate"`)
     - `高亮批注并剪藏 (AutoScape)` (`action = "clip_highlight"`)
     - `AutoLens 采集选区 (AutoScape)` (`action = "lens_capture"`)
   - Route through `WebViewOutcome::ContextSelectionAction` -> `AutoscapeHost::handle_context_selection_action(...)` respecting InPrivate zero-memory isolation (also hardening `translate_selection_and_save` so `self.in_private` suppresses memory persistence on both remote and offline branches).

2. **Login Form Auto-Detection & Autofill / Save-Prompt Loop**:
   - On `NavigationCompleted` success for `http://` / `https://` pages, run `credential_vault::build_login_form_probe_script()` asynchronously (counts visible password/OTP inputs without reading secret values).
   - Emit `WebViewOutcome::LoginFormDetected { tab_id, origin, password_inputs, otp_inputs }` -> `AutoscapeHost::on_login_form_detected(...)`.
   - Surface a compact, non-intrusive status-bar prompt pill in `src/front/app.at` (`SyncLoginPrompt(bool, str, int, bool)`, `LoginPromptFill`, `LoginPromptDismiss`) with zero WebView2 Z-order clipping and zero changes to existing `.at` message arities.

3. **Wire `settings.ai.embedding_url` into Hybrid Vector Memory**:
   - Upgrade `EmbeddingProviderConfig::try_remote_embed` (`src/hybrid_memory.rs`) to use existing `reqwest::blocking::Client` supporting both `http://` and `https://` OpenAI-compatible `/v1/embeddings` endpoints, with graceful fallback to `LocalSemanticEmbedder` (128-dim).
   - Store `embedding_config: Option<EmbeddingProviderConfig>` and `last_embedding_backend: &'static str` on `PageMemoryIndex`, handling dimension mismatch safely against legacy 128-dim cached docs during `search_hybrid`.
   - Wire `AutoscapeHost::apply_settings_runtime` to push `settings.ai.{embedding_url, embedding_model, api_key, timeout_ms}` into `self.page_memory`.

4. **MCP Tool (`page_live_action`)**:
   - Add tool #51 `page_live_action` covering selection actions, login prompt status/fill/dismiss, and redacted embedding status (zero secret leakage).

## Verification Plan

- `tests/autoscape_plan048_live_web_page_loops.rs`:
  1. Selection actions (`translate`, `clip_highlight`, `lens_capture`) and InPrivate isolation.
  2. Login form detection -> `.at` UI sync -> `LoginPromptFill` exact-origin autofill (redacted audit) & `LoginPromptDismiss`.
  3. Local mock `/v1/embeddings` server -> remote embedding backend, legacy 128-dim doc safety, unreachable fallback.
  4. MCP `tools/list` (51 tools) & `page_live_action` redaction checks.
- Regression suite: `--lib`, `plan047`, `plan046`, `plan044`, `plan041`, `plan025`, `plan010`, and `cargo build --bin auto-scape` with **0 warnings in `auto-scape`**.

## Final Verification Results

- `cargo test --quiet --lib`: 63 passed, 0 failed (0.41s)
- `cargo test --quiet --test autoscape_plan048_live_web_page_loops`: 4 passed, 0 failed (35.28s)
- `cargo test --quiet --test autoscape_plan047_desktop_polish_overlays_fullscreen_inprivate`: 2 passed, 0 failed (37.58s)
- `cargo test --quiet --test autoscape_plan046_settings_page_and_live_ai_config`: 2 passed, 0 failed (42.09s)
- `cargo test --quiet --test autoscape_plan044_autolens_and_hybrid_memory`: 2 passed, 0 failed (0.02s)
- `cargo test --quiet --test autoscape_plan041_credential_autofill_ui`: 2 passed, 0 failed (35.92s)
- `cargo test --quiet --test autoscape_plan025_daily_browsing -- --test-threads=1`: 5 passed, 0 failed (37.79s)
- `cargo test --quiet --test autoscape_plan010_omnibox_and_tabs`: 3 passed, 0 failed (41.98s)
- `cargo build --bin auto-scape`: exit 0 (0.73s, 0 warnings in `auto-scape`)
