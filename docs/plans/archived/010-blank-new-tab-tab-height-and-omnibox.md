# PLAN-010: 新标签页默认 `about:blank`、选中页签等高修复与 Chrome 风格地址栏协议图标/裸域名补全

- 状态：已完成（2026-11-27）
- 工作区：`D:/autostack/.wt/scape-010/auto-scape`（分支 `codex/plan-010-dev`）

## 交付内容

1. **首签保留 `Gallery`，新建页签默认 `about:blank`**：
   - `AutoscapeHost::with_roots` 启动首个页签调用 `new_gallery_tab()`，保留 `app://auto.gallery/`。
   - `AutoscapeHost::new_tab()` 与 `.at` `.NewTab` 默认创建 `about:blank` 空白页签（`ShellAppKind::Blank`、零 guest、零 WebView2、标题「新标签页」、自动聚焦地址栏）；`add_favorite` 显式拒绝收藏 `about:blank`。
2. **选中页签等高修复**：
   - 移除 `src/front/app.at` 选中页签 `border-l-3 border-primary` 与 `rounded-r-md`，统一为 `h-8 rounded-md`，仅通过背景色与文字色区分。
3. **Chrome 风格地址栏左侧协议图标 + 裸域名智能补全**：
   - `NavSyncRow` / `SyncNav` 同步 `address_scheme`（`https` / `http` / `add` / `app` / `blank`），`.at` 地址栏左侧渲染对应 Lucide 图标（`lock` / `alert-triangle` / `file-text` / `box` / `globe`，附悬停提示与点击聚焦）。
   - `resolve_address_with_webview(..., true)` 对裸域名/主机（如 `bilibili.com`、`github.com/readest/readest`、`localhost:8080`、`127.0.0.1:8080`）按 HTTPS-First 自动补全 `https://`（本地已登记应用名与身份优先走 `app://`）。

## 实测验证结果（单线程隔离 + 全部 <= 10s）

- `autoscape_plan010_omnibox_and_tabs`: 3/3 passed (`p010_v01` 1.44s, `p010_v02` 1.28s, `p010_v03` 2.27s)
- `autoscape_auto_shell`: 10/10 passed (`--test-threads=1`)
- `autoscape_shell_navigation`: 21/21 passed (`--test-threads=1`)
- `autoscape_windows_browser_mvp`: 7/7 passed (`--test-threads=1`)
- `autoscape_webview_new_tab`: 2/2 passed (`--test-threads=1`)
