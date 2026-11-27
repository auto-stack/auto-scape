# PLAN-012: 地址栏整框焦点高亮、`Ctrl+L` 自动全选与 `auto-input` CUAS Shift 切换修复

- 状态：已完成（2026-11-27）
- 协同仓库：`auto-scape`（`codex/plan-012-dev`）、`auto-ui`（`b5874336`）、`auto-input`（`codex/plan-012-ime`）

## 交付内容

1. **地址栏外框整框紫色焦点高亮、零右空隙**（`auto-ui` + `auto-scape`）：
   - `auto-ui` `View::Input` 在 `border-0` 时不再强制绘制内层焦点边框，并通过 `report_input_focus_status` / `is_input_focused` 暴露焦点态。
   - `auto-scape` 将 `address_focused` 同步至 `.at` 外壳，外层 omnibox `row`（`pr-0`）在聚焦时整体高亮 `border-2 border-primary bg-background`，完整包住左侧协议图标与右侧输入。
2. **`Ctrl+L` 自动全选旧 URL**（`auto-ui` + `auto-scape`）：
   - `auto-ui` `FocusRequest` 新增 `with_select_all()`，`devtools.rs` 消费时串联 `guarded_focus` + `guarded_select_all`。
   - `auto-scape` 的 `take_focus_request` 启用 `.with_select_all()`。
3. **`auto-input` CUAS `Shift` 中英文切换修复**（`auto-input`）：
   - 在 `KeyRouter::OnTestKeyDown` / `OnTestKeyUp` 及 `CTextService::OnTestKeyUp` 补齐对 `VK_SHIFT` 的幂等跟踪，解决 Win32 IMM32/CUAS 宿主下跳过 `OnKeyDown`/`OnKeyUp` 导致按 `Shift` 无法切换中英文的问题，同时保证 TSF 原生宿主不双切。

## 实测验证结果

- `auto-input`：`CUAS_SHIFT_UNIT_OK`（CUAS 序列、TSF 原生序列、Shift 组合键序列全通过）
- `autoscape_plan012_omnibox_focus_and_select`：2/2 passed（`p012_v01` 1.55s、`p012_v02` 1.49s）
- `autoscape_plan011_frameless_titlebar`：2/2 passed（3.02s）
- `autoscape_plan010_omnibox_and_tabs`：3/3 passed（6.27s）
- `autoscape_auto_shell`：10/10 passed
- `autoscape_windows_browser_mvp`：7/7 passed
