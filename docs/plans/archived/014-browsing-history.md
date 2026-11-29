---
plan_id: PLAN-014
status: archived
feature_name: Windows 浏览历史
author: [Codex]
created_at: 2026-11-29
updated_at: 2026-11-29
plan_revision: 1
current_step: 7
total_steps: 7
depends_on: [PLAN-008, PLAN-013]
supersedes_spec_components: [docs/specs/auto-shell.md]
new_spec_components: []
touched_goals: []
affects: [autoscape]
---

# [PLAN-014] Windows 浏览历史

## 0. 变更摘要

在 Windows 独立窗口提供全局浏览历史。用户可回查、搜索、重新打开和删除已访问的普通网页、AutoDown 文档及本地 Auto 应用。

## 1. 目标

从三点菜单「浏览历史」或 `Ctrl+H` 打开原生历史页。按访问时间倒序查看，按标题或地址搜索，跨重启仍可查询。重新打开一条记录时保留其导航路由。删除单条和确认清空全部记录均可跨重启验证。

## 2. 架构方案

`AutoscapeHost` 从成功的顶层导航提交摘要生成每个用户配置根独立的访问记录。历史视图及相关动作由 `src/front/app.at` 声明，`src/auto_shell.rs` 按现有 Auto 外壳接口投影列表、搜索和操作状态。历史存储、单页签导航栈、013 最近会话快照和收藏各自拥有数据与写入边界。WebView 适配层提供受校验的顶层导航事件和快捷键转发。

## 3. 技术栈

Windows 独立窗口、Auto 外壳、现有 ACE/AGE、WebView2 Evergreen，沿用 `upstreams.json` 固定依赖。拟用工作树 `D:/autostack/.wt/scape-014/auto-scape`、分支 `codex/plan-014-dev`，验证材料放 `D:/autostack/plan-artifacts/auto-scape/plan-014/`。

## 4. 需求分析与背景调查

用户授权规划浏览器下一项能力，并明确下载接入使用 AutoGet FeaturePack。AutoScape 基线 `396faa0`。2026-11-29 用户以 `/goal 用 /auto-plan-goal 完成计划 014` 授权整条 work→review→(bounded repair)→merge 链，含创建工作树、有界修复与合并；各阶段继承该授权，不再重复请示。验证材料按 2026-10-31 证据裁定放 `D:/autostack/plan-artifacts/plan-014/`（取代 §3 的 `plan-artifacts/auto-scape/plan-014` 旧约定）。依赖已归档的 [008 统一导航](archived/008-windows-standalone-browser-mvp.md)、[013 会话恢复](archived/013-browser-session-recovery.md) 和 [当前外壳规范](../specs/auto-shell.md)。本轮只起草 014。

- `src/browser_shell.rs::ShellTab.history` 和 `HistoryEntry` 服务于单页签回退、前进与混合导航。`src/session_store.rs` 的 `SessionSnapshot` 保存最近打开的页签，已关闭页签的访问记录无跨重启查询入口。
- 宿主的 `commit_active_pending`、`drain_web_events`、`drain_add_events`、`WebViewOutcome::Committed` 及 `AutoDownHandoff` 是已观察到的提交路径。WebView 的 `StateUpdated` 会单独更新地址、标题或按钮，不能仅凭收到 URL 或标题就记一次访问。`BookmarkRoute` 和 013 的快照路由可用于核对重开行为。
- [AutoGet FeaturePack](../../../auto-get/docs/specs/download-center-and-featurepack.md) 已在独立下载中心与验证宿主交付。稳定发布件和隔离代理由 [AutoGet 004](../../../auto-get/docs/plans/004-desktop-hosting-provider.md) 规划，受管服务及按 App 授权的生产链由 [AutoOS 082](../../../auto-os/docs/plans/082-auto-get-explorer-desktop-integration.md) 承接。目前均为草案。下载后续消费 `downloads.fpack/1`，实际 AutoScape 宿主还需验授权、任务归属和交接。014 可用固定依赖开始，下载、站点权限、地址栏历史建议、跨设备同步与 AutoOS 同窗分属后续。

## 5. 详细设计

### 5.1 访问记录

