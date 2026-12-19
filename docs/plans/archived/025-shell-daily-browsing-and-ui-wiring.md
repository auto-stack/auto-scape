---
plan_id: PLAN-025
status: archived
feature_name: 外壳产品化补齐、高频快捷键与日用浏览体验（Tier 1A）
author: [Antigravity]
created_at: 2026-12-20
updated_at: 2026-12-20
plan_revision: 1
current_step: 6
total_steps: 6
---

# PLAN-025: 外壳产品化补齐、高频快捷键与日用浏览体验（Tier 1A）

## 1. 目标

按 [Design 32 · 日用浏览体验与 AI / Headless 演进设计](../../design/autoscape/32-daily-browser-and-ai-headless.md)，完成 Tier 1A 产品化交付：

1. **核心日用浏览模块 `src/daily_browsing.rs`**：
   - 撤销关闭页签栈（`ClosedTabStack`，容量 32，忽略 `about:blank` / 内部页）；
   - 默认搜索引擎与持久化（`SearchEngine` / `SearchEngineStore`，支持 DuckDuckGo / Bing / Google / Custom，UTF-8 RFC 3986 编码，危险/显式协议拒回落）；
   - 地址栏实时联想建议（`build_omnibox_suggestions`，聚合页签、应用目录、收藏、历史与搜索引擎兜底，去重限流）；
   - 按来源页面缩放（`ZoomManager`，`ZOOM_STEPS`、`zoom.json` 持久化）；
   - 页内查找状态与安全脚本构造（`FindInPageState`、`count_text_matches`、`advance_match`、`build_webview_find_script`）。
2. **宿主与 WebView2 接线（`src/browser_shell.rs`、`src/webview_probe.rs`）**：
   - 新增 `resolve_address_with_search` 与 `navigate_omnibox`（保留 `resolve_address_with_webview` 严格原合同）；
   - 支持 `reopen_closed_tab`、`select_next_tab` / `select_prev_tab`、`zoom_in/out/reset`、`open_find/close_find/set_find_query/find_next/find_prev`（覆盖 `WebDoc`、`Node`、`Gallery` 与 `WebView`）；
   - 暴露 `Proxy` 设置面板、`APE 扩展与工具` 面板与原生 `ADP` DevTools 面板控制方法；
   - WebView2 补齐 `SetZoomFactor`、`FindInPage` 与 `KEY_DOWN`/`SYSTEM_KEY_DOWN` 门控的高频快捷键转发（`Ctrl+T/W/L/H/D/F/R/Shift+T/Tab/Shift+Tab/+/-/0`、`Alt+Left/Right`、`F5`、`F12`、`Escape`）及菜单项。
3. **`.at` 外壳 UI 接线（`src/front/types.at`、`src/front/app.at`、`src/auto_shell.rs`）**：
   - 接入地址栏联想下拉、页内查找条、缩放状态角标、窗口菜单新入口、Proxy 设置面板、APE 扩展工具面板、内置 ADP 6 域 DevTools 面板；
   - 在 `<outlet>` 中渲染 `ShellAppKind::ApeToolTab` 视图并回传 `ShellAutoMsg::ApeTabEvent`。

## 2. 验收标准（V-01..V-06）

- **V-01（撤销关闭页签与页签轮换）**：关闭多个页签后（忽略 `about:blank` / 历史 / 工具页签），`reopen_closed_tab` 按 LIFO 恢复；`select_next_tab` / `select_prev_tab` 循环切换。
- **V-02（默认搜索引擎与地址栏联想）**：`resolve_address_with_search` 保留严格协议报错（`http://`、`app://missing/`、`javascript:...`）并把普通关键词路由到当前搜索引擎，重启持久化生效；`update_omnibox_query` + `pick_omnibox_suggestion` 覆盖页签/目录/收藏/历史/搜索兜底。
- **V-03（按来源页面缩放）**：`zoom_in` / `zoom_out` / `zoom_reset` 按步进调整、不同来源互不干扰、持久化至 `zoom.json`，并在 Windows 上发出 `WebViewCommand::SetZoomFactor`。
- **V-04（三内核页内查找）**：`WebDoc`（`add://`）与 `Node`（`app://`）同步匹配与前后循环；`WebView` 发出 `WebViewCommand::FindInPage` 并正确处理 `WebViewOutcome::FindResult`；`Escape` 可依次关闭浮层/查找条。
- **V-05（Proxy / APE 工具页签 / 双内核 DevTools 外壳接线）**：`.at` 外壳正常编译；可打开 Proxy 面板并切换内建代理模式；可打开扩展面板并在 `<outlet>` 中渲染已安装 APE 工具页签；`open_devtools_entry` 对 `app://` 切至原生 ADP 6 域面板（或 DevTools 插件页签），对 `WebView` 路由 `ChromiumDevTools`。
- **V-06（兼容性与回归）**：现有 `SyncNav`/`SyncChrome` 参数数量不变，`p010`、`p011`、`p012`、`shell_navigation`、APE Phase 1–4 及 `cargo build --offline --bin auto-scape` 全部通过且 `auto-scape` 无新增编译警告。

