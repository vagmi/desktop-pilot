#!/bin/sh
# Build the Swift fixture app (fixtures/testapp) into target/testapp/PilotTestApp.app.
#
# Usage: scripts/build-testapp.sh [--debug] [--run [X,Y]]
#   --debug     build without optimization, with debug info
#   --run X,Y   quit any running copy, then launch with the window's top-left at the
#               global point X,Y (top-left origin). --run alone centers the window.
#
# The bundle is ad-hoc signed. It is a test fixture only: never ship it.
set -eu

root="$(cd "$(dirname "$0")/.." && pwd)"
src="$root/fixtures/testapp/main.swift"
app="$root/target/testapp/PilotTestApp.app"
bundle_id="dev.desktop-pilot.testapp"
min_macos="14.0"

opt="-O"
run=""
at=""
while [ $# -gt 0 ]; do
  case "$1" in
    --debug) opt="-Onone -g" ;;
    --run)
      run=1
      case "${2:-}" in [0-9-]*,[0-9-]*) at="$2"; shift ;; esac
      ;;
    -h|--help) sed -n '2,8p' "$0"; exit 0 ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
  shift
done

command -v swiftc >/dev/null || { echo "swiftc not found: install the Xcode command line tools" >&2; exit 1; }

arch="$(uname -m)"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS"
# shellcheck disable=SC2086  # $opt holds several flags on purpose
swiftc $opt -swift-version 5 -target "$arch-apple-macos$min_macos" \
  -o "$app/Contents/MacOS/PilotTestApp" "$src"

cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key><string>$bundle_id</string>
  <key>CFBundleName</key><string>Pilot Test App</string>
  <key>CFBundleExecutable</key><string>PilotTestApp</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.1</string>
  <key>LSMinimumSystemVersion</key><string>$min_macos</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
EOF
codesign --force --sign - "$app" >/dev/null 2>&1
echo "built $app ($arch)"

if [ -n "$run" ]; then
  # Quit only our fixture, matched by bundle ID.
  osascript -e "tell application id \"$bundle_id\" to quit" >/dev/null 2>&1 || true
  sleep 0.5
  if [ -n "$at" ]; then
    open -n "$app" --args --at "$at"
  else
    open -n "$app"
  fi
  echo "launched $bundle_id"
fi