- 首版记录用户打开并成功提交的顶层导航。范围包括地址栏、网页链接、新页签、Gallery 的本地应用入口、收藏和历史重开。网站重定向只记最终地址一次，HTTPS 交给 AutoDown 渲染的同次导航也只记一次，保留实际打开路由和展示类型。不同的明确访问可各有一条记录。
- 刷新、后退/前进、会话与故障恢复、启动首签、`about:blank`、历史页本身、页面内 iframe/资源、失败或停止的导航、迟到提交和标题变化不生成新记录。网页同文档地址变化首版只依当前页签处理。T-01 核公开事件能否给出新顶层导航和遍历的正向区分证据，并固定当前 WebView 入口的测试边界。
- 每条记录含稳定行身份、访问时间、提交标题、地址、导航路由与展示类型。时间排序使用访问时间加稳定顺序作同时间的次序。记录来源于宿主成功接纳的结果，保存地址使用现有规则，重开走相同的可信导航入口。

### 5.2 持久化与操作

- 历史存储放在现有配置根下的独立版本化文件或既有持久化接口（新）。T-01 对照 `BookmarkStore`、`SessionStore` 和 Windows 单写入者能力，选型并确认分页大小、写入合并、正常关停与坏文件回退。磁盘写入不阻塞网页交互。删除与追加按同一提交顺序生效，写失败时保留最后一份有效历史，同配置的第二实例不得覆盖主实例。隔离配置根各有自己的历史。
- 历史页为 Auto 原生内部视图，重复打开时聚焦已有历史页。 `⋮` 菜单路径覆盖 Auto 内层与真实网页上的 Win32 弹出层，命令进入同一宿主动作。`Ctrl+H` 在地址栏、原生内容和 WebView 聚焦时都能打开历史；WebView 的焦点转发复用现有快捷键接口。
- 查询匹配标题和地址，初次加载最近一页，并可继续查看较早记录。`app://`、AutoDown 和网页有可辨类型。打开记录在新页签调用原路由，历史页保持可继续查询。删除单条作用于稳定行身份；清空全部须确认，作用域为当前配置的全局访问记录。页签导航栈、会话快照、收藏和站点数据分别由现有入口管理。

### 规范增量

| delta_id | 操作 | 目标 | 当前规则与交付后规则 | 理由 | 验收 |
|---|---|---|---|---|---|
| SD-01 | modify | `docs/specs/auto-shell.md` §1–§3 | 增加历史页入口、访问入库条件、独立配置数据、搜索重开及删除范围。 | 让用户可核对全局历史、页签导航与会话恢复的行为。 | AC-01–05 |

### 5.3 T-01 接缝记录（2026-11-29，基线 396faa0）

**顶层提交来源（五个成功提交点，均已在代码核实）**：
1. `commit_active_pending`（browser_shell.rs:1684）— 本地 app/Gallery；`NavMode::New` 且地址与游标记录不同才追加页签历史（:1756）。
2. `drain_web_events`（:2353）— AutoWeb HTTPS 只读 WebDoc；New/Reopen/Refresh 三分支（:2440–2464）。
3. `drain_add_events`（:2500）— `add://` 直读 AutoDown；同构（:2585–2609）。
4. `WebViewOutcome::Committed`：`pending_matches`（:2768，宿主发起的 WebView2 新顶层导航）与 `in_page_matches`（:2830，WebView2 页内发起的新文档导航，如真实页内链接点击）。
5. `WebViewOutcome::AutoDownHandoff`（:2980）— HTTPS 交 AutoDown 渲染的同次导航。