## 3. 任务清单

- [x] T-01 建立 Design 32、PLAN-025 计划文档并更新 `.next-id` 与路线图
- [x] T-02 新增 `src/daily_browsing.rs` 并在 `src/lib.rs` 导出（含单测）
- [x] T-03 在 `src/browser_shell.rs`、`src/webview_probe.rs`、`src/main.rs` 接入日用能力、快捷键、面板状态与脚本动作
- [x] T-04 在 `src/front/types.at`、`src/front/app.at`、`src/auto_shell.rs` 接入全部新 UI 与 `ApeToolTab` `<outlet>` 渲染
- [x] T-05 编写并运行 `tests/autoscape_plan025_daily_browsing.rs`（V-01..V-06）及全部回归测试与二进制构建
- [x] T-06 独立复审、归档 `docs/plans/archived/025-shell-daily-browsing-and-ui-wiring.md`、更新路线图、合并 `main` 并清理工作树

## 4. 复审记录

- 2026-12-20 · stage: new · PLAN-025 r1 · 启动实施（工作树 `D:\autostack\.worktree-plan-025`）。
- 2026-12-20 · stage: review & merge · PLAN-025 r1 · outcome: pass：
  1. **核心交付**：新增 `src/daily_browsing.rs`；在 `src/browser_shell.rs`、`src/webview_probe.rs`、`src/main.rs` 接入撤销关页、页签轮换、默认搜索引擎与联想、按来源缩放 + `SetZoomFactor`、三内核页内查找 + `FindInPage`/`FindResult`、Proxy/APE/DevTools 面板、`Escape` 收起与 `KEY_DOWN` 门控高频快捷键转发；在 `src/front/types.at`、`src/front/app.at`、`src/auto_shell.rs` 接入全部新 UI 与 `<outlet>` `ApeToolTab` 渲染，保持既有 `Sync*` 签名不变。
  2. **验证结果（全部 PASS，`auto-scape` 无新增编译警告）**：
     - `cargo test --offline --lib`：**25/25 PASS（0.45s）**
     - `autoscape_plan025_daily_browsing`：**5/5 PASS（27.66s）**
     - `autoscape_plan010_omnibox_and_tabs`：**3/3 PASS（73.04s）**
     - `autoscape_plan011_frameless_titlebar`：**2/2 PASS（43.48s）**
     - `autoscape_plan012_omnibox_focus_and_select`：**2/2 PASS（38.71s）**
     - `autoscape_shell_navigation`：**21/21 PASS（8.62s）**
     - `autoscape_adp_devtools_phase3`：**5/5 PASS（2.62s）**
     - `autoscape_ape_host_phase1`：**5/5 PASS（1.32s）**
     - `autoscape_ape_proxy_phase2`：**4/4 PASS（8.93s）**
     - `autoscape_phase4_isolation_and_abc`：**5/5 PASS（2.67s）**
     - `cargo build --offline --bin auto-scape`：**PASS（1.04s）**
  3. **独立复审**：无临时补丁或 hack；搜索引擎编码遵循 RFC 3986 且禁止协议回落；WebView2 查找 JS 经 `serde_json::to_string` 序列化无注入风险；`Cargo.lock` 上游无关变动未混入提交。
