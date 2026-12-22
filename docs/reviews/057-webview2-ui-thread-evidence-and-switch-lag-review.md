# REVIEW-PLAN-057: PLAN-057 独立最终复审报告

> 本文档累积保存 PLAN-057 的多轮独立复审记录；同一文档内追加后续轮次，保留历史裁决。Round 1 为独立只读子代理（`agent-1`）返回原文。

## Round 1（reviewed_commit `11cd0ba91c15ba16eda2bbee7b4c53205bd207b6`）— verdict: needs_fix

```yaml
plan_id: PLAN-057
plan_revision: r6
review_scope: final
verdict: needs_fix
reviewer: "独立只读子代理，独立上下文，非实施会话。仅做只读代码/git/日志核对与 cargo check/test/build、只读临时证据输出；未修改任何源码、测试、Plan、Spec 或 docs/reviews，未执行 git add/commit/checkout/merge，未杀任何进程。"
worktree: "D:\\autostack\\.worktree-plan-057"
branch: "plan-057"
base_commit: "83f295d81e0133244339f6d338c0e7cc82aa5fed"
reviewed_commit: "11cd0ba91c15ba16eda2bbee7b4c53205bd207b6"
reviewed_at: "2026-12-22 18:57–19:05 (Asia/Shanghai, UTC+8)"
semantic_baseline:
  plan_file: "D:\\autostack\\auto-scape\\docs\\plans\\057-webview2-ui-thread-evidence-and-switch-lag.md"
  plan_sha256_at_round1: "f9df490652ff41c45b9afe28d956e11e1ece3b63cfadee6643e9b5aa7c7a4412"
  spec_file: "docs/specs/auto-shell.md"
  spec_sha256: "508a7c2560a8f39a40c1d6354c29a99421f6a2d2c174c18fd3dd3c996f6cfbae"
  code_sha256_verified_against_commit_11cd0ba:
    src/browser_shell.rs: "612ee0660242521363ea52138aab7bbbdb13f7b4090a5c0e5c04b1a90dd3bb06"
    src/webview_probe.rs: "19c5f6754d1fe7f37323d9e96fc4e680ab84a55427db3165c29bbd18266fd80b"
    tests/autoscape_plan057_webview_ui_responsiveness.rs: "69a829eb395f5294fe3c5b45b5fa0a5b950d0d66fd6256e266993563ef80b"
```

### Round 1 验收映射（reviewer 原文结论）

| AC | Round 1 结论 | 真实代码路径与断言核对摘要 |
|---|---|---|
| AC-01 | pass | `sync_webview_probe` 早退语义与旧 `webview_evidence.is_none()` 等价；稳态空闲拍不调用 `probe_evidence_snapshot()`；V-01 断言预置 5 万条被裁到 4096（证明进入 `sync_on_ui_thread`）+ 计数 0 与手动 `evidence()` 正控 +1。 |
| AC-02 | pass | `script_result_exists` 只读 map；`WebViewWaitEval` 直接调用；reviewer 亲跑 `p004_v01b_http_redirect_cjk_and_https` 真实 e2e 通过（42.64s）。 |
| AC-03 | **fail（F-01，High）** | UI 线程现读、9 数组上限与 `script_results` 不裁、schema 与 `close_all` 后 `closed_cleanly=true` 均符合；但非 UI 线程回退缓存在 `wvwaiteval` 满足且无命令/outcome 的完成拍未刷新，缺最后 eval key。 |
| AC-04 | pass | `WebViewApplyCache` 三独立 map；`theme_changed` 对所有 `com_tabs` 生效；`bounds_history` 条件与 056 spare 逻辑未破；`controller_generation` 换代安全；COM 在 `PROBE` 借用外。 |
| AC-05 | pass（按 r2 校准口径） | `SetZoomFactor` 仅 `should_apply_zoom` 为真时入队，回调日志只在真实 COM 分支产生；`p025_v03_` reviewer 亲跑通过。 |
| AC-06 | pass（按 r5/r6 校准口径；附非阻塞口径注记 O-04） | `auto-scape` 0 warnings 经 reviewer `cargo check` 亲验；r2/r5/r6 校准经 reviewer 核对基线日志判定为有实证支撑。 |

### Round 1 Findings（reviewer 原文核心）

#### F-01（High，阻塞 pass）