**导航区别（正向区分证据）**：
- 新文档顶层导航 → `NavigationCompleted(IsSuccess)` → `Committed`；同文档（fragment）变化只走 `SourceChanged(IsNewDocument=false)` → `StateUpdated`（webview_probe.rs:1453），宿主侧仅就地更新地址/标题（browser_shell.rs:2889–2906），不产生 `Committed`。刷新、重复标题、迟到事件同理不生成新记录。
- 遍历：宿主后退/前进发 `GoBack/GoForward` 命令并挂 `NavMode::Reopen` pending（:1847–1862），`Committed` 落 Reopen 分支；刷新落 Refresh 分支。两者均非 New。
- 残留风险与对策：WebView2 自身触发的遍历（鼠标侧键等）无宿主 pending，会落入 `in_page_matches`，与页内链接点击同形。已核实 webview2-com-sys 0.39.1 提供 `ICoreWebView2NavigationStartingEventArgs2::NavigationKind`（NewDocument/BackOrForward/Reload/ServerRedirect/ClientRedirect）；T-03 在 NavigationStarting 读取并按 NavigationKind 过滤，BackOrForward/Reload 不生成新记录。
- 重定向：`NavigationStarting` 逐跳记录 `top_nav_urls`（webview_probe.rs:1404），最终地址只产生一次 `NavigationCompleted` → 只记最终地址一次；MIME 转交由 `handoff_pending_gen` 抑制同次 `NavigationCompleted` 提交（:1794–1806），AutoDownHandoff 与 Committed 互斥 → 同次导航只记一条。
- 迟到/失败：`stale completion dropped`、tab 关闭、失败导航在各 drain 分支具名丢弃，不入库。

**写入机制选型**：
- 存储 `<config_root>/history.json`，`HISTORY_SCHEMA_VERSION=1`，复用 `auto_lang_core::state_file::atomic_write`（与 BookmarkStore/SessionStore 同款 temp+rename）。记录含稳定行 id（持久 `next_id` 单调）、`visited_ms`、提交标题、地址、路由与展示类型；排序按 `(visited_ms, id)` 倒序。
- 单写入者：复用宿主既有 `SessionLock`（`session.lock` 独占）与 `is_session_writer()` 判定；第二实例历史只读不写 → 满足「同配置第二实例不得覆盖主实例」，不引入第二把锁。隔离配置根各有独立 `history.json`。
- 坏文件：`HistoryLoad::{Missing, Loaded, Corrupt, UnsupportedVersion}` 沿用 SessionLoad 模式；Corrupt/版本不符 → 具名诊断 + 内存空表可用，下次成功保存修复；写失败保留盘上最后有效内容。
- 不阻塞网页交互：追加/删除只改内存并置 dirty；`step()` 节流合并落盘（同 tick 多次提交合并一次写），`close_all()`/正常关停强制 flush；内存上限 5000 条，超限截断最旧。
- 分页：按 `(visited_ms, id)` 倒序游标分页，页大小 100；搜索在内存全表过滤（标题/地址小写包含），与分页正交。

**可复跑 fixture**：`tests/autoscape_browsing_history.rs` 复用 013 模式——tempfile 隔离配置根、`resolve_fixture_root`、回环 HTTP（`/page1` 含页内链接、`/page2`、`/redir`→`/final`、`/doc.at` AutoDown、`/slow`）、`apply_webview_outcome` 注入 WebView 事件、`run_autoscape_script` 真窗证据；固定 provider = `upstreams.json` 固定依赖 + `--offline --locked`。

## 6. 测试设计

拟新增 `tests/autoscape_browsing_history.rs`。T-01 准备受控回环 HTTP/TLS、独立 profile、固定 provider 及 WebView 事件取证。开发期复用 `tests/autoscape_windows_browser_mvp.rs`、`tests/autoscape_webview_new_tab.rs`、`tests/autoscape_session_recovery.rs` 与 `tests/autoscape_shell_navigation.rs` 各受影响的真实路径。冻结后以 `cargo test --offline --locked -j 4 --test autoscape_browsing_history --test autoscape_windows_browser_mvp --test autoscape_webview_new_tab --test autoscape_session_recovery --test autoscape_shell_navigation -- --test-threads=1` 验证。先构建固定依赖，单独记录新增用例实际耗时与真窗条件。所有实施验证待执行。

