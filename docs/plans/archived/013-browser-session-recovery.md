---
plan_id: PLAN-013
status: archived
feature_name: Windows 浏览会话恢复与故障隔离
author: [Codex]
created_at: 2026-11-27
updated_at: 2026-11-27
plan_revision: 1
current_step: 6
total_steps: 6
supersedes_spec_components: [docs/specs/auto-shell.md]
new_spec_components: []
touched_goals: []
affects: [autoscape]
---

# [PLAN-013] Windows 浏览会话恢复与故障隔离

## 0. 变更摘要

在 Windows 独立窗口保存最近一次可恢复的页签组。浏览器重新启动后可显式恢复页签。WebView2 进程故障时，让受影响页签可重试，并保住本地应用与外壳。

## 1. 目标

- 正常关闭和进程异常退出后，都能恢复最近已保存的页签地址、打开类型、顺序与选中页。
- 恢复由用户触发，前台按现有路径导航，后台页签等选中再装载。
- 网页渲染进程故障和共享 WebView 浏览器进程故障各有正确的影响范围与恢复路径。原生 Gallery、AutoDown 和已驻留应用继续可用。

## 2. 架构方案

`AutoscapeHost` 维护浏览器会话的持久化快照和恢复状态。快照独立于收藏、WebView2 profile 和 ASE 业务数据。Auto 外壳 `src/front/app.at` 声明用来恢复、放弃或重试的界面与动作，`src/auto_shell.rs` 负责投影与回传。Windows WebView2 适配层捕获进程故障并发送带有页签和运行代次的失效信号；宿主管理影响范围和重开。

## 3. 技术栈

Windows 独立窗口、Auto 外壳、现有 ACE/AGE、WebView2 Evergreen。以 `upstreams.json` 当前固定版本为准（`auto-ui b5874336`），优先复用公开宿主接口与已有原子写。拟用工作树 `D:/autostack/.wt/scape-013/auto-scape`、分支 `codex/plan-013-dev`，验证材料用 `D:/autostack/plan-artifacts/auto-scape/plan-013/`。

## 4. 需求分析与背景调查

用户授权制定 013；2026-11-27 用户通过 `/goal 完成计划013` 授权端到端交付（work -> review -> merge/archive/cleanup）。基线为 AutoScape `3469de5`。参见 [外壳规范](../../specs/auto-shell.md)、[008 的混合导航](008-windows-standalone-browser-mvp.md)、[010 的启动和空白页](010-blank-new-tab-tab-height-and-omnibox.md) 及 [012 的聚焦合同](012-omnibox-focus-select-all-and-auto-input-shift.md)。

- `src/browser_shell.rs` 的 `ShellTab` 保存已提交页、待提交导航、历史和活动身份。`HistoryRoute` 已区分 App、AddDoc、WebView 和 AutowebLegacy。`BookmarkStore::save` 用 `auto_lang_core::state_file::atomic_write`，现有窗口关闭路径经 `src/main.rs` 与 `AutoscapeHost::close_all` 收口。
- `src/webview_probe.rs` 已持有 WebView2 环境与每页签控制器和回调。`WebViewOutcome` 处理导航失败，源码尚无 `ProcessFailed` 或 `BrowserProcessExited` 订阅。一个渲染进程可能影响多个 WebView，共享浏览器进程退出可能使整个环境失效，两类事件需要分别处理。 [WebView2 进程故障文档](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/process-related-events)
- 013 范围是单个 Windows 独立窗口的浏览上下文。多窗口恢复、跨重启完整历史、站点下载/权限界面和远程应用执行归后续。AutoOS 同窗继续并行。现有依赖已能开始 T-01，不以外部表面或远程字节码接线为前置。

## 5. 详细设计

### 5.1 最近会话的保存和恢复

