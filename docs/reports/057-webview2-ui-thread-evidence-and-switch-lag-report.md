# REPORT-PLAN-057: WebView2 GUI 线程证据快照去每拍化与切页冗余同步交付报告

- Plan ID / revision：`PLAN-057` / `r6`（`plan_revision: 6`）
- 交付状态：delivered（最终独立复审 Round 2 `pass` 后落地）
- 分支 / 工作树：`plan-057` / `D:\autostack\.worktree-plan-057`（归档清理后移除）
- 基线提交：`83f295d81e0133244339f6d338c0e7cc82aa5fed`（已含 PLAN-056 合并）
- 代码实现提交：`11cd0ba91c15ba16eda2bbee7b4c53205bd207b6`（主体修复）+ `5a87c2bce7591bd8068eefc7705f20c79ec5f3ac`（review F-01 修复与测试闭合）
- 被独立复审冻结的 `reviewed_commit`：`5a87c2bce7591bd8068eefc7705f20c79ec5f3ac`
- Review 记录：`docs/reviews/057-webview2-ui-thread-evidence-and-switch-lag-review.md`（归档合并后位于 `main`）
- 归档 Plan：`docs/plans/archived/057-webview2-ui-thread-evidence-and-switch-lag.md`（详细逐例计时与测试矩阵见 Plan §8.1）

## 1. 实际交付范围

1. **去除每拍证据快照深拷贝**（`src/browser_shell.rs`）：移除稳态空闲拍无条件 `probe_evidence_snapshot()`；`webview_evidence` 仅作跨线程只读 `evidence()` 的回退缓存，只在有 WebView 命令、有 outcome、脚本未完成拍、`script_done` 由 false 转 true 完成沿（`webview_evidence_idle_synced`）及 `close_all` 收口时刷新。UI 线程调用 `evidence()` 仍实时现读；非 UI 线程（如 `main.rs` 观察线程）回退该缓存。早退状态由显式 `webview_sync_started` 维护，权限与下载 tick 节奏不变。
2. **轻量 `WebViewWaitEval` 查询**（`src/webview_probe.rs` 的 `script_result_exists`）：`wait_action_satisfied` 直接查 `script_results` map，不再经完整 JSON 快照。
3. **9 个诊断数组单点 FIFO 上限裁剪**：`callbacks` 4096、`response_metadata` 4096、`focus_transitions` 1024、`bounds_history` 512、`failures`/`handoff_events`/`blocked_schemes`/`fault_events` 各 1024、`process_snapshots` 256；在 `sync_on_ui_thread` 尾部与每次 `probe_evidence_snapshot` 生成前裁剪，输出与常驻内存均有界。`script_results` 按 key 保留不淘汰。与 PLAN-056 的非顶层响应短路及 `ContentLoading` 流式可见性共存。
4. **控制器同步去重（`WebViewApplyCache`）**：按 `(tab_id, controller_generation)` 独立缓存 bounds / visible / zoom。`SetBounds` 与 `SetIsVisible` 只在值或代次变化时下发（保留 056 `theme_changed` 对所有 `com_tabs` 背景色更新与 `bounds_history` 逻辑；不触碰 056 预热 `spare_controller`）；`SetZoomFactor` 同代次同 `f64::to_bits` 不再重复下发或追加回调日志。3 处 `com_tabs` 移除路径与环境重置/`close_all` 均清理缓存键。

## 2. 规范落地（SD-01）

- 落盘目标：`docs/specs/auto-shell.md` `- **证据字段**` 条目（保留原句，在其后追加 reviewer freeze 的精确段落）。
- 落盘后 `docs/specs/auto-shell.md` SHA-256：`07d20985cf24ab8007257a4f8d2de08ba147856293ca9bb61755ea91016deca1`。
- 内容覆盖：UI 线程实时生成与非 UI 线程回退缓存刷新时机（含 `script_done` 完成沿与 `close_all`）、稳态空闲拍零全量深拷贝、既有字段集合不变、9 项上限与 FIFO 语义、`script_results` 不淘汰及 `script_result_exists` 查询用途。

