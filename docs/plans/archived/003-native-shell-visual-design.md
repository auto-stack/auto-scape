---
plan_id: PLAN-003
status: archived
feature_name: AutoScape 原生界面视觉适配
author: [Codex]
created_at: 2026-11-26
updated_at: 2026-11-26
plan_revision: 2
current_step: 5
total_steps: 5
supersedes_spec_components: [docs/specs/auto-shell.md]
new_spec_components: []
touched_goals: []
affects: [autoscape]
---

# [PLAN-003] AutoScape 原生界面视觉适配

## 0. 变更摘要

以 [AutoScape 界面参考图](../design/autoscape/images/autoscape-native-shell-reference.png) 为视觉目标，在 [PLAN-002](002-browser-toolbar-layout.md) 已交付的七区外壳上调整原生控件样式。

## 1. 目标

第一行采用冷蓝灰页签带，当前页签以靛蓝底色和左侧色条标记。第二行使用统一线性图标、浅底地址框和带展开反馈的三点按钮。收藏栏与状态栏用细线分隔，Gallery 使用同一套色彩和卡片样式。浅色、深色和窄窗沿用同一布局。

## 2. 架构方案

默认启动路径使用 `--shell auto`，通过 ACE/AV 执行 `src/front/app.at`。页签、地址栏、工具栏、三点菜单、收藏、Gallery 和状态栏的布局、样式及事件绑定全部由 Auto 声明。所有视觉改动落在 Auto 外壳源码，Windows 标题栏继续由原生窗口提供。

Rust 侧沿用既有的窗口启动、ASE 导航、持久化及 `<outlet>` 注入。当前 `SyncNav` 已送达地址与加载状态，尚未传入后退和前进可用性。为实现历史边界的减弱态，`src/auto_shell.rs` 的本计划变更限于把现有历史游标推导出的 `can_go_back` 和 `can_go_forward` 传给 Auto。由 Auto 决定按钮如何显示及绑定事件。显式 `--shell rust` 入口保留为对照。

## 3. 技术栈

默认 Auto 外壳经 ACE/AV 编译、AGE/AutoUI 原生渲染。消费 `upstreams.json` 固定版本，验证 Windows 独立窗口和 AutoOS Desktop/DisplayList。拟用工作树 `D:/autostack/.wt/scape-003/auto-scape`，分支 `codex/plan-003-dev`。002 已交付，可从 T-01 开始。

## 4. 需求分析与背景调查

用户授权生成一张参考图，并据图调整后续实施计划。本轮交付 PNG 和计划。PLAN-002 已归档，作为实施及验收基线。

- 源码基线 `489f4ba`。`src/front/app.at` 常规宽度重复显示产品名，活动页签使用实底主色，收藏面板使用文字按钮，三点菜单为右侧纵列。
- [现行外壳规范](../specs/auto-shell.md) §2–§4 给出现有窄窗规则、主题入口、快捷键、状态优先级和依赖。本计划将视觉要求写成原生窗口可验收的行为。
- 参考图为内置 ImageGen 生成，1672 × 941，SHA-256 `2f4f06f5a20ae8069af93894901092053efbc8a5d608aa2286e41265cc6ba2f6`。英文标签、时间和收藏值用于构图，实际文本沿用产品语言，显示当前数据。

<details>
<summary>内置 ImageGen 生成提示词</summary>

