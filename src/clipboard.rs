//! Text to and from the clipboard.

use std::ffi::c_void;
use windows::Win32::Foundation::HWND;
use windows::core::BOOL;

// In the `windows` crate these need two more features.
windows_core::link!("user32.dll" "system" fn OpenClipboard(owner: *mut c_void) -> BOOL);
windows_core::link!("user32.dll" "system" fn CloseClipboard() -> BOOL);
windows_core::link!("user32.dll" "system" fn EmptyClipboard() -> BOOL);
windows_core::link!("user32.dll" "system" fn GetClipboardData(format: u32) -> *mut c_void);
windows_core::link!("user32.dll" "system" fn SetClipboardData(format: u32, data: *mut c_void) -> *mut c_void);
windows_core::link!("kernel32.dll" "system" fn GlobalAlloc(flags: u32, bytes: usize) -> *mut c_void);
windows_core::link!("kernel32.dll" "system" fn GlobalFree(data: *mut c_void) -> *mut c_void);
windows_core::link!("kernel32.dll" "system" fn GlobalLock(data: *mut c_void) -> *mut c_void);
windows_core::link!("kernel32.dll" "system" fn GlobalUnlock(data: *mut c_void) -> BOOL);
windows_core::link!("kernel32.dll" "system" fn GlobalSize(data: *mut c_void) -> usize);

const UNICODE_TEXT: u32 = 13;
const MOVEABLE: u32 = 2;

/// Another program can have it open for a moment.
fn open(owner: *mut c_void) -> bool {
    (0..5).any(|_| {
        let ok = unsafe { OpenClipboard(owner) }.as_bool();
        if !ok {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        ok
    })
}

pub fn read() -> Option<String> {
    if !open(std::ptr::null_mut()) {
        return None;
    }
    unsafe {
        let data = GetClipboardData(UNICODE_TEXT);
        let from = if data.is_null() { data } else { GlobalLock(data) };
        let text = (!from.is_null()).then(|| {
            let all = std::slice::from_raw_parts(from as *const u16, GlobalSize(data) / 2);
            let end = all.iter().position(|c| *c == 0).unwrap_or(all.len());
            let text = String::from_utf16_lossy(&all[..end]);
            let _ = GlobalUnlock(data);
            text
        });
        let _ = CloseClipboard();
        text
    }
}

/// `owner` is one of our windows: without one, Windows can refuse the text.
pub fn write(text: &str, owner: HWND) {
    let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    if !open(owner.0) {
        return log!("the clipboard is busy");
    }
    unsafe {
        let _ = EmptyClipboard();
        let data = GlobalAlloc(MOVEABLE, wide.len() * 2);
        let to = if data.is_null() { data } else { GlobalLock(data) };
        if !to.is_null() {
            std::ptr::copy_nonoverlapping(wide.as_ptr(), to as *mut u16, wide.len());
            let _ = GlobalUnlock(data);
            // From here on it belongs to Windows, if that worked.
            if SetClipboardData(UNICODE_TEXT, data).is_null() {
                log!("the clipboard did not take it");
                GlobalFree(data);
            }
        }
        let _ = CloseClipboard();
    }
}