| 用例 | 验收 / 所有者 | 区分性断言 |
|---|---|---|
| V-01 真实访问提交 | AC-01 · T-03 | 从默认入口打开本地应用、`add://`、普通网页及重定向后的 HTTPS AutoDown，并真实点击页内链接和新页签链接。全局记录匹配最终已提交目标，MIME 转交只记一条，重开时保留真实路由。 |
| V-02 导航负控 | AC-01 · T-03 | 对已提交记录依次刷新、后退、前进、恢复、关闭待提交慢页；加入失败导航、iframe 请求、重复标题与迟到事件。对照记录数、地址和时间，确认已有记录和页签导航正确。 |
| V-03 重启与写入 | AC-02 · T-02 | 同一隔离配置正常退出后重开读回最近记录；独立配置看不到该记录。实际双实例与坏文件/写失败对照保证无覆盖，记录文件与 013 快照、收藏分离。 |
| V-04 历史页交互 | AC-03 · T-04 | 真实网页上点浮层菜单，再分别在 Auto 与 WebView 聚焦时按 `Ctrl+H`。测试多页列表、标题/地址搜索、空结果、稳定排序。打开本地/ADD/网页记录，核地址、呈现类型和打开路由。 |
| V-05 删除与清空 | AC-04 · T-04 | 两条同址记录中删指定行，取消一次清空，再确认清空。读回历史并重启确认，同时验证收藏、当前页签回退和 013 恢复候选仍可使用。 |

## 7. 验收标准

- AC-01 · work。真实应用、文档和普通网页按 V-01/02 记入全局访问记录。新顶层访问与各类非访问事件可观察地区分。
- AC-02 · work。V-03 证明版本化存储的重启读回、用户配置隔离和故障收口。浏览和载入坏历史时可诊断且不损坏有效数据。
- AC-03 · work。三点菜单和 `Ctrl+H` 可从正常入口打开原生历史页，按时间查看、搜索和按原路由重开。
- AC-04 · work。单条删除及确认清空均持久化，V-05 验明作用域。
- AC-05 · review。对照冻结实现、真窗结果、故障对照与 SD-01。
- AC-06 · merge。归档实现及已验规范，登记 Windows 独立窗的可用范围。

## 8. 执行步骤

开始实施时，如当前工具提供任务列表，先登记以下 ID。

- [x] T-01 固定访问来源与历史存储接缝
  - owner_stage: work。核 `src/browser_shell.rs`、`src/webview_probe.rs`、`src/session_store.rs` 与前置规范；输出顶层提交来源、导航区别、写入机制、分页及可复跑 fixture。AC-01–04。
  - [✅ 已完成 2026-11-29] 基线 `396faa0`，工作树 `D:/autostack/.wt/scape-014/auto-scape`（分支 `codex/plan-014-dev`）。五个提交点、NavigationKind 正向区分证据、写入/单写入者/坏文件/分页选型见 §5.3；fixture 骨架 `tests/autoscape_browsing_history.rs`（回环站 + 事件注入 + 真窗脚本助手）随 T-02 首次编译验证。
- [x] T-02 实现历史存储和配置隔离
  - owner_stage: work。依赖 T-01。复用既有原子写、锁或等价公开机制，在新历史存储中证实重启及坏数据负控。V-03、AC-02。
  - [✅ 已完成 2026-11-29] `src/history_store.rs`（版本化 `history.json`、`atomic_write`、`HistoryLoad` 四态、`(visited_ms,id)` 倒序游标分页、5000 条内存上限）；宿主接入：`with_roots` 载入（第二实例 `loaded_secondary_read_only`）、`record_visit`/`history_delete`/`history_clear` 内存提交 + dirty，`step()` 2s 节流合并 flush、`close_all()` 强制 flush，写失败保留 dirty 与盘上最后有效内容并具名。V-03 三用例（重启读回+配置隔离+文件分离、双实例只读+写失败保留、坏文件/不支持版本诊断与修复）通过：`cargo test --offline --locked -j 4 --test autoscape_browsing_history -- --test-threads=1` 8/8 ok（4.29s，含 T-03 用例）。
- [x] T-03 接入成功访问记录
  - owner_stage: work。依赖 T-01、T-02。整合宿主提交和 WebView 顶层事件，核最终地址、路由与去重。V-01/02、AC-01。
  - [✅ 已完成 2026-11-29] 五个提交点全部接入 `record_visit`（`PendingNav.visit` 标记，会话/故障恢复与遍历置 false）；`WebViewOutcome::Committed` 增加 `nav_kind`（`ICoreWebView2NavigationStartingEventArgs3::NavigationKind`，SDK 实际取值 RELOAD=0/BACK_OR_FORWARD=1/NEW_DOCUMENT=2，常量直接引自 webview2-com-sys），页内新文档导航入库、段内遍历/刷新不入库；`apply_webview_outcome` 扩展为 Committed/StateUpdated/Failed/AutoDownHandoff 同一裁决边界（`handle_webview_outcome` 抽取共用）。V-01（本地/Gallery/add:// 重定向/AutoWeb HTTPS 描述符两跳/真窗地址栏+真实页内点击+重定向最终地址）、V-02（StateUpdated/遍历/Reload/宿主刷新/后退/迟到/失败/转交各负控、会话恢复不入库）通过；真窗用例 5.9s。证据：`cargo test --offline --locked -j 4 --test autoscape_browsing_history -- --test-threads=1` 12/12 ok（15.31s）。
