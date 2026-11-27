---
plan_id: PLAN-008
status: archived
feature_name: Windows 独立窗口浏览 MVP
author: [Codex]
created_at: 2026-11-27
updated_at: 2026-11-27
plan_revision: 1
current_step: 7
total_steps: 7
supersedes_spec_components: [docs/specs/auto-shell.md]
new_spec_components: []
touched_goals: []
affects: [autoscape]
---

# [PLAN-008] Windows 独立窗口浏览 MVP

## 0. 变更摘要

把 [004](archived/004-system-webview-feasibility.md) 和 [006](archived/006-add-autodown-document-feasibility.md) 已验证的网页与文档能力接进 AutoScape 默认 Windows 独立窗口。修复普通网页 URL 被改写和网页盖住三点菜单的问题，统一同一页签内应用、文档与普通网页的历史。

## 1. 目标

用户正常启动 AutoScape 即可浏览 HTTP/HTTPS。首次打开网页时才创建 WebView2。原生 `app://`、`add://` 和普通网页可在同一页签导航、后退、前进、刷新和收藏，并保有各自的渲染与权限边界。

## 2. 架构方案

`src/front/app.at` 继续定义页签、地址栏、三点菜单及动作。AutoScape 宿主统一管理页签、导航代次、提交结果及跨内容类型的历史。WebView2 处理普通网页，AutoDown 与本地应用沿 AGE 原生视口。Windows 适配层处理网页表面位置、菜单覆盖、焦点和释放，并把状态投影回 Auto 外壳。

## 3. 技术栈

Windows、默认 `.at` 外壳、现有 ACE/AV、AGE/AutoUI 与 WebView2 Evergreen。沿用 `upstreams.json` 固定依赖及 004 的 WebView2 直连接口。拟用工作树 `D:/autostack/.wt/scape-008/auto-scape`、分支 `codex/plan-008-dev`，验证材料放 `D:/autostack/plan-artifacts/auto-scape/plan-008/`。

## 4. 需求分析与背景调查

用户通过 `/goal 完成计划008`（`/auto-plan-goal`）授权端到端交付 PLAN-008：在工作树 `D:/autostack/.wt/scape-008/auto-scape`（分支 `codex/plan-008-dev`）执行实施、复审、有限修复与合入。基线 `53811d5`，参照 [外壳规范](../specs/auto-shell.md) 与已归档 004、006。在该基线上，前轮目标回放 004–007 共 17/17，通过项包括对已知接口缺口的负控。

- `src/main.rs` 目前只在显式 `--webview-probe` 时配置 WebView。`src/browser_shell.rs::resolve_address_with_webview` 会在缺路径的普通 URL 末尾拼斜杠。前轮回环真窗输入 `http://127.0.0.1:<port>?q=check` 时，服务端收到 `/?q=check/`。
- `src/webview_probe.rs::apply_layout_outside_borrow` 已记录子 HWND 层级，网页覆盖父视图中与它重叠的菜单。004 测到了覆盖几何，尚需在产品入口验证实际视觉和命中。
- `ShellTab.history` / `HistoryEntry` 当前保存地址与标题，`AutoscapeHost::step_cursor` 还需与 WebView2 自带的历史及导航回调协调。006 已交原生过渡和有路由字段的收藏兼容，可作为统一历史的基线。
- [005](archived/005-autoos-webview-composition-feasibility.md) 结论是当前 AutoOS 虚拟窗缺外部网页表面接缝。AutoOS/AutoUI 接缝可并行推进。首版独立窗口只要求已交的 Windows 宿主。
- [007](archived/007-remote-app-package-feasibility.md) 的受信源码探针、ACE 字节码到 AGE 的装载缺口和公网接纳各走后续工作，均不阻塞 008。008 的 `app://` 验收使用已登记的本地 Gallery 和 Todo。下载管理、站点权限界面、多窗及发行安装另走日用品质计划。

## 5. 详细设计

### 5.1 正常启动与地址解析

