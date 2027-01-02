<!--
SPDX-FileCopyrightText: 2026 4rtofl

SPDX-License-Identifier: MPL-2.0
-->

<p align="center">
  <a href="https://gasho.app/en/">
    <img src="./assets/readme/logo.svg" width="76" height="76" alt="Gasho logo" />
  </a>
</p>

<h1 align="center">Gasho Senju</h1>

<p align="center">
  <strong>A background desktop agent that lets AI coding agents see the screen and drive the mouse and keyboard (Beta).</strong>
</p>

<p align="center">
  <a href="https://github.com/4rtofl/Gasho.Senju/releases"><img src="https://img.shields.io/github/v/release/4rtofl/Gasho.Senju?label=beta&color=08C" alt="Latest release" /></a>
  <img src="https://img.shields.io/badge/license-MPL--2.0-08C" alt="License: MPL-2.0" />
  <img src="https://img.shields.io/badge/macOS%20%7C%20Windows%20%7C%20Linux-4493F8" alt="Supported platforms: macOS, Windows, Linux" />
  <a href="https://github.com/4rtofl/Gasho.Senju"><img src="https://img.shields.io/github/stars/4rtofl/Gasho.Senju?style=flat&label=%E2%98%85&color=08C" alt="GitHub stars" /></a>
</p>

<p align="center">
  <sub><a href="./README.md">日本語</a> · <strong>English</strong></sub>
</p>

<p align="center">
  <a href="#install"><strong>Download</strong></a> ·
  <a href="https://gasho.app/docs/screen/">Docs (ja)</a> ·
  <a href="https://gasho.app/en/">Website</a> ·
  <a href="https://github.com/4rtofl/Gasho.Epic/issues">Issues</a>
</p>

<p align="center">
  <a href="https://gasho.app/en/screen/">
    <img src="./assets/readme/hero-en.webp" width="100%" alt="Illustration of an agent capturing a login page, clicking a button, and checking the error message" />
  </a>
</p>