- **拟议的产品默认**是启动显示 Gallery。若上次存在可恢复的页签组，正常退出后提供「恢复上次会话」，异常退出后在 Gallery 显示恢复提示和放弃入口。只启动并关闭 Gallery 保留未决候选。显式恢复或放弃消费该候选，实际开始新的浏览后，以本次最新可用快照作为下一次恢复来源。放弃后后续启动不会重新提出同一记录。
- 快照只记录版本、关停状态、页签顺序、选中项及最后已提交的可重开地址与路由。支持登记的本地 `app://`、`add://`、普通网页、以 HTTPS 转交的 AutoDown、旧只读路线和 `about:blank`。跨重启为恢复页建立新的历史起点。同一地址通过不同路由打开时，按保存的路由恢复。地址草稿、待提交目标、网页表单或 POST 请求、脚本与应用输入不入快照。
- 从已提交导航、新建、切换和关页等宿主变化采集一致快照，正常关窗有最后一次提交与释放。异常退出只恢复最后一份成功提交的快照。T-01 核实检查点发布边界、原子替换和关闭次序。使用配置根下独立的版本化文件（新），同一配置根只有会话写入者，第二进程保有正常浏览能力；活跃写入者不能被误判为崩溃。快照损坏、未知版本或写失败可诊断并保留可用的旧状态，默认 Gallery 可打开。
- 用户触发恢复后一次重建页签元数据，复核有效目标并选回对应页签。前台页以现有导航重新打开并接受 TLS、媒体和应用准入。后台仅保有恢复目标，首次激活才装载。不可打开的条目给出错误或可关闭占位，其他可用页签顺序保持。

### 5.2 网页进程故障与资源

- 用 WebView2 `ProcessFailed` 识别受影响的页签或共享环境。渲染进程退出仅修改有故障证据的页签。共享浏览器进程异常退出时标记该环境的 WebView 页签，并处理 `BrowserProcessExited` 与页签事件可能乱序或重复到达。正常关窗的资源释放不显示崩溃提示。
- 故障页保有当前地址与既有历史边界，清除失效待提交工作。通过 Auto 外壳显示「重试」，网页子窗不得挡住恢复操作。重试以当前记录重新导航，在需要时用已隔离的新控制器或环境重建；沿用同一 profile 与既有 TLS 校验。受影响页外的原生内容保持可输入，未受故障影响的网页也可继续工作。
- 区分导航代次、页签与 WebView 环境或控制器身份，旧回调不写入已关闭或已经重建的页签。关闭故障页签或窗口后，释放本会话持有的回调、控制器和窗口资源。恢复失败可继续手动重试，不自行循环。

### 规范增量

| delta_id | 操作 | 目标 | 当前规则与交付后规则 | 理由 | 验收 |
|---|---|---|---|---|---|
| SD-01 | modify | `docs/specs/auto-shell.md` §1–§3 | 增加独立窗快照所有权、启动和恢复、已提交路由、故障隔离及收口。按固定版本核允许的依赖面。 | 使浏览器会话恢复可被正常入口与回归共同验证。 | AC-01 至 AC-04 |

## 6. 测试设计

实施验证使用既有 `--config-home`、`--evidence`、回环 HTTP/TLS 及进程级启动测试。计划新增定向用例，入口拟为 `tests/autoscape_session_recovery.rs`（新）。准备与执行命令为 `cargo build --offline --locked -j 4 --bin auto-scape --tests`、`./target/debug/auto-scape.exe --prep-only`，然后 `ACE_NODE_DESKTOP_PREPARED_RUSTC="rustc 1.98.0 (88d9e12ae 2026-08-18)" AUTO_UI_ASE_M0_E2E=1 cargo test --offline --locked -j 4 --no-fail-fast --test autoscape_session_recovery --test autoscape_windows_browser_mvp --test autoscape_auto_shell -- --test-threads=1`。构建与测试分开。

#### 实施验证记录（2026-11-27，debug/dev 配置，worktree `D:/autostack/.wt/scape-013/auto-scape`）

| 范围 | 修订 | 结果 | 执行耗时 | 备注 |
|---|---|---|---|---|
| 构建 `--bin auto-scape --tests` | `a73d303` 前 | exit 0 | 45.3s | auto-scape crate 自身 0 警告；其余为上游 crate 既有警告 |
| `autoscape_session_recovery` | `39c3430` | 5 passed / 0 failed | 20.81s（进程 25.4s） | 最终修订完整重跑，运行时机器无其他 cargo/rustc |
| `autoscape_auto_shell` | `a73d303` + 测试文件未提交改动 | 10 passed / 0 failed | 56.72s | 既有 PLAN-001 用例；需 prep 前置。其后两次提交仅改 `tests/autoscape_session_recovery.rs`，`src/` 未变，证据复用 |
| `autoscape_windows_browser_mvp` | 同上 | 7 passed / 0 failed | 59.05s | 既有 PLAN-008 回归；证据复用理由同上 |