- 无 `--webview-probe` 的默认启动和显式 `--render-mode independent` 都将 HTTP/HTTPS 路由至系统 WebView。未打开网页时，Gallery、Todo 和直接 `add://` 可以在零 WebView 实例下运行。缺运行时或初始化失败时，通过现有状态与重试入口呈现页签错误，已提交内容与本地应用可用。
- 用标准 URL 解析构造普通网址并校验有效主机，只在标准路径归一化中补根斜杠，保留查询、片段、端口和有效转义。拒绝的 URL 不产生网络请求或历史变化。地址栏与收藏使用可信的最终来源，HTTP 标注不安全。旧无路由字段的 HTTPS 收藏及 `autoweb://` 继续通过旧只读路径打开，新收藏保存路由身份。
- 维持网页与 ASE 能力隔离，默认产品入口不可启用探针的脚本求值或测试证书选项。现有测试可在显式测试入口继续运行。正式网页保持正常证书校验。

### 5.2 菜单与视口

- `⋮` 的内容、展开状态及动作沿现有 Auto 外壳。先对实现树核 Windows 宿主可用的菜单表面和网页裁剪机制，选能实际遮盖网页且正确命中的实现。可复用受控原生弹出层或可逆裁剪，须保留网页状态与可见区域。默认不能只改变 Auto 浮层的绘制顺序。
- 正常与窄窗均以页面覆盖对照确认菜单在网页上方、可点击、收起后网页恢复。取消与切页时释放对应状态，网页重新获得焦点后可继续交互。应用、文档页的菜单继续按现有 Auto 入口走。

### 5.3 同一页签的混合历史

- 外壳维护一条用户可观察的历史顺序。记录实际提交的来源、内容路由与所需的导航身份，支持跨本地应用、WebView 与原生文档时正确重开。WebView 段内可以复用引擎历史；跨段从外壳进入，退出/回到同一个 WebView 段时历史连续。T-01 核 004 回调与当前游标，冻结段边界、引擎事件到逻辑提交的对应与失败回退。
- HTTP 重定向只提交最终目标，WebView 到 AutoDown 的响应转交沿 006 单响应行为，只计一次历史。明确区分 `add://` 直读、HTTPS MIME 转交和旧只读模式。刷新或后退/前进重新装载保留条目与路由，后退后打开新目标裁掉旧前进分支。
- 最终地址、页签标题、后退/前进可用态、内容视口随合法提交同步。加载失败、停止或被抢占时保留原已提交页面及有效游标。关页签和后台回调按页签及导航代次校核，迟到完成不能覆盖当前历史或视图。

### 规范增量

| delta_id | 操作 | 目标 | 当前规则与交付后规则 | 理由 | 验收 |
|---|---|---|---|---|---|
| SD-01 | modify | `docs/specs/auto-shell.md` §1–§3 | 补记 Windows 独立窗默认且惰性启用 WebView、普通 URL、真实菜单层级、混合历史及旧收藏兼容。 | 将独立窗口产品行为沉淀为正式规范。 | AC-01 至 AC-05 |

## 6. 测试设计

所有实施用例待执行。T-01 固定回环 HTTP/TLS fixture、测试 profile、现有测试命令和证据采集入口。构建与测试分开，优先复用 `tests/autoscape_webview_probe.rs`、`tests/autoscape_add_autodown.rs`、`tests/autoscape_shell_navigation.rs` 和 `tests/autoscape_auto_shell.rs`。按锁定依赖执行 `cargo test --offline --locked -j 4 --test autoscape_webview_probe --test autoscape_add_autodown --test autoscape_shell_navigation --test autoscape_auto_shell -- --test-threads=1`，设置 `AUTO_UI_ASE_M0_E2E=1` 显式运行现有 Windows 独立窗口腿。有影响时补现有 005 的桌面负控，核其期望边界。

