# PLAN-051: ZeroOmega APE Plugin (Complete Replica)

- **Status**: Completed & Archived
- **Design**: [Design 36](../../design/autoscape/36-daily-ux-polish-and-zeroomega-proxy.md)
- **Branch**: `plan-051` (`D:\autostack\.worktree-plan-051`)
- **Base**: `379a6fc` (`main`)

## Scope (Issue #6b)

1. Extend `src/proxy_manager.rs` with `ProxyConfig::PacScript { script, label }` (validated, served by `LocalPacServer`, `--proxy-pac-url`).
2. Add `src/zero_omega.rs`: full ZeroOmega engine replicating [ZeroOmega](https://github.com/zero-peak/ZeroOmega):
   - 7 profile types: `DirectProfile`, `SystemProfile`, `FixedProfile` (per-protocol HTTP/HTTPS/FTP/fallback + bypassList), `PacProfile`, `SwitchProfile`, `RuleListProfile` (AutoProxy/GFWList plaintext + Base64 + `@@` whitelist), `VirtualProfile`.
   - 6 condition types: `HostWildcardCondition`, `HostRegexCondition`, `UrlWildcardCondition`, `UrlRegexCondition`, `BypassCondition`, `FalseCondition`.
   - Safe cycle-guarded URL match tester (`resolve_url`) & complete JS-escaped `FindProxyForURL` PAC compiler.
   - Standard ZeroOmega `.bak` (`schemaVersion: 2`) JSON import & export.
3. Add official APE plugin package under `plugins/zero-omega/` (`schema: "ape.plugin/v2"`, `id: "autoscape.zero-omega"`, `permissions: ["browser.proxy"]`).
4. Wire `AutoscapeHost` (`browser.proxy.omega` action gated by `CAP_BROWSER_PROXY`, auto-revert on revoke/uninstall), `.at` UI controls in Proxy panel, and MCP tool #53 `zero_omega_manage`.

## Verification

- `cargo test --quiet --lib`
- `cargo test --quiet --test autoscape_plan051_zero_omega_ape_plugin`
- Regressions: `plan050`, `autoscape_ape_proxy_phase2`, `plan049`
- `cargo build --bin auto-scape` (0 warnings in `auto-scape`)

## Final Verification Results

- `cargo test --quiet --lib`: 65 passed, 0 failed (0.42s)
- `cargo test --quiet --test autoscape_plan051_zero_omega_ape_plugin`: 3 passed, 0 failed (25.45s)
- `cargo test --quiet --test autoscape_plan050_builtin_proxy_https_socks5_and_toggle`: 2 passed, 0 failed (25.46s)
- `cargo test --quiet --test autoscape_ape_proxy_phase2`: 4 passed, 0 failed (14.51s)
- `cargo test --quiet --test autoscape_plan049_daily_ux_polish_icon_tabs_loading`: 4 passed, 0 failed (46.44s)
- `cargo build --bin auto-scape`: exit 0 (2.40s, 0 warnings in `auto-scape`)
- Bonus security fix: `AutoscapeApeHost::has_capability` (`src/ape_host.rs`) now requires `cat.is_authorized(plugin_id) == Some(true)` so revoked plugins cannot retain capabilities.
