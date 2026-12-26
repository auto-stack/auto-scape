# Design 39: In-Page WebView2 Selection Popover & Persistent Highlight Replay

- Status: Approved (PLAN-074)
- Date: 2026-12-26
- Scope: `src/web_clipper.rs`, `src/webview_probe.rs`, `src/browser_shell.rs`, `src/adp.rs`
- Non-goals: Adding new crates to `Cargo.toml`; changing the MCP tool count (must stay at 53); breaking `plan043`, `plan048`, `plan051`, `plan072`, or `plan073` contracts.

## 1. Motivation

PLAN-072 delivered dual-layer ad/banner stripping, rich AutoDown clipping, offline media caching, and `auto-notes` (`notes.fpack/1`) sync. However, highlighting and clipping during live web reading still require opening the clipper drawer or right-click menu, and saved `ClipHighlight` entries are never replayed visually when revisiting the same webpage.

## 2. Architecture

```
WebView2 Live Page
  │
  ├─ Injected Script (Shadow-DOM isolated, nonce-authenticated)
  │    ├─ <style id="__autoscape-hl-style"> (yellow / green / blue / pink <mark.autoscape-hl>)
  │    ├─ Floating Selection Popover (<div id="__autoscape-sel-popover"> with ShadowRoot)
  │    │    - 4 color highlight dots -> { nonce, type: "highlight", color, quote, prefix, suffix, url, title }
  │    │    - 剪藏选区             -> { nonce, type: "clip_selection", quote, selection_html, url, title }
  │    │    - 翻译                 -> { nonce, type: "translate", quote, url, title }
  │    │    - 问 AI                -> { nonce, type: "ask_ai", quote, url, title }
  │    └─ window.__autoscapeReplayHighlights(items)
  │         - Idempotent TreeWalker matching exact quote with prefix/suffix scoring
  │         - Wraps matches in <mark class="autoscape-hl" data-autoscape-hl="..." data-clip-id="...">
  │         - Clicking a highlight offers quick removal -> { nonce, type: "delete_highlight", clip_id, highlight_id }
  │
  ├─ CDP Runtime.bindingCalled ("__autoscapeSelection", validated with expected_nonce)
  │    └─ WebViewOutcome::SelectionPopoverAction
  │         └─ AutoscapeHost::handle_selection_popover_action(...)
  │              - "highlight"        -> add_or_append_selection_highlight (text_quote locator) + page_memory + replay
  │              - "clip_selection"   -> clip_from_html(ClipMode::Selection)
  │              - "translate"        -> handle_context_selection_action("translate", ...)
  │              - "ask_ai"           -> lens_capture + open copilot sidebar
  │              - "delete_highlight" -> clipper.delete_highlight
  │
  └─ Page Load Commit (WebViewOutcome::Committed — initial & in-page)
       └─ AutoscapeHost::replay_highlights_for_tab(tab_id, &url)
            └─ WebViewCommand::ReplayHighlights -> window.__autoscapeReplayHighlights(<json>)
```

## 3. Data & Protocol Contracts

- `normalize_clip_url_for_match(url)` trims whitespace, strips `#fragment`, lowercases scheme/host, and trims redundant trailing `/` on non-root paths.
- `NotesSourceLocator` uses `kind: "text_quote"`, `v: Some(1)`, and `value: JSON { exact, prefix, suffix }` bounded to ≤1024 chars (graceful fallback to truncated quote).
- New ADP query method: `adp.highlights.for_url` returning `{ url, normalized_url, count, highlights }`.
- MCP tool count remains **53**.