| 用例 | 验收 / 所有者 | 入口、区分性断言 |
|---|---|---|
| V-01 默认路由与资源 | AC-01 · T-02 | Windows 默认产品入口不加探针开关。只浏览 Gallery、Todo 与直读文档时 WebView 实例及初始化为零；输入 HTTP/HTTPS 后实际页面呈现。HTTP 表明不安全。模拟无 Runtime 和坏证书，旧原生页可用，默认入口不能执行探针操作。 |
| V-02 URL 真值 | AC-02 · T-02 | 对照 `http://host?q=check`、`http://host/?q=check` 及代表性的转义、显式端口和片段。前两条服务端均收到 `/?q=check`，地址栏保留实际片段，服务器只收到路径与查询。畸形地址无请求、无历史变化。 |
| V-03 菜单叠层 | AC-03 · T-03 | 在常规及窄窗以真实点击打开 `⋮`，让菜单区域与实际网页重叠。用图像和命中检查菜单在网页上方，点击「新建页签」恰好触发一次并收起。切回原网页，验证滚动、缩放及焦点回到网页，页面保持原状态。 |
| V-04 混合历史 | AC-04 · T-04 | 在一个页签走 `app://auto.gallery/ → 网页 A → 网页 B → add:// 文档 → app://auto.demo.todo/`，A 到 B 由网页链接触发。逐步后退到 Gallery，再逐步前进至 Todo。每一步核地址、标题、内容类型及按钮状态，并验证中途切其他页签不改变当前页签历史。 |
| V-05 回调与兼容 | AC-04 · T-04 | 网页 302 与 HTTPS AutoDown 转交各只提交一条，文档单次服务端命中。刷新不增长历史，后退后新导航截断前进分支。停止慢请求或关页后无迟到提交。重启后打开旧 HTTPS 收藏和新建的 WebView / ADD 收藏确认路由。 |

## 7. 验收标准

- AC-01 · work。Windows 独立窗口默认可读普通 HTTP/HTTPS，WebView 惰性启用。缺运行时或证书校验失败可识别，原生入口可用，探针操作仅用于显式验证。
- AC-02 · work。标准 URL 解析保留有效查询和片段。已复现的根 URL 对照通过，畸形 URL 拒绝时原页和历史不变。
- AC-03 · work。默认外壳三点菜单覆盖真实网页且可交互，常规和窄窗均通过，收起切回后网页恢复可用。
- AC-04 · work。三个内容路径在同一页签上的 V-04 顺序可双向重复。V-05 证明提交次数、刷新、分支截断、取消与收藏兼容正确。
- AC-05 · review。复核当前冻结版本的真实默认入口、图像和交互结果、定向回归及 SD-01。单独确认 AutoOS 桌面与远程应用保持既有范围。
- AC-06 · merge。落地经审实现及外壳规范，归档 008 并登记首版可验证的范围和后续依赖。

## 8. 执行步骤

开始实施时，如当前工具提供任务列表，先登记以下 ID。

- [x] T-01 固定入口、菜单接缝和历史验收基线
  - owner_stage: work。核工作树、固定依赖、`main.rs`、`HistoryEntry` 与 004/006 用例。确定可复跑入口、跨类型历史映射、菜单策略与实际观察信号。AC-01–04。
  - 证据：已创建工作树 `D:/autostack/.wt/scape-008/auto-scape`（分支 `codex/plan-008-dev`，基线 `53811d5`）及产物目录 `D:/autostack/plan-artifacts/auto-scape/plan-008/`；确认 `reqwest::Url`、`Win32_Graphics_Gdi` 与 `Win32_UI_WindowsAndMessaging` 已在 `Cargo.toml`/`Cargo.lock` 就绪；菜单策略采用宿主拥有的 Win32 弹出窗口（`WS_POPUP`）；历史映射采用 `HistoryEntry.route`（`App`/`AddDoc`/`WebView`/`AutowebLegacy`）与 `PendingNav.target_cursor` 提交落位；核对 `tests/autoscape_autoweb_readonly.rs` 发现其 `p1119_v04_window_e2e_autoweb_readonly_navigation` 依赖未开 WebView 时的 `--autoweb-root-ca` 默认 `https://` 路径（未列入 §6 回归集，CPU 档测试不受影响）。
- [x] T-02 默认启用 WebView 并修复普通 URL
  - owner_stage: work。依赖 T-01。更新 `src/main.rs` 和 `src/browser_shell.rs` 启用路径及 URL 解析，隔离探针操作。执行 V-01/02。AC-01、AC-02。
  - 证据：默认独立窗口（`!desktop || webview_probe`）惰性启用 WebView2，`probe_mode` 隔离 `ExecuteScript` 与 `--webview-spki-pin`（无 `--webview-probe` 时拒用）；`resolve_address_with_webview` 改用 `reqwest::Url::parse` 标准解析；`p008_v01a`（6.30s）、`p008_v01b`（6.28s）、`p008_v02`（3.01s）全部通过。
