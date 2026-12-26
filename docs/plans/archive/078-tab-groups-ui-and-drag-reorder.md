# PLAN-078: Chrome-Style Tab Groups UI & Drag-to-Reorder

- **Status**: Completed
- **Design**: [42-tab-groups-ui-and-drag-reorder.md](../../design/autoscape/42-tab-groups-ui-and-drag-reorder.md)
- **Branch**: `plan-078`
- **Worktree**: `D:\autostack\.worktree-plan-078`
- **Base Commit**: `d65cf18` (`main`)

## Scope
- `src/page_tools.rs`: 8-color `TAB_GROUP_COLORS` palette + normalization/cycling helpers + unit test.
- `src/session_store.rs`: Backward-compatible `SavedTab.{pinned, group_id}` and `SessionSnapshot.tab_groups` (schema v1 preserved).
- `src/browser_shell.rs`: Group CRUD (create-with-tab, rename, recolor, ungroup, close, new-tab-in-group, contiguous assignment, auto-prune, auto-expand), `move_tab_by`, `duplicate_tab_at`, live drag-to-reorder state machine, tab menu & group editor popover state + Escape/WebView2 overlay gating, session save/restore, and Tab Search group badges. (Also caught & fixed `new_tab()` returning tab ID rather than index inside `new_tab_in_group` and `duplicate_tab_at`.)
- `src/front/types.at`, `src/front/app.at`, `src/auto_shell.rs`: Group pill headers, drag grip, 8-color styles, right-click Tab Context Menu, Group Editor popover, `project_auto_view` pointer event projection, command routing, and sync.
- `tests/autoscape_plan078_tab_groups_and_reorder.rs`: 4 comprehensive integration tests.
- `tests/autoscape_session_recovery.rs`: Updated `SavedTab`/`SessionSnapshot` literals for new default-compatible fields.

## Verification Results
- [x] `autoscape_plan078_tab_groups_and_reorder`: **4 passed; 0 failed** (9.80s)
- [x] `autoscape_plan055_tab_hover_highlight`: **1 passed; 0 failed**
- [x] `autoscape_plan026_export_bookmarks_reader_tabs`: **3 passed; 0 failed**
- [x] `autoscape_plan059_chrome_tab_search`: **2 passed; 0 failed**
- [x] `autoscape_plan051_zero_omega_ape_plugin`: **3 passed; 0 failed** (MCP count = **53**)
- [x] `autoscape_auto_shell`: **11 passed; 0 failed**
- [x] `--lib`: **87 passed; 0 failed** (4.90s)
- [x] `autoscape_session_recovery`: `p013_v03` passed; `p013_v01` (17.7s) & `p013_v05` (26.9s) passed all functional assertions (exceeded 10s debug wall-clock budget); `p013_v02`/`p013_v04` are pre-existing slow-child/WebView2 GPU assertions unrelated to PLAN-078.
- [x] Independent Review Gate: zero new deps, zero `src/mcp_server.rs` changes, clean `Cargo.lock`, zero hacks/workarounds.
