# M1 双机联调与跨平台运行手册（macOS / Ubuntu 26 / Windows）

> 本文保留 M1 的平台说明，命令和连接码示例已更新为 NearDesk M3。当前权限和功能请以[使用指南](USER-GUIDE.md)为准。

本文档介绍如何在本机启动 `iroh-relay`，并在 **macOS** 与 **Ubuntu 26（Wayland / X11）**（以及 Windows）上构建、授权并完成 M1 核心闭环双机联调。

---

## 1. 启动本机中继（`iroh-relay`）

在局域网内任一台机器（例如 Ubuntu 开发机，假设局域网 IP 为 `192.168.1.50`）执行：

```bash
./deploy/iroh-relay/start-local-relay.sh dev
```

或手动通过 Docker Compose 启动：
```bash
cd deploy/iroh-relay
docker compose --profile dev up -d
docker logs -f neardesk-iroh-relay-dev
```

首次运行 Compose 会通过 Dockerfile 编译固定版本 1.7.0。无 Docker 时可先执行 `cargo install --locked --features server --version =1.7.0 iroh-relay`。在另一个终端执行 `curl -f http://127.0.0.1:3340/healthz`，确认服务就绪。仅向可信局域网放行 TCP `3340` 端口：
```bash
# Ubuntu
sudo ufw allow from 192.168.1.0/24 to any port 3340 proto tcp
```

> 同局域网双机直连时，`iroh` 可以直接连接或先经中继再升级为 **P2P Direct** 直连；也可传入 `--no-relay` 测试纯局域网直连。

---

## 2. Ubuntu 26（Wayland / X11）构建与运行

### 2.1 编译环境准备
基础默认构建仅需 Rust 工具链（`rustc >= 1.92`）与 C++ 编译器（用于从源码编译 OpenH264，**不要求** `nasm` / `libavcodec-dev` / `libpipewire-0.3-dev`）：
```bash
sudo apt update
sudo apt install -y build-essential pkg-config libxkbcommon-dev libwayland-dev libgl1-mesa-dev
```

编译：
```bash
cargo build --release --workspace
```

### 2.2 显示服务器模式（X11 vs Wayland）
程序启动时会自动检测 `WAYLAND_DISPLAY` 与 `DISPLAY`：

1. **X11 会话（M1 推荐首选）**：
   - 采集使用纯 Rust `x11rb`，键鼠注入使用 `enigo`（`x11rb` 后端，无需 `libxdo`）。
   - 选择实际提供 X11 的桌面会话，确认 `echo "$XDG_SESSION_TYPE"` 输出 `x11`。Ubuntu 26 的默认桌面可能没有 Xorg 登录选项，可在已安装的 Xfce X11 会话中测试。需要 XTEST，根窗口采用常见的 32 位 BGRX 布局。GetImage 不包含系统鼠标指针。
2. **Wayland 会话**：
   - 主控端使用原生 Wayland 窗口。被控端在存在 DISPLAY 时尝试 XWayland，可能黑屏或只能看到 X11 应用。纯 Wayland 被控请使用 `--synthetic` 测试视频，或切换到 X11 会话。
   - **M1 的 wayland-pipewire 仅预留接口**。启用它后共享会明确报未实现，不会弹出授权窗。以下命令用于准备后续联调环境，GNOME 可安装 xdg-desktop-portal-gnome，KDE 换用 xdg-desktop-portal-kde。
     ```bash
     sudo apt install pipewire xdg-desktop-portal xdg-desktop-portal-gnome libpipewire-0.3-dev libclang-dev clang
     cargo build -p neardesk-app --features neardesk-capture/wayland-pipewire,neardesk-input/libei
     ```
   - Portal 实现接入后，需在本地登录的图形会话中发起共享，在 ScreenCast 选择器里选择屏幕并确认共享，另在 RemoteDesktop 授权框中允许键盘和指针。可在桌面共享指示器停止会话。仅授予录屏权限不能注入输入。`neardesk-input/wayland` 与 `neardesk-input/libei` 分别开启 enigo 的 Wayland 和 libei 实验后端，取决于合成器与权限。

---

## 3. macOS 构建与系统权限配置

### 3.1 编译环境准备
确保已安装 Xcode Command Line Tools 与 Rust 工具链（`>= 1.92`）：
```bash
xcode-select --install
cargo build --release --workspace
```

