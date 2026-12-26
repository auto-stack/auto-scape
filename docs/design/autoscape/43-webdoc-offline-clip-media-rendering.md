# Design 43: Offline Clipped Images & Rich Media Rendering in `WebDoc` VM Mode

- **Plan**: PLAN-079
- **Status**: Implementing

## 1. Root Cause
- `auto_ui_runtime::ui::autodown_render::render_document` currently renders markdown images (`![alt](src)`) inside `View::Rich` text spans instead of `View::Image` widgets (documented in `autodown_render.rs` `renders_inline_image`).
- `WebDocPage` only carried the raw AutoDown `body` string without a local `base_dir` or attached `media_assets`, and `render_single_tab_content` wrapped it in a plain non-scrollable `View::col()`.
- As a result, clipped articles saved with local `assets/...` images and videos under `clips/<clip_id>/assets/` could not display real images or offline video attachment cards inside AutoScape's native VM `WebDoc` tab.

## 2. Design & Security Boundaries
- **Enriched `WebDocPage`**: adds `base_dir: Option<PathBuf>` and `media_assets: Vec<ClipMediaAsset>`. `open_clip_in_tab` populates both from the clip record; remote/reader `WebDocPage`s leave them empty (`None` / `Vec::new()`).
- **Hardened `resolve_webdoc_image_src`**:
  - Allows `svgdoc:` inline SVGs directly.
  - Matches `media_assets` (`ClipMediaKind::Image`) by `original_url` or basename (`assets/<fname>`, `./assets/<fname>`, `<fname>`), verifying the local file exists and has a safe image extension.
  - Blocks uncached `http://` / `https://` URLs (zero unsolicited network fetches in VM rendering; renders a clean offline fallback card with optional `"打开原链接"` button).
  - Blocks `javascript:`, `vbscript:`, `data:text/html`, UNC paths (`\\...`, `//...`), non-image extensions, and path traversal (`..`, root/prefix escaping `base_dir` after canonicalization).
  - Allows verified `file://` URLs and relative local paths strictly contained inside `base_dir`.
- **Code-fence-aware `split_autodown_segments`**:
  - Preserves ```` ``` ```` and `~~~` fenced code blocks verbatim inside `WebDocSegment::AutoDown`.
  - Splits standalone image lines (`![alt](src)`, `![alt](src "title")`, `![alt](<src>)`, `[![alt](src)](href)`) into `WebDocSegment::Image`.
- **Scrollable rich `render_webdoc_view`**:
  - Wraps the document column in `View::scrollable(...).axes(ScrollAxes::Y)` with validated Tailwind styles (`Style::parse_reported` zero unmapped tokens).
  - Renders surrounding AutoDown chunks via `autodown_render::render_document` unchanged.
  - Renders resolved images as `View::Image` cards with alt/title captions and offline metadata (`mime · size`), plus an `"离线媒体附件"` footer listing cached videos and any unreferenced cached images.