Use case: ui-mockup. Create one high fidelity landscape desktop UI design reference for AutoScape, an original native Auto language browser. Straight-on, pixel-sharp app screenshot, no perspective, no photos, no external text, mostly edge-to-edge window with the full status bar visible. Design for implementation in native declarative widgets. Use the conventional two-row browser arrangement described below, with a distinct AutoScape visual identity: cool blue-gray surfaces, muted indigo palette, compact softly rectangular controls, one restrained indigo selection treatment, precise 1-pixel neutral dividers and crisp sans-serif UI type. Aim for a balanced desktop screenshot, subdued and practical at normal density, no overdesigned hero graphics.
Top to bottom: slim standard Windows title bar with label "AutoScape" and native minimize/maximize/close at right. Immediately below, first content row is a continuous pale indigo-blue-gray tab strip. At left three tabs labeled "Gallery", "Counter", "Todo", all with their own small x close affordance, then one plus button. Active Gallery is a rounded pale indigo tile with a narrow stronger indigo accent on its left and legible deep indigo text; inactive tabs are calm readable slate, no giant filled button blocks. Second content row is a white toolbar. At left exactly three simple line icons back arrow, disabled forward arrow and clockwise reload. In the middle a long stretchable, single-line softly rectangular address field with a subtle cool fill, showing exactly "app://auto.gallery/". At right, outline star, bookmark toolbar icon and a vertical three-dot button on the far right, showing its selected tint. Third content row is a simple thin bookmarks strip with "Gallery", "Counter", "Clock", no dummy labels. The area below is a realistic, restrained native "UI Gallery" page with only three small tiles labeled "Counter", "Clock", "Todo", for situational context. At bottom a slim status bar with "Local" at left and "app://auto.gallery/" in unobtrusive type.
Show the three-dot menu already open. One compact floating white vertical menu aligned to the right edge of the three-dot button and below navigation, overlaying the bookmarks strip/content. Four clear rows with subtle line glyphs left and text "New tab", "Reload", "Bookmarks", "History". Separate a logical group with one thin divider. A slight shadow for the menu only. Keep the menu aligned edge-on and fully visible. Use exact short labels and no badges, extra navigation, graphic callouts, mascots, partner branding, illustrations, gradients, surrounding annotation, UI technology marketing, or logos from other browsers. Use an original look appropriate for native software design documentation.

</details>

## 5. 详细设计

| 区域 | 实施约定 |
|---|---|
| 标题与页签 | 保留原生窗口标题及按钮。第一行使用连续的页签带，去掉行内重复产品名。活动页签采用靛蓝底色、相配的可读文字和左侧选中条。标题与独立 × 按钮共用视觉表面，＋ 紧随页签。长标题省略，关闭按钮仍可点。 |
| 导航与地址 | 左侧依次是后退、前进和刷新/停止，用同一视觉重量的线性图标。历史边界呈减弱态。中间的地址框可伸缩，使用浅填充、细边线与轻圆角，有清晰聚焦反馈。右侧依次是收藏当前页、收藏面板和 ⋮。图标控件须有可辨认的操作名称或提示。 |
| 三点菜单 | 右边缘与 ⋮ 对齐，锚在导航行下沿，浮在内容之上。菜单展开时 ⋮ 使用选中底色。菜单项统一左对齐，按页签、导航与收藏分组，用细线分隔。使用独立表面、轻描边与轻阴影，执行动作后收起。图中的 History 仅示意导航类菜单项，本期沿用已有后退与前进。 |
| 收藏与主内容 | 收藏栏按配置显示真实收藏，保留打开和删除。Gallery 使用冷调背景和轻轮廓卡片，保持目录筛选、打开、教程及源码预览入口。卡片示意可用静态符号，浏览目录或筛选不启动 demo。真实 guest 继续在现有 outlet 渲染。 |
| 状态栏 | 贴在内容窗口底边，使用细边线与正文分隔。显示当前数据，沿用悬停目标、错误、加载中、已提交来源的优先级。 |
| 主题与窄窗 | 浅色以冷蓝灰、微蓝中性表面和靛蓝提示为目标。深色复用表面和状态的语义关系，保证前景清晰。沿用 720px 窄窗断点，收起次要收藏面板按钮和收藏栏，经菜单仍可访问收藏面板。 |

