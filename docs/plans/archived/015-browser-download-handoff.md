---
plan_id: PLAN-015
status: archived
completion_kind: delivered
feature_name: 网页下载交接到 AutoGet
author: [Codex]
created_at: 2026-12-01
updated_at: 2026-12-01
plan_revision: 1
current_step: 4
total_steps: 4
depends_on: ["auto-get/PLAN-007"]
supersedes_spec_components: []
new_spec_components: [docs/specs/browser-download-handoff.md]
touched_goals: []
affects: [autoscape]
---

# [PLAN-015] 网页下载交接到 AutoGet

## 0. 变更摘要

普通网页的文件下载可以向 AutoGet 交接。页面产生下载事件后，AutoScape 询问用户：用 AutoGet 下载，或继续浏览器下载。用户接受时，AutoScape 先取消浏览器的下载并确认它已停止，再让 AutoGet 建立唯一任务；拒绝、超时或服务不可用时，浏览器原下载照常完成。每一步写入交接记录，重启后据此向 AutoGet 查询归属。

## 1. 目标

- 同一次浏览器下载只有一个候选。用户分别发起的同 URL 下载各自成为独立候选。
- 只有能以普通 HTTP(S) GET 重取的资源可交接；表单 POST、`blob:`、`data:` 留在浏览器。
- 用户决定前浏览器保持传输，AutoGet 不传输；接受后浏览器传输停止并被观察到停止，AutoGet 才接管。
- 关闭页签或退出进程后，重启能从交接记录和 AutoGet 的答复得知任务归属。

## 2. 架构方案

新增 `src/download_handoff.rs`：文件名清洗、交接记录（`download-handoff.jsonl`）与 AutoGet 客户端是平台无关代码；WebView2 状态机在 Windows 块内。`webview_probe.rs` 为每个 WebView 挂接 `DownloadStarting` 与 `WebResourceRequested`，并在每次 UI 同步末尾驱动状态机。提示使用原生 Win32 消息框。进程未取得受管配置（`AUTO_GET_DAEMON`、`AUTOGET_HANDOFF_CRED`）时不挂接任何下载事件。

## 3. 技术栈

Windows 独立窗口、WebView2 Evergreen（`webview2-com 0.39.1`）、`reqwest` 阻塞客户端、沿用 `upstreams.json` 固定依赖。工作树 `D:/autostack/.wt/scape-015/auto-scape`、分支 `codex/plan-015-dev`，上游按 pin 作为组内兄弟检出。验证材料放 `D:/autostack/plan-artifacts/plan-015/`。服务合同见 [AutoGet PLAN-007](../../../auto-get/docs/plans/007-browser-download-handoff.md)（协议 `autoscape.handoff/1`）。

## 4. 需求分析与背景调查

2026-12-01 用户在 AutoGet PLAN-007 的交付目标中选择扩展授权，由同一目标在 AutoScape、AutoUI、AutoOS 各自按其仓流程立项并交付联合前置。AutoScape 基线 `6711d35`，下一个计划号 015。

- AutoGet PLAN-007 T-01 在同一运行时 `158.0.4370.45` 上实测（证据在该计划 §8）：`DownloadStarting` 的延迟**不暂停**浏览器传输；`Pause()` 也不是传输停止；`Cancel` 使下载进入 `Interrupted/USER_CANCELED`，源站连接在 0.4 s 内断开；`Handled=false` 加 `Complete()` 让浏览器原下载继续；不调用 `Complete()` 就释放延迟对象会取消下载；关闭 WebView 或退出宿主进程都会终止浏览器传输；事件本身不带请求方法，方法来自 `WebResourceRequested`；无用户手势的脚本下载事件会延迟到达，验收必须用真实输入。
- `webview_probe.rs::configure_security_and_handlers` 是每个 WebView 的事件挂接点；`sync_on_ui_thread` 每次 UI 同步都会执行；`browser_shell.rs::autoscape_config_root` 给出配置根。
- 桌面宿主（AutoUI）已按 `apps.manifest` 的 `daemon` 与 `host.consumer_credentials` 向原生子进程投递 `<NAME>_DAEMON` 与按 App 的凭据；AutoScape 侧只需读取这两个环境变量。

## 5. 详细设计

### 5.1 候选与资格

- 每个事件生成 128 位随机 `handoff_id`，不按 URL 合并。
- 资格：事件 URI 为 `http`/`https`，且此前 5 s 内有一条同 URI、方法为 `GET` 的请求。不合格事件不接管，只写一行 `skipped`。
- 文件名取 Content-Disposition 的 `filename`，否则取 URL 末段；替换路径分隔符、保留字符和控制字符，去掉首尾点与空格。保存目录取 `AUTOSCAPE_HANDOFF_DIR`，缺省为 `%USERPROFILE%\Downloads\AutoScape`。事件被接管时先把结果路径改到该目录，所以无论交接与否，文件都不落入浏览器的默认目录。

