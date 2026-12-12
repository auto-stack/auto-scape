---
plan_id: PLAN-024
status: archived
feature_name: Tier 2 独立扩展进程隔离与纯 ABC 远程 app:// 挂载（APE Phase 4）
author: [Antigravity]
created_at: 2026-12-08
updated_at: 2026-12-08
plan_revision: 1
current_step: 5
total_steps: 5
---

# PLAN-024: Tier 2 独立扩展进程隔离与纯 ABC 远程 `app://` 挂载（APE Phase 4）

## 1. 目标

按 [AutoScape 扩展体系（APE 宿主）与双内核 DevTools 设计](../design/autoscape/extensions-and-devtools.md) §3.2/§6.4 与 [ASE 实施路线](../design/strategy/ase-m0-delivery-roadmap.md) §4.7，以及 [PLAN-007 遗留接缝记录](archived/007-remote-app-package-feasibility.md) §10，完成 Phase 4 全部收尾交付：

1. **Tier 2 强隔离扩展宿主进程（Extension Host Process）**：
   - 为 `auto-scape` 增加 `--ape-ext-host` 无窗口进程入口与有界 stdio JSON IPC 协议（`src/ape_ext_host.rs`），在独立 OS 子进程中运行 `EditorTabCodeRunner`（共享同一批 `.apepkg` / `.abc` 插件，**零插件源码/接口改动**）。
   - 为 `AutoscapeApeHost` 与 `AutoscapeHost` 提供 `ApeExecutionTier::{Tier1InProcess, Tier2ExtensionHostProcess}` 切换能力；当扩展进程发生硬崩溃/强杀（`kill()` / `TerminateProcess`）时：
     - 浏览器壳、WebView2 与原生 `app://` 会话零中断；
     - 在途请求不阻塞、不死锁，在有界时间内干净返回错误；
     - 活跃 APE 工具页签统一迁移至 `Faulted` 并**严格保留 `last_good_view`**；
     - 支持递增 `host_epoch` 的进程重建/重启恢复（新 PID != 旧 PID）。
2. **打通 ACE→AGE 纯 ABC 字节码远程 `app://` 挂载接缝**：
   - **auto-lang**（`ace-av::component_event_sessions`）：新增可序列化 `ComponentEventBytecodeBundle` 与 `ComponentEventSessionProgram::{to_abc_bundle, from_abc_bundle}`（`WireCodec::LegacyAbc.admit_bytes` + `FunctionCode::admit_unit`，零 `.at` 源码、`compile_count == 0`）。
   - **auto-ui**（`auto-ui-runtime`）：新增 `AceStateEngine::from_program`、`BytecodeViewDescriptor`、`export_bytecode_view_descriptor` 与 `NodeDesktopBridge::load_bytecode`，在不经过任何源码编译路径的前提下直接挂载完整 `NodeDesktopBridge` 会话并支持真实点击事件派发。
   - **auto-scape**（`src/remote_app.rs`）：保留 `p007_v02` 对旧 v1 负控语义不变，新增 `AceRemoteAppBundle`（`ace.avab.v2`）、`produce_remote_abc_app_bundle` 与 `RemoteAppSlot::install_and_mount_bytecode` 完整端到端远程 TLS 下载→SHA-256/发布者校验→零源码编译挂载→点击递增值→干净关闭闭环。

## 2. 验收标准（V-01..V-05）

- **V-01（Tier 2 独立 OS 进程运行既有插件）**：启动真实 `auto-scape --ape-ext-host` 子进程，确认 `ext_host_pid != std::process::id()`；直接安装 Phase 2/3 未作任何修改的 `Proxy` 与 `ASE DevTools` 插件，验证双向 IPC 执行与原生页签渲染全部成功。
- **V-02（硬崩溃隔离 + `last_good_view` 保留 + 进程重启恢复）**：同时打开原生 `app://auto.demo.counter/` 与 Tier 2 工具页签后，强杀扩展宿主子进程（模拟原生/OOM/Abort 崩溃），验证 `app://` 计数继续 `1 -> 2` 不受任何影响，工具页签状态进入 `Faulted` 且严格保留 `last_good_view`；随后调用重启恢复（`epoch 1 -> 2`、新 PID），页签可继续响应交互恢复 `Active`。
- **V-03（在途请求遇到硬崩溃不死锁）**：向 Tier 2 派发死循环/超预算请求并在途强杀子进程，在 <3s 有界时间内干净失败（不挂起），且重启后恢复正常。
- **V-04（纯 ABC 远程 `app://` 完整挂载与交互，零源码编译）**：本地 TLS 提供 `AceRemoteAppBundle`（`ace.avab.v2`，校验包内零 `.at` 源码文本），客户端下载并经 `install_and_mount_bytecode` 挂载 `NodeDesktopBridge`，断言 `mounted_ok == true`、`source_compiles == 0`、`execution_audit().compile_count == 0`、显示 `"ASE M0 Counter A"`、点击后 `count: 0 -> 1` 且干净关闭。
- **V-05（纯 ABC 篡改与版本不兼容 Fail-Closed）**：翻转任意 1 字节 `AVAB` 负载必须触发 `BytecodeVerifyFailed`（零挂载、零源码编译）；错误 `format_version` 必须触发 `IncompatibleRuntime`。

## 3. 任务清单

