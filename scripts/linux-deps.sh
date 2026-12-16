#!/bin/sh
# SPDX-FileCopyrightText: 2026 4rtofl
#
# SPDX-License-Identifier: MPL-2.0

# Makes the container ubuntu:22.04 ready to build gasho-senju for linux-x64 as a release does (release.yml and
# build.yml): the C compiler and linker, PipeWire's library and headers and clang for the Wayland part (bindgen), and
# Rust by rustup (rust-toolchain.toml picks the version). Built on Ubuntu 22.04, the program needs glibc 2.35 at most,
# and runs on Ubuntu 22.04, Debian 12 and later (native.ts checks it). Run as root, in the container only.
set -eu
export DEBIAN_FRONTEND=noninteractive
apt-get update
apt-get install -y --no-install-recommends \
  ca-certificates curl git build-essential pkg-config libpipewire-0.3-dev clang libclang-dev
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain none
if [ -n "${GITHUB_PATH:-}" ]; then
  echo "$HOME/.cargo/bin" >> "$GITHUB_PATH"
fi