T-01 在锁定版本上实际核对主题令牌、左侧标记、原生图标或等价线性字形、菜单锚点及命中区域。002 实测共享 Accent 类曾显示成灰块，应以真窗检查实际浅深配对。优先采用现有原生能力实现同一效果。遇到确实无法达到的公共控件约束时记录最小复现及具体影响，供复审确定是否需要上游交付。

### 规范增量

| delta_id | 操作 | 目标 | 当前规则与交付后规则 | 理由 | 验收 |
|---|---|---|---|---|---|
| SD-01 | modify | `docs/specs/auto-shell.md` §2 | 将既有两行布局和主色实底细化为主题页签带、活动标记、统一图标与导航状态、分组浮层、收藏和状态带及 Gallery 卡片。保留已有交互合同。 | 使视觉要求随原生实现可追溯。 | AC-01 至 AC-04 |

## 6. 测试设计

复用 `tests/autoscape_auto_shell.rs` 的真帧、Gallery/Todo、HTTPS、独立窗口和 AutoOS 桌面用例。准备固定 provider 后执行 `cargo test --offline --locked -j 4 --test autoscape_auto_shell -- --test-threads=1`，显式开启 `AUTO_UI_ASE_M0_E2E=1` 和 `AUTO_DESKTOP_E2E=1`。旧控件文案断言按实际消息、控件身份或行为结果更新。

隔离配置，使用实际 Gallery、Counter、Todo 页签与收藏。1180 DIP 独立窗口分别测试浅深主题下的菜单开闭，520 DIP 测试缩放、菜单和导航可用性。截图标注主题、尺寸和菜单状态，逐项对照参考图。真窗点击并以页签数、历史游标和打开状态验证动作。AutoOS 验同一 Auto 外壳的帧输出及正常退出。以上实施验证待执行。

## 7. 验收标准

- AC-01 · work。页签位于原生标题栏下方。浅深主题均可从选中条、底色与可读文字辨认活动页。分别验证新建、切换和只关闭目标页签。
- AC-02 · work。宽窄窗均按左侧导航、中央地址、右侧收藏工具和最右 ⋮ 排列。历史边界按钮呈减弱态，点击不改变已提交地址。Ctrl+L 和回车提交仍有效。菜单右对齐、纵向分组，打开时内容区位置不变。点「新建页签」后数量加一且菜单收起。
- AC-03 · work。收藏栏显示真实收藏。Gallery 卡片可筛选、打开、看教程和源码。验证目录、筛选与展开菜单没有新增 guest 会话，点「打开」后挂载对应应用。缩放后状态栏贴底，悬停和导航状态仍按优先级显示。
- AC-04 · review。按 AC-01–03 复核浅深主题、窄窗截图、真实命中和动作结果，核对定向回归、AutoOS 桌面验证和 SD-01。两种默认启动方式的运行证据均应显示 `shell_kind: auto` 与当前 Auto 源指纹。核对外壳布局和样式由 `src/front/app.at` 声明，Rust 差异仅承担上述数据投影与验证。
- AC-05 · merge。归档经审实现及验收摘要，记录规范落地。

## 8. 执行步骤

开始实施时，如当前工具提供任务列表，先登记以下 ID。

- [x] T-01 核对固定依赖的原生样式能力
  - owner_stage: work。以 §4 基线检查主题色、图标、菜单锚点及点击，记录可用写法与真窗结果。AC-01、AC-02。
  - 证据：固定依赖 `auto-lang c2dc31a` / `auto-ui 050d70b` / `auto-web 0cfc7c7` / `auto-down 456c86a`。实际核得 `border-l-3` 单侧选中条、`dark:` 双主题变体、`bg-muted`/`bg-card`/`bg-popover` 冷调语义面、`flex-1` 主轴填充，以及按钮标签内嵌 U+EE01/U+EE02/U+EE03 的 Lucide 线性图标与 tooltip 协议。图标名以 `lucide_generated` v0.312 为准；三点菜单实际名为 `more-vertical`（`ellipsis-vertical` 不存在，首轮真窗失踪）。真窗发现 `mt-auto` 与内容行 `flex-1` 争抢剩余高度，令内容行按内容高度裁切；移除 `mt-auto` 后由 `flex-1` 独占剩余高度，状态栏自然贴底。菜单锚点 `top-[89px]`、右对齐与点击命中均在 200% DPI 真窗核对。
