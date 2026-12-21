# SPDX-FileCopyrightText: 2026 4rtofl
#
# SPDX-License-Identifier: MPL-2.0

# gasho-senju の設計（AEL v0.3.0。4rtofl/Gasho.Epic#1200）。CI の ael の job が、ael check でコードと突き合わせる
[package]
name = "gasho_senju"
edition = "v0.13.3"
version = "0.1.0"

[dependencies]
ael = { path = ".gen/ael" }
packs = { path = ".gen/packs" }

