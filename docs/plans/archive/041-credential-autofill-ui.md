# PLAN-041: 凭据自动填充 UI 与严格同源 WebView2 注入

> 状态：done · 归属：Design 35 · 工作树：`D:\autostack\.worktree-plan-041` (`plan-041`)

## 目标

将 `src/credential_vault.rs` 的零知识加密凭据库与 RFC 6238 TOTP 接入浏览器外壳 UI 与 WebView2 安全表单填充桥，实现：
1. 空闲自动锁定（默认 300s）与手动锁定；
2. 严格同源脱敏匹配摘要（`AutofillMatchSummary`）与脱敏审计记录（`AutofillAuditRecord`）；
3. `build_webview_autofill_script`：宿主页+页面内双重 `window.location.origin` 校验、`serde_json::to_string` 安全转义、原生 setter + `input`/`change` 事件触发、返回值零明文；
4. `build_login_form_probe_script`：只统计可见密码/OTP 输入框数量，不读取值；
5. `AutoscapeHost`、`src/front/{types,app}.at` 与 `src/auto_shell.rs` 钥匙徽章与保险库浮层（解锁/新增/一键填充/TOTP 预览/删除/锁定）。

## 验收清单

- [x] `credential_vault.rs` 单元测试覆盖脚本同源守卫、特殊字符转义、自动锁定与零明文脱敏。
- [x] 锁定态徽章隐藏匹配计数；解锁后仅精确同源显示匹配数（拒绝 HTTP 降级与子域伪造）。
- [x] 自动填充拒绝跨源目标，精确同源成功记录脱敏审计；`nav_log` / `autofill_audit` / `vault_status` 零明文泄漏。
- [x] TOTP 预览返回 6 位数字；`.at` 运行时可派发 `ToggleVaultPanel` / `VaultUnlock` / `VaultLock`。
- [x] `auto-scape` 保持 0 warnings，`plan041`、`plan034`、`plan025` 与 `cargo test --lib` 全绿。

## 验证结果

- `cargo test --lib`: **57 passed, 0 failed** (0.41s, 0 warnings in `auto-scape`)
- `cargo test --test autoscape_plan041_credential_autofill_ui`: **2 passed, 0 failed** (24.42s)
- `cargo test --test autoscape_plan034_vault_totp_and_encrypted_sync`: **2 passed, 0 failed** (0.62s)
- `cargo test --test autoscape_plan025_daily_browsing`: initial parallel run 4 passed / 1 failed (`p025_v03_per_origin_zoom_isolation_and_persistence`), rerun **1 passed, 0 failed** (0.31s)
- `cargo build --bin auto-scape`: exit 0, **0 warnings in `auto-scape`**
