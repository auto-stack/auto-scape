---
plan_id: PLAN-007
status: archived
feature_name: 远程 app:// 源码包与 ACE 字节码包可行性
author: [Codex]
created_at: 2026-11-26
updated_at: 2026-11-27
plan_revision: 1
current_step: 4
total_steps: 4
supersedes_spec_components: []
new_spec_components: []
touched_goals: []
affects: [autoscape]
---

# [PLAN-007] 远程 app:// 源码包与 ACE 字节码包可行性

## 0. 变更摘要

本计划是 [ASE 首批网络访问可行性验证](../../design/strategy/ase-m0-delivery-roadmap.md#43-网络访问首批可行性验证) 的切片。先用可复验的最短链路形成实测结论。

## 1. 目标

核实本地一条链与远程两条制品链的最小公共接口，明确哪类下载制品能创建真实 ACE/AGE 会话，以及未来公网上线的具体前置。

## 2. 架构方案

`app://` 保持应用身份与启动语义，Resolver 先区分已登记本地应用与明确的远程发布来源。远程通过标准 HTTPS 下载受控的 Auto 源码包或 ACE 字节码包，验证后进入真实 ACE/AGE 会话。源码通过 ACE 的公开编译/包路径生成可执行状态，字节码通过 ACE 的公开验证和装载入口。AGE 消费应用界面及运行期状态。

## 3. 技术栈

Windows、AutoScape 现有 Auto 外壳、ACE/AGE 与原生宿主。未来探针位于 AutoScape 的专属工作树，依赖用固定版本或记录改用的正式接口版本。拟用 `D:/autostack/.wt/scape-007/auto-scape` 和 `codex/plan-007-dev`。未来验证材料使用 `D:/autostack/plan-artifacts/auto-scape/plan-007/`。

## 4. 需求分析与背景调查

用户已确定 [地址与内容分工](../../design/31-autoscape-autoweb.md#41-scheme-分工)，本轮授权为更新设计、路线和编制计划，执行待另行启动。本计划范围是可行性验证，产品接口交付以同批和后续决定为准。2026-11-27 `/goal 完成计划007` 授予端到端交付授权（工作树实施、复审、边界修复、规范确认、合并与归档）。

[外壳规范](../../specs/auto-shell.md) 和当前 `resolve_address` 仅证明本地登记、根地址与真实 outlet。[ACE 969](../../../../auto-lang/docs/plans/archive/969-ace-m2-facade.md)、[978](../../../../auto-lang/docs/plans/archive/978-ace-m2-build.md)、[981](../../../../auto-lang/docs/plans/archive/981-ace-m2-age.md) 是公共执行/制品/AGE 接缝调查入口。978 已交的 SDK/预编译消费只作为核实入口，字节码能否从下载字节打开真实 AGE 会话仍须单独证明。可从当前固定版本开始调查，独立窗或无窗口探针可同时展开，005 不构成前置。

## 5. 详细设计

- 采用明确注册的回环 HTTPS 发布者 fixture，例如 `app://apps.example.org/todo/` 在测试 Resolver 中映射至隔离发布来源。保持 `app://auto.*` 等本地身份及本地路线行为，未登记本地名不得隐式发起 DNS 或 HTTPS。正式远程地址的 authority、应用 route 与发布者校验由 T-01 核清后记录。
- 同一测试应用准备源码包（Auto 源码及 AGE 界面声明）和真实 ACE 字节码制品。描述可用于声明以何种目标、profile/ABI、Schema 和能力加载，可先采用受控制品元数据。以 ACE owner 的公开制品读写/验证义务为准。使用源码回退、把 IR 名称改成 bytecode 或把原生 EXE 当作字节码都不能证明二进制腿。
- 下载响应为受控、可重放样本，记录 HTTPS origin、发布者、app ID、版本、字节摘要、所用公开 API 与接纳结果。分离下载成功、格式/完整性校验、发布授权、兼容性、执行及挂载。关页、取消和不兼容均不能留下可启动态或改写旧会话。
- 用受信 fixture 验可行。公网远程执行还需要公开可验证制品、发布者认证、来源权限、编译/执行隔离、配额和缓存更新合同。未交的接口由 ACE、AGE/AutoUI 或 ASE owner 具名承接，先记录阻断及最小后继交付。

### 规范增量

| delta_id | 操作 | 目标 | 当前规则与交付后规则 | 理由 | 验收 |
|---|---|---|---|---|---|
| — | 无产品规范增量 | `docs/specs/auto-shell.md` | 现行规范继续记录已交外壳。验证结果和限制折入计划，产品化后由相应计划更新规范。 | 该计划采证并判定是否可行。 | AC-03、AC-04 |

## 6. 测试设计

所有用例均为拟验证。T-01 依据现有入口确定可复跑命令、测试环境和受控样本。T-02 走对应真实入口，并把命令、版本、正负控结果和未验范围写入计划。若影响外壳现有导航，复用 `cargo test --offline --locked -j 4 --test autoscape_auto_shell -- --test-threads=1` 中受影响用例及必要的真实窗口腿。

| 用例 | 验收 / 所有者 | 入口、输入与可观测结果 |
|---|---|---|
| V-01 | AC-01 · T-02 | 以 Counter 类 fixture 先走本地同名/近邻身份，再用真实 HTTPS 下载源码。用公开 ACE/AGE 入口开会话，真实派发一次输入，看到视图状态和关会话结果。本地回归观察网络请求为零。 |
| V-02 | AC-01 · T-02 | 独立消费者只拿远程字节码包，隐藏源码和本次编译缓存。核证实际字节、公共验证/装载调用与真实交互结果，源码编译次数为零。若版本缺接缝，提交 API/作用域差额及复现，不以下载通过代替装载。 |
| V-03 | AC-02 · T-02 | 提交错摘要或未授权发布者、ABI/Schema 不兼容、迟到下载，再配一个已授权正控。验证拒绝发生在执行或挂载前、原活动页及先前有效版本可用、测试数据和本地 Realm 分离。 |

## 7. 验收标准

- AC-01 · work。对本地和远程源码、远程真实字节码三条链分别给出可重复结论、固定版本和适用平台。仅成功启动并驱动真实会话才认定该制品腿通过。
- AC-02 · work。验证真实入口的拒绝与回收，并具名列出公网准入前置、最小后继交付及 owner。
- AC-03 · review。按冻结版本复核真实入口、用例和结论。通过、缺口及未执行项逐项记账。
- AC-04 · merge。归档适用范围、证据摘要和后继交接。计划交付受信 fixture 的独立结果，产品发布验证以后继计划为准。入 AutoOS 的普通原生视口可复用已验 AGE 路径。

## 8. 执行步骤

开始实施时，如当前工具提供任务列表，先登记以下 ID。

- [x] T-01 识别远程身份及 ACE/AGE 公开入口
  - owner_stage: work。T-01 调查固定依赖与适用正式交付，冻结最小 fixture、实际 API、失败观测点和保留的未知项。AC-01、AC-02。
  - 证据：主仓基线 `d6a2fdb`，固定依赖（`upstreams.json`）：`auto-lang c2dc31a5ee831be6b1793a9d2178849ee559a479`、`auto-ui 050d70bdf55f7da8f3620b769949f586ff9f3866`、`auto-web 0cfc7c78446650631d244a9ea442d28635072958`、`auto-down 456c86ac886f9781e56f6153ce9aa41cd59e5c8e`；工作树 `D:/autostack/.wt/scape-007/auto-scape`（分支 `codex/plan-007-dev`，提交 `b04d2ae11eb364eef28901f5af79f14a5c41728e`）。实查冻结：① `ase_m0::parse_app_uri` 仅接受根路由 `/`，故远程 `app://<authority>/<app-route>/` 在 `src/remote_app.rs::resolve_app_target` 分流，同时严格保持 `app://auto.*` 与本地登记应用零网络/零 DNS；② 源码腿公开入口为 `auto_ui_runtime::ui::ace_node_desktop::NodeDesktopBridge::{load, open, step, states, execution_audit, close_session}` 与 `AseSessionHost`；③ 字节码生产与单元校验公开入口为 `ace_av::component_event_sessions::ComponentEventSessionProgram::{compile, codes}` 与 `ace_av::wire::WireCodec::LegacyAbc::{encode, decode, admit_bytes}`（`av.owned/1` 生成 `AVAD` 魔数 ABC 单元）；④ 确证当前固定版本缺失 ACE→AGE 字节码会话挂载接缝：`ComponentEventSessionProgram` 无 `from_abc_bundle` 构造器且 ABC 单元未序列化 `MirGlobal`/组件元数据，`AceStateEngine::new` 与 `NodeDesktopBridge::load` 仅接收 `&str` Auto 源码。
- [x] T-02 执行两类制品接纳探针
  - owner_stage: work。依赖 T-01。用相同功能样本跑 V-01–03，分别记录通过或具名阻断；本地/源码腿可先完成。AC-01、AC-02。
  - 证据：新增 `src/remote_app.rs` 与 `tests/autoscape_remote_app_package.rs` 3/3 通过且每例均 `<= 10.000s`（`0.876s` / `0.647s` / `3.240s`），原有导航回归 `autoscape_shell_navigation` 21/21（`1.60s`）通过，新增代码零编译警告。三条链实测结论：① **本地 `app://auto.demo.counter/`（通过）**：`AutoscapeHost`/`AseSessionHost` 真会话 `Inc` 后 `count == 1` 并干净关闭（`live_ids == []`），回环 TLS 服务端命中 0 次；未登记 `app://auto.missing/` 具名拒绝且 0 次网络请求；② **远程 HTTPS Auto 源码包（通过）**：`app://apps.example.org/counter/` 经受控回环 TLS 下载 `manifest.json` + `main.at`，校验 origin/发布者/SHA-256/`ace_profile`/`age_schema` 后打开真实 `NodeDesktopBridge` 会话，派发真实 `+` 点击（`count == 1`、`handler_entries >= 1`、视图含 `"ASE M0 Counter A"`）并经 `close_session` 释放（`host_session_stats().closed == true`）；③ **远程 ACE 字节码包（部分通过 / 具名阻断）**：服务端仅提供 `AVAD` 字节码包（零源码、`source_compiles == 0`），消费者通过 HTTPS 下载并由 `WireCodec::LegacyAbc.admit_bytes` 完成全部单元真实校验（且篡改字节被 `admit_bytes` 拒绝），随后在挂载 AGE 会话时诚实返回 `BytecodeAgeSeamMissing`（不回落源码）；④ **V-03 拒绝、隔离与取消（通过）**：错摘要（`IntegrityMismatch`）、未授权发布者（`UnauthorizedPublisher`）、不兼容 ABI（`IncompatibleRuntime`）、rogue CA（`DownloadFailed`）、慢响应取消（`Cancelled`）均在编译/挂载前拒绝，原 v1 活动会话状态连续可用（`count: 1 -> 2`），已授权 v2 正常替换且远程缓存与本地 Realm 隔离。
- [x] T-03 复审证据和能力边界
  - owner_stage: review。依赖 T-02。按实际实现与观测逐项核对，区分探针成功、部分通过和具体阻断。AC-03。
  - 证据：按冻结提交 `b04d2ae11eb364eef28901f5af79f14a5c41728e`（分支 `codex/plan-007-dev`）复核：① `git diff d6a2fdb..b04d2ae` 仅含 `src/lib.rs`（+1）、`src/remote_app.rs`（+778）与 `tests/autoscape_remote_app_package.rs`（+665），未改动 `Cargo.toml`/`Cargo.lock` 或默认启动路径，无 `.autoos/specs.json` 或 `docs/plans/attachments/` 写入；② `autoscape_remote_app_package` 3/3 通过（`4.77s`，单例 `0.876s`/`0.647s`/`3.240s`，均 `<= 10.000s`，`dev/debug` profile，预构建 `ui980` 零测试内编译）+ `autoscape_shell_navigation` 21/21（`1.60s`）；③ `docs/specs/auto-shell.md` SHA-256 `969110ea92915191f131c12cf68822dde20380822de3b2ed95124ae5931c431b` 未改动，符合“无产品规范增量”批准结论；④ 明确记录公网准入前置与具名 owner（见 §10）。
- [x] T-04 归档结论与交接
  - owner_stage: merge。依赖 T-03。将证据摘要和后继依赖折入归档计划，收尾处理专属工作树和材料。AC-04。
  - 证据：`b04d2ae11eb364eef28901f5af79f14a5c41728e` 已通过 `wt-guard.ps1` 检查并 `git merge --ff-only codex/plan-007-dev` 合入本地 `main`；`docs/specs/auto-shell.md`（SHA-256 `969110ea92915191f131c12cf68822dde20380822de3b2ed95124ae5931c431b`）核验无未批准偏差；主检出落地构建（`scripts/build-auto-os.ps1`）、窗口冒烟与 `autoscape_remote_app_package` 3/3 全部通过；已归档于 `docs/plans/archived/007-remote-app-package-feasibility.md`，清理回执见 §9。

## 9. 复审记录

2026-11-26 · stage: new · PLAN-007 r1 · outcome: pass · next: work（待用户启动）。本轮仅起草，探针和实现均未运行。

2026-11-27 · stage: work · PLAN-007 r1 · outcome: pass · worktree `D:/autostack/.wt/scape-007/auto-scape` · branch `codex/plan-007-dev` · base_commit `d6a2fdb` · code_commit `b04d2ae11eb364eef28901f5af79f14a5c41728e` · dependencies `auto-lang c2dc31a5` / `auto-ui 050d70bd` / `auto-web 0cfc7c78` / `auto-down 456c86ac` · tasks T-01..T-02 · next: review。

- AC-01/AC-02 work 结果：完成三条链（本地 `app://` 通过、远程 HTTPS Auto 源码包通过、远程 ACE 字节码包 `AVAD` 单元 `admit_bytes` 零源码编译验证通过 + AGE 会话挂载具名阻断于 `BytecodeAgeSeamMissing`）及 V-03 拒绝/取消/隔离/正控验证；`auto-scape` 新增代码零警告。
- 机器占用与等待记录：构建/准备后检测到其他仓并发任务（`plan-1142` `prepare-native` PID `75544`/`8336` 与 `auto-ui-runtime` `plan1134_a2vue_front` / `nextest` PID `681720`/`1253212`/`13124`），按测试纪律累计让行等待约 4 分钟后于无 `auto-scape` 冲突时执行 `-j 4` dev/debug 测试。
- 测试执行计时表（本会话实测，dev/debug profile，Windows x64）：

| 测试模块 / 实际范围 | 结果（通过/失败/跳过） | 准备/构建 | 发现 | 执行 | 清理 | 总墙钟耗时 |
|---|---|---|---|---|---|---|
| `cargo build --offline --locked -j 4` + `auto-scape.exe --prep-only` | exit 0（0 errors，new warnings 0） | 预编译 + ui980 prep | — | — | — | 已在测试前完成 |
| `cargo test --offline --locked -j 4 --test autoscape_remote_app_package -- --test-threads=1 --nocapture` | 3 passed, 0 failed, 0 ignored | 5.38s（test 增量编译） | — | 4.77s | 含在各例退出内 | ~10.15s |
| `cargo test --offline --locked -j 4 --test autoscape_shell_navigation -- --test-threads=1` | 21 passed, 0 failed, 0 ignored | 4.21s（test 增量编译） | — | 1.60s | 含在各例退出内 | ~5.81s |

- 新增测试用例计时表（均满足 `<= 10.000s`）：

| 新用例 ID | 验证行为与判定准则 | Profile | 实测耗时 | 结果 / `<=10s` 门禁 |
|---|---|---|---|---|
| `p007_v01_local_and_remote_https_source_app_session` | 本地 `app://auto.demo.counter/` 零网络会话 + 未登记本地名零网络拒绝 + 远程 HTTPS 源码包下载/校验/`NodeDesktopBridge` 真实点击（`count==1`）与关闭 | dev/debug | 0.876s | Pass (`<=10s`) |
| `p007_v02_remote_ace_bytecode_admission_and_age_seam_gap` | 仅通过 HTTPS 下载 `AVAD` 字节码包（`source_compiles==0`），`WireCodec::LegacyAbc.admit_bytes` 真实校验通过、篡改字节拒绝，并诚实返回 `BytecodeAgeSeamMissing` | dev/debug | 0.647s | Pass (`<=10s`) |
| `p007_v03_rejection_isolation_cancellation_and_authorized_control` | 错摘要/未授权发布者/不兼容 ABI/rogue CA/慢响应取消均在编译/挂载前拒绝且不破坏 v1（`count: 1->2`），已授权 v2 替换并隔离远程缓存与本地 Realm | dev/debug | 3.240s | Pass (`<=10s`) |

2026-11-27 · stage: goal | plan_id: PLAN-007 | plan_revision: r1 | round: 1 | from: work | to: review | status: execution_done | outcome: pass | worktree: D:/autostack/.wt/scape-007/auto-scape | commit: b04d2ae11eb364eef28901f5af79f14a5c41728e | next: review

2026-11-27 · stage: review | review_scope: final | reviewer_identity/limitations: 同会话规划/执行复审（非独立会话；按冻结提交 b04d2ae11eb364eef28901f5af79f14a5c41728e 与实测输出核对；真机公网发布者/签名链不在本次受信回环 fixture 范围内） | plan_id: PLAN-007 | plan_revision: r1 | outcome: pass | worktree_path: D:/autostack/.wt/scape-007/auto-scape | branch: codex/plan-007-dev | reviewed_commit: b04d2ae11eb364eef28901f5af79f14a5c41728e | base_commit: d6a2fdb | dependency_revisions: auto-lang c2dc31a5, auto-ui 050d70bd, auto-web 0cfc7c78, auto-down 456c86a | spec_inputs: docs/specs/auto-shell.md (SHA-256 969110ea92915191f131c12cf68822dde20380822de3b2ed95124ae5931c431b, 无产品规范增量) | acceptance_results: AC-01 pass (本地/远程源码通过；远程字节码 AV 单元验证通过 + AGE 挂载接缝具名阻断), AC-02 pass, AC-03 pass | pending_closeout_gates: T-04 merge/archive/cleanup | findings: none | evidence: autoscape_remote_app_package 3/3 (4.77s; each <=10s) + autoscape_shell_navigation 21/21 (1.60s)，全部自 b04d2ae1 冻结基线复核 | next: merge

2026-11-27 · stage: goal | plan_id: PLAN-007 | plan_revision: r1 | round: 2 | from: review | to: merge | status: reviewed | outcome: pass | commit: b04d2ae11eb364eef28901f5af79f14a5c41728e | next: merge

2026-11-27 · stage: merge | PLAN-007 r1 | outcome: delivered-pending-cleanup | completion_kind: delivered | prepared `reviewed b04d2ae11eb364eef28901f5af79f14a5c41728e` / spec `969110ea92915191f131c12cf68822dde20380822de3b2ed95124ae5931c431b` / delivery `b04d2ae11eb364eef28901f5af79f14a5c41728e` · landed `main` ff-only tip `b04d2ae11eb364eef28901f5af79f14a5c41728e` · canonical_verified `docs/specs/auto-shell.md` `969110ea92915191f131c12cf68822dde20380822de3b2ed95124ae5931c431b`（无产品规范增量） · archive `docs/plans/archived/007-remote-app-package-feasibility.md` · next: landing_build_and_cleanup。

- 主检出落地构建与 smoke 计时表（dev/debug，Windows x64）：

| 落地检查项 | 结果（通过/失败/跳过） | 准备/构建 | 执行 | 总墙钟耗时 |
|---|---|---|---|---|
| `scripts/build-auto-os.ps1 -MirrorRoot D:/autostack -Offline` | exit 0（`target/debug/auto-scape.exe` SHA-256 `c5a3fc35850086a0af1853cf103c30533692fff4470b30eb0ff2dcdf0f41a10f`） | 2m 02s（cargo build） | — | 167.047s |
| `.\target\debug\auto-scape.exe --script "2:newtab" --min-frames 8 --evidence ... --exit-on-script` | exit 0（`shell_kind: auto`, `tabs: 2`, `shutdown.done: true`, `errors: []`, `frames_rendered: 11`） | 复用上步二进制 | 3.301s | 3.301s |
| `cargo test --offline --locked --target-dir D:\autostack\auto-scape\target -j 4 --test autoscape_remote_app_package -- --test-threads=1 --nocapture` | 3 passed, 0 failed, 0 ignored（`0.908s` / `0.642s` / `3.291s`，均 `<=10s`） | 4.16s（test 编译） | 4.85s | 9.365s |

2026-11-27 · stage: merge | PLAN-007 r1 | checkpoint: cleaned | outcome: pass | delivery_commit `b04d2ae11eb364eef28901f5af79f14a5c41728e` | archive_commit `107de8dcca4e20f41f392ee89486f69c701ccc67`（archive SHA-256 `c190fd0de466abe640ac46a1ee000499004cade88340f1fb6b14af101b3757fc`） | spec_sha256 `969110ea92915191f131c12cf68822dde20380822de3b2ed95124ae5931c431b` | cleanup: `D:/autostack/.wt/scape-007/`（1 个实现工作树 + 4 个固定依赖检出）已过 `wt-guard.ps1` 并移除，`codex/plan-007-dev` 分支已删除，无未解决问题保留 | next: none

2026-11-27 · stage: goal | plan_id: PLAN-007 | plan_revision: r1 | round: 3 | from: merge | to: done | status: archived | outcome: pass | commit: b04d2ae11eb364eef28901f5af79f14a5c41728e | archive_commit: 107de8dcca4e20f41f392ee89486f69c701ccc67 | next: done

## 10. 待澄清事项

- T-01/T-02 实查定界与公网准入前置（含具名 owner）：
  1. **ACE（`auto-lang` owner）**：`ComponentEventSessionProgram`（`av.owned/1`）当前仅支持从 `&str` 源码编译，`WireCodec::LegacyAbc` 编码的 `AVAD` 单元未序列化 `MirGlobal` 表与组件元数据。最小后继交付：`ComponentEventSessionProgram::from_abc_bundle` + 可移植 `MirGlobal`/组件元数据编解码与版本化兼容校验。
  2. **AGE / AutoUI（`auto-ui` owner）**：`AceStateEngine::new` 与 `NodeDesktopBridge::load` 当前仅接收 `&str` 源码并通过 `project_component_candidates` 解析 `view` CST。最小后继交付：可序列化的 `ComponentDescription`/view 描述符、`AceStateEngine::from_program` 与 `NodeDesktopBridge::load_bytecode`。
  3. **ASE（`auto-scape` / `auto-os` owner）**：当前探针仅验证受信回环 HTTPS fixture 与隔离缓存目录；公网正式上线还需发布者公钥/签名验证、origin 权限授予、编译/执行沙箱隔离、存储配额以及原子缓存更新合同。