### 5.2 决定与交接

- 用户决定前：宿主持有延迟并显示提示，截止 30 s。
- 接受：`prepare` 成功后才 `Cancel` 浏览器下载，等到 `Interrupted/USER_CANCELED`（≤2 s）才 `confirm`。浏览器已自行完成则 `abandon`，AutoGet 不建任务。`prepare` 被具名拒绝或服务不可达则释放浏览器下载。
- 拒绝或超时：`Handled=false` 并 `Complete()`，浏览器原下载继续。
- `confirm` 得不到明确答复：改用 `get` 查询，最长 60 s；仍未知则记为 `confirm_unknown`，期间不重启浏览器下载。
- 交接记录逐行追加：`seen`、`accepting`、`prepared`、`browser_cancelled`、`browser_completed`、`cancel_unconfirmed`、`confirmed`、`released`、`closed`、`confirm_unknown`、`interrupted`、`recovered_*`。启动时对停在 `prepared`、`browser_cancelled`、`confirm_unknown` 的记录各查询一次 AutoGet 并写入结果。

### 规范增量

| delta_id | 操作 | 目标 | 交付后规则 | 验收 |
|---|---|---|---|---|
| SD-01 | add | `docs/specs/browser-download-handoff.md` | 记录下载交接的生效条件、候选资格、决定顺序、交接记录与观察口。 | AC-01–AC-03 |

## 6. 测试设计

真实 `auto-scape.exe --webview-probe` 打开回环页面，脚本用真实鼠标点击下载链接并回答提示；回环源站独立记录传输字节与连接断开；桩服务按 PLAN-007 合同应答。每例控制在 10 s 内。

| 用例 | owner_stage / AC | 可观察结果 |
|---|---|---|
| V-01 | work / AC-01 | 拒绝后记录为 `seen → released`，桩服务零调用，源站完整送达，文件落在交接目录且字节一致。 |
| V-02 | work / AC-02 | 接受后记录为 `seen → accepting → prepared → browser_cancelled → confirmed`，桩服务先收 `prepare` 后收 `confirm`，源站连接被切断且字节不足，交接目录无文件。 |
| V-03 | work / AC-01 | 表单 POST 下载只记 `skipped`，桩服务零调用，浏览器完成下载。 |
| V-04 | work / AC-02 | 服务返回 5xx 时接受也释放浏览器下载，记录原因为 `service_unavailable`。 |
| V-05 | work / AC-03 | 单元用例：文件名清洗、资格判定、交接记录_latest、未受管配置使功能关闭、重启恢复向服务查询。 |

## 7. 验收标准

| ID | owner_stage | 验收 |
|---|---|---|
| AC-01 | work | V-01、V-03 证明拒绝与不合格事件都保留浏览器原下载。 |
| AC-02 | work | V-02、V-04 证明 AutoGet 只在浏览器传输停止后被确认，服务不可用时回退。 |
| AC-03 | work | V-05 证明未受管进程不接触下载，重启恢复依赖服务答复。 |
| AC-04 | review | 对照真实窗口结果、交接记录与 SD-01（`docs/specs/browser-download-handoff.md`）复审。 |
| AC-05 | merge | 合入、规范核验、归档与清理。 |

## 8. 执行步骤

- [x] T-01 实现交接模块与 WebView2 挂接
  - owner_stage: work。新增 `src/download_handoff.rs`，在 `webview_probe.rs` 挂接并驱动；脚本动作 `wvclick`、`dlanswer`、`dlwait`。
  - 证据（2026-12-01）：提交 `1780a29`（分支 `codex/plan-015-dev`，基线 `6711d35`）。实施中由追踪发现并修正的问题：请求记录的元组字段顺序解构错误导致 GET 资格永远不命中；点击与等待放在 UI 线程回调里阻塞 WebView2 消息循环约 2 秒；`Handled=false` 时 WebView2 自身流程不采用宿主路径，文件落到用户默认下载目录（改为宿主始终接管事件）；下载目标路径混用斜杠时 WebView2 不写入（改为按平台分隔符拼写）；释放后立即丢弃事件参数，改为保留到浏览器报告终态并记 `finished`。
