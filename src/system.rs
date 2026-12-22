//! System Settings: the everyday Windows settings in the Rusted style. System information,
//! sound and brightness, power mode and battery, storage, network, personalization, installed apps,
//! account, time and privacy. Each page links to the full Windows page for anything rarer.
use crate::appkit::{self, App, Spec, BG};
use crate::cfg;
use crate::ctx;
use crate::gfx::{self, alpha, rgb, Align, Color, Surface, ACCENT, DIM, FG};
use crate::icons::{self, Kind};
use crate::reg::{self, Root};
use crate::ui::{self, Input, Kit, SIDE_W, T_BODY, T_SMALL};
use windows::core::{GUID, HSTRING};
use windows::Win32::Foundation::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::*;

const PAGES: [(&str, char, u32); 10] = [
    ("System", '\u{E770}', 0x0a84ff),
    ("Sound & Display", '\u{E767}', 0xff9f0a),
    ("Power & Battery", '\u{EBA6}', 0x30d158),
    ("Storage", '\u{EDA2}', 0x8e8e93),
    ("Network", '\u{E701}', 0x0a84ff),
    ("Personalization", '\u{E790}', 0xbf5af2),
    ("Apps", '\u{E71D}', 0xff375f),
    ("Accounts", '\u{E77B}', 0x64d2ff),
    ("Time & Language", '\u{E775}', 0x5e5ce6),
    ("Privacy & Updates", '\u{E72E}', 0x30d158),
];

const H_NAV: u32 = 10;
const H_ROW: u32 = 1000;
const H_OPT: u32 = 100_000;
const H_SEARCH: u32 = 50;
const H_FIND: u32 = 51;
const H_BACK: u32 = 52;
const H_FWD: u32 = 53;

/// Other words that find a page in the sidebar search
const WORDS: [&str; 10] = [
    "about processor memory version name notifications device manager task manager control panel",
    "volume mute speaker output brightness resolution scale night light bluetooth",
    "battery sleep performance efficiency screen",
    "disk drive space cleanup free",
    "wi-fi wifi internet vpn proxy airplane ethernet adapter",
    "dark light colors transparency background wallpaper themes fonts lock screen",
    "uninstall startup default programs installed",
    "user profile sign-in password pin picture",
    "clock date zone region keyboard typing",
    "advertising permissions security update defender camera microphone extensions",
];

// actions
const A_NATIVE: u32 = 1;
const A_DEVICES: u32 = 2;
const A_TASKMGR: u32 = 3;
const A_RUSTED: u32 = 4;
const A_WALLPAPER: u32 = 5;
const A_UPDATE: u32 = 6;
const A_TWEAKS: u32 = 7;
const A_CONTROL: u32 = 8;
const A_STORAGE_CLEAN: u32 = 9;
const A_NETCONN: u32 = 10;
const A_RENAME: u32 = 11;
const A_SECURITY: u32 = 12;
const A_DEFAULTS: u32 = 13;
const A_SOUNDCPL: u32 = 14;
const A_OPEN_DRIVE: u32 = 15;
const A_STARTUP: u32 = 16;
const A_BLUETOOTH: u32 = 17;
const A_DISPLAY: u32 = 18;
const A_UNINSTALL: u32 = 19;

// toggles
const T_DARK_APPS: u32 = 1;
const T_DARK_SYS: u32 = 2;
const T_TRANSPARENCY: u32 = 3;
const T_ACCENT_TITLES: u32 = 4;
const T_MUTE: u32 = 5;
const T_NOTIFICATIONS: u32 = 6;
const T_ADS: u32 = 7;
const T_EXT: u32 = 8;

// sliders
const S_VOLUME: u32 = 1;
const S_BRIGHT: u32 = 2;

const PERS: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";
const DWM: &str = "Software\\Microsoft\\Windows\\DWM";

