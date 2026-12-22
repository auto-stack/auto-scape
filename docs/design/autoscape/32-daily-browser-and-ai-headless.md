# 32 — AutoScape 日用浏览体验与 AI / Headless 演进设计

> **日期**：2026-12-20 · **状态**：已完成（PLAN-025..PLAN-031 全部交付、合入 main 并归档）
> **关联**：[Design 31 · AutoScape / AutoWeb](../31-autoscape-autoweb.md) · [扩展体系与 DevTools 设计](extensions-and-devtools.md) · [浏览器外壳](browser-shell.md) · [AutoWeb 访问协议](autoweb-service-protocol.md) · [ASE 交付路线](../strategy/ase-m0-delivery-roadmap.md)

---

## 1. 背景与目标

AutoScape 已在 `PLAN-001`–`PLAN-024` 交付了 Auto 自举七区外壳、三内核统一导航（`app://`、`add://`、`http(s)://` WebView2）、会话恢复、浏览历史、站点权限、浏览数据清理、AutoGet 下载交接、`browser.proxy` 原语、APE 宿主（Tier-1/Tier-2 隔离）、`adp/v1` 六大诊断域以及纯 `.abc` 远程 `app://` 挂载接缝。

本设计将后续全部产品与 AI/Headless 能力按**三梯队、七个独立计划（PLAN-025..PLAN-031）**系统分解，确保每一阶段都可独立验证、可独立复审归档、对已有契约零破坏。

---

## 2. 三梯队七计划总体架构

| 梯队 | Plan | 名称 | 核心交付范围 |
|---|---|---|---|
| **Tier 1A** | **PLAN-025** | 外壳产品化补齐、高频快捷键与日用浏览体验 | `Proxy` / `APE 扩展工具` / `双内核 DevTools` UI 接入 `src/front/app.at`；Shell + WebView2 全套快捷键转发；页内查找（`Ctrl+F`，三内核统一）；按站点缩放（`Ctrl++/-/0`，持久化 + `SetZoomFactor`）；撤销关闭页签（`Ctrl+Shift+T`）；默认搜索引擎与地址栏实时联想下拉 |
| **Tier 1B** | **PLAN-026** | 页面输出、书签树、阅读模式与收口 | WebView2 `PrintToPdf` / AutoDown 导出；书签文件夹树、Favicon 与 HTML 导入导出；网页→AutoDown 原生阅读模式；页签固定/分组/重排/静音指示；PLAN-017/018 打包与桌面验收收口 |
| **Tier 2A** | **PLAN-027** | ADP v2 跨进程控制协议、CDP 桥接与 Headless 模式 | 跨进程 JSON-RPC/WebSocket 控制网关；WebView2 `CallDevToolsProtocolMethod` 通用桥接；`--headless` 无窗模式、虚拟视口、资源阻断省流模式与并发隔离上下文池 |
| **Tier 2B** | **PLAN-028** | 内置 MCP Server、LLM 语义快照与视觉定位 | `--mcp-stdio` / 本地 HTTP SSE MCP Server；AXTree / VTree / BlockTree 三内核紧凑语义快照 + Ref ID（`@e1`）与增量 Diff；Set-of-Marks 标注截屏；网页→AutoDown 正文蒸馏；智能等待、可操作性检查、对话框拦截、下载捕获与 Trace 录制 |
| **Tier 2C** | **PLAN-029** | AI 安全护栏、人机协同接管与官方 AI Copilot APE 插件 | 域名白名单 / 只读模式 / 高危动作确认闸门 / 间接提示词注入隔离 / 脱敏 `storageState`；HITL Live Handoff（遇登录/CAPTCHA 弹出可见页签人工接管并无缝回交）；官方 AI Copilot 侧边栏 APE 插件与操作录制回放 |
| **Tier 3A** | **PLAN-030** | 公网 `app://` 完整安全沙箱与远程服务绑定 | AppRealm 目录级文件沙箱 + 沙箱 SQLite + 网络特权 API 关闸 + Ed25519 发布者验签 + 安装式缓存配额/换装 UI + 远程 Logical ServiceBinding |
| **Tier 3B** | **PLAN-031** | 多窗口 / 无痕模式、内容拦截原语与跨平台抽象 | 多窗口 + InPrivate 无痕窗口 + 多 Profile；扩展站点权限；`browser.netRequest` 受控拦截原语与广告拦截 APE 插件；`WebEngineBackend` 跨平台 trait 与 AutoOS 桌面合成适配 |

---

## 3. PLAN-025 关键设计约束

1. **严格向后兼容**：
   - `resolve_address_with_webview` 保持严格拒绝非法 URL 与未注册身份的原合同（兼容 `p008`/`p010` 回归）；新增 `resolve_address_with_search` 仅在显式交互入口（`navigate_omnibox`）下对非 URL/非禁止协议词条启用默认搜索引擎路由。
   - 禁止修改现有 `.at` 同步消息（`SyncNav`、`SyncChrome`、`SyncViewport`、`SyncRecovery`、`SyncHistory`、`SyncSitePermissions`、`SyncBrowsingData`、`SyncDownloads`）的参数数量与顺序；新增状态一律走独立消息（`SyncDaily`、`SyncProxyPanel`、`SyncExtensionsPanel`、`SyncDevToolsPanel` 等）。
2. **安全边界**：
   - 搜索引擎 URL 构造使用 RFC 3986 UTF-8 百分号编码；显式协议与危险协议（`javascript:`、`data:`、`blob:`、`file:`、`ftp:`、`http:`、`https:`、`app:`、`add:` 等）绝不回落为搜索引擎查询。
   - WebView2 页内查找 JS 注入严格经 `serde_json::to_string` 序列化查询词，禁止拼接原始字符串。
   - 代理面板与扩展管理面板只经受控宿主方法调用 `ProxyManager` 与 `AutoscapeApeHost`，主 UI 线程不直接执行插件逻辑。
3. **跨内核统一心智**：
   - 页内查找、缩放、DevTools（`F12`）与撤销关闭页签（`Ctrl+Shift+T`）对 `WebView`、`WebDoc`（`add://`）、`Node`（`app://`）保持一致的交互语义。
