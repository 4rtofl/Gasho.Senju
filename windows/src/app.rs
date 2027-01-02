// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! What gasho-senju needs around it on Windows, as a program of the GUI subsystem that is opened by a double click as
//! often as from a console (4rtofl/Gasho.Epic#1087): the console it was started from, if any; one gasho-senju for a
//! registration; the start at logon (HKCU's Run, which needs no administrator); and the windows that tell the person
//! what went wrong, register it, and choose its stop key.
use std::path::Path;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, GENERIC_READ, GENERIC_WRITE,
    GetLastError, HANDLE, LPARAM, WIN32_ERROR, WPARAM,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::Console::{
    ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ, RRF_RT_REG_SZ, RegCloseKey,
    RegCreateKeyExW, RegDeleteKeyValueW, RegGetValueW, RegSetValueExW,
};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, MB_ICONINFORMATION, MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MessageBoxW, PostMessageW,
};
use windows::core::{PCWSTR, w};

pub use crate::register::{
    Ended, Keep, REGISTER_WINDOW, REJECTED, Register, Registering, open_register_window, register_by_command,
    register_window,
};
pub use crate::stop_key::{Apply, stop_key_window};
use crate::ui::wide;

fn reaches(h: Result<HANDLE, windows::core::Error>) -> bool {
    h.is_ok_and(|h| !h.is_invalid() && !h.0.is_null())
}

/// Joins the console of the process that started gasho-senju (PowerShell, cmd), so that what it writes is seen there,
/// as a program of the console subsystem would be. Output already sent elsewhere (a pipe, a file) stays there. Whether
/// anyone sees the standard error: without it (a double click, the start at logon), the person is told in a window.
pub fn attach_console() -> bool {
    let had = |id: STD_HANDLE| reaches(unsafe { GetStdHandle(id) });
    let (out, err) = (had(STD_OUTPUT_HANDLE), had(STD_ERROR_HANDLE));
    let attached = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) }.is_ok();
    if attached {
        for (id, had) in [(STD_OUTPUT_HANDLE, out), (STD_ERROR_HANDLE, err)] {
            if had {
                continue;
            }
            let console = unsafe {
                CreateFileW(
                    w!("CONOUT$"),
                    (GENERIC_READ | GENERIC_WRITE).0,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    None,
                    OPEN_EXISTING,
                    FILE_FLAGS_AND_ATTRIBUTES(0),
                    None,
                )
            };
            if let Ok(h) = console {
                let _ = unsafe { SetStdHandle(id, h) };
            }
        }
    }
    attached || err
}

/// Whether what is written to the standard output goes anywhere, once `attach_console` has been called.
pub fn stdout_is_somewhere() -> bool {
    reaches(unsafe { GetStdHandle(STD_OUTPUT_HANDLE) })
}

/// Tells the person in a window, and waits until they close it.
pub fn message_box(text: &str, warning: bool) {
    let text = wide(text);
    let icon = if warning { MB_ICONWARNING } else { MB_ICONINFORMATION };
    let _ = unsafe {
        MessageBoxW(
            None,
            PCWSTR(text.as_ptr()),
            w!("gasho-senju"),
            MB_OK | icon | MB_SETFOREGROUND,
        )
    };
}

/// Why gasho-senju does not run as it was started, for people: it was run as an administrator (elevated by UAC).
pub fn elevated() -> Option<String> {
    crate::guard::check_own_elevation().err().map(|_| {
        "gasho-senju は、管理者として（UAC で昇格して）開かれたので、動きません。管理者の権限で動くと、管理者の窓まで操作してしまうからです。管理者としてでなく、普通に開いてください。".to_string()
    })
}