### 3.2 必须授予的两项系统权限（作为被控端共享屏幕时）
1. **屏幕录制权限（Screen Recording）**——供 `ScreenCaptureKit` 采集画面：
   - 打开 `系统设置 (System Settings) → 隐私与安全性 (Privacy & Security) → 屏幕录制与系统音频录制 (Screen & System Audio Recording)`
   - 添加并勾选你启动 `neardesk` 的终端（Terminal / iTerm2 / Warp）或打包后的 `neardesk` 可执行文件。
   - 授权后需**重启终端或程序**生效。
2. **辅助功能权限（Accessibility）**——供 `enigo`（`CGEvent`）注入远程键鼠操作：
   - 打开 `系统设置 → 隐私与安全性 → 辅助功能 (Accessibility)`
   - 添加并勾选对应终端或 `neardesk`。

> 仅作为**主控端**去控制 Ubuntu/Windows 时，无需上述两项权限。

---

## 4. Windows 构建与运行

使用支持 WGC 的 Windows 10/11 与 Windows SDK，需要 MSVC 工具链（Visual Studio Build Tools with C++）与 Rust（`>= 1.92`）：
```powershell
cargo build --release --workspace
```
- 采集自动使用 **Windows Graphics Capture (WGC)**（`windows-capture`）。
- 输入注入使用 Windows `SendInput`（注意：若需控制以管理员权限运行的窗口，被控端也需以管理员身份启动）。

---

## 5. 双机联调步骤示例（macOS 主控 → Ubuntu 26 被控）

1. **在 Ubuntu 26 上启动本机中继**（假设 IP 为 `192.168.1.50`）：
   ```bash
   ./deploy/iroh-relay/start-local-relay.sh dev
   ```
2. **在 Ubuntu 26 的 X11 会话中启动被控端（Host）**：
   ```bash
   cargo run --release -p neardesk-app -- --mode host --relay-url http://192.168.1.50:3340
   ```
   GUI 界面会显示以 `ra3:` 开头的连接 Ticket，点击「Copy Ticket」复制。
3. **在 macOS 上启动主控端（Client）**：
   ```bash
   cargo run --release -p neardesk-app -- --mode client --relay-url http://192.168.1.50:3340
   ```
4. 在被控端核对主控身份并授权。**验收核对项**：
   - 顶部状态栏显示 `Connected`、路径标签（`P2P Direct` 或 `Relay`）、实时 `RTT (ms)`、`FPS` 与分辨率。
   - 鼠标移动、点击、滚轮、键盘输入响应准确；切换窗口失焦或点击「Disconnect」后被控端不会出现 Ctrl/Shift/Alt/Cmd 卡键。
   - 点击「Request Keyframe」可手动触发一次 IDR 关键帧刷新。

---

## 6. 已知边界与 M2 衔接项

| 平台 / 能力 | M1 当前状态 | M2 实机跟进项 |
|---|---|---|
| Linux X11 采集 & 输入 | 已实现并在本机编译通过（纯 Rust `x11rb`） | 实机 XShm 零拷贝优化与 XDamage 脏区检测 |
| Ubuntu 26 Wayland 采集 & 输入 | 自动探测环境、XWayland 尝试回退，Portal 采集仅预留接口 | 在 Ubuntu 26 GNOME/KDE 实机打通 Portal ScreenCast PipeWire 帧循环与 RemoteDesktop/EIS 输入授权 |
| macOS ScreenCaptureKit & CGEvent | 已按锁定版本编写条件编译后端，使用 `screencapturekit 12` 与 `enigo` | 在 macOS 实机验证编译、Retina HiDPI 缩放与 VideoToolbox 硬编 |
| Windows WGC & SendInput | 已按锁定版本编写条件编译后端，使用 `windows-capture 2` 与 `enigo` | 在 Windows 实机验证编译、多屏偏移与 NVENC/D3D11 硬编 |
| 色彩与清晰度 | GPU WGSL BT.709 Shader 已同时支持 `NV12` 与 `YUV444`；默认软编 OpenH264 输出 `NV12` | 接入 VideoToolbox / NVENC / VAAPI 硬编 `HEVC/H.264 YUV444` 与静止 VFR 降帧 |
