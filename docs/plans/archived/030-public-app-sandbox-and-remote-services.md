---
plan_id: PLAN-030
status: archived
feature_name: 公网 `app://` 安全沙箱、Ed25519 发布者验签、缓存配额/更新与远程 ServiceBinding（Tier 3A）
author: [Antigravity]
created_at: 2026-12-20
updated_at: 2026-12-20
plan_revision: 1
current_step: 5
total_steps: 5
---

# PLAN-030: 公网 `app://` 安全沙箱、Ed25519 发布者验签、缓存配额/更新与远程 ServiceBinding（Tier 3A）

## 1. 目标

按 [Design 32 · 日用浏览体验与 AI / Headless 演进设计](../design/autoscape/32-daily-browser-and-ai-headless.md)，完成 Tier 3A 交付（零新增外部 crate，复用 `sha2 = "0.10"`）：

1. **`src/app_sandbox.rs`**：
   - `AppFsSandbox`：AppRealm 目录级文件沙箱（规范化前缀 containment、拒绝绝对路径/`..`/UNC/NUL/符号链接逃逸、字节配额）。
   - `AppSandboxDb`：按 `app_id` 隔离的沙箱数据库存储（`<sandbox_root>/db/<name>.sqlite3` 命名校验、配额限制、原子持久化 KV、清理擦除）。
   - `PrivilegeGate`：默认拒绝（deny-by-default）特权 API 关闸与结构化审计日志。
   - `PublisherTrustStore` + 纯 Rust RFC 8032 **Ed25519** 签名验证（使用 `sha2::Sha512`，经 RFC 8032 §7.1 官方测试向量校验）与 SHA-256 制品摘要核验。
   - `AppCacheManager`：安装式远程 `app://` 缓存配额、驱逐、语义化版本/摘要更新检测与原子切换 UI 摘要。
   - `RemoteServiceBinding` / `ServiceBindingRegistry`：远程逻辑服务绑定（强制 HTTPS 或显式回环测试标记、未验证来源拒绝、租约获取与释放）。
2. **`src/remote_app.rs`**：补充 `verify_signed_manifest` 桥接方法，不破坏现有 PLAN-007/024 公共签名。

## 2. 验收标准（V-01..V-06）

- **V-01（FS 沙箱）**：拒绝路径穿越/`..`/绝对路径/UNC/超配额写入，允许沙箱内读写列举删除。
- **V-02（沙箱 DB 隔离与持久化）**：跨 `app_id` 独立隔离，重新打开后数据完整恢复，支持擦除。
- **V-03（特权关闸与审计）**：远端应用默认拒绝所有特权 API，显式授权后放行并记录审计日志。
- **V-04（RFC 8032 Ed25519 验签）**：通过 RFC 8032 §7.1 官方向量（TEST 1 & TEST 2），验证有效签名清单放行、篡改载荷/未知发布者/错误签名拒绝。
- **V-05（缓存配额与更新检测）**：单应用/全局配额限制、LRU/显式驱逐与更新检查/切换摘要正确。
- **V-06（远程 ServiceBinding）**：仅允许已验证来源与 HTTPS，支持租约获取/释放与未绑定拒绝。

## 3. 任务清单

- [x] T-01 创建 `plan-030` 工作树、PLAN-030 文档并更新 `.next-id` 与路线图
- [x] T-02 实现 `src/app_sandbox.rs`（含 RFC 8032 Ed25519 验签及官方向量单测）并在 `src/lib.rs` 导出
- [x] T-03 在 `src/remote_app.rs` 增加 `verify_signed_manifest` 桥接方法
- [x] T-04 编写并运行 `tests/autoscape_plan030_app_sandbox_and_services.rs` 与回归套件
- [x] T-05 独立复审、归档、更新路线图、合并 `main` 并清理工作树

## 4. 复审记录

- 2026-12-20 · stage: new · PLAN-030 r1 · 启动实施（工作树 `D:\autostack\.worktree-plan-030`）。
- 2026-12-20 · stage: verification & review · 全部验收一次通过（零新增外部 crate，`auto-scape` 仅保留预存 2 条警告：`browsing_data_platform.rs:149`、`downloads.rs:417`）：
  - `cargo test --offline --lib`: 41 passed; 0 failed (0.41s，含 RFC 8032 §7.1 TEST 1 & TEST 2)
  - `cargo build --offline --bin auto-scape`: PASS
  - `cargo test --offline --test autoscape_plan030_app_sandbox_and_services -- --test-threads=1`: 6 passed; 0 failed (0.05s)
  - `cargo test --offline --test autoscape_phase4_isolation_and_abc -- --test-threads=1`: 5 passed; 0 failed (2.53s)
