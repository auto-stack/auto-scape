---
plan_id: PLAN-001
status: archived
completion_kind: delivered
feature_name: AutoScape 外壳 Auto 化
author: [Codex]
created_at: 2026-11-25
updated_at: 2026-11-26
plan_revision: 1
current_step: 6
total_steps: 6
supersedes_spec_components: []
new_spec_components: [docs/specs/auto-shell.md]
touched_goals: []
affects: [autoscape, ase, ace, age]
---

# [PLAN-001] AutoScape 外壳 Auto 化

## 0. 变更摘要

独立 AutoScape 仓的第一份计划。把七区浏览器界面与交互迁到 `.at`，用现有 Rust 原型建立验收基线。开工先证明地址栏、双页签与真实应用视图的完整链路，再扩展到七区。

## 1. 目标

- 实际的浏览器外壳由 Auto 源码定义，ACE 处理外壳事件，AGE/AutoUI 呈现组件。七区包括标题栏和菜单、地址栏、右侧工具栏、页签、收藏栏、主内容区和状态栏。
- 用户可在同一外壳通过地址栏、Gallery 或收藏打开真实应用。导航、会话、持久化及 HTTPS 只读访问延续现有行为。
- 同一浏览器外壳经 Windows 独立窗口与 AutoOS 原生启动链验证。选定版本未达到验收前，Rust 外壳继续作为可运行基线。

## 2. 架构方案

`.at` 外壳负责视图、输入草稿和界面显示状态。现有 ASE 浏览器宿主负责解析、导航提交、每页历史、收藏的持久记录、应用会话和资源释放。外壳发出带类型的操作，宿主返回当前页签、已提交地址、历史可用性、收藏和状态的投影。两个方向均以实际编译和执行结果确定接口。

主内容区消费同一宿主提供的 Gallery 登记、选中应用视图、预览与 AutoDown 文档，保留各自的输入和资源生命周期。Windows 窗口与 AutoOS 虚拟窗口的创建、缩放、关闭和合成沿现有宿主链。确认外壳具备七区行为前，先保留两种实现的验证入口。

## 3. 技术栈

主责仓 `auto-scape`。使用 `upstreams.json` 固定的 AutoLang、AutoUI、AutoWeb、AutoDown 源闭包，以及 ACE AV、AGE/AutoUI 原生控件与现有 ASE 宿主。Windows x64 采用现有锁定 Cargo 构建和 AutoOS DisplayList v2 路径。

实施树拟设 `D:/autostack/.wt/scape-001/auto-scape`，分支 `codex/plan-001-dev`。依赖按固定提交放在验收组的同级目录，有需要时用本机镜像装配；各仓使用真实检出。实施、复审和证据目录由工作阶段确认。

## 4. 需求分析与背景调查

- 用户确认下一步规划 Auto 化外壳，并要求在 AutoScape 仓从 001 建立计划和迁入设计路线。本轮授权是计划与文档迁移，实现和验证均待执行。
- 2026-11-26：用户通过 `/goal 实现计划001` 授予 `/auto-plan-goal` 全链授权（worktree 创建、实现与修复、独立复审、规范合并、计划归档与清理；不授权改变目标、验收标准、依赖锁或跳过复审）。
- 应用基线 `dbb5a964fe621392a7040f42a808bb134b812cc1`。现有 [启动入口](../../../src/main.rs) 支持独立窗口及 `desktop` 模式。[Rust 外壳](../../../src/browser_shell.rs) 中 `AutoscapeHost`、`ShellAction`、`ShellMsg` 和 `AutoscapeWindow` 提供行为基线。现有 [AutoOS 注册入口](../../../src/front/app.at) 已迁为七区 `.at` 浏览器外壳。
- 产品合同来自 [七区设计](../../design/autoscape/browser-shell.md)、[ASE 路线](../../design/strategy/ase-m0-delivery-roadmap.md)、[本地外壳规范](../../../../auto-lang/docs/specs/ase/local-browser-shell.md)、[Gallery 规范](../../../../auto-lang/docs/specs/ase/native-gallery-integration.md)、[HTTPS 只读规范](../../../../auto-lang/docs/specs/ase/autoweb-https-readonly.md) 与 [AutoOS 077](../../../../auto-os/docs/plans/077-autoscape-native-app.md)。编译和 UI 能力按 [ACE/AutoUI 已交付规范](../../../../auto-lang/docs/specs/ace-migration/m2-autoui.md) 与消费版本的实际表现确认。
- [AutoLang 1138](../../../../auto-lang/docs/plans/1138-autoscape-independent-app-migration.md) 的公开冷构建仍有上游固定版本的交付条件，本机冻结镜像可用于接口探针。[AGE 1099](../../../../auto-lang/docs/plans/archive/1099-age-av-mixed-showcase.md) 已归档于其限定验收范围。混合示例仍需单独核实实际组合接口和 SDK 版本，001 首验使用 Counter 与 Clock。

