# 33 — AutoScape 超越 Chrome 的五波结构性演进设计

> **日期**：2026-12-20 · **状态**：已完成（PLAN-032..PLAN-036 全部交付、合入 main 并归档）
> **前置**：[Design 32 · 日用浏览体验与 AI / Headless 演进设计](32-daily-browser-and-ai-headless.md)（`PLAN-025`–`PLAN-031` 已全部归档合入）
> **关联**：[ASE 交付路线](../strategy/ase-m0-delivery-roadmap.md)

---

## 1. 为什么不是“再造一个 Chrome 克隆”

Chrome 在“通用渲染引擎与扩展生态”上占据历史优势，但在五个关键维度存在结构性包袱：
1. **信息组织停留在平铺页签**：缺少原生工作区、分屏对照、全局模糊命令面板与保护 pinned/audible 的智能休眠。
2. **商业利益与用户隐私天然冲突**：默认放任 URL 追踪参数、明文 HTTP、指纹采集，也不在底层原生提供零配置实时拦截。
3. **凭据与同步强绑定云账号**：缺少无云锁定、端到端认证加密、可携带且对 AI 默认零泄漏的本地零知识保险库与 TOTP。
4. **浏览记忆割裂且对 LLM 不友好**：历史记录只存标题/URL，无法跨页签做本地中英文语义检索与 RAG 上下文合成。
5. **AI 只是外挂侧栏，不是运行时一等公民**：缺少与权限护栏、HITL 接管、AutoDown 蒸馏、本地记忆深度联动的原生多 Agent 并发编排器。

AutoScape 的三内核统一架构（`app://` 原生应用 + `add://` AutoDown 文档 + `http(s)://` WebView2）加上 ACE/AGE/APE 沙箱底座，天生适合在这五个方向**结构性超越 Chrome**。

---

## 2. 五波演进计划总览（PLAN-032..PLAN-036）

| 波次 | Plan | 名称 | 核心交付 |
|---|---|---|---|
| Wave 1 | **PLAN-032** | 工作区、分屏视图、命令面板 `Ctrl+K`、智能休眠与零警告治理 | `WorkspaceManager` 持久化、双栏 `SplitViewState`、`fuzzy_score` 全局命令面板、`TabHibernationManager`、清零 `auto-scape` 全部预存编译警告 |
| Wave 2 | **PLAN-033** | 实时隐私护盾、追踪参数剥离、HTTPS-Only 与 WebView2 真阻断 | `PrivacyShield`、`strip_tracking_params`、`HttpsOnlyMode`（豁免回环）、指纹防御 JS、WebView2 `WebResourceRequested` 接入 `NetRequestEngine` + 广告拦截默认规则包、UI 与 MCP 联动 |
| Wave 3 | **PLAN-034** | 本地零知识加密凭据库、RFC 6238 TOTP 与便携加密同步 | 纯 Rust RFC 4231 HMAC-SHA256 + PBKDF2 + Encrypt-then-MAC AEAD + RFC 6238 TOTP（官方向量校验）、严格源隔离自动填充、AI 脱敏摘要、便携加密同步包 |
| Wave 4 | **PLAN-035** | 本地多语言语义页面记忆与跨页签 RAG 引擎 | `PageMemoryIndex`（中英文 BM25 分块检索、InPrivate/敏感 URL 自动豁免、按域遗忘）、`Ctrl+K` 知识检索联动、跨页签合成与 4 个 MCP 记忆工具 |
| Wave 5 | **PLAN-036** | 多 Agent 并发工作流编排、实时 AI Copilot 侧栏 UI 与全量收口 | `AgentOrchestrator`（有界并发、护栏与 HITL 暂停、AutoDown 压缩与自动入库）、`.at` AI Copilot 侧栏接线、MCP `agent_run_workflow`/`workspace_manage`（总计 32 个工具）与全量回归 |

---

## 3. 核心设计约束

1. **零新增外部 crate 依赖**：全部加密（HMAC-SHA256、PBKDF2、AEAD、RFC 6238 TOTP）、BM25 检索、并发编排均复用标准库与现有 `sha2`。
2. **严格向后兼容**：不破坏既有 `.at` `Sync*`/`Push*` 消息参数数量及顺序，不改变 Region 1 页签带首子布局，不破坏 `resolve_address_with_webview` 严格拒绝契约。
3. **安全底线**：密码库与 TOTP 对 AI/MCP 永不返回明文；InPrivate 与敏感 URL 绝不进入 `PageMemoryIndex`；回环地址（`127.0.0.1`、`localhost`、`[::1]`）绝不强制升级 HTTPS；密码学原语必须通过 RFC 官方向量单测。
4. **`auto-scape` 零警告标准**：自 `PLAN-032` 起保持 `auto-scape` lib/bin/test **0 warnings**。
