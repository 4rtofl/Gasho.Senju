// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! When gasho-senju waits for the person: the session is locked, the input desktop is not the person's (the secure
//! desktop of UAC, the lock screen, Ctrl+Alt+Del), or the window in front (or under the pointer) is of a process at a
//! higher integrity level than gasho-senju's (an administrator's, which Windows keeps gasho-senju's input from: UIPI).
//! gasho-senju does not go past them (uiAccess is not used): the person has to.
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, POINT};
use windows::Win32::Security::{
    GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TOKEN_ELEVATION_TYPE, TOKEN_MANDATORY_LABEL,
    TOKEN_QUERY, TokenElevationType, TokenElevationTypeFull, TokenIntegrityLevel,
};
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, DESKTOP_CONTROL_FLAGS, DESKTOP_READOBJECTS, GetUserObjectInformationW, OpenInputDesktop, UOI_NAME,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GA_ROOT, GetAncestor, GetCursorPos, GetForegroundWindow, GetWindowThreadProcessId, WindowFromPoint,
};
use windows::core::PWSTR;

use crate::Shared;

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// The integrity level of a process's token (its RID: 0x2000 medium, 0x3000 high, 0x4000 system).
fn integrity(token: HANDLE) -> Option<u32> {
    let mut len = 0u32;
    let _ = unsafe { GetTokenInformation(token, TokenIntegrityLevel, None, 0, &mut len) };
    if len == 0 {
        return None;
    }
    let mut buf = vec![0u64; (len as usize).div_ceil(8)];
    unsafe { GetTokenInformation(token, TokenIntegrityLevel, Some(buf.as_mut_ptr().cast()), len, &mut len) }.ok()?;
    let label = unsafe { &*(buf.as_ptr() as *const TOKEN_MANDATORY_LABEL) };
    let sid = label.Label.Sid;
    unsafe {
        let count = *GetSidSubAuthorityCount(sid);
        (count > 0).then(|| *GetSidSubAuthority(sid, u32::from(count) - 1))
    }
}

fn own_token() -> Option<Handle> {
    let mut t = HANDLE::default();
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut t) }.ok()?;
    Some(Handle(t))
}

fn own_integrity() -> Option<u32> {
    own_token().and_then(|t| integrity(t.0))
}

/// gasho-senju is not run as an administrator: it would operate the administrator's windows, and the person decides
/// on those. Where UAC is off, every process of an administrator is such, and nothing is above gasho-senju.
pub(crate) fn check_own_elevation() -> Result<(), String> {
    let Some(t) = own_token() else { return Ok(()) };
    let mut kind = TOKEN_ELEVATION_TYPE::default();
    let mut len = 0u32;
    let read = unsafe {
        GetTokenInformation(
            t.0,
            TokenElevationType,
            Some((&mut kind as *mut TOKEN_ELEVATION_TYPE).cast()),
            size_of::<TOKEN_ELEVATION_TYPE>() as u32,
            &mut len,
        )
    };
    if read.is_ok() && kind == TokenElevationTypeFull {
        return Err(
            "gasho-senju runs as an administrator (elevated by UAC): it would operate the administrator's windows. Run it as the person, not elevated"
                .into(),
        );
    }
    Ok(())
}

/// The program of a process, for people ("mmc.exe").
fn program(process: HANDLE) -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    unsafe { QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len) }.ok()?;
    let path = String::from_utf16_lossy(&buf[..len as usize]);
    Some(path.rsplit('\\').next().unwrap_or(&path).to_string())
}

/// Why gasho-senju cannot operate a window: its process is above gasho-senju's integrity level, or cannot even be
/// asked (a protected process, or the system's).
fn above(w: HWND) -> Option<String> {
    if w.is_invalid() {
        return None;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(w, Some(&mut pid)) };
    if pid == 0 || pid == unsafe { GetCurrentProcessId() } {
        return None;
    }
    let what = |name: Option<String>| {
        let name = name.map(|n| format!("（{n}）")).unwrap_or_default();
        format!(
            "管理者の権限で動く窓{name}が操作の先にあります。Windows はこの窓への gasho-senju の入力を通さず、gasho-senju もこの窓は操作しません。人がこの窓を済ませるか閉じて、ほかの窓を前に出してください。"
        )
    };
    let Ok(p) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return Some(what(None));
    };
    let p = Handle(p);
    let name = program(p.0);
    let mut t = HANDLE::default();
    if unsafe { OpenProcessToken(p.0, TOKEN_QUERY, &mut t) }.is_err() {
        return Some(what(name));
    }
    let t = Handle(t);
    match (integrity(t.0), own_integrity()) {
        (Some(theirs), Some(ours)) if theirs > ours => Some(what(name)),
        (None, _) => Some(what(name)),
        _ => None,
    }
}

/// The window in front is one gasho-senju may not operate.
pub(crate) fn foreground() -> Option<String> {
    above(unsafe { GetForegroundWindow() })
}

/// The window under the pointer is one gasho-senju may not operate.
pub(crate) fn window_at_cursor() -> Option<String> {
    let mut at = POINT::default();
    unsafe { GetCursorPos(&mut at) }.ok()?;
    let w = unsafe { WindowFromPoint(at) };
    above(unsafe { GetAncestor(w, GA_ROOT) })
}

/// The input desktop is not the person's ("Default"): the secure desktop (UAC, Ctrl+Alt+Del) or the lock screen's.
fn desktop() -> Option<String> {
    let secure = |name: &str| {
        format!(
            "ロック画面か、UAC の確認などの安全な画面{name}が出ています。gasho-senju はこの画面を操作しません。人が済ませてください。"
        )
    };
    let Ok(d) = (unsafe { OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS) }) else {
        return Some(secure(""));
    };
    let mut buf = [0u16; 256];
    let mut len = 0u32;
    let read = unsafe {
        GetUserObjectInformationW(
            HANDLE(d.0),
            UOI_NAME,
            Some(buf.as_mut_ptr().cast()),
            (buf.len() * 2) as u32,
            Some(&mut len),
        )
    };
    let _ = unsafe { CloseDesktop(d) };
    read.ok()?;
    let name = crate::displays::wide(&buf);
    (!name.eq_ignore_ascii_case("Default")).then(|| secure(&format!("（{name}）")))
}

/// What gasho-senju waits for the person for now, if anything.
pub(crate) fn needs_human(s: &Shared) -> Option<String> {
    if let Some(why) = s.locked.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        return Some(why);
    }
    desktop().or_else(foreground)
}
