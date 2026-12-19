---
plan_id: PLAN-026
status: archived
feature_name: 页面输出、书签树、阅读模式与页签进阶能力（Tier 1B）
author: [Antigravity]
created_at: 2026-12-20
updated_at: 2026-12-20
plan_revision: 1
current_step: 6
total_steps: 6
---

# PLAN-026: 页面输出、书签树、阅读模式与页签进阶能力（Tier 1B）

## 1. 目标

按 [Design 32 · 日用浏览体验与 AI / Headless 演进设计](../../design/autoscape/32-daily-browser-and-ai-headless.md)，完成 Tier 1B 交付：

1. **核心模块 `src/page_tools.rs`**：
   - 书签文件夹与 Favicon 伴生元数据存储（`BookmarkMetaStore`，`bookmarks-meta.json`，保持 `Bookmark` 结构体完全向后兼容）；
   - Chrome/Edge Netscape HTML 书签导入导出（支持嵌套 `<H3>`/`<DL>`/`<A>`、实体编解码、危险协议过滤与全局 URL 去重）；
   - HTML → AutoDown 原生阅读模式提取器（`extract_reader_autodown` + 安全 WebView2 提取脚本 `build_reader_extract_script`）；
   - 页面导出工具（AutoDown → Markdown / 自包含 HTML5、原子写入）；
   - 页签分组结构（`TabGroup`）。
2. **宿主与 WebView2 接线（`src/browser_shell.rs`、`src/webview_probe.rs`、`src/main.rs`）**：
   - `ICoreWebView2_7::PrintToPdf` PDF 导出与 `ICoreWebView2_8` 音频播放/静音状态监听及 `SetIsMuted` 控制；
   - `ExtractReader` 脚本提取与原生 `WebDoc` 阅读视图切换/退出；
   - 页签固定（分区保持）、组管理/折叠、同区重排（保持 `active`）、静音/音频徽章；
   - `Ctrl+P` 与窗口菜单新入口，以及脚本动作（`pintab`/`mutetab`/`readermode`/`exportpage`/`exportbm`）。
3. **`.at` 外壳接线（`src/front/app.at`、`src/auto_shell.rs`）**：
   - 保留既有 `Sync*`/`Push*` 签名不变，新增 `SyncPageTools(bool, str)`；
   - 支持页签徽章（`📌`/`[组]`/`🔇`/`🔊`）、阅读模式横幅与退出按钮、导出状态显示。

## 2. 验收标准（V-01..V-06）

- **V-01（书签文件夹与 Netscape HTML 导入导出）**：分配嵌套文件夹、导出 HTML、在新宿主中导入并验证文件夹结构、去重、危险协议（`javascript:`）过滤与重启持久化。
- **V-02（HTML → AutoDown 原生阅读模式）**：提取含 `<nav>`/`<script>`/`<style>`/`<article>`/标题/列表/引用/链接/UTF-8 的网页 HTML，转为原生 `ShellAppKind::WebDoc` 并经 `render_outlet_content` 渲染；`exit_reader_mode` 可返回原网页地址。
- **V-03（页面输出：Markdown / HTML / PDF）**：`WebDoc`/阅读模式/`Node` 可导出有效 UTF-8 `.md`/`.html` 文件；`WebView` `.pdf` 导出发出 `WebViewCommand::PrintToPdf` 并处理 `WebViewOutcome::PdfExported`。
- **V-04（页签固定、分组、重排与静音）**：固定/取消固定保持固定前缀分区；`move_tab` 保持 `active` 与分区约束；分组创建/分配/折叠正常；静音切换更新状态、徽章与 `SetMuted` 命令。
- **V-05（`.at` 外壳编译与 UI 接线）**：`AutoShellRuntime::from_host` 编译通过，阅读模式横幅可见且可退出，默认页签标题不变。
- **V-06（PLAN-017/018 与回归校验）**：`autoscape_plan025_daily_browsing`、`autoscape_plan010_omnibox_and_tabs`、`autoscape_shell_navigation` 与 `cargo build --offline --bin auto-scape` 全绿；`autoscape_install_preview` 在合并回 `main` 后（具备 `target/ace-node-desktop`）复验。

## 3. 任务清单

- [x] T-01 创建 `plan-026` 工作树、PLAN-026 文档并更新 `.next-id` 与路线图
- [x] T-02 实现 `src/page_tools.rs` 并在 `src/lib.rs` 导出（含单测）
- [x] T-03 接入 `src/browser_shell.rs`、`src/webview_probe.rs`、`src/main.rs`
- [x] T-04 接入 `src/front/app.at`、`src/auto_shell.rs`
- [x] T-05 编写并运行 `tests/autoscape_plan026_export_bookmarks_reader_tabs.rs` 与回归套件
- [x] T-06 独立复审、归档、更新路线图、合并 `main` 并清理工作树

## 4. 复审记录

- 2026-12-20 · stage: new · PLAN-026 r1 · 启动实施（工作树 `D:\autostack\.worktree-plan-026`）。
- 2026-12-20 · stage: review & merge · PLAN-026 r1 · outcome: pass：
  1. **核心交付**：新增 `src/page_tools.rs`（伴生 `BookmarkMetaStore`、Netscape HTML 导入导出与安全过滤、HTML→AutoDown 阅读提取器、Markdown/HTML5 导出、`TabGroup`）；接入 `src/browser_shell.rs`、`src/webview_probe.rs`（`ICoreWebView2_7::PrintToPdf`、`ICoreWebView2_8` 音频/静音、`ExtractReader`、`Ctrl+P`）、`src/main.rs`、`src/front/app.at`、`src/auto_shell.rs`。
  2. **修复与独立复审**：单测捕获并修复 `page_tools.rs` 中闭合标签 `</h1>` 名称解析与全局书签 URL 去重两个真实缺陷；保留 `Bookmark` 结构体与既有 `Sync*` 签名零破坏；`auto-scape` 无新增编译警告；`Cargo.lock` 上游无关变动未混入提交。
  3. **验证结果（全部 PASS）**：
     - `cargo test --offline --lib`：**28/28 PASS（0.42s）**
     - `autoscape_plan026_export_bookmarks_reader_tabs`：**3/3 PASS（40.15s）**
     - `autoscape_plan025_daily_browsing`：**5/5 PASS（39.43s）**
     - `autoscape_plan010_omnibox_and_tabs`：**3/3 PASS（57.15s）**
     - `autoscape_shell_navigation`：**21/21 PASS（3.06s）**
     - `cargo build --offline --bin auto-scape`：**PASS（0.84s）**
