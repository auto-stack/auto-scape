---
plan_id: PLAN-006
status: archived
feature_name: ADD 直读 AutoDown 网页可行性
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

# [PLAN-006] ADD 直读 AutoDown 网页可行性

## 0. 变更摘要

本计划是 [ASE 首批网络访问可行性验证](../../design/strategy/ase-m0-delivery-roadmap.md#43-网络访问首批可行性验证) 的切片。先用可复验的最短链路形成实测结论。

## 1. 目标

验证 `add://` 通过 HTTPS 一次直接读取 AutoDown 正文并原生渲染。验证普通 HTTPS 的内容选择与历史兼容，让普通 HTML 交系统 WebView。

## 2. 架构方案

扩展文档导航的地址分类，复用现有 TLS、校验、取消和 AutoDown 原生渲染接缝。`add://` 发 `Accept: text/vnd.autodown`，HTTPS 顶层确定收到该媒体类型时进入文档渲染器。普通 HTML 保留在系统 WebView；文档转交以实际响应所有权为准，避免为每个网页另做请求，也避免把 HTML 交原生读取器。

## 3. 技术栈

Windows、AutoScape 现有 Auto 外壳、ACE/AGE 与原生宿主。未来探针位于 AutoScape 的专属工作树，依赖用固定版本或记录改用的正式接口版本。拟用 `D:/autostack/.wt/scape-006/auto-scape` 和 `codex/plan-006-dev`。未来验证材料使用 `D:/autostack/plan-artifacts/auto-scape/plan-006/`。

## 4. 需求分析与背景调查

用户已确定 [地址与内容分工](../../design/31-autoscape-autoweb.md#41-scheme-分工)，本轮授权为更新设计、路线和编制计划，执行待另行启动。本计划范围是可行性验证，产品接口交付以同批和后续决定为准。2026-11-27 `/goal 完成计划006` 授予端到端交付授权（工作树实施、复审、边界修复、规范确认、合并与归档）。

[PLAN-1119](../../../../auto-lang/docs/specs/ase/autoweb-https-readonly.md) 当前先取部署描述，再验证 `text/vnd.autodown` 文档。`src/browser_shell.rs` 的 `ShellAppKind::WebDoc`、`src/auto_shell.rs::render_outlet_content` 及 `tests/autoscape_auto_shell.rs::p001_v05_auto_shell_autoweb_https_and_cancel` 是复用入口。`Bookmark` 定义与恢复逻辑需核旧数据实样，不能假定旧 HTTPS 收藏均有打开方式字段。直接文档、TLS 和只读视口验证可独立推进，普通 HTTPS 响应转交用 004 的 WebView 探针；不需要 005。

## 5. 详细设计

- `add://` 由解析后的 URL 构造等价 HTTPS 请求，保留主机、端口、路径及查询，片段在客户端处理。使用既有 AutoDown 媒体类型。首验沿用受控同源重定向、证书校验、正文上限、只读准入与按页签/代次提交。正文不启动 ACE 应用会话，保留旧文档路径作为回归样本。
- 在同一路径可协商 HTML/AutoDown 的测试站观察实际请求和 `Vary: Accept`。普通 HTTP/HTTPS 的 HTML 由 WebView 导航。结合 004 探测已确认的顶层 HTTPS AutoDown 响应能否移交原生渲染，记录重定向、请求次数、响应状态和 Cookie/凭据归属。专用 `add://` 不能命中 HTML 后回落为普通网页。
- 为历史 `autoweb://` 保留 1119 原型路径。旧 HTTPS 收藏如果缺少类型字段，T-01 提取样本并拟定可保留原意的方案。用旧配置和一条新普通 HTTPS 收藏验证往返保存，禁止按 URL 扩展名猜类型，也避免将旧收藏静默变为普通网站。

### 规范增量

| delta_id | 操作 | 目标 | 当前规则与交付后规则 | 理由 | 验收 |
|---|---|---|---|---|---|
| — | 无产品规范增量 | `docs/specs/auto-shell.md` | 现行规范继续记录已交外壳。验证结果和限制折入计划，产品化后由相应计划更新规范。 | 该计划采证并判定是否可行。 | AC-03、AC-04 |

## 6. 测试设计

所有用例均为拟验证。T-01 依据现有入口确定可复跑命令、测试环境和受控样本。T-02 走对应真实入口，并把命令、版本、正负控结果和未验范围写入计划。若影响外壳现有导航，复用 `cargo test --offline --locked -j 4 --test autoscape_auto_shell -- --test-threads=1` 中受影响用例及必要的真实窗口腿。

| 用例 | 验收 / 所有者 | 入口、输入与可观测结果 |
|---|---|---|
| V-01 | AC-01 · T-02 | 独立 `.at` 外壳输入受控 `add://host/guide`。TLS 服务记录只有 AutoDown 正文请求，最终内容页显示约定文本并有真实视口证据，guest 会话数不增加。 |
| V-02 | AC-01 · T-02 | 改为 HTML、过限响应或坏证书，观察具名失败和旧页保留；慢响应后关页或同页导航，迟到文档无提交。 |
| V-03 | AC-02 · T-02 | 复验旧 `autoweb://` 与旧 HTTPS 收藏读回；用 004 验普通 HTML 正常进 WebView，另用已知 MIME 的 HTTPS 文档试转交，记录是否只消费同一顶层响应，以及无法复用时的限制和后续边界。 |

## 7. 验收标准

- AC-01 · work。真实 `add://` 从 HTTPS 直接读取并原生渲染已知 AutoDown 正文，HTML/证书/限额与取消负控都能区别。
- AC-02 · work。输出普通 HTTPS 内容转交和旧收藏的可行合同，并用正常 HTML 与 AutoDown 样本验证区别。普通 HTTPS 自动进入原生视图只有实测转交成功才计为通过。
- AC-03 · review。按冻结版本复核真实入口、用例和结论。通过、缺口及未执行项逐项记账。
- AC-04 · merge。归档适用范围、证据摘要和后继交接。交付直接文档可行性与内容转交决策，分别记录独立验证和与 004 的联验。产品化后再更新外壳规范的地址分流规则。

## 8. 执行步骤

开始实施时，如当前工具提供任务列表，先登记以下 ID。

- [x] T-01 冻结 ADD 地址和旧记录样本
  - owner_stage: work。核 1119 的协议、渲染与收藏耐受边界，明确测试入口及可复用的 HTTP/AutoDown 组件。AC-01、AC-02。
  - 证据：主仓基线 `78ba5e4`，固定依赖 `auto-lang c2dc31a5` / `auto-ui 050d70bd` / `auto-web 0cfc7c78` / `auto-down 456c86ac`；工作树 `D:/autostack/.wt/scape-006/auto-scape`（分支 `codex/plan-006-dev`，提交 `0a3f0ea670105264448433c4a78c088d195c68dc`）。确认复用 `ase_m0::autoweb::{parse_web_address, admit_media, admit_readonly_document, sha256_hex, AutowebCache, NavLimits, ACCEPT_DOCUMENT, DOCUMENT_MEDIA}` 与 `auto_shell::render_outlet_content`；新增 `src/add_doc.rs`（`AddAddress` / `AddDocWorker`）使用已锁定的 `reqwest 0.12.28`（blocking）直读单步 `text/vnd.autodown`（无部署描述请求，保留 `#fragment` 在客户端）。核对旧收藏 `Bookmark`：新增可选 `route: Option<BookmarkRoute>`（`#[serde(default, skip_serializing_if = "Option::is_none")]`）与 `#[serde(default = "default_open_as")]`，缺省 `route` 的旧 `https://` 收藏在 `open_favorite` 中保留 `webview_enabled = false` 的 PLAN-1119 只读意图，不按 URL 扩展名猜类型。
- [x] T-02 运行直接文档和内容路由探针
  - owner_stage: work。先跑 V-01/02 和旧数据复验，004 提供响应接口后做 V-03 的普通 HTTPS 联验。AC-01、AC-02。
  - 证据：新增 `tests/autoscape_add_autodown.rs` 5/5 通过且每例均 `<= 10.000s`，原有 4 个受影响套件全绿（`autoscape_shell_navigation` 21/21、`autoscape_autoweb_readonly` 13/13、`autoscape_webview_probe` 5/5、`autoscape_auto_shell` 10/10）。
  - V-01 实测：`p006_v01_add_direct_autodown_window`（2.928s）在真实 `.at` 独立窗口打开 `add://localhost:<port>/guide?v=1#sec1`，TLS 服务端实测仅收到 1 次 `GET /guide?v=1`（`Accept: text/vnd.autodown`，无 `#sec1`、无部署描述请求），`committed_address` 与 `committed_web`（sha256/bytes）匹配，`frames_rendered >= 8`，`session_host.live == []`。
  - V-02 实测：`p006_v02a_add_negative_controls`（2.671s）验证 `text/html`（不回落 WebView）、超限正文、不安全 AutoDown（`<script>`）、跨源重定向、HTTP 降级重定向、rogue CA 与主机名不匹配 SAN 均具名失败且保留已提交基线页；`p006_v02b_add_slow_cancel_close_and_preempt`（1.356s）验证慢响应下 `stop`、同页抢占与关闭页签均正确取消并释放 `in_flight`（归零）且不污染已提交页。
  - V-03 实测：`p006_v03a_legacy_autoweb_and_bookmarks_roundtrip`（1.678s）验证旧 `https://`（含 `.html` 后缀且缺 `route`）与旧 `autoweb://` 收藏在开启 WebView2 探针时仍保留 PLAN-1119 只读路由，且 `AddDoc`/`WebView` 收藏可往返保存；`p006_v03b_https_negotiation_and_webview_autodown_handoff`（3.514s）在真实 WebView2 窗口验证 `/negotiate`（`Vary: Accept`）普通 HTTPS 留 WebView2、`add://` 走原生视图，以及 `https://.../autodown-redir`（302 → `/autodown-doc` `200 text/vnd.autodown` + `Vary: Accept`）经 `WebResourceResponseReceived` + `ICoreWebView2WebResourceResponseView::GetContent` 消费**同一单次顶层响应**（服务端 `/autodown-doc` 命中次数 = 1）后 `Stop()` 并转交原生 AutoDown 视口，记录重定向链、状态 200 及 Cookie/profile 隔离边界（WebView2 profile 与 `add://` 客户端隔离）。
- [x] T-03 复审证据和能力边界
  - owner_stage: review。依赖 T-02。按实际实现与观测逐项核对，区分探针成功、部分通过和具体阻断。AC-03。
  - 证据：按冻结提交 `0a3f0ea670105264448433c4a78c088d195c68dc`（分支 `codex/plan-006-dev`）复核：① AC-01/AC-02 对应实现（`src/add_doc.rs`、`src/browser_shell.rs`、`src/webview_probe.rs`）与 `tests/autoscape_add_autodown.rs` 5/5 通过（`12.16s`，单例 `1.356s`–`3.514s`，均 `<= 10.000s`），原有 4 个受影响套件全绿（`autoscape_shell_navigation` 21/21、`autoscape_autoweb_readonly` 13/13、`autoscape_webview_probe` 5/5、`autoscape_auto_shell` 10/10）；② 规范增量核对：`docs/specs/auto-shell.md`（SHA-256 `969110ea92915191f131c12cf68822dde20380822de3b2ed95124ae5931c431b`）未改动，符合“无产品规范增量”批准结论；③ 边界说明：独立窗口 DOM/Win32 与 TLS 探针由自动化回环测试验证，人工肉眼指针/键盘物理交互属于自动化测试框架之外的残余观察项；WebView2 profile Cookie 与 `add://` 客户端隔离、旧 `https://` 收藏通过 `BookmarkRoute` 保留 PLAN-1119 语义均已实测确认。
- [x] T-04 归档结论与交接
  - owner_stage: merge。依赖 T-03。将证据摘要和后继依赖折入归档计划，收尾处理专属工作树和材料。AC-04。
  - 证据：`0a3f0ea670105264448433c4a78c088d195c68dc` 已通过 `wt-guard.ps1` 检查并 `git merge --ff-only codex/plan-006-dev` 合入本地 `main`；`docs/specs/auto-shell.md`（SHA-256 `969110ea92915191f131c12cf68822dde20380822de3b2ed95124ae5931c431b`）核验无未批准偏差；已归档于 `docs/plans/archived/006-add-autodown-document-feasibility.md`，落地构建、smoke 与工作树清理回执见 §9。

## 9. 复审记录

2026-11-26 · stage: new · PLAN-006 r1 · outcome: pass · next: work（待用户启动）。本轮仅起草，探针和实现均未运行。

2026-11-27 · stage: work · PLAN-006 r1 · outcome: pass · worktree `D:/autostack/.wt/scape-006/auto-scape` · branch `codex/plan-006-dev` · base_commit `78ba5e4` · code_commit `0a3f0ea670105264448433c4a78c088d195c68dc` · dependencies `auto-lang c2dc31a5` / `auto-ui 050d70bd` / `auto-web 0cfc7c78` / `auto-down 456c86ac` · tasks T-01..T-02 · next: review。

- AC-01/AC-02 work 结果：完成 `add://` 单步直读（`src/add_doc.rs`）、旧收藏兼容路由（`BookmarkRoute`）、以及 WebView2 `GetContent` 单响应转交原生 AutoDown 视口（`src/webview_probe.rs` + `src/browser_shell.rs`）的可行性验证；V-01/V-02/V-03（5/5）与现有 4 个受影响测试集全数通过；`auto-scape` 源码与新增测试零警告。
- 测试执行计时表（本会话实测，dev/debug profile，Windows x64）：

| 测试模块 / 实际范围 | 结果（通过/失败/跳过） | 准备/构建 | 执行 | 总墙钟耗时 |
|---|---|---|---|---|
| `cargo test --offline --locked -j 4 --test autoscape_add_autodown -- --test-threads=1 --nocapture` | 5 passed, 0 failed, 0 ignored | 4.63s（增量重编） | 12.16s | ~16.8s |
| `cargo test --offline --locked -j 4 --test autoscape_shell_navigation -- --test-threads=1` | 21 passed, 0 failed, 0 ignored | 复用上步 | 2.30s | ~2.3s |
| `cargo test --offline --locked -j 4 --test autoscape_autoweb_readonly -- --test-threads=1` | 13 passed, 0 failed, 0 ignored | 复用上步 | 27.52s | ~27.5s |
| `cargo test --offline --locked -j 4 --test autoscape_webview_probe -- --test-threads=1` | 5 passed, 0 failed, 0 ignored | 复用上步 | 16.40s | ~16.4s |
| `.\target\debug\auto-scape.exe --prep-only` + `AUTO_UI_ASE_M0_E2E=1 cargo test --offline --locked -j 4 --test autoscape_auto_shell -- --test-threads=1` | 10 passed, 0 failed, 0 ignored | ui980 prep | 42.15s | ~42.5s |

- 新增测试用例计时表（均满足 `<= 10.000s`）：

| 新用例 ID | 验证行为与判定准则 | Profile | 实测耗时 | 结果 / `<=10s` 门禁 |
|---|---|---|---|---|
| `p006_v01_add_direct_autodown_window` | 真实 `.at` 独立窗口打开 `add://`，仅 1 次 `Accept: text/vnd.autodown` 请求，零描述、零 guest 会话 | dev/debug | 2.928s | Pass (`<=10s`) |
| `p006_v02a_add_negative_controls` | HTML 不回落 WebView、超限、不安全 AutoDown、跨源/HTTP 重定向、rogue CA 与主机名不匹配均具名失败并保留基线页 | dev/debug | 2.671s | Pass (`<=10s`) |
| `p006_v02b_add_slow_cancel_close_and_preempt` | 慢响应下 `stop`、同页抢占与关页均中止请求并归零 `in_flight` | dev/debug | 1.356s | Pass (`<=10s`) |
| `p006_v03a_legacy_autoweb_and_bookmarks_roundtrip` | 缺 `route`/`open_as` 旧 `https://` 与 `autoweb://` 收藏保留 PLAN-1119 只读语义，新收藏 `AddDoc`/`WebView` 往返保存 | dev/debug | 1.678s | Pass (`<=10s`) |
| `p006_v03b_https_negotiation_and_webview_autodown_handoff` | `/negotiate`（`Vary: Accept`）分流 + `https://` 302 到 `text/vnd.autodown` 经 WebView2 `GetContent` 消费单次响应转交原生视口 | dev/debug | 3.514s | Pass (`<=10s`) |

2026-11-27 · stage: goal | plan_id: PLAN-006 | plan_revision: r1 | round: 1 | from: work | to: review | status: execution_done | outcome: pass | worktree: D:/autostack/.wt/scape-006/auto-scape | commit: 0a3f0ea670105264448433c4a78c088d195c68dc | next: review

2026-11-27 · stage: review | review_scope: final | reviewer_identity/limitations: 同会话规划/执行复审（非独立会话；按冻结提交 0a3f0ea670105264448433c4a78c088d195c68dc 与实测输出核对；人工物理指针/键盘交互不在自动化测试范围内） | plan_id: PLAN-006 | plan_revision: r1 | outcome: pass | worktree_path: D:/autostack/.wt/scape-006/auto-scape | branch: codex/plan-006-dev | reviewed_commit: 0a3f0ea670105264448433c4a78c088d195c68dc | base_commit: 78ba5e4 | dependency_revisions: auto-lang c2dc31a5, auto-ui 050d70bd, auto-web 0cfc7c78, auto-down 456c86a | spec_inputs: docs/specs/auto-shell.md (SHA-256 969110ea92915191f131c12cf68822dde20380822de3b2ed95124ae5931c431b, 无产品规范增量) | acceptance_results: AC-01 pass, AC-02 pass, AC-03 pass | pending_closeout_gates: T-04 merge/archive/cleanup | findings: none | evidence: autoscape_add_autodown 5/5 (12.16s run; each <=10s) + autoscape_shell_navigation 21/21 (2.30s) + autoscape_autoweb_readonly 13/13 (27.52s) + autoscape_webview_probe 5/5 (16.40s) + autoscape_auto_shell 10/10 (42.15s)，全部自 0a3f0ea6 冻结基线复核 | next: merge

2026-11-27 · stage: goal | plan_id: PLAN-006 | plan_revision: r1 | round: 2 | from: review | to: merge | status: reviewed | outcome: pass | commit: 0a3f0ea670105264448433c4a78c088d195c68dc | next: merge

2026-11-27 · stage: merge | PLAN-006 r1 | outcome: delivered-pending-cleanup | completion_kind: delivered | prepared `reviewed 0a3f0ea670105264448433c4a78c088d195c68dc` / spec `969110ea92915191f131c12cf68822dde20380822de3b2ed95124ae5931c431b` / delivery `0a3f0ea670105264448433c4a78c088d195c68dc` · landed `main` ff-only tip `0a3f0ea670105264448433c4a78c088d195c68dc` · canonical_verified `docs/specs/auto-shell.md` `969110ea92915191f131c12cf68822dde20380822de3b2ed95124ae5931c431b`（无产品规范增量） · archive `docs/plans/archived/006-add-autodown-document-feasibility.md` · next: landing_build_and_cleanup。

- 主检出落地构建与 smoke 计时表（dev/debug，Windows x64）：

| 落地检查项 | 结果（通过/失败/跳过） | 准备/构建 | 执行 | 总墙钟耗时 |
|---|---|---|---|---|
| `scripts/build-auto-os.ps1 -MirrorRoot D:/autostack -Offline` | exit 0（`target/debug/auto-scape.exe` SHA-256 `896c05e6019e0f0e1f3e6d159949b16dd6f7579cdb52b5217931780ab6833ec6`） | 1m 56s（cargo build） | — | 185.601s |
| `.\target\debug\auto-scape.exe --script "2:newtab" --min-frames 8 --exit-on-script` | exit 0（`shell_kind: auto`, `tabs: 2`, `shutdown.done: true`, `errors: 0`） | 复用上步二进制 | 2.658s | 2.658s |
| `cargo test --offline --locked --target-dir D:\autostack\auto-scape\target -j 4 --test autoscape_add_autodown p006_v01_add_direct_autodown_window -- --exact --nocapture` | 1 passed, 0 failed, 4 filtered out | 4.54s（test 编译） | 2.966s | 7.938s |

2026-11-27 · stage: merge | PLAN-006 r1 | checkpoint: cleaned | outcome: pass | delivery_commit `0a3f0ea670105264448433c4a78c088d195c68dc` | archive_commit `8f2e02b3e870e91940cc2502e57e5ef91d73dc2d`（archive SHA-256 `97bb15cd742f0c35bd92b23f3ed1173fdbdc50fa938bf2c5458e22c575a4b315`） | spec_sha256 `969110ea92915191f131c12cf68822dde20380822de3b2ed95124ae5931c431b` | cleanup: `D:/autostack/.wt/scape-006/`（1 个实现工作树 + 4 个固定依赖检出）已过 `wt-guard.ps1` 并移除，`codex/plan-006-dev` 分支已删除，无未解决问题保留 | next: none

2026-11-27 · stage: goal | plan_id: PLAN-006 | plan_revision: r1 | round: 3 | from: merge | to: done | status: archived | outcome: pass | commit: 0a3f0ea670105264448433c4a78c088d195c68dc | archive_commit: 8f2e02b3e870e91940cc2502e57e5ef91d73dc2d | next: done

## 10. 待澄清事项

- T-01 已实查定界：① 普通 WebView2 顶层 HTTPS `text/vnd.autodown` 响应通过 `WebResourceResponseReceived` + `ICoreWebView2WebResourceResponseView::GetContent` 异步读取同一 `IStream` 并 `Stop()` 取消 WebView2 呈现，无需二次请求；WebView2 profile Cookie 与 `add://` 无状态客户端隔离。② 旧 `bookmarks.json` 通过 `BookmarkRoute` 可选字段与 `default_open_as` 向后兼容，缺省 `route` 的旧 `https://` 收藏继续走 PLAN-1119 只读路径，不按扩展名猜类型。③ 首批范围为既有只读 AutoDown 安全子集。
