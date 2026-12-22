# PLAN-055: Whole-Tab Pill Hover Highlight (Remove Nested Inner Box)

- **Status**: Completed & Archived
- **Date**: 2026-12-22
- **Branch**: `plan-055` (worktree `D:\autostack\.worktree-plan-055`)
- **Base**: `dc64fb3` (`main`)

## Problem Statement

In Region 1 (tab strip) of `src/front/app.at`:
- Active tab outer `row` had `bg-indigo-100 dark:bg-indigo-900` with no `hover:` class, while its inner title `button` had `h-6 ... rounded bg-transparent ... hover:bg-indigo-50 dark:hover:bg-indigo-800`. Hovering rendered a smaller rounded box nested inside the outer tab pill.
- Inactive tab outer `row` had `bg-transparent` with no `hover:` class, while its inner title `button` had `hover:bg-background`, highlighting only the text fragment rather than the entire tab pill (including `×`).
- `auto-ui-compiler`'s `Style::parse` splits only a single `:` prefix, leaving `dark:hover:bg-*` unmapped.

## Scope & Changes

1. **`src/front/app.at` (lines 404–414)**:
   - Move hover background highlight from inner title `button` to outer tab `row` (`hover:bg-primary/25` for active, `hover:bg-background` for inactive), leveraging `HoverArea` support in `auto-ui-runtime`'s Iced `AbstractView::Row` renderer.
   - Switch active tab background to semantic alpha token `bg-primary/15` so both light and dark modes stay consistent without unmapped `dark:hover:*` classes.
   - Expand inner title `button` hit height to `h-8 py-0`, keep `bg-transparent`, remove `rounded` and `hover:bg-*` to eliminate nested boxes.
   - Update active close `×` `button` hover to `hover:bg-primary/20` (valid single-prefix semantic token).
2. **`tests/autoscape_plan055_tab_hover_highlight.rs`**:
   - Assert Region 1 contains active and inactive tab `row`s whose `style` carries `hover:bg-` and parses via `Style::parse_reported` with zero unmapped tokens and `Variant::Hover`.
   - Assert title `button`s (`SelectTab`) have `bg-transparent`, no `hover:bg-`, no `rounded`, and zero unmapped tokens.
   - Assert close `button`s (`CloseTab`) have `rounded-full` and zero unmapped tokens.

## Verification Checklist

- [x] `cargo test --quiet --lib`
- [x] `cargo test --quiet --test autoscape_plan055_tab_hover_highlight`
- [x] `cargo test --quiet --test autoscape_plan049_daily_ux_polish_icon_tabs_loading`
- [x] `cargo test --quiet --test autoscape_plan010_omnibox_and_tabs`
- [x] `cargo build --bin auto-scape` (0 warnings in `auto-scape`)

## Final Verification Results

- `cargo test --quiet --lib`: 65 passed; 0 failed (0.42s)
- `cargo test --quiet --test autoscape_plan055_tab_hover_highlight`: 1 passed; 0 failed (20.87s)
- `cargo test --quiet --test autoscape_plan049_daily_ux_polish_icon_tabs_loading`: 4 passed; 0 failed (23.22s)
- `cargo test --quiet --test autoscape_plan010_omnibox_and_tabs`: 3 passed; 0 failed (30.98s)
- `cargo build --bin auto-scape`: exit 0 (0.83s, 0 warnings in `auto-scape`)
- Note: First test run hit a transient `sccache` failure (`Failed to read response header`); re-run with `RUSTC_WRAPPER=""` passed cleanly.