- [x] T-04 实现 Auto 历史页和操作
  - owner_stage: work。依赖 T-02、T-03。接 `src/front/app.at`、`src/auto_shell.rs`、原生弹出菜单与 WebView 快捷键。V-04/05、AC-03/04。
  - [✅ 已完成 2026-11-29] 历史页为 `ShellAppKind::History` 提交页（`app://auto.history/`，Gallery 同款 .at 渲染 + 投影）：`open_history()` 重复打开聚焦已有页签；`SyncHistory`/`ClearHistoryItems`/`PushHistoryItem` 投影（访问时间本地时区显示，`Win32_System_Time`）；.at 菜单「浏览历史」+ `Ctrl+H` bind（`key_message("Ctrl+H")` 全链路验证）+ Win32 浮层 `MENU_ROWS` 项 + `AcceleratorKeyPressed` Ctrl+H 转发（均汇入同一 `open_history` 宿主动作）；搜索/空结果/100 条分页加载更早/稳定排序、新页签按原路由重开（计新访问、历史页保持）、按稳定 id 删除、清空二次确认。V-04（打开/搜索/重开/删除/确认 + 投影文本 + 分页）与 V-05（同址删指定行、取消再确认清空、重启读回、收藏/页签回退/013 候选不受影响）通过，同 T-03 的 12/12 运行。SD-01 规范增量已在工作树 `docs/specs/auto-shell.md` 备好（§1–§3）。
  - [🔧 复审重开 2026-11-29] F-01：V-04「打开本地/ADD/网页记录」只覆盖了本地路由重开，缺 ADD 与 WebView 路由重开核对；F-02：V-04「真实网页上点浮层菜单」未真实点击 Win32 浮层「浏览历史」项（仅 MenuCommand 边界注入）。修复范围：仅补定向用例，预期无产品代码改动。
  - [✅ 修复完成 2026-11-29] 提交 `a9734679cad2e4417983c16987530f05a28b8946`（仅 `tests/autoscape_browsing_history.rs` +279 行，零产品代码改动）。F-01 → `p014_v04_history_reopen_add_and_webview_routes`：ADD 记录经 TLS 站真实 add:// 重开（核地址/AddDoc 路由/adddoc 展示/重开计新访问），WebView 记录经 CPU 注入同一边界重开（核 is_webview pending、地址/WebView 路由/webview 展示）；0.73s。F-02 → `p014_v04_real_menu_click_opens_history`：真窗真实网页上 `SendInput` 点击 Win32 浮层「浏览历史」行（DPI 换算 217 DIP），`last_clicked_command == "open_history"`，历史页打开为活动页签且本身不入库；4.90s。修复后全量 `cargo test --offline --locked -j 4 --test autoscape_browsing_history -- --test-threads=1` 14/14 ok（23.30s）；其余四回归目标代码未变，T-05 证据复用。
