// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! The screens: the monitors of the desktop, in the system's coordinates (the screens' own pixels, the process being
//! Per-Monitor DPI Aware v2), with their scale and the names their monitors give.
use std::collections::HashMap;

use gasho_senju_core::platform::{Display, Failure, Result};
use windows::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
    DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_SOURCE_DEVICE_NAME, DISPLAYCONFIG_TARGET_DEVICE_NAME, DisplayConfigGetDeviceInfo,
    GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
};
use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;
use windows::core::BOOL;

/// A UTF-16 string up to its first NUL.
pub(crate) fn wide(s: &[u16]) -> String {
    let end = s.iter().position(|c| *c == 0).unwrap_or(s.len());
    String::from_utf16_lossy(&s[..end])
}

/// The monitors' names ("DELL U2723QE"), by their GDI names ("\\.\DISPLAY1").
fn friendly_names() -> HashMap<String, String> {
    let mut names = HashMap::new();
    let (mut np, mut nm) = (0u32, 0u32);
    if unsafe { GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm) }.is_err() {
        return names;
    }
    let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
    let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
    if unsafe {
        QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut np,
            paths.as_mut_ptr(),
            &mut nm,
            modes.as_mut_ptr(),
            None,
        )
    }
    .is_err()
    {
        return names;
    }
    for p in &paths[..np as usize] {
        let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                adapterId: p.sourceInfo.adapterId,
                id: p.sourceInfo.id,
            },
            ..Default::default()
        };
        let mut target = DISPLAYCONFIG_TARGET_DEVICE_NAME {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
                size: size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
                adapterId: p.targetInfo.adapterId,
                id: p.targetInfo.id,
            },
            ..Default::default()
        };
        if unsafe { DisplayConfigGetDeviceInfo(&mut source.header) } != 0
            || unsafe { DisplayConfigGetDeviceInfo(&mut target.header) } != 0
        {
            continue;
        }
        let name = wide(&target.monitorFriendlyDeviceName);
        if !name.is_empty() {
            names.entry(wide(&source.viewGdiDeviceName)).or_insert(name);
        }
    }
    names
}

unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, out: LPARAM) -> BOOL {
    let out = unsafe { &mut *(out.0 as *mut Vec<(HMONITOR, MONITORINFOEXW)>) };
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    if unsafe { GetMonitorInfoW(m, &mut info.monitorInfo) }.as_bool() {
        out.push((m, info));
    }
    true.into()
}

/// The GDI name of a monitor ("\\.\DISPLAY1") as its id: "DISPLAY1".
pub(crate) fn id_of(device: &str) -> String {
    device.trim_start_matches(r"\\.\").to_string()
}

pub(crate) fn displays() -> Result<Vec<Display>> {
    let mut found: Vec<(HMONITOR, MONITORINFOEXW)> = Vec::new();
    if !unsafe { EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut found as *mut _ as isize)) }.as_bool() {
        return Err(Failure::Failed(
            "画面の一覧を読めませんでした（EnumDisplayMonitors）。".into(),
        ));
    }
    if found.is_empty() {
        return Err(Failure::NeedsHuman(
            "画面が 1 つも見つかりません（画面が消えているか、セッションが切れています）。".into(),
        ));
    }
    let names = friendly_names();
    let mut out: Vec<Display> = found
        .iter()
        .map(|(m, info)| {
            let device = wide(&info.szDevice);
            let r = info.monitorInfo.rcMonitor;
            let (mut dx, mut dy) = (0u32, 0u32);
            let scale = unsafe { GetDpiForMonitor(*m, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) }
                .ok()
                .filter(|_| dx > 0)
                .map(|_| f64::from(dx) / 96.0);
            Display {
                id: id_of(&device),
                name: names.get(&device).cloned(),
                primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
                x: r.left,
                y: r.top,
                width: (r.right - r.left).max(0) as u32,
                height: (r.bottom - r.top).max(0) as u32,
                scale,
            }
        })
        .collect();
    if !out.iter().any(|d| d.primary) {
        out[0].primary = true;
    }
    out.sort_by_key(|d| (!d.primary, d.x, d.y));
    Ok(out)
}