新增用例（最终修订 `39c3430`，debug）：

| 用例 | 行为与判定 | 实测 | 结果 / ≤10s |
|---|---|---|---|
| `p013_v01_normal_restart_lazy_restore_and_route_fidelity` | 正常收口后重启：首帧 Gallery、候选 5 页签且选中索引 1；仅启动关闭 Gallery 不消费候选；恢复后地址/标题/顺序/选中保真，会话装载计数差值为 1（仅前台 Counter），切入 Todo 后为 2，恢复页历史长度为 1；同一 HTTPS 地址按 `WebView` 与 `AutowebLegacy` 两种路由分别恢复 | 3.693s | pass |
| `p013_v02_abnormal_exit_recovery_and_dismiss` | 真窗子进程提交 Clock 后停在未完成的 `/slow` 请求上，被 `kill` 强制结束；重启判定 `crashed`，候选仅含已提交的 Clock；再次真窗恢复 `load_state=loaded_crashed`、`restored_count=1`、无 pending；放弃后复启无候选；服务器 `/slow` 计数为 1（无重放） | 7.439s（kill 3.8s / 恢复窗 3.6s） | pass |
| `p013_v03_corrupt_version_write_failure_and_dual_instance` | 缺失/截断/未知版本快照：Gallery 可打开、产生 `session:` 诊断、坏文件不被覆盖；写失败覆盖：磁盘保留上一有效快照；同配置根双实例：第二实例只读、不误判活跃写入者为崩溃、不覆盖 `session.json` | 0.159s | pass |
| `p013_v04_renderer_process_fault_and_retry` | 隔离 profile 内真实终止 RENDERER 进程；`fault_events` 非空；重试后标题求值为 `Session Page 1`、`webview_crashed=false`、历史长度仍为 2 | 4.502s | pass |
| `p013_v05_browser_process_exit_isolation_and_cleanup` | 真实终止 BROWSER 进程：两网页页签被标记恰好一次（`marked 2 webview tab(s)`），原生 Counter 页签可点选，重试后恢复；`live_controllers=0`、`closed_cleanly=true`；注入重复 `BrowserProcessExited` 与旧代次 `ProcessFailed` 均被丢弃 | 4.930s | pass |

时序观测与局限（如实记录）：

- **负载敏感**。本机同日有其他会话持续运行 `cargo nextest run -p ace-av`、`cargo nextest run -p auto-ui-runtime` 与 release 构建。受扰轮次中 V-04 实测 **11.200s**（超过 10s 门，`t04-run4`），同一脚本手工分段计时在 5.7–9.5s 间波动，裸启动同一脚本 4.29s 与 16.34s 各一次；机器空闲时 V-04 为 4.4–4.5s。成因是外部 CPU 争用，固有成本为真窗内两次 WebView2 环境创建与页面装载。未改动用例规模或断言来规避； review/merge 的正式计时需在无并行构建时取得。
- 受扰轮次中 `p008_v01a/v01b/v03a/v03b` 四个既有用例曾以超时失败（`t04-run4`），空闲重跑 7/7 通过（`t04-run5`、`t04-run6`），属环境争用而非回归。
- V-02 初版用 `drop(host)` 模拟异常退出且耗时 27.5s，已改为真实 `kill` 子进程并收敛到两个进程内宿主加两个真窗子进程。
- V-01 的路由保真段在 `desktop_mode`（不启动 Edge）下只验证恢复目标的 `is_webview`/路由标志；后台网页页签的惰性装载以 `deferred_restore`/`pending` 标志与 guest 装载计数证明，未对真实 WebView2 后台页做 HTTP 请求计数。
- V-04 的未受影响正控只有驻留原生 Counter（脚本内点击成功），没有第二个网页作为正控。
- V-05 真窗段未覆盖「故障后不重试、直接关闭窗口」的单独分支；洁净收口由重试后关窗与 `live_controllers=0` 覆盖。