- 违反条款：AC-03（`before_window_close.webview_probe` 能看到最近写入的 `script_results`）及目标 2 消费者语义。
- 根因：`ExecuteScript` 完成回调只向 `script_results` 插入值、不 push `state.outcomes`（`src/webview_probe.rs:4291-4300`）；第 N 拍缓存刷新后回调插入 `finalkey`，第 N+1 拍 `wvwaiteval` 立即满足且 `script_done()` 变 true，`had_commands=false && had_outcomes=false && !script_done()=false` → 不刷新 `self.webview_evidence`；非 UI 线程 `probe_evidence_snapshot()` 因 `thread_local PROBE` 为 None 返回 None，`webview_evidence_json` 回退到旧缓存；`src/main.rs:516` 观察线程读到旧缓存（基线 `83f295d` 每拍刷新无此缺陷）。
- 复现输入：本地回环 HTTP 静态页标题 `RaceTest`，脚本 `1:open:<url>,3:wvwait:RaceTest,5:wveval:early:1+1,10:wveval:finalkey:JSON.stringify({v:42}),11:wvwaiteval:finalkey`，`--hold-ms 15000 --min-frames 4 --exit-on-script`。
- 期望 vs 实测：期望 `before_window_close.webview_probe.script_results` 同时含 `early` 与 `finalkey`；实测 reviewer 连跑 4 轮（子进程墙钟 43.03s/41.69s/40.59s/41.20s，批墙钟 166.75s），4/4 `rc=0`、`script_completed=true`，`before` keys 均为 `['early']`（缺 `finalkey`），外层两者皆有。
- 掩盖原因：V-06 手动 push `CancelSitePermissions` 使 `had_commands=true` 强制刷新缓存，且未让 `host.script` 经历 `script_done` 完成沿；既有 `p004_v01b` 只断言早先 key `p1` 未断言末 key `sec`。

#### 非阻塞观察（reviewer 原文 O-01..O-04）

- O-01（Low）：`src/webview_probe.rs:2279` `failed_controller` 分支漏调 `apply_cache.remove(tab_id)`（代次隔离保证不影响正确性，可顺手补）。
- O-02（Low）：V-06 `cross_builds` 在新 OS 线程读 `thread_local` 计数器恒为 0，属恒真断言；应比较 UI 线程计数器前后增量。
- O-03（Low）：Plan 的 T-05/T-06 勾选、§6 与 §9 开头“未执行”文字与执行状态不一致（已在退回修复时同步修正）。
- O-04（Low）：`measure_idle_gui.ps1` 的 `RefreshCount` 分支只开了 2 个网页（`u1`/`u2`）而非 AC-06 文字中的 3 个，且强杀进程未存 `script_done` 证据；不影响 r6 校准接受，建议在 merge 文档收口时注明实际为 2 网页页签（或用脚本完成证据补证）。

### Round 1 对 r2 / r5 / r6 契约修订的独立判断（reviewer 原文要点）

reviewer 独立认可 r2、r5/r6 与 `p014_v01` 预存时限豁免：均有未修改基线 `83f295d` 日志/同行为证据支撑（`p025_v01`/`v02` 基线即败、`p014_v01` 功能断言全过仅卡最后一行 `<10s`（分支 45.15s、基线 42.84s）、纯静态基线 GUI 地板 30.06% > 原 `<15%`、200 刷新后对照直接针对根因且有 V-01 机制佐证），不是为过测试而放宽。本次 `needs_fix` 仅因代码缺陷 F-01。

### Round 1 reviewer 实测汇总（原文数据）

- 亲跑通过：`cargo test --offline --lib p057_`（4/4，harness 0.38s；逐例 V-01 0.186s、V-02 0.002s、V-03 0.381s、V-06 0.006s）、`057-integ`（2/2）、全量 `lib`（69/69，0.43s）、`p025_v03_`（1/1，0.51s）、`cargo check --offline --bin auto-scape`（exit 0，0 自身 warning）、`p004_v01b` 串行单测（1/1，42.64s）。
- 新用例 6 例均满足 ≤10.000s 门禁；未满足项是 F-01 语义断言缺失。

## Round 2（reviewed_commit `5a87c2bce7591bd8068eefc7705f20c79ec5f3ac`）— verdict: pass

> 以下为独立只读子代理（`agent-1` 续用同一独立上下文）返回的 Round 2 最终报告原文核心内容与裁决；原始测量与复核命令均在其独立执行中完成。

