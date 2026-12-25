# Plan 072: Evernote-Style Web Clipper, Rich AutoDown & AutoNotes OS Integration

- Status: Completed
- Branch: `plan-072` (worktree `D:\autostack\.worktree-plan-072`)
- Design: [37-evernote-web-clipper-autodown-and-autonotes-os.md](../../design/autoscape/37-evernote-web-clipper-autodown-and-autonotes-os.md)

## Objectives

1. Dual-layer ad/banner/popup stripping (DOM clone script + Rust HTML sanitizer) with 4 clip modes: `Article`, `FullPage`, `Selection`, `Bookmark`.
2. Rich AutoDown output (headings, callouts, code fences with language, pipe tables, lists, blockquotes, images, videos) plus atomic offline media caching (up to 16 assets, proxy-aware with loopback direct bypass, SHA-256 verified) and upgraded Jade export with `note.ad` and `attachments/`.
3. End-to-end `auto-notes` OS capability (`notes.fpack/1`) integration: env discovery, double-encoded health unwrap, nested+flat receipt parsing, 16 KiB budget truncation with full `clip.ad` import, asset & tag sync, offline-only Launcher handoff fallback, and `open_app("auto-notes")`.
4. Evernote-style clipper drawer UI (`Ctrl+Shift+S`), live WebView2 clip wiring, and enhanced existing MCP `clip_save_page` / `clip_sync_notes` tools (total MCP tools remains **53**).

## Implementation Checklist

- [x] Step 1: Extraction, rich AutoDown & offline media caching in `src/web_clipper.rs` (`ClipMode`, `ClipMediaKind`, `ClipMediaAsset`, `ExtractedWebClip`, `build_clip_extract_script`, `extract_clip_autodown`, `clip_autodown_article`, `delete_clip`, upgraded `export_jade_snapshot`).
- [x] Step 2: `notes.fpack/1` client & host integration (`NotesCapabilityConfig`, `probe_health` double-decode, nested+flat `parse_receipt_response`, `import_asset`, `set_tags`, `prepare_notes_sync_body`, `sync_clip_to_notes_fp_with_options`, `sync_clip_with_offline_fallback`, `probe_notes_capability`, `open_autonotes_app`, `open_clip_in_tab`).
- [x] Step 3: Live WebView2 clip wiring (`ExtractClip` / `ClipExtracted`), host clipper state fields, `toggle_clipper_panel` health probe, MCP `clip_save_page` / `clip_sync_notes` enhancements (53 tools preserved).
- [x] Step 4: Evernote-style drawer UI (`ClipItem` fields, `Ctrl+Shift+S`, new messages & handlers, `ClipperRichSyncRow`, drawer layout with scrollable clip list).
- [x] Step 5: Integration tests in `tests/autoscape_plan072_evernote_web_clipper.rs`.
- [x] Step 6: Verification, independent review gate, archive plan, merge to `main`, clean up worktree, and release build.

## Notable Fix During Verification

- `ProxyManager::open` defaults to `enabled = true` with `socks5://127.0.0.1:10808`, while `reqwest` in `Cargo.toml` does not enable the `socks` feature. Updated `WebClipperStore::clip_autodown_article` to use a direct `.no_proxy()` client for loopback hosts (`localhost`/`127.0.0.1`/`::1`) and fallback, and an optional HTTP/HTTPS proxied client for remote media.

## Verification Results

All run in `D:\autostack\.worktree-plan-072` with `CARGO_TARGET_DIR=D:\autostack\auto-scape\target`:

- `cargo test --quiet --lib` → **80 passed; 0 failed** (5.01s)
- `cargo test --quiet --test autoscape_plan072_evernote_web_clipper` → **4 passed; 0 failed** (60.67s)
- `cargo test --quiet --test autoscape_plan043_web_clipper_and_notes_featurepack` → **2 passed; 0 failed** (5.09s)
- `cargo test --quiet --test autoscape_plan044_autolens_and_hybrid_memory` → **2 passed; 0 failed** (0.02s)
- `cargo test --quiet --test autoscape_plan051_zero_omega_ape_plugin` → **3 passed; 0 failed** (6.09s)
- `cargo test --quiet --test autoscape_plan026_export_bookmarks_reader_tabs` → **3 passed; 0 failed** (7.69s)
- `cargo test --quiet --test autoscape_browsing_history p071_` → **2 passed; 0 failed** (8.40s)

Independent Review Gate:
- `git diff Cargo.toml` empty (0 new dependencies).
- 0 compiler warnings in modified `auto-scape` source and test files (only pre-existing warning at `tests/autoscape_browsing_history.rs:463`).
- 0 temporary `DEBUG`/`eprintln!`/`HACK`/`WORKAROUND` artifacts in diff.
- Exact MCP tool count verified at **53**.
