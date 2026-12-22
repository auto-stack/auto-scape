# 34 — AutoScape 第二批演进设计（日用替换 Chrome 关键摩擦消除）

> **日期**：2026-12-20 · **状态**：已完成（PLAN-037..PLAN-040 全部交付、合入 main 并归档）
> **前置**：[Design 32](32-daily-browser-and-ai-headless.md)（`PLAN-025`–`031`）· [Design 33](33-surpass-chrome-evolution.md)（`PLAN-032`–`036`）
> **关联**：[ASE 交付路线](../strategy/ase-m0-delivery-roadmap.md)

---

## 1. 目标

在已完成三内核外壳、隐私护盾、零知识凭据库、页面记忆与多 Agent 并发编排的基础上，消除用户从 Chrome / Edge / Firefox 切换到 AutoScape 的最后四项日用摩擦（**零新增外部 crate 依赖，保持 `auto-scape` 0 warnings**）：

| Plan | 名称 | 核心交付 |
|---|---|---|
| **PLAN-037** | Chrome / Edge / Firefox 一键迁移向导 | 自动探测本机浏览器 Profile、递归导入 Chromium `Bookmarks` JSON（含文件夹路径、危险协议过滤、全局去重）、RFC 4180 CSV 密码直入零知识 `CredentialVault`、搜索引擎/历史导入与 MCP `migration_import` |
| **PLAN-038** | 沉浸式双语对照翻译与划词百科 | 脚本比例语言检测、`TranslationProvider` trait、离线词表翻译器与可选 OpenAI 兼容端点、保留代码块原样的 AutoDown 双语对照生成、WebView2 安全 DOM 注入/清除 JS、划词翻译一键入库 `PageMemoryIndex`、`.at` 状态栏开关与 MCP `page_translate_bilingual` |
| **PLAN-039** | 内置任务管理器（`Shift+Esc`）与统一资源监控 | 聚合主进程、三内核页签、APE 扩展进程与 AI headless 上下文；保护 `shell:main`/active/pinned/audible；支持一键休眠与终止；WebView2 `Shift+Esc` 转发、`.at` 浮层面板、`Ctrl+K` 入口与 MCP `task_manager_list` |
| **PLAN-040** | 整页长截屏、矢量标注与第二批全量收口 | 基于 CDP `Page.getLayoutMetrics` 的整页/区域截图参数生成、纯 Rust Base64 PNG 校验落盘、原生 `app://`/`add://` 与 PNG 嵌入式 SVG 矢量标注（矩形/高亮/箭头/批注）、MCP `page_capture_full`（总计 **37** 工具）与全量零警告回归 |
