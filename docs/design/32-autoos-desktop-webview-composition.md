# Design 32: AutoOS 虚拟桌面 WebView 同窗合成架构

> 状态：approved（2026-12-24 用户确认双阶段方案与直接推进顺序）
> 关联历史：[PLAN-005](../plans/archived/005-autoos-webview-composition-feasibility.md)、[AutoOS PLAN-075](../../../auto-os/docs/plans/archive/075-ace-age-single-window-desktop-composition.md)

## 1. 背景与前置变化

`PLAN-005`（2026-11-27 归档）实测 `ui-desktop` 当时尚无共享单窗合成器（`PLAN-075` 阻塞于草案），因此记录了 `G-01`..`G-05` 缺口并把 `auto-scape --render-mode=desktop` 锁定在 `desktop_composition_seam_missing`。

`AutoOS PLAN-075` 已于 2026-12-13 交付归档，`ui-desktop`（`desktop_host.rs` + `desktop_rq.rs`）已具备：
- 单一桌面 OS 主窗与共享 `wgpu` 设备/队列/输出。
- `VirtualWindow` 槽位、`visible_parts` 不透明矩形遮挡裁剪与 `DisplayList v2` 重放。
- `bm_shm` 独立位图共享内存环与 `media_poster` 预算豁免通道。
- `SetCursor` 光标同步与 `win_ime` Win32 IMM 桥接（仅 `rqhost.rs` 接入，`desktop_host.rs` 尚未接入）。

剩余 4 个跨仓最小缺口：
1. `auto-ui` 协议缺少窗口可见性下行（`Visibility`）与 HiDPI 缩放比下行（`ScaleChanged`）。
2. `auto-ui` `desktop_host.rs` 未把子进程上报的 `ime_applied` 接到 `win_ime`，`bm_shm` 在放大窗口/升 DPI 时缺少动态重分配，流式外部帧缺少稳定原位槽（`live-surface://<key>`）。
3. `auto-scape` 在 `desktop_mode` 下仍硬编码拒绝创建 WebView2，且未消费 `AUTO_OS_RQ_ENDPOINT` / `AUTO_OS_RQ_ROUTE`。
4. `auto-os` 中 `apps.manifest` 将 `auto-scape` 标记为 `launch: "native"`，需打通 `ui-desktop` 对 `auto-scape` 共享虚拟窗口的启动接入。

## 2. 双阶段技术路线

### Phase 1（本轮交付：跨 3 仓打通真网页同窗交互）

采用 **离屏 WebView2 + `bm_shm` 流式帧 + CDP 输入合成** 路径：

```text
auto-scape (无可见顶层 HWND, 离屏 WebView2)
  ├─ CDP Page.startScreencast / Page.captureScreenshot
  │    └─> media_poster::publish_encoded("live:...")
  ├─ AutoUI View: Image("live-surface://live:...")
  │    └─> HeadlessFrameSource 稳定原位位图槽 (live-<sanitized>)
  │         └─> bm_shm + BitmapReady -> DisplayList v2
  ├─ Component Desktop Hooks
  │    ├─ on_desktop_raw_input  -> CDP Input.dispatchMouseEvent / dispatchKeyEvent / imeSetComposition / insertText
  │    ├─ on_desktop_visibility -> 暂停/恢复 screencast 与帧上传
  │    ├─ on_desktop_scale      -> 同步逻辑视口/DPI 与 screenshot 缩放
  │    └─ desktop_ime_request   -> 宿主 win_ime IMM 候选窗定位与组合串上行
  └─ ui-desktop (auto-os + auto-ui)
       ├─ 单一 wgpu 输出同帧合成网页像素与 AutoScape 菜单/弹窗（零 Win32 airspace）
       ├─ visible_parts 遮挡裁剪 + 全遮挡/最小化 Visibility(false)
       ├─ ScaleChanged + bm_shm 动态扩容
       └─ 桌面主窗 win_ime -> ControlMsg/InputMsg IME 上行
```

### Phase 2（后续可选升级：DXGI GPU 零拷贝）

在 Phase 1 冻结的外部表面身份、可见性、DPI、原始输入与 IME 契约上，可将传输介质平滑升级为 **DXGI Shared Handle 跨进程 GPU 纹理导入**（`iced_wgpu` 外部纹理节点 + WebView2 DComp/WGC），无需更改 `auto-scape` 壳层语义与 `auto-os` 会话契约。

## 3. 分仓 Plan 切分

| 波次 | 仓库 | Plan ID | 核心交付 |
|---|---|---|---|
| Wave 1 | `auto-ui` | `PLAN-289` | `ControlMsg::Visibility`(21)、`ControlMsg::ScaleChanged`(22)、`bm_shm` 动态扩容、`live-surface://` 稳定原位流式通道、`Component` 桌面 hooks、`desktop_host.rs` `win_ime` IMM 桥接 |
| Wave 2 | `auto-scape` | `PLAN-062` | 离屏 WebView2（零可见顶层 HWND）、CDP screencast/screenshot + 输入/IME 合成、`live-surface://` outlet 同窗渲染、`AUTO_OS_RQ_ENDPOINT`/`AUTO_OS_RQ_ROUTE` 启动接入 |
| Wave 3 | `auto-os` | `PLAN-113` | `ui-desktop` 对 `launch: "native"` `auto-scape` 的共享虚拟窗派发接入与真实桌面端到端验收 |

## 4. 关键不变量与边界

- **向后兼容**：新增 `ControlMsg::Visibility`（tag 21）与 `ControlMsg::ScaleChanged`（tag 22）均为追加式且受可选能力位 `window/visibility/1`、`window/scale/1` 门控；旧客户端永不收到未知帧。
- **零 Win32 airspace**：虚拟桌面模式下 `auto-scape` 及其 WebView2 宿主窗口保持 `SW_HIDE`/零可见顶层 HWND，菜单、弹窗、下拉面板全部在同一 `DisplayList v2` 帧内合成。
- **既存测试兼容**：稳定原位槽位路径仅作用于 `live:` 前缀键，既有 `media_poster`（`rq-img-*`）测试语义保持不变。
- **独立窗回退保留**：`auto-scape --render-mode=independent` 保持原样可用。
- **按仓隔离**：每仓在独立兄弟 worktree 中实施、验证、独立复审并 `--ff-only` 合并；不触碰各仓预存未跟踪/无关修改。
