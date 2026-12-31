#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
version=$(awk -F'"' '/^version =/{print $2;exit}' Cargo.toml)
dist=${NEARDESK_DIST:-target/dist}
arch=$(uname -m)
dmg="$dist/NearDesk-$version-macos-${arch/x86_64/x64}.dmg"
mkdir -p "$dist"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
stage="$work/stage"
mkdir "$stage"
NEARDESK_DIST="$work" ADHOC_SIGN=1 ./packaging/macos/package-app.sh
ditto "$work/NearDesk.app" "$stage/NearDesk.app"
codesign --verify --strict "$stage/NearDesk.app"
ln -s /Applications "$stage/Applications"
hdiutil create -volname "NearDesk $version" -srcfolder "$stage" -ov -format UDZO "$dmg"
