# NearDesk 使用指南

两端使用相同的 M3 构建。协议 3 使用 `ra3:` 连接码，更名前的 M3 仍可互通，M1 和 M2 需升级后重新生成。首次联调建议先用被控端的 Test pattern 测试画面。它禁用键鼠注入，仍应关闭不需要的剪贴板同步。

## 安装和授权

从 [GitHub Releases](https://github.com/lrwh/NearDesk/releases) 下载对应平台的安装包和 `SHA256SUMS.txt`。安装前用 Linux 的 `sha256sum`、macOS 的 `shasum -a 256` 或 Windows PowerShell 的 `Get-FileHash -Algorithm SHA256` 加文件名计算哈希，与清单中同名文件逐字核对。不一致时请勿运行。以下以 0.1.0 为例。

- **Ubuntu 24.04 及以上** 在 deb 所在目录执行 `sudo apt install ./neardesk_0.1.0_amd64.deb`，中文缺字时安装 `fonts-noto-cjk`，再从应用菜单或终端运行 `neardesk`。X11 需可访问的 DISPLAY、XTEST 和可用图形驱动。Wayland 需桌面对应的 xdg-desktop-portal 后端、PipeWire、python3-dbus、python3-gi、gir1.2-gstreamer-1.0、gstreamer1.0-pipewire 和 gstreamer1.0-plugins-base。接受连接后还要在系统对话框选择屏幕并授权。仅授权录屏时无法控制，取消或撤销将中止采集。只支持 EIS 的合成器可能无法注入。用 `systemctl --user status xdg-desktop-portal pipewire`、`gst-inspect-1.0 pipewiresrc` 排查。
- **macOS 14 及以上** 双击对应芯片的 `NearDesk-0.1.0-macos-arm64.dmg`（Apple Silicon）或 `NearDesk-0.1.0-macos-x86_64.dmg`（Intel），把 NearDesk.app 拖入「应用程序」。应用使用临时签名，未经 Apple 公证。如被拦截，仅在确认来源可信且哈希一致后执行 `xattr -dr com.apple.quarantine /Applications/NearDesk.app`。在「系统设置 → 隐私与安全性」为应用允许「屏幕与系统音频录制」和「辅助功能」，首页在权限不足时会显示两项检查结果。点击「打开录屏设置」和「打开辅助功能设置」会触发系统权限登记并打开对应设置页，开启开关后再点「重新检测」。录屏授权后请完全退出应用并重新打开。重装后仍显示未授权时，先点减号移除旧条目，再回到应用点击对应入口重新登记当前的 NearDesk.app。Sequoia 及更新版本如提示再次授权，按需确认。重打包或签名变更后检查系统权限列表，必要时移除旧条目并重新添加。可从终端启动 Contents/MacOS/neardesk 传参。
- **Windows x64** 双击 `NearDesk-0.1.0-windows-x64-setup.exe` 按向导安装。默认仅为当前用户安装，无需提权，也可选择所有用户。程序未签名，若 SmartScreen 提示未知发布者，仅在确认来源可信且哈希一致后选择「更多信息 → 仍要运行」。在开始菜单启动，可选创建桌面快捷方式。卸载时在「应用和功能」中选择 NearDesk。按需允许受信网络上的防火墙访问。检查系统截图权限、显卡驱动和 WGC 支持。普通权限进程无法控制更高权限窗口或 UAC 安全桌面。仅使用来源可信的构建。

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

主控端在「高级设置」选择下次连接的画质。双方都支持会话内切换时，点击顶栏的当前画质可实时切换档位，无需重连。旧版被控端可能因无法识别切换请求而断开连接，建议先升级双方。被控端等比缩小超出上限的画面，小屏保持原尺寸。竖屏也受高度上限限制。切换显示器后，指针仍覆盖完整桌面。

| 远程画质 | 分辨率上限 | 自动模式目标码率上限 |
| --- | --- | --- |
| 流畅（默认推荐） | 1920×1200 | 6000 kbps |
| 高清 | 2560×1600 | 10000 kbps |
| 原画超清 | 3840×2160 | 16000 kbps |

新版被控端根据主控端握手时声明的最大宽高匹配上表，其他尺寸按流畅码率处理。旧主控声明相同上限时也会匹配。旧被控端继续使用自己的码率设置。被控端的 `--bitrate-kbps` 或「进阶选项」中的共享码率可覆盖自动值，拖回 0 恢复自动。更改共享参数后请关闭再开启共享。网络拥塞时目标码率会下降，通常最低为 800 kbps，显式设置更低上限时以该上限为准。网络稳定后每次回升 25%，直至上限。实际流量随画面变化，关键帧可能短时超过目标值。

「文字锐化增强 (CAS)」默认开启。主控可在会话中打开画质菜单或「性能诊断」即时切换。仅缩放时处理亮度，按物理像素 1∶1 显示或关闭时保留原始采样。诊断浮卡显示收到的编码格式和本机实际使用的解码器，运行时切换到 OpenH264 会标明回退。协议没有传输对端编码器实现。

控制 macOS 或 Windows 时，远程画面自带指针，默认隐藏视频区域内的本地光标。仅查看、移到工具栏或打开菜单后在菜单上操作时，本地光标可见。如果需要本地指针反馈，连接前关闭「控制时隐藏本地光标」。连接 Linux 时保留本地光标。

被控端可从 `neardesk --mode host --fps 30 --bitrate-kbps 4000` 起步，网络充裕时尝试 60 fps。使用 OpenH264 发送动态画面后，画面变化和输入停止约 200 毫秒时会补发一次关键帧（FFmpeg 跳过此步骤以免重启编码进程），随后停发视频。主控可点显示器切屏，画面损坏时点 Request Keyframe。

启用硬编的构建会分别查找 `ffmpeg` 和 `ffprobe`。可用 `NEARDESK_FFMPEG` 和 `NEARDESK_FFPROBE` 指定可执行文件的完整路径，其次查找 PATH，macOS 还依次检查 `/opt/homebrew/bin`、`/usr/local/bin`。探测需要通过实际编解码和像素格式检查。连接时优先协商 HEVC 或 H.264 的 4:4:4，随后尝试 NV12，失败回退 OpenH264。hwcodec 的 PLI 和调码重启 FFmpeg 在 M2 测试环境约需 155–185 ms，避免连续请求。用 `NEARDESK_HW=off` 对比软编，Windows PowerShell 中用 `$env:NEARDESK_HW='off'`。Ubuntu 可装 vainfo、FFmpeg 和匹配 VAAPI 驱动，检查 render 节点权限，必要时用 `NEARDESK_DRI=/dev/dri/renderD129` 指定设备。macOS 查 VideoToolbox，Windows 查 NVENC/CUDA，可运行 `ffmpeg -encoders` 和 `ffmpeg -hwaccels`。

三端联调时轮换被控端，先做本机合成画面，再做局域网直连和中继。分别检查 macOS Retina 坐标、Windows 副屏负偏移和 Ubuntu Portal 撤权。每轮先拒绝一次，再仅查看，确认无输入后开放控制，双向复制测试文本，按住 Ctrl 降权并核对没有粘键。
