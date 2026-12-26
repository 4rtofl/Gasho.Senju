#!/bin/sh
# SPDX-FileCopyrightText: 2026 4rtofl
#
# SPDX-License-Identifier: MPL-2.0

# Makes the container ubuntu:22.04 ready to build gasho-senju for linux-x64 as a release does (release.yml and
# build.yml): the C compiler and linker, PipeWire's library and headers and clang for the Wayland part (bindgen), and
# Rust by rustup (rust-toolchain.toml picks the version). Built on Ubuntu 22.04, the program needs glibc 2.35 at most,
# and runs on Ubuntu 22.04, Debian 12 and later (native.ts checks it). Run as root, in the container only.
#
# SPA's headers are replaced (4rtofl/Gasho.Senju#5):
#   - why: the crate libspa 0.10.1 uses, without a feature to leave them out, what Ubuntu 22.04's SPA headers (PipeWire
#     0.3.48) lack: the functions spa_meta_first and spa_meta_region_is_valid, and the field flags of
#     spa_video_info_raw. It does not build with them
#   - with what: the headers of Ubuntu 24.04's libspa-0.2-dev 1.0.5-1 (noble's release pocket, which does not change),
#     its .deb checked by its SHA-256 (SPA_DEB_SHA256) besides apt's signature. Only the headers are put over Ubuntu
#     22.04's; nothing of noble is installed. SPA is headers alone (no library: its functions are inline, built into
#     the program), and flags sits in what was padding between format and modifier, so this changes nothing the
#     program needs when it runs. PipeWire's library and headers stay 0.3.48's: the program links with it and needs no
#     symbol newer than Ubuntu 22.04 has (it is linked with BIND_NOW, which native.ts checks, so a missing one stops it
#     as it starts: build.yml's run job starts it on Ubuntu 22.04 with PipeWire 0.3.48, and on machines with 1.x)
#   - until when: until the crate libspa builds with PipeWire 0.3.48's headers again (its features leave out what is
#     newer), or until the releases leave Ubuntu 22.04 (then build on Ubuntu 24.04 or Debian 13 as it is). Remove this
#     part then, and docs/release.md's and CONTRIBUTING.md's lines on it
set -eu
export DEBIAN_FRONTEND=noninteractive
apt-get update
apt-get install -y --no-install-recommends \
  ca-certificates curl git build-essential pkg-config libpipewire-0.3-dev clang libclang-dev

# noble's packages are not installed (pinned below 0): one is downloaded, its signature checked by apt, and only its
# headers are put over Ubuntu 22.04's.
echo "deb http://archive.ubuntu.com/ubuntu noble main" > /etc/apt/sources.list.d/noble.list
printf 'Package: *\nPin: release n=noble\nPin-Priority: -1\n' > /etc/apt/preferences.d/noble
apt-get update
SPA_DEB=libspa-0.2-dev_1.0.5-1_amd64.deb
SPA_DEB_SHA256=6c99d162e23e13cacf8bc3edc312c60545281078398e52e34dc5ebb4209649dc
spa=$(mktemp -d)
(cd "$spa" && apt-get download libspa-0.2-dev=1.0.5-1)
echo "$SPA_DEB_SHA256  $spa/$SPA_DEB" | sha256sum -c -
dpkg-deb -x "$spa/$SPA_DEB" "$spa/root"
rm -rf /usr/include/spa-0.2/spa
cp -a "$spa/root/usr/include/spa-0.2/spa" /usr/include/spa-0.2/spa
rm -rf "$spa" /etc/apt/sources.list.d/noble.list /etc/apt/preferences.d/noble
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain none
if [ -n "${GITHUB_PATH:-}" ]; then
  echo "$HOME/.cargo/bin" >> "$GITHUB_PATH"
fi
