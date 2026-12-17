#!/bin/bash
# SPDX-FileCopyrightText: 2026 4rtofl
#
# SPDX-License-Identifier: MPL-2.0

# The tests' preparation, in CI only: allows apps to record the screen and to send and read input, as the person would
# in System Settings, by writing to macOS's records of the permissions (TCC.db, which GitHub's macOS runners let root
# write). It also writes that the screen recording was allowed lately, so that macOS 15 and later do not ask again
# (the periodic question). gasho-senju itself never does any of this (4rtofl/Gasho.Epic#782「守ること」): on a
# person's Mac, the person allows it.
#
#   macos/ci/grant-tcc.sh <app>...
set -euo pipefail

if [ "${GITHUB_ACTIONS:-}" != true ]; then
  echo "grant-tcc.sh: only for CI's runners (GITHUB_ACTIONS=true): on your own Mac, allow the apps in System Settings" >&2
  exit 1
fi
[ $# -ge 1 ] || { echo "usage: macos/ci/grant-tcc.sh <app>..." >&2; exit 2; }

csrutil status || true
sw_vers
system_db="/Library/Application Support/com.apple.TCC/TCC.db"
user_db="$HOME/Library/Application Support/com.apple.TCC/TCC.db"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
now=$(date +%s)

for app in "$@"; do
  identifier=$(plutil -extract CFBundleIdentifier raw -o - "$app/Contents/Info.plist")
  executable=$(plutil -extract CFBundleExecutable raw -o - "$app/Contents/Info.plist")
  # The app's designated requirement, as TCC keeps it (csreq): the permission holds only for the app so signed.
  requirement=$(codesign -d -r- "$app" 2>&1 | sed -n 's/^designated => //p')
  printf '%s' "$requirement" | csreq -r- -b "$tmp/csreq"
  hex=$(xxd -p "$tmp/csreq" | tr -d '\n')
  for service in kTCCServiceScreenCapture kTCCServiceAccessibility kTCCServicePostEvent kTCCServiceListenEvent; do
    for db in "$system_db" "$user_db"; do
      sudo sqlite3 "$db" "INSERT OR REPLACE INTO access (service, client, client_type, auth_value, auth_reason, auth_version, csreq, flags, last_modified) VALUES ('$service', '$identifier', 0, 2, 4, 1, X'$hex', 0, $now);"
    done
  done
  approvals="$HOME/Library/Group Containers/group.com.apple.replayd/ScreenCaptureApprovals.plist"
  mkdir -p "$(dirname "$approvals")"
  defaults write "${approvals%.plist}" "$app/Contents/MacOS/$executable" -date "3024-01-01 00:00:00 +0000" ||
    echo "grant-tcc.sh: could not write $approvals" >&2
  echo "allowed $identifier ($requirement)"
done
for db in "$system_db" "$user_db"; do
  echo "$db:"
  sudo sqlite3 "$db" "SELECT service, client, auth_value FROM access WHERE client LIKE 'org.4rtofl.%';"
done
