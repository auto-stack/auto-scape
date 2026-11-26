---
plan_id: PLAN-002
status: archived
feature_name: 浏览器页签与导航工具栏布局
author: [Codex]
created_at: 2026-11-26
updated_at: 2026-11-26
plan_revision: 1
current_step: 4
total_steps: 4
supersedes_spec_components: [docs/specs/auto-shell.md]
new_spec_components: []
touched_goals: []
affects: [autoscape]
---

# [PLAN-002] 浏览器页签与导航工具栏布局

## 0. 变更摘要

按用户给出的参考图调整 AutoScape 默认浏览器外壳的顶部布局。界面采用 AutoScape 的主题色和原生控件。

## 1. 目标

页签位于窗口内容区第一行。第二行由左侧导航图标、中间地址栏和右侧工具栏组成。右端三点按钮展开纵向菜单，原有页签、导航和收藏动作可从新布局访问。

## 2. 架构方案

在 `src/front/app.at` 更新布局与动作绑定，`src/auto_shell.rs` 按实际布局需求消费现有原生视图和主题接口。浏览器会话仍由 `AutoscapeHost` 管理。

## 3. 技术栈

AutoScape 默认 `.at` 外壳、ACE AV、AGE/AutoUI 原生渲染。工作树 `D:/autostack/.wt/scape-002/auto-scape`，依赖沿 `upstreams.json` 固定版本。核 Windows 真窗和原生外壳定向回归。

## 4. 需求分析与背景调查

用户授权实现所列四项调整。AutoScape PLAN-001 已归档，默认 `.at` 外壳是本次改动入口。图片用作操作布局参考。当前产品合同见 [外壳规范](../../specs/auto-shell.md)。

## 5. 详细设计

- 第一行呈现主题页签及紧凑的关闭、新建控件，当前页与非当前页有可辨颜色。
- 第二行由后退、前进、刷新/停止图标、可伸缩地址框、收藏工具及右端三点菜单组成。三点菜单按纵向排列，选择动作后收起。
- 菜单动作沿现有宿主路径派发。常规及窄窗均能访问菜单和导航。主题表面与相应前景成对使用，保证地址、标签和状态可读。

### 规范增量

| Delta | 操作 | 目标 | 行为 |
|---|---|---|---|
| SD-01 | 更新 | `docs/specs/auto-shell.md` | 记录第一行页签、第二行导航与工具、右端三点菜单及主题适配。 |

## 6. 测试设计

以已有 `autoscape_auto_shell` 验收目标核页面位置与动作绑定。真窗检查主题可读性、右侧菜单展开、选项生效、窄窗及地址提交。执行结果与观察范围写入 §9。

## 7. 验收标准

- AC-01 work。页签第一行，地址及左右工具第二行，正常和窄窗可操作，主题前景可读。
- AC-02 work。右端三点打开纵向菜单，动作经真实 `.at` 发送并保持原导航、页签与收藏行为。
- AC-03 review。核实现、受影响回归和窗口证据，核 SD-01。
- AC-04 merge。将经审实现和规范落入 AutoScape 本地分支，记录归档结果。

## 8. 执行步骤

- [x] T-01 实现顶部布局及主题样式
  - owner_stage: work。AC-01、AC-02。
- [x] T-02 验收布局、菜单和原生交互
  - owner_stage: work。依赖 T-01。AC-01、AC-02。
- [x] T-03 复审核对冻结实现与规范
  - owner_stage: review。依赖 T-02。AC-03。
- [x] T-04 落地并归档
  - owner_stage: merge。依赖 T-03。AC-04。

## 9. 复审记录

2026-11-26 · stage: new · r1 · outcome: pass · 用户已授权实施顶部布局调整。

2026-11-26 · stage: work · r1 · `b1bd1d2a9232653edccb836e8a6ca7bde67a7f58`。

- Windows 锁定构建 `cargo build --offline --locked -j 4` exit 0。定向 `cargo test --offline --locked -j 4 --test autoscape_auto_shell -- --test-threads=1` 在预构建 ui980 后通过 10/10，38.12s。显式打开 `AUTO_UI_ASE_M0_E2E=1` 与 `AUTO_DESKTOP_E2E=1`，含常规、窄窗及实际 AutoOS broker 验收，日志 SHA-256 `da1ae753d5e079507d6ab85340d396e768af3c8823f2d8be43f000d3fe9c9537`。
- 1180 DIP 真窗浅色和深色分别核了页签、地址和右侧浮层。选择第一项后共 3 页签，菜单收起，进程正常退出。两张已提交状态报告 SHA-256 分别为 `93f79321ec9cc06c4f2f2728ed33e0150c5f376e8db074fd503637ec2e6bbdf2`、`81c3abc503f53272ada07bb0f54d3ab0359ebe55eedeB7ab5b146de471e5a79e`。首轮发现活动按钮的旧 Accent 前景无法辨认，换用主色与配套前景后复验。探针模拟点击有未送达的试次，未将这些试次计为通过。
- 520 DIP 真窗通过 Computer Use 直接点击三点按钮和「新建页签」。画面验证第一页签行、第二行导航地址及工具列，菜单呈纵向浮层。点击菜单项后 2→3 页签且菜单收起。

2026-11-26 · stage: review · r1 · outcome: pass · reviewed_commit `b1bd1d2a9232653edccb836e8a6ca7bde67a7f58`。实施会话内按实际 diff、状态证据与独立窗口操作核验。AC-01、AC-02 通过，检查 SD-01 规则及未改动的依赖锁。现有上游告警保留，无 AutoScape 新告警。next: merge。

2026-11-26 · stage: merge · r1 · outcome: delivered。经审 `b1bd1d2` 已快进到本地 `main`。主检出通过 `scripts/build-auto-os.ps1 -MirrorRoot D:/autostack -Offline` 物化固定依赖并锁定构建（Cargo 5m07s），生成 `D:/autostack/auto-scape/target/debug/auto-scape.exe`，SHA-256 `d4a758a1c5cab1846db84902465001dd01455c95baba1005fc73652756650e65`。装配版本用 `--script 2:newtab --min-frames 12 --exit-on-script` 启动真实窗口，`.at` 外壳 14 帧、2 页签、退出和清理成功。ACK SD-01 落于 `docs/specs/auto-shell.md`，计划归档。正常启动所需的固定源码留在主检出程序的 `target/auto-os/33f508782bb0/`。

收尾核验通过。5 个专属及依赖工作树均通过 reparse point 扫描，已移除工作树、开发分支及空组目录。验收原件目录 `D:/autostack/plan-artifacts/auto-scape/plan-002/` 共 56 个文件、18,759,291 字节，应用进程已退出，终端策略拒绝递归删除，登记为暂留。证据已折叠至本计划，可由 AutoScape 维护者清理该专属目录。

## 10. 待澄清事项

浅色与深色主题随冻结原生渲染入口核验。具体控件实现由工作阶段依实测结果确定。
