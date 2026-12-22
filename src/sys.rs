//! Status sistem untuk menu bar dan aksi daya.
use windows::Win32::Foundation::*;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::*;
use windows::Win32::Networking::NetworkListManager::*;
use windows::Win32::Security::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Power::{GetSystemPowerStatus, SetSuspendState, SYSTEM_POWER_STATUS};
use windows::Win32::System::Shutdown::*;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// (persen, sedang diisi) atau None kalau tanpa baterai
pub fn battery() -> Option<(u8, bool)> {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s).ok()? };
    if s.BatteryFlag & 128 != 0 || s.BatteryLifePercent > 100 {
        return None;
    }
    Some((s.BatteryLifePercent, s.ACLineStatus == 1))
}

fn endpoint() -> Option<IAudioEndpointVolume> {
    unsafe {
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let dev = en.GetDefaultAudioEndpoint(eRender, eMultimedia).ok()?;
        dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).ok()
    }
}

/// (volume 0..1, bisu)
pub fn volume() -> Option<(f32, bool)> {
    let e = endpoint()?;
    unsafe { Some((e.GetMasterVolumeLevelScalar().ok()?, e.GetMute().ok()?.as_bool())) }
}

pub fn change_volume(delta: f32) {
    if let Some(e) = endpoint() {
        unsafe {
            let v = e.GetMasterVolumeLevelScalar().unwrap_or(0.5);
            let _ = e.SetMasterVolumeLevelScalar((v + delta).clamp(0.0, 1.0), std::ptr::null());
            if delta > 0.0 {
                let _ = e.SetMute(false, std::ptr::null());
            }
        }
    }
}

/// Peak meter of the default output, for live level bars
pub fn meter() -> Option<windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation> {
    unsafe {
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let dev = en.GetDefaultAudioEndpoint(eRender, eMultimedia).ok()?;
        dev.Activate(CLSCTX_ALL, None).ok()
    }
}

pub fn set_volume(v: f32) {
    if let Some(e) = endpoint() {
        unsafe {
            let _ = e.SetMasterVolumeLevelScalar(v.clamp(0.0, 1.0), std::ptr::null());
            if v > 0.0 {
                let _ = e.SetMute(false, std::ptr::null());
            }
        }
    }
}

/// Name of the default output device
pub fn output_name() -> Option<String> {
    use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
    use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
    unsafe {
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let dev = en.GetDefaultAudioEndpoint(eRender, eMultimedia).ok()?;
        let store: IPropertyStore = dev.OpenPropertyStore(STGM_READ).ok()?;
        let v = store.GetValue(&PKEY_Device_FriendlyName).ok()?;
        let s = v.to_string();
        (!s.is_empty()).then_some(s)
    }
}

pub fn toggle_mute() {
    if let Some(e) = endpoint() {
        unsafe {
            let m = e.GetMute().map(|b| b.as_bool()).unwrap_or(false);
            let _ = e.SetMute(!m, std::ptr::null());
        }
    }
}

pub fn online() -> bool {
    unsafe {
        let Ok(n): windows::core::Result<INetworkListManager> = CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL) else { return true };
        match n.GetConnectivity() {
            Ok(c) => c.0 & (NLM_CONNECTIVITY_IPV4_INTERNET.0 | NLM_CONNECTIVITY_IPV6_INTERNET.0) != 0,
            Err(_) => true,
        }
    }
}

const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// "Sen 21 Des  14.05"
pub fn clock() -> String {
    let t = unsafe { GetLocalTime() };
    let mut out = String::new();
    if crate::cfg::b("bar_show_weekday") {
        out.push_str(DAYS[t.wDayOfWeek as usize % 7]);
        out.push(' ');
    }
    if crate::cfg::b("bar_show_date") {
        out.push_str(&format!("{} {}", MONTHS[(t.wMonth as usize + 11) % 12], t.wDay));
    }
    if !out.is_empty() {
        out.push_str("   ");
    }
    let secs = crate::cfg::b("bar_seconds");
    if crate::cfg::b("bar_24h") {
        out.push_str(&format!("{:02}:{:02}", t.wHour, t.wMinute));
    } else {
        let h = match t.wHour % 12 {
            0 => 12,
            h => h,
        };
        out.push_str(&format!("{}:{:02}", h, t.wMinute));
    }
    if secs {
        out.push_str(&format!(":{:02}", t.wSecond));
    }
    if !crate::cfg::b("bar_24h") {
        out.push_str(if t.wHour < 12 { " AM" } else { " PM" });
    }
    out
}

fn shutdown_privilege() {
    privilege(windows::core::w!("SeShutdownPrivilege"));
}

/// Use a right that this account has but that is off at first
pub fn privilege(name: windows::core::PCWSTR) {
    unsafe {
        let mut tok = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut tok).is_err() {
            return;
        }
        let mut luid = LUID::default();
        if LookupPrivilegeValueW(None, name, &mut luid).is_ok() {
            let tp = TOKEN_PRIVILEGES { PrivilegeCount: 1, Privileges: [LUID_AND_ATTRIBUTES { Luid: luid, Attributes: SE_PRIVILEGE_ENABLED }] };
            let _ = AdjustTokenPrivileges(tok, false, Some(&tp), 0, None, None);
        }
        let _ = CloseHandle(tok);
    }
}

pub enum Power {
    Sleep,
    Restart,
    Shutdown,
    Lock,
    SignOut,
}