/// The name of a registration's gasho-senju: the same file is the same registration (the hidden window's title and
/// the mutex carry it).
pub fn instance(registration: &Path) -> String {
    // FNV-1a, of the path as Windows compares it (without case).
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in registration.to_string_lossy().to_lowercase().bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// Whether this gasho-senju is the only one of its registration.
#[derive(Debug, PartialEq, Eq)]
pub enum Single {
    /// It is: the mutex is held until the process ends.
    Only,
    /// Another runs (in this session or another, as this person or another one that holds the mutex).
    Running,
    /// It cannot tell: why. gasho-senju does not run then, so that two do not connect.
    Unknown(String),
}

/// What CreateMutexW's answer means: made (`Ok(false)`), there already (`Ok(true)`), or not made (its error).
pub fn single_of(made: Result<bool, WIN32_ERROR>) -> Single {
    match made {
        Ok(false) => Single::Only,
        Ok(true) => Single::Running,
        // Another one holds it where this one cannot open it.
        Err(e) if e == ERROR_ACCESS_DENIED => Single::Running,
        Err(e) => Single::Unknown(format!(
            "cannot tell whether another gasho-senju runs (CreateMutexW: {})",
            windows::core::Error::from(e.to_hresult())
        )),
    }
}

/// Takes the registration's mutex in the global namespace, so that one registration connects once on this machine,
/// in every session (a remote desktop's too). Only names a mutex: it needs no privilege.
pub fn single(instance: &str) -> Single {
    let name = wide(&format!("Global\\GashoSenju-{instance}"));
    let made = unsafe { CreateMutexW(None, false, PCWSTR(name.as_ptr())) };
    let last = unsafe { GetLastError() };
    single_of(match made {
        // The handle is kept as long as the process lives.
        Ok(_) => Ok(last == ERROR_ALREADY_EXISTS),
        Err(e) => Err(WIN32_ERROR::from_error(&e).unwrap_or(last)),
    })
}

/// As [`single`], for a gasho-senju that an update started in place of the one that ran (4rtofl/Gasho.Epic#1979): that
/// one ends once it has started this one, so this one waits up to `within` for its mutex to go.
pub fn single_within(instance: &str, within: Duration) -> Single {
    let name = wide(&format!("Global\\GashoSenju-{instance}"));
    let end = Instant::now() + within;
    loop {
        let made = unsafe { CreateMutexW(None, false, PCWSTR(name.as_ptr())) };
        let last = unsafe { GetLastError() };
        match made {
            Ok(h) if last == ERROR_ALREADY_EXISTS && Instant::now() < end => {
                // Not kept: held here, the mutex would stay after the one before ended.
                let _ = unsafe { CloseHandle(h) };
                std::thread::sleep(Duration::from_millis(100));
            }
            Ok(_) => return single_of(Ok(last == ERROR_ALREADY_EXISTS)),
            Err(e) => return single_of(Err(WIN32_ERROR::from_error(&e).unwrap_or(last))),
        }
    }
}

/// Has the gasho-senju that runs for `instance` tell the person it does: whether it was found (it may still be
/// starting, with its window to register open).
pub fn tell_running(instance: &str) -> bool {
    let title = wide(&format!("gasho-senju {instance}"));
    let Ok(w) = (unsafe { FindWindowW(w!("GashoSenju"), PCWSTR(title.as_ptr())) }) else {
        return false;
    };
    unsafe { PostMessageW(Some(w), crate::shell::running_message(), WPARAM(0), LPARAM(0)) }.is_ok()
}

/// Where Windows starts the person's programs at logon, without an administrator.
pub const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// gasho-senju's value in it.
pub const RUN_NAME: &str = "Gasho Senju";

fn error(what: &str, e: WIN32_ERROR) -> String {
    format!("{what}: {}", windows::core::Error::from(e.to_hresult()))
}

/// A text value of HKCU's `key`.
pub fn run_value(key: &str, name: &str) -> Option<String> {
    let (key, name) = (wide(key), wide(name));
    let mut len = 0u32;
    let read = |buf: Option<*mut core::ffi::c_void>, len: &mut u32| unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            buf,
            Some(len as *mut u32),
        )
    };
    if read(None, &mut len).is_err() || len == 0 {
        return None;
    }
    let mut buf = vec![0u16; (len as usize).div_ceil(2)];
    if read(Some(buf.as_mut_ptr().cast()), &mut len).is_err() {
        return None;
    }
    let n = buf.iter().position(|&u| u == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..n]))
}