## 3. 验证结论与计时摘要

全部日常验证使用 debug/incremental `--offline`，未做日常 Release 构建（遵循 `test-discipline`）。多窗口真实 WebView 测试统一用 `--test-threads=1` 串行口径（默认并行在同一桌面多窗口互抢焦点/遮挡会致 `min_frames` 超时；原始并行失败日志亦留档核对过）。完整会话报告表见归档 Plan §8.1。

- 新增 6 个用例逐例实测（Round 2 独立 reviewer 复测值）：V-01 0.209s、V-02 0.033s、V-03 0.400s、V-04 <0.001s、V-05 <0.001s、V-06 0.045s，全部远低于 ≤10.000s 门禁。
- 全量 lib 单测 69/69 通过（reviewer Round 2 实测 harness 0.48s）；`autoscape_plan057_webview_ui_responsiveness` 2/2 通过；`autoscape_plan025_daily_browsing p025_v03_` 通过（另 `v04`/`v05` 工作期实测通过）。
- 最终代码提交 `5a87c2b` 上串行回归：`autoscape_webview_probe` 全套 `--test-threads=1` 5/5 通过（harness 209.06s，含新增 `before` 末 key `sec` 断言）；`autoscape_plan056_progressive_streaming_load` 串行 5/5 通过（harness 82.41s）；前轮 `webview-new-tab` 2/2、`browsing_data p019_v03_` 4/4、`plan049` 4/4 通过（对应路径未被后续 diff 改变）。`cargo check --offline --bin auto-scape` exit 0，`auto-scape` 自身 0 warnings。
- 实机独立窗口性能对照（同一 `measure_idle_gui.ps1`、同机先后运行）：
  - 纯静态小页基线地板：基线 `83f295d` GUI 线程 10s 平均 CPU 30.06%，分支 28.37%（证明原 AC `<15%` 低于平台地板）。
  - **200 次顶层刷新累积后**（夹具实际为 2 个网页页签 `u1`/`u2` + 40s 静置，见 O-04）：基线 10s 平均 GUI 线程 CPU **47.04%**，分支 **22.38%**（相对降低 **52.4%**），满足 r6 对照阈值（≥30%）且低于纯静态地板。
  - 实机 30 次 `selecttab`：`script_completed=true`、最终 `active_tab` 精确符合预期、`errors=[]`、`webview-start`/`webview-commit` 保持初始 3 次（切页零重导航/零重载），进程 exit 0。
- 独立复审：Round 1 发现 High 级证据新鲜度回归 F-01（`wvwaiteval` 无命令/outcome 完成沿缓存未刷新，外部脚本 4/4 复现 `before` 缺 `finalkey`）；第 1 次有界修复闭合（完成沿补刷一次），reviewer 在 `5a87c2b` 上独立复跑外部反例、进程内负控与含 `sec` 断言的真实 e2e 均通过，Round 2 裁 `pass`。

## 4. 残余限制与预存问题（如实保留，不在本切片内修改）

- Debug 下宿主保留 20ms `ShellTick` 与 `step()`/`sync_from_host`/`view()` 固定地板约 22–30% 单核（本计划非目标，不改 `tick_interval_ms`）；脚本未完成拍为保证跨线程缓存新鲜仍会刷新缓存。
- 基线预存测试问题（均未修改旧断言，有 `83f295d` 未修改基线实证）：`autoscape_plan025_daily_browsing` 的 `p025_v01`/`p025_v02` 在基线即失败（本地页签关闭栈/omnibox 路由，与 WebView 无关）；`autoscape_browsing_history::p014_v01_real_window_web_commits` 在分支与基线上均全部功能断言通过，仅卡自带最后一行 `elapsed < 10s` 硬编码断言（分支 45.15s、基线 42.84s，受 Debug 下 `.at` 编译/启动与关窗后既有 ACE 快照解析开销影响）。
- 日常验证未跑 Release 构建/性能；不自动重启用户当前运行的应用实例或生成发布包。
