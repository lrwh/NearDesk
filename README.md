# NearDesk

[简体中文](README.zh-CN.md) · [Download](https://github.com/lrwh/NearDesk/releases/latest)

NearDesk lets you share a desktop or help someone remotely across Linux, macOS, and Windows.

## Features

- Connect directly or through a relay. The host approves each request and chooses view-only access or full control.
- Reconnect from **Recent**. NearDesk saves connection codes in the system credential store when available.
- Switch displays and picture quality mid-session. Zoom, pan, or view text at its original pixel size.
- Sync clipboard text, map Command and Ctrl, and choose English or Simplified Chinese in **Settings**.

## Install

Download the installer for your device from [Releases](https://github.com/lrwh/NearDesk/releases/latest). Check its SHA-256 against `SHA256SUMS.txt`.

| Platform | Steps |
| --- | --- |
| Ubuntu 24.04+ x64 | Open a terminal in the download folder and run `sudo apt install ./FILE.deb`, replacing `FILE.deb` with the downloaded filename. |
| macOS 14+ | Open the Apple silicon or Intel DMG. Drag NearDesk into Applications. To share your screen and allow control, grant Screen Recording and Accessibility access, then restart NearDesk. |
| Windows x64 | Open the setup EXE and follow the installer. |

The Mac app is ad-hoc signed and not notarized. The Windows installer is unsigned.

## Screenshots

| Remote desktop | Connecting |
| --- | --- |
| ![NearDesk home screen](docs/screenshots/home-en.png) | ![Connection progress](docs/screenshots/connect-en.png) |

[User guide (Chinese)](docs/USER-GUIDE.md) · [Build instructions](docs/PACKAGING.md) · [Apache License 2.0](LICENSE)
