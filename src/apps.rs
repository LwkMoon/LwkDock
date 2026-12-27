//! Which apps are open, which are pinned, and what to do with their windows.

use crate::find::Entry;
use crate::settings::Pin;
use std::collections::HashMap;
use std::path::Path;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Storage::EnhancedStorage::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::PropertiesSystem::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

/// What a window belongs to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Id {
    pub exe: String,
    pub app_id: String,
}

#[derive(Clone, Debug)]
pub struct Win {
    pub hwnd: isize,
    pub id: Id,
}

pub fn hwnd(w: isize) -> HWND {
    HWND(w as _)
}

/// Turns a string that the shell made into one of ours, and frees it.
pub fn take(p: PWSTR) -> String {
    unsafe {
        let s = if p.is_null() { String::new() } else { p.to_string().unwrap_or_default() };
        CoTaskMemFree(Some(p.0 as _));
        s
    }
}

/// The windows that belong in a dock, the one used last first.
pub fn windows(known: &mut HashMap<isize, Id>) -> Vec<Win> {
    unsafe extern "system" fn each(w: HWND, list: LPARAM) -> BOOL {
        unsafe { (*(list.0 as *mut Vec<HWND>)).push(w) };
        true.into()
    }
    let mut all: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut all as *mut _ as isize));
    }
    let list: Vec<Win> = all.into_iter().filter_map(|w| look(w, known)).collect();
    known.retain(|w, _| list.iter().any(|l| l.hwnd == *w));
    list
}

pub fn class(w: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(w, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// Pets, widgets and the like: they float over everything and never take the
/// keyboard, or let clicks through. They neither belong in the dock nor cover
/// it, as most of their window is empty.
fn overlay(style: WINDOW_EX_STYLE) -> bool {
    style.contains(WS_EX_LAYERED) && (style.contains(WS_EX_TRANSPARENT) || style.contains(WS_EX_TOPMOST | WS_EX_NOACTIVATE))
}

fn look(w: HWND, known: &mut HashMap<isize, Id>) -> Option<Win> {
    unsafe {
        if !IsWindowVisible(w).as_bool() {
            return None;
        }
        let style = GetWindowLongPtrW(w, GWL_EXSTYLE) as u32;
        if overlay(WINDOW_EX_STYLE(style)) {
            return None;
        }
        let app = style & WS_EX_APPWINDOW.0 != 0;
        if style & WS_EX_TOOLWINDOW.0 != 0 && !app {
            return None;
        }
        if !app && (style & WS_EX_NOACTIVATE.0 != 0 || GetWindow(w, GW_OWNER).is_ok_and(|o| !o.is_invalid())) {
            return None;
        }
        if cloaked(w) {
            return None;
        }
        let mut buf = [0u16; 256];
        let n = GetWindowTextW(w, &mut buf);
        if n <= 0 || matches!(class(w).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd") {
            return None;
        }
        let id = match known.get(&(w.0 as isize)) {
            Some(id) => id.clone(),
            None => {
                let id = Id { exe: exe_of(w).unwrap_or_default(), app_id: app_id_of(w).unwrap_or_default() };
                known.insert(w.0 as isize, id.clone());
                id
            }
        };
        if id.exe.is_empty() && id.app_id.is_empty() {
            return None;
        }
        Some(Win { hwnd: w.0 as isize, id })
    }
}

/// Whether a window lies over a part of the screen. Unlike in the dock itself,
/// dialogs count too.
pub fn covered(area: &RECT) -> bool {
    struct Look {
        area: RECT,
        found: bool,
    }
    unsafe extern "system" fn each(w: HWND, look: LPARAM) -> BOOL {
        unsafe {
            let look = &mut *(look.0 as *mut Look);
            look.found = covers(w, &look.area);
            (!look.found).into()
        }
    }
    let mut look = Look { area: *area, found: false };
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut look as *mut _ as isize));
    }
    look.found
}