- [x] T-02 调整外壳与 Gallery 外观
  - owner_stage: work。依赖 T-01。在 `src/front/app.at` 实现 §5 视觉和交互。若需补齐导航可用性，按 §2 仅将两个历史可用性布尔值透传给 Auto 外壳。AC-01 至 AC-03。
  - 证据：`src/front/app.at` 交付冷蓝灰页签带、浅靛蓝活动页签 + 3px 左条、Lucide 工具栏、浅填充地址框、分组浮层、细线收藏/状态栏、Gallery 轻轮廓卡片与源码入口；`src/auto_shell.rs` 仅新增 `can_go_back` / `can_go_forward` 投影（6 行）。宽窗与窄窗都把源码入口放在所属卡片内；窄窗使用紧凑卡片并省略摘要。
- [x] T-03 对照参考图并执行定向回归
  - owner_stage: work。依赖 T-02。按 §6 验两种主题、窄窗、现有行为和 AutoOS，记录截图与状态结果。AC-01 至 AC-03。
  - 证据：`cargo build --offline --locked -j 4` exit 0。`ACE_NODE_DESKTOP_PREPARED_RUSTC="rustc 1.98.0 (88d9e12ae 2026-08-18)" AUTO_UI_ASE_M0_E2E=1 AUTO_DESKTOP_E2E=1 cargo test --offline --locked -j 4 --test autoscape_auto_shell -- --test-threads=1` 10/10，40.12s；含常规/窄窗独立窗口与 AutoOS broker。真窗截图见 `D:/autostack/plan-artifacts/plan-003/final/`（浅/深 × 1180/520 DIP × 菜单开闭，另含菜单新建页签与窄窗收藏面板）；全部会话 `shell_kind: auto`、`source_sha256: f8f4fe2dd6644adec55f083fd33a5ebe0b6ea46d80edb3ae768607445555630c`、`errors: []`。菜单开闭前后内容区（y≥850 px）像素差 0/1,958,906。一次手动悬停遇到底层既有的 `stale frame revision` 丢弃，未计入通过；复采会话无错误。
- [x] T-04 复审视觉、交互和规范增量
  - owner_stage: review。依赖 T-03。复核冻结实现、原生渲染证据、动作与 SD-01。AC-04。
  - 证据：审查 `526925e`（工作初稿 `79bc743`）与 `docs/specs/auto-shell.md`（SHA-256 `969110ea...`）。AC-01–AC-03 的证据逐项复核通过；F-01（窄窗源码入口被折叠）修复后重跑 `autoscape_auto_shell` 10/10，40.12s。无开放 finding；T-05 合并与归档待执行。
- [x] T-05 落地并归档
  - owner_stage: merge。依赖 T-04。落地经审实现和规范，折叠证据并清理专属工作树。AC-05。
  - 证据：`526925e` 已 fast-forward 到本地 `main`；主检出经 `scripts/build-auto-os.ps1 -MirrorRoot D:/autostack -Offline` 锁定构建（1m51s，exit 0），`target/debug/auto-scape.exe` SHA-256 `8bdb0911d440f08594e264e7523257f6b9b6a51df877e8f8a06133c2013c2a7b`；真窗 smoke `--script 2:newtab --min-frames 12 --exit-on-script` exit 0，2 页签、14 帧、`shell_kind: auto`、源指纹 `f8f4fe2d...`、`shutdown.done: true`、`errors: []`。规范 `docs/specs/auto-shell.md` 已在主检出，SHA-256 `969110ea...`；计划归档于本路径；归档提交 `6f4b400` 时文件 SHA-256 `9dd4cdb1dda93c52ad9e848d86159ec55a397be5712cf43891ff458ece9f47fa`，清理收据 `303a260`；1 个实现工作树 + 4 个固定依赖工作树移除、`codex/plan-003-dev` 删除、`plan-artifacts/plan-003/` 删除。

