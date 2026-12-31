#!/usr/bin/env bash
set -euo pipefail
umask 022
cd "$(dirname "$0")/../.."
version=$(awk -F'"' '/^version =/{print $2;exit}' Cargo.toml)
arch=$(dpkg --print-architecture)
case "$arch" in
  amd64) cpu=x64 ;;
  *) cpu=$arch ;;
esac
mkdir -p target/dist
stage=$(mktemp -d target/dist/stage.XXXXXX)
chmod 755 "$stage"
trap 'rm -rf "$stage"' EXIT
binary=${NEARDESK_BIN-${RA_BIN:-}}
if [[ -z $binary ]]; then
  cargo build --locked --release -p neardesk-app --all-features
fi
install -Dm755 "${binary:-target/release/neardesk}" "$stage/usr/bin/neardesk"
strip --strip-unneeded "$stage/usr/bin/neardesk"
install -Dm644 packaging/linux/neardesk.desktop "$stage/usr/share/applications/neardesk.desktop"
install -m644 -D -t "$stage/usr/share/doc/neardesk" README.md README.zh-CN.md
install -Dm644 LICENSE "$stage/usr/share/doc/neardesk/copyright"
install -Dm644 docs/USER-GUIDE.md "$stage/usr/share/doc/neardesk/USER-GUIDE.md"
install -Dm644 packaging/icon.png "$stage/usr/share/icons/hicolor/256x256/apps/neardesk.png"
mkdir -p "$stage/DEBIAN"
cat >"$stage/DEBIAN/control" <<CONTROL
Package: neardesk
Version: $version
Section: net
Priority: optional
Architecture: $arch
Maintainer: NearDesk <maintainer@example.invalid>
Depends: libdbus-1-3, libc6 (>= 2.39), libstdc++6, libgcc-s1, libxkbcommon0, libxkbcommon-x11-0, libx11-6, libxcb1, libwayland-client0, libvulkan1, libegl1
Recommends: fonts-noto-cjk, mesa-vulkan-drivers, wl-clipboard, xdg-desktop-portal, pipewire, python3-dbus, python3-gi, gir1.2-gstreamer-1.0, gstreamer1.0-pipewire, gstreamer1.0-plugins-base
Suggests: ffmpeg, vainfo, mesa-va-drivers
Description: Interactive desktop assistance with per-connection consent
 Supports direct connections and optional relays.
CONTROL
dpkg-deb -Zzstd --root-owner-group --build "$stage" "target/dist/NearDesk-${version}-linux-${cpu}.deb"