unsafe fn covers(w: HWND, area: &RECT) -> bool {
    unsafe {
        if !IsWindowVisible(w).as_bool() || IsIconic(w).as_bool() {
            return false;
        }
        let style = WINDOW_EX_STYLE(GetWindowLongPtrW(w, GWL_EXSTYLE) as u32);
        if overlay(style) || style.0 & (WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE).0 != 0 {
            return false;
        }
        let r = bounds(w);
        let meets = r.left < area.right && r.right > area.left && r.top < area.bottom && r.bottom > area.top;
        if !meets || r.right - r.left < 2 || r.bottom - r.top < 2 || cloaked(w) {
            return false;
        }
        // Our own settings window never sends the dock away while you try
        // things out.
        !is_own(w) && !is_shell(w)
    }
}

pub fn is_own(w: HWND) -> bool {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(w, Some(&mut pid)) };
    pid == std::process::id()
}

/// The desktop, the taskbar, the Start menu and the like.
pub fn is_shell(w: HWND) -> bool {
    const SHELL: [&str; 7] = [
        "Progman",
        "WorkerW",
        "Shell_TrayWnd",
        "Shell_SecondaryTrayWnd",
        "NotifyIconOverflowWindow",
        "Windows.UI.Core.CoreWindow",
        "XamlExplorerHostIslandWindow",
    ];
    SHELL.contains(&class(w).as_str())
}

/// On another desktop, or a Store app that sleeps.
unsafe fn cloaked(w: HWND) -> bool {
    let mut cloaked = 0u32;
    unsafe { DwmGetWindowAttribute(w, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4).is_ok() && cloaked != 0 }
}

/// Without the invisible border around windows.
unsafe fn bounds(w: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe {
        if DwmGetWindowAttribute(w, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as _, size_of::<RECT>() as u32).is_err() {
            let _ = GetWindowRect(w, &mut r);
        }
    }
    r
}

/// Whether an app fills the whole screen, such as a video or a game. Maximised
/// windows do not count.
pub fn full_screen(screen: &RECT) -> bool {
    unsafe {
        let front = GetForegroundWindow();
        let mut r = RECT::default();
        if front.is_invalid() || GetWindowRect(front, &mut r).is_err() {
            return false;
        }
        let fills = r.left <= screen.left && r.top <= screen.top && r.right >= screen.right && r.bottom >= screen.bottom;
        // With a taskbar that hides itself, maximised windows are as large as
        // the screen too, but they still have a title bar.
        let style = WINDOW_STYLE(GetWindowLongPtrW(front, GWL_STYLE) as u32);
        let maximized = IsZoomed(front).as_bool() && style.contains(WS_CAPTION);
        fills && !maximized && !matches!(class(front).as_str(), "Progman" | "WorkerW")
    }
}

/// A game that has the screen for itself, or a presentation.
pub fn game() -> bool {
    unsafe { SHQueryUserNotificationState().is_ok_and(|s| s == QUNS_RUNNING_D3D_FULL_SCREEN || s == QUNS_PRESENTATION_MODE) }
}

fn exe_of(w: HWND) -> Option<String> {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(w, Some(&mut pid));
        if pid == std::process::id() {
            return None;
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n);
        let _ = CloseHandle(process);
        ok.ok()?;
        Some(String::from_utf16_lossy(&buf[..n as usize]))
    }
}

fn app_id_of(w: HWND) -> Option<String> {
    text(&unsafe { SHGetPropertyStoreForWindow(w) }.ok()?, &PKEY_AppUserModel_ID)
}