## 9. 复审记录

2026-11-26 · stage: new · PLAN-003 r1 · outcome: pass · next: work，先执行 T-01。生成参考图并建立视觉适配计划。

2026-11-26 · stage: new · PLAN-003 r2 · outcome: pass · next: work，先执行 T-01。按用户澄清收紧 §2、AC-04 和 T-02，明确 Auto 负责所有外壳视觉与交互，Rust 桥接仅传宿主导航数据。本轮为计划修订，实施尚未启动。

2026-11-26 · stage: work · PLAN-003 r2 · outcome: pass · worktree `D:/autostack/.wt/scape-003/auto-scape` · branch `codex/plan-003-dev` · base_commit `489f4ba` · code_commit `526925e560b1b74b813ccc695c01d4440d1b689f`（工作初稿 `79bc743`） · dependencies `auto-lang c2dc31a5` / `auto-ui 050d70bd` / `auto-web 0cfc7c7` / `auto-down 456c86a` · tasks T-01..T-03 · next: review。

- AC-01/AC-02/AC-03 work 结果：页签带与活动页签（底色 + 左条 + 可读文字）、历史边界减弱态与点击不改地址、地址/Tab/菜单动作、窄窗紧凑布局与菜单收藏面板，均由 `autoscape_auto_shell` 10/10 与真窗截图覆盖。
- 变更范围：`src/front/app.at`（视觉与交互）、`src/auto_shell.rs`（6 行历史可用性投影）、`tests/autoscape_auto_shell.rs`（图标标签与结构断言）、`docs/specs/auto-shell.md`（SD-01）。
- 证据：构建与测试见 §8 T-03；截图标注文件与 SHA-256 清单见 `D:/autostack/plan-artifacts/plan-003/final/`。四次真窗会话均为 `shell_kind: auto`、同一 Auto 源指纹 `f8f4fe2dd664…`、`errors: []`。宽窗浅/深菜单开闭与新建页签、窄窗浅/深菜单、窄窗收藏面板均已验证；菜单开闭前后内容区像素差 0。
- 测试计时：本会话测试模块 `autoscape_auto_shell` 10 例合计 40.12s；未新增测试用例，无 >10s 新例。窗口/AutoOS 用例使用已准备的 ui980 provider，不在测试内触发编译。
- 残余观察：一次手动快速悬停遇到既有 `stale frame revision` 丢弃并写入 `errors`，复采会话无错误，未计入通过；属桥接既有帧代次纪律，不属本计划视觉范围。复审可决定是否另立修复。

2026-11-26 · stage: review · review_scope: final · reviewer: same session/model（无独立复审会话，结论按冻结 diff、截图、会话证据与测试输出重建） · PLAN-003 r2 · outcome: pass · worktree `D:/autostack/.wt/scape-003/auto-scape` · branch `codex/plan-003-dev` · reviewed_commit `526925e560b1b74b813ccc695c01d4440d1b689f`（工作初稿 `79bc743`） · base_commit `489f4ba` · dependencies `auto-lang c2dc31a5` / `auto-ui 050d70bd` / `auto-web 0cfc7c7` / `auto-down 456c86a` · spec_inputs `docs/specs/auto-shell.md` SHA-256 `969110ea92915191f131c12cf68822dde20380822de3b2ed95124ae5931c431b` · next: merge。

