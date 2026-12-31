# NearDesk

自用跨平台远程协助工具（Rust 全栈），目标是在 **Windows / macOS / Linux（Ubuntu 26 Wayland & X11）** 上实现**文字锐利清晰 + 低延迟不攒帧**的远程桌面控制体验。

> 参阅[架构设计](./DESIGN.md)和[双机联调、系统依赖与性能测试](docs/M2-VALIDATION.md)。

## Workspace 结构

| Crate | 职责 |
|---|---|
| `crates/protocol` | 连接握手与能力协商（Codec / `YUV444` & `NV12` / 分辨率 / 帧率）、视频帧头、键鼠/释放修饰键/RTT Ping-Pong/PLI 消息、`postcard` + `base64` 紧凑 Ticket（`ra3:...`） |
| `crates/transport` | 基于 `iroh`（QUIC + TLS 1.3 + Ed25519 + NAT 打洞 + 自建中继）；视频按帧使用独立单向流（`open_uni`）并支持在途流上限/超时触发 QUIC `RESET_STREAM` 丢弃旧帧（杜绝 HoL 阻塞）；控制走独立可靠双向流 |
| `crates/capture` | 统一 `ScreenCapturer` Trait + `SyntheticCapturer`（无头压测/文字清晰度测试图）+ Linux X11（纯 Rust `x11rb`）+ Linux Wayland Portal + PipeWire（可选） + macOS ScreenCaptureKit + Windows WGC |
| `crates/codec` | 统一 `VideoEncoder` / `VideoDecoder` Trait；默认内建 OpenH264 软编解（零 B 帧、`CameraVideoRealTime`、BT.709 VUI、按需 IDR、动态码率，**无需预装 FFmpeg/nasm 即可开箱编译**）；可选 `hwcodec` FFmpeg 硬件编解码（VideoToolbox / NVENC / VAAPI） |
| `crates/input` | 统一 `InputInjector` Trait + 归一化坐标 `(0.0..1.0)` 安全多屏映射 + 修饰键状态机与断连/失焦防卡键（`release_all_modifiers`）+ `enigo` 跨平台注入与 `MockInjector` |
| `crates/app` | `eframe`（`winit` + `wgpu` + `egui`）一体化桌面端（主控/被控双模式）、自定义 **WGSL BT.709 Fragment Shader**（GPU 直接渲染 `NV12` 与 `YUV444` 平面）、长度=1 最新帧覆盖队列、顶部 HUD 状态栏，以及 `--headless-loopback-bench` 无头端到端基准压测 |
| `deploy/iroh-relay` | 本机 / 局域网与生产 VPS 的 `iroh-relay` 启动脚本、配置模板与 Docker Compose |

## 快速开始

### 1. 编译与运行测试

使用 Rust 1.93、C/C++ 编译器和 pkg-config。Ubuntu 还需 libxkbcommon-dev 和 libdbus-1-dev，详见联调手册。
```bash
cargo build --workspace
cargo test --workspace
```

### 2. 无头端到端编解码 + QUIC 传输基准测试
无需显示器即可验证 `SyntheticCapturer → OpenH264 → iroh QUIC (open_uni) → OpenH264 Decoder → LatestFrameSlot` 全链路吞吐与延迟：
```bash
cargo run --release -p neardesk-app -- --headless-loopback-bench --frames 60 --width 1280 --height 720
```

### 3. 启动本机中继（可选，用于跨网段/NAT 联调）
```bash
./deploy/iroh-relay/start-local-relay.sh dev
```
详见 [本机与自建中继配置](./deploy/iroh-relay/README.md)。

### 4. 启动桌面客户端
- **GUI 模式（默认，内置「共享屏幕 / 远程协助」切换）**：
  ```bash
  cargo run --release -p neardesk-app
  ```
- **CLI 直接启动被控端（共享屏幕）**：
  ```bash
  cargo run --release -p neardesk-app -- --mode host --relay-url http://127.0.0.1:3340
  # 有窗口时可用 --synthetic 显示测试图并禁用输入，纯无头请用上方基准命令
  ```
- **CLI 直接启动主控端（远程协助）**：
  ```bash
  cargo run --release -p neardesk-app -- --mode client --relay-url http://127.0.0.1:3340
  ```

桌面默认使用官方中继，传入 `--no-relay` 可限制为直连。基准默认仅直连，指定 `--relay-url` 时强制经过中继。详见[中继健康检查与 TLS 配置](deploy/iroh-relay/README.md)。