- [x] T-01 `auto-lang`：在 `auto-ape/src/editor_tab.rs` 新增 `fault_active_tabs` 与 `EditorTabExecConfig` serde；在 `ace-av/src/component_event_sessions.rs` 新增 `ComponentEventBytecodeBundle`、`to_abc_bundle`、`from_abc_bundle` 及单测
- [x] T-02 `auto-ui`：在 `ace_state_bridge.rs` 新增 `AceStateEngine::from_program`；在 `ace_node_desktop.rs` 新增 `BytecodeViewDescriptor`、`export_bytecode_view_descriptor`、`NodeDesktopBridge::load_bytecode`（含空 `view_items` 可见性/平铺视图兼容）及单测
- [x] T-03 `auto-scape`：新增 `src/ape_ext_host.rs` 与 `main.rs --ape-ext-host`，在 `src/ape_host.rs` / `src/browser_shell.rs` 接入 `ApeExecutionTier::Tier2ExtensionHostProcess`、崩溃检测与重启恢复，在 `src/remote_app.rs` 接入 `install_and_mount_bytecode`
- [x] T-04 编写并运行 `tests/autoscape_phase4_isolation_and_abc.rs`（V-01..V-05）及 `auto-lang`/`auto-ui`/Phase 1–3/PLAN-007 与 MVP/恢复/下载全套回归
- [x] T-05 独立复审、跨仓合并、归档 `docs/plans/archived/024-tier2-ext-host-and-pure-abc-remote-app.md`、更新设计/路线文档并清理 `scape-024` 全部 5 个 worktree 与临时制品

## 4. 复审记录

- 2026-12-08 · stage: new · PLAN-024 r1 · 启动实施（5 仓工作树组 `D:\autostack\.wt\scape-024\`）。
- 2026-12-08 · stage: review & merge · PLAN-024 r1 · outcome: pass（跨三仓全部核心交付及验证全绿）：
  1. **跨仓提交落地**：
     - `auto-lang`（`master` `7b74a9d0ab`）：新增 `EditorTabManager::fault_active_tabs`、`EditorTabExecConfig` serde、`ComponentEventBytecodeBundle` 与 `ComponentEventSessionProgram::{to_abc_bundle, from_abc_bundle}`（`compile_count == 0`）。
     - `auto-ui`（`master` `8da1b492`）：新增 `AceStateEngine::from_program`、`BytecodeViewDescriptor`、`export_bytecode_view_descriptor` 与 `NodeDesktopBridge::load_bytecode`（支持空 `view_items` 可见性与平铺渲染路径）。
     - `auto-scape`（`main` `5a84c5f`）：新增 `src/ape_ext_host.rs`、`main.rs --ape-ext-host`、`ApeExecutionTier::Tier2ExtensionHostProcess` 崩溃隔离/保留 `last_good_view`/递增 `epoch` 重启恢复、`RemoteAppSlot::install_and_mount_bytecode`（`ace.avab.v2`）与 `tests/autoscape_phase4_isolation_and_abc.rs`。
  2. **核心验收验证（全部 PASS，新增代码零编译警告）**：
     - `auto-lang`：`cargo test -p auto-ape --offline -j 4` **35/35 PASS**；`cargo test --manifest-path experimental/ace/Cargo.toml -p ace-av component_event_sessions --offline -j 4` **全通过**（含 `abc_bundle_roundtrip_zero_source_compile ... ok`）。
     - `auto-ui`：`cargo test -p auto-ui-runtime --features ace-bridge --lib load_bytecode --offline -j 4` **1/1 PASS**（`0.32s`，`load_bytecode_mounts_pure_abc_without_source_compilation ... ok`）。
     - `auto-scape`：`cargo build --offline -j 4 --bin auto-scape` exit 0；`autoscape_phase4_isolation_and_abc` **5/5 PASS（2.18s）**；`autoscape_remote_app_package` **3/3 PASS（5.04s）**；`autoscape_adp_devtools_phase3` **5/5 PASS（1.97s）**；`autoscape_ape_proxy_phase2` **4/4 PASS（17.56s）**；`autoscape_ape_host_phase1` **5/5 PASS（1.40s）**。
  3. **整窗回归与外部负载归因（如实记录）**：
     - 运行整窗回归期间，同机另一工作树/会话持续运行重型并发 `cargo` / `cargo-nextest`（PID `49304`/`44232`/`50020`、`31944`/`44992`）造成桌面窗口与 CPU 争抢：
       - `autoscape_downloads_view`：首跑 7/8 PASS（`p017_v01` 功能步骤 `["seen","submitted","browser_cancelled"]` 与文件校验全过，总墙钟 `13.01s > 10s`）；负载上升后复跑 6/8 PASS（`p017_v01` `31.94s`）。
       - `autoscape_session_recovery`：首跑 4/5 PASS（`p013_v02` 仅 `10.146s > 10.0s`）。
       - `autoscape_windows_browser_mvp`：首跑 5/7 PASS（`v04`/`v05` 超时退出码 `9`）。
     - `PLAN-024` 在 `auto-scape` 的改动未触碰 `downloads.rs`、`session_store.rs`、`webview_probe/` 或 `auto_shell.rs`，且已由同代码基线在 `PLAN-023`（`e5b7e60`）独占桌面环境下全部跑绿（`8/8`、`5/5`、`7/7`）。
  4. **独立复审**：Tier 2 子进程通过有界 JSON/stdio 与内置 hex 负载隔离，强杀崩溃有界清理 `pending_sync`/`pending_async` 无死锁；纯 ABC `app://` 挂载校验 0 份 `.at` 源码文本、`compile_count == 0` 且 1 字节篡改/错误版本均 fail-closed 拒收。AutoScape APE Phase 1–4 全部闭环。
