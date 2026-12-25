# Design 37: Evernote-Style Web Clipper, Rich AutoDown & AutoNotes OS Integration

- Status: Approved (PLAN-072)
- Date: 2026-12-26
- Scope: `src/web_clipper.rs`, `src/webview_probe.rs`, `src/browser_shell.rs`, `src/auto_shell.rs`, `src/front/types.at`, `src/front/app.at`, `src/mcp_server.rs`
- Non-goals: Adding new crates to `Cargo.toml`; changing the MCP tool count (must stay at 53); breaking `ClipRecord` / `NotesSyncReceipt` / `page_tools::extract_reader_autodown` backward compatibility.

## 1. Motivation

AutoScape's existing web clipper only captures compact accessibility snapshot text (`ai_snapshot::capture_host_snapshot`), skips ad/banner stripping, emits no rich AutoDown (headings, tables, fenced code, images, videos), does not cache media offline, hardcodes `"scape-local"` as the `auto-notes` credential, and misparses real `notes.fpack/1` nested JSON receipts. Users want an Evernote Chrome extension–class clipping experience backed directly by the `auto-notes` OS capability (`notes.fpack/1`).

## 2. Four-Stage Architecture

```
Live WebView2 Page (or HTML)
        │
        ▼
[1] Dual-Layer Noise Stripping & Scope Selection
    - DOM script (build_clip_extract_script): offscreen clone, computed-style
      hidden/fixed-sticky banner/cookie/popup removal, ad/nav/aside/comment
      stripping, lazy-image unwrap, video iframe whitelist, Readability score
    - Rust HTML sanitizer (extract_clip_autodown): nested-depth stripping of
      noise tags & ad/banner/hidden containers, URL scheme validation
        │
        ▼
[2] Rich AutoDown Conversion & Offline Media Caching
    - # Title, $callout(type: "info", title: "网页剪藏来源"), optional tip note
    - Headings, formatting, fenced code (with lang), pipe tables, blockquotes, lists
    - Inline ![alt](url) images + captions; video poster + $callout(type: "note")
    - Up to 16 local assets cached atomically under clips/<clip_id>/assets/
      (images/posters ≤8 MiB, direct videos ≤20 MiB, 5s timeout, proxy-aware)
    - Rewrites local relative asset links in clip.ad; writes snapshot.md & index.json
        │
        ▼
[3] AutoNotes OS Capability (notes.fpack/1)
    - Discovery: 015_NOTES_DAEMON > NOTES_DAEMON > AUTOSCAPE_NOTES_FP_URL >
      settings URL > http://127.0.0.1:17819; cred: NOTES_FP_CRED
    - GET /api/health unwrapping ≤2 JSON string layers
    - POST /api/entry/v1/source/capture (7-field envelope, frozen 7-key source_json,
      real SHA-256 source_hash, body truncated cleanly ≤15,500 UTF-8 bytes)
    - Dual receipt parser: nested note.note_id ("n-42") / receipt.note_id /
      note.revision AND legacy flat mock integer fields
    - Best-effort POST /api/assets/v1/import (local media + full clip.ad if truncated)
    - Best-effort POST /api/fp/v1/tags (≤10 tags × ≤32 UTF-8 bytes)
    - Offline fallback: v1 Launcher handoff written only on offline/connection errors
    - Desktop activation via crate::app_link::open_app("auto-notes")
    - Upgraded Jade export bundle: note.ad + SHA-256-verified attachments/
        │
        ▼
[4] Evernote-Style Clipper Drawer UI (src/front/types.at + app.at + auto_shell.rs)
    - Shortcut Ctrl+Shift+S
    - AutoNotes online/offline status badge + "打开 AutoNotes"
    - Mode pills: 正文精简 / 整页 / 选区 / 书签
    - Tags & personal note inputs, offline media & auto-sync toggles
    - Scrollable clip list with 预览 / 批注 / 同步 / 导出 / 删 actions
```

## 3. Backward Compatibility & Contracts

- Existing `ClipRecord` and `NotesSyncReceipt` fields stay unchanged; new fields use `#[serde(default)]`.
- `page_tools::extract_reader_autodown` retains its public signature and behavior.
- Existing `clip_save_page` and `clip_sync_notes` MCP tools gain optional parameters; total MCP tools stay at **53**.
- Real `notes.fpack/1` endpoints:
  - `GET /api/health`
  - `POST /api/entry/v1/source/capture`
  - `POST /api/assets/v1/import` (numeric `note_id` without `"n-"`, `source: "scape"`)
  - `POST /api/fp/v1/tags` (`note_id: "n-<id>"`, `expected_revision`, `tags_json`)
