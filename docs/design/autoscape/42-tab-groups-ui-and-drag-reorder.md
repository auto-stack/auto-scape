# Design 42: Chrome-Style Tab Groups UI & Drag-to-Reorder

- **Plan**: PLAN-078
- **Status**: Implementing

## 1. Goals & Constraints
- Promote AutoScape's existing `TabGroup` and `move_tab` backend primitives into a complete Chrome-style Tab Groups UI and interactive drag-to-reorder workflow.
- Zero new Cargo dependencies; MCP tool count strictly unchanged at **53**.
- Preserve all existing `.at` tab strip invariants (`autoscape_auto_shell.rs` and `autoscape_plan055_tab_hover_highlight.rs`):
  - Ungrouped tabs remain direct `row` children of the tab strip with exact `row_style`.
  - Group header pills are `button` elements (not `row`), emitted only when `tab.is_group_first` is true.
  - Group pills include `[{group_name}]` (e.g., `▾ [Research]` / `▸ [Research] · 2`).
  - Title buttons stay `bg-transparent` without `rounded` or `hover:bg-*`; close buttons keep `rounded-full`.
- Use only `auto-ui-runtime` `Style::parse_reported`-supported tokens (`border border-{color}-500`, `bg-{color}-500/15`, `bg-{color}-500`, `text-{color}-700`). Never use `border-b-*` or `border-l-{color}`.

## 2. TabGroup Palette & Host Invariants
- 8 curated colors (`TAB_GROUP_COLORS`): `indigo`, `blue`, `emerald`, `amber`, `rose`, `purple`, `cyan`, `slate`.
- `normalize_tab_group_color` normalizes case-insensitively with `"indigo"` fallback; `next_tab_group_color` cycles across new groups.
- **Contiguous layout**: Assigning a tab to an existing group relocates it adjacent to the rightmost member of that group while preserving active tab identity.
- **Pinned/grouped exclusivity**: Pinning a tab clears its `group_id`; grouping a pinned tab unpins it first.
- **Auto-prune & auto-expand**: Empty groups are pruned automatically on close/ungroup/pin/reassign (closing the editor popover if it targeted that group). Selecting a tab inside a collapsed group auto-expands the group.

## 3. Live Drag-to-Reorder State Machine
- Host state: `dragging_tab_id`, `drag_origin_index`, `drag_origin_group_id`.
- `start_tab_drag(index)`: validates index, closes tab menu/editor, records origin index & group.
- `hover_tab_drag(target_index)`: moves dragged tab to `target_index` respecting pinned partition clamping. For unpinned targets: hovering onto a grouped tab adopts that group; hovering onto an ungrouped tab clears `group_id` if the old group still has other members (single-tab groups travel with their tab).
- `finish_tab_drag()`: clears drag state and writes a session checkpoint.
- `cancel_tab_drag()` (triggered by `Escape`): restores origin index and `group_id`, clears drag state.

## 4. Event Projection & Popovers
- `project_auto_view` in `src/auto_shell.rs`:
  - `button`: maps `oncontextmenu` / `onrightclick` to `View::Button { on_right_click }`.
  - `mouse-area`: maps `onmousedown` (fallback `onclick`) to `on_click`, `onmouseup` to `on_release`, and `oncontextmenu` to `on_context_menu`.
  - `row`: when pointer events (`onmousedown`, `onmouseenter`, `onmouseleave`, `onmouseup`, `oncontextmenu`) are present, wraps `View::Row` in `View::MouseArea`.
- **Tab Context Menu** (`tab_menu_open`) & **Tab Group Editor** (`group_editor_open`):
  - Rendered as top-left floating popovers next to Tab Search.
  - Gated in `handle_escape_overlay()`, `has_desktop_blocking_overlay()`, and `modal_overlay_open` for proper WebView2 layering.

## 5. Session Persistence & Tab Search
- Keeps `SESSION_SCHEMA_VERSION = 1` with backward-compatible serde defaults:
  - `SavedTab`: `pinned: bool`, `group_id: Option<String>`.
  - `SessionSnapshot`: `tab_groups: Vec<TabGroup>`.
- On restore, restores `tab_groups`, advances `next_group_id` past max numeric `grp-N`, applies `pinned`/`group_id`, and prunes orphaned groups.
- `tab_search_open_tabs` displays `[group_name] title` and matches queries against group names.