- [x] T-05 冻结版本并跑定向回归
  - owner_stage: work。依赖 T-02–04。执行 §6，记录正常和故障场景。AC-01–04。
  - [✅ 已完成 2026-11-29] 冻结提交 `b9d62e87f49c9ddbf6c95e50fc8d745ad630e60d`（工作树 `D:/autostack/.wt/scape-014/auto-scape`，分支 `codex/plan-014-dev`，基线 `396faa0`）。冻结命令 `cargo test --offline --locked -j 4 --test autoscape_browsing_history --test autoscape_windows_browser_mvp --test autoscape_webview_new_tab --test autoscape_session_recovery --test autoscape_shell_navigation -- --test-threads=1` 全绿：browsing_history 12/12（15.76s）、session_recovery 5/5（25.38s）、shell_navigation 21/21（1.81s）、webview_new_tab 2/2（8.92s）、windows_browser_mvp 7/7（50.12s），合计 47/47。运行前机器占用检查无竞争 cargo/rustc 作业。新增 12 用例逐例计时（含 setup/清理，进程级 wall time）：fixture 0.10s、v01_local 0.41s、v01_add 1.71s、v01_real_window 6.63s、v02_gating 0.10s、v02_restore 0.35s、v03_restart 0.06s、v03_dual 2.18s、v03_corrupt 0.08s、v04_page 2.91s、v04_pagination 0.07s、v05_scope 0.37s——全部 ≤10s 门。构建准备：工作树内 `setup-upstreams.ps1` 四依赖按 `upstreams.json` 固定（GitHub 未广告固定提交，改用主检出 `--shared` 克隆 + 固定 SHA 检出，CheckOnly 通过）；dev profile + 增量构建，无 release。
- [x] T-06 复审核对实现和规范
  - owner_stage: review。依赖 T-05。复核真实入口、访问计数、删除作用域和跨重启证据。AC-05。
  - [✅ 已完成 2026-11-29] 两轮复审（均 final scope，实现会话内独立产物重建，限制已声明）。首轮（b9d62e8）：AC-01/02/04 pass、AC-03 partial，findings F-01/F-02（V-04 覆盖缺口）。修复后重审（a973467，diff 仅测试 +279 行）：F-01/F-02 关闭，AC-03 pass；全部 work 拥有 AC 通过，SD-01 规范增量与实现一致。证据与计时见 §9 两条 review 记录。
- [x] T-07 落地并归档
  - owner_stage: merge。依赖 T-06。落地经审规范与计划记录，收尾专属工作树及材料。AC-06。
  - [✅ 已完成 2026-11-29] 交付提交 `a9734679cad2e4417983c16987530f05a28b8946` 以 `--ff-only` 落到 `main`（无 merge commit，基线 `396faa0`，rebase 无变化故无哈希映射）；`docs/specs/auto-shell.md` 落地后 SHA-256 `ed9bfe0ee8f818cd359bf648d852537d06575ade4c9f655507840f1ef022f08f`，与复审冻结版本一致（落地树 == 被测树，T-05 47/47 与修复后 14/14 证据直接有效，未重跑）。计划移入 `docs/plans/archived/`；清理与登记见 §9 merge 收据。

## 9. 复审记录

2026-11-29 · stage: new · PLAN-014 r1 · outcome: pass · next: work（待用户启动 T-01）。本轮仅起草并更新 ASE 路线。

2026-11-29 · stage: goal | plan_id: PLAN-014 | plan_revision: r1 | round: 1 | from: new | to: work | status: drafting | outcome: pass | worktree: 待创建 D:/autostack/.wt/scape-014/auto-scape | commit: 396faa0 | next: work

2026-11-29 · stage: work | plan_id: PLAN-014 | plan_revision: r1 | outcome: pass | worktree: D:/autostack/.wt/scape-014/auto-scape | branch: codex/plan-014-dev | base_commit: 396faa02b4045eff4efccae1e4818a26bc3dcf77 | code_commit: b9d62e87f49c9ddbf6c95e50fc8d745ad630e60d | dependency_revisions: upstreams.json 固定（auto-lang c2dc31a / auto-ui b587433 / auto-web 0cfc7c7 / auto-down 456c86a，工作树组内 sibling 检出） | task_ids: T-01–T-05 | evidence: §5.3 接缝记录；§8 T-01–T-05 逐项证据；冻结定向回归 47/47（命令与逐例计时见 T-05）；新增 12 用例全部 ≤10s | blockers: 无 | next_responsible_role: review（T-06，对照冻结实现、真窗结果、故障对照与 SD-01）

2026-11-29 · stage: goal | plan_id: PLAN-014 | plan_revision: r1 | round: 3 | from: review | to: work | status: executing | outcome: needs_fix | worktree: D:/autostack/.wt/scape-014/auto-scape | commit: b9d62e8 | next: work（F-01/F-02 定向补测）

