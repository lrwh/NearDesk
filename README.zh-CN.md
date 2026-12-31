# NearDesk

[English](README.md) / [简体中文](README.zh-CN.md)

NearDesk 支持在 Windows、macOS 和 Linux 上共享屏幕或远程协助他人，同一应用可以担当两种角色。直连与中继会话都使用端到端加密的 QUIC 连接。

**界面默认使用英文。** 在侧栏、「高级设置」或主控端画质菜单选择 **English** 或 **简体中文**，即时生效，不中断会话。语言偏好单独保存在用户配置目录，缺失或损坏时默认使用英文。无法保存时，本次运行仍使用所选语言。

## 安装

从 [GitHub Releases](https://github.com/lrwh/NearDesk/releases) 为两端下载相同版本，运行前用 `SHA256SUMS.txt` 核对文件哈希。以下文件名以 0.1.1 为例。

- **Ubuntu 24.04 及以上** — 在下载目录执行 `sudo apt install ./neardesk_0.1.1_amd64.deb`，运行 `neardesk`。中文缺字时安装 `fonts-noto-cjk`。X11 需要 XTEST。Wayland 需要 PipeWire 和兼容的桌面 Portal，需授权共享所选屏幕。部分合成器限制远程输入。
- **macOS 14 及以上** — 打开 `NearDesk-0.1.1-macos-arm64.dmg`（Apple Silicon）或 `NearDesk-0.1.1-macos-x86_64.dmg`（Intel），把 NearDesk.app 拖入「应用程序」。应用使用临时签名，未经 Apple 公证。如被拦截，仅在确认来源可信且哈希一致后执行 `xattr -dr com.apple.quarantine /Applications/NearDesk.app`。在「隐私与安全性」授权屏幕录制和辅助功能，然后完全退出并重启应用。
- **Windows x64** — 运行 `NearDesk-0.1.1-windows-x64-setup.exe`，默认仅为当前用户安装，无需提权，也可选择所有用户。程序未签名，若 SmartScreen 提示未知发布者，仅在确认来源可信且哈希一致后选择「更多信息 → 仍要运行」。普通权限进程无法控制提权窗口或 UAC 安全桌面。

## 发起协助

1. 被控端开启「允许控制本设备」。跨公网时先等中继就绪。点击「复制连接码」，仅通过可信渠道将完整连接码发给协助者。避免在截图、日志和命令历史中留下连接码。
2. 主控端在「远程控制设备」粘贴连接码并点击「连接」。若本机正等待别人接入，监听会暂停，外连尝试或会话结束后恢复。
3. **每次请求都要确认。** 被控端通过可信渠道与对方核对已认证的 NodeId 指纹，选择「仅允许查看」「允许控制」或「拒绝」。30 秒内未确认自动拒绝。被控端可随时切换权限，任一端都能断开。

仅查看时禁止输入和剪贴板同步。允许控制且双方都启用同步时（默认开启），只双向同步新复制的 UTF-8 文本，每条最多 1 MiB。复制敏感信息前在任一端关闭同步。已收到的内容不会自动清除。

## 重连与撤销

- 打开「最近连接」可一键重连。连接码默认只保留到本次退出。「记住」把连接码保存到系统凭据库，「忘记」清除连接码并保留备注。复制同一设备的新码后可「粘贴更新并连」。每次仍需授权。
- 关闭共享会停止监听。重启后沿用本机身份和令牌。网络、端口或中继变化后请重新复制连接码，仍能到达本机的旧码可能继续有效。「刷新并作废旧码」会撤销全部旧码并断开当前会话。请勿分享 `host_identity.json`。

## 调整远程画面

- 默认「流畅」档上限为 1920×1200，自动目标码率最高 6000 kbps。双方支持时，可在会话中切换为「高清」或「原画超清」。缩放时默认启用 CAS 文字锐化。
- 工具栏可切换显示器或打开性能诊断，查看接收和渲染帧率、码率、跳帧和覆盖数。F6 适应窗口，F7 物理像素 1:1，F8/F9 在 10% 至 400% 间缩放，F10 切换拖动平移。平移时暂停远程输入。
- 仅一端使用 macOS 时默认交换 Cmd ↔ Ctrl。可在工具栏切换，或用 `--swap-cmd-ctrl false` 关闭。

## 构建与运行

使用 Rust 1.93、C/C++ 编译器和 pkg-config。Ubuntu 还需安装 `libxkbcommon-dev` 和 `libdbus-1-dev`。默认使用 OpenH264，无需 FFmpeg。在仓库根目录运行以下命令。

```bash
cargo build --locked --workspace
cargo test --locked --workspace
cargo run --release -p neardesk-app
```

OpenH264 默认使用四线程。可用 `NEARDESK_OPENH264=screen` 切换屏幕内容编码策略，或用 `NEARDESK_THREADS=2` 调节线程数。画面静止后暂停视频，输入或画面变化时恢复。Cargo 可选特性 `hwcodec` 启用 FFmpeg 硬件加速，`wayland-pipewire` 启用 Wayland 采集。

NearDesk 通过 Windows Graphics Capture、ScreenCaptureKit、X11 或 Wayland Portal 采集画面。Wayland 从源码运行时使用 `cargo run --locked --release -p neardesk-app --features wayland-pipewire`。未启用时，XWayland 采集可能黑屏。硬件加速构建会根据平台探测 VideoToolbox、NVENC 或 VAAPI。双方协商编解码器和像素格式（NV12 或 YUV444）。NearDesk 会丢弃过期视频并显示最新解码帧，减少操作延迟。

自行打包时运行对应平台的脚本，产物位于 `target/dist`。详见[三端打包指南](https://github.com/lrwh/NearDesk/blob/main/docs/PACKAGING.md)。

- Linux — `./packaging/linux/package-deb.sh`
- macOS — `./packaging/macos/package-dmg.sh`
- Windows (PowerShell) — `./packaging/windows/package-installer.ps1`

### 网络与命令行

桌面默认使用公共中继，传入 `--no-relay` 仅尝试直连。在可信网络测试本机中继时，在不同终端运行以下命令。跨设备时将回环地址替换为双方可达的地址。公网部署请使用 HTTPS。

```bash
./deploy/iroh-relay/start-local-relay.sh dev
cargo run --release -p neardesk-app -- --mode host --relay-url http://127.0.0.1:3340
cargo run --release -p neardesk-app -- --mode client --relay-url http://127.0.0.1:3340
```

在窗口粘贴连接码，或用 `--ticket-stdin` 从管道读取。有图形界面的被控端可用 `--synthetic` 显示测试图并禁用输入。以下进程内无头基准测试覆盖采集、编码、QUIC 传输和解码。默认直连，指定 `--relay-url` 时强制经过中继。仅该基准允许 `--auto-accept`。

```bash
cargo run --release -p neardesk-app -- --headless-loopback-bench --frames 60 --width 1280 --height 720
```

## 相关文档

- [使用指南](https://github.com/lrwh/NearDesk/blob/main/docs/USER-GUIDE.md) · [架构设计](https://github.com/lrwh/NearDesk/blob/main/DESIGN.md) · [自建中继与 TLS](https://github.com/lrwh/NearDesk/blob/main/deploy/iroh-relay/README.md)
- [本机回环排障](https://github.com/lrwh/NearDesk/blob/main/docs/M1-VALIDATION.md) · [双机联调](https://github.com/lrwh/NearDesk/blob/main/docs/M1-SETUP.md) · [硬件编解码、Wayland 与性能](https://github.com/lrwh/NearDesk/blob/main/docs/M2-VALIDATION.md) · [授权与剪贴板验证](https://github.com/lrwh/NearDesk/blob/main/docs/M3-VALIDATION.md)
