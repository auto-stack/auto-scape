---
plan_id: PLAN-016
status: archived
completion_kind: delivered
feature_name: Windows 网页站点权限
author: [Codex]
created_at: 2026-12-01
updated_at: 2026-12-02
plan_revision: 1
current_step: 5
total_steps: 5
depends_on: [PLAN-008, PLAN-013]
supersedes_spec_components: [docs/specs/auto-shell.md]
new_spec_components: []
touched_goals: []
affects: [autoscape]
---

# [PLAN-016] Windows 网页站点权限

## 0. 变更摘要

见 [ASE 日用浏览与并行依赖](../../design/strategy/ase-m0-delivery-roadmap.md#45-windows-日用浏览与并行依赖)。本计划交付 Windows 独立窗口的网页站点权限。

## 1. 目标

在 Windows 独立窗提供来源可辨的网页权限提示和按站点管理。首批覆盖摄像头、麦克风、定位。用户可允许本次、允许该站点、拒绝，并可从站点权限面板撤销已保存的决策。

## 2. 架构方案

WebView2 适配器保有事件及 deferral，宿主按请求来源和现有页签代次裁定，Auto `.at` 壳定义提示、状态和按钮。遇到真实网页 HWND，用已交宿主浮层接缝呈现并回传同一份宿主操作。网页权限与 ASE 应用授权各走独立入口。

## 3. 技术栈

AutoScape 默认 Auto 外壳、现用 Windows 宿主与 WebView2。按 AutoOS 的 app 独立 clone 规范，源文件在 `D:/autostack/auto-scape` 的 `main` 实施和顺序复审。验证材料及固定依赖的构建快照位于 `D:/autostack/plan-artifacts/plan-016/`。AutoOS 组合检出保留给交付 pin。固定依赖按 `upstreams.json` 实际版本记录。

## 4. 需求分析与背景调查

2026-12-02 用户通过 `/goal 完成 auto-scape的计划016` 授权执行、复审、合同内修复、合入和归档。

基线 `130b327` 的 `src/webview_probe.rs` 保有控制器与环境，当时尚无站点 `PermissionRequested` 接线。`src/browser_shell.rs`、`src/auto_shell.rs`、`src/front/app.at` 提供可信外壳动作和状态。[008](008-windows-standalone-browser-mvp.md) 的独立窗弹层及 [013](013-browser-session-recovery.md) 的故障清理可复用。以 [WebView2 权限事件](https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2permissionrequestedeventargs?view=webview2-1.0.3967.48) 和 [SavesInProfile](https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2permissionrequestedeventargs3?view=webview2-1.0.3650.58) 为接线依据，T-01 核固定 SDK/Runtime 的实际表现。

## 5. 详细设计

- 请求显示由 WebView 提供、经标准 URL 解析校验的请求来源（scheme、host、有效 port）、权限种类及页签。首版只受理受支持的安全顶层同源请求。来源不明、HTTP、跨源子框架和未纳入类型拒绝。操作系统的设备控制继续由操作系统裁定。
- 单次允许只作用于本次已绑定的请求。站点允许/拒绝按 profile、来源和权限种类存储，撤销使下一次请求回到询问状态。T-01 选定唯一持久化权威；若由宿主管理，显式控制引擎持久化、核旧 WebView profile 中已有规则，并实证规则撤销可观察。
- 提示仅属于发起页签。改址、切换到其他页签、关闭、超时或控制器失效使待决请求按明确规则拒绝并完成一次。归还 WebView 独立句柄的清理顺序沿 013，迟到选择无权限效果。同源重复提示有界串行，用户动作经 Auto 壳进入可信宿主。

### 规范增量

| delta_id | 操作 | 目标 | 交付后规则 | 验收 |
|---|---|---|---|---|
| SD-01 | modify | `docs/specs/auto-shell.md` | 记录网页权限信任来源、允许本次与持久决策、按站点撤销及失效回调。 | AC-01–04 |

## 6. 测试设计

验证复用 `tests/autoscape_windows_browser_mvp.rs` 和 `tests/autoscape_session_recovery.rs` 的真窗设施，新增 `tests/autoscape_site_permissions.rs`。真实命令、版本、逐项结果与适用范围见下文和 §9。

T-01 使用 `webview2-com 0.39.1`、Evergreen Runtime `158.0.4370.45`。`pwsh -File scripts/setup-upstreams.ps1 -MirrorRoot <已有固定版本源组>` 成功，四个 pin 为 auto-lang `c2dc31a5`、auto-ui `b5874336`、auto-web `0cfc7c78`、auto-down `456c86ac`。独立 Win32 探针 `cargo build --offline -j 2` 后执行 `python run.py`，exit 0，0.835 秒。WebView2 profile 注入麦克风允许后枚举为 1 条，重设 default 后枚举为 0 条。仅信任受控回环证书，使用虚拟采集设备和定位坐标夹具，摄像头、麦克风返回 live track，定位返回 31.2。禁用引擎保存后同源导航再次请求触发事件，拒绝得到 `NotAllowedError`。不同端口子框架触发 frame 事件，事件 URI 为顶层来源，先于顶层回调处理后页面得到 `NotAllowedError`。因此使用 frame 回调作为身份判据，AutoScape 作为持久化权威，启动先核查并清除引擎旧决策。实体设备清单无摄像头，麦克风为 ToDesk 虚拟端点，Windows 当前摄像头、麦克风和定位隐私项为 Allow。记录 `webview-capability/native-cert.log` SHA-256 `e6c190e8ba17941217b1b4b7b00603ecaea696ef5e19328a54681b1f653b7b02`。

| 用例 | 验收 / 所有者 | 区分性验证 |
|---|---|---|
| V-01 | AC-01 · T-02/T-03 | 受控 HTTPS 真窗实际请求三种权限。核来源、类型和用户动作与真实页面 API 结果。使用隔离设备/测试环境，记录 OS 设备状态，区分宿主准许与设备实际可用。 |
| V-02 | AC-02 · T-02 | 同一来源及不同端口、另一来源、另一个 profile、一次允许及记住决定对照。重启读取已保存决策，撤销后再次申请应显示提示。 |
| V-03 | AC-03 · T-03 | 真实窗口上发请求后立即导航、切页或关页，验证请求收口与迟到点击无效。HTTP、跨源子框架和未知权限负控无授权。正常与窄窗可在网页上操作提示。 |

#### 工作阶段实测（Windows，rustc 1.98.0，debug/test）

| 模块和执行范围 | 结果 | 准备／发现 | 执行 | 收口 |
|---|---|---|---|---|
| 固定依赖源组，`cargo check --offline --locked -j 4` | exit 0 | 固定版本见上 | 151 秒 | 已复用 |
| `cargo test --offline --locked -j 4 --no-run --test autoscape_site_permissions --test autoscape_windows_browser_mvp --test autoscape_session_recovery` | 三个测试入口已编译 | 206 秒，provider `--prep-only` 0.889 秒 | 统一回归留给复审 | — |
| `cargo test --offline --locked -j 4 --no-run --test autoscape_site_permissions` 后直接执行对应 exe（`--test-threads=1 --nocapture`） | 13/13，无忽略，exit 0 | 增量构建 14.93 秒，发现计入运行 | 72.53 秒 | 测试子进程与配置收口计入各例 |

| 新例（`autoscape_site_permissions`，debug/test） | 实际断言 | 秒 |
|---|---|---:|
| `closing_tab_invalidates_one_pending_deferral` | 关最后网页后只完成一次拒绝，旧浮层撤下，新页实际请求源站 | 6.401 |
| `cross_origin_frame_cannot_receive_permission` | 跨端口子框架得到 NotAllowedError，由 frame 回调拒绝且无宿主提示 | 4.986 |
| `default_window_three_real_apis_and_per_request_allow` | 普通窗呈现站点来源和三种请求，同来源两次摄像头需要不同请求，麦克风可拒绝，定位未按权限拒绝 | 6.280 |
| `http_cannot_receive_permission` | HTTP 回环页得到 NotAllowedError，无宿主提示 | 5.206 |
| `legacy_engine_grants_are_erased_before_the_first_page` | 真实 profile 的两条旧引擎允许被清除，不支持的通知请求仍被拒绝 | 5.031 |
| `narrow_window_saves_allow_site` | 520×700 真窗可点选允许该站点，页面得到 live track，profile 文件写入精确规则 | 5.344 |
| `navigation_invalidates_one_pending_deferral` | 导航后旧请求仅完成一次拒绝，旧点击失效，后一网页实际载入 | 5.308 |
| `remembered_allow_does_not_cross_hosts` | 不同主机仍询问，显式允许本次后页面得到 live track | 4.962 |
| `remembered_allow_does_not_cross_ports` | 同主机的不同端口仍询问，显式允许后页面得到 live track | 4.960 |
| `remembered_allow_does_not_cross_profiles` | 原来源在另一 profile 仍询问，显式允许后页面得到 live track | 5.129 |
| `remembered_allow_is_loaded_in_fresh_process` | 新启动进程读取与保存用例一致的规则格式，页面得到 live track 且无浮层 | 4.877 |
| `revoking_from_settings_reprompts_the_site` | Auto 渲染帧显示来源与允许项，通过真实撤销按钮事件写回，页面重新提示并可拒绝 | 8.139 |
| `tab_switch_invalidates_one_pending_deferral` | 切页后旧请求仅完成一次拒绝，旧点击失效，后一网页实际载入 | 5.901 |

普通窗和窄窗的测试检查权限浮层 HWND 位于网页 HWND 上方，并派发到实际弹窗输入处理器。系统隐私项保持原值。产品定位用例接受实时坐标或 Windows 位置不可用/超时，拒绝定位权限错误；坐标夹具由 T-01 验证。收口使用 30 秒定时与 013 进程失效回调，真窗定向测试覆盖导航、切页、关页三个入口。

此前三轮执行分别为 0/7（Windows TCP accept 继承非阻塞导致 TLS 夹具断开，64.62 秒）、3/8（桌面覆盖了点击点、单例组合多个冷启动及最后控制器收口，64.11 秒）、4/8（拆出独立负控前，63.01 秒）。所有超时用例截止为 9.1 秒；保留初始日志与最新结果。关最后页签的反例见 `webview-capability/control-debug.log`，旧环境在新请求排入后发出正常进程退出，旧代码把新页签标为故障。修复后同入口在下一环境正常装载。最终工作证据 `site-fourth.log` SHA-256 `0faee249fb79e0343b32ac83634f6be989dea41d58eccd8e032ac56896381264`，反例 SHA-256 `bd38c255bf1b76285d35429435c7847d5d0100f27de190a36f81f8faf97d6eb0`。

## 7. 验收标准

- AC-01 · work。支持范围内存在真实 WebView 请求、可信来源显示与真实授权/拒绝结果。
- AC-02 · work。单次和持久规则的作用域符合 V-02。权限设置可按来源复查、撤销。
- AC-03 · work。跨来源及过期请求不会获得权限，待决请求和浮层资源按 V-03 收口，既有导航保持可用。
- AC-04 · review。核对冻结实现、产物与实际结果，确认 SD-01 只陈述已验能力。
- AC-05 · merge。归档经审交付、规范和验证范围，登记可消费版本及遗留边界。

## 8. 执行步骤

开始实施时，如当前工具提供任务列表，先登记以下 ID。

- [x] T-01 核权限事件和浮层接缝
  - owner_stage: work。确认固定 Runtime、请求来源/框架证据、受控设备、现有 profile 状态与持久化 owner。AC-01–03。
  - 证据见 §6。网页原生视口复用 008 已用的 Win32 owned popup 接缝，操作由 Auto 壳宿主校验。
- [x] T-02 实现判定与按站点管理
  - owner_stage: work。依赖 T-01。接入宿主决策、重启与撤销，验 V-01/02。AC-01、AC-02。
  - 证据见 §6。按 profile、来源、权限种类持久化，旧引擎规则清除后才开始导航。
- [x] T-03 连接 Auto 提示并验证收口
  - owner_stage: work。依赖 T-01、T-02。调整 Auto 视图及真实网页浮层接线，验 V-01/03 与 008/013 定向回归。AC-01、AC-03。
  - 权限功能定向用例 13/13。F-01 已修复，普通窗和窄窗 008 定向复核均通过。
- [x] T-04 复审产品入口及证据
  - owner_stage: review。依赖 T-03。核真实入口、负控和规范增量。AC-04。
  - 复审绑定 `a6f7959f2ee2e2527cd27422c0f8bb3a0b168d3f` 与固定版本，见 §9 验收结果。
- [x] T-05 落地并归档
  - owner_stage: merge。依赖 T-04。归档实际交付范围、版本和规范，收尾专属工作树。AC-05。
  - 独立仓可消费提交 `a6f7959f2ee2e2527cd27422c0f8bb3a0b168d3f`。完成归档、规范核验与暂存清理，组合发布前置见 §10。

## 9. 复审记录

2026-12-01 · stage: new · PLAN-016 r1 · outcome: pass · next: work（待用户启动 T-01）。本次只起草，实施验证待执行。

2026-12-02 · stage: goal | plan_id: PLAN-016 | plan_revision: r1 | round: 1 | from: new | to: work | status: executing | outcome: pass | worktree: D:/autostack/auto-scape (independent clone, main) | commit: 130b327d1f9441067e9bbe5646a4036aad9374f5 | next: work。沿用用户对完整交付的授权，T-01 已实证。

2026-12-02 · stage: work | plan_id: PLAN-016 | plan_revision: r1 | outcome: pass | worktree_path: D:/autostack/auto-scape | branch: main | base_commit: 130b327d1f9441067e9bbe5646a4036aad9374f5 | code_commit: fbcaca61f10b7a24f02b4ac20e7cf9ac1fd1a4c0 | dependency_revisions: §6 | task_ids: T-01–03 | evidence: §6，13/13 | blockers: 无产品实现阻塞，统一回归归复审 | next_responsible_role: review

2026-12-02 · stage: goal | plan_id: PLAN-016 | plan_revision: r1 | round: 2 | from: work | to: review | status: execution_done | outcome: pass | worktree: D:/autostack/auto-scape | commit: fbcaca61f10b7a24f02b4ac20e7cf9ac1fd1a4c0 | next: review

2026-12-02 · stage: review | review_scope: final | reviewer_identity/limitations: 实施会话内复审，按冻结提交、依赖和独立选择的旧版对照重建结果 | plan_id: PLAN-016 | plan_revision: r1 | outcome: needs_fix | worktree_path: D:/autostack/auto-scape | branch: main | reviewed_commit: fbcaca61f10b7a24f02b4ac20e7cf9ac1fd1a4c0 | base_commit: 130b327d1f9441067e9bbe5646a4036aad9374f5 | dependency_revisions: §6 固定 | spec_inputs: docs/specs/auto-shell.md SHA-256 f648a3940da57559007869e93d949d43e3b6adc9e5269d2852e4e1d47fc6af1e | acceptance_results: AC-01/02 pass，AC-03 权限收口已通过但旧菜单回归待恢复，AC-04 待复核 | evidence: review-regression.log、review-menu-replay.log、baseline-menu.log | next: work

**F-01 · AC-03 / T-03 · 运行环境中可复现的旧验证缺口。** 统一运行中权限 13/13（73.84 秒）、会话恢复 5/5（26.96 秒）、008 导航 6/7（50.45 秒），普通窗原生菜单测试 `p008_v03a_menu_over_webview_normal` 唯一失败。原命令和 exact 复跑均确认鼠标点命中该菜单 HWND，原生输入排队后仍无 `last_clicked_command`，最终只有一个页签（预期两个）。以同一固定依赖和主机从 `130b327` 构建同用例，得到同一断言和 HWND 命中（构建 13.51 秒、运行 4.72 秒），故为输入验证本身的问题。现有测试把 `SendInput` 成功排队当作目标实际收件。在确认原生菜单确实处理点击前，复用同测试已采用的真实 HWND 消息降级路径，保留 Z 序、具体菜单命令和页签数量断言。复核只重跑普通窗和窄窗菜单用例，复用同冻结输入下其余 23 个通过结果。

2026-12-02 · stage: goal | plan_id: PLAN-016 | plan_revision: r1 | round: 3 | from: review | to: work | status: executing | outcome: needs_fix | worktree: D:/autostack/auto-scape | commit: fbcaca61f10b7a24f02b4ac20e7cf9ac1fd1a4c0 | next: work

2026-12-02 · stage: work | plan_id: PLAN-016 | plan_revision: r1 | outcome: pass | worktree_path: D:/autostack/auto-scape | branch: main | base_commit: fbcaca61f10b7a24f02b4ac20e7cf9ac1fd1a4c0 | code_commit: a6f7959f2ee2e2527cd27422c0f8bb3a0b168d3f | task_ids: T-03 | findings_closed: F-01 | evidence: 现有菜单测试先验收处理器隐藏菜单，输入排队但未送达时向同一已验证的原生 HWND 投递。保留原 Z 序、页签、命令及后续网页操作断言。修复仅涉及 008 测试执行器。

2026-12-02 · stage: goal | plan_id: PLAN-016 | plan_revision: r1 | round: 4 | from: work | to: review | status: execution_done | outcome: pass | worktree: D:/autostack/auto-scape | commit: a6f7959f2ee2e2527cd27422c0f8bb3a0b168d3f | next: review

2026-12-02 · stage: review | review_scope: final | reviewer_identity/limitations: 在实施会话内按提交、源文件、日志、基线反例复审 | plan_id: PLAN-016 | plan_revision: r1 | outcome: pass | worktree_path: D:/autostack/auto-scape | branch: main | reviewed_commit: a6f7959f2ee2e2527cd27422c0f8bb3a0b168d3f | base_commit: 130b327d1f9441067e9bbe5646a4036aad9374f5 | dependency_revisions: §6 固定 | spec_inputs: SD-01，`docs/specs/auto-shell.md` SHA-256 `f648a3940da57559007869e93d949d43e3b6adc9e5269d2852e4e1d47fc6af1e`，本计划无新增规范组件和独立 goal ID | acceptance_results: AC-01–04 pass | pending_closeout_gates: AC-05 | findings: F-01 闭合 | next: merge

| 复审范围 | 结果 | 准备与执行时间 |
|---|---|---|
| 冻结首轮统一回归，`cargo test --offline --locked -j 4 --no-fail-fast --test autoscape_site_permissions --test autoscape_windows_browser_mvp --test autoscape_session_recovery -- --test-threads=1 --nocapture` | 权限 13/13，会话恢复 5/5，008 为 6/7，F-01 待修 | 构建 4.452 秒；执行分别 73.84、26.96、50.45 秒；发现与收口计入 |
| F-01 最终修复，`cargo test --offline --locked -j 4 --test autoscape_windows_browser_mvp --no-run` 后复跑 `p008_v03` | 普通窗和窄窗 2/2，过滤 5 个。其余 23 项复用首轮结果，总计 25/25，无未通过项 | 正确入口先清理同名 app target 别名并构建，12.678 秒；2 例执行 11.91 秒（普通窗 5.73、窄窗 6.17），收口计入 |
| 同一实际 profile 关闭和重开，`python verify-restart.py`（临时原生输入助手已编译） | 首次保存站点允许并获得媒体；进程退出后，使用相同 profile 和原有规则字节重开，同一页面 API 成功，无提示，记录 `saved_rule` | 助手准备 0.299 秒；两次实际进入分别 5.851、6.114 秒，包含退出 |

新用例的内容见 §6。冻结复审逐例秒数依表序为 5.803、4.688、6.345、4.884、4.931、7.700、5.737、4.994、4.921、4.951、4.905、8.503、5.467。AC-01 对照有效 HTTPS 三种设备 API；AC-02 对照允许本次、按来源和 profile 持久化、同一实际 profile 重启与撤销；AC-03 对照真实负控、导航/切页/关页和 008/013；AC-04 对照 SD-01、可复验产物及对应源代码。硬件使用合成采集，定位单独核对宿主和设备层。第一次手工重启使用了反例基线共用的 app 文件名，产物核对发现未更新；此尝试不作产品证据。清理 app target 后重建的 app SHA-256 `edb5d4588ba976aa4f4c43f9722c9af5823e30af90cf0054a00cc5627fd414e3`。统一记录 `review-regression.log` 哈希 `d5e8bd2905bf78499c04b18d279a6558478e66a4b40b1ae2b1916345787af196`，最终菜单 `final-menu-bound.log` 哈希 `97ddb307b8eaf896cb1327c13066b53604b75573e66484e82e346d7c9f033076`，重启 `review-restart-bound.log` 哈希 `ea20613410210efb1b19a9b27c8d0ecfe4b47cdee3c793be1e1799e00e0d22c6`。

2026-12-02 · stage: goal | plan_id: PLAN-016 | plan_revision: r1 | round: 5 | from: review | to: merge | status: reviewed | outcome: pass | worktree: D:/autostack/auto-scape | commit: a6f7959f2ee2e2527cd27422c0f8bb3a0b168d3f | next: merge

2026-12-02 · stage: merge | plan_id: PLAN-016:r1 | checkpoint: prepared → landed → canonical_verified | delivery_commit: a6f7959f2ee2e2527cd27422c0f8bb3a0b168d3f | history: `130b327 → fbcaca6 → a6f7959` 均直接追加到 app 独立 clone 的 `main` | canonical: `docs/specs/auto-shell.md`，SHA-256 `f648a3940da57559007869e93d949d43e3b6adc9e5269d2852e4e1d47fc6af1e` | landing_checks: 冻结源和固定依赖的 Windows debug/test 25/25，且同一实际 profile 重启成功。现有本地 `target/debug/auto-scape.exe` 构建于 2026-11-27，属于旧源码；发布为可消费的源提交，安装预览由 PLAN-018 负责。

2026-12-02 · stage: merge | plan_id: PLAN-016:r1 | checkpoint: archived | completion_kind: delivered | archive_path: docs/plans/archived/016-site-permissions.md | checks: Plan 状态及路径相符，008、013 与路线链接在归档父目录可解析；规范仍为已审提交内容；清理操作待完成。

2026-12-02 · stage: merge | plan_id: PLAN-016:r1 | checkpoint: cleaned | outcome: pass | delivery_commit: a6f7959f2ee2e2527cd27422c0f8bb3a0b168d3f | archive_commit: 835a75128aae6af0d342bdf698082f8fccdae930 | guard: `wt-guard.ps1 D:/autostack/plan-artifacts/plan-016` clean | cleanup: 证据已汇总；暂存范围移入 Windows 回收站，原路径不存在（9.088 秒）；独立 clone 的 main 无本计划临时 worktree 或分支；非本计划的既有规划草稿与对象文件保留 | regression: 复用复审的 25/25，落地只改文档与计划编号 | next: done for AutoScape.

2026-12-02 · stage: goal | plan_id: PLAN-016 | plan_revision: r1 | round: 6 | from: merge | to: user | status: archived | outcome: blocked | worktree: D:/autostack/auto-scape | commit: 7000cf8947661d35c26275d742920daee10603fa（已验证 AutoScape 远端与组合检出可获取） | next: user。独立计划已交付，组合推送需要先处理 §10 的既有 AutoOS 基线。

## 10. 待澄清事项

T-01 已完成。AutoOS 同窗与远程应用授权各走独立实施。AutoOS 组合发布前置条件于 2026-12-02 核实。远端 `main` 为 `cdb4883`，尚无 AutoScape gitlink；本地已有 108 个待发布提交，健康闸门发现 24 个既有子模块未初始化。组合发布待基线及子模块健康恢复。

2026-12-02 复核：上述前置已解除。`git ls-remote origin refs/heads/main` 为 `7233348de03c82bf33f1523c7e158ee5af238123`（`chore(apps): pin AutoScape PLAN-016 website permissions`），`git ls-tree origin/main apps/auto-scape` 的 gitlink 为 `6705b3035ae64e44ed35138abc94ccceb3d5a0ba`，与本仓远端 `main` 一致；`apps/auto-scape` 检出停在该提交。AutoOS 本地 `main` 的未初始化子模块为 0，超前的 3 个提交（`15e74dd`、`fae0ba9`、`1f8c0d7`）属 PLAN-064 与 Autonix 安装计划，gitlink 仍为 `6705b30`，不涉及本计划。本计划无遗留。

2026-12-02 · stage: goal | plan_id: PLAN-016 | plan_revision: r1 | round: 7 | from: user | to: done | status: archived | outcome: pass | worktree: D:/autostack/auto-scape | commit: a6f7959f2ee2e2527cd27422c0f8bb3a0b168d3f | composition: AutoOS 远端 `main` `7233348de03c82bf33f1523c7e158ee5af238123` 已 pin `6705b30`，详见 §10 | next: done。017、018 为独立草案。