```yaml
plan_id: PLAN-057
plan_revision: r6
review_scope: final  # Round 2 聚焦修复复核（F-01 repair_cycle 1 后）
verdict: pass
reviewer: "独立只读子代理，独立上下文，非实施会话。未修改源码/测试/Plan/Spec/Review 文件，未执行 git add/commit/checkout/merge，未杀进程。限制：未跑 Release 构建；全套重型串行套件在核对原始日志后复用 work 针对本提交重跑的结果，亲自实跑了全部轻量必跑项与含新 sec 断言的真实 e2e 单例，并独立跑了 1 轮外部 finalkey 反例脚本。"
worktree: "D:\\autostack\\.worktree-plan-057"
branch: "plan-057"
base_commit: "83f295d81e0133244339f6d338c0e7cc82aa5fed"
reviewed_commit: "5a87c2bce7591bd8068eefc7705f20c79ec5f3ac"
parent_commit: "11cd0ba91c15ba16eda2bbee7b4c53205bd207b6"
reviewed_at: "2026-12-22 19:15–19:20 (Asia/Shanghai, UTC+8)"
diff_range_reviewed: "11cd0ba..5a87c2b：3 files changed, 58 insertions(+), 24 deletions(-)（src/browser_shell.rs、src/webview_probe.rs、tests/autoscape_webview_probe.rs）"
code_file_sha256_equal_git_show_commit:
  src/browser_shell.rs: "ea67ccd6f414e01faf5bb0c6bf40f9490c5d5ae3023238973f0494a3f5e78cf9"
  src/webview_probe.rs: "75492dd3feaa6ddbac9e31ba17a5971034bc975a9fd1aaa3986ddb1873b834c6"
  tests/autoscape_webview_probe.rs: "ef4d09bd0ba3737ba2caa60176608e59ae02953f78b8d48f3d8dde503e243f44"
spec_sha256_at_review: "508a7c2560a8f39a40c1d6354c29a99421f6a2d2c174c18fd3dd3c996f6cfbae"
freeze_plan_revision: r6
```

### Round 2 AC-01..AC-06 最终结论

| AC | 最终结论 | 复核依据与本轮证据 |
|---|---|---|
| AC-01 | **pass** | `webview_evidence_idle_synced` 完成沿补刷后稳态回到 0 构建；V-01 断言首拍播种 1 次后连续 5 稳态拍增量 0。本轮 reviewer 实跑 V-01 通过（稳态 5 拍 1.343ms，整例 0.209s）。 |
| AC-02 | **pass** | `script_result_exists` 轻量查询不变；V-02 本轮实跑通过；真实 `p004_v01b` 通过。 |
| AC-03 | **pass（F-01 已闭合）** | 完成沿强制补刷缓存使非 UI 线程 `before_window_close` 回退缓存含末 eval key、`closed_cleanly=false`；`close_all` 后外层 `closed_cleanly=true`、`live_controllers=0`。三层证据：本轮实跑新 V-06（真实 `install_script` 零命令完成沿）通过；本轮实跑含新 `sec` 断言的 `p004_v01b`（40.45s harness）通过；本轮独立跑外部 `finalkey` 脚本 1 轮 `before` 含 `finalkey={"v":42}` 且核对 work 4 份原始 `evidence.json` 4/4 含 `finalkey`。 |
| AC-04 | **pass** | `WebViewApplyCache` 去重、`theme_changed` 对所有 `com_tabs` 生效、spare 生命周期与 COM 借用外执行不变；V-04 本轮实跑通过；复用核对 work 在 `5a87c2b` 上重跑的 `plan056` 串行 5/5（82.41s）。 |
| AC-05 | **pass（r2 校准口径）** | V-05 本轮实跑通过；`p025_v03_` 复用核对本轮日志（0.26s），前轮 reviewer 亦亲跑通过。 |
| AC-06 | **pass（r5/r6 校准口径）** | 本轮 reviewer `cargo check` 0 `auto-scape` 自身 warning；复用核对 work 在 `5a87c2b` 上重跑的 `webview-probe` 串行 5/5（209.06s）与 `plan056` 串行 5/5（82.41s），本轮 reviewer 亲跑 `p004_v01b` 单例通过。 |

### Round 2 本次实测命令与耗时（reviewer 亲跑）

