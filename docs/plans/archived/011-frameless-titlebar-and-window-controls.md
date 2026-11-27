# PLAN-011: Windows 无系统标题栏与标签栏一体化窗口控制（最小化/最大化/关闭 + 拖拽/缩放）

- 状态：已完成（2026-11-27）
- 工作区：`D:/autostack/.wt/scape-011/auto-scape`（分支 `codex/plan-011-dev`）

## 交付内容

1. **Windows 一体化无系统标题栏子类钩子（`src/webview_probe.rs`）**：
   - 在独立窗口模式（`!desktop_mode`）下通过 `sync_frameless_titlebar_on_ui_thread` 独立安装窗口子类（不触碰 WebView2 惰性初始化状态）。
   - 处理 `WM_NCCALCSIZE`（非最大化客户区占满整窗，最大化按 `SM_CXSIZEFRAME + SM_CXPADDEDBORDER` 内缩）与 `WM_NCHITTEST`（非最大化 8 方向边缘缩放、标签栏空白区 `HTCAPTION` 拖拽与双击最大化、页签及右侧三键 `HTCLIENT`），完整保留 Win11 圆角、阴影与贴边分屏。
2. **标签栏右侧窗口三键与状态同步（`src/front/app.at` + `src/auto_shell.rs` + `src/browser_shell.rs`）**：
   - Region 1 `+` 按钮右侧增加弹性拖拽区与最小化（`minus`）、最大化/还原（`square`/`copy`）、关闭窗口（`x`，hover 红色高亮）三键；桌面模式自动隐藏。
   - `ChromeSyncRow` / `SyncChrome` 实时同步 `custom_titlebar` 与 `window_maximized`，点击三键经宿主入队系统窗口控制命令。

## 实测验证结果（单线程隔离 + 新用例 <= 10s）

- `autoscape_plan011_frameless_titlebar`: 2/2 passed（`p011_v01` 2.89s、`p011_v02` 570.6µs）
- `autoscape_plan010_omnibox_and_tabs`: 3/3 passed
- `autoscape_auto_shell`: 10/10 passed
- `autoscape_windows_browser_mvp`: 7/7 passed
- `autoscape_webview_new_tab`: 2/2 passed