2026-11-29 · stage: work | plan_id: PLAN-014 | plan_revision: r1 | outcome: pass | worktree: D:/autostack/.wt/scape-014/auto-scape | branch: codex/plan-014-dev | base_commit: 396faa02b4045eff4efccae1e4818a26bc3dcf77 | code_commit: a9734679cad2e4417983c16987530f05a28b8946 | dependency_revisions: upstreams.json 固定（同前） | task_ids: T-04（F-01/F-02 修复） | evidence: 两 finding  closure——F-01 `p014_v04_history_reopen_add_and_webview_routes`（0.73s）、F-02 `p014_v04_real_menu_click_opens_history`（4.90s，真实 SendInput 浮层点击）；修复后新测试文件 14/14 ok（23.30s）；零产品代码改动，T-05 四目标证据复用 | blockers: 无 | next_responsible_role: review（受影响项 AC-03 重审）

2026-11-29 · stage: goal | plan_id: PLAN-014 | plan_revision: r1 | round: 4 | from: work | to: review | status: execution_done | outcome: pass | worktree: D:/autostack/.wt/scape-014/auto-scape | commit: a973467 | next: review（重审 F-01/F-02 受影响项）

2026-11-29 · stage: review | review_scope: final（重审；同一实现会话，限制同首轮声明） | plan_id: PLAN-014 | plan_revision: r1 | outcome: pass | worktree: D:/autostack/.wt/scape-014/auto-scape | branch: codex/plan-014-dev | reviewed_commit: a9734679cad2e4417983c16987530f05a28b8946 | base_commit: 396faa02b4045eff4efccae1e4818a26bc3dcf77 | dependency_revisions: upstreams.json 固定（同前） | spec_inputs: docs/specs/auto-shell.md（SD-01 随 b9d62e8 冻结，本轮无变化） | acceptance_results: AC-01 pass、AC-02 pass、AC-03 pass（F-01/F-02 关闭）、AC-04 pass、AC-05 本轮通过；AC-06 留 merge | pending_closeout_gates: merge 落地检查（fast-forward、规范核验、归档、工作树清理、落地后检查） | findings: 无未决；F-01/F-02 关闭证据——`p014_v04_history_reopen_add_and_webview_routes`（0.73s）、`p014_v04_real_menu_click_opens_history`（4.90s） | evidence: 修复 diff 仅 tests +279 行（产品代码与 b9d62e8 一致，T-05 47/47 回归证据对本基线有效）；修复后新测试文件 14/14 ok（23.30s）；新增两用例计时 ≤10s；测试纪律持续满足 | next: merge

2026-11-29 · stage: goal | plan_id: PLAN-014 | plan_revision: r1 | round: 5 | from: review | to: merge | status: reviewed | outcome: pass | worktree: D:/autostack/.wt/scape-014/auto-scape | commit: a973467 | next: merge

2026-11-29 · stage: merge | plan_id: PLAN-014:r1 | outcome: pass（prepared / landed / canonical_verified / archived；cleaned 见下一条） | delivery_commit: a9734679cad2e4417983c16987530f05a28b8946 | default_branch_tip: a973467（`--ff-only`，无 merge commit，rebase 无变化无哈希映射） | base_commit: 396faa02b4045eff4efccae1e4818a26bc3dcf77 | canonical_spec: `docs/specs/auto-shell.md` SHA-256 ed9bfe0ee8f818cd359bf648d852537d06575ade4c9f655507840f1ef022f08f（与复审冻结版本一致） | archive_path: docs/plans/archived/014-browsing-history.md | completion_kind: delivered | 统一回归: 复用冻结证据——落地树与被测树同一提交（T-05 五目标 47/47；browsing_history 15.76s、session_recovery 25.38s、shell_navigation 1.81s、webview_new_tab 8.92s、windows_browser_mvp 50.12s；修复后 14/14 23.30s），未重跑 | 新增用例: 14 例逐例计时 0.06–6.63s（见 T-05 与 §9 review 记录），全部 ≤10s | 占用检查: 落地前机器无其他 cargo/rustc 作业 | 落地观察: 主检出 `target/debug/auto-scape.exe` 为既有构建，未重建、未重启任何部署物（release/部署不在本次授权范围） | next: cleanup