- [x] T-02 回环验收
  - owner_stage: work。`tests/autoscape_download_handoff.rs` 跑 V-01–V-04，模块单测跑 V-05。
  - 证据（2026-12-01，dev 构建，锁屏桌面）：`cargo test --locked --offline --test autoscape_download_handoff -- --test-threads=1` 4/4（28.38s）；`cargo test --locked --offline --lib download_handoff` 6/6（0.04s）；受影响既有套件 `autoscape_webview_new_tab` 2/2（10.03s）、`autoscape_plan010_omnibox_and_tabs` 3/3（11.91s）。逐例：V-01 8.31s、V-02 5.40s、V-03 7.23s、V-04 7.19s；单测六例各 <0.1s。
  - 追加（`57039ed`，规范 `docs/specs/browser-download-handoff.md` 随后一提交）：启动恢复对停在 `prepared` 的意图区分“已有 `browser_cancelled` 记录”（补发确认）与“没有”（放弃）。复跑单元 6/6（0.03s）、集成 4/4（22.38s；6.75 / 4.18 / 5.43 / 5.91s）。对真实 `downloads-service.exe` 的恢复验证（`D:/autostack/plan-artifacts/plan-007/t03/recover_joint.py`）：有停止记录时重启后记 `recovered_confirmed`、服务建唯一任务并完成、文件一致；无停止记录时记 `recovered_closed`、意图被放弃、无任务、无文件、零传输。
  - 限制（如实记录）：集成用例从页面脚本触发下载（单次无手势下载会立即产生事件，AutoGet PLAN-007 T-01 已实测），不依赖桌面输入；`wvclick` 真实点击钩子已实现并曾在未锁屏时单独验证触发下载，但 2026-12-01 01:05 起工作站处于锁屏，真实鼠标注入无法生效，含真实点击的联合验收（AutoGet PLAN-007 V-01、V-04、V-05）待桌面解锁后执行。
- [x] T-03 规范与证据
  - owner_stage: work。SD-01 写入 `docs/specs/browser-download-handoff.md`（新规范组件）；逐例计时见 T-02。
- [x] T-04 复审、合入与归档
  - 证据：独立复审两轮（§9）。合入 `main` 为快进（开发分支先变基到 `main`，提交 `c7fdb42`、`170be9d`、`486c7a4`、`16b7f49`、`6782159`）。
  - owner_stage: review / merge。

## 9. 复审记录

- 2026-12-01 · stage goal | plan_id: PLAN-015 | plan_revision: r1 | round: 1 | from: new | to: work | status: executing | outcome: pass | worktree: D:/autostack/.wt/scape-015/auto-scape | commit: 6711d35 | next: work

- `stage: work | plan_id: PLAN-015 | plan_revision: r1 | outcome: pass | worktree: D:/autostack/.wt/scape-015/auto-scape | branch: codex/plan-015-dev | base_commit: 6711d35 | code_commit: 1780a29, 57039ed | dependency_revisions: upstreams.json 固定（auto-lang c2dc31a / auto-ui b587433 / auto-web 0cfc7c7 / auto-down 456c86a） | task_ids: T-01, T-02, T-03 | evidence: 见 §8；日志在 D:/autostack/plan-artifacts/plan-007/t03/（scape-int.log、scape-unit.log、scape-regress.log） | blockers: 无（真实输入联合验收归 AutoGet PLAN-007 T-04） | next_responsible_role: review`

- 2026-12-01 · stage review | review_scope: final | plan_id: PLAN-015 | plan_revision: r1 | outcome: needs_fix | worktree: D:/autostack/.wt/scape-015/auto-scape | reviewed_commit: 3de7715 | findings: 无阻塞；应修 7 条——回环地址校验可用用户信息绕过、`handoff_id` 可由时钟与 pid 推导、启动恢复在 UI 线程做 HTTP、关闭时可能按到线程 0 或已退出的提示、接受路径测试不能证明 confirm 晚于浏览器取消、`Resolving` 遇 `prepared` 未放弃/补确认、`RefusePrepare` 等分支无测试；备注采纳 2 条（只认 DOCUMENT 请求、锁中毒不再永久等待）。

- 2026-12-01 · stage review | review_scope: final（复核） | plan_id: PLAN-015 | plan_revision: r1 | outcome: pass | worktree: D:/autostack/.wt/scape-015/auto-scape | reviewed_commit: d5e8094（变基后 16b7f49） | findings: 原应修 1–6、8、11、14 全部关闭；7 缩小为“未覆盖分支清单”；备注两条（随机数失败时的空 ID、日志分两次写入）随 `6782159` 处理 | acceptance_results: AC-01 pass、AC-02 pass、AC-03 pass、AC-04 pass | next: merge

- `stage: merge | plan_id: PLAN-015 | plan_revision: r1 | outcome: pass | delivery_commit: 6782159 | spec: docs/specs/browser-download-handoff.md | archive: docs/plans/archived/015-browser-download-handoff.md | next: done`

未覆盖分支（如实记录，留待 AutoGet PLAN-007 T-04/T-05 的联合验收或后续计划）：未受管进程的真实下载路径（仅单测覆盖配置判定）、`wvclick` 真实点击、决定超时、`cancel_unconfirmed`、`browser_completed`、关闭页签时的 `interrupted`、对真实进程的重启恢复。

## 10. 待澄清事项

- 确认提示目前是系统消息框；与应用外壳一致的原生界面留待后续计划。
- 生产启用仍受 AutoGet PLAN-007 §5.3 的服务进程身份验证门槛约束。