| 用例 | 验收 / 所有者 | 真实入口和区分性断言 |
|---|---|---|
| V-01 正常重启 | AC-01 · T-02 | 独立窗打开 Gallery、网页、ADD、Todo 及空白页并选指定页。正常关窗再用同一隔离配置启动。首帧 Gallery；点恢复后核地址、类型、顺序和选中项。后台计数证明未创建多余 WebView/guest 或发送后台请求。首次切入后台页才装载。另用两个相同 HTTPS 地址但不同路由的样本验证路由保真。 |
| V-02 意外退出 | AC-01 · T-02 | 在可核对的检查点后让测试自有 AutoScape 进程非正常退出，并留一条未完成慢请求。重启核提示与恢复后仅见已提交目标；点放弃后复启无同一提示。尚未选择就再次重启时，候选仍可恢复。服务器记录无表单提交重放。 |
| V-03 快照失败与冲突 | AC-02 · T-02 | 用缺失、截断及未知版本的快照，以及可重复的发布失败和同一隔离配置根的双实例正控。验证 Gallery、收藏和 Todo 仍可用，失败不覆盖上一可用快照，第二实例不改活跃会话状态。 |
| V-04 渲染器故障 | AC-03 · T-03 | 在隔离测试 profile 触发实际 WebView 渲染进程故障。核收到的事件和受影响页，实点重试，确认页面能再次交互，历史未增条。用独立网页或经事件证明未受影响的网页及驻留 Counter 作正控。 |
| V-05 共享浏览器进程退出 | AC-03 · T-03 | 触发隔离 profile 的真实浏览器进程异常退出。核同环境多个网页只标记一次且均可按需重新打开，原生页签在故障和恢复期间可操作。验证重复或旧代次回调不会污染新环境，正常关闭后无遗留控制器或错误提示。 |

## 7. 验收标准

- AC-01 · work。V-01、V-02 证明正常、意外退出时按用户选择恢复或放弃，并保持地址、打开类型、顺序、选中页及惰性装载。
- AC-02 · work。V-03 证明持久化故障、安全回退与同配置多进程隔离。记录写入时序与读回结果。
- AC-03 · work。V-04、V-05 证明真实网页故障、影响范围、重试、历史连续及资源释放。测试注入用于回调边界，真实故障仍需真实环境证据。
- AC-04 · review。以冻结实现独立核对默认路径、回环与真窗记录、既有 008 回归及 SD-01。
- AC-05 · merge。将经审实现和规范合入，归档 013 检查点、故障处理证据与适用范围。

## 8. 执行步骤

开始实施时，如当前工具提供任务列表，先登记以下 ID。

- [x] T-01 核会话写入和真实故障入口
  - owner_stage: work。核 `AutoscapeHost::close_all`、`BookmarkStore`、WebView2 状态与关闭方法。记录快照发布顺序、配置所有权、真实事件复现方法和测试取证点。AC-01–03。
  - 证据（2026-11-27）：工作树 `D:/autostack/.wt/scape-013/auto-scape`（分支 `codex/plan-013-dev`，基线 `3469de5`）及固定上游就绪；`BookmarkStore::save` 使用 `auto_lang_core::state_file::atomic_write`；`AutoscapeHost::close_all` 在主线程收口释放 guest 与 WebView2；`webview2-com 0.39.1` 提供 `ProcessFailedEventHandler`、`BrowserProcessExitedEventHandler` 与 `ICoreWebView2Environment8::GetProcessInfos` 可用于真实进程故障隔离与测试终止验证。
- [x] T-02 实现快照、启动提示和按需恢复
  - owner_stage: work。依赖 T-01。通过 `src/browser_shell.rs`、`src/main.rs` 与 `src/front/app.at` 的宿主投影接线。以 V-01–03 收口。AC-01、AC-02。
  - 证据（2026-11-27）：新增 `src/session_store.rs`（`SessionStore` + `SessionLock` Windows `share_mode(0)` 单写入者锁 + 版本化 `session.json` 原子写），接线至 `src/browser_shell.rs`、`src/auto_shell.rs`、`src/front/app.at` 与 `src/main.rs`。待 T-04 跑通 V-01–03。
