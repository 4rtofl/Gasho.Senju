#!/bin/bash
# SPDX-FileCopyrightText: 2026 4rtofl
#
# SPDX-License-Identifier: MPL-2.0

# Makes the macOS app of a program: <dir>/<name>.app with the program in Contents/MacOS and its Info.plist.
#
#   macos/scripts/bundle.sh [--identifier ID] [--name NAME] [--version V] [--dock] <program> <dir>
#
# By default, Gasho Senju.app of gasho-senju: identifier org.4rtofl.gasho-senju (it never changes: macOS keeps the
# permissions by it and by the signature's designated requirement, macos/scripts/sign.sh), the version gasho-senju
# says, no icon in the Dock (LSUIElement: it shows itself in the menu bar). macOS 14 or later (ScreenCaptureKit's
# SCScreenshotManager). --dock gives the app an icon in the Dock (the tests' window).
set -euo pipefail

identifier=org.4rtofl.gasho-senju
name="Gasho Senju"
version=
ui_element=true
while [ $# -gt 0 ]; do
  case "$1" in
    --identifier) identifier=$2; shift 2 ;;
    --name) name=$2; shift 2 ;;
    --version) version=$2; shift 2 ;;
    --dock) ui_element=false; shift ;;
    -*) echo "bundle.sh: unknown option $1" >&2; exit 2 ;;
    *) break ;;
  esac
done
if [ $# -ne 2 ]; then
  echo "usage: macos/scripts/bundle.sh [--identifier ID] [--name NAME] [--version V] [--dock] <program> <dir>" >&2
  exit 2
fi
program=$1
dir=$2
executable=$(basename "$program")
if [ -z "$version" ]; then
  # "gasho-senju 0.1.0"
  version=$("$program" version | awk '{print $2}')
fi

app="$dir/$name.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS"
cp "$program" "$app/Contents/MacOS/$executable"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key>
  <string>$identifier</string>
  <key>CFBundleName</key>
  <string>$name</string>
  <key>CFBundleDisplayName</key>
  <string>$name</string>
  <key>CFBundleExecutable</key>
  <string>$executable</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleShortVersionString</key>
  <string>$version</string>
  <key>CFBundleVersion</key>
  <string>$version</string>
  <key>LSMinimumSystemVersion</key>
  <string>14.0</string>
  <key>LSUIElement</key>
  <$ui_element/>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSHumanReadableCopyright</key>
  <string>© 2026 4rtofl (MPL-2.0)</string>
</dict>
</plist>
PLIST
plutil -lint "$app/Contents/Info.plist" >/dev/null
echo "made $app ($identifier $version)"
