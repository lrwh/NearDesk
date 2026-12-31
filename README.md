# NearDesk

[English](README.md) / [简体中文](README.zh-CN.md)

NearDesk lets you share a screen or help someone remotely on Windows, macOS and Linux. Both roles run in the same app. Sessions use end-to-end encrypted QUIC connections, directly or through a relay.

**English is the default.** Choose **English** or **简体中文** in the sidebar, in Settings or in the viewer’s quality menu. Changes take effect immediately without interrupting the session. NearDesk stores the choice separately in the user configuration directory. Missing or invalid preferences default to English. If saving fails, the choice lasts until exit.

## Install

Download matching versions for both devices from [GitHub Releases](https://github.com/lrwh/NearDesk/releases). Verify each file against `SHA256SUMS.txt` before running it. The filenames below use version 0.1.0 as an example.

- **Ubuntu 24.04+** — Run `sudo apt install ./neardesk_0.1.0_amd64.deb` in the download folder and launch `neardesk`. Install `fonts-noto-cjk` if Chinese characters are missing. X11 requires XTEST. Wayland needs PipeWire, a compatible desktop portal and permission to share the selected screen. Some compositors limit remote input.
- **macOS 14+** — Open `NearDesk-0.1.0-macos-arm64.dmg` (Apple Silicon) or `NearDesk-0.1.0-macos-x86_64.dmg` (Intel). Drag NearDesk.app to Applications. The app is ad hoc signed and has no Apple notarization. If blocked, verify the source and hash before using `xattr -dr com.apple.quarantine /Applications/NearDesk.app`. Grant Screen Recording and Accessibility in Privacy & Security, then quit and reopen NearDesk.
- **Windows x64** — Run `NearDesk-0.1.0-windows-x64-setup.exe`. The installer defaults to the current user without elevation and also offers all-user installation. The build is unsigned. If SmartScreen warns, use More info → Run anyway only after verifying the source and hash. Standard user processes cannot control elevated windows or the UAC secure desktop.

## Start a session

1. On the host, enable **Share screen**. For internet connections, wait for the relay to come online. Use **Copy code** and share the full code privately with a trusted person. Keep codes out of screenshots, logs and shell history.
2. On the other device, paste the code under **Connect remotely** and click **Connect**. If this device was waiting to share, listening pauses and resumes when the outgoing attempt or session ends.
3. **Every request requires approval.** Verify the authenticated NodeId fingerprint with the other person through a trusted channel. Choose **View only**, **Allow control** or **Decline**. Unanswered requests expire after 30 seconds. The host can change access at any time. Either side can disconnect.

View-only mode blocks input and clipboard sync. With control granted and sync enabled on both sides (the default), only newly copied UTF-8 text up to 1 MiB per item travels both ways. Turn sync off on either device before copying sensitive information. Already received content stays on the clipboard.

## Reconnect or revoke access

- Open **Recent** to reconnect. Codes normally stay in memory until exit. **Remember** saves a code in the OS credential store. **Forget** removes the code but keeps the note. Use **Paste & connect** with a fresh code for the same device. Approval is still required.
- Turning sharing off stops listening. Restarting reuses the host identity and token. Copy a new code after network, port or relay changes. Old codes may still work while the host is reachable. **Refresh & revoke** invalidates all old codes and ends any current session. Keep `host_identity.json` private.

## Adjust the remote view

- **Smooth** defaults to a ceiling of 1920×1200 and an automatic target of up to 6000 kbps. Switch to **HD** or **Ultra** during a session if both devices support it. CAS text sharpening is on by default when scaling.
- Use the toolbar to select a display or open diagnostics for receive and render FPS, bitrate, skipped and overwritten frames. F6 fits the window, F7 shows physical pixels 1:1, F8/F9 zoom between 10% and 400%, and F10 toggles drag-to-pan. Panning pauses remote input.
- Cmd ↔ Ctrl mapping defaults on when exactly one side uses macOS. Toggle it in the toolbar or disable it with `--swap-cmd-ctrl false`.

## Build and run

Use Rust 1.93, a C/C++ compiler and pkg-config. On Ubuntu install `libxkbcommon-dev` and `libdbus-1-dev` too. The default OpenH264 build needs no FFmpeg. Run from the repository root.

```bash
cargo build --locked --workspace
cargo test --locked --workspace
cargo run --release -p neardesk-app
```

OpenH264 uses four threads by default. Try `NEARDESK_OPENH264=screen` for screen content or `NEARDESK_THREADS=2` to change the thread count. Video pauses when idle and resumes on input or changes. Optional Cargo features include `hwcodec` for FFmpeg hardware acceleration and `wayland-pipewire` for Wayland capture.

NearDesk captures through Windows Graphics Capture, ScreenCaptureKit, X11 or the Wayland portal. For a Wayland source build, run `cargo run --locked --release -p neardesk-app --features wayland-pipewire`. Without that feature, XWayland capture may show a black screen. Hardware builds probe VideoToolbox, NVENC or VAAPI depending on the platform. The peers negotiate the codec and pixel format (NV12 or YUV444). NearDesk drops stale video and displays the latest decoded frame to keep input responsive.

For local packages in `target/dist`, run the script for your platform. See the [packaging guide](https://github.com/lrwh/NearDesk/blob/main/docs/PACKAGING.md).

- Linux — `./packaging/linux/package-deb.sh`
- macOS — `./packaging/macos/package-dmg.sh`
- Windows (PowerShell) — `./packaging/windows/package-installer.ps1`

### Networking and command line

The desktop uses public relays by default. Pass `--no-relay` for direct connections only. To test a local relay on a trusted network, run the following commands in separate terminals. Replace the loopback URL with a reachable address for other devices. Use HTTPS for public deployments.

```bash
./deploy/iroh-relay/start-local-relay.sh dev
cargo run --release -p neardesk-app -- --mode host --relay-url http://127.0.0.1:3340
cargo run --release -p neardesk-app -- --mode client --relay-url http://127.0.0.1:3340
```

Paste the code in the window or pipe it through `--ticket-stdin`. Use `--synthetic` on a graphical host for a test image with input disabled. For a headless test of capture, encoding, QUIC transport and decoding, use the in-process benchmark below. It defaults to direct transport and forces relay transport with `--relay-url`. Only this benchmark accepts `--auto-accept`.

```bash
cargo run --release -p neardesk-app -- --headless-loopback-bench --frames 60 --width 1280 --height 720
```

## Further reading (Chinese)

- [User guide](https://github.com/lrwh/NearDesk/blob/main/docs/USER-GUIDE.md) · [Architecture](https://github.com/lrwh/NearDesk/blob/main/DESIGN.md) · [Self-hosted relays and TLS](https://github.com/lrwh/NearDesk/blob/main/deploy/iroh-relay/README.md)
- [Loopback troubleshooting](https://github.com/lrwh/NearDesk/blob/main/docs/M1-VALIDATION.md) · [Two-device setup](https://github.com/lrwh/NearDesk/blob/main/docs/M1-SETUP.md) · [Hardware codecs, Wayland and performance](https://github.com/lrwh/NearDesk/blob/main/docs/M2-VALIDATION.md) · [Consent and clipboard checks](https://github.com/lrwh/NearDesk/blob/main/docs/M3-VALIDATION.md)