#[derive(Clone)]
enum Item {
    Head(String),
    Hero { title: String, sub: String, glyph: char, color: u32 },
    Info(String, String),
    Toggle(String, String, u32),
    Slider(String, u32, f32, String),
    Seg(String, u32, Vec<&'static str>, usize),
    Link(String, String, u32, &'static str, String),
    Meter(String, String, f32, Color, u32, String),
    App(usize),
    Note(String),
}

#[derive(Clone)]
struct InstalledApp {
    name: String,
    publisher: String,
    version: String,
    size: u64,
    uninstall: String,
    icon: String,
}

struct System {
    hwnd: HWND,
    kit: Kit,
    page: usize,
    items: Vec<Item>,
    apps: Vec<InstalledApp>,
    apps_loaded: bool,
    search: Input,
    /// sidebar search
    find: Input,
    /// visited pages and the place in them
    trail: Vec<usize>,
    at: usize,
    sliders: Vec<(usize, f32, f32, u32)>,
    drag: Option<u32>,
    volume: f32,
    bright: Option<f32>,
    wifi: Option<(String, u32)>,
    power_mode: usize,
}

fn win_version() -> (String, String) {
    let k = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion";
    let mut name = reg::sz(Root::Lm, k, "ProductName").unwrap_or_else(|| "Windows".into());
    let build: u32 = reg::sz(Root::Lm, k, "CurrentBuild").and_then(|b| b.parse().ok()).unwrap_or(0);
    if build >= 22000 {
        name = name.replace("Windows 10", "Windows 11");
    }
    let disp = reg::sz(Root::Lm, k, "DisplayVersion").unwrap_or_default();
    let ubr = reg::dword(Root::Lm, k, "UBR").unwrap_or(0);
    (name, format!("Version {disp}  \u{00B7}  Build {build}.{ubr}"))
}

fn ram_total() -> u64 {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut ms = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    unsafe {
        let _ = GlobalMemoryStatusEx(&mut ms);
    }
    ms.ullTotalPhys
}

fn drives() -> Vec<(String, String, u64, u64)> {
    use windows::Win32::Storage::FileSystem::*;
    let mut out = Vec::new();
    let mask = unsafe { GetLogicalDrives() };
    for i in 0..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let root = format!("{}:\\", (b'A' + i as u8) as char);
        let h = HSTRING::from(root.as_str());
        let t = unsafe { GetDriveTypeW(&h) };
        if t != 3 && t != 2 {
            continue;
        }
        let (mut free, mut total) = (0u64, 0u64);
        if unsafe { GetDiskFreeSpaceExW(&h, None, Some(&mut total), Some(&mut free)) }.is_err() {
            continue;
        }
        let mut label = [0u16; 64];
        unsafe {
            let _ = GetVolumeInformationW(&h, Some(&mut label), None, None, None, None);
        }
        let l = String::from_utf16_lossy(&label[..label.iter().position(|c| *c == 0).unwrap_or(0)]);
        let l = if l.is_empty() { if t == 2 { "USB Drive".into() } else { "Local Disk".into() } } else { l };
        out.push((root, l, total, free));
    }
    out
}

fn installed_apps() -> Vec<InstalledApp> {
    let mut out: Vec<InstalledApp> = Vec::new();
    let roots = [
        (Root::Lm, "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall"),
        (Root::Lm, "SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall"),
        (Root::Cu, "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall"),
    ];
    for (root, base) in roots {
        for sub in reg::subkeys(root, base) {
            let p = format!("{base}\\{sub}");
            let Some(name) = reg::sz(root, &p, "DisplayName") else { continue };
            if reg::dword(root, &p, "SystemComponent") == Some(1) || reg::sz(root, &p, "ParentKeyName").is_some() {
                continue;
            }
            let Some(uninstall) = reg::sz(root, &p, "UninstallString") else { continue };
            if out.iter().any(|a| a.name == name) {
                continue;
            }
            let icon = reg::sz(root, &p, "DisplayIcon").map(|i| i.split(',').next().unwrap_or("").trim_matches('"').to_string()).unwrap_or_default();
            out.push(InstalledApp {
                name: name.trim().to_string(),
                publisher: reg::sz(root, &p, "Publisher").unwrap_or_default(),
                version: reg::sz(root, &p, "DisplayVersion").unwrap_or_default(),
                size: reg::dword(root, &p, "EstimatedSize").unwrap_or(0) as u64 * 1024,
                uninstall,
                icon,
            });
        }
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

pub fn dark_apps() -> bool {
    reg::dword(Root::Cu, PERS, "AppsUseLightTheme") == Some(0)
}

fn toggle_state(id: u32) -> bool {
    match id {
        T_DARK_APPS => dark_apps(),
        T_DARK_SYS => reg::dword(Root::Cu, PERS, "SystemUsesLightTheme") == Some(0),
        T_TRANSPARENCY => reg::dword(Root::Cu, PERS, "EnableTransparency") != Some(0),
        T_ACCENT_TITLES => reg::dword(Root::Cu, DWM, "ColorPrevalence") == Some(1),
        T_MUTE => crate::sys::volume().map(|v| v.1).unwrap_or(false),
        T_NOTIFICATIONS => reg::dword(Root::Cu, "Software\\Microsoft\\Windows\\CurrentVersion\\PushNotifications", "ToastEnabled") != Some(0),
        T_ADS => reg::dword(Root::Cu, "Software\\Microsoft\\Windows\\CurrentVersion\\AdvertisingInfo", "Enabled") == Some(0),
        T_EXT => reg::dword(Root::Cu, "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced", "HideFileExt") == Some(0),
        _ => false,
    }
}

/// Dark or light colors for Windows and its apps
pub fn set_dark(on: bool) {
    set_toggle(T_DARK_SYS, on);
    set_toggle(T_DARK_APPS, on);
}

/// Screen brightness 0..1 (None when the display does not support it). Slow: call from a worker thread.
pub fn brightness() -> Option<f32> {
    ps("(Get-CimInstance -Namespace root/WMI -ClassName WmiMonitorBrightness -ErrorAction SilentlyContinue | Select-Object -First 1).CurrentBrightness").and_then(|s| s.parse::<f32>().ok()).map(|v| v / 100.0)
}

pub fn set_brightness(t: f32) {
    let v = (t * 100.0).round() as i32;
    let _ = ps(&format!("Get-CimInstance -Namespace root/WMI -ClassName WmiMonitorBrightnessMethods | Invoke-CimMethod -MethodName WmiSetBrightness -Arguments @{{Timeout=1;Brightness={v}}}"));
}

fn broadcast_theme() {
    unsafe {
        let mut res = 0usize;
        let _ = SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(windows::core::w!("ImmersiveColorSet").as_ptr() as isize), SMTO_ABORTIFHUNG, 300, Some(&mut res));
    }
}

fn set_toggle(id: u32, on: bool) {
    let b = |v: bool| if v { 1 } else { 0 };
    match id {
        T_DARK_APPS => {
            reg::set_dword(Root::Cu, PERS, "AppsUseLightTheme", b(!on));
            broadcast_theme();
        }
        T_DARK_SYS => {
            reg::set_dword(Root::Cu, PERS, "SystemUsesLightTheme", b(!on));
            broadcast_theme();
        }
        T_TRANSPARENCY => {
            reg::set_dword(Root::Cu, PERS, "EnableTransparency", b(on));
            broadcast_theme();
        }
        T_ACCENT_TITLES => {
            reg::set_dword(Root::Cu, DWM, "ColorPrevalence", b(on));
            broadcast_theme();
        }
        T_MUTE => crate::sys::toggle_mute(),
        T_NOTIFICATIONS => {
            reg::set_dword(Root::Cu, "Software\\Microsoft\\Windows\\CurrentVersion\\PushNotifications", "ToastEnabled", b(on));
        }
        T_ADS => {
            reg::set_dword(Root::Cu, "Software\\Microsoft\\Windows\\CurrentVersion\\AdvertisingInfo", "Enabled", b(!on));
        }
        T_EXT => {
            reg::set_dword(Root::Cu, "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced", "HideFileExt", b(!on));
            broadcast_theme();
        }
        _ => {}
    }
}

// Windows 11 power mode (the overlay scheme behind Settings > Power > Power mode)
pub const MODES: [(&str, u128); 3] = [
    ("Best efficiency", 0x961cc777_2547_4f9d_8174_7d86181b8a7a),
    ("Balanced", 0x00000000_0000_0000_0000_000000000000),
    ("Best performance", 0xded574b5_45a0_4f42_8737_46345c09c238),
];

fn powrprof(name: &[u8]) -> Option<unsafe extern "system" fn(*mut GUID) -> u32> {
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    unsafe {
        let lib = LoadLibraryW(windows::core::w!("powrprof.dll")).ok()?;
        let f = GetProcAddress(lib, windows::core::PCSTR(name.as_ptr()))?;
        Some(std::mem::transmute(f))
    }
}

pub fn power_mode() -> usize {
    let Some(get) = powrprof(b"PowerGetEffectiveOverlayScheme\0") else { return 1 };
    let mut g = GUID::zeroed();
    if unsafe { get(&mut g) } != 0 {
        return 1;
    }
    MODES.iter().position(|m| GUID::from_u128(m.1) == g).unwrap_or(1)
}

pub fn set_power_mode(i: usize) {
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    unsafe {
        let Ok(lib) = LoadLibraryW(windows::core::w!("powrprof.dll")) else { return };
        let Some(f) = GetProcAddress(lib, windows::core::s!("PowerSetActiveOverlayScheme")) else { return };
        let f: unsafe extern "system" fn(GUID) -> u32 = std::mem::transmute(f);
        let _ = f(GUID::from_u128(MODES[i].1));
    }
}

/// Run PowerShell quietly and return its output
pub fn ps(cmd: &str) -> Option<String> {
    use std::os::windows::process::CommandExt;
    let o = std::process::Command::new("powershell.exe").args(["-NoProfile", "-NonInteractive", "-Command", cmd]).creation_flags(0x08000000).output().ok()?;
    Some(String::from_utf8_lossy(&o.stdout).trim().to_string())
}

fn netsh_wifi() -> Option<(String, u32)> {
    use std::os::windows::process::CommandExt;
    let o = std::process::Command::new("netsh").args(["wlan", "show", "interfaces"]).creation_flags(0x08000000).output().ok()?;
    let t = String::from_utf8_lossy(&o.stdout).to_string();
    let mut ssid = None;
    let mut sig = 0;
    for l in t.lines() {
        let l = l.trim();
        if let Some((k, v)) = l.split_once(':') {
            let k = k.trim();
            if k == "SSID" {
                ssid = Some(v.trim().to_string());
            } else if k == "Signal" {
                sig = v.trim().trim_end_matches('%').parse().unwrap_or(0);
            }
        }
    }
    ssid.filter(|s| !s.is_empty()).map(|s| (s, sig))
}

const WM_BRIGHT: u32 = WM_APP + 60;
const WM_WIFI: u32 = WM_APP + 61;

impl System {
    fn build(&mut self) {
        let mut v: Vec<Item> = Vec::new();
        let head = |s: &str| Item::Head(s.into());
        let info = |a: &str, b: String| Item::Info(a.into(), b);
        let link = |t: &str, d: &str, id: u32, b: &'static str, target: &str| Item::Link(t.into(), d.into(), id, b, target.into());
        let (pname, pglyph, pcolor) = PAGES[self.page];
        match self.page {
            0 => {
                let (name, ver) = win_version();
                let host = std::env::var("COMPUTERNAME").unwrap_or_default();
                v.push(Item::Hero { title: host.clone(), sub: format!("{name}  \u{00B7}  {ver}"), glyph: '\u{E7F8}', color: pcolor });
                v.push(head("About this PC"));
                v.push(info("Device name", host));
                v.push(info("Processor", reg::sz(Root::Lm, "HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0", "ProcessorNameString").unwrap_or_default().trim().to_string()));
                v.push(info("Installed memory", ui::bytes(ram_total())));
                v.push(info("Windows", name));
                v.push(info("Version", ver));
                let up = unsafe { windows::Win32::System::SystemInformation::GetTickCount64() } / 1000;
                v.push(info("Up time", format!("{} days, {} hours, {} minutes", up / 86400, up / 3600 % 24, up / 60 % 60)));
                v.push(head("Tools"));
                v.push(link("Device Manager", "Hardware and drivers on this PC.", A_DEVICES, "Open", ""));
                v.push(link("Task Manager", "Apps, processes and performance.", A_TASKMGR, "Open", ""));
                v.push(link("Control Panel", "Classic settings and tools.", A_CONTROL, "Open", ""));
                v.push(link("Rename this PC", "Choose a new name for this PC in Windows.", A_RENAME, "Rename\u{2026}", "ms-settings:about"));
                v.push(link("Notifications", "", A_NATIVE, "Windows Settings", "ms-settings:notifications"));
                v.push(Item::Toggle("Show notifications".into(), "Banners from apps and Windows.".into(), T_NOTIFICATIONS));
            }
            1 => {
                v.push(head("Sound"));
                let out = crate::sys::output_name().unwrap_or_else(|| "No output device".into());
                v.push(Item::Slider("Volume".into(), S_VOLUME, self.volume, format!("{:.0}%", self.volume * 100.0)));
                v.push(Item::Toggle("Mute".into(), String::new(), T_MUTE));
                v.push(info("Output", out));
                v.push(link("Sound devices", "Choose inputs and outputs, and set levels for each device.", A_SOUNDCPL, "Open", "mmsys.cpl"));
                v.push(head("Display"));
                match self.bright {
                    Some(b) => v.push(Item::Slider("Brightness".into(), S_BRIGHT, b, format!("{:.0}%", b * 100.0))),
                    None => v.push(Item::Note("Brightness can be changed only on built-in screens.".into())),
                }
                v.push(link("Scale, resolution and night light", "", A_DISPLAY, "Windows Settings", "ms-settings:display"));
                v.push(link("Bluetooth & devices", "Pair headphones, mice, keyboards and printers.", A_BLUETOOTH, "Windows Settings", "ms-settings:bluetooth"));
            }
            2 => {
                match crate::sys::battery() {
                    Some((pct, charging)) => {
                        v.push(Item::Hero { title: format!("{pct}%"), sub: if charging { "Plugged in and charging".into() } else { "On battery".into() }, glyph: '\u{EBA6}', color: if pct <= 20 { 0xff453a } else { 0x30d158 } });
                        v.push(Item::Meter("Battery level".into(), String::new(), pct as f32 / 100.0, if pct <= 20 { ui::RED } else { ui::GREEN }, 0, String::new()));
                    }
                    None => v.push(Item::Hero { title: "Plugged in".into(), sub: "This PC has no battery.".into(), glyph: '\u{E83E}', color: 0x30d158 }),
                }
                v.push(head("Power mode"));
                v.push(Item::Seg("Power mode".into(), 1, MODES.iter().map(|m| m.0).collect(), self.power_mode));
                v.push(Item::Note("Best efficiency saves battery; Best performance makes the PC faster and warmer.".into()));
                v.push(head("More"));
                v.push(link("Screen and sleep", "When the screen turns off and the PC sleeps.", A_NATIVE, "Windows Settings", "ms-settings:powersleep"));
                v.push(link("Battery usage", "Which apps use the most battery.", A_NATIVE, "Windows Settings", "ms-settings:batterysaver-usagedetails"));
            }
            3 => {
                v.push(head("Drives"));
                for (i, (root, label, total, free)) in drives().into_iter().enumerate() {
                    let used = total.saturating_sub(free);
                    let t = used as f32 / total.max(1) as f32;
                    let c = if t > 0.9 { ui::RED } else if t > 0.75 { ui::ORANGE } else { ui::BLUE };
                    v.push(Item::Meter(format!("{label} ({})", root.trim_end_matches('\\')), format!("{} used of {}  \u{00B7}  {} free", ui::bytes(used), ui::bytes(total), ui::bytes(free)), t, c, A_OPEN_DRIVE + 100 * (i as u32 + 1), root));
                }
                v.push(head("Free up space"));
                v.push(link("Disk Cleanup", "Remove temporary files, old updates and the Recycle Bin.", A_STORAGE_CLEAN, "Clean Up\u{2026}", ""));
                v.push(link("Storage settings", "Storage Sense and cleanup recommendations.", A_NATIVE, "Windows Settings", "ms-settings:storagesense"));
            }
            4 => {
                let online = crate::sys::online();
                let (title, sub) = match (&self.wifi, online) {
                    (Some((ssid, sig)), _) => (ssid.clone(), format!("Wi-Fi  \u{00B7}  signal {sig}%  \u{00B7}  {}", if online { "Connected to the internet" } else { "No internet" })),
                    (None, true) => ("Connected".into(), "Connected to the internet".into()),
                    (None, false) => ("Not connected".into(), "No internet connection".into()),
                };
                v.push(Item::Hero { title, sub, glyph: if self.wifi.is_some() { '\u{E701}' } else { '\u{E839}' }, color: if online { 0x0a84ff } else { 0x8e8e93 } });
                v.push(head("Connections"));
                v.push(link("Wi-Fi networks", "Choose a network and manage known networks.", A_NATIVE, "Windows Settings", "ms-settings:network-wifi"));
                v.push(link("Network adapters", "Ethernet, Wi-Fi and VPN adapters.", A_NETCONN, "Open", "ncpa.cpl"));
                v.push(link("VPN", "", A_NATIVE, "Windows Settings", "ms-settings:network-vpn"));
                v.push(link("Proxy", "", A_NATIVE, "Windows Settings", "ms-settings:network-proxy"));
                v.push(link("Airplane mode", "", A_NATIVE, "Windows Settings", "ms-settings:network-airplanemode"));
            }
            5 => {
                v.push(head("Colors"));
                v.push(Item::Toggle("Dark mode for apps".into(), "Windows apps and many others use dark colors.".into(), T_DARK_APPS));
                v.push(Item::Toggle("Dark mode for Windows".into(), "Start, the taskbar and notifications.".into(), T_DARK_SYS));
                v.push(Item::Toggle("Transparency effects".into(), "Windows and surfaces look translucent.".into(), T_TRANSPARENCY));
                v.push(Item::Toggle("Accent color on title bars".into(), String::new(), T_ACCENT_TITLES));
                v.push(head("Background"));
                v.push(link("Desktop background", "Choose a picture for Windows and the Rusted desktop.", A_WALLPAPER, "Choose\u{2026}", ""));
                v.push(link("Themes, lock screen and fonts", "", A_NATIVE, "Windows Settings", "ms-settings:personalization"));
                v.push(head("Rusted"));
                v.push(link("Rusted appearance", "Theme, accent, font, menu bar and Dock.", A_RUSTED, "Open", "appearance"));
            }
            6 => {
                if !self.apps_loaded {
                    self.apps = installed_apps();
                    self.apps_loaded = true;
                }
                v.push(head("Manage"));
                v.push(link("Startup apps", "Apps that start when you sign in.", A_STARTUP, "Open", ""));
                v.push(link("Default apps", "Choose which apps open files and links.", A_DEFAULTS, "Windows Settings", "ms-settings:defaultapps"));
                v.push(Item::Head(format!("Installed apps ({})", self.apps.len())));
                let q = self.search.text.to_lowercase();
                for (i, a) in self.apps.iter().enumerate() {
                    if q.is_empty() || a.name.to_lowercase().contains(&q) || a.publisher.to_lowercase().contains(&q) {
                        v.push(Item::App(i));
                    }
                }
            }
            7 => {
                let user = std::env::var("USERNAME").unwrap_or_default();
                v.push(Item::Hero { title: user.clone(), sub: format!("Signed in on {}", std::env::var("COMPUTERNAME").unwrap_or_default()), glyph: '\u{E77B}', color: 0x64d2ff });
                v.push(head("Account"));
                v.push(info("User name", user));
                v.push(info("Profile folder", std::env::var("USERPROFILE").unwrap_or_default()));
                v.push(link("Your info and picture", "", A_NATIVE, "Windows Settings", "ms-settings:yourinfo"));
                v.push(link("Sign-in options", "Windows Hello, PIN and password.", A_NATIVE, "Windows Settings", "ms-settings:signinoptions"));
                v.push(link("Other users", "", A_NATIVE, "Windows Settings", "ms-settings:otherusers"));
            }
            8 => {
                let mut tz = windows::Win32::System::Time::DYNAMIC_TIME_ZONE_INFORMATION::default();
                unsafe {
                    let _ = windows::Win32::System::Time::GetDynamicTimeZoneInformation(&mut tz);
                }
                let zone = String::from_utf16_lossy(&tz.TimeZoneKeyName[..tz.TimeZoneKeyName.iter().position(|c| *c == 0).unwrap_or(0)]);
                v.push(Item::Hero { title: crate::sys::clock(), sub: zone.clone(), glyph: '\u{E775}', color: 0x5e5ce6 });
                v.push(head("Time"));
                v.push(info("Time zone", zone));
                v.push(info("Bias", format!("UTC{:+}", -tz.Bias / 60)));
                v.push(link("Date and time", "Set the time zone and sync the clock.", A_NATIVE, "Windows Settings", "ms-settings:dateandtime"));
                v.push(head("Language"));
                v.push(info("Display language", reg::sz(Root::Cu, "Control Panel\\International", "LocaleName").unwrap_or_default()));
                v.push(link("Language and region", "", A_NATIVE, "Windows Settings", "ms-settings:regionlanguage"));
                v.push(link("Typing and keyboard", "", A_NATIVE, "Windows Settings", "ms-settings:typing"));
            }
            _ => {
                v.push(head("Privacy"));
                v.push(Item::Toggle("Turn off the advertising ID".into(), "Apps cannot use it for personalized ads.".into(), T_ADS));
                v.push(Item::Toggle("Show file name extensions".into(), "Files show their full name, such as photo.jpg.".into(), T_EXT));
                v.push(link("More privacy switches", "Telemetry, ads, Copilot and background apps.", A_TWEAKS, "Windows Tweaks", ""));
                v.push(link("App permissions", "Camera, microphone and location.", A_NATIVE, "Windows Settings", "ms-settings:privacy"));
                v.push(head("Security"));
                v.push(link("Windows Security", "Virus protection, firewall and device security.", A_SECURITY, "Open", "windowsdefender:"));
                v.push(head("Windows Update"));
                v.push(link("Check for updates", "Download and install the latest updates.", A_UPDATE, "Check Now", "ms-settings:windowsupdate-action"));
                v.push(link("Update history", "", A_NATIVE, "Windows Settings", "ms-settings:windowsupdate-history"));
            }
        }
        let _ = (pname, pglyph);
        self.items = v;
    }

    fn go(&mut self, p: usize) {
        if p == self.page {
            return;
        }
        self.trail.truncate(self.at + 1);
        self.trail.push(p);
        self.at += 1;
        self.show(p);
    }

    /// Back or forward through the visited pages
    fn step(&mut self, fwd: bool) {
        if fwd && self.at + 1 < self.trail.len() {
            self.at += 1;
        } else if !fwd && self.at > 0 {
            self.at -= 1;
        } else {
            return;
        }
        self.show(self.trail[self.at]);
    }

    /// Pages that match the sidebar search
    fn found(&self) -> Vec<usize> {
        let q = self.find.text.trim().to_lowercase();
        (0..PAGES.len()).filter(|i| q.is_empty() && *i != 7 || !q.is_empty() && (PAGES[*i].0.to_lowercase().contains(&q) || WORDS[*i].contains(&q))).collect()
    }

    fn show(&mut self, p: usize) {
        self.page = p;
        self.search.text.clear();
        self.search.focused = false;
        self.refresh_page();
        self.kit.new_page();
    }

    fn refresh_page(&mut self) {
        match self.page {
            1 => {
                self.volume = crate::sys::volume().map(|v| v.0).unwrap_or(0.0);
                let h = self.hwnd.0 as isize;
                std::thread::spawn(move || {
                    let v = ps("(Get-CimInstance -Namespace root/WMI -ClassName WmiMonitorBrightness -ErrorAction SilentlyContinue | Select-Object -First 1).CurrentBrightness").and_then(|s| s.parse::<f32>().ok());
                    let enc = v.map(|v| v as isize).unwrap_or(-1);
                    unsafe {
                        let _ = PostMessageW(Some(HWND(h as _)), WM_BRIGHT, WPARAM(0), LPARAM(enc));
                    }
                });
            }
            2 => self.power_mode = power_mode(),
            4 => {
                let h = self.hwnd.0 as isize;
                std::thread::spawn(move || {
                    let w = netsh_wifi();
                    let b = Box::new(w);
                    unsafe {
                        let _ = PostMessageW(Some(HWND(h as _)), WM_WIFI, WPARAM(0), LPARAM(Box::into_raw(b) as isize));
                    }
                });
            }
            _ => {}
        }
        self.build();
    }

    fn act(&mut self, id: u32, target: &str) {
        match id {
            A_NATIVE | A_RENAME | A_DEFAULTS | A_BLUETOOTH | A_DISPLAY | A_UPDATE | A_SECURITY => ui::open_native(target),
            A_SOUNDCPL | A_NETCONN => {
                let _ = std::process::Command::new("control.exe").arg(target).spawn();
            }
            A_DEVICES => ctx::open("rusted:devices"),
            A_TASKMGR => ctx::open("rusted:taskmgr"),
            A_CONTROL => ctx::open("rusted:control"),
            A_RUSTED => ctx::open_args("rusted:settings", target),
            A_TWEAKS => ctx::open("rusted:tweaks"),
            A_STARTUP => ctx::open_args("rusted:tweaks", "startup"),
            A_STORAGE_CLEAN => {
                let _ = std::process::Command::new("cleanmgr.exe").spawn();
            }
            A_WALLPAPER => {
                let f = [("Pictures", "*.jpg;*.jpeg;*.png;*.bmp;*.gif;*.webp;*.jfif"), ("All Files", "*.*")];
                if let Some(p) = appkit::open_file(self.hwnd, &f) {
                    let wide: Vec<u16> = p.encode_utf16().chain(std::iter::once(0)).collect();
                    unsafe {
                        let _ = SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, Some(wide.as_ptr() as _), SPIF_UPDATEINIFILE | SPIF_SENDCHANGE);
                    }
                    cfg::set("desktop_image", &p);
                    cfg::notify();
                }
            }
            n if n > 100 && n % 100 == A_OPEN_DRIVE => ctx::open_args("rusted:files", target),
            _ => {}
        }
    }

    fn uninstall(&mut self, i: usize) {
        let Some(a) = self.apps.get(i).cloned() else { return };
        if !appkit::ask(self.hwnd, &format!("Uninstall {}? Its uninstaller will open.", a.name)) {
            return;
        }
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("cmd.exe").raw_arg(format!("/C \"{}\"", a.uninstall)).creation_flags(0x08000000).spawn();
    }

    fn slider_set(&mut self, id: u32, mx: f32, done: bool) {
        let Some(&(_, sx, sw, _)) = self.sliders.iter().find(|s| s.3 == id) else { return };
        let t = ((mx - sx) / sw).clamp(0.0, 1.0);
        match id {
            S_VOLUME => {
                self.volume = t;
                crate::sys::set_volume(t);
            }
            S_BRIGHT => {
                self.bright = Some(t);
                if done {
                    let v = (t * 100.0).round() as i32;
                    std::thread::spawn(move || {
                        let _ = ps(&format!("Get-CimInstance -Namespace root/WMI -ClassName WmiMonitorBrightnessMethods | Invoke-CimMethod -MethodName WmiSetBrightness -Arguments @{{Timeout=1;Brightness={v}}}"));
                    });
                }
            }
            _ => {}
        }
        self.build();
    }

    fn row_target(&self, r: usize) -> String {
        match self.items.get(r) {
            Some(Item::Link(_, _, _, _, t)) => t.clone(),
            Some(Item::Meter(_, _, _, _, _, t)) => t.clone(),
            _ => String::new(),
        }
    }

    fn draw_hero(&self, s: &mut Surface, x: f32, y: f32, w: f32, title: &str, sub: &str, glyph: char, color: u32) -> f32 {
        let h = 142.0;
        ui::card(s, x, y, w, h);
        ui::tile(s, glyph, color, x + (w - 54.0) / 2.0, y + 18.0, 54.0);
        s.text(title, x + 16.0, y + 80.0, w - 32.0, 26.0, 18.0, 700, FG, Align::C);
        s.text(sub, x + 16.0, y + 106.0, w - 32.0, 20.0, T_SMALL, 400, DIM, Align::C);
        h + 16.0
    }

    /// Height of a row inside a group; None for items outside groups
    fn row_h(&self, i: usize) -> Option<f32> {
        Some(match self.items.get(i)? {
            Item::Info(..) => 38.0,
            Item::Toggle(_, d, _) | Item::Link(_, d, ..) => if d.is_empty() { 40.0 } else { 52.0 },
            Item::Slider(..) | Item::Seg(..) => 46.0,
            Item::Meter(_, sub, ..) => if sub.is_empty() { 54.0 } else { 72.0 },
            Item::App(_) => 48.0,
            _ => return None,
        })
    }

    fn side(&mut self, s: &mut Surface, h: f32) {
        ui::side(s, SIDE_W, h);
        let top = appkit::BAR;
        self.find.draw(s, 10.0, top, SIDE_W - 20.0, 28.0, "Search", self.kit.fade(H_FIND));
        self.kit.hits.add(H_FIND, 10.0, top, SIDE_W - 20.0, 28.0);
        let mut y = top + 38.0;
        if self.find.text.trim().is_empty() {
            // account
            let id = H_NAV + 7;
            let on = self.page == 7;
            if on {
                s.rrect(10.0, y, SIDE_W - 20.0, 50.0, 9.0, ACCENT);
            } else {
                ui::hover_row(s, 10.0, y, SIDE_W - 20.0, 50.0, self.kit.fade(id));
            }
            let ink = if on { gfx::on_accent() } else { FG };
            let user = std::env::var("USERNAME").unwrap_or_default();
            s.raw = true;
            s.grad(17.0, y + 7.0, 36.0, 36.0, 18.0, rgb(0xa5abb8), rgb(0x868b97));
            s.text(&user.chars().next().unwrap_or('?').to_uppercase().to_string(), 17.0, y + 7.0, 36.0, 36.0, 17.0, 600, ui::WHITE, Align::C);
            s.raw = false;
            s.text(&user, 62.0, y + 7.0, SIDE_W - 78.0, 20.0, T_BODY, 600, ink, Align::L);
            s.text("Windows Account", 62.0, y + 25.0, SIDE_W - 78.0, 16.0, 11.0, 400, if on { alpha(ink, 0.85) } else { DIM }, Align::L);
            self.kit.hits.add(id, 10.0, y, SIDE_W - 20.0, 50.0);
            y += 62.0;
        }
        let nav: Vec<(usize, &str, char, u32)> = self.found().into_iter().map(|i| (i, PAGES[i].0, PAGES[i].1, PAGES[i].2)).collect();
        if nav.is_empty() {
            s.text("No results", 10.0, y + 10.0, SIDE_W - 20.0, 24.0, T_BODY, 400, DIM, Align::C);
        }
        self.kit.nav(s, &nav, &[4, 6, 8], self.page, y, h, H_NAV, true);
    }
}

impl App for System {
    fn render(&mut self, s: &mut Surface, w: f32, h: f32) {
        self.kit.hits.clear();
        self.sliders.clear();
        s.rrect(0.0, 0.0, w, h, 0.0, BG);
        self.side(s, h);
        let top = appkit::BAR;
        let room = w - SIDE_W - 48.0;
        let cw = room.min(720.0);
        let x0 = SIDE_W + 24.0 + (room - cw) / 2.0;
        self.kit.view_h = h;
        let mut y = top + 8.0 - self.kit.scroll + self.kit.rise();
        s.clip(SIDE_W, top, w - SIDE_W, h - top);
        self.kit.hits.floor = top;
        self.kit.content_begin(s);
        let n = self.items.len();
        let mut inside = false;
        for r in 0..n {
            let rh = self.row_h(r);
            let first = rh.is_some() && !inside;
            if first {
                // one background for the whole group
                let total: f32 = (r..n).map_while(|i| self.row_h(i)).sum();
                ui::card(s, x0, y, cw, total);
            } else if rh.is_none() && inside {
                y += 10.0;
            }
            inside = rh.is_some();
            let rh = rh.unwrap_or(0.0);
            if rh > 0.0 && (y > h || y + rh < top) {
                y += rh;
                continue;
            }
            let item = self.items[r].clone();
            let id = H_ROW + r as u32;
            let f = self.kit.fade(id);
            let (tx, tr) = (x0 + 14.0, x0 + cw - 14.0);
            if inside && !first {
                let lx = if matches!(item, Item::App(_)) { x0 + 52.0 } else { tx };
                s.line(lx, y, tr, y, alpha(FG, 0.07), 1.0);
            }
            // title, with a second line when there is a description
            let two = |s: &mut Surface, t: &str, d: &str, tw: f32| {
                if d.is_empty() {
                    s.text(t, tx, y, tw, rh, T_BODY, 400, FG, Align::L);
                } else {
                    s.text(t, tx, y + 8.0, tw, 19.0, T_BODY, 400, FG, Align::L);
                    s.text(d, tx, y + 27.0, tw, 17.0, 11.5, 400, DIM, Align::L);
                }
            };
            match item {
                Item::Head(t) => {
                    y += if r == 0 { 0.0 } else { 8.0 };
                    ui::section(s, &t, x0, y, cw);
                    y += 26.0;
                }
                Item::Hero { title, sub, glyph, color } => y += self.draw_hero(s, x0, y, cw, &title, &sub, glyph, color),
                Item::Note(t) => {
                    let bh = s.text_block(&t, x0 + 4.0, y, cw - 8.0, 11.5, 400, DIM, true);
                    y += bh + 12.0;
                }
                Item::Info(a, b) => {
                    s.text(&a, tx, y, cw * 0.4, rh, T_BODY, 400, FG, Align::L);
                    s.text(&b, x0 + cw * 0.35, y, cw * 0.65 - 14.0, rh, T_BODY, 400, DIM, Align::R);
                }
                Item::Toggle(t, d, tid) => {
                    two(s, &t, &d, cw - 90.0);
                    appkit::toggle(s, tr - 40.0, y + rh / 2.0 - 12.0, if toggle_state(tid) { 1.0 } else { 0.0 }, true);
                    self.kit.hits.add(id, x0, y, cw, rh);
                }
                Item::Slider(t, sid, val, label) => {
                    s.text(&t, tx, y, 140.0, rh, T_BODY, 400, FG, Align::L);
                    let sw = (cw * 0.42).min(280.0);
                    let sx = tr - 48.0 - sw;
                    s.glyph(if sid == S_VOLUME { '\u{E767}' } else { '\u{E706}' }, sx - 32.0, y, 24.0, rh, 13.0, DIM);
                    appkit::slider(s, sx, y + rh / 2.0 - 12.0, sw, val, f > 0.5 || self.drag == Some(sid));
                    s.text(&label, tr - 44.0, y, 44.0, rh, T_BODY, 400, DIM, Align::R);
                    self.sliders.push((r, sx, sw, sid));
                    self.kit.hits.add(id, sx - 12.0, y + 6.0, sw + 24.0, rh - 12.0);
                }
                Item::Seg(t, _, opts, sel) => {
                    s.text(&t, tx, y, 160.0, rh, T_BODY, 400, FG, Align::L);
                    let sw = (cw - 160.0).min(400.0);
                    let sx = tr - sw;
                    let base = H_OPT + r as u32 * 10;
                    let hover = self.kit.hover.filter(|h| (base..base + 10).contains(h)).map(|h| (h - base) as usize);
                    appkit::segmented(s, sx, y + rh / 2.0 - 14.0, sw, &opts, sel, hover);
                    let ow = sw / opts.len() as f32;
                    for o in 0..opts.len() {
                        self.kit.hits.add(base + o as u32, sx + ow * o as f32, y + rh / 2.0 - 14.0, ow, 28.0);
                    }
                }
                Item::Link(t, d, _, b, _) => {
                    let native = b == "Windows Settings";
                    let bw = if native { 40.0 } else { s.measure(b, 13.0, 500) + 28.0 };
                    if native {
                        ui::hover_row(s, x0, y, cw, rh, f);
                    }
                    two(s, &t, &d, cw - bw - 44.0);
                    if native {
                        s.glyph('\u{E8A7}', tr - 20.0, y, 20.0, rh, 11.0, DIM);
                    } else {
                        appkit::button(s, tr - bw, y + rh / 2.0 - 13.0, bw, 26.0, b, f > 0.5, false, true);
                    }
                    self.kit.hits.add(id, x0, y, cw, rh);
                }
                Item::Meter(t, sub, val, c, _, target) => {
                    if !target.is_empty() {
                        ui::hover_row(s, x0, y, cw, rh, f);
                        self.kit.hits.add(id, x0, y, cw, rh);
                    }
                    s.text(&t, tx, y + 10.0, cw - 120.0, 19.0, T_BODY, 400, FG, Align::L);
                    s.text(&format!("{:.0}%", val * 100.0), tr - 100.0, y + 10.0, 100.0, 19.0, T_BODY, 400, DIM, Align::R);
                    ui::meter(s, tx, y + 34.0, cw - 28.0, 8.0, val, c);
                    if !sub.is_empty() {
                        s.text(&sub, tx, y + 47.0, cw - 28.0, 17.0, 11.5, 400, DIM, Align::L);
                    }
                }
                Item::App(i) => {
                    let a = &self.apps[i];
                    ui::hover_row(s, x0, y, cw, rh, f);
                    let (isz, iy) = (28.0, y + (rh - 28.0) / 2.0);
                    let l = a.icon.to_lowercase();
                    let px = if l.ends_with(".exe") || l.ends_with(".ico") { ctx::icon(&format!("ia|{}", a.icon), &a.icon, 64) } else { None };
                    match px {
                        Some(px) => s.image(&format!("ia|{}", a.icon), &px, tx, iy, isz, isz),
                        None => gfx::placeholder(s, &a.name, tx, iy, isz),
                    }
                    s.text(&a.name, x0 + 52.0, y + 6.0, cw - 270.0, 19.0, T_BODY, 400, FG, Align::L);
                    let meta = [a.publisher.as_str(), a.version.as_str()].iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join("  \u{00B7}  ");
                    s.text(&meta, x0 + 52.0, y + 25.0, cw - 270.0, 17.0, 11.5, 400, DIM, Align::L);
                    if a.size > 0 {
                        s.text(&ui::bytes(a.size), tr - 200.0, y, 96.0, rh, T_SMALL, 400, DIM, Align::R);
                    }
                    if f > 0.05 {
                        s.opacity *= f;
                        appkit::button(s, tr - 90.0, y + rh / 2.0 - 13.0, 90.0, 26.0, "Uninstall", false, false, true);
                        s.opacity = self.kit.page_t();
                    }
                    self.kit.hits.add(id, x0, y, cw, rh);
                }
            }
            y += rh;
        }
        self.kit.content_h = y + self.kit.scroll + 24.0;
        self.kit.content_end(s);
        s.unclip();
        self.kit.hits.floor = 0.0;
        self.kit.scrollbar(s, w - 8.0, top, h - top);
        // toolbar: back and forward, the page title
        s.rrect(SIDE_W, 0.0, w - SIDE_W, top, 0.0, BG);
        let bx = SIDE_W + 14.0;
        s.rrect(bx, 10.0, 70.0, 32.0, 16.0, alpha(FG, 0.06));
        s.line(bx + 35.0, 19.0, bx + 35.0, 33.0, alpha(FG, 0.12), 1.0);
        for (id, x, g, on) in [(H_BACK, bx + 2.0, '\u{E76B}', self.at > 0), (H_FWD, bx + 36.0, '\u{E76C}', self.at + 1 < self.trail.len())] {
            let f = self.kit.fade(id);
            if on && f > 0.0 {
                s.rrect(x, 12.0, 32.0, 28.0, 14.0, alpha(FG, 0.1 * f));
            }
            s.glyph(g, x, 10.0, 32.0, 32.0, 12.0, if on { FG } else { alpha(FG, 0.28) });
            self.kit.hits.add(id, x, 10.0, 32.0, 32.0);
        }
        s.text(PAGES[self.page].0, bx + 84.0, 0.0, w - bx - 100.0, top, 15.5, 700, FG, Align::L);
        if self.page == 6 {
            let sw = 220.0f32.min((w - SIDE_W) * 0.4);
            self.search.draw(s, w - 14.0 - sw, 12.0, sw, 28.0, "Search apps", self.kit.fade(H_SEARCH));
            self.kit.hits.add(H_SEARCH, w - 14.0 - sw, 12.0, sw, 28.0);
        }
        ui::bar_edge(s, SIDE_W, w, self.kit.scroll);
    }

