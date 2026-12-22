# Design 35 — 凭据自动填充 UI、真双栏分屏、离线剪藏批注（AutoNotes FeaturePack）与 AutoLens 混合向量记忆

> 状态：已完成（PLAN-041 ~ PLAN-044 全部交付、合入 main 并归档） · 创建：2026-12-20

## 1. 目标与边界

围绕用户提出的三个核心需求，构建端到端可用、安全可审计、与 AutoStack 生态对齐的四个增量计划：

| 计划 | 交付主题 | 核心边界 |
|---|---|---|
| **PLAN-041** | 凭据自动填充 UI 与严格同源 WebView2 注入 | 复用 `src/credential_vault.rs`（PBKDF2-HMAC-SHA256 + AEAD + RFC 6238 TOTP）；新增自动锁定、同源双重校验注入脚本、脱敏审计日志、`.at` 保险库浮层与钥匙徽章 |
| **PLAN-042** | 真双栏分屏渲染与多 WebView2 混合布局 | 扩展 `SplitViewState` 几何求解器；`render_outlet_content` 真双栏并排渲染（含分隔控制条）；`webview_probe::compute_webview_pane_rects` 支持双 WebView2 与混合内核（WebView2 + 原生 AutoUI）不遮挡裁剪 |
| **PLAN-043** | 离线剪藏批注与 AutoNotes FeaturePack (`notes.fpack/1`) 桥接 | 严格遵循 `auto-notes/docs/specs/notes/{featurepack-service-and-editor,entry-and-knowledge-adapters}.md` 的冻结 7 键来源闭集、真实 SHA-256 `source_hash`（禁 `"v1"` 哨兵）、幂等 `operation_id`、离线 Launcher handoff 与 Jade 快照包 |
| **PLAN-044** | AutoLens 区域/结构采集与混合 BM25 + 向量 RRF 记忆引擎 | 新增确定性 128-dim 双语语义向量器（子词 n-gram + 中英概念桥 + L2 归一化）与可选 OpenAI 兼容远程 embedding；BM25 + Vector RRF 融合；AutoLens 区域 SVG 采集与诚实能力报告（`live_ocr: false`） |

## 2. 安全与生态不变式

1. **零明文泄漏**：保险库密码、TOTP 密钥与主密码不得出现在日志、`nav_log`、审计记录、状态行或 MCP 返回值中；`.at` 输入框在提交与锁定时立即清空。
2. **严格同源双重校验**：自动填充在宿主侧校验 `normalize_exact_origin`，并在 WebView2 注入脚本首行再次校验 `window.location.origin === expectedOrigin`，所有值通过 `serde_json::to_string` 安全转义。
3. **Notes FeaturePack 契约诚实性**：绝不伪造 `"v1"` 哨兵哈希或扩展超过 7 键的闭集来源结构；离线模式下使用标准 Launcher handoff / Jade 快照包，并明确区分本地已保存与已同步收据。
4. **AutoLens 能力诚实性**：未接入外部 OCR/视觉端点时明确返回 `live_ocr: false` 与说明，不伪造识别结果。
5. **零新外部依赖、零 warning**：继续保持 `Cargo.toml` 零新增 crate、`auto-scape` 零编译警告。
