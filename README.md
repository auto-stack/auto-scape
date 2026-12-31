# AutoScape

AutoScape is the native browser application for the Auto Scape Engine (ASE). This Windows source build opens the seven-region browser with the native Gallery, including Counter, Clock, and the original 013 Todo. It supports local `app://` navigation and read-only AutoWeb over HTTPS.

## Build and run on Windows

Use Git, PowerShell 7, and Rust with the Windows MSVC toolchain. Clone into a parent directory reserved for this application's pinned source checkouts. From the application checkout, run:

```powershell
pwsh -NoProfile -File scripts/setup-upstreams.ps1
cargo build --locked
cargo run --locked
```

Keep the matching AutoGet checkout alongside AutoScape. Both applications link the same `../auto-get/crates/auto-omega` crate. Until its Git revision is published, the setup script verifies the crate inputs by SHA-256 and accepts a local mirror with the same directory layout.

Cargo uses the sibling repositories in [upstreams.json](upstreams.json), including AutoUI's Iced widget and GPU patches. The setup script verifies each exact commit and tracked working tree. It also checks the original Todo source and tutorial bytes, which must match the Gallery's registered digests. A local mirror can supply the same commits with `-MirrorRoot <parent-of-mirrors>`. This initial revision requires that mirror while the AutoLang, AutoUI and AutoWeb pins are awaiting publication. Keep the checked-out source siblings alongside the app for this source-build prototype. The binary can run from another current directory.

The browser saves favorites in its user profile. `--config-home <dir>` or `AUTOSCAPE_HOME` isolates that profile. Todo uses in-memory state by default. Create an empty directory and launch with `--todo-data <absolute-dir>` to persist Todo there. Use the same directory on the next launch.

## Shared proxy rules

Choose **自动分流** in the ZeroOmega settings to share domain rules with AutoGet and Auto Store. The default rules for new profiles cover both `*.github.com` and `*.githubusercontent.com`, including redirects to release assets. Existing rules are kept unchanged. The downloader reads the active profile from `zero-omega.json` for each new transfer, so AutoScape does not need to be running. Use domain rules for downloads. Path-based URL conditions and custom PAC scripts require the browser.

The default path is `~/.config/autoos/apps/autoscape/zero-omega.json`. Set `AUTO_OMEGA_HOME` to share a dedicated proxy directory across processes. It takes precedence over `AUTOSCAPE_HOME` for proxy settings only. Private windows and explicitly isolated browser profiles use their own directories.

## AutoOS application

AutoOS registers `auto-scape` from `apps/auto-scape`. In an AutoOS checkout, initialize the app submodule and build its declared native executable:

```powershell
git submodule update --init apps/auto-scape
pwsh -NoProfile -File apps/auto-scape/scripts/build-auto-os.ps1
```

Pass `-MirrorRoot <parent-of-mirrors>` on development machines that have the pinned engine sources locally. The script stages the pinned source group under the app's `target/auto-os/` and builds `target/debug/auto-scape.exe`. Keep that source group available for the built-in Gallery. Select AutoScape in the AutoOS launcher to run the browser as its own process with the existing desktop rendering protocol. The integration is tracked by [AutoOS PLAN-077](https://github.com/auto-stack/auto-os/blob/main/docs/plans/077-autoscape-native-app.md).

## Verify

The integration suite exercises Gallery input and previews, browser navigation, and a loopback HTTPS server with an isolated trust root. Run the window cases serially on a Windows desktop. Provider preparation is a separate step.

```powershell
cargo build --locked
./target/debug/auto-scape.exe --prep-only
$env:ACE_NODE_DESKTOP_PREPARED_RUSTC = rustc --version
$env:AUTO_UI_ASE_M0_E2E = '1'
cargo test --locked --tests -- --test-threads=1
```

### PLAN-064 / AC-A29 Acceptance

Run the permanent acceptance harness twice consecutively (covers ACE crate wiring, real RQ desktop composition/close cleanup, native Gallery frames, and download handoff principal/credential enforcement):

```powershell
python tests/ace_acceptance.py -v
```

## Design and plans

Cross-repository links use the sibling checkout layout of the source build.

- [ASE roadmap](docs/design/strategy/ase-m0-delivery-roadmap.md)
- [AutoScape and AutoWeb design](docs/design/31-autoscape-autoweb.md)
- [Browser shell](docs/design/autoscape/browser-shell.md), [native Gallery](docs/design/strategy/autoscape-native-gallery.md), [extensions and DevTools](docs/design/autoscape/extensions-and-devtools.md), and [AutoWeb access protocol](docs/design/autoscape/autoweb-service-protocol.md)
- [Auto shell specification](docs/specs/auto-shell.md)
- [AutoScape PLAN-001 — Browser shell in Auto](docs/plans/archived/001-autoscape-auto-shell.md)

## Source ownership

This repository owns the launched application, shell, address bar, tabs, bookmarks, and Gallery screens. AutoLang supplies ACE and ASE execution. AutoUI supplies the AGE-backed native view, input and focus contracts, local package sessions, Gallery source verification, and the AutoWeb client binding. AutoWeb and AutoDown supply protocol and document support.

The browser shell, native launcher, and regression tests originate from the MIT-licensed AutoUI prototype at `74bb8d5fcef2e523a446625dca7444cab57b0371` (AutoLang PLAN-1128). See [LICENSE](LICENSE).
