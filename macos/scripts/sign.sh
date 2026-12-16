#!/bin/bash
# SPDX-FileCopyrightText: 2026 4rtofl
#
# SPDX-License-Identifier: MPL-2.0

# Signs a macOS app (macos/scripts/bundle.sh made it) with the hardened runtime and the identifier of its Info.plist,
# so that its designated requirement (`codesign -d -r-`) is the same in every version. macOS (TCC) keeps what the
# person allowed the app (the screen recording, the accessibility) by that requirement and the identifier: with it the
# same, a new version keeps the permissions, as gasho-daemon does (Gasho.Daemon's scripts/sign.ts).
#
#   macos/scripts/sign.sh <app>
#       With APPLE_DEVELOPER_ID_P12 (the .p12 of a Developer ID Application certificate and its key, in base64) and
#       APPLE_DEVELOPER_ID_PASSWORD: signs with Developer ID, with a timestamp, for the notarization
#       (macos/scripts/notarize.sh). Its designated requirement names the team (APPLE_TEAM_ID, checked when set), not
#       the certificate: a renewed certificate keeps the permissions too.
#       Otherwise, with GASHO_SENJU_SIGNING_P12 and GASHO_SENJU_SIGNING_PASSWORD (a certificate made by `sign.sh key`):
#       its requirement names that certificate (certificate leaf = H"<SHA-1>"), as gasho-daemon's.
#   macos/scripts/sign.sh key <dir> [--name NAME] [--env FILE]
#       Makes a certificate for code signing, signed by itself: <dir>/signing.p12 and its password in <dir>/password.
#       With --env, adds GASHO_SENJU_SIGNING_P12=… and GASHO_SENJU_SIGNING_PASSWORD=… to FILE ($GITHUB_ENV: CI signs
#       with one it makes when it has no Developer ID).
#
# One at a time: it changes the keychains' search list while it signs, and puts it back.
set -euo pipefail

DAYS=36500

die() {
  echo "sign.sh: $*" >&2
  exit 1
}

make_key() {
  local dir=$1 name=$2 env=$3
  mkdir -p "$dir"
  chmod 700 "$dir"
  cat > "$dir/certificate.cnf" <<CNF
[req]
distinguished_name = dn
x509_extensions = ext
prompt = no
[dn]
CN = $name
[ext]
basicConstraints = critical, CA:false
keyUsage = critical, digitalSignature
extendedKeyUsage = critical, codeSigning
CNF
  (umask 077 && openssl rand -base64 24 | tr -d '\n=+/' > "$dir/password")
  openssl req -x509 -newkey rsa:2048 -nodes -days "$DAYS" -config "$dir/certificate.cnf" \
    -keyout "$dir/key.pem" -out "$dir/certificate.pem" 2>/dev/null
  chmod 600 "$dir/key.pem"
  # The ciphers macOS's `security import` reads: it does not read what OpenSSL 3 and later make by default ("MAC
  # verification failed").
  openssl pkcs12 -export -inkey "$dir/key.pem" -in "$dir/certificate.pem" -name "$name" \
    -out "$dir/signing.p12" -passout "file:$dir/password" \
    -certpbe PBE-SHA1-3DES -keypbe PBE-SHA1-3DES -macalg sha1
  rm -f "$dir/key.pem"
  if [ -n "$env" ]; then
    {
      echo "GASHO_SENJU_SIGNING_P12=$(base64 < "$dir/signing.p12" | tr -d '\n')"
      echo "GASHO_SENJU_SIGNING_PASSWORD=$(cat "$dir/password")"
    } >> "$env"
    echo "made $dir/signing.p12 ($name), in $env"
  else
    echo "made $dir/signing.p12 ($name) and its password in $dir/password"
  fi
}