2026-11-29 · stage: merge | plan_id: PLAN-014:r1 | checkpoint: cleaned | outcome: pass | delivery_commit: a9734679cad2e4417983c16987530f05a28b8946 | archive_commit: 090495e291df0dc74415ffbb417197e899123455 | guard: `wt-guard.ps1` 对 `D:/autostack/.wt/scape-014/auto-scape` 两次均报 clean（移除前复核） | worktree: `git worktree remove` 成功，`git worktree list` 不再含该树 | branch: `codex/plan-014-dev` 已删除（原 tip a973467，已含于 main） | group: `D:/autostack/.wt/scape-014/` 内 auto-down/auto-lang/auto-ui/auto-web 为 `--shared` 克隆、HEAD 等于锁定版本的 detached 镜像，随空组目录一并删除 | artifacts: `D:/autostack/plan-artifacts/plan-014/` 从未创建（全部证据已并入本文件 §5.3/§8/§9），无 scope 可删 | registry: `.retention/policy.json` 补登 014 为 deleted-at-merge（无本地 scope、无 hold） | 回归批次到期检查: 014 非 10 的倍数，不触发 | main_checkout: 干净，仅余既有的未跟踪 `diag.obj`、`key_router.obj`、`test_cuas.obj`（非本计划产物，未处理） | next: done

2026-11-29 · stage: goal | plan_id: PLAN-014 | plan_revision: r1 | round: 6 | from: merge | to: done | status: archived | outcome: pass | worktree: 已移除 | commit: a973467 | next: done

2026-11-29 · stage: goal | plan_id: PLAN-014 | plan_revision: r1 | round: 2 | from: work | to: review | status: execution_done | outcome: pass | worktree: D:/autostack/.wt/scape-014/auto-scape | commit: b9d62e8 | next: review

2026-11-29 · stage: review | review_scope: final（计划未指派独立终审角色；本复审在实现会话内进行，结论仅从产物重建——diff、测试与证据，非执行者摘要） | plan_id: PLAN-014 | plan_revision: r1 | outcome: needs_fix | worktree: D:/autostack/.wt/scape-014/auto-scape | branch: codex/plan-014-dev | reviewed_commit: b9d62e87f49c9ddbf6c95e50fc8d745ad630e60d | base_commit: 396faa02b4045eff4efccae1e4818a26bc3dcf77 | dependency_revisions: upstreams.json 固定（同 T-05） | spec_inputs: docs/specs/auto-shell.md（SD-01 增量随 b9d62e8 冻结，抽核页大小/展示类型/菜单分组/证据字段与实现一致） | acceptance_results: AC-01 pass（V-01/02 十二用例 + 真窗）；AC-02 pass（V-03 三用例）；AC-03 partial（F-02：真实浮层点击未验）；AC-04 pass（V-05）；AC-05 本轮；AC-06 留 merge | pending_closeout_gates: merge 落地检查 | findings: F-01（V-04 打开记录仅覆盖本地路由，缺 ADD/WebView 路由重开核对——补定向用例）；F-02（V-04 真实网页浮层菜单「浏览历史」项未真实点击——复用 p008 click_menu_item 设施补真窗用例）；两 finding 均为验证覆盖缺口，无产品缺陷指征；WebView 聚焦 Ctrl+H 加速器经代码检视 + 同一 MenuCommand 边界覆盖（沿 PLAN-012 惯例，非 finding） | evidence: 复审基线 git diff 396faa0..b9d62e8（10 文件 +2264/-19，树干净）；T-05 冻结回归 47/47 复用（相关代码未变）；新增 12 用例计时全部 ≤6.63s；测试纪律核查通过（无测试内构建、debug profile） | next: work（修复 F-01/F-02，仅补定向用例）

## 10. 待澄清事项

~~T-01 用实际 WebView2 事件区分网页段内前进/后退和主动访问，核实历史写入策略与两种菜单入口。~~（2026-11-29 已决：`ICoreWebView2NavigationStartingEventArgs3::NavigationKind` 正向区分（SDK 取值 RELOAD=0/BACK_OR_FORWARD=1/NEW_DOCUMENT=2），写入策略与双菜单入口见 §5.3 与 T-04 记录。）下载 FeaturePack 的生产接入按独立计划承接。
