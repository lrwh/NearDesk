# NearDesk 0.1.0 三端 Release 打包说明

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

确认两个提交号相同、工作树干净、应用包名为 `neardesk-app`、版本为 0.1.0、最低 Rust 为 1.92。记录本次构建的提交号。任一不符或命令报错，请暂停并核对来源。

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
  NEARDESK_DIST="$out" ADHOC_SIGN=1 bash packaging/macos/package-app.sh
  cd "$out"
  app=NearDesk.app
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
  test "$(field CFBundleShortVersionString)" = 0.1.0
  test "$(field CFBundleVersion)" = 0.1.0
  test "$(field LSMinimumSystemVersion)" = 14.0
  test -n "$(field NSScreenCaptureUsageDescription)"
  test -s "$app/Contents/Resources/NearDesk.icns"
  test -s "$app/Contents/Resources/USER-GUIDE.md"
  codesign --verify --deep --strict --verbose=2 "$app"
  codesign -dv --verbose=4 "$app" 2>&1 | grep '^Signature=adhoc'
  zip="NearDesk-0.1.0-macos-$arch.zip"
  ditto -c -k --sequesterRsrc --keepParent "$app" "$zip"
  unzip -tq "$zip"
  shasum -a 256 "$zip" > "$zip.sha256"
  shasum -a 256 -c "$zip.sha256"
  cat "$zip.sha256"
  echo "归档验证完成，架构 $arch，输出目录 $PWD"
)
```

## 3. 回传与排错

看到「归档验证完成」后，私下回传输出目录中的 ZIP 和对应的 .sha256 文件，注明架构、提交号、macOS 版本以及是否实际启动过。接收者将两份文件放在同一目录，执行 `shasum -a 256 -c 文件名.zip.sha256`，核对成功后解压。此包仅有本机 ad-hoc 临时签名，未经 Apple 公证。系统拦截时请暂停，核实来源与签名，勿关闭系统安全保护。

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
  deb=target/dist/neardesk_0.1.0_amd64.deb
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

在 x64 Native Tools 开发环境打开 PowerShell，准备 Visual Studio C++ 桌面构建工具、Windows SDK、x86_64-pc-windows-msvc Rust 工具链和 Compress-Archive。进入仓库根目录。脚本默认用 --locked --release 和 hwcodec 构建，覆盖同名 ZIP，请先保留需要的旧包。

```powershell
$ErrorActionPreference = 'Stop'
Remove-Item Env:CARGO_BUILD_TARGET, Env:CARGO_TARGET_DIR -ErrorAction SilentlyContinue
rustc -vV
& .\packaging\windows\package-zip.ps1
$zip = 'target\dist\NearDesk-0.1.0-windows-x64.zip'
Move-Item -LiteralPath 'target\dist\NearDesk-windows.zip' -Destination $zip -Force
$dir = Join-Path $env:TEMP ([guid]::NewGuid().ToString())
Expand-Archive -LiteralPath $zip -DestinationPath $dir
Get-ChildItem $dir
$exe = Join-Path $dir 'neardesk.exe'
dumpbin /headers $exe | Select-String 'machine'
dumpbin /dependents $exe
& $exe --help
if ($LASTEXITCODE -ne 0) { throw '启动检查失败' }
Get-FileHash -Algorithm SHA256 $zip
```

确认 ZIP 含 neardesk.exe、README.md 和 USER-GUIDE.md，机器类型为 8664 (x64)。检查依赖是否在目标机可用，尤其是 Visual C++ 运行库。请在干净的目标机解压试运行后再标记已验证。
