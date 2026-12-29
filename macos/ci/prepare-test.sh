#!/bin/bash
# SPDX-FileCopyrightText: 2026 4rtofl
#
# SPDX-License-Identifier: MPL-2.0

# Makes what senju/tests/macos.rs runs: Gasho Senju.app of target/debug/gasho-senju, and the test's window
# (senju/tests/macos/TestWindow.swift) as an app of its own, both signed (macos/scripts/sign.sh: with
# GASHO_SENJU_SIGNING_P12 or APPLE_DEVELOPER_ID_P12, or a certificate it makes in <dir>/key once). Prints where they are, as
# lines for $GITHUB_ENV (GASHO_SENJU_MACOS_APP=…, GASHO_SENJU_MACOS_WINDOW=…).
#
# For senju/tests/update.rs, it also makes the archives of a release an update is tried with, zipped as a release's
# (scripts/native.ts): Gasho Senju.app of the stand-in of a newer gasho-senju (target/debug/gasho-senju-newer), signed
# as the app above (GASHO_SENJU_MACOS_NEWER=…), and the same signed with another certificate, made here and used for
# nothing else (GASHO_SENJU_MACOS_NEWER_OTHER=…): gasho-senju puts only the first in its place.
#
#   macos/ci/prepare-test.sh <dir>
#
# The apps are allowed to record the screen and send input by macos/ci/grant-tcc.sh (in CI), or by the person in
# System Settings (on their own Mac).
set -euo pipefail

[ $# -eq 1 ] || { echo "usage: macos/ci/prepare-test.sh <dir>" >&2; exit 2; }
root=$(cd "$(dirname "$0")/../.." && pwd)
mkdir -p "$1"
dir=$(cd "$1" && pwd)
scripts="$root/macos/scripts"

if [ -z "${APPLE_DEVELOPER_ID_P12:-}" ] && [ -z "${GASHO_SENJU_SIGNING_P12:-}" ]; then
  # Made once and kept: on a Mac, what the person allowed holds for the apps signed with it.
  if [ ! -f "$dir/key/signing.p12" ]; then
    "$scripts/sign.sh" key "$dir/key" --name "Gasho Senju (test)" >&2
  fi
  GASHO_SENJU_SIGNING_P12=$(base64 < "$dir/key/signing.p12" | tr -d '\n')
  GASHO_SENJU_SIGNING_PASSWORD=$(cat "$dir/key/password")
  export GASHO_SENJU_SIGNING_P12 GASHO_SENJU_SIGNING_PASSWORD
fi

"$scripts/bundle.sh" "$root/target/debug/gasho-senju" "$dir" >&2
"$scripts/sign.sh" "$dir/Gasho Senju.app" >&2

mkdir -p "$dir/window"
xcrun swiftc -swift-version 5 -O -o "$dir/window/testwindow" "$root/senju/tests/macos/TestWindow.swift" >&2
"$scripts/bundle.sh" --identifier org.4rtofl.gasho-senju.testwindow --name "Gasho Senju Test Window" --version 1.0 \
  --dock "$dir/window/testwindow" "$dir" >&2
"$scripts/sign.sh" "$dir/Gasho Senju Test Window.app" >&2

# The release of a newer version: signed by the one who signed the app above, and by someone else.
zipped() {
  ditto -c -k --norsrc --noextattr --noqtn --noacl --keepParent "$1/Gasho Senju.app" "$1.zip"
}
rm -rf "$dir/newer"
mkdir -p "$dir/newer/same" "$dir/newer/other"
cp "$root/target/debug/gasho-senju-newer" "$dir/newer/gasho-senju"
"$scripts/bundle.sh" "$dir/newer/gasho-senju" "$dir/newer/same" >&2
"$scripts/sign.sh" "$dir/newer/same/Gasho Senju.app" >&2
zipped "$dir/newer/same" >&2
"$scripts/bundle.sh" "$dir/newer/gasho-senju" "$dir/newer/other" >&2
"$scripts/sign.sh" key "$dir/newer/key" --name "Someone Else (test)" >&2
(
  unset APPLE_DEVELOPER_ID_P12 APPLE_DEVELOPER_ID_PASSWORD APPLE_TEAM_ID
  GASHO_SENJU_SIGNING_P12=$(base64 < "$dir/newer/key/signing.p12" | tr -d '\n')
  GASHO_SENJU_SIGNING_PASSWORD=$(cat "$dir/newer/key/password")
  export GASHO_SENJU_SIGNING_P12 GASHO_SENJU_SIGNING_PASSWORD
  "$scripts/sign.sh" "$dir/newer/other/Gasho Senju.app" >&2
)
zipped "$dir/newer/other" >&2

echo "GASHO_SENJU_MACOS_NEWER=$dir/newer/same.zip"
echo "GASHO_SENJU_MACOS_NEWER_OTHER=$dir/newer/other.zip"
echo "GASHO_SENJU_MACOS_APP=$dir/Gasho Senju.app"
echo "GASHO_SENJU_MACOS_WINDOW=$dir/Gasho Senju Test Window.app"