pub fn text(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<String> {
    unsafe {
        let value = store.GetValue(key).ok()?;
        let s = take(windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc(&value).ok()?);
        (!s.is_empty()).then_some(s)
    }
}

fn file_name(path: &str) -> String {
    Path::new(path).file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// Whether a window with this id belongs to a pinned app.
pub fn belongs(pin: &Pin, id: &Id) -> bool {
    let same = |a: &str, b: &str| !a.is_empty() && a.eq_ignore_ascii_case(b);
    if same(&pin.app_id, &id.app_id) {
        return true;
    }
    // All Store apps share one host, so there the program says nothing.
    if file_name(&id.exe) == "applicationframehost.exe" {
        return false;
    }
    if same(&pin.exe, &id.exe) {
        return true;
    }
    // Shortcuts of some apps start a small launcher, and the app itself is in a
    // folder next to it.
    if matches!(file_name(&pin.exe).as_str(), "launcher.exe" | "update.exe")
        && let Some(dir) = Path::new(&pin.exe).parent()
    {
        let dir = format!("{}\\", dir.to_string_lossy().to_lowercase());
        return id.exe.to_lowercase().starts_with(&dir);
    }
    false
}

/// An entry for an app that is open but not pinned.
pub fn from_window(id: &Id) -> Pin {
    if file_name(&id.exe) == "applicationframehost.exe" {
        let path = format!("shell:AppsFolder\\{}", id.app_id);
        return Pin { name: String::new(), path, exe: String::new(), app_id: id.app_id.clone() };
    }
    Pin { name: String::new(), path: id.exe.clone(), exe: id.exe.clone(), app_id: id.app_id.clone() }
}

/// What people call the app.
pub fn name_of(pin: &Pin) -> String {
    let named = || unsafe {
        let item: IShellItem2 = SHCreateItemFromParsingName(&HSTRING::from(&pin.path), None).ok()?;
        if pin.path.starts_with("shell:") {
            return item.GetDisplayName(SIGDN_NORMALDISPLAY).ok().map(take);
        }
        item.GetString(&PKEY_FileDescription).ok().map(take)
    };
    let stem = || Path::new(&pin.path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    if pin.path.to_lowercase().ends_with(".lnk") {
        return stem();
    }
    named().map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).unwrap_or_else(stem)
}

/// The apps that are pinned to the taskbar.
pub fn taskbar_pins() -> Vec<Pin> {
    let Some(base) = std::env::var_os("APPDATA") else { return Vec::new() };
    let dir = Path::new(&base).join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar");
    let mut files: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    files.retain(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")));
    files.sort();
    files.iter().map(|p| shortcut(&p.to_string_lossy())).collect()
}

pub fn shortcut(path: &str) -> Pin {
    let mut pin = Pin { path: path.into(), ..Default::default() };
    pin.name = name_of(&pin);
    let mut read = || unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.cast::<IPersistFile>()?.Load(&HSTRING::from(path), STGM_READ)?;
        let mut buf = [0u16; 1024];
        if link.GetPath(&mut buf, std::ptr::null_mut(), 0).is_ok() {
            pin.exe = String::from_utf16_lossy(&buf).trim_end_matches('\0').to_string();
        }
        pin.app_id = text(&link.cast()?, &PKEY_AppUserModel_ID).unwrap_or_default();
        Result::Ok(())
    };
    if let Err(e) = read() {
        log!("{path}: {e}");
    }
    pin
}

/// An app of the Start menu.
pub fn pin_of_app(entry: &Entry) -> Pin {
    let path = entry.path();
    let exe = || unsafe {
        let item: IShellItem2 = SHCreateItemFromParsingName(&HSTRING::from(&path), None).ok()?;
        item.GetString(&PKEY_Link_TargetParsingPath).ok().map(take)
    };
    Pin { name: entry.name.clone(), exe: exe().unwrap_or_default(), app_id: entry.id.clone(), path }
}

/// Whether both stand for the same app.
pub fn same_pin(a: &Pin, b: &Pin) -> bool {
    let same = |a: &str, b: &str| !a.is_empty() && a.eq_ignore_ascii_case(b);
    if same(&a.path, &b.path) || same(&a.app_id, &b.app_id) {
        return true;
    }
    // Two apps can be the same program with other orders, like the web apps of a
    // browser. Then their names tell them apart.
    same(&a.exe, &b.exe) && (a.app_id.is_empty() || b.app_id.is_empty() || same(&a.name, &b.name))
}

/// A file that was let go over the dock, if it can be opened from there.
pub fn pin_of(path: &str) -> Option<Pin> {
    let end = path.to_lowercase();
    if end.ends_with(".lnk") {
        return Some(shortcut(path));
    }
    let exe = end.ends_with(".exe");
    if !exe && !Path::new(path).is_dir() {
        return None;
    }
    let mut pin = Pin { path: path.into(), exe: if exe { path.into() } else { String::new() }, ..Default::default() };
    pin.name = name_of(&pin);
    Some(pin)
}

/// The folder that a pin stands for, also through a shortcut. One in the network
/// can take very long to answer, so those are left to the file manager.
pub fn folder_of(pin: &Pin) -> Option<String> {
    let may = |p: &&String| {
        let end = p.to_lowercase();
        !p.is_empty() && !p.starts_with(r"\\") && !p.starts_with("shell:") && !end.ends_with(".exe") && !end.ends_with(".lnk")
    };
    [&pin.path, &pin.exe].into_iter().filter(may).find(|p| Path::new(p).is_dir()).cloned()
}

pub fn dropped_files(drop: WPARAM) -> Vec<String> {
    unsafe {
        let drop = HDROP(drop.0 as _);
        let name = |i| {
            let mut buf = vec![0u16; DragQueryFileW(drop, i, None) as usize + 1];
            let n = DragQueryFileW(drop, i, Some(&mut buf)) as usize;
            String::from_utf16_lossy(&buf[..n])
        };
        let list = (0..DragQueryFileW(drop, u32::MAX, None)).map(name).collect();
        DragFinish(drop);
        list
    }
}

pub const BIN: &str = "shell:RecycleBinFolder";

pub fn bin_full() -> bool {
    let mut info = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
    unsafe { SHQueryRecycleBinW(None, &mut info).is_ok() && info.i64NumItems > 0 }
}

/// Windows asks before it does it.
pub fn empty_bin() {
    std::thread::spawn(|| unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let _ = SHEmptyRecycleBinW(None, None, 0);
        CoUninitialize();
    });
}

/// Moves files to the Recycle Bin. Windows asks first about those that would
/// not fit in it and be gone for good.
pub fn recycle(files: Vec<String>) {
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        // Each name ends with a zero, and the list with another one.
        let list: Vec<u16> = files.iter().flat_map(|f| f.encode_utf16().chain(Some(0))).chain(Some(0)).collect();
        let mut what = SHFILEOPSTRUCTW {
            wFunc: FO_DELETE,
            pFrom: PCWSTR(list.as_ptr()),
            fFlags: (FOF_ALLOWUNDO | FOF_WANTNUKEWARNING).0 as u16,
            ..Default::default()
        };
        if !files.is_empty() {
            SHFileOperationW(&mut what);
        }
        CoUninitialize();
    });
}