- [x] T-03 接入 WebView2 故障隔离和重试
  - owner_stage: work。依赖 T-01。修改 `src/webview_probe.rs` 与宿主导航投影。以 V-04/05 验证重试和释放。AC-03。
  - 证据（2026-11-27）：`src/webview_probe.rs` 已订阅 `add_ProcessFailed` 与 `ICoreWebView2Environment5::add_BrowserProcessExited`，按 `env_generation`/`controller_generation`/`closing_all` 过滤并去重；`src/browser_shell.rs` 隔离标记受影响页签、隐藏阻塞弹窗、保留历史游标并在 `retry_failed` 时以 `NavMode::Refresh` 重建控制器/环境。待 T-04 实测 V-04/05。
- [x] T-04 冻结联验并整理证据
  - owner_stage: work。依赖 T-02、T-03。检查交叉故障与重启路径，执行 §6 定向测试，记录新旧用例的实际范围。AC-01–03。
  - 证据（2026-11-27）：见 §6「实施验证记录」与 §9 work 收据。联验中发现并修复：渲染进程故障后仅关闭控制器，重试复用了正在拆除的旧环境，旧浏览器进程随后的退出被当成新故障再次标记页签（V-04 退出码 9）。修复为 `webview_probe.rs` 在故障后同环境已无存活控制器时退役该环境（`retired_env_gens`），其浏览器进程后续退出记为预期拆除并丢弃，重试新建环境（`env_generation` 1→2）。
- [x] T-05 复审真实入口和规范增量
  - owner_stage: review。依赖 T-04。对照 AC、实际代码与测试，确认 Windows 独立窗口首版边界。AC-04。
  - 证据（2026-11-27）：review r1 `needs_fix`（F-01/F-02/F-03），修复后 r2 `pass`，绑定 `bf688f2`，见 §9。
- [x] T-06 落地并归档
  - owner_stage: merge。依赖 T-05。沉淀已验规范和交付证据，收尾专属工作树及材料。AC-05。
  - 证据（2026-11-27）：交付提交 `bf688f2` 以 `--ff-only` 落到 `main`（无 merge commit，基线 `3469de5`，rebase 无变化故无哈希映射）；`docs/specs/auto-shell.md` 落地后 SHA-256 `a4d6b7a404a9dc00e04d9cba011ea264c998767724629065976950aa819b2de6` 与复审版本一致；计划移入 `docs/plans/archived/`。清理见 §9 merge 收据。

## 9. 复审记录

2026-11-27 · stage: new · PLAN-013 r1 · outcome: pass · next: work（待用户启动 T-01）。本轮仅起草并更新路线。
2026-11-27 · stage: work | plan_id: PLAN-013 | plan_revision: r1 | outcome: pass | worktree_path: D:/autostack/.wt/scape-013/auto-scape | branch: codex/plan-013-dev | base_commit: 3469de5 | code_commit: 39c3430 (a73d303 实现, e433d5c/39c3430 测试) | dependency_revisions: auto-lang c2dc31a5, auto-ui b5874336, auto-web 0cfc7c78, auto-down 456c86ac | task_ids: T-01..T-04 完成，T-05/T-06 待 review/merge | evidence: §6「实施验证记录」；本地日志 `D:/autostack/plan-artifacts/auto-scape/plan-013/t04-build.log`、`t04-run1.log`（修复前 V-04/V-05 失败）、`t04-run4.log`（受扰轮次）、`t04-run6.log`（三二进制）、`t04-run7-v02.log`、`t04-run9-final.log`（最终 5/5） | readiness: AC-01/AC-02/AC-03 的 work 部分由 V-01–V-05 覆盖，区间内未决发现为空；统一回归按本仓库约定由 review/merge 在冻结修订上取得 | blockers: 无；§6 所列时序与覆盖局限已如实记录 | next_responsible_role: review
2026-11-27 · stage: goal | plan_id: PLAN-013 | plan_revision: r1 | round: 1 | from: drafting | to: work | status: executing | outcome: pass | worktree: D:/autostack/.wt/scape-013/auto-scape | commit: 3469de5 | next: work（T-01 已核实，进入 T-02）