## 5. 详细设计

1. 初始切片从真实窗口启动受检 `.at` 外壳。通过地址栏输入并按回车，触发现有 `AutoscapeHost::navigate`，以宿主回传的提交结果更新显示。然后新建页签打开 Clock，切回原 Counter 并检查原实例的计数。
2. 评估三个独立能力。带字符串和页签身份的事件可准确到达宿主，新增/删除/切换能更新真实动态页签，选中内容区能挂载真实应用视图并把输入还给正确会话。焦点、地址草稿与导航提交的所有权要在同一路径验明，晚到回传须遵守现有代次规则。
3. 接缝通过后迁齐七区。编辑草稿和菜单显隐由外壳管理，已提交地址、历史、收藏与会话留在宿主。导航和应用事件沿现有处理路径。内容区接入 Gallery、教程/源码与 HTTPS 文档，按原生命周期挂载与释放。
4. T-02 把消费版本、实际路径、输入输出、可用能力和首个缺口写入验证记录。若缺同窗内容区宿主、事件交接或焦点等关键能力，定位到具体上游接口和责任仓。具备能力的下游工作按依赖进入。Rust 基线用于定位回归和复跑同一输入。

### 规范增量

| Delta | 操作 | 目标 | 规则与验收 |
|---|---|---|---|
| SD-01 | 新增 | `docs/specs/auto-shell.md` | 验收后记录 `.at` 外壳、ASE 状态及宿主窗口的所有权，已验的输入/会话接口、两种启动模式和实际依赖版本。AC-01～05。 |

## 6. 测试设计

以下均待执行。沿仓库 README 准备 ui980 provider，再按影响范围运行 `autoscape_shell_navigation`、`autoscape_native_gallery` 和 `autoscape_autoweb_readonly` 三个已存在的 Cargo 集成目标。两种启动模式各用隔离的配置、数据和桌面端点，证据记录实际外壳来源、挂载模式、提交序、会话身份和退出结果。

| 用例 | 入口和操作 | 区分性结果 |
|---|---|---|
| V-01 | T-02 接通的产品 Windows 窗口，聚焦地址栏，输入 Counter 地址并按 Enter，点一次 `+`，新建页签打开 Clock，再往返两个页签 | `.at` 事件到宿主恰一次，地址与标题来自真实提交。切回 Counter 保留原会话及计数 1，Clock 隐藏后停止派发，重新选中后校时。 |
| V-02 | 同一路径输入未登记地址，并在导航待提交时停止、关闭或切到另一页 | 旧提交与历史保持，失败可见。迟到结果不会写入其他或已关闭的页签。 |
| V-03 | 两种实际窗口模式验七区，覆盖常规与窄窗、地址栏快捷焦点、菜单和可操作的右侧工具栏 | 控件按预期可见/折叠，选择后的当前页签与内容一致。经七区原生控件操作产生实际状态变化。 |
| V-04 | 从 Gallery 查看 Todo 的教程和源码，再打开实际应用，写入 Unicode 待办、收藏并重启 | 目录和预览零装载，预览和闭包修订对应。重启动作从收藏读回同一待办，快照保持正确，关窗释放最后会话。 |
| V-05 | 由 `.at` 地址栏向隔离回环 TLS 站导航，再验证缓存、失败或停止 | 原生内容区展示已验 AutoDown 文档，保留现有只读准入和失败/取消语义。测试使用进程内隔离信任配置。 |
| V-06 | AutoOS 已有原生入口孵化同一 `.at` 外壳 | 独立进程接入 broker 并出帧，宿主关闭后程序正常退出，无活会话。记录自动化和真人输入的实际覆盖。 |

## 7. 验收标准

