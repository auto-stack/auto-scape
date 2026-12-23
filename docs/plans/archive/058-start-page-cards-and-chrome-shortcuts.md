# PLAN-058: `about:start` 卡片式启动页与 Chrome 对齐快捷键

> 状态：done · 工作树：`D:\autostack\.worktree-plan-058` (`plan-058`)
> 设计参考：[autoscape-start-page-reference.jpg](../../design/autoscape/images/autoscape-start-page-reference.jpg)

## 目标

1. **新增默认启动页 `about:start`**（标签页标题显示「新标签页」）：
   - 应用启动（`open_initial_start_tab`，不触发 `mark_user_browsed_and_checkpoint` 以保护会话恢复候选）与新建页签（`Ctrl+T` / `+`）默认打开 `about:start`，不再使用 `app://auto.gallery/` 或 `about:blank`。
   - 保留 `about:blank`（手动输入兼容）和 `app://auto.gallery/`（纯本地应用目录）。
   - 将「常用网站」与「会话恢复提示条」从 Gallery 迁出到 `about:start`。
   - `about:start` 不计入浏览历史、已关闭页签栈、常用网站聚合，且拒绝收藏。
2. **卡片网格版「常用网站」与缩略图/图标缓存 (`src/top_site_visuals.rs`)**：
   - 使用 AutoUI 原生 `grid`（宽屏 4 列 / 窄屏 2 列）+ 卡片容器 + `image` 展示常用网站，替代原有长条按钮。
   - 新增 `<config_root>/site-cache/thumbs/` 与 `icons/` 缓存；WebView2 导航完成、非 `probe_mode`、非关闭中且当前页签可见时，按 120s/URL 节流触发 `Page.captureScreenshot`（JPEG, quality 60）异步保存缩略图。
   - 无截图缓存时优雅降级为 16:10 品牌柔和渐变底 + 居中徽标 `svgdoc:`，底部展示 Favicon + 标题 + 域名与访问次数，保留置顶/取消置顶/隐藏/恢复隐藏。
   - 在 `src/auto_shell.rs` 的 `project_element` 中补齐 `grid` 与 `image`（含 `fit`）投影。
3. **修复 `auto-ui-runtime` 快捷键捕获 (`D:\autostack\auto-ui\crates\auto-ui-runtime\src\ui\iced\renderer\devtools.rs`)**：
   - 扩展 `component_shortcut_key` 支持 `Shift` / `Alt` / `Tab` / `PageUp` / `PageDown` / `0..9` / `=/-/,/\` / `F1..F12`。
   - 新增 `is_global_shortcut_when_captured`，确保输入框持焦时全局浏览器快捷键（如 `Ctrl+Tab`、`Ctrl+T`、`Ctrl+W`、`Ctrl+L`、`F5`、`F11`、`F12`）仍可生效，且不影响文本编辑键。
4. **全量 Chrome 对齐快捷键 + 设置页只读速查表**：
   - 统一对齐 `src/front/app.at`（Iced）、`src/webview_probe.rs`（WebView2 `AcceleratorKeyPressed`）与 `src/browser_shell.rs`。
   - 在 `src/auto_shell.rs` 的下载面板自动关闭白名单中补入 `"open_downloads_panel"`，修复 `Ctrl+J` 二次切换关闭。
   - 在设置页新增「快捷键」只读速查分区（`app://auto.settings/shortcuts`），按分类展示默认快捷键。

## 验收清单

- [x] `auto-ui-runtime` 单元测试覆盖 `Ctrl+Tab`、`Ctrl+Shift+Tab`、`Ctrl+1..9`、`Ctrl+=/-/,/\`、`Alt+ArrowLeft/Right/Home/D`、`F5`/`Ctrl+F5`/`F6`/`F11`/`F12`/`Shift+Escape` 及既有 `Ctrl+Space`/`Ctrl+D`。
- [x] 启动页默认打开 `about:start`（标题「新标签页」）；`new_tab()` 打开 `about:start`；手动导航 `about:blank` 与 `app://auto.gallery/` 正常工作且 Gallery 不再混入常用网站与恢复条。
- [x] `about:start` 展示居中搜索栏 + 快捷入口（已移除 `flex-wrap` 避免原生渲染降级告警）+ `grid` 卡片式常用网站（含缩略图或渐变徽标降级、Favicon、域名与访问次数、置顶/隐藏/恢复隐藏）。
- [x] WebView2 缩略图保存后，`preview_src` 自动由 `svgdoc:` 切换为本地缓存文件路径。
- [x] `about:start` 不写入浏览历史、已关闭页签栈、常用网站，且 `add_favorite()` 拒收。
- [x] 设置页支持「快捷键」分区并展示分类速查表。
- [x] 全量 Chrome 快捷键在 `.at` 绑定表、`auto_shell` 派发与 `webview_probe` 拦截层一致生效。
- [x] 相关单元测试、集成测试与 `cargo build --bin auto-scape` 全绿（`auto-scape` 0 warnings）。

## 验证结果

- `cargo test --manifest-path D:\autostack\auto-ui\Cargo.toml -p auto-ui-runtime --lib p122_component_subscription`: **1 passed, 0 failed**
- `cargo build --bin auto-scape`: exit 0, **0 warnings in `auto-scape`**
- `cargo test --quiet --lib`: **75 passed, 0 failed**
- `cargo test --quiet --test autoscape_plan058_start_page_and_chrome_shortcuts`: **3 passed, 0 failed**
- `cargo test --quiet --test autoscape_plan045_top_sites_and_history_enhancements`: **2 passed, 0 failed**
- `cargo test --quiet --test autoscape_plan010_omnibox_and_tabs`: **3 passed, 0 failed**
- `cargo test --quiet --test autoscape_plan025_daily_browsing`: **5 passed, 0 failed**
- `cargo test --quiet --test autoscape_plan041_credential_autofill_ui`: **2 passed, 0 failed**
- `cargo test --quiet --test autoscape_plan049_daily_ux_polish_icon_tabs_loading`: **4 passed, 0 failed**
- `cargo test --quiet --test autoscape_plan053_status_bar_and_proxy_autodetect`: **4 passed, 0 failed**
- `cargo test --quiet --test autoscape_shell_navigation`: **21 passed, 0 failed**
- `cargo test --quiet --test autoscape_browsing_history`: **14 passed, 0 failed**
- `cargo test --quiet --test autoscape_windows_browser_mvp` (含修复后复跑 `p008_v04`): **7 passed, 0 failed**
- `cargo test --quiet --test autoscape_session_recovery -- --test-threads=1` (含 `p013_v02` 复跑 8.95s): **5 passed, 0 failed**
- 已更新 `docs/plans/.next-id` 至 `059`。
