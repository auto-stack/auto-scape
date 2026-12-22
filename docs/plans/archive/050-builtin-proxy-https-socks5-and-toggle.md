# PLAN-050: Complete Built-in Proxy (HTTPS→SOCKS5 & Master Toggle)

- **Status**: Completed & Archived
- **Design**: [Design 36](../../design/autoscape/36-daily-ux-polish-and-zeroomega-proxy.md)
- **Branch**: `plan-050` (`D:\autostack\.worktree-plan-050`)
- **Base**: `87ab84f` (`main`)

## Scope (Issue #6a)

1. Extend `ProxyScheme` with `Https` and `Socks4`; add `ProxyConfig::ProtocolMap { http, https, fallback, bypass_list }` emitting Chromium/WebView2 `--proxy-server=https=socks5://host:port;...` and matching `reqwest_proxy_url()`.
2. Add persisted `enabled: bool` master switch (default `true`, backward compatible with old `proxy.json`) keeping the configured policy intact when toggled OFF.
3. Add `proxy_badge` / `ToggleProxyEnabled` / `HTTPS 走 SOCKS5` controls in status bar and proxy panel (`src/front/app.at` + `src/auto_shell.rs`, zero changes to existing message arities).
4. Add MCP tool #52 `proxy_manage`.

## Verification

- `cargo test --quiet --lib`
- `cargo test --quiet --test autoscape_plan050_builtin_proxy_https_socks5_and_toggle`
- Regressions: `autoscape_ape_proxy_phase2`, `plan049`, `plan048`
- `cargo build --bin auto-scape` (0 warnings in `auto-scape`)

## Final Verification Results

- `cargo test --quiet --lib`: 63 passed, 0 failed (0.43s)
- `cargo test --quiet --test autoscape_plan050_builtin_proxy_https_socks5_and_toggle`: 2 passed, 0 failed (85.77s)
- `cargo test --quiet --test autoscape_ape_proxy_phase2`: 4 passed, 0 failed (16.84s)
- `cargo test --quiet --test autoscape_plan049_daily_ux_polish_icon_tabs_loading`: 4 passed, 0 failed (71.31s)
- `cargo test --quiet --test autoscape_plan048_live_web_page_loops`: 4 passed, 0 failed (52.00s)
- `cargo build --bin auto-scape`: exit 0 (1.41s, 0 warnings in `auto-scape`)