**每次接入需被控端确认，30 秒超时拒绝。** 只向可信对象共享。关闭共享会停止监听，重新开启时沿用本机身份和令牌。地址更新可能改变连接码，仍可到达本机的旧码依然有效。要撤销所有旧码，请点击「刷新并作废旧码」，当前连接也会断开。网络、中继或端口变化后请重新复制连接码。请勿将 Ticket 写入日志或截图，主控端请在窗口粘贴或用 `--ticket-stdin` 从管道读取。

「最近连接」可直接连接，按设备选择「记住」后可跨重启使用系统凭据库。详见[更新、忘记与授权](docs/USER-GUIDE.md#最近连接)。

## 连接授权与打包

从 [GitHub Releases](https://github.com/lrwh/NearDesk/releases) 下载对应平台的包，安装前用 `SHA256SUMS.txt` 核对哈希。自行构建请看[三端 Release 打包说明](docs/PACKAGING.md)，其中包含 macOS 原生构建、临时签名、验证和回传步骤。

参阅[安装、权限和三端联调指南](docs/USER-GUIDE.md)与[连接授权与剪贴板同步测试](docs/M3-VALIDATION.md)。请在两端使用相同版本的 NearDesk。核对主控 NodeId，再选择允许控制、仅查看或拒绝。顶部可一键断开或切换权限。控制模式默认双向同步新复制的 UTF-8 文本（每条最多 1 MiB），处理敏感信息前取消勾选。仅查看或任一端关闭时双方暂停。主控工具栏可切换 Cmd ↔ Ctrl，跨 macOS 默认开启，CLI 用 `--swap-cmd-ctrl false` 关闭。`--auto-accept` 仅可配合进程内合成回环基准，桌面连接始终需要确认。

以下以 0.1.0 为例，实际文件名以发布页为准。自行打包时在源码根目录执行对应脚本，产物在 `target/dist`，默认使用本机构建的 release 版本。

- Ubuntu 24.04 及以上运行 `./packaging/linux/package-deb.sh`，用 `sudo apt install ./target/dist/neardesk_0.1.0_amd64.deb` 安装 x64 包，中文缺字时安装 `fonts-noto-cjk`。
- macOS 14+ 双击对应芯片的 `NearDesk-0.1.0-macos-arm64.dmg`（Apple Silicon）或 `NearDesk-0.1.0-macos-x86_64.dmg`（Intel），把 NearDesk.app 拖入「应用程序」。应用使用临时签名，未经 Apple 公证。如被拦截，仅在确认来源可信且哈希一致后执行 `xattr -dr com.apple.quarantine /Applications/NearDesk.app`。在「隐私与安全性」授权屏幕录制和辅助功能，然后完全退出并重启应用。自行构建运行 `./packaging/macos/package-dmg.sh`。
- Windows x64 双击 `NearDesk-0.1.0-windows-x64-setup.exe` 按向导安装。默认仅为当前用户安装，无需提权，也可选择所有用户。程序未签名，若 SmartScreen 提示未知发布者，仅在确认来源可信且哈希一致后选择「更多信息 → 仍要运行」。自行构建在 PowerShell 运行 `./packaging/windows/package-installer.ps1`。

## 画质和性能

- 默认「流畅」档上限为 1920×1200、6000 kbps。双方支持时可在顶栏实时切档，画质菜单支持适应窗口、物理像素 1:1、自定义缩放与平移，默认开启 CAS 文字锐化。
- 顶部状态栏可切换显示器，查看接收帧率、渲染提交帧率、码率、丢帧及覆盖数。
- OpenH264 默认启用四线程流畅模式。可用 `NEARDESK_OPENH264=screen` 切换编码策略，用 `NEARDESK_THREADS=2` 调节线程数。无变化时停止发送视频，输入或变化会恢复发送。
- 硬件编解码与 Wayland 分别由 `hwcodec` 和 `wayland-pipewire` 启用。参阅 [硬件编解码与 Wayland 配置](docs/M2-VALIDATION.md) 了解运行时依赖、硬件探测和持久 FFmpeg 的冷启动与稳态性能。
- 如需排查连接问题，可参考[本机回环测试](docs/M1-VALIDATION.md)和[跨平台双机联调步骤](docs/M1-SETUP.md)。
