// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! The colors egpui's components draw with: Gasho.Installer's (its src/theme.rs), which are Gasho.GPUI's dark theme.
//! No theme is chosen for one window, so they are constants here.
use gpui::{App, Hsla, px, rgba};

/// `--background`.
const BACKGROUND: u32 = 0x0a0a0aff;
/// `--foreground`.
const FOREGROUND: u32 = 0xfafafaff;
/// `--surface`.
const SURFACE: u32 = 0x121212ff;
/// `--surface-raised`.
const SURFACE_RAISED: u32 = 0x1b1b1bff;
/// `--surface-hover`.
const SURFACE_HOVER: u32 = 0x242424ff;
/// `--primary`.
const PRIMARY: u32 = 0xe5e5e5ff;
/// `--muted-foreground`.
const MUTED_FG: u32 = 0xa1a1a1ff;
/// neutral-500: text dimmer than `--muted-foreground`.
const SUBTLE_FG: u32 = 0x737373ff;
/// `--destructive`.
const DESTRUCTIVE: u32 = 0xff6467ff;
/// `--border`: white at 10%.
const BORDER: u32 = 0xffffff1a;
/// `--border-hover`: white at 22%.
const BORDER_HOVER: u32 = 0xffffff38;
/// `--ring` at half its alpha.
const RING: u32 = 0x73737380;
/// `--radius`: egpui's `rounded_sm` to `rounded_2xl` are then Gasho's.
const RADIUS: f32 = 10.0;

fn color(value: u32) -> Hsla {
    rgba(value).into()
}

fn egpui_theme() -> egpui::Theme {
    let primary = color(PRIMARY);
    egpui::Theme {
        bg: color(BACKGROUND),
        surface: color(SURFACE),
        surface_hover: color(SURFACE_HOVER),
        surface_raised: color(SURFACE_RAISED),
        border: color(BORDER),
        border_hover: color(BORDER_HOVER),
        border_subtle: color(BORDER),
        text_primary: color(FOREGROUND),
        text_secondary: color(MUTED_FG),
        text_subtle: color(MUTED_FG),
        text_muted: color(SUBTLE_FG),
        text_disabled: color(SUBTLE_FG),
        accent: primary,
        accent_subtle: primary.opacity(0.06),
        accent_glow: primary.opacity(0.08),
        accent_ring: color(RING),
        indicator_active: color(RING),
        destructive: color(DESTRUCTIVE),
        // The system's own UI font: egpui's Geist and JetBrains Mono are not loaded (`egpui::init`).
        font_sans: ".SystemUIFont".into(),
        font_mono: "Consolas".into(),
        radius: px(RADIUS),
        ..egpui::Theme::dark()
    }
}

/// Tailwind's amber-400: what the person has to see to.
pub(crate) fn warning() -> Hsla {
    color(0xfbbf24ff)
}

/// Sets egpui's theme, which its components draw with.
pub(crate) fn set(cx: &mut App) {
    cx.set_global(egpui_theme());
}
