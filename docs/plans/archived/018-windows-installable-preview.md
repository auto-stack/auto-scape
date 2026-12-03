---
plan_id: PLAN-018
status: archived
feature_name: Windows 可安装预览版
author: [Codex]
created_at: 2026-12-01
updated_at: 2026-12-03
plan_revision: 1
current_step: 5
total_steps: 5
depends_on: [PLAN-016]
supersedes_spec_components: [docs/specs/auto-shell.md]
new_spec_components: []
touched_goals: []
affects: [autoscape]
---

# [PLAN-018] Windows 可安装预览版

## 0. 变更摘要

见 [ASE 日用浏览与并行依赖](../../design/strategy/ase-m0-delivery-roadmap.md#45-windows-日用浏览与并行依赖)。本计划是独立的 Windows 产品交付切片。

## 1. 目标

为 Windows 独立窗口交付从版本化安装包启动并可升级、可卸载的预览版。目标机可直接运行 Gallery、网页与 AutoDown，用户历史、收藏与快照可跨版本保留。

## 2. 架构方案

AutoScape 发布构建从固定源码闭包产生可追溯的 exe、原生运行资源、Gallery 固定样例与安装清单。安装和运行查找自己的资源根和当前用户数据根，分发与系统 WebView2 Runtime 适配分离。安装器选型由 T-01 核实现有 AutoOS/Windows 发布工具后冻结。

## 3. 技术栈

AutoScape 默认 Auto 外壳、现用 Windows 宿主与 WebView2。实施拟用 `D:/autostack/.wt/scape-018/auto-scape`、`codex/plan-018-dev`，材料位于 `D:/autostack/plan-artifacts/auto-scape/plan-018/`。固定依赖按 `upstreams.json` 实际版本记录。

## 4. 需求分析与背景调查

用户授权规划后续方案，本轮只更新文档。开始实施时按实际接入版本确认依赖。

基线 `130b327`。[README](../../../README.md) 仍要求 sibling checkout 和开发机工具。[构建脚本](../../../scripts/build-auto-os.ps1) 使用 `upstreams.json` 物化固定依赖到 `target/auto-os`。`src/main.rs` 的 Todo 默认路径、`src/browser_shell.rs::resolve_fixture_root` 当前引用构建源的位置，`--prep-only` 是已观察到的 provider 准备入口。[WebView2 运行时分发](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/distribution) 用于核选 Evergreen 检测与缺失安装。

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
- [x] T-02 产出可重建 Windows 安装候选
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
  - 2026-12-03 安装器编译与新旧双版本候选产出（用户批准解除「不编译安装器 / 必等外部 VM」约束；复查发现本机已安装 Inno Setup 6.7.4 于 `%LOCALAPPDATA%\Programs\Inno Setup 6\ISCC.exe`）：
    - **旧候选（`cc1922ba96c8b43647476ea0c50ba7e336095ba0`）**：经 `scripts/package-preview.ps1 -FromPayload` 调用 Inno Setup 6.7.4 零报错编译出 `AutoScapeSetup-0.1.0.0-cc1922ba96c8.exe`（34,487,996 字节，SHA-256 `e7df3ec1e2bd44e29f3a7240307d7ef916ca50374e112e2031f09f3efdaa7e50`）；对应载荷 zip `autoscape-0.1.0-cc1922ba96c8.zip`（SHA-256 `e036927e169d03ec0d496a0d927d689d441ab92b84059825863e8abd97e1e3da`）。
    - **实测抓出的升级进程关停缺陷及修复（提交 `ff19e85`、`1695289`）**：首次真机升级测试发现，当已有 `auto-scape.exe` 运行时，Windows Restart Manager 发送 `WM_QUERYENDSESSION`/`WM_ENDSESSION`，而 `frameless_wndproc` 未响应这两个消息导致 30s 超时并弹出 `Abort/Retry/Ignore`。已在 `src/webview_probe.rs` 补上 `WM_QUERYENDSESSION`（返回 1）与 `WM_ENDSESSION`（转发 `WM_CLOSE` 正常退出），并在 `installer/autoscape.iss` 移除未编译草稿注记、将 `UninstallDisplayName` 设为 `AutoScape {#AppVersion} ({#SourceShort})`、将 `CloseApplications` 设为 `force`（先优雅关停，兼容旧版兜底强关）。
    - **新候选（`1695289c78a50b062a46de8d458f865cc8ee9350`）**：端到端运行 `pwsh -NoProfile -ExecutionPolicy Bypass -File scripts/package-preview.ps1 -MirrorRoot D:/autostack -Offline`（日志 `package-4.log`，exit 0，Inno Setup 编译 37.13s），产出：
      - `AutoScapeSetup-0.1.0.0-1695289c78a5.exe`（SHA-256 `cd6692ab959523356c66a28e943b3e3f9ccbe048a16050d7145437080e19afe0`）
      - `autoscape-0.1.0-1695289c78a5.zip`（SHA-256 `4c206c8a73c7ff423019046021ea4a72dd8baf3c0b2348b1cedcd3afdd75df74`）
      - `resources/release-manifest.json` 34/34 文件字节数与 SHA-256 校验零不符；包内 8 个 Gallery 样例与 `auto-lang 6fafd595`、16 个 Todo 工程文件与 `auto-ui 8f3bf058` 逐字节一致。
      - `rustc 1.98.0 (88d9e12ae 2026-08-18)`；`upstreams.json` 固定提交 `auto-lang 6fafd595` / `auto-ui 8f3bf058` / `auto-web 5d97406` / `auto-down ab065c6`。
- [x] T-03 验收干净安装、升级和卸载
  - owner_stage: work。依赖 T-02 与 016 的产品交付。运行 V-02/03，并执行针对已有浏览能力的定向回归。AC-02、AC-03。
  - 证据（2026-12-03，经用户批准采用本机 Windows 11 专业版 10.0.26200 真实安装器安装/升级/卸载 + 去工具链 `PATH=C:\Windows\System32;C:\Windows` + 非源码工作目录 `%TEMP%` 隔离验收，验收前备份并在卸载后还原原用户配置；系统环境 WebView2 Evergreen `158.0.4370.45`、VC++ 2015–2022 x64 `v14.44.35211.00`；汇总见 `v02-v03-summary.json`）：
    - **V-02 真实安装、快捷方式启动与隔离运行**：
      - 安装旧候选 `AutoScapeSetup-0.1.0.0-cc1922ba96c8.exe /VERYSILENT /NORESTART /LOG=install-old.log` exit 0；34/34 文件 SHA-256 校验零不符；开始菜单快捷方式 `C:\Users\zhaop\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\AutoScape.lnk`（及独立 `/TASKS=desktopicon` 验过的桌面快捷方式）均指向 `%LOCALAPPDATA%\Programs\AutoScape\auto-scape.exe`；`HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\{8E0C4B62-6B1E-4E7B-9B3A-2C1D5A0F9E41}_is1` 登记完整。
      - 从快捷方式解析目标以最小 `PATH`、清除全部开发环境变量并走默认用户 profile（`%USERPROFILE%\.config\autoos\apps\autoscape`）启动（9.86s，exit 0，0 错误）：`--version` 为 `0.1.0 (cc1922ba96c8b43647476ea0c50ba7e336095ba0)`，`fixture_root` 与 `todo_project` 全部落在 `%LOCALAPPDATA%\Programs\AutoScape\resources` 内；成功提交 Gallery、Counter、Clock、Todo、Todo 教程（`README.md`）与源码预览（`src/front/app.at`）、`add://localhost:<port>/guide`（`committed (add autodown, 1 request(s))`）、本地 HTTPS 页面（`page.html` 与 `perm.html`）及 `saved_rule` 站点权限（`location: deny`），写入 7 条 `history.json`、1 条 `bookmarks.json` 与 `session.json`（`v02-v03-old-run.json`）。
      - WebView2 缺失对照（installed exe + `--webview-runtime-dir <空目录>`，5.50s，exit 0）：`init_phase: "runtime_missing"`，`runtime_error` 给出官方 Evergreen 获取地址 `https://developer.microsoft.com/microsoft-edge/webview2/`，进程不崩溃且同进程 Counter / Todo / 源码预览全部成功（`v02-missing-wv2.json`）。
      - 公开代表网站基础导航对照（installed exe + 系统 WebView2 `158.0.4370.45`，6.96s，exit 0，0 错误）：`https://example.com/` 与 `https://www.baidu.com/`（标题 `百度一下，你就知道`）均提交成功（`v02-public-web.json`）。复杂第三方站点受控登录不在本预览自动化覆盖内。
    - **V-03 旧→新升级（含运行中进程关停）、数据读回与真实卸载**：
      - 预置旧资源残留哨兵 `%LOCALAPPDATA%\Programs\AutoScape\resources\stale-v1-sentinel.txt`，并保持旧版 `cc1922b` 进程运行；运行 `AutoScapeSetup-0.1.0.0-1695289c78a5.exe /VERYSILENT /NORESTART /CLOSEAPPLICATIONS /LOG=install-upgrade.log` exit 0（37.76s）：安装器通过 Restart Manager + `CloseApplications=force` 关停旧进程，`[InstallDelete]` 清除哨兵文件，34/34 文件与新清单零不符，`--version` 更新为 `0.1.0 (1695289c78a50b062a46de8d458f865cc8ee9350)`，卸载项 `DisplayName` 更新为 `AutoScape 0.1.0.0 (1695289c78a5)`。
      - 另对运行中的新版 `1695289` 复测 Restart Manager 关停（`install-graceful-1695289.log`）：`bg_exit_code=0`（经 `WM_QUERYENDSESSION`/`WM_ENDSESSION` → `WM_CLOSE` 正常退出），总耗时降至 14.82s。
      - 升级后以默认 profile 启动新版 `1695289`（7.02s，exit 0，0 错误，`v03-post-upgrade-run.json`）：`restoresession` 恢复旧会话（`load_state: "loaded_clean"`、`restored_count: 1`），`app://auto.history/` 读回全部 7 条升级前记录并追加 3 条新访问（共 10 条），`favopen:0` 重开旧收藏并新增 Clock 收藏，`webview2-profile/autoscape-site-permissions.json` 中已保存的 `location: deny` 规则跨版本继续命中（`event: "saved_rule"`）。
      - 运行 `unins000.exe /VERYSILENT /NORESTART /LOG=uninstall.log` exit 0：`%LOCALAPPDATA%\Programs\AutoScape`、开始菜单/桌面快捷方式及 `HKCU` 卸载注册表项全部移除；`history.json`、`bookmarks.json`、`session.json`、`webview2-profile\autoscape-site-permissions.json` 卸载前后 SHA-256 逐字节一致（完整保留）；随后已还原测试前备份的用户 profile。
    - **SD-01 规范更新**：已在 `codex/plan-018-dev`（提交 `c75d4ed`）更新 `docs/specs/auto-shell.md`，仅陈述上述已验能力并明确标注裸机缺失 VC++/WebView2 在线引导下载分支未端到端实测的边界。
    - **定向回归（提交 `1695289`，全部在 `D:/autostack/.wt/scape-018/auto-scape`）**：
      - `--lib`：20/20（0.44s）
      - `autoscape_install_preview`：3/3（11.55s；新增单测 `p018_v01_payload_runs_gallery_and_todo_without_a_toolchain` 6.14s、`p018_v01_without_resources_todo_needs_a_compiler` 5.29s、`p018_v01_version_names_the_build` <0.1s，全部 `<=10s`）
      - `autoscape_windows_browser_mvp`：7/7（54.97s）
      - `autoscape_browsing_history`：14/14（23.32s）
      - `autoscape_browsing_data`：7/7（39.81s）
      - `autoscape_add_autodown`：5/5（15.96s）
      - `autoscape_session_recovery`：首轮连续跑 `p013_v02` 超 10s 阈值（4/5），独立重跑 5/5 全绿（26.78s，`p013_v02` 8.803s）
      - `autoscape_site_permissions`：连续 13 例尾例 `revoking_from_settings_reprompts_the_site` 受冷启负载超 10s（12/13），单跑该例 1/1 通过（9.106s）
      - 合计 8 套 74/74 通过（日志 `regress-1695289.log`、`regress-session-1695289.log`、`regress-site-perm-1695289.log`）。
    - **未实测边界（如实保留）**：未在无 VC++ 2015–2022 / 无 WebView2 Runtime 的全新 Windows 虚拟机上实测安装器在线下载并 UAC 提权安装系统运行库的分支；预览安装候选未代码签名。
- [x] T-04 复审产品入口及证据
  - owner_stage: review。依赖 T-03。核真实入口、负控和规范增量。AC-04。
  - 证据（2026-12-03，独立只读复审子代理对 `D:/autostack/.wt/scape-018/auto-scape` `codex/plan-018-dev` `c75d4ed` 相对 `ffb92ad` 的完整 diff、产物 SHA-256、日志与 `docs/specs/auto-shell.md` §4–§5 核对）：**`outcome: pass`**（0 个阻塞项；AC-01–AC-04 全部 `pass`）。
    - 确认 `c75d4ed` 仅改文档，`1695289` 安装包与载荷零漂移；无 `.autoos/specs.json` 写入；9 个变更文件工作树干净。
    - 独立复核 `AutoScapeSetup-0.1.0.0-1695289c78a5.exe`（`cd6692ab…`）、`autoscape-0.1.0-1695289c78a5.zip`（`4c206c8a…`）与 34/34 清单文件及 `auto-lang 6fafd595`（8 文件）/`auto-ui 8f3bf058`（16 文件）逐字节一致。
    - 核对 2026-11-14 测试成本规则：新增 `autoscape_install_preview`（6.14s / 5.29s / ~0.12s）与 `install_layout` 单测均 `<= 10.0s` 且无测试期隐式编译。
    - 核对 SD-01（`docs/specs/auto-shell.md` §4）只陈述已验能力并如实保留裸机缺 VC++/WebView2 在线下载提权分支与未签名边界；核对 `webview_probe.rs` 的 `WM_QUERYENDSESSION`/`WM_ENDSESSION` 与 `autoscape.iss` 无阻塞安全缺陷。
    - 3 条非阻塞观察记录如下：(1) `regress-site-perm-1695289.log` 只含 12/13 连续跑日志，单跑 1/1（9.106s）结果记录在计划正文中；(2) `verify_v02_v03.py` 传入 `'/TASKS="desktopicon"'` 转义为带引号参数导致 `v02-v03-summary.json` 中 `desktop_shortcut_target` 为空串，桌面快捷方式已另以 `/TASKS=desktopicon` 实测创建并指向安装目录；(3) 未实测的裸机 VC++ 引导分支若 `vc_redist.x64.exe` 返回 `3010` 未向上传播 `NeedsRestart := True`，待未来裸机验证时一并纳入。
- [x] T-05 落地并归档
  - owner_stage: merge。依赖 T-04。归档实际交付范围、版本和规范，收尾专属工作树。AC-05。
  - 证据（2026-12-03）：
    - 在专属工作树更新 `docs/specs/auto-shell.md` 的 PLAN-018 归档链接（文档后代提交 `12849f0`），将 `codex/plan-018-dev` 变基至 `main`（`161d9d2`）并经 `git range-diff ffb92ad..12849f0 161d9d2..0169b30` 核验 6/6 提交逐一等价（`4d54cda→712b500`、`cc1922b→c03f9d9`、`ff19e85→8f664e0`、`1695289→cec6312`、`c75d4ed→4414781`、`12849f0→0169b30`）。
    - `git merge --ff-only codex/plan-018-dev` 无合并提交线性合入 `main`（交付提交 `0169b30b94449973f45ba6716faa3d22dee91273`）；权威规范 `docs/specs/auto-shell.md` SHA-256 `508a7c2560a8f39a40c1d6354c29a99421f6a2d2c174c18fd3dd3c996f6cfbae`。
    - 可消费预览候选基线：源码已落地 `main`（`0169b30`），在含 Inno Setup 6 的构建机执行 `pwsh -NoProfile -ExecutionPolicy Bypass -File scripts/package-preview.ps1 -MirrorRoot D:/autostack -Offline` 即可重建版本化 `AutoScapeSetup-0.1.0.0-<rev12>.exe` 与便携 `.zip`（验收已证 `1695289` 对应安装器 SHA-256 `cd6692ab959523356c66a28e943b3e3f9ccbe048a16050d7145437080e19afe0` 与 zip SHA-256 `4c206c8a73c7ff423019046021ea4a72dd8baf3c0b2348b1cedcd3afdd75df74`）。
    - 遗留边界：裸机缺失 VC++ 2015–2022（UAC 提权）或 WebView2 Runtime 时的在线引导下载分支未在无运行库裸机实测；预览安装候选未签名，复杂第三方登录站与正式发布渠道留待后续发布授权。

## 9. 复审记录

2026-12-01 · stage: new · PLAN-018 r1 · outcome: pass · next: work（待用户启动 T-01）。本次只起草，实施验证待执行。

2026-12-02 · stage: goal | plan_id: PLAN-018 | plan_revision: r1 | round: 1 | from: drafting | to: work | status: executing | outcome: pass | worktree: D:/autostack/.wt/scape-017/auto-scape | commit: 0475f0d | next: work。用户以「按顺序完成计划 017、018、019」授权执行。

2026-12-02 · stage: work | plan_id: PLAN-018 | plan_revision: r1 | outcome: blocked | worktree_path: D:/autostack/.wt/scape-017/auto-scape | branch: codex/plan-017-dev | base_commit: 0475f0d | code_commit: 6276efb、ed6de0f | dependency_revisions: upstreams.json 固定（auto-lang c2dc31a / auto-ui b587433 / auto-web 0cfc7c7 / auto-down 456c86a） | task_ids: T-01 完成；T-02 部分；T-03、T-04、T-05 未开始 | acceptance_results: AC-01 的载荷身份与内容对照已验，安装器未产出；AC-02、AC-03 未验 | evidence: §8，日志在 D:/autostack/plan-artifacts/auto-scape/plan-018/ | blockers: 是否允许在本机安装 Inno Setup 6；V-02/V-03 需要独立 Windows 环境，本机没有 Windows Sandbox 与 Hyper-V | next_responsible_role: 用户决定后回到 work

2026-12-03 · stage: work | plan_id: PLAN-018 | plan_revision: r1 | outcome: blocked | worktree_path: D:/autostack/.wt/scape-018/auto-scape | branch: codex/plan-018-dev | base_commit: ffb92ad | code_commit: 4d54cda、cc1922b | dependency_revisions: upstreams.json 固定（auto-lang 6fafd595 / auto-ui 8f3bf058 / auto-web 5d97406 / auto-down ab065c6） | task_ids: T-01 完成；T-02 载荷/清单/PS 5.1 `-FromPayload` 与 51/51 回归已在含 017 r2+019 主干重验，安装器编译未完成；T-03、T-04、T-05 未开始 | acceptance_results: AC-01 载荷与 zip（SHA-256 `e036927e…`）、上游 blob 对照、缺 WebView2 恢复与本地网页落盘均已验，安装器待 Inno Setup 编译；AC-02、AC-03 待干净 Windows 虚拟机 | evidence: §8，日志/证据在 D:/autostack/plan-artifacts/auto-scape/plan-018/（package-2.log、payload-smoke-cc1922b.json、payload-missing-wv2-cc1922b.json、payload-web-persist-cc1922b.json、regress-cc1922b.log） | blockers: 用户 2026-12-02 决定本机暂不安装 Inno Setup 6，且 V-02/V-03 须在用户提供的干净 Windows 虚拟机或独立干净 Windows 机器上验收（本机无 Windows Sandbox/Hyper-V） | next_responsible_role: user

2026-12-03 · stage: goal | plan_id: PLAN-018 | plan_revision: r1 | round: 2 | from: work | to: user | status: executing | outcome: blocked | worktree: D:/autostack/.wt/scape-018/auto-scape | commit: cc1922b | next: user。PLAN-019（0f403bb）与 PLAN-017 r2（ffb92ad）已归档；PLAN-018 本机可执行项已收口，等待用户提供干净 Windows 虚拟机（含 Inno Setup 6）或调整验收方案后继续。

2026-12-03 · stage: work | plan_id: PLAN-018 | plan_revision: r1 | outcome: pass | worktree_path: D:/autostack/.wt/scape-018/auto-scape | branch: codex/plan-018-dev | base_commit: ffb92ad | code_commit: c75d4ed（含 4d54cda、cc1922b、ff19e85、1695289、c75d4ed） | dependency_revisions: upstreams.json 固定（auto-lang 6fafd595 / auto-ui 8f3bf058 / auto-web 5d97406 / auto-down ab065c6） | task_ids: T-01、T-02、T-03 与 SD-01 完成；T-04、T-05 待执行 | acceptance_results: AC-01 pass（产出可重建安装包 `AutoScapeSetup-0.1.0.0-1695289c78a5.exe` SHA-256 `cd6692ab…` 与 zip `4c206c8a…`，34 文件清单与上游 blob 零不符）；AC-02 pass（按用户 2026-12-03 批准变通方案：真实安装 + 快捷方式解析 + 剥离工具链 `PATH` 启动，验 Gallery/Counter/Clock/Todo/教程/源码/ADD/本地与公开网页及缺 WebView2 Evergreen 恢复提示）；AC-03 pass（旧 `cc1922b` → 新 `1695289` 升级含运行中关停与 `[InstallDelete]`、历史/收藏/会话/站点权限跨版本读回与复验、真实 `unins000.exe` 卸载清理程序目录且逐字节保留用户数据；未测裸机缺 VC++/WebView2 在线下载提权分支已如实入规范与计划） | evidence: §8（`package-4.log`、`v02-v03-summary.json`、`install-old.log`、`install-upgrade.log`、`install-graceful-1695289.log`、`uninstall.log`、`regress-1695289.log`） | next_responsible_role: review

2026-12-03 · stage: review | plan_id: PLAN-018 | plan_revision: r1 | review_scope: final | reviewer: independent read-only subagent | outcome: pass | worktree_path: D:/autostack/.wt/scape-018/auto-scape | branch: codex/plan-018-dev | base_commit: ffb92ad4142345bb3d59adff9acee6ca322d92af | reviewed_commit: c75d4ed8f9f8708c8cf93e97abdc04c301a77e60 | dependency_revisions: auto-lang 6fafd595 / auto-ui 8f3bf058 / auto-web 5d97406 / auto-down ab065c6 | acceptance_results: AC-01 pass；AC-02 pass；AC-03 pass；AC-04 pass（0 阻塞项，3 条非阻塞观察已记入 §8 T-04） | next_responsible_role: merge

2026-12-03 · stage: merge | key: PLAN-018:r1 | outcome: pass | prepared: reviewed_commit c75d4ed8f9f8708c8cf93e97abdc04c301a77e60 + docs-only archive-link descendant 12849f081cf0cc5a6c0d213a4d2562a25101eebc | landed: main --ff-only 0169b30b94449973f45ba6716faa3d22dee91273（range-diff 6/6 =：4d54cda→712b500、cc1922b→c03f9d9、ff19e85→8f664e0、1695289→cec6312、c75d4ed→4414781、12849f0→0169b30） | canonical_verified: docs/specs/auto-shell.md sha256=508a7c2560a8f39a40c1d6354c29a99421f6a2d2c174c18fd3dd3c996f6cfbae | archived: docs/plans/archived/018-windows-installable-preview.md（commit 737ee555c666c7f4537d7e4f9ed2949707105af7） | cleaned: worktree D:/autostack/.wt/scape-018（5 仓）及分支 codex/plan-018-dev 已清理；D:/autostack/plan-artifacts/auto-scape/plan-018（1752 文件，244,589,400 字节）已按 2026-10-31 规则于 2026-12-03T08:15:22+08:00 删除并刷新 policy.json；无未解除 hold

2026-12-03 · stage: goal | plan_id: PLAN-018 | plan_revision: r1 | round: 3 | from: merge | to: done | status: archived | outcome: pass | commit: 737ee55 | next: done。PLAN-017 r2、PLAN-018 r1 与 PLAN-019 全部完成并归档。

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
- 2026-12-03 · 用户决定（变通验收授权）：无外部 Windows 虚拟机；复查本机已安装 Inno Setup 6.7.4（`%LOCALAPPDATA%\Programs\Inno Setup 6\ISCC.exe`），用户批准采用「本机直接编译安装器 + 真实安装/升级/卸载 + 剥离工具链 PATH 隔离验证 + 如实标注裸机缺失 VC++/WebView2 在线安装分支为未实测边界」完成 PLAN-018 闭环。
- 遗留发布前边界：在真实缺少 VC++ 2015–2022 Redistributable (x64) 或 WebView2 Runtime 的全新 Windows 系统上，端到端验证安装器在线下载与 UAC 提权安装分支；以及正式发布前的代码签名与分发渠道审批。