    fn tick(&mut self) -> bool {
        self.kit.tick() || self.search.focused || self.find.focused
    }

    fn handle(&mut self, hwnd: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        if m == WM_MOUSEMOVE {
            if let Some(id) = self.drag {
                let (x, _) = appkit::mouse(lp);
                self.slider_set(id, x, false);
                appkit::redraw(hwnd);
                return Some(LRESULT(0));
            }
        }
        if let Some(r) = self.kit.common(hwnd, m, wp, lp) {
            return Some(r);
        }
        match m {
            WM_LBUTTONDOWN => {
                let id = self.kit.clicked(lp);
                self.search.focused = id == Some(H_SEARCH);
                self.find.focused = id == Some(H_FIND);
                if let Some(id) = id {
                    if (H_ROW..H_OPT).contains(&id) {
                        if let Some(Item::Slider(_, sid, _, _)) = self.items.get((id - H_ROW) as usize) {
                            let sid = *sid;
                            self.drag = Some(sid);
                            unsafe {
                                SetCapture(hwnd);
                            }
                            let (x, _) = appkit::mouse(lp);
                            self.slider_set(sid, x, false);
                        }
                    }
                }
                ctx::animate();
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                if let Some(sid) = self.drag.take() {
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    let (x, _) = appkit::mouse(lp);
                    self.slider_set(sid, x, true);
                    appkit::redraw(hwnd);
                    return Some(LRESULT(0));
                }
                match self.kit.clicked(lp) {
                    Some(H_BACK) => self.step(false),
                    Some(H_FWD) => self.step(true),
                    Some(id) if (H_NAV..H_NAV + PAGES.len() as u32).contains(&id) => self.go((id - H_NAV) as usize),
                    Some(id) if id >= H_OPT => {
                        let o = ((id - H_OPT) % 10) as usize;
                        if self.page == 2 {
                            set_power_mode(o);
                            self.power_mode = power_mode();
                            self.build();
                        }
                    }
                    Some(id) if id >= H_ROW => {
                        let r = (id - H_ROW) as usize;
                        match self.items.get(r).cloned() {
                            Some(Item::Toggle(_, _, t)) => {
                                set_toggle(t, !toggle_state(t));
                                self.build();
                            }
                            Some(Item::Link(_, _, a, _, target)) => self.act(a, &target),
                            Some(Item::Meter(_, _, _, _, a, target)) if !target.is_empty() => self.act(a, &target),
                            Some(Item::App(i)) => self.uninstall(i),
                            _ => {}
                        }
                    }
                    _ => {}
                }
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_XBUTTONUP => {
                self.step((wp.0 >> 16) & 0xffff == 2);
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_CHAR => {
                if self.find.focused {
                    if wp.0 == 13 {
                        if let Some(p) = self.found().first().copied() {
                            self.go(p);
                        }
                    } else {
                        self.find.key(m, wp);
                    }
                }
                if self.search.key(m, wp) {
                    self.kit.scroll_to = 0.0;
                    self.build();
                }
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_TIMER if wp.0 == 3 => {
                if self.page == 1 && self.drag.is_none() {
                    self.volume = crate::sys::volume().map(|v| v.0).unwrap_or(self.volume);
                    self.build();
                    appkit::redraw(hwnd);
                } else if self.page == 2 || self.page == 8 {
                    self.build();
                    appkit::redraw(hwnd);
                }
                Some(LRESULT(0))
            }
            WM_BRIGHT => {
                self.bright = if lp.0 >= 0 { Some(lp.0 as f32 / 100.0) } else { None };
                self.build();
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_WIFI => {
                let b = unsafe { Box::from_raw(lp.0 as *mut Option<(String, u32)>) };
                self.wifi = *b;
                self.build();
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_KEYDOWN => {
                use windows::Win32::UI::Input::KeyboardAndMouse::*;
                let vk = VIRTUAL_KEY(wp.0 as u16);
                if !self.search.focused && !self.find.focused {
                    if vk == VK_DOWN && self.page + 1 < PAGES.len() {
                        self.go(self.page + 1);
                    } else if vk == VK_UP && self.page > 0 {
                        self.go(self.page - 1);
                    }
                }
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            _ => None,
        }
    }

    fn settings_changed(&mut self, hwnd: HWND) {
        self.build();
        appkit::redraw(hwnd);
    }
}

/// Page for an ms-settings: link or a page name
pub fn page_for(arg: &str) -> usize {
    let a = arg.to_lowercase();
    let a = a.trim_start_matches("ms-settings:");
    let pick = [
        (&["sound", "display", "bluetooth", "devices", "nightlight", "mousetouchpad"][..], 1),
        (&["power", "battery", "batterysaver", "powersleep"][..], 2),
        (&["storage", "storagesense"][..], 3),
        (&["network", "wifi", "ethernet", "vpn", "proxy", "airplane", "datausage"][..], 4),
        (&["personalization", "colors", "themes", "lockscreen", "background", "taskbar", "start"][..], 5),
        (&["apps", "appsfeatures", "defaultapps", "startupapps", "optionalfeatures"][..], 6),
        (&["accounts", "yourinfo", "signinoptions", "otherusers", "emailandaccounts"][..], 7),
        (&["dateandtime", "regionlanguage", "typing", "time", "language", "region", "speech", "keyboard"][..], 8),
        (&["privacy", "windowsupdate", "windowsdefender", "update", "security", "recovery", "activation"][..], 9),
    ];
    for (keys, p) in pick {
        if keys.iter().any(|k| a.starts_with(k)) {
            return p;
        }
    }
    if let Some(i) = PAGES.iter().position(|p| p.0.to_lowercase().replace([' ', '&'], "") == a.replace([' ', '&'], "")) {
        return i;
    }
    0
}

pub fn main(arg: Option<String>) {
    appkit::run(Spec { kind: Kind::System, title: "System Settings".into(), w: 1080.0, h: 760.0, min: (780.0, 500.0), resizable: true }, |hwnd| {
        let page = arg.as_deref().map(page_for).unwrap_or(0);
        let mut sys = System {
            hwnd,
            kit: Kit::default(),
            page,
            items: Vec::new(),
            apps: Vec::new(),
            apps_loaded: false,
            search: Input::default(),
            find: Input::default(),
            trail: vec![page],
            at: 0,
            sliders: Vec::new(),
            drag: None,
            volume: 0.0,
            bright: None,
            wifi: None,
            power_mode: 1,
        };
        sys.refresh_page();
        sys.kit.new_page();
        unsafe {
            SetTimer(Some(hwnd), 3, 2000, None);
        }
        let _ = icons::ALL;
        let _ = ACCENT;
        Box::new(sys)
    });
}