2026-11-27 · stage: review | review_scope: final | reviewer_identity/limitations: 在实施会话内自审，非独立上下文；结论由提交、测试日志与代码重建 | plan_id: PLAN-013 | plan_revision: r1 | outcome: needs_fix | worktree_path: D:/autostack/.wt/scape-013/auto-scape | branch: codex/plan-013-dev | reviewed_commit: 39c3430 | base_commit: 3469de5 | dependency_revisions: auto-lang c2dc31a5, auto-ui b5874336, auto-web 0cfc7c78, auto-down 456c86ac | spec_inputs: `docs/specs/auto-shell.md`（worktree 内已改，SD-01 待补环境退役规则） | acceptance_results: AC-01 pass（V-01/V-02，`t04-run9-final`）；AC-02 pass（V-03）；AC-03 partial（V-04/V-05 断言通过，但 F-01/F-02/F-03 未闭合）；AC-04/AC-05 待 merge | pending_closeout_gates: 冻结修订上的统一回归由 merge 取得 | findings: 见下 | evidence: `D:/autostack/plan-artifacts/auto-scape/plan-013/t04-run9-final.log`、`t04-run4.log` | next: work

发现（review r1）：

- **F-01 · AC-03 / T-04 · 时序门**。`p013_v04_renderer_process_fault_and_retry` 在 `t04-run4`（另两个会话并行运行 `cargo nextest run -p ace-av`、`-p auto-ui-runtime`）实测 **11.200s**，超过 10s 门。最终修订 `39c3430` 上的实测为 6.859s（`t04-run6`）、4.367s（`t04-run8-final`）、4.502s（`t04-run9-final`）。调查：空脚本子进程在基线二进制 `3469de5` 上为 3.4–4.7s、在本计划二进制上为 3.1–5.9s，且无任何 cargo/rustc 时仍出现首次装载 10.74s 的离群值，说明底噪来自既有 debug 版应用启动/首帧/收口而非本计划；首次 WebView2 装载相对空脚本只增加约 0.3–0.9s。首次结果保留，不改用例规模或断言。最小复现：空闲机器上 `AUTO_UI_ASE_M0_E2E=1 cargo test --offline --locked -j 4 --test autoscape_session_recovery p013_v04 -- --test-threads=1 --nocapture`，并在有并行构建时重复。
- **F-02 · AC-03 / T-03 · 合同内行为缺陷（原始需求缺口）**。`src/webview_probe.rs` 的 `add_ProcessFailed` 回调只把 `BROWSER_PROCESS_EXITED` 单列，其余所有类型（含 `GPU_PROCESS_EXITED`、`UTILITY_PROCESS_EXITED`、`PPAPI_*`、`UNKNOWN_PROCESS_EXITED`）都关闭控制器并让宿主把页签标成崩溃。违反 §5.2「渲染进程退出仅修改有故障证据的页签」：GPU/工具进程退出并不证明该页签内容失效，按 Microsoft 文档应用无需为此关闭 WebView。期望：仅渲染进程退出/无响应、框架渲染进程、沙箱辅助进程等有内容失效证据的类型隔离页签；GPU/工具类只记入 `fault_events`，不动页签。
- **F-03 · AC-03 / T-04 · 覆盖缺口**。§6 V-04 要求「用独立网页或经事件证明未受影响的网页及驻留 Counter 作正控」，现有 V-04 只有驻留 Counter（脚本内点击成功），没有任何未受影响网页仍可用的断言。允许的闭合方式：进程内注入单个页签的 `ProcessFailed`，断言另一 WebView 页签未被标记、待提交导航保留，原生页签会话不受影响。

2026-11-27 · stage: work | plan_id: PLAN-013 | plan_revision: r1 | outcome: pass（修复轮 1） | worktree_path: D:/autostack/.wt/scape-013/auto-scape | branch: codex/plan-013-dev | base_commit: 3469de5 | code_commit: cbcf0ba（修复）, bf688f2（规范） | dependency_revisions: 同上 | task_ids: T-01..T-04 | findings_closed: F-01, F-02, F-03 | blockers: 无 | next_responsible_role: review

修复闭合（work r1，逐项 `finding → invariant → 修复与永久用例 → 当前结果 → 剩余边界`）：

