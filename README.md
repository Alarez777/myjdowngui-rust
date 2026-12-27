# myjdowngui-rust

English | [Español](README.es.md)

Native, performance-focused desktop client to control a **remote JDownloader 2** through **My.JDownloader**, written in Rust with `egui`/`eframe`. The interface is available in **Spanish and English**. Typical memory usage is around **150 MB of RAM**.

> The name is deliberately uncommercial so it is not confused with an official JDownloader product. Personal project, not affiliated with JDownloader or My.JDownloader.

## Performance

- Native Rust/`egui` application with a small memory footprint (around 150 MB of RAM in normal use).
- Virtualized table: only visible rows are drawn, even with thousands of packages and links.
- Progressive loading and lazy link loading: package summaries arrive first; links are requested only for expanded packages.
- Network calls never block the UI: snapshots run in background tasks and actions are applied optimistically.
- Long-lived events channel plus adaptive polling and a per-device local snapshot cache.

## Features

- Login with a My.JDownloader account; the password is stored in the **system keyring** (with a `0600` file fallback if no keyring is available) and credentials can be remembered.
- **Device chooser** on first login (or if the remembered device no longer exists); afterwards the last used device is remembered and opened directly. Devices can be switched from the header.
- **Direct connection** support (LAN/WAN, IPv6 preferred) with transparent fallback to the My.JDownloader relay; the header/status bar shows the active route (`Direct` in green or `Relay (fallback)` in amber).
- **Downloads** and **LinkGrabber** with a virtualized table: expandable packages, links, availability (online/offline/mixed), size, progress, speed, ETA, derived state, host and date. The number of links is shown in brackets at the left of the size column, like JDownloader.
- **Status messages**: JDownloader waiting/error reasons (for example `Blocked by Cloudflare Site-Protection`, captcha, retry messages) are shown in the Status column instead of a generic queued state.
- Search, local column sorting (clicking the active sorted column again returns to server order), multiple selection (click, Ctrl+click, Shift+click) and a complete context menu.
- **Selection bar always visible**: with no selection it offers select all or packages only; with a selection it shows the actions, move up/down buttons for the selection and clear selection (also with Esc). Rows do not select text on drag, so click and double-click (expand/collapse package) always work.
- **Delete key**: pressing Delete asks for confirmation before removing the selection (with a “don't show again” option, remembered in `config.toml`); Enter confirms and Esc cancels.
- **Click'N'Load without browser extension**: local listener on `127.0.0.1:9666` captures browser Click'N'Load packages and forwards them to the remote JDownloader; automatic with one instance, chooser with several, optional default instance and focus request.
- **Settings tab** next to LinkGrabber, mirroring the MyJDownloader settings interface: General (download folder, reconnect, simultaneous downloads, speed limit, archive password list, logs, power controls, About/System information), Account Manager, Basic Auth, Plugins with their settings, Extension Manager (install/enable/disable), Event Scripter/Archive Extractor/Scheduler configuration, and Advanced Settings with search and editable typed values.
- **Clipboard capture**: a check-state button in the header monitors the clipboard and adds copied links to the current JDownloader instance; the state is remembered in `config.toml`.
- Actions: start, stop, pause/resume, enable/disable, force download, reset, priority, rename, check online status, show/copy download URLs, download path and password, stop mark, resume, split by hoster, move to new package, archive settings (extract now, archive password list, extraction folder and post-extraction options), selective cleanup, and add and start downloads from LinkGrabber.
- **Add links** dialog (package, remote folder, passwords, priority, auto-start).
- **Move to new package** from the selection bar and context menu for one or several packages/links; the dialog asks for the package name and destination path, prefilled with the `<jd:packagename>` placeholder when selected packages use package-name subfolders, and Enter confirms.
- **Package properties panel**: selecting a single package shows a JDownloader-style panel at the bottom with package name, save path (shows `/output/<jd:packagename>` when the subfolder-by-package rule is active, with recent folders and mount points under “Browse”), comment, priority, archive password and auto-extraction; changes are applied on Enter or when leaving the field. Labels are sized from the actual text width, so they fit at any zoom and in both languages. When the panel opens for a package near the bottom, the table scrolls just enough to keep it visible.
- Synchronization with a long-lived **events channel** plus adaptive polling (1 s while downloading, 30 s idle with live events) and backoff retries. Per-part errors (e.g. the LinkGrabber list) are shown as a warning and do not discard the rest of the data.
- **Local cache** per device: the last snapshot is shown immediately on startup or device switch while it refreshes in the background.
- **Optimistic actions**: the UI confirms clicks immediately and reconciles with the next snapshot.
- Local progress interpolation between snapshots so bars advance smoothly.
- Dark theme and texts in Spanish/English (system locale, live language switch).
- **Adjustable interface size** (75%–200%, default 100%) from the menu, login screen and device chooser; saved in `config.toml`. Header and tables adapt (compact mode and horizontal scrolling) from 125–150%.
- **Accelerated scrolling**: on Wayland/libinput the trackpad already arrives accelerated, and the app adds a 1.6× base gain for its `Point` deltas and up to 4.0× when the gesture is fast and continuous. The wheel (`Line`) uses 56 points per notch and accelerates up to 3.2× on rapid sequences; slow gestures stay precise. Ctrl/Cmd+wheel (zoom) is left untouched. Optional diagnostics: `MYJD_SCROLL_TRACE=1`.
- **Remembered window**: size, position and maximized state are restored on reopen.

Pending / next iteration:

- UI for captchas (`/captcha/get` + `/captcha/solve`), extraction queue and JDownloader dialogs.
- Account and settings panels; advanced configuration editor with search.
- Drag reordering, column chooser and remembering column widths/expansion.
- Desktop notifications, system tray and clipboard monitoring.
- Choosing variants (video qualities), `.dlc` containers, `crawljob` and watched folder.
- Deleting remote files from disk: for safety, currently entries are only removed from the list.
- AppImage signing/auto-update and tested Windows/macOS builds.

## Direct connection setup

For best performance, avoid the My.JDownloader relay. The app automatically uses a direct connection when JDownloader advertises a reachable address, and falls back to the relay otherwise. Configure this in JDownloader itself, not in this app:

1. In JDownloader open **Settings → Advanced Settings** and search for `MyJDownloaderSettings`.
2. Set **Direct Connect Mode**:
   - Same local network: `Only allow direct connections from lan`.
   - Outside the LAN or over a VPN: `Allow lan/wan connections with manual port forwarding`. With a VPN between your devices, this lets the app connect directly through the VPN tunnel; **no router ports need to be opened**. Prefer a VPN over exposing JDownloader to the Internet.
3. **Docker/container**: set **Custom Device IPs** to the reachable IP (host LAN IP or VPN IP), for example `["192.168.1.10"]`, and ensure **Manual Local Port** is `3129` with container port `3129` mapped to the same host port. Otherwise JDownloader may advertise only its internal container IP.
4. Restart JDownloader after changing these settings.

The route indicator in the app header shows whether the direct connection is active (`Direct` green) or the relay fallback is in use (`Relay` amber).

## Click'N'Load

The app can receive Click'N'Load packages directly, without the My.JDownloader browser extension, while it is running and logged in:

- It listens locally on `127.0.0.1:9666` and implements the detection and package endpoints (`/jdcheck.js`, `/crossdomain.xml`, `/flash/add`, `/flash/addcrypted2`, `/flashgot_add`).
- With **one JDownloader instance** the package is added automatically.
- With **several instances** a dialog asks which one to use; the choice can be remembered as the default.
- The default instance and local port can be changed in the app menu **⋯ → Click'N'Load…**.
- The app requests focus when a package is captured (Wayland compositors may ignore focus requests).
- Disable other extensions or local CNL servers using the same port to avoid conflicts.
- Encrypted CNL2 payloads are supported for the common `jk` key formats; unsupported obfuscated scripts report a clear error instead of executing arbitrary JavaScript.

## Architecture

```text
myjd/               My.JDownloader protocol: HMAC signing, AES-128-CBC, session/regain,
                    direct connection, events, errors.
jd-core/            JDownloader API bindings, model, derived states, snapshot cache,
                    optimistic overlay and concurrent runtime (no GUI).
myjdowngui-rust/    eframe/egui app, i18n, theme, virtualized table and dialogs.
```

- The UI never blocks on network: it sends `Command` over a channel to the `jd-core` worker, which publishes immutable `Arc<CoreState>` values. Polls run in background tasks with one generation per device and a clone of the API client (shared session, `rid` and direct route); a separate thread maintains the events channel with its own session.
- Packages are requested without their links; expanding a package requests its links with `packageUUIDs`, which are then refreshed in subsequent polls. The cache stores both summaries and already loaded links.
- `jd-core` works without a GUI; integration tests and any future CLI can use it directly.
- Device state is normalized into `Package`/`Link`; the visible state is derived from flags, extraction queue and controller rather than from localized sentences, while JDownloader's free-form status message is shown when it explains a waiting/error condition.

The protocol layer (`crates/myjd/src/lib.rs`) and API bindings (`crates/jd-core/src/api.rs`) are adapted from [jdtui](https://github.com/rylos/jdtui) (MIT, Copyright © 2026 RyLoS); see [`THIRD_PARTY.md`](THIRD_PARTY.md).

## Development

Requirements: stable Rust with edition 2024 and the usual `winit`/`wgpu` build dependencies on Linux.

```bash
cargo run -p myjdowngui-rust          # open the app
cargo test --workspace                # unit tests
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
```

### Tests against a real JDownloader

`#[ignore]` tests read credentials from `MYJD_EMAIL`/`MYJD_PASSWORD` or from `~/.config/myjdowngui-rust/test-credentials.toml` (or the path in `MYJD_TEST_CREDENTIALS`):

```toml
email = "you@example.com"
password = "…"
# optional
device = "device-name-or-id"
direct = "http://192.168.1.30:3129"
```

```bash
cargo test -p myjd -- --ignored --nocapture
cargo test -p jd-core --test live -- --ignored --nocapture

# Device diagnostics: direct addresses, pings and per-endpoint timings
MYJD_TEST_DEVICE=my-jdownloader cargo test -p jd-core --test live live_diagnose_device -- --ignored --nocapture

# Device switch priority (the first device should be slow for the test to be meaningful)
MYJD_SWITCH_FROM=my-jdownloader MYJD_SWITCH_TO=my-other-jdownloader \
  cargo test -p jd-core --test live live_switch_takes_priority -- --ignored --nocapture

# Write tests (LinkGrabber only, temporary package; never starts downloads)
MYJD_LIVE_WRITE=1 cargo test -p jd-core --test live -- --ignored --nocapture
```

No test prints the password. Write tests create a temporary `myjdowngui-rust-live-*` package in LinkGrabber and remove it; if your JDownloader filters or automatically removes API-added links (packagizer rules or filters), the test detects it and is skipped instead of failing.

## AppImage

```bash
./scripts/build-appimage.sh
# -> dist/myjdowngui-rust-<version>-<arch>.AppImage
```

The script always builds the release binary with `--locked`, downloads `linuxdeploy` and `appimagetool` into `target/appimage-tools`, assembles the AppDir and generates the AppImage. CI builds on Ubuntu 22.04 to keep an older, more widely compatible glibc. The graphics backend is `wgpu` (Vulkan/GL); on machines without a GPU it falls back to `llvmpipe` (slower).

Desktop integration: the window `app_id` (Wayland/HW) and `StartupWMClass` use the same ID `io.github.alarez.myjdownguirust` as the `.desktop` file, so GNOME/docks associate the icon with the window. There must be only one `.desktop` entry; external AppImage integration tools create versioned names that break that association.

AppImage compliance:

- ID `io.github.alarez.myjdownguirust` for `.desktop`, icon and AppStream metadata.
- Executable `AppRun` script, `.DirIcon`, 512×512 root PNG and hicolor icons at 16/32/64/128/256/512 plus a scalable SVG.
- `usr/share/metainfo/io.github.alarez.myjdownguirust.metainfo.xml` validated with `appstreamcli validate --no-net`; `appimagetool` runs without `--no-appstream`.
- `LICENSE` and `THIRD_PARTY.md` included in `usr/share/doc/myjdowngui-rust/`.
- The script validates the `.desktop` file with `desktop-file-validate` and the metainfo with `appstreamcli` before packaging (requires `desktop-file-utils` and `appstream` packages).

## Configuration and data

The app creates its configuration automatically; normal use does not require editing files. Interface options (language, zoom, remembered credentials, delete confirmation, clipboard capture, Click'N'Load port/default instance, etc.) are available from the app, and direct connection settings are configured in JDownloader's Advanced Settings as described above.

- `~/.config/myjdowngui-rust/config.toml` — app configuration, mode `0600`.
- `~/.cache/myjdowngui-rust/devices/<id>.snap.zst` — last known snapshot per device, mode `0600`.
- Password: system keyring (Secret Service on Linux via `keyring`, service `myjdowngui-rust`); only if that fails it is stored in `config.toml` as a fallback.

## Rust skills

The project includes the [BeautifulRust](https://github.com/morganlinton/BeautifulRust) skills locally in `.opencode/skills/` (`rust-best-practices`, `rust-review`, `rust-port`), installed for this project only. The review report is in [`docs/rust-review.md`](docs/rust-review.md).

## License

MIT. See [`LICENSE`](LICENSE) and [`THIRD_PARTY.md`](THIRD_PARTY.md).
