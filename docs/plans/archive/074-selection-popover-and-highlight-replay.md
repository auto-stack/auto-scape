# Plan 074: In-Page WebView2 Selection Popover & Persistent Highlight Replay

- Status: Completed
- Branch: `plan-074` (worktree `D:\autostack\.worktree-plan-074`)
- Design: [39-selection-popover-and-highlight-replay.md](../../design/autoscape/39-selection-popover-and-highlight-replay.md)

## Objectives

1. Add URL-normalized highlight lookup, `text_quote` prefix/suffix locator persistence, and Shadow-DOM-isolated selection popover + `TreeWalker` highlight replay JS bridge in `src/web_clipper.rs`.
2. Register nonce-authenticated `__autoscapeSelection` CDP binding alongside `__autoscapeVault` in `src/webview_probe.rs` and wire `ReplayHighlights` + `SelectionPopoverAction` into `src/browser_shell.rs` and `adp.highlights.for_url` in `src/adp.rs`.
3. Replay persisted highlights automatically on both initial and in-page `WebViewOutcome::Committed` navigations and after adding a new highlight.
4. Keep MCP tool count at **53** and zero new `Cargo.toml` dependencies.

## Implementation Checklist

- [x] Step 1: `normalize_clip_url_for_match`, `HighlightReplayItem`, `highlights_for_url`, `add_or_append_selection_highlight`, `build_selection_popover_bridge_script`, `build_highlight_replay_script` in `src/web_clipper.rs`.
- [x] Step 2: `__autoscapeSelection` binding, `WebViewCommand::ReplayHighlights`, `WebViewOutcome::SelectionPopoverAction`, `replay_highlights_for_tab`, `handle_selection_popover_action`, and `adp.highlights.for_url`.
- [x] Step 3: Integration tests in `tests/autoscape_plan074_selection_popover_and_highlight_replay.rs`.
- [x] Step 4: Verify suite, independent review gate, archive plan, merge to `main`, clean up worktree, and rebuild release binary.

## Verification Results

All run in `D:\autostack\.worktree-plan-074` with `CARGO_TARGET_DIR=D:\autostack\auto-scape\target`, `CARGO_INCREMENTAL=0`, and `-- --test-threads=4`:

- `cargo test --quiet --lib` → **82 passed; 0 failed** (9.85s)
- `cargo test --quiet --test autoscape_plan074_selection_popover_and_highlight_replay` → **4 passed; 0 failed** (0.07s)
- `cargo test --quiet --test autoscape_plan072_evernote_web_clipper` → **4 passed; 0 failed** (14.44s)
- `cargo test --quiet --test autoscape_plan073_devtools_ts_and_auto_console` → **4 passed; 0 failed** (16.30s)
- `cargo test --quiet --test autoscape_plan043_web_clipper_and_notes_featurepack` → **2 passed; 0 failed** (10.43s)
- `cargo test --quiet --test autoscape_plan048_live_web_page_loops` → **4 passed; 0 failed** (11.82s)
- `cargo test --quiet --test autoscape_plan051_zero_omega_ape_plugin` → **3 passed; 0 failed** (8.44s)

Independent Review Gate:
- `Cargo.toml` unchanged and `Cargo.lock` restored on `plan-074` (0 new dependencies, 0 lockfile drift).
- 0 compiler warnings in `auto-scape` (removed unused `tab_id` from `DeferredComAction::ReplayHighlights`).
- 0 debug/workaround leftovers in diff.
- Exact MCP tool count verified at **53**.