sign() {
  local app=$1
  [ -d "$app/Contents/MacOS" ] || die "$app is not an app"
  local identifier
  identifier=$(plutil -extract CFBundleIdentifier raw -o - "$app/Contents/Info.plist")
  local p12 password developer_id
  if [ -n "${APPLE_DEVELOPER_ID_P12:-}" ]; then
    p12=$APPLE_DEVELOPER_ID_P12
    password=${APPLE_DEVELOPER_ID_PASSWORD:-}
    developer_id=1
  elif [ -n "${GASHO_SENJU_SIGNING_P12:-}" ]; then
    p12=$GASHO_SENJU_SIGNING_P12
    password=${GASHO_SENJU_SIGNING_PASSWORD:-}
    developer_id=
  else
    die "no APPLE_DEVELOPER_ID_P12 nor GASHO_SENJU_SIGNING_P12 to sign with (sign.sh key makes one)"
  fi

  tmp=$(mktemp -d "${TMPDIR:-/tmp}/gasho-signing.XXXXXX")
  keychain="$tmp/signing.keychain-db"
  local pass
  pass=$(openssl rand -hex 16)
  saved=()
  while IFS= read -r line; do
    line=${line#*\"}
    saved+=("${line%\"*}")
  done < <(security list-keychains -d user)
  cleanup() {
    if [ ${#saved[@]} -gt 0 ]; then
      security list-keychains -d user -s "${saved[@]}" || true
    fi
    security delete-keychain "$keychain" 2>/dev/null || true
    rm -rf "$tmp"
  }
  trap cleanup EXIT
  # Meanwhile, Ctrl+C does not end this before the list is put back (it stops codesign, which fails).
  trap '' INT TERM

  (umask 077 && printf '%s' "$p12" | base64 --decode > "$tmp/signing.p12")
  security create-keychain -p "$pass" "$keychain"
  security set-keychain-settings "$keychain"
  security unlock-keychain -p "$pass" "$keychain"
  security import "$tmp/signing.p12" -k "$keychain" -P "$password" -T /usr/bin/codesign >/dev/null
  if [ -n "$developer_id" ]; then
    # The intermediate certificate codesign puts in the signature, when this Mac lacks it.
    if curl -fsS -o "$tmp/DeveloperIDG2CA.cer" https://www.apple.com/certificateauthority/DeveloperIDG2CA.cer; then
      security import "$tmp/DeveloperIDG2CA.cer" -k "$keychain" >/dev/null || true
    fi
  fi
  # codesign may use the key without asking.
  security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$pass" "$keychain" >/dev/null
  local hash
  hash=$(security find-identity -p codesigning "$keychain" | awk '$1 == "1)" { print $2; exit }')
  [ -n "$hash" ] || die "the .p12 has no certificate for code signing with its key"
  # codesign finds a certificate macOS does not trust only in a keychain of the search list.
  security list-keychains -d user -s "$keychain" "${saved[@]}"

  local timestamp=--timestamp=none
  if [ -n "$developer_id" ]; then timestamp=--timestamp; fi
  codesign --force --options runtime "$timestamp" --identifier "$identifier" --keychain "$keychain" \
    --sign "$hash" "$app"
  codesign --verify --strict --deep --verbose=2 "$app"

  local said
  said=$(codesign -d -r- "$app" 2>&1 | grep '^designated => ' || true)
  if [ -n "$developer_id" ]; then
    case "$said" in
      "designated => identifier \"$identifier\" and anchor apple generic and "*"certificate leaf[subject.OU] = "*) ;;
      *) die "$app was signed, but its designated requirement is not Developer ID's: $said" ;;
    esac
    if [ -n "${APPLE_TEAM_ID:-}" ]; then
      case "$said" in
        *"certificate leaf[subject.OU] = $APPLE_TEAM_ID" | *"certificate leaf[subject.OU] = \"$APPLE_TEAM_ID\"") ;;
        *) die "$app was signed by another team than APPLE_TEAM_ID ($APPLE_TEAM_ID): $said" ;;
      esac
    fi
  else
    local lower
    lower=$(printf '%s' "$hash" | tr 'A-F' 'a-f')
    [ "$said" = "designated => identifier \"$identifier\" and certificate leaf = H\"$lower\"" ] ||
      die "$app was signed, but its designated requirement is $said"
  fi
  echo "signed $app: $said"
}

case "${1:-}" in
  key)
    shift
    [ $# -ge 1 ] || die "usage: sign.sh key <dir> [--name NAME] [--env FILE]"
    dir=$1
    shift
    name="Gasho Senju"
    env=
    while [ $# -gt 0 ]; do
      case "$1" in
        --name) name=$2; shift 2 ;;
        --env) env=$2; shift 2 ;;
        *) die "unknown option $1" ;;
      esac
    done
    make_key "$dir" "$name" "$env"
    ;;
  "" | -*)
    echo "usage: macos/scripts/sign.sh <app> | macos/scripts/sign.sh key <dir> [--name NAME] [--env FILE]" >&2
    exit 2
    ;;
  *)
    [ $# -eq 1 ] || die "usage: sign.sh <app>"
    sign "$1"
    ;;
esac