- **AC-01 · work**。V-01 从真实 `.at` 控件通过 ACE 触发既有宿主并由 AGE/AutoUI 呈现，输入、真实视口和回传均有证据。
- **AC-02 · work**。V-02/V-03 通过，导航只有一个权威状态来源，七区完整且在两种启动模式中使用同一 `.at` 外壳。
- **AC-03 · work**。V-04～V-06 通过，Gallery、Todo、HTTPS 和关窗回收复用现有入口，核心行为与 Rust 基线对齐。
- **AC-04 · review**。按固定应用及依赖提交复查 AC-01～03，核真实 `.at` 输入、宿主状态与内容挂载，复跑最小链路和反例，核对 SD-01。
- **AC-05 · merge**。依据复审通过的版本落地产品入口、规范和路线。公开依赖可获取后用全新检出验证构建，应用制品确认后由 AutoOS 组合流程更新 pin，记录发布与归档结果。

## 8. 执行步骤

开工时如有任务清单工具，按原 ID 登记下列任务。

- [x] T-01 核消费版本与 Rust 基线
  - owner_stage 为 work。核 `upstreams.json`、`Cargo.lock`、`src/main.rs`、`src/browser_shell.rs`、回归测试和 AutoOS 077。冻结入口、编译身份、证据口并记录 Rust 基线结果。
  - [✅ 已完成 2026-11-26] `D:/autostack/.wt/scape-001/` 检出 `auto-lang c2dc31a5ee831be6b1793a9d2178849ee559a479`、`auto-ui 050d70bdf55f7da8f3620b769949f586ff9f3866`、`auto-web 0cfc7c78446650631d244a9ea442d28635072958`、`auto-down 456c86ac886f9781e56f6153ce9aa41cd59e5c8e`；`rustc 1.98.0 (88d9e12ae 2026-08-18)`；`cargo build --locked` 369.8s、`--prep-only` 2.598s；基线全绿：`autoscape_shell_navigation` 21/21 (53.384s, 含真窗 e2e)、`autoscape_native_gallery` 4/4 (46.205s)、`autoscape_autoweb_readonly` 13/13 (69.879s)。
- [x] T-02 探测 Auto 外壳最小接缝
  - owner_stage 为 work，依赖 T-01。用 `.at` 复现 V-01 所需的焦点、typed 事件、动态页签、状态回传和真实内容挂载。输出通过证据或上游接口缺口，供 AC-01 进入。
  - [✅ 已完成 2026-11-26] `cargo test --locked --test t02_auto_shell_seam_probe` 通过（0.92s；用例耗时 903.404ms）。验证冻结版本无需修改上游即可打通全部 5 接缝：① `PackageStateEngine::new` 编译多单元 `.at`（`types.at` + `app.at`）的 `List<TabItem>`、`input`（`value`/`placeholder`/`oninput`/`onenter`）、带参 `button`（`.SelectTab(tab.index)`）、`mouse-area`（`onmouseenter`/`onmouseleave`）、`outlet` 与 `bind`；② `compile_age_package_widget_runtime` 抽取 `bind` 成员行；③ typed 事件在 AV `on` 处理器执行并产出 `cmd_seq/cmd_kind/cmd_arg/cmd_index`；④ `ClearTabs`/`PushTab` 动态刷新页签视图；⑤ `AseSessionHost` Counter/Clock 会话隔离（`current_session` 挂入 `outlet`、Clock 隐藏零派发与恢复单次校时）及 `ui.focus("#address-input")` 生成 `focus_requests`。注：单文件 `project_component_candidates` 拒绝多单元 `use`，应通过 `compile_age_package_widget_runtime` 抽取元信息。
- [x] T-03 实现地址栏、页签与真实视口
  - owner_stage 为 work，依赖 T-02 的对应接口通过。用现有 `src/front/app.at` 作为产品源入口，接 `src/main.rs`、`AutoscapeHost` 和共享视图；复跑 V-01、V-02。
  - [✅ 已完成 2026-11-26] 实现 `src/front/types.at`、`src/front/app.at`、`src/auto_shell.rs`（`AutoShellRuntime`、`AutoscapeAutoWindow`、`project_auto_view`、`render_outlet_content`），并在 `src/main.rs` 接入 `--shell auto|rust`（默认 `auto`；`rust` 保留对照基线）。`autoscape_auto_shell` 的 `p001_v01_*` 与 `p001_v02_*` 全绿，验证真实 `.at` 地址输入、动态页签、双会话隔离、`outlet` 挂载、未登记拒绝、停止与关页失效。