- **F-01** → 新增用例 ≤10s → 调查：底噪为既有 debug 版应用启动/首帧/收口（基线 `3469de5` 空脚本 3.4–4.7s），WebView2 首次装载仅增约 0.3–0.9s；未改规模/断言/配置 → 当前证据：`cbcf0ba` 上 V-04 实测 **4.843s**（`t04-r1-run-all`，运行时机器空闲）、5.656s（`t04-r1-v04`）→ 边界：并行构建时仍可能被推过 10s，首次结果 11.200s 保留于 review r1。
- **F-02** → 仅隔离有内容失效证据的页签 → `src/webview_probe.rs` 对 `GPU_PROCESS_EXITED`/`UTILITY_PROCESS_EXITED`/`PPAPI_*` 只记 `fault_events`（`outcome: non-content process; tab kept`），不关控制器、不发 `ProcessFailed` outcome；新增仅探针可用的 `wvcrash:gpu` → V-04 真窗内先真实终止 GPU 进程，断言页签标题仍可求值、`nav_log` 中 `webview-process-failed` 恰好 1 条 → 变异检查：临时禁用该分支后 V-04 失败（子进程退出码 9，`t04-r1-v04-mutation`）→ 边界：工具/PPAPI 类型与 GPU 走同一分支，未单独做真窗用例。
- **F-03** → 未受影响网页与原生页签继续可用 → V-04 第 2 段进程内注入单页签 `ProcessFailed`，断言同级 WebView 页签未被标记且待提交导航保留、Gallery 页签会话与标记不变 → 边界：宿主层按注入事件验证；探针层按 `tab_id` 移除单个控制器为代码检视结论。

修复轮测试（debug，最终修订；`ACE_NODE_DESKTOP_PREPARED_RUSTC` 已设，prep 已执行）：

| 模块 | 修订 | 结果 | 执行耗时 |
|---|---|---|---|
| `autoscape_auto_shell` | `cbcf0ba` | 10 passed / 0 failed | 39.91s |
| `autoscape_session_recovery` | `cbcf0ba` | 5 passed / 0 failed | 21.71s |
| `autoscape_windows_browser_mvp` | `cbcf0ba` | 7 passed / 0 failed | 42.60s |

| 新增用例 | 本轮新增判定 | 实测 | 结果 / ≤10s |
|---|---|---|---|
| `p013_v01_…route_fidelity` | 未变 | 3.785s | pass |
| `p013_v02_…and_dismiss` | 未变 | 7.578s | pass |
| `p013_v03_…dual_instance` | 未变 | 0.190s | pass |
| `p013_v04_…and_retry` | 新增 GPU 进程真实终止后页签保持可交互且只记证据；同级 WebView/原生页签正控 | 4.843s | pass |
| `p013_v05_…and_cleanup` | 未变 | 5.246s | pass |

2026-11-27 · stage: review | review_scope: final | reviewer_identity/limitations: 在实施会话内自审，非独立上下文；结论由提交、日志与代码重建 | plan_id: PLAN-013 | plan_revision: r1 | outcome: pass | worktree_path: D:/autostack/.wt/scape-013/auto-scape | branch: codex/plan-013-dev | reviewed_commit: bf688f2（代码 cbcf0ba，其后仅规范文档提交） | base_commit: 3469de5 | dependency_revisions: auto-lang c2dc31a5, auto-ui b5874336, auto-web 0cfc7c78, auto-down 456c86ac | spec_inputs: `docs/specs/auto-shell.md` SD-01，已含会话快照所有权、恢复、故障过滤、非内容进程与环境退役规则；`upstreams.json` 的 auto-ui 固定值同步为 b5874336 | acceptance_results: AC-01 pass（V-01/V-02）；AC-02 pass（V-03）；AC-03 pass（V-04 含 GPU 与同级页签正控、V-05，变异检查红/绿）；AC-04 pass（本记录） | pending_closeout_gates: AC-05 由 merge 取得；统一回归沿用本修订上三个二进制 22/22 | findings: 无未决；已披露边界见各闭合行 | evidence: `D:/autostack/plan-artifacts/auto-scape/plan-013/t04-r1-run-all.log`、`t04-r1-v04.log`、`t04-r1-v04-mutation.log` | next: merge

## 10. 待澄清事项

