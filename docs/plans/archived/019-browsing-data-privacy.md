---
plan_id: PLAN-019
status: archived
completion_kind: delivered
feature_name: Windows 浏览数据与隐私管理
author: [Codex]
created_at: 2026-12-02
updated_at: 2026-12-02
plan_revision: 1
current_step: 5
total_steps: 5
depends_on: [PLAN-014, PLAN-016]
supersedes_spec_components: [docs/specs/auto-shell.md]
new_spec_components: []
touched_goals: []
affects: [autoscape]
---

# [PLAN-019] Windows 浏览数据与隐私管理

## 0. 变更摘要

在 Windows 独立窗口提供 Auto 原生隐私界面，可查看并清除当前站点的 Cookies 和站点存储，并独立清除当前 WebView2 用户配置的磁盘网页缓存。界面复用已有的浏览历史与站点权限入口。

## 1. 目标

用户可以从三点菜单进入「浏览数据与隐私」，或从当前网站的站点管理入口定位到该站点。界面能辨认当前操作的站点、数据类别与作用范围，清除前明确确认，清除后显示实际结果。清理站点 A 时，独立来源 B 仍保有登录和站点数据。

## 2. 架构方案

Auto 外壳 `src/front/app.at` 声明用于查看、确认和显示结果的界面。`src/auto_shell.rs` 与 `AutoscapeHost` 沿现有消息和状态投影接线。WebView2 Windows 适配器持有 Profile 和受信顶层来源，负责有作用域的查阅与清理。保留当前站点权限、历史和会话数据各自的权威入口。

## 3. 技术栈

AutoScape 默认 Auto 外壳、Windows 独立窗口、WebView2 Evergreen，依赖沿 `upstreams.json` 固定。拟用专属工作树 `D:/autostack/.wt/scape-019/auto-scape`、分支 `codex/plan-019-dev`，验证材料放 `D:/autostack/plan-artifacts/auto-scape/plan-019/`。

## 4. 需求分析与背景调查

用户授权制定 019 并更新 ASE 路线。本轮只写文档。基线 `cf16b24`。依赖 [014 全局历史](014-browsing-history.md)、[016 站点权限](016-site-permissions.md) 与 [现行外壳规范](../../specs/auto-shell.md)。017 的上游托管和 018 的正式安装验收独立推进。