- [x] T-04 迁齐七区并验证原生行为
  - owner_stage 为 work，依赖 T-03。迁菜单、工具栏、收藏及状态栏并完成 Gallery/HTTPS 内容区接线，跑 V-03～06 及受影响回归，提交 SD-01 候选。
  - [✅ 已完成 2026-11-26] `src/front/app.at` 迁齐七区（菜单与窄窗 `⋯` 收纳、地址栏、右侧工具栏、页签行、收藏栏、Gallery 与 `<outlet>` 内容区、收藏面板、状态栏与 `bind` 快捷键）；提交 SD-01 候选 `docs/specs/auto-shell.md`（SHA-256 `46e802ae53cf428271b36b251c3760c796d8852de34bd7a37f25e0bbb4766ef4`）；全套回归 `autoscape_auto_shell` 10/10、`autoscape_shell_navigation` 21/21、`autoscape_native_gallery` 4/4、`autoscape_autoweb_readonly` 13/13 全绿，新用例均 `<= 10.000s`，提交 `f212e2d42bf2c5ff0ea50a356e92f6ed5ff06ff4`。
- [x] T-05 独立复审冻结提交
  - owner_stage 为 review，依赖 T-04。对照真实入口和验证记录闭合 AC-01～04。具名记录由哪份依赖交付阻挡的用例。
  - [✅ 已完成 2026-11-26] 独立只读子代理（`a9d0040a-4ea6-46d2-af8f-21f8dbd81222`）及复核重放（`p001_v01` 2.545s、`p001_v02` 2.284s，总 9.526s）在冻结提交 `f212e2d42bf2c5ff0ea50a356e92f6ed5ff06ff4` 上返回 `pass`：AC-01～04 与 SD-01 全部闭合，无依赖阻塞项，新用例全部 `<= 10.000s`。
- [x] T-06 落地产品入口和规范
  - owner_stage 为 merge，依赖 T-05 通过。完成 AC-05，更新路线和计划归档收据。
  - [✅ 已完成 2026-11-26] `main` 先提交前置设计迁移（`0a9c95b`），开发分支变基 `f212e2d -> 850f150`（`git range-diff` 1/1 等价）并更新文档/规范链接（`5f9345e`），验证 `scripts/build-auto-os.ps1 -MirrorRoot D:/autostack -Offline` 通过（474.774s）与 `p001_v01` 复跑通过（3.96s 测 / 84.741s 总），`git merge --ff-only` 线性合入 `main`（`5f9345ed6e160d7df8bf2a6524c4a3321a553476`）；规范 `docs/specs/auto-shell.md` SHA-256 `73305bc1688868bf0bacd8a37c6640cc2062d69e8cc179e59081957250e0a21a`；已更新路线与浏览器外壳设计文档，并归档至 `docs/plans/archived/001-autoscape-auto-shell.md`。注：AC-05 公开远端无镜像冷构建待上游固定提交（`auto-lang`/`auto-ui`/`auto-web`）推送 GitHub（1138）；AutoOS 组合仓库 `apps/auto-scape` gitlink 更新待 `auto-scape` 推送远端及 AutoOS 组合流（PLAN-077）。

## 9. 复审记录

2026-11-25 · stage: new · AutoScape PLAN-001 r1 · outcome: pass（起草交接）· next: 获实施授权后进入 T-01。T-01～06 未执行。

2026-11-26 · stage: goal | plan_id: PLAN-001 | plan_revision: r1 | round: 1 | from: new | to: work | status: executing | outcome: pass | worktree: D:/autostack/.wt/scape-001/auto-scape (codex/plan-001-dev) | commit: dbb5a964fe621392a7040f42a808bb134b812cc1 | next: work (T-01..T-04)

2026-11-26 · stage: work | plan_id: PLAN-001 | plan_revision: r1 | outcome: pass | worktree_path: D:/autostack/.wt/scape-001/auto-scape | branch: codex/plan-001-dev | base_commit: dbb5a964fe621392a7040f42a808bb134b812cc1 | code_commit: f212e2d42bf2c5ff0ea50a356e92f6ed5ff06ff4 | dependency_revisions: auto-lang=c2dc31a5ee831be6b1793a9d2178849ee559a479, auto-ui=050d70bdf55f7da8f3620b769949f586ff9f3866, auto-web=0cfc7c78446650631d244a9ea442d28635072958, auto-down=456c86ac886f9781e56f6153ce9aa41cd59e5c8e | task_ids: T-01, T-02, T-03, T-04 | evidence: AC-01(V-01 CPU+真窗)/AC-02(V-02+V-03 七区+窄窗+Ctrl+L)/AC-03(V-04a/b/c+V-05+V-06 桌面协议) 全通过，SD-01 候选 `docs/specs/auto-shell.md` sha256=`46e802ae53cf428271b36b251c3760c796d8852de34bd7a37f25e0bbb4766ef4` | blockers: none | next_responsible_role: review

