#!/bin/bash
# SPDX-FileCopyrightText: 2026 4rtofl
#
# SPDX-License-Identifier: MPL-2.0

# Notarizes a macOS app signed with Developer ID (macos/scripts/sign.sh) and staples the ticket to it, so that
# Gatekeeper opens it on any Mac without the network. Releases do this (4rtofl/Gasho.Senju#5).
#
#   macos/scripts/notarize.sh <app> [<zip>]
#
# With APPLE_NOTARY_KEY (the App Store Connect API key, the .p8's text), APPLE_NOTARY_KEY_ID and
# APPLE_NOTARY_ISSUER_ID. Without APPLE_NOTARY_KEY, it says so and does nothing (the app is not notarized). With
# <zip>, it also puts the stapled app in <zip> (ditto's, as macOS's Archive Utility reads it).
set -euo pipefail

die() {
  echo "notarize.sh: $*" >&2
  exit 1
}

[ $# -ge 1 ] && [ $# -le 2 ] || die "usage: macos/scripts/notarize.sh <app> [<zip>]"
app=$1
zip=${2:-}
[ -d "$app/Contents/MacOS" ] || die "$app is not an app"

if [ -z "${APPLE_NOTARY_KEY:-}" ]; then
  echo "notarize.sh: no APPLE_NOTARY_KEY: $app is not notarized"
  exit 0
fi
[ -n "${APPLE_NOTARY_KEY_ID:-}" ] || die "APPLE_NOTARY_KEY is set, but not APPLE_NOTARY_KEY_ID"
[ -n "${APPLE_NOTARY_ISSUER_ID:-}" ] || die "APPLE_NOTARY_KEY is set, but not APPLE_NOTARY_ISSUER_ID"
# Only Developer ID's signature, with the hardened runtime and a timestamp, is notarized.
case "$(codesign -d -r- "$app" 2>&1 | grep '^designated => ')" in
  *"anchor apple generic"*) ;;
  *) die "$app is not signed with Developer ID (macos/scripts/sign.sh with APPLE_DEVELOPER_ID_P12)" ;;
esac

tmp=$(mktemp -d "${TMPDIR:-/tmp}/gasho-notary.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
(umask 077 && printf '%s\n' "$APPLE_NOTARY_KEY" > "$tmp/AuthKey.p8")
auth=(--key "$tmp/AuthKey.p8" --key-id "$APPLE_NOTARY_KEY_ID" --issuer "$APPLE_NOTARY_ISSUER_ID")

ditto -c -k --sequesterRsrc --keepParent "$app" "$tmp/submit.zip"
echo "notarize.sh: submitting $app (this takes some minutes)"
xcrun notarytool submit "$tmp/submit.zip" "${auth[@]}" --wait --timeout 30m --output-format json > "$tmp/result.json" ||
  true
status=$(plutil -extract status raw -o - "$tmp/result.json" 2>/dev/null || echo unknown)
id=$(plutil -extract id raw -o - "$tmp/result.json" 2>/dev/null || true)
if [ "$status" != Accepted ]; then
  cat "$tmp/result.json" >&2 || true
  if [ -n "$id" ]; then xcrun notarytool log "$id" "${auth[@]}" >&2 || true; fi
  die "Apple did not notarize $app ($status)"
fi
echo "notarize.sh: notarized ($id)"

xcrun stapler staple "$app"
xcrun stapler validate "$app"
spctl --assess --type execute --verbose=4 "$app"
if [ -n "$zip" ]; then
  rm -f "$zip"
  ditto -c -k --sequesterRsrc --keepParent "$app" "$zip"
  echo "notarize.sh: put $app in $zip"
fi