/// Sets a text value of HKCU's `key` (making the key), or takes it away (`None`; not there is fine).
pub fn set_run_value(key: &str, name: &str, value: Option<&str>) -> Result<(), String> {
    let (key_w, name_w) = (wide(key), wide(name));
    let Some(value) = value else {
        let e = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, PCWSTR(key_w.as_ptr()), PCWSTR(name_w.as_ptr())) };
        return if e.is_ok() || e == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            Err(error(&format!(r"HKCU\{key}"), e))
        };
    };
    let mut k = HKEY::default();
    let e = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(key_w.as_ptr()),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut k,
            None,
        )
    };
    if e.is_err() {
        return Err(error(&format!(r"HKCU\{key}"), e));
    }
    let data: Vec<u8> = wide(value).iter().flat_map(|u| u.to_le_bytes()).collect();
    let e = unsafe { RegSetValueExW(k, PCWSTR(name_w.as_ptr()), None, REG_SZ, Some(&data)) };
    let _ = unsafe { RegCloseKey(k) };
    if e.is_err() {
        return Err(error(&format!(r"HKCU\{key}\{name}"), e));
    }
    Ok(())
}

/// What Windows runs at logon: this program, without arguments (it stays in the notification area, as when it is
/// double-clicked), quoted for the spaces of its path.
pub fn logon_command() -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    Ok(format!("\"{}\"", exe.display()))
}

/// Whether Windows starts this program at logon (HKCU's Run names it, as it is now).
pub fn at_logon() -> bool {
    match (run_value(RUN_KEY, RUN_NAME), logon_command()) {
        (Some(v), Ok(c)) => v.eq_ignore_ascii_case(&c),
        _ => false,
    }
}

/// Has Windows start this program at logon, or not.
pub fn set_at_logon(on: bool) -> Result<(), String> {
    let command = if on { Some(logon_command()?) } else { None };
    set_run_value(RUN_KEY, RUN_NAME, command.as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_gasho_senju_a_registration() {
        assert_eq!(single_of(Ok(false)), Single::Only);
        assert_eq!(single_of(Ok(true)), Single::Running);
        // Held by one this process cannot open (another session's, elevated): it runs.
        assert_eq!(single_of(Err(ERROR_ACCESS_DENIED)), Single::Running);
        // Anything else: gasho-senju does not run, rather than connect twice.
        assert!(matches!(
            single_of(Err(windows::Win32::Foundation::ERROR_INVALID_NAME)),
            Single::Unknown(_)
        ));

        // The same file is the same registration, whatever its case.
        let a = instance(Path::new(r"C:\Users\p\AppData\Roaming\gasho\senju.json"));
        assert_eq!(a, instance(Path::new(r"c:\users\P\appdata\roaming\gasho\SENJU.json")));
        assert_ne!(a, instance(Path::new(r"C:\Users\q\AppData\Roaming\gasho\senju.json")));
        assert_eq!(a.len(), 16);

        // A mutex of the test's own: the first takes it, the second finds it.
        let mine = format!("test-{}", std::process::id());
        assert_eq!(single(&mine), Single::Only);
        assert_eq!(single(&mine), Single::Running);
    }

    #[test]
    fn the_start_at_logon_is_a_value_of_hkcus_run() {
        // A key of the test's own, not the person's Run.
        let key = format!(r"Software\Gasho\SenjuTest-{}\Run", std::process::id());
        assert_eq!(run_value(&key, RUN_NAME), None);
        let command = logon_command().unwrap();
        assert!(command.starts_with('"') && command.ends_with('"'), "{command}");
        set_run_value(&key, RUN_NAME, Some(&command)).unwrap();
        assert_eq!(run_value(&key, RUN_NAME).as_deref(), Some(command.as_str()));
        set_run_value(&key, RUN_NAME, None).unwrap();
        assert_eq!(run_value(&key, RUN_NAME), None);
        // Taken away twice is fine.
        set_run_value(&key, RUN_NAME, None).unwrap();
        let parent = wide(&format!(r"Software\Gasho\SenjuTest-{}", std::process::id()));
        let _ = unsafe { windows::Win32::System::Registry::RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(parent.as_ptr())) };
    }
}
