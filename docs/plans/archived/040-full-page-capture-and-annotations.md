---
plan_id: PLAN-040
status: archived
feature_name: 整页长截屏、矢量标注与第二批全量回归收口（第二批）
author: [Antigravity]
created_at: 2026-12-20
updated_at: 2026-12-20
plan_revision: 1
current_step: 5
total_steps: 5
---

# PLAN-040: 整页长截屏、矢量标注与第二批全量回归收口（第二批）

## 1. 目标

按 [Design 34 · 第二批演进设计](../design/autoscape/34-batch2-daily-chrome-replacement.md)，完成整页长截屏、矢量标注与第二批收口（零新增外部 crate、保持 `auto-scape` 0 warnings）：

1. **`src/page_capture.rs`**：`CaptureMode`、`CaptureAnnotation`（`Rect`/`Highlight`/`Arrow`/`TextNote`）、`CaptureReceipt`、`build_cdp_full_page_screenshot_params`（基于 CDP `Page.getLayoutMetrics`）、纯 Rust Base64 编解码与 PNG 魔数校验落盘 `save_cdp_png_base64`、`render_annotated_svg`（XML 转义）与 `render_png_with_annotations_svg`。
2. **宿主与命令面板联动**：`AutoscapeHost` 新增 `capture_full_page_to_path` / `capture_full_page_default`；`Ctrl+K` 增加 `cmd:capture_full_page`。
3. **MCP 工具**：新增 `page_capture_full`（总计 **37** 个 MCP 工具）。

## 2. 验收标准（V-01..V-05）

- **V-01（CDP 整页/区域截图参数）**：从 `Page.getLayoutMetrics` 提取尺寸生成 `captureBeyondViewport: true` 与 `clip`。
- **V-02（Base64 PNG 校验落盘）**：验证合法 PNG 魔数并拒绝篡改/非法字节。
- **V-03（SVG 矢量标注与 XML 转义）**：覆盖矩形/高亮/箭头/批注，防 XML 注入，支持 PNG data URI 内嵌。
- **V-04（宿主三内核整页截屏）**：原生 `app://` 页签即时导出标注 SVG；WebView2 页签排入 CDP 截图请求。
- **V-05（MCP 37 工具与第二批全量零警告回归）**：`lib`、`bin`（0 warnings）及 `plan032`..`plan040`、`plan025` 全绿。

## 3. 任务清单

- [x] T-01 创建 `plan-040` 工作树、PLAN-040 文档与路线图
- [x] T-02 实现 `src/page_capture.rs` 并在 `src/lib.rs` 导出
- [x] T-03 接入 `workspace_ux.rs`、`browser_shell.rs`、`mcp_server.rs`
- [x] T-04 编写并运行 `tests/autoscape_plan040_full_page_capture_and_annotations.rs` 与全量回归
- [x] T-05 独立复审、归档、更新路线图、合并 `main` 并清理工作树

## 4. 复审记录

- 2026-12-20 · stage: new · PLAN-040 r1 · 启动实施（工作树 `D:\autostack\.worktree-plan-040`）。
- 2026-12-20 · stage: verification & review · 全部验收与第二批全量回归通过，**`auto-scape` 保持 0 warnings**：
  - `cargo test --offline --lib`: 55 passed; 0 failed (0.42s)
  - `cargo build --offline --bin auto-scape`: PASS (0 warnings)
  - `autoscape_plan040_full_page_capture_and_annotations`: 2 passed; 0 failed (0.19s)
  - `autoscape_plan039_task_manager_monitor`: 2 passed; 0 failed (19.27s)
  - `autoscape_plan038_bilingual_translation`: 2 passed; 0 failed (15.04s)
  - `autoscape_plan037_browser_migration`: 2 passed; 0 failed (0.61s)
  - `autoscape_plan036_agent_workflow_and_e2e`: 2 passed; 0 failed (17.73s)
  - `autoscape_plan035_page_memory_and_rag`: 2 passed; 0 failed (0.01s)
  - `autoscape_plan034_vault_totp_and_encrypted_sync`: 2 passed; 0 failed (0.98s)
  - `autoscape_plan033_privacy_shield_and_live_netrequest`: 2 passed; 0 failed (0.00s)
  - `autoscape_plan032_workspace_split_palette_hibernation`: 2 passed; 0 failed (21.46s)
  - `autoscape_plan025_daily_browsing`: 5 passed; 0 failed (18.39s)