T-01 冻结真实故障探针和快照发布机制。启动策略按本计划采用 Gallery 加显式恢复，后续可按产品需求再决定是否提供自动恢复设置。
2026-11-27 · stage: goal | plan_id: PLAN-013 | plan_revision: r1 | round: 2 | from: work | to: review | status: execution_done | outcome: pass | worktree: D:/autostack/.wt/scape-013/auto-scape | commit: 39c3430 | next: review
2026-11-27 · stage: goal | plan_id: PLAN-013 | plan_revision: r1 | round: 3 | from: review | to: work | status: executing | outcome: needs_fix | worktree: D:/autostack/.wt/scape-013/auto-scape | commit: 39c3430 | next: work（F-01/F-02/F-03）
2026-11-27 · stage: goal | plan_id: PLAN-013 | plan_revision: r1 | round: 4 | from: work | to: review | status: execution_done | outcome: pass | worktree: D:/autostack/.wt/scape-013/auto-scape | commit: bf688f2 | next: review
2026-11-27 · stage: goal | plan_id: PLAN-013 | plan_revision: r1 | round: 5 | from: review | to: merge | status: reviewed | outcome: pass | worktree: D:/autostack/.wt/scape-013/auto-scape | commit: bf688f2 | next: merge
2026-11-27 · stage: merge | plan_id: PLAN-013:r1 | outcome: pass（prepared / landed / canonical_verified / archived；cleaned 见下一条） | delivery_commit: bf688f2（代码 cbcf0ba，规范文档 bf688f2） | default_branch_tip: bf688f2 | base_commit: 3469de5 | canonical_spec: `docs/specs/auto-shell.md` SHA-256 a4d6b7a404a9dc00e04d9cba011ea264c998767724629065976950aa819b2de6 | archive_path: docs/plans/archived/013-browser-session-recovery.md | completion_kind: delivered | 统一回归: 复用 `cbcf0ba` 上三个二进制 22/22（`autoscape_auto_shell` 39.91s、`autoscape_session_recovery` 21.71s、`autoscape_windows_browser_mvp` 42.60s，debug；落地树与被测树为同一提交，未重跑） | 新增用例: V-01 3.785s、V-02 7.578s、V-03 0.190s、V-04 4.843s、V-05 5.246s | 占用检查: 本轮正式运行时机器无其他 cargo/rustc；此前受扰轮次的等待与失败见 §6 | 落地观察: 主检出 `target/debug/auto-scape.exe` 仍为 14:05 构建（`3469de5`），未重建、未重启任何部署物（不在本次授权范围） | next: cleanup
2026-11-27 · stage: merge | plan_id: PLAN-013:r1 | checkpoint: cleaned | outcome: pass | delivery_commit: bf688f22f5c2357ef12cf31adde0f4d5509967f3 | archive_commit: 79015eeb5057167ba6b11acf22fd421aab3816f4 | guard: `wt-guard.ps1` 对 `D:/autostack/.wt/scape-013/auto-scape` 两次均报 clean（移除前复核） | worktree: `git worktree remove` 成功，`git worktree list` 不再含该树 | branch: `codex/plan-013-dev` 已删除（原 tip bf688f2，已含于 main） | group: `D:/autostack/.wt/scape-013/` 内 auto-down/auto-lang/auto-ui/auto-web 为无远程、无改动、HEAD 等于锁定版本的 detached 镜像，随空组目录一并删除 | artifacts: `D:/autostack/plan-artifacts/auto-scape/plan-013/` 已删除（27 个文件，5,143,222 字节，仅本轮日志与手工复现目录；记录已并入本文件 §6/§9）；`auto-scape/plan-002` 非本计划 scope，未动 | registry: `.retention/policy.json` 补登 013 为 deleted-at-merge，无 hold | 回归批次到期检查: 013 非 10 的倍数，不触发 | main_checkout: 干净，仅余既有的未跟踪 `diag.obj`、`key_router.obj`、`test_cuas.obj`（非本计划产物，未处理） | next: done
2026-11-27 · stage: goal | plan_id: PLAN-013 | plan_revision: r1 | round: 6 | from: merge | to: done | status: archived | outcome: pass | worktree: 已移除 | commit: bf688f2 | next: done