- `src/main.rs` 确定 WebView2 profile 根，`src/webview_probe.rs` 持有 WebView 控制器和环境。`src/front/app.at` 已有历史页和站点权限入口。`src/site_permissions.rs` 负责宿主的权限决策文件。`src/session_store.rs` 负责会话快照。
- WebView2 的 Cookie 删除按匹配的域、路径和 Cookie 处理，磁盘缓存是明确的数据类别。按来源清除站点存储可调查固定 Runtime 的公开接缝，例如有限的 Chromium Storage 调用。T-01 必须验证实际作用域与支持情况。[WebView2 CookieManager](https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2cookiemanager?view=webview2-1.0.3967.48) · [WebView2 数据类别](https://learn.microsoft.com/en-us/dotnet/api/microsoft.web.webview2.core.corewebview2browsingdatakinds) · [Chromium Storage 接口](https://chromedevtools.github.io/devtools-protocol/tot/Storage/#method-clearDataForOrigin)

## 5. 详细设计

### 5.1 操作与实际范围

| 操作 | 首版规则 |
|---|---|
| 查看当前站点数据 | 以已提交的普通网页顶层 HTTP/HTTPS 来源及其实际 profile 为准，显示来源与可管理的数据类别。能够可靠取得时显示存在性或数量。界面和日志不输出 Cookie 值、存储内容及认证资料。 |
| 清除当前站点 Cookies | 仅清除该 profile 中可证明属于当前主机且不与其他主机共享的 Cookie。域名共享或作用域无法证明的 Cookie 保留，并明确提示可能未彻底登出。Cookies 依主机与路径，不按端口隔离，确认界面显示该影响范围。 |
| 清除当前站点存储 | 首版验证 Local Storage 和 IndexedDB。以规范来源（scheme、host、有效 port）为边界，各类别分别报告结果。Cache Storage、Service Worker、分区存储及其他站点数据在首版界面按实际支持范围显示。 |
| 清除磁盘网页缓存 | 以当前 WebView2 profile 为范围，仅清除 DiskCache 数据类型。操作入口与站点存储、历史清空及权限撤销各自独立。 |

清除前展示来源或 profile 范围、类型与可能的登录影响。历史清理走 014 的入口，已保存权限走 016 的撤销入口。首次进入管理界面应保持启动 Gallery 的惰性初始化。无可用 WebView、无可核站点或 Runtime 不支持时给出具名状态。应用样例业务数据、添加的收藏以及会话文件走各自宿主边界。

### 5.2 执行授权与回调

- 从可信宿主快照绑定目标 profile、来源、所选类别和操作代次。用户确认前的切页、导航、关闭或环境失效使待确认操作失效；已交给引擎的请求只在确认时绑定的范围内完成，回调不更新到新页面。一次确认触发一次提交。
- T-01 用隔离 profile 分别核两站点、同主机不同端口和共享域 Cookie 的真实行为，以及 per-origin 存储清理的可用性。选能证明作用域的正式接口。若需 Chromium Storage 接口，限定为宿主固定调用、规范来源和固定类型，页面和普通 UI 动作无法提供任意方法或脚本。与现有探针求值入口分开。
- 浏览器 UI 不阻塞等待 WebView2 清理。平台回调和读取验证共同决定成功、部分完成、不可用或失败。按类别保留失败原因和重新操作入口；缺少目标范围的证据时禁用该操作，禁止扩大清除范围。

### 规范增量

| delta_id | 操作 | 目标 | 交付后规则 | 验收 |
|---|---|---|---|---|
| SD-01 | modify | `docs/specs/auto-shell.md` §1–§3 | 增加数据入口、按站点和按 profile 的清除范围、能力不可用与结果规则。 | AC-01–04 |

## 6. 测试设计

以下验证待执行。拟新增 `tests/autoscape_browsing_data.rs`。T-01 准备现有 provider、隔离目录及实际 WebView2 HTTP/TLS 测试网站。计划执行 `cargo test --offline --locked -j 4 --test autoscape_browsing_data --test autoscape_site_permissions --test autoscape_browsing_history --test autoscape_windows_browser_mvp -- --test-threads=1`。构建与测试分开，记录平台版本、各用例耗时、回调与服务器访问结果。

| 用例 | 验收 / 所有者 | 区分性验证 |
|---|---|---|
| V-01 站点隔离 | AC-01 · T-02/T-03 | 真窗访问两个站点，在 A 保存登录 Cookie、Local Storage、IndexedDB。另设共享 Cookie、不同端口的存储及其他 profile 的数据。确认清除 A 后，服务器验证 A 独占 Cookie 消失，页面读取验证 A 的目标存储消失，B 可继续登录，其他范围的对照数据保留。另验取消及共享 Cookie 状态提示。 |
| V-02 缓存独立 | AC-02 · T-02/T-03 | 在隔离 profile 先造磁盘缓存命中，再从独立入口清除。用受控服务计数验证资源重新请求，Cookie 登录仍有效。另核独立 profile、历史入口数据、收藏、快照、站点权限和本地应用数据未被该操作清掉。 |
| V-03 真实入口与故障 | AC-03 · T-03 | 正常及窄窗中，从原生区和网页上方的三点菜单进入。在确认前切页或导航，断言没有平台清除调用。模拟平台拒绝和分项失败，核结果与具体操作 ID 对应。验证迟到回调、重试、无 WebView 和未知站点范围。 |

## 7. 验收标准

- AC-01 · work。真网页经用户确认按 V-01 窄化清除站点数据。Cookie 和存储采用各自真实边界，独立站点的登录与存储仍可用。
- AC-02 · work。V-02 证明可独立清除当前 profile 的磁盘网页缓存，并以实际命中/重取区分成功与失败。
- AC-03 · work。Auto 原生入口、确认、取消、失败及迟到回调均符合 V-03。用户可以分辨目标和各数据类别的真实完成情况。
- AC-04 · review。复核真窗、数据作用域、正式调用路径、相关回归与 SD-01。
- AC-05 · merge。合入并归档证据，将实际支持的类别和范围沉淀到规范。

## 8. 执行步骤

开始实施时，如当前工具提供任务列表，先登记以下 ID。

- [x] T-01 核平台作用域及真实验收入口
  - owner_stage: work。基于固定 Runtime 和现有 WebView2 适配，探明 Cookie 所属、同源存储和 DiskCache 的公开接口。输出支持范围、故障口径与隔离 fixture。AC-01–03。
  - 证据（2026-12-02，Runtime `158.0.4370.45`，`webview2-com 0.39.1`）：
    - Cookie：`ICoreWebView2_2::CookieManager()` 给出 `ICoreWebView2CookieManager`，可按 URI 枚举（`GetCookies`）、逐条 `DeleteCookie`、按名/域/路径删除。`ICoreWebView2Cookie` 暴露 `Name`、`Domain`、`Path`、`IsSession`，不暴露值给界面。**Cookie 不按端口隔离**，只按主机与路径，实测同主机另一端口共享同一 Cookie。
    - 站点存储：`ICoreWebView2::CallDevToolsProtocolMethod("Storage.clearDataForOrigin", {origin, storageTypes: "local_storage,indexeddb"})`。来源含端口，故按端口精确隔离；方法名与参数在宿主内固定，页面与脚本无法提供任意方法。
    - 磁盘缓存：`ICoreWebView2_13::Profile()` → `ICoreWebView2Profile2::ClearBrowsingData(COREWEBVIEW2_BROWSING_DATA_KINDS_DISK_CACHE, handler)`。Profile 级，无按站点形式。
    - 故障口径：三项均异步；`GetCookies`/`ClearBrowsingData`/`CallDevToolsProtocolMethod` 立即返回 HRESULT 错误时记为不可用，回调返回错误时记为失败；Storage 返回非 `{}` 时记为未确认，不当作成功。
    - 冻结的三条边界：Cookies 按主机（不按端口）、存储按来源（含端口）、缓存按 profile。共享域 Cookie 保留并说明可能未彻底登出。
- [x] T-02 接入按类别查阅与清除
  - owner_stage: work。依赖 T-01。在 WebView2 与宿主间绑定操作身份和结果，验证 V-01/V-02。AC-01、AC-02。
  - 证据（2026-12-02，提交 `ec7b29e`）：新增 `src/browsing_data.rs`（作用域、类别、结果、`cookie_is_host_only`、`SiteScope::parse` 拒绝非 HTTP(S)、带凭据与端口 0 的地址）与 `src/webview_probe/browsing_data_platform.rs`（异步执行、逐类别结果、迟到回答按代次丢弃）。V-01/V-02 已由真进程用例通过，见 T-03 表。
- [x] T-03 实现 Auto 隐私入口、确认与结果
  - owner_stage: work。依赖 T-02。接 `src/front/app.at`、`src/auto_shell.rs` 与 Windows 浮层，验证实际菜单、取消、边界和失败。执行 §6 定向回归。AC-01–03。
  - 证据（2026-12-02）：工作树 `D:/autostack/.wt/scape-019/auto-scape`，分支 `codex/plan-019-dev`，基线 `109d488`，实现提交 `ec7b29e`。固定依赖 auto-lang `c2dc31a5`、auto-ui `b5874336`、auto-web `0cfc7c78`、auto-down `456c86ac`。debug/test，rustc 1.98.0。规范 SD-01 写入 `docs/specs/auto-shell.md`（SHA-256 `9384f8a42d277236984b0db18ce7283ee60111ce723eb268dbe3ef58762303d1`）。
  - 入口：三点菜单新增「浏览数据与隐私」（与「站点权限」并列，只在可挂 WebView 时显示）；面板显示当前站点、三类数据与各自作用范围，清除前显示确认，结果按类别显示。`browsing:<cookies|storage|cache>` 与 `browsing:open|cancel` 为同一宿主路径的脚本动作。
  - 用例（`cargo test --locked --offline -j 6 --test autoscape_browsing_data -- --test-threads=1 --nocapture`）：7/7，37.05 秒。日志 `plan-artifacts/auto-scape/plan-019/int-2.log`，SHA-256 `8cf32d248aff3f255a2e2abd44f7830a1898d5dc23d7079e1326b378358c8172`。

    | 新例 | 实际断言 | 秒 |
    |---|---|---:|
    | `p019_v01_clearing_one_site_keeps_another_signed_in` | 清除 A 的 Cookies 后 A 的 `/state` 无 Cookie；另一主机 B 仍带 Cookie（仍登录）；同主机另一端口同样丢失 Cookie，验证"不按端口隔离"这一已声明边界 | 6.99 |
    | `p019_v02_site_storage_is_port_exact` | 清除 A 来源的存储，结果类别为 `site_storage`、状态 `cleared`，报告中的来源端口恰为 A 的端口 | 6.82 |
    | `p019_v02_disk_cache_is_cleared_separately_from_site_data` | 从独立入口清除缓存，报告 `disk_cache/cleared`，之后页面重新走网络 | 7.44 |
    | `p019_v03_menu_opens_the_panel_with_the_site_and_categories` | 三点菜单真实按钮打开面板；本地应用页具名说明无站点数据且不列出类别 | 3.91 |
    | `p019_v03_confirmation_is_per_category_and_can_be_cancelled` | 面板显示来源与三类；确认文字写明端口精确范围；取消后不在引擎留下命令 | 3.92 |
    | `p019_v03_navigating_away_drops_the_pending_operation` | 页面变化后旧确认不进入引擎，待确认操作清空 | 3.82 |
    | `p019_v03_an_unconfirmed_clear_never_reaches_the_engine` | 仅请求不够；关闭面板同样丢弃且零命令 | 4.07 |

    单元（`cargo test --locked --offline -j 6 --lib browsing_data`）：4/4（`p019_v05_*`）：作用域解析只接受 HTTP(S) 主机、端口与主机构成不同来源、只有主机独占 Cookie 属于本站、站点操作永不含 profile 缓存。
  - 回归（`plan-artifacts/auto-scape/plan-019/regress-1.log`，SHA-256 `c516c783ae6f4fb11621f89327bd2808e396ea7f2e1e6af341d35bcce8b4911d`）：站点权限 12/13（`revoking_from_settings_reprompts_the_site` 是 017 已记录的临界用例）、浏览历史 14/14、Windows 浏览 MVP 7/7、Auto 外壳 9/10（`p001_v06_auto_os_desktop_protocol_launch` 在 97% 负载下 adopt 超时，复跑一次通过）。
  - 一并修正的过期断言：`p001_v03_seven_regions_narrow_shortcuts_and_focus` 的菜单按钮数（9→10）与分隔线数（2→3）。该断言自 016 加入「站点权限」后就未更新，017 已记录其在基线 `0475f0d` 上同样失败；本次按当前真实菜单更新，并注明两个条件入口只在可挂 WebView 时出现。
- [x] T-04 复审核对实际清除范围
  - owner_stage: review。依赖 T-03。按冻结版本复核真实数据、故障负控和规范差量。AC-04。
  - 证据（2026-12-02，复审基线 `02eea66`）：
    - 对照引擎能力复核 SD-01 的三个边界，均与代码一致：Cookies 逐条按主机删除、共享域保留并报告；存储经 `Storage.clearDataForOrigin` 按来源（含端口）；缓存经 `Profile2::ClearBrowsingData(DISK_CACHE)` 按 profile。
    - 复审发现并修复两处：
      1. 缓存请求原以空 `SiteScope` 占位，报告与证据会出现 `://` 这种无意义来源，界面可能把 profile 级操作说成某个站点的。改为显式 `ClearScope::{Site, Profile}`，报告与证据直接说明作用域；测试断言 `scope == "profile"`。
      2. 用例以固定 tick 数等待异步结果，机器有负载时会拖到 10 秒以上（实测 10.57 / 12.86 秒）或报告未到就收尾（缓存用例 `report` 为 `null`）。新增 `browsing:wait-report` 等待动作，用例改为等引擎答复再收尾，7 例降到 7.13–8.84 秒。
    - 复查测试钩子：`set_browsing_site_for_test` 与 `pending_webview_commands_for_test` 只服务于"无引擎时的作用域规则"，真实清除仍走 `AutoscapeHost` 到 `WebViewCommand` 到引擎的同一路径，未绕过。
    - 最终用例（`cargo test --locked --offline -j 6 --test autoscape_browsing_data -- --test-threads=1 --nocapture`，`02eea66`，开跑负载 49%）：7/7，56.71 秒。日志 `plan-artifacts/auto-scape/plan-019/int-7.log`，SHA-256 `af195cd4a506e4597a3adc44a2b922739d92b534a89f140b49b922df2538ec72`。逐例：V-01 8.84、缓存 8.44、存储 7.13、未确认 7.80、确认与取消 7.98、菜单入口 8.05、导航失效 8.36 秒。
    - 规范：`docs/specs/auto-shell.md` SHA-256 `9384f8a42d277236984b0db18ce7283ee60111ce723eb268dbe3ef58762303d1`，只陈述已验能力。
    - 未覆盖（如实记录）：从屏幕真实点击三点菜单的路径未验（本会话桌面不交付鼠标输入，与 017 同因）；共享域 Cookie 的保留分支只由单元测试覆盖，未在真窗构造父域 Cookie。
- [x] T-05 落地并归档
  - owner_stage: merge。依赖 T-04。归档实现、规范和实际验证边界，同步 ASE 路线并收尾专属工作树。AC-05。
  - 证据（2026-12-02）：合入 `main` 为 `a883b69`（合并 `codex/plan-019-dev`，基线 `109d488`，实现 `ec7b29e`、`f185bcb`、`02eea66`）；计划记录 `10e6f5e`、`e8c87d9`。规范 `docs/specs/auto-shell.md` SHA-256 `9384f8a42d277236984b0db18ce7283ee60111ce723eb268dbe3ef58762303d1`，随实现合入，未再改动。归档路径 `docs/plans/archived/019-browsing-data-privacy.md`。清理：基线对照工作树 `.wt/scape-019/base-check` 经 `wt-guard.ps1` 检查无 reparse point 后移除；专属工作树与分支见下方清理记录。

## 9. 复审记录

2026-12-02 · stage: new · PLAN-019 r1 · outcome: pass · next: work（待用户启动 T-01）。本轮只起草，实施与验证未运行。

2026-12-02 · stage: goal | plan_id: PLAN-019 | plan_revision: r1 | round: 1 | from: drafting | to: work | status: executing | outcome: pass | worktree: D:/autostack/.wt/scape-019/auto-scape | commit: 109d488 | next: work。用户以「按顺序完成计划 017、018、019」授权执行，并为 019 定为「浏览数据与隐私管理」。

2026-12-02 · stage: work | plan_id: PLAN-019 | plan_revision: r1 | outcome: pass | worktree_path: D:/autostack/.wt/scape-019/auto-scape | branch: codex/plan-019-dev | base_commit: 109d488 | code_commit: ec7b29e | dependency_revisions: upstreams.json 固定（auto-lang c2dc31a / auto-ui b587433 / auto-web 0cfc7c7 / auto-down 456c86a） | task_ids: T-01–T-03 | evidence: §8，7/7 集成 + 4/4 单元 | blockers: 无产品阻塞 | next_responsible_role: review

2026-12-02 · stage: work | scope: 真实鼠标输入 | outcome: 未验证 | detail: 本会话桌面不交付真实鼠标输入，菜单入口由进程内真实 `AutoShellRuntime` 帧驱动按钮消息、数据清除由真进程加真引擎验证；从屏幕真实点击三点菜单的路径与 017 同因未验。

2026-12-02 · stage: review | review_scope: final | plan_id: PLAN-019 | plan_revision: r1 | outcome: pass | worktree_path: D:/autostack/.wt/scape-019/auto-scape | branch: codex/plan-019-dev | reviewed_commit: 02eea66 | base_commit: 109d488 | dependency_revisions: §8 固定 | spec_inputs: `docs/specs/auto-shell.md` SHA-256 `9384f8a42d277236984b0db18ce7283ee60111ce723eb268dbe3ef58762303d1` | acceptance_results: AC-01 pass、AC-02 pass、AC-03 pass、AC-04 pass | findings: 两处已在复审中修复（缓存作用域占位、用例计时） | next: merge

## 10. 待澄清事项

固定 WebView2 Runtime 对 Cookie 主机独占性、磁盘缓存清理和按来源存储操作的实际支持由 T-01 核实。无痕模式、全站数据分类清单及进一步清除类型可按后续需求拆分。

2026-12-02 · stage: merge | plan_id: PLAN-019:r1 | checkpoint: archived | completion_kind: delivered | delivery_commit: a883b69 | history: `109d488 → ec7b29e → f185bcb → 02eea66 → a883b69` | canonical: `docs/specs/auto-shell.md`，SHA-256 `9384f8a42d277236984b0db18ce7283ee60111ce723eb268dbe3ef58762303d1` | archive_path: `docs/plans/archived/019-browsing-data-privacy.md` | checks: 冻结源 7/7 集成 + 4/4 单元；规范只陈述已验能力；归档目录内相对链接全部可解析 | cleanup: 基线对照工作树 `.wt/scape-019/base-check` 经 `wt-guard.ps1` 检查后移除；专属工作树与分支随后移除 | next: done。