**Gasho Senju** (`gasho-senju`) lets AI agents launched from [Gasho](https://github.com/4rtofl/Gasho.GPUI) see and control a computer's screen. Install it on the computer you want an agent to control, and the agent can take screenshots, click, and type to check how the app you are developing behaves.

> [!NOTE]
> Gasho Senju is a **Beta** feature. To use it, turn on 「Beta を有効にする」 (Enable Beta) in Gasho's settings, and make sure 「Senju で画面を見て操作する」 (See and control the screen with Senju) is on under 「Beta 機能」 (Beta features).

## What you get

- **Control macOS, Windows, and Linux desktops.** On Linux, it supports X11 as well as GNOME, KDE Plasma, and Hyprland on Wayland. It can type Japanese text, too.
- **You decide what agents may use.** Grant access per device and per session in the Gasho app. The Gasho server blocks anything you have not allowed, so it never reaches the controlled computer.
- **Stop it from the controlled computer.** Press the stop key (`Ctrl+Alt+Shift+S` by default, `Control+Option+Shift+S` on macOS) and every agent action is refused until you press it again. On macOS, Windows, and X11, touching the mouse or keyboard also stops it.
- **OS prompts are left to you.** At macOS screen recording prompts, Windows UAC, a locked screen, and similar points, it refuses actions and waits for a person. On GNOME and KDE Plasma under Wayland, the desktop asks on first launch whether you agree to share and control the screen.
- **Actions are logged locally.** Received commands and their results are written to `senju.jsonl` on the controlled computer. Screenshot images and typed text are not kept there.

> [!IMPORTANT]
> Screenshots cover the whole screen and are sent to the AI service. Typed text is kept in `senju.jsonl` only as its number of characters, but keys pressed one at a time are kept as they are. Close anything you do not want seen, and use test passwords when checking an app. The [screen control docs](https://gasho.app/docs/screen/) (ja) explain where data is kept and how to turn the log off.

On Wayland, whether the stop key is available depends on the desktop. Hyprland has no first-launch consent dialog, and its stop key must first be bound in the Hyprland config. See [differences by environment](./docs/usage.md#linux) (ja).

## How it works

```mermaid
flowchart LR
  agent["AI agent"] --> daemon["gasho-daemon"]
  daemon --> hub["Gasho server<br/>(gasho-hub)"]
  hub -->|"allowed actions only"| senju["gasho-senju<br/>(controlled computer)"]
  senju --> screen["Screen, mouse, keyboard"]
```

`gasho-senju` connects out to your Gasho server and takes commands only from there. It does not listen for incoming connections on the controlled computer.

## Install

First set up [the Gasho server and gasho-daemon](https://gasho.app/docs/) (ja), then generate a pairing code from the "＋" button on the 「端末」 (Devices) screen of the Gasho app.

### macOS / Linux

Run this in a terminal on the computer you want agents to control. It installs and registers `gasho-senju`, which then starts automatically from the next login.

```sh
curl -fsSL https://gasho.4rtofl.org/senju/install.sh |
  sh -s -- --server http://<GASHO_SERVER>:7742 --code <PAIRING_CODE>
```

- **macOS:** On first launch, allow Screen Recording and Accessibility. Then quit Gasho Senju from its menu bar icon and open it again.
- **Linux:** Install the PipeWire library first. Package names are in the [table by distribution](./docs/usage.md#linux) (ja). On Hyprland, starting at login requires a line in `hyprland.conf`.

`http://` traffic is not encrypted. Outside the same machine, Tailscale, or a network you trust, use an `https://` URL.

### Windows

1. Download and extract the zip from the table below, then open `gasho-senju.exe`. Do not run it as administrator.
2. Enter your Gasho server URL and the pairing code in the window that appears.

Once registered, it stays in the notification area. The program is not code-signed, so SmartScreen may show a warning. See the [Windows instructions](./docs/usage.md#windows) (ja) for what to do.

### Download the files directly

Get the latest build from [GitHub Releases](https://github.com/4rtofl/Gasho.Senju/releases/latest):

| Platform | Download | Notes |
| --- | --- | --- |
| **macOS** (Apple Silicon) | [`gasho-senju-darwin-arm64.zip`](https://github.com/4rtofl/Gasho.Senju/releases/latest/download/gasho-senju-darwin-arm64.zip) | macOS 14 or newer. Signed & notarized |
| **Windows** (x64) | [`gasho-senju-windows-x64.zip`](https://github.com/4rtofl/Gasho.Senju/releases/latest/download/gasho-senju-windows-x64.zip) | Windows 10 (1703 or newer) and 11 |
| **Linux** (x86_64) | [`gasho-senju-linux-x64.tar.gz`](https://github.com/4rtofl/Gasho.Senju/releases/latest/download/gasho-senju-linux-x64.tar.gz) | glibc 2.35 or newer, such as Ubuntu 22.04 / Debian 12 or newer |

Steps for registering and starting it by hand are in [docs/usage.md](./docs/usage.md#入れ方) (ja).

## Documentation

The detailed documentation is currently available in Japanese:

- [Screen control (Beta)](https://gasho.app/docs/screen/) (ja): permissions, stop key, and where data is kept
- [Detailed usage by OS and environment](./docs/usage.md) (ja): [macOS](./docs/usage.md#使い方macos), [Windows](./docs/usage.md#使い方windows), [X11](./docs/usage.md#使い方linuxx11), [Wayland](./docs/usage.md#使い方linuxwayland), [Hyprland](./docs/usage.md#使い方linuxhyprland)
- [Getting started with Gasho](https://gasho.app/docs/) (ja)
- [FAQ](https://gasho.app/en/faq/) / [Troubleshooting](https://gasho.app/docs/troubleshooting/) (ja)

## Development & Contributing

Issues and the rules shared by all Gasho repositories are managed in [4rtofl/Gasho.Epic](https://github.com/4rtofl/Gasho.Epic). The documents below are in Japanese.

- Contribution guidelines & CI checks: [CONTRIBUTING.md](./CONTRIBUTING.md)
- Building from source & code layout: [docs/development.md](./docs/development.md)
- Release process, signing & notarization: [docs/release.md](./docs/release.md)

## License

Licensed under the [Mozilla Public License 2.0 (MPL-2.0)](./LICENSE). Files under other licenses, such as the logo, are listed in [`REUSE.toml`](./REUSE.toml), and the license texts are in [`LICENSES/`](./LICENSES/).