/// Sends `message` when something changes in the Recycle Bin.
pub fn watch_bin(window: HWND, message: u32) -> u32 {
    unsafe {
        let Ok(id) = SHGetKnownFolderIDList(&FOLDERID_RecycleBinFolder, 0, None) else { return 0 };
        let entry = SHChangeNotifyEntry { pidl: id, fRecursive: true.into() };
        let from = SHCNRF_ShellLevel | SHCNRF_InterruptLevel;
        let watch = SHChangeNotifyRegister(window, from, SHCNE_ALLEVENTS.0 as i32, message, 1, &entry);
        CoTaskMemFree(Some(id as _));
        watch
    }
}

/// Opens an app. On its own thread, as some take a while to answer.
pub fn open(path: &str) {
    let path = HSTRING::from(path);
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        let r = ShellExecuteW(None, None, &path, None, None, SW_SHOWNORMAL);
        if r.0 as isize <= 32 {
            log!("could not open {path}: {}", r.0 as isize);
        }
        CoUninitialize();
    });
}

/// Starts a program with something to open. Only for threads that may wait.
pub fn start(exe: &str, with: &str, dir: &str) -> Result<()> {
    let r = unsafe { ShellExecuteW(None, None, &HSTRING::from(exe), &HSTRING::from(with), &HSTRING::from(dir), SW_SHOWNORMAL) };
    if r.0 as isize > 32 { Ok(()) } else { Err(Error::from_thread()) }
}