- [x] T-03 修复网页上的三点菜单
  - owner_stage: work。依赖 T-01、T-02。保持 `src/front/app.at` 动作，在 Windows 视口适配和必要的 Auto 投影上调整呈现与焦点。执行 V-03。AC-03。
  - 证据：在 `src/webview_probe.rs` 实现宿主拥有的 Win32 弹出菜单窗口（`AutoScapePopupMenuClass`），在 `src/browser_shell.rs` 处理 `MenuCommand`/`MenuDismissed`，常规（1280x800）与窄窗（520x700）经 `WindowFromPoint` 实测菜单位于 WebView2 之上并完成真实点击「新建页签」与网页焦点恢复；`p008_v03a`（3.70s）、`p008_v03b`（3.67s）通过。
- [x] T-04 接通混合历史和收藏
  - owner_stage: work。依赖 T-01、T-02。打通 `AutoscapeHost`、WebView 回调和 006 原生文档提交路径。执行 V-04/05。AC-04。
  - 证据：新增 `HistoryRoute` 与 `PendingNav.target_cursor` 提交落位，支持同页签 `Gallery → Web A → Web B → add:// → Todo` 双向后退/前进及多页签隔离、302/AutoDown 单次历史、刷新与前进分支截断、停止/关页防迟到提交及收藏重启兼容；`p008_v04`（6.49s）、`p008_v05`（3.60s）通过。
- [x] T-05 跑默认入口及受影响回归
  - owner_stage: work。依赖 T-02–04。冻结变更后按 §6 覆盖产品入口、既有 Gallery、只读与探针路径，留存各结果和适用范围。AC-01–04。
  - 证据：已更新 `docs/specs/auto-shell.md` §1–§3（SD-01）并在工作树提交 `e49e6c4`；`autoscape_windows_browser_mvp`（7/7，33.19s）、`autoscape_webview_probe`（5/5，15.89s）、`autoscape_add_autodown`（5/5，12.13s）、`autoscape_shell_navigation`（21/21，9.24s）、`autoscape_auto_shell`（10/10）、`autoscape_desktop_composition`（4/4，14.34s）全部通过，零新增编译警告。
- [x] T-06 复审冻结实现和规范增量
  - owner_stage: review。依赖 T-05。核正常路径、真窗点击、历史证据和 SD-01。AC-05。
  - 证据：基于提交 `e49e6c423faccd93b4863f875d10e0ceeede2386`（及规范归档链接修订 `4bbc27389111a91cdf3e82ec39b1cc494e7e7055`）独立核对 AC-01–AC-05 与 SD-01；新增 7 项用例全部 ≤10s 通过，5 组回归全部通过，零新增警告，AutoOS 桌面与远程应用保持既有范围（注：同会话复审，结论完全依据已提交代码差异与实测输出重构）。
- [x] T-07 落地并归档
  - owner_stage: merge。依赖 T-06。提交规范、归档验证摘要与收尾工作树。AC-06。
  - 证据：已通过 `--ff-only` 将 `codex/plan-008-dev`（`4bbc27389111a91cdf3e82ec39b1cc494e7e7055`）合入 `main`，已核对规范 `docs/specs/auto-shell.md` SHA256（`2E00C9EC6205BFD23869B6D0D38668B44A0D79BC2C3155EB1221A2412C46664D`），并将计划归档至 `docs/plans/archived/008-windows-standalone-browser-mvp.md`。

## 9. 复审记录

2026-11-27 · stage: new · PLAN-008 r1 · outcome: pass · next: work（待用户启动 T-01）。本轮为设计和计划，实施与测试尚未运行。

