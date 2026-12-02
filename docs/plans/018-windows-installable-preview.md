---
plan_id: PLAN-018
status: executing
feature_name: Windows 可安装预览版
author: [Codex]
created_at: 2026-12-01
updated_at: 2026-12-03
plan_revision: 1
current_step: 1
total_steps: 5
depends_on: [PLAN-016]
supersedes_spec_components: [docs/specs/auto-shell.md]
new_spec_components: []
touched_goals: []
affects: [autoscape]
---

# [PLAN-018] Windows 可安装预览版

## 0. 变更摘要

见 [ASE 日用浏览与并行依赖](../design/strategy/ase-m0-delivery-roadmap.md#45-windows-日用浏览与并行依赖)。本计划是独立的 Windows 产品交付切片。

## 1. 目标

为 Windows 独立窗口交付从版本化安装包启动并可升级、可卸载的预览版。目标机可直接运行 Gallery、网页与 AutoDown，用户历史、收藏与快照可跨版本保留。

## 2. 架构方案

AutoScape 发布构建从固定源码闭包产生可追溯的 exe、原生运行资源、Gallery 固定样例与安装清单。安装和运行查找自己的资源根和当前用户数据根，分发与系统 WebView2 Runtime 适配分离。安装器选型由 T-01 核实现有 AutoOS/Windows 发布工具后冻结。

## 3. 技术栈

AutoScape 默认 Auto 外壳、现用 Windows 宿主与 WebView2。实施拟用 `D:/autostack/.wt/scape-018/auto-scape`、`codex/plan-018-dev`，材料位于 `D:/autostack/plan-artifacts/auto-scape/plan-018/`。固定依赖按 `upstreams.json` 实际版本记录。

## 4. 需求分析与背景调查

用户授权规划后续方案，本轮只更新文档。开始实施时按实际接入版本确认依赖。

基线 `130b327`。[README](../../README.md) 仍要求 sibling checkout 和开发机工具。[构建脚本](../../scripts/build-auto-os.ps1) 使用 `upstreams.json` 物化固定依赖到 `target/auto-os`。`src/main.rs` 的 Todo 默认路径、`src/browser_shell.rs::resolve_fixture_root` 当前引用构建源的位置，`--prep-only` 是已观察到的 provider 准备入口。[WebView2 运行时分发](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/distribution) 用于核选 Evergreen 检测与缺失安装。

## 5. 详细设计

- T-01 从干净环境识别固定依赖可获取性、发布构建资源清单、Gallery 与 provider 实际装载归属。构建机可用已验证镜像固定源码，目标机使用包中已装配的资源。记录三个样例、教程/源码与构建 pin 的身份及回退顺序，控制安装位置的可移动性。
- 预览版安装入口明确显示版本、安装位置和受支持的 Windows 环境。运行时缺失时使用受支持安装流程或可执行的恢复提示，WebView 系统更新遵 Evergreen，已有运行时可复用。正常启动与安装验证不要求 Git/Rust/MSVC 或源码 checkout。
- 保留每用户 profile 和应用数据的现有作用域。升级保留历史、收藏、会话快照及站点权限。卸载时浏览器关闭、程序文件可移除，数据处理采用安装器声明的用户可见规则，T-01 冻结保留选项并验收。签名、分发渠道和首批受众由发布授权确认，先交付可安装预览候选。
- 版本化产物登记源码 SHA、依赖 pin、构建与产物 SHA。真实网站的基础导航及受控登录兼容按 Windows 预览范围记录。仅发布已具证据的功能；AutoGet 生产接入等待 017。独立窗口可使用现有浏览器默认下载路径，AutoOS 同窗与远程应用独立推进。

### 规范增量

| delta_id | 操作 | 目标 | 交付后规则 | 验收 |
|---|---|---|---|---|
| SD-01 | modify | `docs/specs/auto-shell.md` | 记录 Windows 预览版安装入口、资源和 profile 根、Runtime 前置、升级与卸载合同。 | AC-01–04 |

## 6. 测试设计

下列验证尚未执行。T-01 固定独立 Windows 测试环境、安装命令、可核验运行时缺失对照和升级对照版本。构建与验机分开。现有 `tests/autoscape_windows_browser_mvp.rs`、`tests/autoscape_native_gallery.rs`、`tests/autoscape_browsing_history.rs` 作为实际产品安装验证的 behavior 和测试入口参考。 记录真实命令、版本、逐项结果与适用范围。

| 用例 | 验收 / 所有者 | 区分性验证 |
|---|---|---|
| V-01 | AC-01 · T-02 | 在干净构建根使用固定源生成版本化安装候选，记录 pin、资源清单与哈希。对构建时样例与包内同版本样例做身份和内容对照。 |
| V-02 | AC-02 · T-03 | 在无 Rust/Git 和开发源码的独立 Windows 环境安装。分别覆盖已有、第一次缺失 WebView2。验从快捷方式启动并打开 Gallery、Counter、Clock、Todo、网页、ADD 及对应教程/源码。 |
| V-03 | AC-03 · T-03 | 以含 016 的旧、新两个候选版本验证。旧版写历史/收藏/快照和权限，升级后读回并用真实页签操作复验。卸载检查安装产物及数据保留选择，记录真实产物版本、Runtime 及代表网页的验证边界。 |

## 7. 验收标准

- AC-01 · work。清晰标明固定的输入和出件身份，获得可追溯的 Windows 安装候选。
- AC-02 · work。真实干净 Windows 达成平台启动、原生样例与网页验证，缺运行时有受支持的可执行恢复。
- AC-03 · work。升级与卸载行为、profile 持久化及发布的适用范围都有可重现证据。
- AC-04 · review。核对冻结实现、产物与实际结果，确认 SD-01 只陈述已验能力。
- AC-05 · merge。归档经审交付、规范和验证范围，登记可消费版本及遗留边界。

## 8. 执行步骤

开始实施时，如当前工具提供任务列表，先登记以下 ID。

- [x] T-01 核发布依赖闭包和干净 Windows 样本
  - owner_stage: work。T-01 可以先做。识别固定版本来源、ACE provider 与资源装配、Runtime、安装/签名选择，明确可发布候选与正式发布权限。AC-01–03。
  - 证据（2026-12-02，只读核对源码、依赖与本机环境）：
    - 运行时读取的外部输入。Gallery 样例来自 `browser_shell.rs::resolve_fixture_root`（env `ASE_M0_TEXT_ROOT`，否则编译期的 `../auto-lang/experimental/ase-m0/fixtures`，缺失退出码 2）。Todo 工程缺省是编译期的 `../auto-ui/examples/ui/013-todo`，按冻结的 SHA-256 读 `pac.at` 与 `.at` 源码，教程是该工程的 `README.md`（`auto-ui/crates/auto-ui-runtime/src/ui/ase_gallery.rs`）。外壳自身的 `app.at`、`types.at` 由 `include_str!` 内嵌。Counter 与 Clock 编译在 exe 里；Todo 等 `.at` 包需要 ui980 provider：`--prep-only` 调 `ensure_ui980_provider`，缓存在 exe 向上找到的 `target/ace-node-desktop`（14 MB），未设 `ACE_NODE_DESKTOP_PREPARED_RUSTC` 时用 rustc 编译。用户数据在 `~/.config/autoos/apps/autoscape`（书签、会话、历史、站点权限、`webview2-profile`），不在安装目录。网页浏览只需 WebView2 Runtime；ADD 与 AutoWeb 是纯 HTTPS。
    - provider 可随包携带。缓存目录的 `out/f0-build-stamp.txt` 第三行是构建它的 rustc 身份；带上缓存并让进程自己设 `ACE_NODE_DESKTOP_ROOT` 与 `ACE_NODE_DESKTOP_PREPARED_RUSTC`，`load_prepared_source` 就直接加载 DLL，不调用编译器。已由用例证明（T-02）。
    - 版本。`Cargo.toml` 与 `pac.at` 都是 `0.1.0`，没有 `build.rs`，此前没有任何地方输出提交号。
    - WebView2 Runtime。`webview_probe.rs` 用 `GetAvailableCoreWebView2BrowserVersionString` 探测，缺失时页签失败、应用不退出；auto-scape、auto-os、auto-ui 都没有 Evergreen 引导或安装代码。
    - 新发现的前置：exe 与 provider DLL 都导入 `VCRUNTIME140.dll`、`VCRUNTIME140_1.dll`（`dumpbin /DEPENDENTS`），干净 Windows 没有 VC++ 2015–2022 运行库。安装器必须处理，zip 形式则要写明前置。
    - 安装器先例。auto-os `experimental/autoime/windows/installer/autoime-setup.iss` 用 Inno Setup 6：机器级、需管理员、固定 AppId，卸载保留用户数据；auto-ui 的 AGE 游戏 用 zip 加 SHA256SUMS，均不签名。各仓没有任何代码签名或分发渠道的记录。
    - 冻结的决定。预览版按用户安装（不需管理员）：`%LOCALAPPDATA%\Programs\AutoScape`，固定 AppId，升级覆盖安装并先关闭运行中的程序，卸载只移除安装目录、保留用户数据。载荷用已测试的 dev 构建（`pac.at` 的 `desktop_exe` 也是它）。不签名，只交付可安装候选。
    - 本机条件（如实记录）。Inno Setup 未安装（`ISCC.exe` 不存在），安装器无法编译。本机没有独立 Windows 环境：`WindowsSandbox.exe` 不存在，Hyper-V 模块不可用，本机就是带 Rust、Git、MSVC 的开发机。V-02/V-03 的「真实干净 Windows」在此无法执行。
- [ ] T-02 产出可重建 Windows 安装候选
  - owner_stage: work。依赖 T-01。实现可携资源定位与安装装配，运行 V-01。AC-01。
  - 部分证据（2026-12-02）：工作树 `D:/autostack/.wt/scape-017/auto-scape`（沿用 017 的专属工作树，分支 `codex/plan-017-dev`），提交 `6276efb`（安装布局与打包）与 `ed6de0f`（清理）。固定依赖同 017。
  - 实现。新增 `src/install_layout.rs`：exe 旁有 `resources/release-manifest.json` 时，Gallery 样例取 `resources/ase-m0/fixtures`，Todo 工程取 `resources/ui/013-todo`，并按 `resources/ace-node-desktop/out/f0-build-stamp.txt` 第三行自行设 `ACE_NODE_DESKTOP_ROOT` 与 `ACE_NODE_DESKTOP_PREPARED_RUSTC`，provider 直接加载不编译；显式参数与环境变量优先。`--version`、`--help` 与证据的 `app` 字段给出 `0.1.0 (<提交>)`（打包时由 `AUTOSCAPE_SOURCE_REV` 带入）。WebView2 Runtime 缺失时的失败文字写明 Evergreen 运行时的官方获取地址。`scripts/package-preview.ps1`：从提交的干净克隆与固定依赖构建（`build-auto-os.ps1`），以本机 rustc 准备 provider，把 exe、样例、Todo 工程、provider 缓存暂存为 `dist/autoscape-<版本>-<提交前 12 位>/payload`，写带逐文件 SHA-256 的 `release-manifest.json`（源提交、依赖 pin、rustc、两个运行库前置），出 zip 与 `.sha256`；找到 Inno Setup 时再编译 `installer/autoscape.iss`。
  - V-01 已得的部分。`pwsh -NoProfile -File scripts/package-preview.ps1 -MirrorRoot D:/autostack -Offline -SkipInstaller`，exit 0，构建 3 分 17 秒。候选 `dist/autoscape-0.1.0-6276efb9b408`：清单 34 个文件、162,104,540 字节、逐项复核零不符；zip SHA-256 `b2681947a3b739f55b9b550d439023c0d13f38caf4dbcc33254d0189367851f9`。包内 Todo 工程 16 个、Gallery 样例 8 个文件与固定提交（auto-ui `b5874336`、auto-lang `c2dc31a5`）的 blob 逐一相同，无多余文件。以只含系统目录的 PATH 和最小环境启动该载荷：`auto-scape 0.1.0 (6276efb9b4085044279ce0dc4cd9aa5daf94c1a2)`，Counter 与 Todo 提交、教程来自载荷、无错误，9.8 秒。日志 `D:/autostack/plan-artifacts/auto-scape/plan-018/package-1.log`。
  - 用例（`cargo test --locked --offline -j 6 --test autoscape_install_preview -- --test-threads=1 --nocapture`）：3/3，连跑两轮。

    | 新例 | 实际断言 | 秒 |
    |---|---|---:|
    | `p018_v01_payload_runs_gallery_and_todo_without_a_toolchain` | 载荷在无 Rust、Git、MSVC 的 PATH 下打开 Counter 与 Todo，教程为包内 `README.md`，样例与工程路径都在安装目录内 | 8.00–8.11 |
    | `p018_v01_without_resources_todo_needs_a_compiler` | 对照：同一 exe 没有 `resources/` 时 Todo 被拒绝，原因写明找不到 rustc | 7.10–7.28 |
    | `p018_v01_version_names_the_build` | `--version` 以 `auto-scape <Cargo 版本>` 开头 | <0.1 |

    单元 `cargo test --locked --offline -j 6 --lib install_layout` 2/2（`p018_v05` 命名）：provider 身份取自 stamp 第三行、缺失为具名失败；安装路径位于 `resources/` 下。
  - 2026-12-03 变基与修复重验：已在独立工作树 `D:/autostack/.wt/scape-018/auto-scape`（分支 `codex/plan-018-dev`）将 `6276efb` 干净变基到含 PLAN-019 与 PLAN-017 r2 的最新 `main`（`ffb92ad`）生成 `4d54cda`，并补充提交 `cc1922ba96c8b43647476ea0c50ba7e336095ba0` 修复安装器/打包缺陷：
    - `installer/autoscape.iss`：补 `/DSourceShort` 对齐输出文件名 `AutoScapeSetup-<ver>.0-<short>.exe`；将 VC++ 2015–2022（x64）检测改为真实注册表 DWORD（`Installed=1`、`Major/Minor >= 14.20`）加 `System32` DLL 回退、`vc_redist.x64.exe` 走 `ShellExec('runas', ...)` 提权、`DownloadTemporaryFile` 加 `try..except`、`WizardSilent` 防卡弹窗、增加 `[InstallDelete]`/`[UninstallDelete]` 清理 `{app}\resources` 与 `SetupLogging=yes`（仍保持未编译草稿状态）。
    - `scripts/package-preview.ps1`：兼容自带 Windows PowerShell 5.1 与 PowerShell 7；新增 `-FromPayload <dir>` 模式，可在无 Git/Rust 的干净 Windows 验机内逐文件复核 `release-manifest.json` 全部 SHA-256 后直接调用 `ISCC.exe` 编译安装器。
    - `src/install_layout.rs` / `src/main.rs` / `src/webview_probe.rs`：修正 `ASE_M0_TEXT_ROOT` 环境变量优先于包内 `resources/ase-m0/fixtures` 并补单测；清除缺失 WebView2 提示串多余空格。
    - 重跑验证（`upstreams.json` 固定 `auto-lang 6fafd595` / `auto-ui 8f3bf058` / `auto-web 5d97406` / `auto-down ab065c6`）：
      - V-01 干净打包：`pwsh -NoProfile -File scripts/package-preview.ps1 -MirrorRoot D:/autostack -Offline -SkipInstaller`（3m 17s，日志 `D:/autostack/plan-artifacts/auto-scape/plan-018/package-2.log`），出件 `dist/autoscape-0.1.0-cc1922ba96c8.zip`（SHA-256 `e036927e169d03ec0d496a0d927d689d441ab92b84059825863e8abd97e1e3da`，清单 34 文件、181,587,164 字节）。
      - 自带 Windows PowerShell 5.1 复核：`powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts/package-preview.ps1 -FromPayload ...\payload -SkipInstaller` 全部 34 项哈希零不符；包内 `ase-m0/fixtures`（8 文件）与 `auto-lang 6fafd595`、`ui/013-todo`（16 文件）与 `auto-ui 8f3bf058` 逐字节完全一致。
      - 零工具链实跑载荷 `auto-scape.exe`（`PATH=C:\Windows\System32;C:\Windows`）：
        - 基础启动：`--version` 输出 `auto-scape 0.1.0 (cc1922ba96c8b43647476ea0c50ba7e336095ba0)`；打开 Counter、Clock、Todo 与 Todo 教程 `README.md` 全部提交、0 错误、5.89s（证据 `D:/autostack/plan-artifacts/auto-scape/plan-018/payload-smoke-cc1922b.json`）。
        - WebView2 缺失对照（`--webview-runtime-dir` 指空目录）：6.13s，exit 0，返回 `Install the Microsoft Edge WebView2 Runtime from https://developer.microsoft.com/microsoft-edge/webview2/ and open the page again.`，不崩溃，同进程内 Counter / Todo / Todo 源码预览 `src/front/app.at` 全部成功（证据 `payload-missing-wv2-cc1922b.json`）。
        - 有 WebView2 本地网页与用户配置落盘：4.62s，exit 0，本地 HTTP 网页打开并落盘 `history.json`（1 条）、`bookmarks.json`、`session.json`，历史页 `app://auto.history/` 打开正常（证据 `payload-web-persist-cc1922b.json`）。
      - `codex/plan-018-dev` 回归全绿（51/51，日志 `D:/autostack/plan-artifacts/auto-scape/plan-018/regress-cc1922b.log`）：`--lib` 20/20（0.42s）、`autoscape_install_preview` 3/3（11.29s，payload 5.93s / control 5.24s，两条均加 `<=10s` 断言）、`autoscape_windows_browser_mvp` 7/7（46.39s）、`autoscape_browsing_history` 14/14（23.39s）、`autoscape_browsing_data` 7/7（36.10s）。
  - 未完成：
    - 安装器没有产出。本机无 Inno Setup，`installer/autoscape.iss`（按用户安装、固定 AppId、升级前关闭程序、卸载保留用户数据、WebView2 与 VC++ 运行库前置检测与安装）是未经编译的草稿，文件头已注明。AC-01 的「Windows 安装候选」目前只有载荷与 zip。
    - 自动化用例暂存的是开发树的构建产物，不是打包脚本的输出；脚本输出另由上面的手工运行核对。
- [ ] T-03 验收干净安装、升级和卸载
  - owner_stage: work。依赖 T-02 与 016 的产品交付。运行 V-02/03，并执行针对已有浏览能力的定向回归。AC-02、AC-03。
- [ ] T-04 复审产品入口及证据
  - owner_stage: review。依赖 T-03。核真实入口、负控和规范增量。AC-04。
- [ ] T-05 落地并归档
  - owner_stage: merge。依赖 T-04。归档实际交付范围、版本和规范，收尾专属工作树。AC-05。

## 9. 复审记录

2026-12-01 · stage: new · PLAN-018 r1 · outcome: pass · next: work（待用户启动 T-01）。本次只起草，实施验证待执行。

2026-12-02 · stage: goal | plan_id: PLAN-018 | plan_revision: r1 | round: 1 | from: drafting | to: work | status: executing | outcome: pass | worktree: D:/autostack/.wt/scape-017/auto-scape | commit: 0475f0d | next: work。用户以「按顺序完成计划 017、018、019」授权执行。

2026-12-02 · stage: work | plan_id: PLAN-018 | plan_revision: r1 | outcome: blocked | worktree_path: D:/autostack/.wt/scape-017/auto-scape | branch: codex/plan-017-dev | base_commit: 0475f0d | code_commit: 6276efb、ed6de0f | dependency_revisions: upstreams.json 固定（auto-lang c2dc31a / auto-ui b587433 / auto-web 0cfc7c7 / auto-down 456c86a） | task_ids: T-01 完成；T-02 部分；T-03、T-04、T-05 未开始 | acceptance_results: AC-01 的载荷身份与内容对照已验，安装器未产出；AC-02、AC-03 未验 | evidence: §8，日志在 D:/autostack/plan-artifacts/auto-scape/plan-018/ | blockers: 是否允许在本机安装 Inno Setup 6；V-02/V-03 需要独立 Windows 环境，本机没有 Windows Sandbox 与 Hyper-V | next_responsible_role: 用户决定后回到 work

2026-12-03 · stage: work | plan_id: PLAN-018 | plan_revision: r1 | outcome: blocked | worktree_path: D:/autostack/.wt/scape-018/auto-scape | branch: codex/plan-018-dev | base_commit: ffb92ad | code_commit: 4d54cda、cc1922b | dependency_revisions: upstreams.json 固定（auto-lang 6fafd595 / auto-ui 8f3bf058 / auto-web 5d97406 / auto-down ab065c6） | task_ids: T-01 完成；T-02 载荷/清单/PS 5.1 `-FromPayload` 与 51/51 回归已在含 017 r2+019 主干重验，安装器编译未完成；T-03、T-04、T-05 未开始 | acceptance_results: AC-01 载荷与 zip（SHA-256 `e036927e…`）、上游 blob 对照、缺 WebView2 恢复与本地网页落盘均已验，安装器待 Inno Setup 编译；AC-02、AC-03 待干净 Windows 虚拟机 | evidence: §8，日志/证据在 D:/autostack/plan-artifacts/auto-scape/plan-018/（package-2.log、payload-smoke-cc1922b.json、payload-missing-wv2-cc1922b.json、payload-web-persist-cc1922b.json、regress-cc1922b.log） | blockers: 用户 2026-12-02 决定本机暂不安装 Inno Setup 6，且 V-02/V-03 须在用户提供的干净 Windows 虚拟机或独立干净 Windows 机器上验收（本机无 Windows Sandbox/Hyper-V） | next_responsible_role: user

2026-12-03 · stage: goal | plan_id: PLAN-018 | plan_revision: r1 | round: 2 | from: work | to: user | status: executing | outcome: blocked | worktree: D:/autostack/.wt/scape-018/auto-scape | commit: cc1922b | next: user。PLAN-019（0f403bb）与 PLAN-017 r2（ffb92ad）已归档；PLAN-018 本机可执行项已收口，等待用户提供干净 Windows 虚拟机（含 Inno Setup 6）或调整验收方案后继续。

## 10. 待澄清事项

包格式、预览受众、签名和分发渠道留待 T-01 与发布授权确定。准备工作可与 016 并行，发布候选验收范围包含 016；AutoGet 生产交接在 017 具备服务身份时另纳入。

2026-12-02：

- 2026-12-02 用户决定暂不安装 Inno Setup 6。当前保留已验载荷及 zip 证据，安装器编译与 AC-01 的安装器出件仍待可用的编译环境。
- V-02/V-03 等用户提供干净的 Windows 虚拟机，再做正式安装、升级和卸载验收。本机证据用于预检，干净系统验收仍待执行。
- 新发现的发布前置：exe 与 provider DLL 依赖 VC++ 2015–2022 运行库。安装器草稿按检测并下载官方可再发行组件处理，尚未验证；zip 形式需要使用者自行具备。
- 本计划尚未修改规范 SD-01（`docs/specs/auto-shell.md`）；安装、升级与卸载合同要等安装器实测后再写。
- 本机没有真实鼠标输入的桌面会话也影响 018：从快捷方式启动后的真实点击验收要在可交互桌面上做。

2026-12-02 · 用户决定：

- 安装器工具暂不安装到本机；若走验机，优先在验机内准备 Inno Setup。`installer/autoscape.iss` 保持未经编译的草稿状态。
- V-02/V-03 用用户提供的干净 Windows 虚拟机或另一台干净 Windows 机器验收安装、重启、升级和卸载；Windows Sandbox 仅作需另行同意的备选。本机的载荷加无工具链 PATH 运行只作预检，正式干净环境验收仍记为未完成。
- 因此 T-02 的安装器产出、T-03 的干净系统验收，以及依赖它们的 T-04、T-05 都在本机轮次内无法闭环，保持未完成。
- 2026-12-03（PLAN-017 r2 收尾）：此前落在 `codex/plan-017-dev` 上的 PLAN-018 提交 `6276efb9b4085044279ce0dc4cd9aa5daf94c1a2` 已独立保底到分支 `codex/plan-018-dev`；待干净 Windows 虚拟机到位后，在独立工作树 `D:/autostack/.wt/scape-018/auto-scape`（`codex/plan-018-dev`）接续。
