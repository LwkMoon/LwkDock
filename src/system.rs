//! The switches of the control centre: radios, brightness, what is playing, and
//! the dark mode of Windows.

use crate::winrt::Windows::Devices::Radios::*;
use crate::winrt::Windows::Media::Control::*;
use std::ffi::c_void;
use windows::Win32::Foundation::*;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

// In the `windows` crate these need more features.
windows_core::link!("kernel32.dll" "system" fn CreateFileW(name: PCWSTR, access: u32, share: u32, none: *const c_void, how: u32, flags: u32, like: *mut c_void) -> HANDLE);
windows_core::link!("kernel32.dll" "system" fn DeviceIoControl(device: HANDLE, what: u32, from: *const c_void, n: u32, to: *mut c_void, room: u32, got: *mut u32, later: *mut c_void) -> BOOL);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Playing {
    pub title: String,
    pub artist: String,
    pub on: bool,
}

/// None: this PC does not have it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub wifi: Option<bool>,
    pub bluetooth: Option<bool>,
    /// From 0 to 100.
    pub brightness: Option<u8>,
    pub playing: Option<Playing>,
    pub dark: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Order {
    /// Also the icons next to the clock that are always there, or only the
    /// hidden ones.
    Read(bool),
    Wifi(bool),
    Bluetooth(bool),
    Brightness(u8),
    Dark(bool),
    PlayPause,
    Next,
    Back,
}

pub fn read() -> State {
    let radios = radios().unwrap_or_default();
    let on = |kind| {
        let mut all = radios.iter().filter(|r| r.Kind().is_ok_and(|k| k == kind)).peekable();
        all.peek()?;
        Some(all.any(|r| r.State().is_ok_and(|s| s == RadioState::On)))
    };
    State {
        wifi: on(RadioKind::WiFi),
        bluetooth: on(RadioKind::Bluetooth),
        brightness: brightness(None),
        playing: playing(),
        dark: dark(),
    }
}

pub fn obey(order: Order) {
    let done = match order {
        Order::Read(_) => Ok(()),
        Order::Wifi(on) => switch(RadioKind::WiFi, on),
        Order::Bluetooth(on) => switch(RadioKind::Bluetooth, on),
        Order::Brightness(b) => {
            brightness(Some(b));
            Ok(())
        }
        Order::Dark(on) => {
            set_dark(on);
            Ok(())
        }
        Order::PlayPause => session().and_then(|s| s.TryTogglePlayPauseAsync()?.join()).map(|_| ()),
        Order::Next => session().and_then(|s| s.TrySkipNextAsync()?.join()).map(|_| ()),
        Order::Back => session().and_then(|s| s.TrySkipPreviousAsync()?.join()).map(|_| ()),
    };
    if let Err(e) = done {
        log!("{order:?}: {e}");
    }
}

fn radios() -> Result<Vec<Radio>> {
    Ok(Radio::GetRadiosAsync()?.join()?.into_iter().collect())
}

fn switch(kind: RadioKind, on: bool) -> Result<()> {
    let to = if on { RadioState::On } else { RadioState::Off };
    if Radio::RequestAccessAsync()?.join()? != RadioAccessStatus::Allowed {
        return Err(E_ACCESSDENIED.into());
    }
    for r in radios()?.iter().filter(|r| r.Kind().is_ok_and(|k| k == kind)) {
        r.SetStateAsync(to)?.join()?;
    }
    Ok(())
}

fn session() -> Result<GlobalSystemMediaTransportControlsSession> {
    GlobalSystemMediaTransportControlsSessionManager::RequestAsync()?.join()?.GetCurrentSession()
}

fn playing() -> Option<Playing> {
    let s = session().ok()?;
    let about = s.TryGetMediaPropertiesAsync().ok()?.join().ok()?;
    let title = about.Title().ok()?.to_string();
    let on = s.GetPlaybackInfo().ok()?.PlaybackStatus().is_ok_and(|p| p == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing);
    (!title.is_empty()).then(|| Playing { title, artist: about.Artist().unwrap_or_default().to_string(), on })
}

/// Of the built-in screen. Asks for it, after setting it if there is a value.
fn brightness(set: Option<u8>) -> Option<u8> {
    const QUERY: u32 = 0x230498;
    const SET: u32 = 0x23049C;
    unsafe {
        let read_write = 0xC000_0000;
        let device = CreateFileW(w!(r"\\.\LCD"), read_write, 3, std::ptr::null(), 3, 0, std::ptr::null_mut());
        if device.is_invalid() {
            return None;
        }
        // Which of them counts (3: both), with the charger, and without.
        let (mut now, mut got) = ([0u8; 3], 0);
        if let Some(b) = set {
            // Quite dark is fine, but not black.
            let b = b.clamp(5, 100);
            let to = [3u8, b, b];
            if !DeviceIoControl(device, SET, to.as_ptr() as _, 3, std::ptr::null_mut(), 0, &mut got, std::ptr::null_mut()).as_bool() {
                log!("brightness: {}", GetLastError().0);
            }
        }
        let ok = DeviceIoControl(device, QUERY, std::ptr::null(), 0, now.as_mut_ptr() as _, 3, &mut got, std::ptr::null_mut());
        let _ = CloseHandle(device);
        // Without the charger only the last one counts.
        (ok.as_bool() && got == 3).then_some(if now[0] == 2 { now[2] } else { now[1] }).filter(|b| *b <= 100)
    }
}

const LOOK: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
const APPS: PCWSTR = w!("AppsUseLightTheme");
const WINDOWS: PCWSTR = w!("SystemUsesLightTheme");

fn dark() -> bool {
    let (mut light, mut size) = (1u32, 4u32);
    unsafe {
        let _ = RegGetValueW(HKEY_CURRENT_USER, LOOK, APPS, RRF_RT_REG_DWORD, None, Some(&mut light as *mut _ as _), Some(&mut size));
    }
    light == 0
}

fn set_dark(on: bool) {
    let light = !on as u32;
    unsafe {
        for name in [APPS, WINDOWS] {
            let r = RegSetKeyValueW(HKEY_CURRENT_USER, LOOK, name, REG_DWORD.0, Some(&light as *const _ as _), 4);
            if r != ERROR_SUCCESS {
                log!("dark mode: {}", r.0);
            }
        }
        // Tells all windows, without waiting for any of them.
        let what = w!("ImmersiveColorSet");
        let _ = SendNotifyMessageW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(what.as_ptr() as isize));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sets what is set already, so nothing changes for whoever sits there.
    #[test]
    #[ignore]
    fn it_can_be_set() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        if let Some(b) = brightness(None) {
            assert_eq!(brightness(Some(b)), Some(b));
            println!("brightness stays {b}");
        }
        let d = dark();
        set_dark(d);
        assert_eq!(dark(), d);
        let sound = crate::status::Sound::new(HWND::default(), WM_APP).unwrap();
        let level = sound.level();
        sound.set(level);
        assert!((sound.level() - level).abs() < 0.02);
        println!("sound stays {:.0}", level * 100.0);
    }

    /// Only looks, and changes nothing. Says no titles.
    #[test]
    #[ignore]
    fn on_this_pc() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let start = std::time::Instant::now();
        let s = read();
        println!("read in {} ms", start.elapsed().as_millis());
        println!("wifi {:?}, bluetooth {:?}, brightness {:?}, dark {}, something is open to play: {}", s.wifi, s.bluetooth, s.brightness, s.dark, s.playing.is_some());
    }
}