- AC 结果：AC-01 pass（`p001_v01` 新建/切换/关闭 + 浅深 1180/520 截图显示活动页签左条、底色与可读文字）；AC-02 pass（`p001_v02`/`p001_v03` 历史边界 disabled 与点击不改地址、`Ctrl+L`/回车、菜单 9 项 2 分隔的结构断言；真窗菜单右对齐分组、新建页签 4 页签且菜单收起、菜单开闭内容区像素差 0）；AC-03 pass（`p001_v04` 收藏/筛选/教程/源码/打开的真实路径与零 guest 装载；`p001_v05` HTTPS；窄窗紧凑卡片保留全部源码入口、状态栏贴底并显示悬停优先级）；AC-04 pass（本记录、SD-01 落地、两种启动证据 `shell_kind: auto` 与源指纹一致）；AC-05 pending merge。
- Finding：F-01（minor，AC-03/窄窗）初稿在窄窗折叠源码入口。修复于 `526925e`：源码入口进入所属卡片，窄窗保留全部入口并省略摘要；重采浅/深窄窗截图并重跑定向套件 10/10、40.12s。唯一 finding 已关闭，无开放项。
- 回归：`cargo build --offline --locked -j 4` exit 0；`ACE_NODE_DESKTOP_PREPARED_RUSTC="rustc 1.98.0 (88d9e12ae 2026-08-18)" AUTO_UI_ASE_M0_E2E=1 AUTO_DESKTOP_E2E=1 cargo test --offline --locked -j 4 --test autoscape_auto_shell -- --test-threads=1` 10/10，40.87s（初稿）/40.12s（最终）。测试模块仅 `autoscape_auto_shell`；未新增用例，无 >10s 新例；`autoscape_autoweb_readonly`/`autoscape_shell_navigation` 面向宿主与 Rust 外壳，未受本次 `app.at` 变更影响。
- 证据：`D:/autostack/plan-artifacts/plan-003/final/MANIFEST.md` 列出 11 张浅/深 × 1180/520 DIP × 菜单/页签/收藏面板截图及 SHA-256；四次会话 `errors: []`、`source_sha256: f8f4fe2dd6644adec55f083fd33a5ebe0b6ea46d80edb3ae768607445555630c`。冻结 Spec 增量文本与实现一致。
- 复审限制：同会话自审，未使用独立 reviewer；已按产物重建 AC 映射。合并/归档与仓库级最终闸门仍由 T-05 承担。

2026-11-26 · stage: merge · PLAN-003 r2 · outcome: delivered · prepared `reviewed 526925e` / spec `969110ea...` / delivery `526925e` · landed `main` ff-only tip `526925e`（bookkeeping `94d6b12`）· canonical_verified `docs/specs/auto-shell.md` `969110ea92915191f131c12cf68822dde20380822de3b2ed95124ae5931c431b`、`src/front/app.at` `f8f4fe2dd6644adec55f083fd33a5ebe0b6ea46d80edb3ae768607445555630c` · build `scripts/build-auto-os.ps1 -MirrorRoot D:/autostack -Offline` exit 0（1m51s，`target/auto-os/94d6b126d6b3`），exe SHA-256 `8bdb0911...` · smoke exit 0：`shell_kind: auto`、2 页签、14 帧、`shutdown.done: true`、`errors: []` · tests 沿用冻结 `autoscape_auto_shell` 10/10、40.12s · archive `docs/plans/archived/003-native-shell-visual-design.md`（`6f4b400` 时 SHA-256 `9dd4cdb1...`；清理收据 `303a260`）· archive_commit `6f4b400` · cleanup：专属工作树/分支与固定依赖工作树移除，`plan-artifacts/plan-003/` 折叠后删除（11 张标注截图，`final/MANIFEST.md` SHA-256 `9687982404d9001fa10ea9a9df3ea44dbbd1c46caeedacdec61f77342af77b14`；原始 PNG 属临时证据） · next: none。

## 10. 待澄清事项

无阻塞项。常规与窄窗的源码入口均保留在所属卡片内；窄窗省略卡片摘要。深色活动页签以左条、底色和前景共同辨认。
