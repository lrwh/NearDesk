# NearDesk 使用指南

两端使用相同的 M3 构建。协议 3 使用 `ra3:` 连接码，更名前的 M3 仍可互通，M1 和 M2 需升级后重新生成。首次联调建议先用被控端的 Test pattern 测试画面。它禁用键鼠注入，仍应关闭不需要的剪贴板同步。

## 安装和授权

- **Ubuntu 26** 在 deb 所在目录执行 `sudo apt install ./neardesk_0.1.0_amd64.deb`（其他架构替换文件名），再从应用菜单或终端运行 `neardesk`。X11 需可访问的 DISPLAY、XTEST 和可用图形驱动。Wayland 需桌面对应的 xdg-desktop-portal 后端、PipeWire、python3-dbus、python3-gi、gir1.2-gstreamer-1.0、gstreamer1.0-pipewire 和 gstreamer1.0-plugins-base。接受连接后还要在系统对话框选择屏幕并授权。仅授权录屏时无法控制，取消或撤销将中止采集。只支持 EIS 的合成器可能无法注入。用 `systemctl --user status xdg-desktop-portal pipewire`、`gst-inspect-1.0 pipewiresrc` 排查。
- **macOS 14 及以上** 将 NearDesk.app 拖到「应用程序」。在「系统设置 → 隐私与安全性」为应用允许「屏幕与系统音频录制」和「辅助功能」，首页在权限不足时会显示两项检查结果。点击「打开录屏设置」和「打开辅助功能设置」会触发系统权限登记并打开对应设置页，开启开关后再点「重新检测」。录屏授权后请完全退出应用并重新打开。重装后仍显示未授权时，先点减号移除旧条目，再回到应用点击对应入口重新登记当前的 NearDesk.app。Sequoia 及更新版本如提示再次授权，按需确认。重打包或签名变更后检查系统权限列表，必要时移除旧条目并重新添加。临时签名仅用于本地测试，未经公证，遇到系统拦截请核实来源和签名。可从终端启动 Contents/MacOS/neardesk 传参。
- **Windows** 将 NearDesk-windows.zip 解压到独立目录，运行 neardesk.exe，按需允许受信网络上的防火墙访问。检查系统截图权限、显卡驱动和 WGC 支持。普通权限进程无法控制更高权限窗口或 UAC 安全桌面。仅使用来源可信的构建。

## 从连接到结束

被控端将私钥、连接令牌和首选 UDP 端口保存在与 `history.json` 同目录的 `host_identity.json`。请勿复制或分享此文件。同一配置仅允许一个实例管理共享。重新启动时，网络、中继与可用端口不变即可沿用原码。端口被占用时自动更换，地址或中继变化时请重新复制。刷新只更换令牌，本机指纹保持不变。

1. 被控端打开「允许控制本设备」，点击「复制连接码」，将完整连接码通过可信渠道单独给协助者。连接码包含访问凭据与地址，避免放入截图、日志和 shell 历史。主控端在 Control another screen 粘贴，再点击 Connect。
2. 被控端核对来电弹窗中的 12 位 NodeId 与主控 HUD 的 My NodeId，可用另一可信通道口头核对。该标识来自认证连接，只代表本次端点。无法确认就选 Reject。30 秒未响应自动拒绝。拒绝后可重新请求。关闭共享仅停止监听。点击刷新按钮会作废旧码、取消待确认请求并断开当前连接，已经开启的共享会重新等待连接。
3. View only 允许看画面，禁用远端键鼠与剪贴板。Allow control 允许操作，双方默认同步新复制的文本。被控端可随时在顶部切换权限，两端均显示当前模式。Disconnect 一键退出，主控退出后被控端可继续等待，结束协助请在被控端也断开。
4. 两端任意一方取消 Sync new text 即暂停双向同步。每次启用后约 250 ms 建立基线，之后只同步新变化，单条 UTF-8 不超过 1 MiB，空文本、含 NUL 的文本、图片和文件不传。连续复制只保留最近变化。复制密码或令牌前先关闭，两端已收到的内容不会自动清除。Wayland 使用 wl-clipboard，需合成器允许剪贴板访问。无可用后端或无图形会话时跳过同步。Clipboard allowed 表示双方允许，不能保证系统授权成功。
5. 主控 Cmd ↔ Ctrl 在 macOS 和其他系统互连时默认开启，同类默认关闭。可在工具栏切换，或使用 `--swap-cmd-ctrl true` 或 `false`。切换或失焦会释放修饰键。系统全局组合键可能被本机截获，原生 Wayland 无独立 Super 状态。切换时松开按键再重试。

