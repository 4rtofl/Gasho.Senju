// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! On Windows, puts gasho-senju.manifest into the program (MSVC's linker): it declares the program Per-Monitor DPI
//! Aware v2, so that the system's coordinates are the screens' own pixels, and run as the person who starts it (UAC's
//! asInvoker, which the linker adds).
fn main() {
    println!("cargo:rerun-if-changed=gasho-senju.manifest");
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if os == "windows" && env == "msvc" {
        let manifest = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets it"))
            .join("gasho-senju.manifest");
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}", manifest.display());
    }
}