| 命令 / 范围 | 结果 | 构建耗时 | harness Tests | 命令总墙钟 |
|---|---|---:|---:|---:|
| `cargo test --offline --lib p057_ -- --nocapture` | 4/4 | 0.87s | 0.40s | 1.421s |
| `cargo test --offline --test autoscape_plan057_webview_ui_responsiveness -- --nocapture` | 2/2 | 0.94s | 0.00s | 1.044s |
| `cargo test --offline --lib` | 69/69 | 0.97s | 0.48s | 1.572s |
| `cargo check --offline --bin auto-scape` | exit 0，0 自身 warning | 1.01s | — | 1.109s |
| `cargo build --offline --bin auto-scape` | exit 0 | 0.98s | — | 1.084s |
| `p004_v01b_http_redirect_cjk_and_https -- --test-threads=1 --nocapture`（含新 `sec` 断言） | 1/1 | 暖缓存 | 40.45s | 41.561s |
| 外部 `finalkey` 反例脚本 1 轮（新构建二进制） | rc=0，before 含 `finalkey={"v":42}`，前后 closed 标志正确 | 复用已建二进制 | 39.847s | 40.102s |

### Round 2 新用例 ≤10.000s 核验（reviewer 本轮实测）

| 新用例 | 本轮实测耗时 | work repair1 记录 | 门禁 |
|---|---:|---:|---|
| V-01 `p057_v01_step_with_50k_logs_builds_zero_snapshots_and_evidence_on_demand` | 0.209s | 0.207s | Pass |
| V-02 `p057_v02_wait_eval_queries_live_script_results_without_snapshot` | 0.033s | 0.003s | Pass |
| V-03 `p057_v03_report_trim_keeps_newest_fifo_and_preserves_script_results` | 0.400s | 0.390s | Pass |
| V-04 `p057_v04_apply_cache_bounds_and_visible_dirty_semantics` | <0.001s | <0.001s | Pass |
| V-05 `p057_v05_apply_cache_zoom_dedup_semantics` | <0.001s | <0.001s | Pass |
| V-06 `p057_v06_cross_thread_evidence_ondemand_and_close_clean_state` | 0.045s | 0.008s | Pass |

### F-01 与非阻塞项闭合确认

- F-01 已闭合：代码完成沿补刷机制 + 新 V-06 进程内负控 + 含 `sec` 断言的真实 `p004_v01b` + reviewer 独立外部 `finalkey` 复现四层互证。
- O-01 已关闭（`failed_controller` 处补 `apply_cache.remove`）；O-02 已关闭（改 UI 线程计数器前后增量断言）；O-03 剩余 Plan 勾选/一句状态句簿记由 merge 收尾修正（非阻塞）；O-04 已在 §8.1 注记并在 merge Report 如实写明 200 次刷新对照夹具为 2 个网页页签。

### SD-01 最终精确落盘文本（reviewer freeze 通过）

由 merge 原样追加到 `docs/specs/auto-shell.md` 的 `- **证据字段**` 段落末尾（接在原句后，不删原文）：

> 其中，`webview_probe` 快照在持有本线程探针状态的 UI 线程且 WebView2 探针启用时由 `host.evidence()` 实时生成；无本线程 `PROBE` 的非 UI 线程（如脚本观察线程）回退到宿主在 UI 线程维护的最近一次缓存快照，该缓存刷新发生在存在 WebView 命令或 outcome 的拍、脚本未完成拍、`script_done` 由 false 变为 true 的完成沿以及 `close_all` 收口时（因此稳态空闲拍即无命令/outcome、脚本已完成且缓存已同步时不为构建证据缓存做全量深拷贝；`before_window_close.webview_probe.closed_cleanly == false` 且包含刚由 `wvwaiteval` 等完成写入的 `script_results`，`close_all` 后外层 `webview_probe.closed_cleanly == true`）。既有 `webview_probe` 字段集合（含 `script_results`、`callbacks`、`response_metadata`、`bounds_history`、`focus_transitions`、`process_snapshots`、`closed_cleanly`、`live_controllers` 等）不变；其中 `callbacks`(4096)、`response_metadata`(4096)、`focus_transitions`(1024)、`bounds_history`(512)、`failures`(1024)、`handoff_events`(1024)、`blocked_schemes`(1024)、`fault_events`(1024)、`process_snapshots`(256) 按条数上限保留最新 N 条（超出时按 FIFO 丢弃最旧项，且每次生成快照前均执行裁剪），`script_results` 按 key 保留显式求值结果、不按条数淘汰，供 `WebViewWaitEval`（经轻量 `script_result_exists` 查询）与证据查询使用。

冻结参数：`plan_revision: 6`，`reviewed_commit: 5a87c2bce7591bd8068eefc7705f20c79ec5f3ac`。结论：**可进入 merge**；merge 收尾见 Plan §9 与 merge 清单（含 Review 文档落盘、SD-01 写入并记新 SHA、归档到 `docs/plans/archived/`、合并 `main`、`.next-id` 取最大值规则、受控清理 worktree/分支/临时产物并保护主检出预存用户文件）。

