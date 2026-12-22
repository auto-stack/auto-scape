# Design 36: Daily-Driver UX Polish & ZeroOmega Proxy Ecosystem

> 状态：Proposed / Phase 1 Executing (`PLAN-049`)  
> 关联路线图：[ase-m0-delivery-roadmap.md](../../strategy/ase-m0-delivery-roadmap.md) (`r33 §4.8`)  
> 拆分计划：`PLAN-049`（GUI 子系统 / 图标 / 标签截断 / 收藏栏策略 / 加载态与地址实时同步）、`PLAN-050`（内建极简代理与 HTTPS→SOCKS5 一键开关）、`PLAN-051`（APE 插件完全复刻 ZeroOmega）

---

## 1. 问题诊断与根因汇总

实测 `D:\soft\bin\auto-scape.exe`（`05c4e91`）后暴露 7 个影响日用观感与核心网络路由的问题：

| # | 用户反馈现象 | 根因定位 | 归属计划 |
|---|---|---|---|
| 1 | 双击 `auto-scape.exe` 启动会弹出黑色 `cmd` 窗口 | `src/main.rs` 缺失 `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]`，Rust 默认链接为 Console 子系统。 | **PLAN-049** |
| 2 | 网站加载未获得 `title` 时显示完整 URL，超长 URL 把页签撑爆并挤掉 `×` 关闭按钮 | `src/auto_shell.rs::truncate_tab_title` 仅在 `narrow` 模式截断；常规宽度无视觉宽度上限、无 tooltip hint；`src/front/app.at` 页签 `row` 未限制 `max-w`。 | **PLAN-049** |
| 3 | 收藏栏在所有网页都常驻占位 | `BrowserSettings` 与 `AutoscapeHost` 无 `favorites_bar_new_tab_only` 策略，`show_favorites_bar` 默认全页签 `true`。 | **PLAN-049** |
| 4 | 新页面加载时地址栏未实时更新为新 URL | `NavSyncRow.committed_addr` 只读取 `tab.committed_address()`，未优先读取 `tab.pending.target.canonical`；`WebViewOutcome::Started` 也未同步重定向/页内导航起始 URL。 | **PLAN-049** |
| 5 | 从当前页打开新页面时，先看到 Gallery/Blank 而不是新页面加载态 | `ShellTab::title()` 在 `pending` 从 `Blank`/`Gallery` 出发时仍返回旧标题；`auto_shell.rs` 在 `pending` 时仍设 `show_gallery = true` 且无独立动态“加载中”主视图（只有一行静态文字）。 | **PLAN-049** |
| 6 | 缺少完整的日用代理方案与 ZeroOmega 级分流插件 | 底层已有 `ProxyManager` + `LocalPacServer`（PLAN-022），但 UI 面板缺 `proxy_enabled` 总开关、缺 `https=socks5://host:port` 协议映射、缺实时切换体验，也没有正式内置复刻 [ZeroOmega](https://github.com/zero-peak/ZeroOmega) 的 APE 插件。 | **PLAN-050** / **PLAN-051** |
| 7 | 标题栏/任务栏/资源管理器无应用图标 | 仓库无 `.ico` / `.rc` 资源，`build.rs` 未嵌入 PE ICON，`webview_probe.rs` 未发送 `WM_SETICON`，`app.at` Region 1 左侧无品牌图标。 | **PLAN-049** |

---

## 2. 总体架构与分期设计

### 2.1 Phase 1 — `PLAN-049`：日用体验修复（问题 #1/#2/#3/#4/#5/#7）

1. **无黑框 GUI 子系统 + CLI 兼容**：
   - `src/main.rs` 顶部声明 `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]`。
   - 仅当检测到交互 CLI 参数（`--help`/`-h`/`--version`/`-V`/`--mcp-port`/`--remote-debugging-port`/`--prep-only`/`--evidence`）时调用 `AttachConsole(ATTACH_PARENT_PROCESS)` 附着父终端；`--mcp-stdio` / `--adp-stdio` / `--ape-ext-host` 自动继承管道句柄。
2. **多分辨率应用图标（PE + Win32 + 标题栏）**：
   - 新增 `assets/autoscape.ico`（16×16 / 32×32 / 48×48 RGBA 指南针/A 标）与 `assets/autoscape.rc`（`1 ICON "autoscape.ico"`）。
   - `build.rs` 在 Windows MSVC 下查找 `rc.exe` 编译为 `$OUT_DIR/autoscape.res` 并通过 `rustc-link-arg-bin=auto-scape=...` 嵌入 EXE。
   - `src/webview_probe.rs` 通过 `LoadImageW`（资源 ID 1）或回退 `CreateIconFromResourceEx(include_bytes!("../assets/autoscape.ico"))` 设置 `WM_SETICON`（`ICON_BIG` & `ICON_SMALL`）。
   - `src/front/app.at` Region 1 左侧添加品牌 Logo `button`（避免干扰 `plan010` `tab_rows` 对 `row.rounded-md` 的计数契约）。
3. **页签标题截断 + 原生 Tooltip Hint + 固定 `×`**：
   - `truncate_tab_title` 保留 `narrow` 既有契约（`>6` 字截断加 `…`）。
   - 常规模式按视觉宽度（非 ASCII = 2、ASCII = 1）限制在 `MAX_TAB_TITLE_UNITS = 18`；超出截断并拼 Literal `...`，尾部附 AutoUI 原生 tooltip 标记 `\u{EE03}<原完整标题/URL>`。
   - `app.at` 页签 `row` 增加 `max-w-[210px]`，标题按钮增加 `max-w-[172px] truncate`，确保 `h-5 w-5` 关闭按钮恒定可见。
4. **收藏栏默认仅新标签页/首页显示**：
   - `BrowserSettings` 新增 `favorites_bar_new_tab_only: bool`（默认 `true`），同步到 `AutoscapeHost`。
   - 保留 `favorites_bar_visible()` 表示用户总开关（兼容历史测试）；新增 `effective_favorites_bar_visible()` 同时驱动 `ChromeSyncRow.show_bar` 和 `WebViewLayout.show_favorites_bar`（普通网页收起收藏栏后 WebView2 自动向上撑满，无死区）。
5. **实时目标 URL 同步 + 新页签立即切换 + 动态加载视图**：
   - `ShellTab::display_address()` 优先返回 `pending.target.canonical`，其次 `committed_address()`。
   - `WebViewOutcome::Started` 实时更新 `pending.target.canonical`（处理重定向）或页内起始 URL。
   - `ShellTab::title()` 在 `Blank`/`Gallery` 上发起 `pending` 导航时显示目标 `display` / URL 而非“新标签页”或“Gallery”。
   - 新增 `.at` 消息 `SyncLoadingView(bool, str, str)`（不改任何既有消息参数个数）：当从 `Blank`/`Gallery` 加载新页时隐藏 `show_gallery` / `show_outlet`（并保持 WebView2 HWND 隐藏至 `Committed`），渲染居中的动态“加载中”视图（旋转帧 + 目标 URL + 停止加载按钮）。

### 2.2 Phase 2 — `PLAN-050`：完整内建极简代理（问题 #6a）

- **数据模型扩展（`src/proxy_manager.rs`）**：
  - 新增 `ProxyConfig::ProtocolMap { http, https, socks, fallback, bypass_list }`，支持一键生成 Chromium/WebView2 原生语法 `--proxy-server="https=socks5://127.0.0.1:1080;http=http://127.0.0.1:7890"` 及对应 PAC 脚本 `FindProxyForURL(url, host)`（区分 `url.indexOf('https:') === 0` 与 `http:`）。
  - 增加 `proxy_enabled: bool` 总开关与 `last_enabled_policy: ProxyConfig` 记忆：关闭时切至 `Direct`，重新开启自动恢复上次策略。
  - 增加 `ProxyManager::reqwest_proxy_url()` 供宿主 `reqwest`（AI Copilot / 翻译 / Embedding / AutoNotes）按需走同策略代理。
- **UI & 实时生效**：
  - 工具栏/状态栏新增代理状态徽章（直连 / 系统 / SOCKS5 / 分流）及快捷开关弹出层；“网络代理与搜索”面板支持单独填写 `HTTPS 代理（可选 SOCKS5）`、`HTTP 代理`、`绕过列表` 与一键开关。
  - 变更代理时通过 `WebViewCommand::ApplyProxyArgs` 触发 WebView2 环境重建并保留当前页签与 Cookie（沿用 PLAN-020/022 已验合同）。

### 2.3 Phase 3 — `PLAN-051`：ZeroOmega APE 插件完全复刻（问题 #6b）

参考 [zero-peak/ZeroOmega](https://github.com/zero-peak/ZeroOmega)，利用 `auto-ape`（`ape.plugin/v2` + `browser.proxy` 权限门控）构建官方插件 `plugins/zero-omega/`：

- **情景模式（Profiles）**：
  - `DirectProfile`（直连）、`SystemProfile`（系统代理）
  - `FixedProfile`（单一或按协议 HTTP/HTTPS/FTP/SOCKS5/SOCKS4 代理 + bypassList）
  - `PacProfile`（自定义 PAC 脚本 / 远程 URL 拉取并经宿主安全校验）
  - `SwitchProfile`（条件列表：`HostWildcard`、`HostRegex`、`UrlWildcard`、`UrlRegex`、`Bypass`、`False`，按优先级编译为安全 PAC 并由 `LocalPacServer` 托管）
  - `RuleListProfile`（兼容 AutoProxy / Switchy RuleList 文本格式解析，支持 `||domain`、`|url`、`@@whitelist`、`/regex/`）
  - `VirtualProfile`（虚拟情景指向目标情景）
- **交互与生态兼容**：
  - 原生 APE 工具页签：情景管理列表、规则增删改查与拖拽排序、**URL 实时匹配测试器**、一键“为当前站点添加条件”。
  - 标准 **ZeroOmega `.bak` / Options JSON 导入导出**，可无缝迁移用户原有 Chrome/Edge ZeroOmega 配置。
  - 严格权限边界：撤权或卸载插件时，宿主自动回退至 `last_builtin_policy`（零悬空劫持）。

---

## 3. 验收标准

- **PLAN-049**：GUI 子系统零黑框、多分辨率图标可见、超长 URL 页签截断带 `...` 与 `\u{EE03}` hint 且 `×` 恒可见、收藏栏默认仅新标签页/首页显示、打开新页时立即切签并同步新 URL 与动态加载态（不漏出 Gallery/Blank）。
- **PLAN-050**：`https` 走 `socks5://` 配置与一键开关生效并持久化，WebView2 与 `reqwest` 策略一致，MCP 可读写脱敏状态。
- **PLAN-051**：ZeroOmega APE 插件通过 `ape.plugin/v2` + `browser.proxy` 沙箱运行，完整支持 5 类核心 Profile、RuleList 解析、URL 匹配测试与 `.bak` 导入导出，撤权自动回退。
