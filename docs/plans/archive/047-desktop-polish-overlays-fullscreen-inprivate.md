# PLAN-047: 日用化桌面打磨 — WebView2 浮层 Z-order 避让、视频全屏、无痕窗口与页签/多窗口交互

> 状态：done · 工作树：`D:\autostack\.worktree-plan-047` (`plan-047`)

## 目标

1. **WebView2 浮层避让与视频全屏**（`src/webview_probe.rs`）：
   - 新增 `WebViewOutcome::FullScreenChanged { tab_id, fullscreen }`；
   - 扩展 `WebViewLayout`（`fullscreen_active`、`right_sidebar_dip`、`modal_overlay_open`）；
   - 提取纯函数 `compute_bounds_from_client`：全屏 `[0, 0, W, H]`，正常态预留右侧打开的 Copilot/保险库/剪藏/收藏栏宽度；
   - `compute_webview_pane_rects` 在居中模态浮层打开且非全屏时返回 `(None, Vec::new())`，自动隐藏 `host_popup` 避免 Win32 HWND 遮挡；
   - 接入 `ContainsFullScreenElementChangedEventHandler`。
2. **无痕窗口、多窗口、全屏与页签操作**（`src/browser_shell.rs`、`src/workspace_ux.rs`、`src/main.rs`）：
   - 新增 `in_private`、`fullscreen_active`、`fullscreen_tab_id` 与严格隐私不变量（无痕态零历史写入、零会话落盘、零记忆索引）；
   - 新增 `cycle_tab`、`move_active_tab_by`、`duplicate_active_tab`、`build_new_window_args`、`spawn_new_window`、`detach_active_tab_to_new_window`；
   - `main.rs` 支持 `--inprivate`（隔离临时 `config_root` 并在退出后清理）与 `--new-window`。
   - 顺手修复 `PLAN-046` 中 `settings.json` 尚不存在时 `apply_settings_runtime` 覆盖 `search_engine.json` 的回归问题，并在 `set_search_engine` / `apply_and_save_settings` 间保持双向同步。
3. **`.at` 外壳与 MCP**（`src/front/app.at`、`src/auto_shell.rs`、`src/mcp_server.rs`）：
   - 保持既有 `Sync*`/`Push*` 参数个数与 Region 1 首子元素布局不变；
   - 新增快捷键 `F11`、`Ctrl+N`、`Ctrl+Shift+N`、`Ctrl+PageUp/PageDown`、`Ctrl+Shift+PageUp/PageDown`、无痕徽章与 `SyncWindowChrome`；
   - 新增 `window_manage` MCP 工具（总计 **50** 个工具）。

## 验收清单

- [x] 几何求解器覆盖正常态、右侧栏避让（328/368/388）、全屏 `[0, 0, W, H]` 与居中模态隐藏 `(None, [])`。
- [x] 无痕态下 `record_visit` 与 `clip_active_page` 零历史/零记忆写入。
- [x] 页签重排、循环切换、复制、全屏开关 + `escape_overlay` 退出、`build_new_window_args` 均通过。
- [x] `.at` 运行时可派发 `ToggleFullscreen` / `NextTab` / `MoveTabLeft` / `DuplicateActiveTab`。
- [x] MCP `tools/list` 返回 50 个工具且 `window_manage` 可执行；`lib`、`plan047`、`plan046`、`plan042`、`plan025`、`plan010` 与 `bin` 全绿（0 warnings in `auto-scape`）。

## 验证结果

- `cargo test --quiet --lib`: **63 passed, 0 failed** (0.42s, 0 warnings in `auto-scape`)
- `cargo test --quiet --test autoscape_plan025_daily_browsing`: **5 passed, 0 failed** (37.50s, 修复 `search_engine.json` 覆盖回归后全绿)
- `cargo test --quiet --test autoscape_plan010_omnibox_and_tabs`: **3 passed, 0 failed** (44.82s)
- `cargo test --quiet --test autoscape_plan046_settings_page_and_live_ai_config`: **2 passed, 0 failed** (35.16s)
- `cargo test --quiet --test autoscape_plan047_desktop_polish_overlays_fullscreen_inprivate`: **2 passed, 0 failed** (35.14s)
- `cargo test --quiet --test autoscape_plan042_true_dual_pane_split_view`: **2 passed, 0 failed** (33.78s, prior run on same layout)
- `cargo build --bin auto-scape`: exit 0, **0 warnings in `auto-scape`**
- 已更新 `docs/design/strategy/ase-m0-delivery-roadmap.md` 至 `r31` 及 `docs/plans/.next-id` 至 `048`。
