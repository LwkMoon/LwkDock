//! Puts the taskbar of Windows away while LwkDock stands in for it.
//!
//! It must come back whatever happens. So before anything is changed, a file
//! notes how the taskbar was, and a second small process waits for this one to
//! end. If the file is still there by then, it brings the taskbar back.

use crate::settings;
use std::os::windows::process::CommandExt;
use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

fn note() -> std::path::PathBuf {
    settings::dir().join("taskbar.txt")
}

/// How the taskbar was before if it is put away, and by which process.
fn before() -> Option<(u32, u32)> {
    let text = std::fs::read_to_string(note()).ok()?;
    let mut numbers = text.split_whitespace().map(|n| n.parse().ok());
    Some((numbers.next().flatten().unwrap_or(ABS_ALWAYSONTOP), numbers.next().flatten().unwrap_or(0)))
}

/// Puts it away or brings it back, if it is not like that already.
pub fn set(away: bool) {
    match (away, before()) {
        (true, Some((_, by))) if by == std::process::id() => {}
        (true, _) => put_away(),
        // Also when the last dock could not do it any more.
        (false, Some(_)) => bring_back(),
        (false, None) => {}
    }
}

/// The taskbars of all screens.
fn bars() -> Vec<HWND> {
    let mut list = Vec::new();
    for class in [w!("Shell_TrayWnd"), w!("Shell_SecondaryTrayWnd")] {
        let mut last = None;
        while let Ok(w) = unsafe { FindWindowExW(None, last, class, None) } {
            list.push(w);
            last = Some(w);
        }
    }
    list
}

fn show(on: bool) {
    for w in bars() {
        unsafe {
            if IsWindowVisible(w).as_bool() != on {
                let _ = ShowWindow(w, if on { SW_SHOWNA } else { SW_HIDE });
            }
        }
    }
}

/// Whether the taskbar hides itself. Then it takes no room on the screen.
fn state(set: Option<u32>) -> u32 {
    let mut data = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, ..Default::default() };
    unsafe {
        data.hWnd = FindWindowW(w!("Shell_TrayWnd"), None).unwrap_or_default();
        if let Some(state) = set {
            data.lParam = LPARAM(state as isize);
            SHAppBarMessage(ABM_SETSTATE, &mut data);
        }
        SHAppBarMessage(ABM_GETSTATE, &mut data) as u32
    }
}

fn put_away() {
    let _ = std::fs::create_dir_all(settings::dir());
    let was = before().map_or_else(|| state(None), |b| b.0);
    // Without the note it could stay away for good, so rather do nothing.
    if let Err(e) = std::fs::write(note(), format!("{was} {}", std::process::id())) {
        log!("taskbar: {e}");
        return;
    }
    let guard = std::env::current_exe().and_then(|exe| {
        const DETACHED_PROCESS: u32 = 8;
        std::process::Command::new(exe).args(["--guard", &std::process::id().to_string()]).creation_flags(DETACHED_PROCESS).spawn()
    });
    if let Err(e) = guard {
        log!("taskbar: no guard, so it stays: {e}");
        return bring_back();
    }
    hide_again();
}

/// Also after Explorer has started again.
pub fn hide_again() {
    if before().is_some() {
        state(Some(ABS_AUTOHIDE));
        show(false);
    }
}

/// Windows brings it back now and then, for example with the Start menu.
pub fn keep_away() {
    if before().is_some() && !in_use() {
        show(false);
    }
}

pub fn bring_back() {
    if let Some((before, _)) = before() {
        show(true);
        state(Some(before));
        let _ = std::fs::remove_file(note());
    }
}

/// Shows it for a moment, to get at the icons next to the clock. It goes away
/// again with `keep_away`, once something else is in front.
pub fn lend() {
    show(true);
    unsafe {
        if let Ok(w) = FindWindowW(w!("Shell_TrayWnd"), None) {
            let _ = SetForegroundWindow(w);
        }
    }
}

fn in_use() -> bool {
    let class = crate::apps::class(unsafe { GetForegroundWindow() });
    matches!(
        class.as_str(),
        "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "NotifyIconOverflowWindow" | "TopLevelWindowForOverflowXamlIsland"
    )
}

/// What the second process does: `lwkdock --guard <process>`.
pub fn guard(process: u32) {
    unsafe {
        if let Ok(p) = OpenProcess(PROCESS_SYNCHRONIZE, false, process) {
            WaitForSingleObject(p, INFINITE);
            let _ = CloseHandle(p);
        }
    }
    // By now another dock may have put it away.
    if before().is_some_and(|b| b.1 == process) {
        bring_back();
    }
}