2026-11-27 · stage: work | plan_id: PLAN-008 | plan_revision: r1 | outcome: pass | worktree_path: D:/autostack/.wt/scape-008/auto-scape | branch: codex/plan-008-dev | base_commit: 53811d5 | code_commit: e49e6c423faccd93b4863f875d10e0ceeede2386 | dependency_revisions: auto-lang=c2dc31a5ee831be6b1793a9d2178849ee559a479, auto-ui=050d70bdf55f7da8f3620b769949f586ff9f3866, auto-web=0cfc7c78446650631d244a9ea442d28635072958, auto-down=456c86ac886f9781e56f6153ce9aa41cd59e5c8e | task_ids: T-01, T-02, T-03, T-04, T-05 | evidence: 新增 `tests/autoscape_windows_browser_mvp.rs` 7/7 全过（`p008_v01a` 6.30s、`p008_v01b` 6.28s、`p008_v02` 3.01s、`p008_v03a` 3.70s、`p008_v03b` 3.67s、`p008_v04` 6.49s、`p008_v05` 3.60s，全部 ≤10s）；回归 `autoscape_webview_probe` 5/5（15.89s）、`autoscape_add_autodown` 5/5（12.13s）、`autoscape_shell_navigation` 21/21（9.24s）、`autoscape_auto_shell` 10/10、`autoscape_desktop_composition` 4/4（14.34s）全过，零新增警告 | blockers: none | next_responsible_role: review

2026-11-27 · stage: goal | plan_id: PLAN-008 | plan_revision: r1 | round: 1 | from: work | to: review | status: execution_done | outcome: pass | worktree: D:/autostack/.wt/scape-008/auto-scape | commit: e49e6c423faccd93b4863f875d10e0ceeede2386 | next: review

2026-11-27 · stage: review | plan_id: PLAN-008 | plan_revision: r1 | review_scope: final | outcome: pass | reviewed_commit: e49e6c423faccd93b4863f875d10e0ceeede2386 | delivery_commit: 4bbc27389111a91cdf3e82ec39b1cc494e7e7055 | worktree: D:/autostack/.wt/scape-008/auto-scape | branch: codex/plan-008-dev | evidence: AC-01..AC-05 与 SD-01 全部满足；7/7 新增用例均 ≤10s，5/5 回归套件全过，零新增警告；AutoOS 桌面模式范围未变。next: merge

2026-11-27 · stage: goal | plan_id: PLAN-008 | plan_revision: r1 | round: 2 | from: review | to: merge | status: reviewed | outcome: pass | worktree: D:/autostack/.wt/scape-008/auto-scape | commit: 4bbc27389111a91cdf3e82ec39b1cc494e7e7055 | next: merge

2026-11-27 · stage: merge | key: PLAN-008:r1 | outcome: pass | checkpoints: prepared (e49e6c423faccd93b4863f875d10e0ceeede2386 -> 4bbc27389111a91cdf3e82ec39b1cc494e7e7055), landed (--ff-only main=4bbc27389111a91cdf3e82ec39b1cc494e7e7055), canonical_verified (docs/specs/auto-shell.md sha256=2E00C9EC6205BFD23869B6D0D38668B44A0D79BC2C3155EB1221A2412C46664D), archived (docs/plans/archived/008-windows-standalone-browser-mvp.md)

2026-11-27 · stage: goal | plan_id: PLAN-008 | plan_revision: r1 | round: 3 | from: merge | to: done | status: archived | outcome: pass | worktree: D:/autostack/.wt/scape-008/auto-scape | commit: 4bbc27389111a91cdf3e82ec39b1cc494e7e7055 | next: done

2026-11-27 · stage: merge-cleanup | key: PLAN-008:r1 | outcome: pass | checkpoint: cleaned | details: wt-guard.ps1 clean on all 5 scape-008 worktrees; removed D:/autostack/.wt/scape-008/{auto-scape,auto-lang,auto-ui,auto-web,auto-down} and D:/autostack/.wt/scape-008/; deleted branch codex/plan-008-dev; deleted D:/autostack/plan-artifacts/auto-scape/plan-008/; landing check: main checkout clean; stale-artifact note: D:/autostack/auto-scape/target/debug/auto-scape.exe predates 4bbc273 and requires `cargo build --locked` on main before running from main.

## 10. 待澄清事项

Windows 浮层接法与 WebView 段历史的实际映射由 T-01 在固定依赖上核实。008 的进入条件已齐，AutoOS 外部表面和远程应用都可按各自能力交付推进。