pub fn power(p: Power) {
    // tests must never turn the computer off
    if std::env::var_os("RUSTED_DRY").is_some() {
        return;
    }
    unsafe {
        match p {
            Power::Sleep => {
                let _ = SetSuspendState(false, false, false);
            }
            Power::Restart => {
                shutdown_privilege();
                let _ = ExitWindowsEx(EWX_REBOOT, SHTDN_REASON_FLAG_PLANNED);
            }
            Power::Shutdown => {
                shutdown_privilege();
                let _ = ExitWindowsEx(EWX_POWEROFF | EWX_SHUTDOWN, SHTDN_REASON_FLAG_PLANNED);
            }
            Power::Lock => {
                let _ = LockWorkStation();
            }
            Power::SignOut => {
                let _ = ExitWindowsEx(EWX_LOGOFF, SHUTDOWN_REASON(0));
            }
        }
    }
}

/// Active sound outputs: (device id, name, is the default)
pub fn outputs() -> Vec<(String, String, bool)> {
    devices(eRender)
}

/// Active microphones, like `outputs`
pub fn inputs() -> Vec<(String, String, bool)> {
    devices(eCapture)
}

fn microphone() -> Option<IAudioEndpointVolume> {
    unsafe {
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        en.GetDefaultAudioEndpoint(eCapture, eMultimedia).ok()?.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).ok()
    }
}

/// Volume of the microphone in use and whether it is muted
pub fn mic() -> Option<(f32, bool)> {
    let e = microphone()?;
    unsafe { Some((e.GetMasterVolumeLevelScalar().ok()?, e.GetMute().ok()?.as_bool())) }
}

pub fn set_mic(volume: Option<f32>, mute: Option<bool>) {
    let Some(e) = microphone() else { return };
    unsafe {
        if let Some(v) = volume {
            let _ = e.SetMasterVolumeLevelScalar(v.clamp(0.0, 1.0), std::ptr::null());
        }
        if let Some(m) = mute {
            let _ = e.SetMute(m, std::ptr::null());
        }
    }
}

fn devices(flow: EDataFlow) -> Vec<(String, String, bool)> {
    use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
    use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
    let mut out = Vec::new();
    unsafe {
        let Ok(en): windows::core::Result<IMMDeviceEnumerator> = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) else { return out };
        let id_of = |d: &IMMDevice| {
            let p = d.GetId().ok()?;
            let s = p.to_string().ok();
            CoTaskMemFree(Some(p.0 as _));
            s
        };
        let cur = en.GetDefaultAudioEndpoint(flow, eMultimedia).ok().and_then(|d| id_of(&d)).unwrap_or_default();
        let Ok(col) = en.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE) else { return out };
        for i in 0..col.GetCount().unwrap_or(0) {
            let Ok(d) = col.Item(i) else { continue };
            let Some(id) = id_of(&d) else { continue };
            let name = d
                .OpenPropertyStore(STGM_READ)
                .and_then(|s: IPropertyStore| s.GetValue(&PKEY_Device_FriendlyName))
                .map(|v| v.to_string())
                .unwrap_or_default();
            let on = id == cur;
            out.push((id, if name.is_empty() { if flow == eRender { "Sound output".into() } else { "Microphone".into() } } else { name }, on));
        }
    }
    out
}

/// Make a device the default output. Windows has no public call for this; the interface below is the one
/// its own Sound settings use, unchanged since Windows 7.
pub fn set_output(id: &str) -> bool {
    use windows::core::{IUnknown, Interface, GUID, HRESULT, HSTRING, PCWSTR};
    const CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
    const POLICY: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);
    type SetDefault = unsafe extern "system" fn(*mut core::ffi::c_void, PCWSTR, i32) -> HRESULT;
    unsafe {
        let Ok(u): windows::core::Result<IUnknown> = CoCreateInstance(&CLIENT, None, CLSCTX_ALL) else { return false };
        let mut p = std::ptr::null_mut();
        if u.query(&POLICY, &mut p).is_err() || p.is_null() {
            return false;
        }
        let pol = IUnknown::from_raw(p);
        let vt = *(pol.as_raw() as *const *const usize);
        // IUnknown (3) + ten methods before SetDefaultEndpoint
        let f: SetDefault = std::mem::transmute(*vt.add(13));
        let id = HSTRING::from(id);
        // console, multimedia and communications
        (0..3).map(|role| f(pol.as_raw(), PCWSTR(id.as_ptr()), role).is_ok()).fold(true, |a, b| a && b)
    }
}

/// Seconds of battery left, when Windows knows it
pub fn battery_left() -> Option<u32> {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s).ok()? };
    (s.BatteryLifeTime != u32::MAX && s.ACLineStatus != 1).then_some(s.BatteryLifeTime)
}

/// Bluetooth radio: None = no adapter
pub fn bluetooth() -> Option<bool> {
    bt_radio().and_then(|r| r.State().ok()).map(|s| s == windows::Devices::Radios::RadioState::On)
}

fn bt_radio() -> Option<windows::Devices::Radios::Radio> {
    use windows::Devices::Radios::*;
    let list = Radio::GetRadiosAsync().ok()?.join().ok()?;
    list.into_iter().find(|r| r.Kind().map(|k| k == RadioKind::Bluetooth).unwrap_or(false))
}

pub fn set_bluetooth(on: bool) {
    use windows::Devices::Radios::*;
    let _ = Radio::RequestAccessAsync().and_then(|a| a.join());
    if let Some(r) = bt_radio() {
        let _ = r.SetStateAsync(if on { RadioState::On } else { RadioState::Off }).and_then(|a| a.join());
    }
}
