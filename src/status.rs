//! What the right end of the menu bar shows: network, volume, battery, time.

use windows::Win32::Foundation::*;
use windows::Win32::Globalization::*;
use windows::Win32::Media::Audio::Endpoints::*;
use windows::Win32::Media::Audio::*;
use windows::Win32::NetworkManagement::WiFi::*;
use windows::Win32::Networking::NetworkListManager::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Power::*;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Network {
    #[default]
    Off,
    Cable,
    /// Signal from 0 to 100.
    Wifi(u32),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub network: Network,
    /// Percent, and whether it is charging. None without a battery.
    pub battery: Option<(u8, bool)>,
}

/// Can take a moment, so not for the thread that draws.
pub fn read() -> Status {
    Status { network: network(), battery: battery() }
}

pub fn battery() -> Option<(u8, bool)> {
    let mut p = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut p).ok()? };
    // 128: no battery, 255: unknown.
    (p.BatteryFlag & 128 == 0 && p.BatteryLifePercent <= 100).then_some((p.BatteryLifePercent, p.ACLineStatus == 1))
}

fn network() -> Network {
    if let Some(signal) = wifi() {
        return Network::Wifi(signal);
    }
    let online = || unsafe {
        let list: INetworkListManager = CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL)?;
        list.GetConnectivity()
    };
    if online().is_ok_and(|c| c.0 != 0) { Network::Cable } else { Network::Off }
}

/// Signal of the network this PC is connected to. Its name is never read.
fn wifi() -> Option<u32> {
    unsafe {
        let (mut client, mut version) = (HANDLE::default(), 0);
        if WlanOpenHandle(2, None, &mut version, &mut client) != 0 {
            return None;
        }
        let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
        let mut signal = None;
        if WlanEnumInterfaces(client, None, &mut list) == 0 && !list.is_null() {
            let all = std::slice::from_raw_parts((*list).InterfaceInfo.as_ptr(), (*list).dwNumberOfItems as usize);
            if let Some(on) = all.iter().find(|i| i.isState == wlan_interface_state_connected) {
                let (mut size, mut data) = (0, std::ptr::null_mut());
                let asked =
                    WlanQueryInterface(client, &on.InterfaceGuid, wlan_intf_opcode_current_connection, None, &mut size, &mut data, None);
                // Windows 11 can refuse this without location access.
                signal = Some(100);
                if asked == 0 && !data.is_null() {
                    signal = Some((*(data as *const WLAN_CONNECTION_ATTRIBUTES)).wlanAssociationAttributes.wlanSignalQuality);
                    WlanFreeMemory(data);
                }
            }
            WlanFreeMemory(list as _);
        }
        WlanCloseHandle(client, None);
        signal
    }
}

/// For example "Sun 27 Dec  21:04", in the way this PC writes dates and times.
pub fn clock() -> String {
    let (mut date, mut time) = ([0u16; 80], [0u16; 80]);
    let text = |b: &[u16], n: i32| String::from_utf16_lossy(&b[..(n - 1).max(0) as usize]);
    unsafe {
        let d = GetDateFormatEx(None, Default::default(), None, w!("ddd d MMM"), Some(&mut date), None);
        let t = GetTimeFormatEx(None, TIME_NOSECONDS, None, None, Some(&mut time));
        format!("{}   {}", text(&date, d), text(&time, t))
    }
}

/// Milliseconds until the clock shows another minute.
pub fn next_minute() -> u32 {
    let t = unsafe { GetLocalTime() };
    60_050 - t.wSecond as u32 * 1000 - t.wMilliseconds as u32
}

/// The volume of the speakers in use, and word when it changes.
pub struct Sound {
    volume: IAudioEndpointVolume,
    listener: IAudioEndpointVolumeCallback,
}

#[implement(IAudioEndpointVolumeCallback)]
struct Listener {
    window: isize,
    message: u32,
}

impl IAudioEndpointVolumeCallback_Impl for Listener_Impl {
    fn OnNotify(&self, _: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        unsafe { PostMessageW(Some(HWND(self.window as _)), self.message, WPARAM(0), LPARAM(0)) }
    }
}

impl Sound {
    pub fn new(window: HWND, message: u32) -> Result<Self> {
        unsafe {
            let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let volume: IAudioEndpointVolume = devices.GetDefaultAudioEndpoint(eRender, eMultimedia)?.Activate(CLSCTX_ALL, None)?;
            let listener: IAudioEndpointVolumeCallback = Listener { window: window.0 as isize, message }.into();
            volume.RegisterControlChangeNotify(&listener)?;
            Ok(Self { volume, listener })
        }
    }

    /// From 0 to 1, and 0 when muted.
    pub fn level(&self) -> f32 {
        unsafe {
            if self.volume.GetMute().is_ok_and(|m| m.as_bool()) {
                return 0.0;
            }
            self.volume.GetMasterVolumeLevelScalar().unwrap_or(0.0)
        }
    }

    /// To a level from 0 to 1.
    pub fn set(&self, level: f32) {
        unsafe {
            let _ = self.volume.SetMasterVolumeLevelScalar(level.clamp(0.0, 1.0), std::ptr::null());
            let _ = self.volume.SetMute(level <= 0.0, std::ptr::null());
        }
    }

    /// Mutes the speakers, or no longer.
    pub fn mute(&self) {
        unsafe {
            let muted = self.volume.GetMute().is_ok_and(|m| m.as_bool());
            let _ = self.volume.SetMute(!muted, std::ptr::null());
        }
    }

    pub fn change(&self, by: f32) {
        unsafe {
            let now = self.volume.GetMasterVolumeLevelScalar().unwrap_or(0.0);
            let _ = self.volume.SetMasterVolumeLevelScalar((now + by).clamp(0.0, 1.0), std::ptr::null());
            if by > 0.0 {
                let _ = self.volume.SetMute(false, std::ptr::null());
            }
        }
    }
}

impl Drop for Sound {
    fn drop(&mut self) {
        unsafe {
            let _ = self.volume.UnregisterControlChangeNotify(&self.listener);
        }
    }
}
