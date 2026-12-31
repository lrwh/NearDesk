# NearDesk

[English](README.md) · [下载最新版](https://github.com/lrwh/NearDesk/releases/latest)

NearDesk 是一款支持 Linux、macOS 和 Windows 的远程协助工具，可用于共享桌面或远程操作另一台电脑。

## 主要功能

- 支持加密直连和中继。每次接入都由对方确认，可选择仅查看或允许控制。
- 在「最近连接」一键重连。系统凭据库可用时，NearDesk 会自动保存连接码。
- 会话中可切换屏幕和画质，放大、平移或按原始像素查看文字。
- 支持双向文本剪贴板和 Command / Ctrl 映射。在「设置」中切换简体中文和英文。

## 安装

从 [发布页](https://github.com/lrwh/NearDesk/releases/latest) 下载安装包，对照 `SHA256SUMS.txt` 核对文件哈希。

| 平台 | 安装步骤 |
| --- | --- |
| Ubuntu 24.04+ x64 | 在下载目录执行 `sudo apt install ./文件名.deb`，将文件名替换为实际包名。 |
| macOS 14+ | 按芯片选择 Apple Silicon 或 Intel 版 DMG，打开后将 NearDesk 拖入「应用程序」。作为被控端时，请授予录屏和辅助功能权限，然后重启应用。 |
| Windows x64 | 双击安装程序，按向导完成安装。 |

Mac 应用使用临时签名，未经 Apple 公证。Windows 安装程序未签名。

## 界面截图

| 远程控制 | 正在连接 |
| --- | --- |
| ![NearDesk 首页](docs/screenshots/home-zh.png) | ![连接进度](docs/screenshots/connect-zh.png) |

[使用指南](docs/USER-GUIDE.md) · [打包说明](docs/PACKAGING.md) · [Apache 2.0 许可证](LICENSE)
