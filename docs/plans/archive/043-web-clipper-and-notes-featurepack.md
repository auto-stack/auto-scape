# PLAN-043: 离线剪藏批注与 AutoNotes FeaturePack (`notes.fpack/1`) 桥接

> 状态：done · 归属：Design 35 · 工作树：`D:\autostack\.worktree-plan-043` (`plan-043`)

## 目标

实现本地永久离线网页剪藏与划词高亮批注存储，并严格对接 `auto-notes` 的 `notes.fpack/1` 契约：
1. `src/web_clipper.rs`：
   - `WebClipperStore`（`<config_root>/clips/index.json` + `<config_root>/clips/<clip_id>/snapshot.md` 原子写入）；
   - `NotesSourceLocator`、`NotesFpSourceSnapshot` 冻结 7 键闭集校验（`source_hash` 真实 SHA-256、严禁 `"v1"` 哨兵）；
   - `NotesFeaturePackClient`（纯 `std::net::TcpStream` HTTP/1.1，支持 `GET /api/health`、`POST /api/entry/v1/source/capture` 全 7 字段信封、`POST /api/fp/v1/capture`）；
   - 离线退路：Launcher handoff envelope (`incoming/<op>.json`) 与 Jade 快照包（`note.json`/`note.md`/`note.txt`/`source.json`/`manifest.json`，最后写 `manifest.json` 并在内容冲突时返回 `request_conflict`）。
2. `src/browser_shell.rs` + `src/front/{types,app}.at` + `src/auto_shell.rs`：剪藏与批注浮层 UI + 命令面板入口（已修正 `index_document` 参数顺序为 `url, title, kernel, content, in_private`）。
3. `src/mcp_server.rs`：新增 `clip_save_page`、`clip_add_highlight`、`clip_list`、`clip_sync_notes`（总计 42 个工具）。

## 验收清单

- [x] 剪藏生成永久 `snapshot.md` 与真实 SHA-256 `source_hash`，重启 `WebClipperStore::open` 保留剪藏与高亮。
- [x] 本地 mock `notes.fpack/1` `TcpListener` 验证 `/api/health`、`/api/entry/v1/source/capture` 全 7 字段与幂等 `replayed: true`。
- [x] `"v1"` 哨兵哈希在客户端发起 HTTP 前被拒绝；Launcher handoff 与 Jade 快照包冲突保护通过。
- [x] 4 个新增 MCP 工具可用，`lib` / `plan043` / `plan040` / `plan035` 与 `bin` 全绿（0 warnings）。

## 验证结果

- `cargo test --lib`: **58 passed, 0 failed** (0.65s, 0 warnings in `auto-scape`)
- `cargo test --test autoscape_plan043_web_clipper_and_notes_featurepack`: **2 passed, 0 failed** (28.61s, re-verified after `index_document` arg-order fix)
- `cargo test --test autoscape_plan040_full_page_capture_and_annotations`: **2 passed, 0 failed** (0.23s)
- `cargo test --test autoscape_plan035_page_memory_and_rag`: **2 passed, 0 failed** (0.01s)
- `cargo build --bin auto-scape`: exit 0, **0 warnings in `auto-scape`**