共享处于等待状态时，可以直接粘贴对方连接码，点击「连接」或按回车。NearDesk 会暂停本机监听，外连结束、取消或失败后自动恢复。正在确认接入或已经有人连接时，需先结束当前请求或会话。原本关闭共享的设备不会自动开启。

## 中继、画质和排障

跨公网或 4G 连接前，请先让被控端开启共享。黄色「等待中继」时可在局域网尝试直连。绿色「已连中继」表示被控端已建立中继连接，此时请重新复制连接码发给主控端。网络变化会更新地址，刷新按钮会撤销旧码，排查网络时无需点击刷新。双方都要能访问该中继，手机网络无法通过被控端的回环地址或局域网地址访问它。

如果等待时间较长，请检查双方是否启用了「仅直连」，再检查 DNS、网络代理、防火墙和 HTTPS 证书。若公共中继不可达，可按[自建中继部署说明](../deploy/iroh-relay/README.md)在公网 VPS 部署，检查 TCP 80/443 和地址发现 UDP 7842，确认从两个网络访问 `https://relay.example.com/healthz` 均成功（替换为实际域名）。反向代理需支持 WebSocket 升级。两端在「高级设置」填写同一个 HTTPS 中继地址，重新开启共享，待中继就绪后重新复制。若提示拒绝或令牌失效，请联系被控端核对授权和最新连接码。

默认使用公共中继，`--no-relay` 只尝试直连。源码根目录执行 `./deploy/iroh-relay/start-local-relay.sh dev`，检查 `curl -f http://127.0.0.1:3340/healthz`。本机两端填 `http://127.0.0.1:3340`，跨机器改为双方可达的局域网地址，检查防火墙、端口和路由。开发 HTTP 仅用于可信测试网络，公网部署请配置 HTTPS 和有效证书。用 `neardesk --headless-loopback-bench --relay-url http://127.0.0.1:3340 --frames 60` 验证中继。桌面 HUD 显示 P2P 或 Relay、RTT、码率和丢帧。连接失败先检查版本、连接码是否完整和被控端是否仍在等待。

主控端在「高级设置」选择下次连接的画质。默认「流畅清晰」最高 1920×1200，「原画超清」最高 3840×2160。画面等比缩放，小屏不放大。竖屏同样受协商高度限制。切换显示器后，指针仍覆盖完整桌面。

控制 macOS 或 Windows 时，远程画面自带指针，默认隐藏视频区域内的本地光标。仅查看、移到工具栏或打开菜单后在菜单上操作时，本地光标可见。如果需要本地指针反馈，连接前关闭「控制时隐藏本地光标」。连接 Linux 时保留本地光标。

被控端可从 `neardesk --mode host --fps 30 --bitrate-kbps 4000` 起步，网络充裕时尝试 60 fps。画面静止时会停发。主控可点显示器切屏，画面损坏时点 Request Keyframe。硬编构建需要 PATH 中可用的 ffmpeg、ffprobe，优先协商 HEVC 或 H.264 的 4:4:4，随后尝试 NV12，失败回退 OpenH264。hwcodec 的 PLI 和调码重启 FFmpeg 在 M2 测试环境约需 155–185 ms，避免连续请求。用 `NEARDESK_HW=off` 对比软编，Windows PowerShell 中用 `$env:NEARDESK_HW='off'`。Ubuntu 可装 vainfo、FFmpeg 和匹配 VAAPI 驱动，检查 render 节点权限，必要时用 `NEARDESK_DRI=/dev/dri/renderD129` 指定设备。macOS 查 VideoToolbox，Windows 查 NVENC/CUDA，可运行 `ffmpeg -encoders` 和 `ffmpeg -hwaccels`。

三端联调时轮换被控端，先做本机合成画面，再做局域网直连和中继。分别检查 macOS Retina 坐标、Windows 副屏负偏移和 Ubuntu Portal 撤权。每轮先拒绝一次，再仅查看，确认无输入后开放控制，双向复制测试文本，按住 Ctrl 降权并核对没有粘键。