pub fn title(w: isize) -> String {
    let mut buf = [0u16; 200];
    let n = unsafe { GetWindowTextW(hwnd(w), &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n])
}

/// The window that a dialog belongs to, or the window itself.
pub fn owner(w: isize) -> isize {
    unsafe { GetAncestor(hwnd(w), GA_ROOTOWNER).0 as isize }
}

pub fn show(w: isize) {
    unsafe {
        if IsIconic(hwnd(w)).as_bool() {
            let _ = ShowWindowAsync(hwnd(w), SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd(w));
    }
}

pub fn minimize(w: isize) {
    unsafe {
        let _ = ShowWindowAsync(hwnd(w), SW_MINIMIZE);
    }
}

pub fn close(w: isize) {
    unsafe {
        let _ = PostMessageW(Some(hwnd(w)), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pin(exe: &str, app_id: &str) -> Pin {
        Pin { exe: exe.into(), app_id: app_id.into(), ..Default::default() }
    }
    fn id(exe: &str, app_id: &str) -> Id {
        Id { exe: exe.into(), app_id: app_id.into() }
    }

    #[test]
    fn windows_find_their_app() {
        assert!(belongs(&pin(r"C:\A\code.exe", ""), &id(r"c:\a\Code.exe", "")));
        assert!(belongs(&pin("", "Some.App"), &id(r"C:\x.exe", "some.app")));
        assert!(!belongs(&pin("", ""), &id("", "")));
        assert!(!belongs(&pin(r"C:\A\a.exe", ""), &id(r"C:\A\b.exe", "")));
    }

    #[test]
    fn launchers_stand_for_the_app_beside_them() {
        let opera = pin(r"C:\Opera GX\launcher.exe", "");
        assert!(belongs(&opera, &id(r"C:\Opera GX\120.0\opera.exe", "")));
        assert!(!belongs(&opera, &id(r"C:\Opera GX Other\opera.exe", "")));
    }

    #[test]
    fn folders_are_told_from_apps() {
        let dir = std::env::temp_dir().to_string_lossy().into_owned();
        let made = |path: &str, exe: &str| Pin { path: path.into(), exe: exe.into(), ..Default::default() };
        assert_eq!(folder_of(&made(&dir, "")), Some(dir.clone()));
        assert_eq!(folder_of(&made(r"C:\x.lnk", &dir)), Some(dir));
        assert_eq!(folder_of(&made(r"C:\Windows\notepad.exe", r"C:\Windows\notepad.exe")), None);
        assert_eq!(folder_of(&made(r"shell:AppsFolder\x", "")), None);
        assert_eq!(folder_of(&made(r"\\server\share", "")), None);
    }

    #[test]
    fn overlays_are_not_apps() {
        // LwkBuddy, with the cursor away from him and on him.
        assert!(overlay(WINDOW_EX_STYLE(0x080C0138)));
        assert!(overlay(WINDOW_EX_STYLE(0x080C0118)));
        // Ordinary windows: Opera, a layered one, and one that stays on top.
        assert!(!overlay(WINDOW_EX_STYLE(0x00000100)));
        assert!(!overlay(WINDOW_EX_STYLE(0x00080100)));
        assert!(!overlay(WINDOW_EX_STYLE(0x00080108)));
    }

    #[test]
    fn store_apps_are_not_mixed_up() {
        let host = r"C:\Windows\System32\ApplicationFrameHost.exe";
        assert!(!belongs(&pin(host, "Calc"), &id(host, "Photos")));
        assert_eq!(from_window(&id(host, "Photos")).path, r"shell:AppsFolder\Photos");
    }
}
