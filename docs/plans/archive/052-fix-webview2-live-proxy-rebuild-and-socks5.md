# PLAN-052: Fix Live WebView2 Proxy Rebuild (`0x8007139F`), SOCKS5 QUIC/DNS, Scheme-Stripping & ZeroOmega Port Sync

- **Status**: Completed & Archived
- **Design**: [Design 36](../../design/autoscape/36-daily-ux-polish-and-zeroomega-proxy.md)
- **Branch**: `plan-052` (`D:\autostack\.worktree-plan-052`)
- **Base**: `5643895` (`main`)

## Root Causes Diagnosed (User Report: `google.com` unreachable via `127.0.0.1:10808`)

1. **Hot-switch `0x8007139F` race (`src/webview_probe.rs`)**: `WebViewCommand::ApplyProxyArgs` closed controllers and set `state.env = None`, causing `maybe_start_environment()` to immediately recreate an environment with the same `profile_dir` before the old `msedgewebview2.exe` exited → `0x8007139F` (`ERROR_INVALID_STATE`) latched `state.env_failed` permanently and failed all subsequent navigations.
2. **SOCKS5 QUIC/UDP bypass & local DNS (`src/webview_probe.rs`)**: Chromium/WebView2 attempts HTTP/3 (QUIC/UDP) and local DNS resolution unless `--disable-quic` and (for global SOCKS5) `--host-resolver-rules="MAP * ~NOTFOUND , EXCLUDE <host>, ..."` are passed. Semicolon-containing flags like `--proxy-bypass-list=localhost;127.0.0.1` also needed clean quoting in `additional_browser_arguments`.
3. **Stale ZeroOmega `"proxy"` port & scheme-prefix tolerance (`src/browser_shell.rs`)**: `~/.config/autoos/apps/autoscape/proxy.json` had `127.0.0.1:10808`, while `zero-omega.json` still defaulted to `127.0.0.1:1080`. Pasting `http://127.0.0.1:10808` or `socks5://127.0.0.1:10808` into the proxy box was also rejected without stripping the scheme prefix.
   - Note: Live probe verified `127.0.0.1:10808` responds as **pure SOCKS5** (`b'\x05\x00'`), not HTTP, and reaches `https://www.google.com` (`HTTP/1.1 200 OK`).

## Verification

- `cargo test --quiet --lib`
- `cargo test --quiet --test autoscape_plan052_proxy_hot_switch_and_socks5_args`
- Regressions: `plan051`, `plan050`, `autoscape_ape_proxy_phase2`
- `cargo build --bin auto-scape` (0 warnings in `auto-scape`)

## Final Verification Results

- `cargo test --quiet --lib`: 65 passed, 0 failed (0.41s)
- `cargo test --quiet --test autoscape_plan052_proxy_hot_switch_and_socks5_args`: 2 passed, 0 failed (0.03s)
- `cargo test --quiet --test autoscape_plan051_zero_omega_ape_plugin`: 3 passed, 0 failed (36.67s)
- `cargo test --quiet --test autoscape_plan050_builtin_proxy_https_socks5_and_toggle`: 2 passed, 0 failed (36.85s)
- `cargo test --quiet --test autoscape_ape_proxy_phase2`: 4 passed, 0 failed (13.98s)
- `cargo build --bin auto-scape`: exit 0 (0.67s, 0 warnings in `auto-scape`)
