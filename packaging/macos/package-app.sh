#!/usr/bin/env bash
set -euo pipefail
umask 022
cd "$(dirname "$0")/../.."
binary=${NEARDESK_BIN-${RA_BIN:-}}
if [[ -z $binary ]]; then
  MACOSX_DEPLOYMENT_TARGET=14.0 cargo build --locked --release -p neardesk-app --features hwcodec
fi
version=$(awk -F'"' '/^version =/{print $2;exit}' Cargo.toml)
app=${NEARDESK_DIST-${RA_DIST:-target/dist}}/NearDesk.app
if [[ -e "$app" ]]; then echo "Move existing $app before packaging" >&2; exit 1; fi
mkdir -p "$app/Contents/"{MacOS,Resources}
install -m755 "${binary:-target/release/neardesk}" "$app/Contents/MacOS/neardesk"
install -m644 packaging/macos/NearDesk.icns LICENSE README.md README.zh-CN.md docs/USER-GUIDE.md "$app/Contents/Resources/"
cat >"$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>org.neardesk.desktop</string>
<key>CFBundleName</key><string>NearDesk</string>
<key>CFBundleDisplayName</key><string>NearDesk</string>
<key>CFBundleExecutable</key><string>neardesk</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleVersion</key><string>$version</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>CFBundleIconFile</key><string>NearDesk.icns</string>
<key>LSMinimumSystemVersion</key><string>14.0</string>
<key>NSHighResolutionCapable</key><true/>
<key>NSScreenCaptureUsageDescription</key><string>Share the selected screen with a caller you approve.</string>
</dict></plist>
PLIST
if [[ ${ADHOC_SIGN:-0} == 1 ]]; then
  codesign --force --sign - "$app"
  codesign --verify --strict "$app"
fi
echo "$app"