| Test module / actual scope | Result and executed/excluded counts | Preparation/build | Discovery | Tests | Cleanup | Total wall time |
|---|---|---|---|---|---|---|
| `cargo build --locked` + `auto-scape.exe --prep-only` | pass (debug/incremental + ui980 provider prep) | 3.336s + 0.395s | — | — | — | 3.731s |
| `cargo test --locked --test autoscape_auto_shell -- --test-threads=1` | 10 passed, 0 failed, 0 ignored | 47.29s (test compile) | — | 54.50s | — | 102.007s |
| `cargo test --locked --test autoscape_shell_navigation -- --test-threads=1` | 21 passed, 0 failed, 0 ignored | 38.01s (test compile) | — | 13.84s | — | 52.728s |
| `cargo test --locked --test autoscape_native_gallery -- --test-threads=1` | 4 passed, 0 failed, 0 ignored | 28.36s (test compile) | — | 10.45s | — | 39.643s |
| `cargo test --locked --test autoscape_autoweb_readonly -- --test-threads=1` | 13 passed, 0 failed, 0 ignored | 36.81s (test compile) | — | 33.79s | — | 71.849s |

| New case ID | What behavior and oracle it tests | Profile | Actual elapsed seconds | Result / <=10s gate |
|---|---|---|---|---|
| `autoscape_auto_shell::p001_v01_auto_shell_address_tabs_and_real_outlet` | `.at` 地址输入→ACE/AV→Counter `+`→新建页签 Clock→切回 Counter 保计数 1 与 Clock 隐藏停派发/恢复校时 | test (debug) | 2.180s | pass |
| `autoscape_auto_shell::p001_v01_window_e2e_auto_shell_normal` | 1280×800 独立真窗 `--shell auto` 跑通导航/点击/后退前进/收藏/悬停，核 `auto_shell.ace_dispatches>=8` 与零错误 | test (debug) | 7.395s | pass |
| `autoscape_auto_shell::p001_v02_auto_shell_refusal_stop_and_close_tab` | `.at` 未登记地址拒与失败重试条、草稿不改已提交、`.at` `✕` 停止与关页失效+聚焦请求 | test (debug) | 3.753s | pass |
| `autoscape_auto_shell::p001_v03_seven_regions_narrow_shortcuts_and_focus` | 七区全现、悬停 `mouse-area`、窄窗收藏栏收纳+6字截断+`⋯`菜单、`bind` 快捷键与 `Ctrl+L` 一次聚焦 | test (debug) | 3.617s | pass |
| `autoscape_auto_shell::p001_v03_window_e2e_auto_shell_narrow` | 520×700 窄真窗 `--shell auto` 跑通脚本与收口 | test (debug) | 5.877s | pass |
| `autoscape_auto_shell::p001_v04_auto_shell_gallery_filter_and_previews` | `.at` 目录筛选与 Todo 教程/源码预览（零 guest 装载） | test (debug) | 4.560s | pass |
| `autoscape_auto_shell::p001_v04_auto_shell_todo_input_bookmark_and_close` | `.at` 打开 Todo、Unicode 新增待办、`☆` 收藏、关窗释放（0 lease/worker/owner）与 `todo.json` 落盘 | test (debug) | 8.974s | pass |
| `autoscape_auto_shell::p001_v04_auto_shell_todo_restart_reopen_from_favorite` | 重启宿主持久化收藏→`.at` 收藏栏重开 Todo→`<outlet>` 恢复 Unicode 待办与零泄漏关闭 | test (debug) | 8.228s | pass |
| `autoscape_auto_shell::p001_v05_auto_shell_autoweb_https_and_cancel` | `.at` 地址栏导航隔离回环 TLS→AutoDown `<outlet>` 渲染、`304` 复用、不可信证书拒绝与 `.at` `✕` 取消 | test (debug) | 7.730s | pass |
| `autoscape_auto_shell::p001_v06_auto_os_desktop_protocol_launch` | `--render-mode=desktop` 接入 `RqServe` 管道采纳、出 DisplayList v2 帧、宿主 Close 正常退出 0 与零活会话 | test (debug) | 2.147s | pass |

