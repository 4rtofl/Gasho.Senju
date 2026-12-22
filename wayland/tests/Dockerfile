# SPDX-FileCopyrightText: 2026 4rtofl
#
# SPDX-License-Identifier: MPL-2.0

# The Wayland test's machine (wayland/tests/desktop.sh): Debian trixie, with KDE's desktop (kwin 6.3) and GNOME's
# (gnome-shell 48) each with its portal, D-Bus and PipeWire, and what builds gasho-senju (PipeWire's C library and
# clang, for its bindings). Built in CI and on a machine without those packages:
#
#   docker build -t gasho-senju-wayland-test wayland/tests
FROM debian:trixie
ENV DEBIAN_FRONTEND=noninteractive
# kwin-common has kwin's plugins (the screencast's among them); qt6-wayland, the Qt that KDE's portal shows its
# questions with. kbuildsycoca6 (with kwin) finds the portal's .desktop file, which gives it kwin's restricted
# interfaces. libgl1-mesa-dri renders kwin's output with OpenGL, which its screencast needs. gnome-shell asks
# systemd-logind for its session: python3-dbusmock stands in for it, in the test's desktop. python3-dbus runs the
# stand-ins for GNOME Settings' dialog of the shortcuts (shortcuts-provider.py) and for GNOME's lock (screensaver.py).
# libkscreen-bin's kscreen-doctor changes KDE's screen.
RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates curl build-essential pkg-config clang libclang-dev libpipewire-0.3-dev \
    dbus dbus-bin libglib2.0-bin pipewire pipewire-bin wireplumber \
    kwin-wayland kwin-common kwin-data xdg-desktop-portal xdg-desktop-portal-kde qt6-wayland libgl1-mesa-dri \
    libkscreen-bin \
    gnome-shell xdg-desktop-portal-gnome gnome-settings-daemon-common python3-dbusmock python3-dbus python3-gi \
    locales-all git procps psmisc \
    && rm -rf /var/lib/apt/lists/*
# The Rust of rust-toolchain.toml.
RUN curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain 1.100.1 -c rustfmt -c clippy
ENV PATH=/root/.cargo/bin:$PATH CARGO_HOME=/root/.cargo RUSTUP_HOME=/root/.rustup
