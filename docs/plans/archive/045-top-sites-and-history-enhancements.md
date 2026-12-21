# PLAN-045: Chrome 风格首页常用网站（Top Sites）、收藏快捷区与历史分组/按时间段清除

> 状态：done · 工作树：`D:\autostack\.worktree-plan-045` (`plan-045`)

## 目标

1. **`src/history_store.rs`**：
   - `HistoryClearRange`（`LastHour` / `Last24Hours` / `Last7Days` / `AllTime`）与 `HistoryData::clear_range`；
   - `HistoryDateBucket`（`今天` / `昨天` / `过去 7 天` / `更早`）、`classify_date_bucket` 与 `format_visited_with_bucket`；
   - `PinnedShortcut`、`TopSitesPrefs`、`TopSiteEntry`、`TopSitesStore`（原子写 `<config_root>/top-sites.json`）与 `HistoryData::compute_top_sites`（基于 `1 / (1 + age_days / 7)` 时间衰减 frecency 聚合，排除内部页与已隐藏地址，置顶优先）。
2. **`src/browser_shell.rs`**：
   - 挂载 `top_sites_store` 与 `top_sites_prefs`；
   - 暴露 `top_sites`、`top_sites_at`、`pin_top_site`、`unpin_top_site`、`dismiss_top_site`、`restore_dismissed_top_sites`、`dismissed_top_sites_count`、`history_clear_range`、`history_clear_range_at`、`history_grouped_buckets`、`history_push_record_for_test`。
3. **`src/front/{types,app}.at` + `src/auto_shell.rs`**：
   - 保持既有 `Sync*`/`Push*` 参数个数不变，新增 `TopSiteItem` 与 `ClearTopSites` / `PushTopSite` / `TopSitePin` / `TopSiteUnpin` / `TopSiteDismiss` / `TopSiteRestoreHidden` / `HistoryClearRange` / `SyncTopSitesMeta`；
   - 首页（`show_gallery`）新增“常用网站”快捷卡片区（支持打开、访问次数、置顶/取消置顶、隐藏与恢复隐藏）和“收藏快捷”入口；
   - 历史页（`show_history`）新增“清 1 小时 / 清 24 小时 / 清 7 天”按钮、日期分组前缀（`今天 · YYYY-MM-DD HH:MM`）及“最常访问”快捷栏。
4. **`src/mcp_server.rs`**：
   - 新增 `history_query` 与 `top_sites_manage`（总计 **48** 个 MCP 工具），将 `plan044` 断言从 `== 46` 更新为 `>= 46`。

## 验收清单

- [x] `history_store.rs` 单元测试覆盖 frecency 排序、置顶/隐藏/内部 URL 过滤、`clear_range` 与日期分桶。
- [x] `top-sites.json` 置顶/隐藏/恢复在重启 `AutoscapeHost::with_roots` 后持久保留。
- [x] `history_clear_range_at` 精确清除指定时间窗并刷新视图，`history_grouped_buckets` 正确分组。
- [x] `.at` 运行时可同步 `top_sites` 并派发 `TopSitePin` / `TopSiteDismiss` / `TopSiteRestoreHidden` / `HistoryClearRange`。
- [x] MCP `tools/list` 返回 48 个工具且新增两工具可执行；`lib`、`plan045`、`plan044`、`plan025`、`plan010` 与 `bin` 全绿（0 warnings in `auto-scape`）。

## 验证结果

- `cargo test --quiet --lib`: **61 passed, 0 failed** (0.44s, 0 warnings in `auto-scape`)
- `cargo test --quiet --test autoscape_plan045_top_sites_and_history_enhancements`: **2 passed, 0 failed** (31.65s)
- `cargo test --quiet --test autoscape_plan044_autolens_and_hybrid_memory`: **2 passed, 0 failed** (0.02s)
- `cargo test --quiet --test autoscape_plan025_daily_browsing`: **5 passed, 0 failed** (47.69s)
- `cargo test --quiet --test autoscape_plan010_omnibox_and_tabs`: **3 passed, 0 failed** (59.80s)
- `cargo build --bin auto-scape`: exit 0, **0 warnings in `auto-scape`**
- 已更新 `docs/design/strategy/ase-m0-delivery-roadmap.md` 至 `r29` 及 `docs/plans/.next-id` 至 `046`。