2026-11-26 · stage: goal | plan_id: PLAN-001 | plan_revision: r1 | round: 2 | from: work | to: review | status: execution_done | outcome: pass | worktree: D:/autostack/.wt/scape-001/auto-scape (codex/plan-001-dev) | commit: f212e2d42bf2c5ff0ea50a356e92f6ed5ff06ff4 | next: review (T-05)

2026-11-26 · stage: review | review_scope: final | reviewer_identity: read-only research subagent a9d0040a-4ea6-46d2-af8f-21f8dbd81222 + review replay in coordinator | plan_id: PLAN-001 | plan_revision: r1 | outcome: pass | worktree_path: D:/autostack/.wt/scape-001/auto-scape | branch: codex/plan-001-dev | reviewed_commit: f212e2d42bf2c5ff0ea50a356e92f6ed5ff06ff4 | base_commit: dbb5a964fe621392a7040f42a808bb134b812cc1 | dependency_revisions: auto-lang=c2dc31a5ee831be6b1793a9d2178849ee559a479, auto-ui=050d70bdf55f7da8f3620b769949f586ff9f3866, auto-web=0cfc7c78446650631d244a9ea442d28635072958, auto-down=456c86ac886f9781e56f6153ce9aa41cd59e5c8e | spec_inputs: docs/specs/auto-shell.md sha256=46e802ae53cf428271b36b251c3760c796d8852de34bd7a37f25e0bbb4766ef4 | acceptance_results: AC-01=pass, AC-02=pass, AC-03=pass, AC-04=pass | pending_closeout_gates: T-06 merge/canonical_verified/archive/cleanup + AC-05 外部远端发布与 AutoOS pin 更新 | findings: none (非阻塞注记: T-06 归档时同步更新 docs/specs/auto-shell.md 内 PLAN-001 归档链接) | evidence: 复审重放 `p001_v01` (2.545s) + `p001_v02` (2.284s) pass，其余复用工作阶段 `f212e2d` 冻结全绿记录（`autoscape_auto_shell` 10/10 均 <=8.974s、`autoscape_shell_navigation` 21/21、`autoscape_native_gallery` 4/4、`autoscape_autoweb_readonly` 13/13）| next: merge (T-06)

2026-11-26 · stage: goal | plan_id: PLAN-001 | plan_revision: r1 | round: 3 | from: review | to: merge | status: reviewed | outcome: pass | worktree: D:/autostack/.wt/scape-001/auto-scape (codex/plan-001-dev) | commit: f212e2d42bf2c5ff0ea50a356e92f6ed5ff06ff4 | next: merge (T-06)

2026-11-26 · stage: merge | plan_id: PLAN-001:r1 | outcome: pass (delivered/archived/cleaned) | checkpoints: prepared(reviewed=f212e2d42bf2c5ff0ea50a356e92f6ed5ff06ff4, rebased=850f1503ac80c7bf2d2ed3b89324cee462ea83e1, range-diff=1/1 equal, delivery_commit=5f9345ed6e160d7df8bf2a6524c4a3321a553476, build_auto_os=pass 474.774s, smoke=pass 3.96s/84.741s) | landed(main=5f9345ed6e160d7df8bf2a6524c4a3321a553476 ff-only) | canonical_verified(docs/specs/auto-shell.md sha256=73305bc1688868bf0bacd8a37c6640cc2062d69e8cc179e59081957250e0a21a) | archived(docs/plans/archived/001-autoscape-auto-shell.md, completion_kind=delivered) | cleaned(wt-guard=clean, worktree D:/autostack/.wt/scape-001/auto-scape removed, branch codex/plan-001-dev deleted, group dir D:/autostack/.wt/scape-001 removed, scratch D:/autostack/plan-artifacts/plan-001 deleted, policy.json updated, holds=[]) | deployment_observation: main 未推送远端，AutoOS `apps/auto-scape` gitlink 仍指向 `dbb5a96`（待推送与 PLAN-077/1138 远端组合刷新） | external_prerequisites: 公开无镜像冷构建待上游固定提交上 GitHub（1138）。

2026-11-26 · stage: goal | plan_id: PLAN-001 | plan_revision: r1 | round: 4 | from: merge | to: done | status: archived | outcome: pass | worktree: removed (cleaned) | commit: 5f9345ed6e160d7df8bf2a6524c4a3321a553476 | next: done

## 10. 待澄清事项

T-02 确认已冻结的 ACE/AGE 组合能否在同一原生窗口完整承接 `.at` 地址栏、动态页签与选中应用视图。若需更新版本，记录最小所需的已交接口或具体缺口及 owner。远端复现沿 1138 核具体固定版本的可获取性。
