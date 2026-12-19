---
plan_id: PLAN-034
status: archived
feature_name: 本地零知识加密凭据库、RFC 6238 TOTP 与便携加密同步包（Wave 3）
author: [Antigravity]
created_at: 2026-12-20
updated_at: 2026-12-20
plan_revision: 1
current_step: 5
total_steps: 5
---

# PLAN-034: 本地零知识加密凭据库、RFC 6238 TOTP 与便携加密同步包（Wave 3）

## 1. 目标

按 [Design 33 · 超越 Chrome 的五波结构性演进设计](../design/autoscape/33-surpass-chrome-evolution.md)，完成 Wave 3（零新增外部 crate、保持 `auto-scape` 零警告）：

1. **`src/credential_vault.rs`**：
   - 密码学原语：`hmac_sha256`（通过 RFC 4231 Test Cases 1 & 2）、`pbkdf2_hmac_sha256`（通过 RFC 6070/7914 向量）、SHA-256 CTR + Encrypt-then-MAC AEAD（常时间 `ct_eq` MAC 校验）、纯 Rust SHA-1/HMAC-SHA1 + RFC 6238 TOTP（通过 RFC 6238 Appendix B `t=59` 官方测试向量）。
   - `CredentialVault`：`<config_home>/vault.enc.json` 主密码派生/加锁/解锁、锁定即清零内存密钥与条目、严格精确源 `autofill_for_origin`（拒绝子域名仿冒与 HTTPS→HTTP 降级）、强密码生成、对 AI/MCP 永不泄漏明文的 `redacted_summary_for_ai`。
   - 便携加密同步包：`PortableSyncPayload` + `export_encrypted_sync_bundle` / `import_encrypted_sync_bundle`（无云锁定，任一字节篡改即失败）。
2. **`src/mcp_server.rs`**：新增 `vault_status` 只读脱敏工具。

## 2. 验收标准（V-01..V-05）

- **V-01（RFC 密码学向量）**：RFC 4231 HMAC-SHA256 TC1/TC2 与 RFC 6238 Appendix B `t=59`（8 位 `94287082` / 6 位 `287082`）精确匹配。
- **V-02（保险库生命周期与防篡改）**：创建/持久化/锁定/解锁/错误密码拒绝/密文篡改拒绝。
- **V-03（严格源隔离）**：子域名仿冒与 HTTP 降级全部拒绝自动填充。
- **V-04（AI 零泄漏与 MCP `vault_status`）**：脱敏摘要与 MCP 工具绝不返回明文密码或 TOTP 密钥。
- **V-05（便携加密同步包）**：加密导出导入往返一致，错密/篡改拒绝，`auto-scape` 保持 0 warnings。

## 3. 任务清单

- [x] T-01 创建 `plan-034` 工作树、PLAN-034 文档与路线图
- [x] T-02 实现 `src/credential_vault.rs` 并在 `src/lib.rs` 导出
- [x] T-03 在 `src/mcp_server.rs` 新增 `vault_status` 脱敏工具
- [x] T-04 编写并运行 `tests/autoscape_plan034_vault_totp_and_encrypted_sync.rs` 与回归套件
- [x] T-05 独立复审、归档、更新路线图、合并 `main` 并清理工作树

## 4. 复审记录

- 2026-12-20 · stage: new · PLAN-034 r1 · 启动实施（工作树 `D:\autostack\.worktree-plan-034`）。
- 2026-12-20 · stage: verification & review · 全部验收一次通过，**`auto-scape` 保持 0 warnings**：
  - `cargo test --offline --lib`: 49 passed; 0 failed (0.41s，含 RFC 4231 TC1/TC2 与 RFC 6238 Appendix B)
  - `cargo build --offline --bin auto-scape`: PASS (0 warnings)
  - `cargo test --offline --test autoscape_plan034_vault_totp_and_encrypted_sync -- --test-threads=1`: 2 passed; 0 failed (1.11s)
  - `cargo test --offline --test autoscape_plan029_guardrails_hitl_copilot -- --test-threads=1`: 2 passed; 0 failed (0.30s)
