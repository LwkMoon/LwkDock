#![windows_subsystem = "windows"]
//! LwkDock: a lightweight liquid glass dock for Windows.

#[macro_use]
mod log;
mod app;
mod apps;
mod autostart;
mod bar;
mod calls;
mod center;
mod clipboard;
mod dock;
mod edge;
mod fan;
mod files;
mod find;
mod gfx;
mod launch;
mod live;
mod menu;
mod motion;
mod peek;
mod picture;
mod prefs;
mod recent;
mod settings;
mod sheet;
mod shot;
mod status;
mod system;
mod taskbar;
mod theme;
mod tray;
mod winkey;
mod winrt;

use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HSTRING, PCWSTR, w};

// In the `windows` crate this one call needs all of Win32_Security.
windows_core::link!("kernel32.dll" "system" fn CreateMutexW(security: *const std::ffi::c_void, owner: BOOL, name: PCWSTR) -> HANDLE);

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let first = args.first().map(String::as_str);
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    if first == Some("--shot") {
        if let Err(e) = shot::take(&args[1..]) {
            log!("shot: {e}");
            std::process::exit(1);
        }
        return;
    }
    if first == Some("--guard") {
        return taskbar::guard(args.get(1).and_then(|p| p.parse().ok()).unwrap_or(0));
    }
    // Only one dock at a time. Opening it again shows the settings.
    // A trial copy with its own settings can run beside it.
    let trial = if std::env::var_os("LWKDOCK_DIR").is_some() { ".Trial" } else { "" };
    let name = HSTRING::from(format!("Local\\LwkDock.SingleInstance{trial}"));
    let _only = unsafe { CreateMutexW(std::ptr::null(), true.into(), PCWSTR(name.as_ptr())) };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS || first == Some("--quit") {
        let msg = if first == Some("--quit") { app::WM_QUIT_DOCK } else { app::WM_SETTINGS };
        unsafe {
            if let Ok(dock) = FindWindowW(app::VIEW_CLASS, None) {
                let _ = AllowSetForegroundWindow(ASFW_ANY);
                let _ = PostMessageW(Some(dock), msg, WPARAM(0), LPARAM(0));
            }
        }
        return;
    }
    if let Err(e) = app::run(first == Some("--settings")) {
        log!("stopped: {e}");
        unsafe { MessageBoxW(None, &HSTRING::from(format!("LwkDock could not start.\n\n{e}")), w!("LwkDock"), MB_ICONERROR) };
    }
}
