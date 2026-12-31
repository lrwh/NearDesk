# NearDesk 0.1.1 三端 Release 打包说明

代打包 Mac 版请完成第 1 至 3 节。优先使用 Apple Silicon Mac 生成 arm64 包。Intel Mac 生成 x86_64 包，两者各自只含一个架构。本文提供操作步骤，macOS 构建和真机运行结果需由代打包人确认。

x86_64 构建前请安装 NASM 并用 `nasm -v` 确认 PATH 生效，避免 OpenH264 静默回退到无汇编优化的实现。GitHub Actions 在打包后检查 x86_64 的 SSE2 或 Apple Silicon 的 NEON 符号。

## 1. 取得并核对源码

源码位于 [NearDesk 仓库](https://github.com/lrwh/NearDesk)。Mac 同事请在终端先输入 `bash`，在新目录执行以下命令，再按第 2 节检查 Xcode 并打包。Windows 可用 Git Bash 获取源码。不要把凭据写入 URL。

```bash
git clone --branch main --single-branch https://github.com/lrwh/NearDesk.git NearDesk
cd NearDesk
git pull --ff-only
git rev-parse HEAD origin/main
git status --short
grep -E '^(version|rust-version) =' Cargo.toml
grep 'name = "neardesk-app"' crates/app/Cargo.toml
```

确认两个提交号相同、工作树干净、应用包名为 `neardesk-app`、版本为 0.1.1、最低 Rust 为 1.92。记录本次构建的提交号。任一不符或命令报错，请暂停并核对来源。

三端均需原生 Rust 和 Cargo 1.92 以上（含 1.92，建议 1.93）、C/C++ 编译器。首次构建需联网下载 Cargo.lock 锁定的 crates.io 依赖，不要执行 cargo update。运行时若要用硬件编解码，另备 FFmpeg、ffprobe 和相应驱动。打包无需中继凭据、连接码或屏幕录制权限。

## 2. 在 Mac 上编译、签名和归档

应用最低支持 macOS 14。构建机请安装完整 Xcode 26.3，打开应用完成首次设置并在设置中选择配套命令行工具。请使用配套的 Swift、SwiftPM、Clang 和 macOS 26 SDK，Metal 桥接代码需要新版 SDK 的类型声明。ScreenCaptureKit 等依赖会编译 Swift 桥接库，仅安装独立命令行工具可能缺少所需组件。

在原生终端进入仓库根目录，执行以下检查。Apple Silicon 应显示 arm64 和 aarch64-apple-darwin，Intel 应显示 x86_64 和 x86_64-apple-darwin。若 Rosetta 检查输出 1，换用原生终端。

```bash
uname -m
sysctl -in sysctl.proc_translated 2>/dev/null || true
xcodebuild -version
xcodebuild -checkFirstLaunchStatus
xcrun --sdk macosx --show-sdk-version
xcrun --sdk macosx --find clang++
swift --version
swift package --version
rustc -vV
cargo --version
```

检查通过后，在仓库根目录完整执行下方命令。脚本运行 `cargo build --locked --release -p neardesk-app --features hwcodec`，部署目标为 macOS 14.0。使用新目录存放此次签名的应用和归档，保留以前的构建。

```bash
(
  set -euo pipefail
  unset NEARDESK_BIN RA_BIN CARGO_BUILD_TARGET CARGO_TARGET_DIR SDKROOT
  export CARGO_TARGET_DIR="$PWD/target"
  arch=$(uname -m)
  case "$arch" in
    arm64) host=aarch64-apple-darwin ;;
    x86_64) host=x86_64-apple-darwin ;;
    *) echo "不支持的架构 $arch"; exit 1 ;;
  esac
  test "$(sysctl -in sysctl.proc_translated 2>/dev/null || true)" != 1
  test "$(rustc -vV | awk '/^host:/ {print $2}')" = "$host"
  mkdir -p target/dist
  out=$(mktemp -d "$PWD/target/dist/mac.XXXXXX")
  version=$(awk -F'"' '/^version =/{print $2;exit}' Cargo.toml)
  NEARDESK_DIST="$out" ./packaging/macos/package-dmg.sh
  cd "$out"
  dmg="NearDesk-$version-macos-${arch/x86_64/x64}.dmg"
  hdiutil verify "$dmg"
  mount=$(mktemp -d)
  hdiutil attach -nobrowse -readonly -mountpoint "$mount" "$dmg"
  trap 'hdiutil detach "$mount"' EXIT
  test "$(readlink "$mount/Applications")" = /Applications
  app="$mount/NearDesk.app"
  bin="$app/Contents/MacOS/neardesk"
  plist="$app/Contents/Info.plist"
  test -x "$bin"
  file "$bin"
  test "$(lipo -archs "$bin")" = "$arch"
  plutil -lint "$plist"
  field() { /usr/libexec/PlistBuddy -c "Print :$1" "$plist"; }
  test "$(field CFBundleName)" = NearDesk
  test "$(field CFBundleDisplayName)" = NearDesk
  test "$(field CFBundleExecutable)" = neardesk
  test "$(field CFBundleIdentifier)" = org.neardesk.desktop
  test "$(field CFBundlePackageType)" = APPL
  test "$(field CFBundleShortVersionString)" = "$version"
  test "$(field CFBundleVersion)" = "$version"
  test "$(field LSMinimumSystemVersion)" = 14.0
  test -n "$(field NSScreenCaptureUsageDescription)"
  test -s "$app/Contents/Resources/NearDesk.icns"
  test -s "$app/Contents/Resources/USER-GUIDE.md"
  codesign --verify --deep --strict --verbose=2 "$app"
  codesign -dv --verbose=4 "$app" 2>&1 | grep '^Signature=adhoc'
  "$bin" --help
  shasum -a 256 "$dmg" > "$dmg.sha256"
  shasum -a 256 -c "$dmg.sha256"
  echo "归档验证完成，架构 $arch，输出目录 $PWD"
)
```

## 3. 回传与排错

看到「归档验证完成」后，私下回传输出目录中的 DMG 和对应的 .sha256 文件，注明架构、提交号、macOS 版本以及是否实际启动过。接收者将两份文件放在同一目录，执行 `shasum -a 256 -c 文件名.dmg.sha256`。双击对应芯片的 `NearDesk-0.1.1-macos-arm64.dmg`（Apple Silicon）或 `NearDesk-0.1.1-macos-x64.dmg`（Intel），把 NearDesk.app 拖入「应用程序」。应用使用临时签名，未经 Apple 公证。如被拦截，仅在确认来源可信且哈希一致后执行 `xattr -dr com.apple.quarantine /Applications/NearDesk.app`。在「隐私与安全性」授权屏幕录制和辅助功能，完全退出并重启应用。

- 找不到 Swift、SDK 或框架时，检查 `xcode-select -p` 及 Xcode 首次设置。若安装了多套 Xcode，可在当前终端设置 `DEVELOPER_DIR` 指向选定 Xcode 的 Contents/Developer。
- 架构不符或找不到 Release 二进制时，核对原生工具链，检查 Cargo 配置是否自定义了 build.target 或输出路径。不要拿 debug 文件替代。
- 下载失败时检查 crates.io 网络访问。签名失败时请保留首条错误，不要修改签名后的应用内容。
- 若仍失败，只回传失败步骤、工具版本和首条错误上下文，遮盖用户名、私人路径、令牌、连接码及内网信息。

## 4. Linux amd64

在 Ubuntu 24.04 或兼容环境准备 build-essential、pkg-config、libxkbcommon-dev、libwayland-dev、libgl1-mesa-dev、binutils 和支持 zstd 的 dpkg。包声明需要 glibc 2.39 或更高版本。若需兼容 24.04，建议直接在该环境构建并验证。脚本启用 --all-features，包含硬件编码和 Wayland 支持。

```bash
(
  set -euo pipefail
  unset NEARDESK_BIN RA_BIN CARGO_BUILD_TARGET CARGO_TARGET_DIR
  test "$(dpkg --print-architecture)" = amd64
  bash packaging/linux/package-deb.sh
  deb=target/dist/NearDesk-0.1.1-linux-x64.deb
  dpkg-deb -I "$deb"
  dpkg-deb -c "$deb"
  dir=$(mktemp -d)
  dpkg-deb -x "$deb" "$dir"
  bin="$dir/usr/bin/neardesk"
  file "$bin"
  ldd "$bin"
  "$bin" --help
  NEARDESK_HW=off "$bin" --no-relay --headless-loopback-bench --auto-accept --frames 20
  sha256sum "$deb"
)
```

确认 ELF 为 x86-64，依赖没有 not found，回环输出有已解码帧。该测试使用合成画面，不代表实体桌面联调通过。

## 5. Windows x64

在 x64 Native Tools 开发环境打开 PowerShell，准备 Visual Studio C++ 桌面构建工具、Windows SDK、x86_64-pc-windows-msvc Rust 工具链、NASM 和 Inno Setup 6（6.3 以上）。脚本在 PATH 和 Program Files (x86) 中查找 ISCC.exe，缺失时尝试通过 Chocolatey 安装。请先备份同名产物。

```powershell
./packaging/windows/package-installer.ps1
Get-FileHash -Algorithm SHA256 target/dist/NearDesk-*-windows-x64-setup.exe
dumpbin /headers target/release/neardesk.exe
```

确认机器类型为 8664 (x64)，子系统为 Windows GUI。双击 `NearDesk-0.1.1-windows-x64-setup.exe` 按向导安装。默认仅为当前用户安装，无需提权，也可选择所有用户。程序未签名，若 SmartScreen 提示未知发布者，仅在确认来源可信且哈希一致后选择「更多信息 → 仍要运行」。在干净的目标机检查开始菜单、可选桌面快捷方式和安装目录中的 neardesk.exe、README.md、README.zh-CN.md、USER-GUIDE.md、unins000.exe。用 PowerShell 执行 `./neardesk.exe --help | Out-Host`，确认有帮助文本并检查退出码。通过「应用和功能」卸载并确认安装目录已清除。

## 6. 自动验证与发布

版本来自 Cargo.toml。PR 和手动运行仅验证并上传四个安装包及 SHA256SUMS.txt。只有与工作区版本一致的 v 标签推送才在校验通过后发布这五个文件。原生运行器检查 Linux deb、两个挂载后的单架构 DMG、Windows 静默安装与卸载以及 OpenH264 汇编符号。桌面交互、系统权限和安全提示仍需真机确认。
