# PLAN-059: Chrome 风格左上角标签页搜索浮层 (`Ctrl+Shift+A`)

> 状态：done · 工作树：`D:\autostack\.worktree-plan-059` (`plan-059`)

## 目标

1. 将页签栏左上角按钮从「跳转到 Gallery/启动页」改为 Chrome 风格的 **搜索标签页** 浮层（`⌄` 图标，快捷键 `Ctrl+Shift+A`）。
2. 支持按标题或地址实时筛选「已打开的标签页」、点击切换、回车跳转到首项、行内关闭标签页，以及浏览并恢复「最近关闭」的非内部标签页。
3. 修复命令面板 `cmd:new_tab` 调用 `self.new_tab()`（而非旧的 `self.new_gallery_tab()`），并在 `ClosedTabStack::push` 中排除 `about:start`。
4. 全链路打通 `Ctrl+Shift+A`（`auto-ui-runtime` `devtools.rs`、`webview_probe.rs` `AcceleratorKeyPressed`、`app.at` `bind {}`、`auto_shell.rs`），保留网页内 `Ctrl+A` 全选不受影响。
5. 将 `tab_search_open` 纳入 `modal_overlay_open`（确保浮层不被 WebView2 遮挡）与 `escape_overlay()`（支持 `Esc` 关闭）。

## 验收清单

- [x] 点击左上角按钮切换 `tab_search_open`，不导航也不替换当前页签。
- [x] 按标题/URL 筛选打开页签、点击切换、回车跳转首项、行内关闭页签均可正常工作。
- [x] 最近关闭的非内部页签出现在「最近关闭」区，点击可重新打开并关闭浮层。
- [x] `Ctrl+Shift+A` 在原生页（含输入框持焦）与 WebView2 网页内均可切换浮层，`Esc` 关闭浮层，`Ctrl+A` 不受影响。
- [x] 设置页「快捷键」速查表包含「搜索标签页 (Ctrl+Shift+A)」。
- [x] `auto-ui-runtime` 测试、`lib`、`plan059`、`plan049`、`plan058` 及 `cargo build --bin auto-scape` 全绿（`auto-scape` 0 warnings）。

## 验证结果

- `cargo test --manifest-path D:\autostack\auto-ui\Cargo.toml -p auto-ui-runtime --lib p122_component_subscription`: **1 passed, 0 failed**
- `cargo build --bin auto-scape`: exit 0, **0 warnings in `auto-scape`**
- `cargo test --quiet --lib`: **75 passed, 0 failed**
- `cargo test --quiet --test autoscape_plan059_chrome_tab_search`: **2 passed, 0 failed**
- `cargo test --quiet --test autoscape_plan049_daily_ux_polish_icon_tabs_loading`: **4 passed, 0 failed**
- `cargo test --quiet --test autoscape_plan058_start_page_and_chrome_shortcuts`: **3 passed, 0 failed**
- 已更新 `docs/plans/.next-id` 至 `060`。
