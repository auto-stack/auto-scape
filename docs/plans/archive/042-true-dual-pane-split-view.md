# PLAN-042: 真双栏分屏渲染与多 WebView2 混合布局

> 状态：done · 归属：Design 35 · 工作树：`D:\autostack\.worktree-plan-042` (`plan-042`)

## 目标

将 `SplitViewState` 升级为真正可用的双栏分屏：
1. `workspace_ux.rs`：`PaneRect`、`SplitGeometry`、`compute_geometry`、`adjust_ratio`；
2. `browser_shell.rs`：`close_tab` 自动调用 `split_view.on_tab_closed`，新增 `split_open_tabs`、`split_focus_pane`、`split_adjust_ratio`、`split_close`、`split_pane_tabs`，扩展 `sync_webview_probe` 支持双 WebView2 与混合内核布局；
3. `webview_probe.rs`：扩展 `WebViewLayout` 并实现纯函数 `compute_webview_pane_rects`，在 `apply_layout_outside_borrow` 中按分屏比例裁剪主/副 WebView2 控制器；
4. `auto_shell.rs` + `front/app.at`：`render_outlet_content` 在分屏激活时并排渲染主/副栏与中央控制条（对调/比例调节/关闭），修复 `split_ratio_step` 负增量传递；
5. `mcp_server.rs`：新增 `browser_split_view` 工具（总计 38 个工具），同步将 `plan040` 断言更新为 `>= 37`。

## 验收清单

- [x] 几何求解器覆盖单栏、双 WebView2、左/右混合内核、比例钳位与关闭清理。
- [x] `render_outlet_content` 在双栏激活时同时包含主栏与副栏内容。
- [x] `SplitSwap` / `SplitRatioStep` / `SplitSetRatio` / `SplitFocusPane` / `SplitClose` 经 `.at` 运行时可正常派发。
- [x] `browser_split_view` MCP 工具可用，且 `plan040` / `plan032` / `plan010` / `plan042` / `lib` 全绿（0 warnings）。

## 验证结果

- `cargo test --lib`: **57 passed, 0 failed** (0.42s, 0 warnings in `auto-scape`)
- `cargo test --test autoscape_plan042_true_dual_pane_split_view`: **2 passed, 0 failed** (50.13s)
- `cargo test --test autoscape_plan032_workspace_split_palette_hibernation`: **2 passed, 0 failed** (47.15s)
- `cargo test --test autoscape_plan040_full_page_capture_and_annotations`: **2 passed, 0 failed** (0.27s)
- `cargo test --test autoscape_plan010_omnibox_and_tabs`: **3 passed, 0 failed** (33.44s)
- `cargo build --bin auto-scape`: exit 0, **0 warnings in `auto-scape`**
