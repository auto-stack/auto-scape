---
plan_id: PLAN-038
status: archived
feature_name: 沉浸式双语对照翻译与划词百科（第二批）
author: [Antigravity]
created_at: 2026-12-20
updated_at: 2026-12-20
plan_revision: 1
current_step: 5
total_steps: 5
---

# PLAN-038: 沉浸式双语对照翻译与划词百科（第二批）

## 1. 目标

按 [Design 34 · 第二批演进设计](../design/autoscape/34-batch2-daily-chrome-replacement.md)，完成沉浸式双语对照翻译与划词百科（零新增外部 crate、保持 `auto-scape` 0 warnings）：

1. **`src/bilingual_translate.rs`**：`detect_language`、`TranslationProvider` trait、`OfflineGlossaryTranslator`、`OpenAiCompatibleTranslator`（可选，复用 `reqwest`）、`translate_autodown_bilingual`（完整保留 ```` ``` ```` 代码块原样不翻译）、`build_webview_bilingual_inject_script` / `clear_script`（经 `serde_json::to_string` 注入）与 `lookup_selection_and_optionally_save`（一键存入 `PageMemoryIndex`）。
2. **UI 与命令面板联动**：`AutoscapeHost` 新增 `toggle_bilingual_translate`、`translate_selection_and_save`；`.at` 状态栏新增双语开关按钮与 `SyncBilingualTranslate(bool, str)`；`Ctrl+K` 增加 `cmd:bilingual_translate`。
3. **MCP 工具**：新增 `page_translate_bilingual`。

## 2. 验收标准（V-01..V-05）

- **V-01（语言检测）**：准确识别中/英/日/韩文本。
- **V-02（AutoDown 保代码块双语翻译）**：散文与标题下方插入 `> [译] ...`，围栏代码块原封不动。
- **V-03（OpenAI 兼容翻译器）**：本地回环 mock HTTP 服务验证请求/响应解析。
- **V-04（WebView2 DOM 安全脚本 & 划词入库）**：JS 注入经 JSON 转义；划词结果可存入 `PageMemoryIndex`。
- **V-05（`.at` 状态同步、MCP 工具与回归）**：`lib`、`bin`（0 warnings）、`plan038`、`plan035`、`plan032` 全绿。

## 3. 任务清单

- [x] T-01 创建 `plan-038` 工作树、PLAN-038 文档与路线图
- [x] T-02 实现 `src/bilingual_translate.rs` 并在 `src/lib.rs` 导出
- [x] T-03 接入 `workspace_ux.rs`、`browser_shell.rs`、`front/app.at`、`auto_shell.rs`、`mcp_server.rs`
- [x] T-04 编写并运行 `tests/autoscape_plan038_bilingual_translation.rs` 与回归套件
- [x] T-05 独立复审、归档、更新路线图、合并 `main` 并清理工作树

## 4. 复审记录

- 2026-12-20 · stage: new · PLAN-038 r1 · 启动实施（工作树 `D:\autostack\.worktree-plan-038`）。
- 2026-12-20 · stage: verification & review · 全部验收一次通过，**`auto-scape` 保持 0 warnings**：
  - `cargo test --offline --lib`: 53 passed; 0 failed (0.41s)
  - `cargo build --offline --bin auto-scape`: PASS (0 warnings)
  - `cargo test --offline --test autoscape_plan038_bilingual_translation -- --test-threads=1`: 2 passed; 0 failed (14.24s)
  - `cargo test --offline --test autoscape_plan035_page_memory_and_rag -- --test-threads=1`: 2 passed; 0 failed (0.01s)
  - `cargo test --offline --test autoscape_plan032_workspace_split_palette_hibernation -- --test-threads=1`: 2 passed; 0 failed (17.41s)
