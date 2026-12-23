//! System Settings: the everyday Windows settings in the Rusted style. System information,
//! sound and brightness, power mode and battery, storage, network, personalization, installed apps,
//! account, time and privacy. The detailed pages below them are in more.rs.
use crate::appkit::{self, App, Spec, BG};
use crate::cfg;
use crate::ctx;
use crate::gfx::{self, alpha, rgb, Align, Surface, ACCENT, DIM, FG};
use crate::icons::{self, Kind};
use crate::more;
use crate::reg::{self, Root};
use crate::sysart::{self as art, data, tell, work};
use crate::ui::{self, Input, Kit, SIDE_W, T_BODY, T_SMALL};
use crate::wlan;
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
pub const A_NATIVE: u32 = 1;
pub const A_RUSTED: u32 = 4;
const A_WALLPAPER: u32 = 5;
const A_TWEAKS: u32 = 7;
const A_STORAGE_CLEAN: u32 = 9;
const A_STARTUP: u32 = 16;
const A_DISKS: u32 = 19;
const A_HOME: u32 = 20;
const A_CLOCK: u32 = 21;

// toggles
const T_DARK_APPS: u32 = 1;
const T_DARK_SYS: u32 = 2;
const T_TRANSPARENCY: u32 = 3;
const T_ACCENT_TITLES: u32 = 4;
const T_MUTE: u32 = 5;
const T_NOTIFICATIONS: u32 = 6;
const T_ADS: u32 = 7;
const T_EXT: u32 = 8;
const T_WIFI: u32 = 9;
const T_BT: u32 = 10;
const T_AIR: u32 = 11;

// sliders
const S_VOLUME: u32 = 1;
const S_BRIGHT: u32 = 2;
/// + row, for the sliders of the detailed pages
const S_ROW: u32 = 1000;

const PERS: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";
const DWM: &str = "Software\\Microsoft\\Windows\\DWM";

/// A drawn part of a page
#[derive(Clone)]
pub enum Art {
    Pc,
    Numbers,
    Tools,
    Volume,
    Monitor,
    Battery,
    Dials,
    /// root, label, total, free, holds Windows
    Drive(String, String, u64, u64, bool),
    Route,
    Speed,
    Modes,
    Accents,
    Walls,
    Largest,
    Portrait,
    Clock,
    Shields,
}

#[derive(Clone)]
pub enum Item {
    Head(String),
    Art(Art),
    Info(String, String),
    Toggle(String, String, u32),
    Seg(String, Vec<&'static str>, usize),
    Link(String, String, u32, &'static str, String),
    /// a choice in a list: sign, name, second line, chosen
    Pick(char, String, String, bool, Pick),
    App(usize),
    Note(String),
    /// leads to a detailed page
    Sub(String, String, usize),
    /// rows of the detailed pages, see more.rs
    Flip(String, String, bool, more::Act),
    Choose(String, String, Vec<String>, Option<usize>, more::Act),
    Slide(String, f32, std::rc::Rc<dyn Fn(f32) -> String>, more::Act),
    Do(String, String, &'static str, more::Act),
    Font(String),
    /// state of the whole page: sign, title, second line, color
    Hero(char, String, String, crate::gfx::Color),
}

#[derive(Clone)]
pub enum Pick {
    Output(String),
    Net(Box<wlan::Network>),
    Run(more::Act),
    Nothing,
}

const TOOLS: [(Kind, &str); 6] = [(Kind::TaskManager, "taskmgr"), (Kind::Devices, "devices"), (Kind::Control, "control"), (Kind::Disks, "disks"), (Kind::Services, "services"), (Kind::Tweaks, "tweaks")];

const ACCENTS: [u32; 10] = [0x0a84ff, 0x5e5ce6, 0xbf5af2, 0xff375f, 0xff453a, 0xff9f0a, 0xffd60a, 0x30d158, 0x64d2ff, 0x8e8e93];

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
    /// place of the slider that is being moved
    held: f32,
    volume: f32,
    bright: Option<f32>,
    power_mode: usize,
    live: art::Live,
    sound: Option<windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation>,
    walls: Vec<String>,
    /// apps by size instead of name
    by_size: bool,
    specs: Vec<(&'static str, String)>,
    beat: u32,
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
                name: name.split(" - ").next().unwrap_or(&name).trim().to_string(),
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
        T_WIFI => data(|d| d.wifi.as_ref().map(|w| w.on).unwrap_or(false)),
        T_BT => data(|d| d.bluetooth == Some(Some(true))),
        // nothing that sends is left on
        T_AIR => data(|d| d.wifi.as_ref().map(|w| !w.present || !w.on).unwrap_or(false) && matches!(d.bluetooth, Some(b) if b != Some(true)) && (d.wifi.as_ref().is_some_and(|w| w.present) || d.bluetooth.flatten().is_some())),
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

const WM_BRIGHT: u32 = WM_APP + 60;

/// Protection and the last installed update. Slow.
fn safety() {
    if data(|d| d.safe.is_some()) {
        return;
    }
    // productState of the security center: 0x1000 = protection is on
    let v = ps("$a=@(Get-CimInstance -Namespace root/SecurityCenter2 -ClassName AntiVirusProduct -ErrorAction SilentlyContinue | Where-Object { $_.productState -band 0x1000 }).Count; $d=(New-Object -ComObject Microsoft.Update.AutoUpdate).Results.LastInstallationSuccessDate; \"$a|$(if ($d) { $d.ToString('d MMM yyyy', [cultureinfo]'en-US') })\"").unwrap_or_default();
    let (a, d) = v.split_once('|').unwrap_or(("0", ""));
    let d = if d.is_empty() { "Unknown" } else { d };
    data(|x| x.safe = Some((a != "0", d.to_string())));
}

fn set_wallpaper(p: &str) {
    let wide: Vec<u16> = p.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let _ = SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, Some(wide.as_ptr() as _), SPIF_UPDATEINIFILE | SPIF_SENDCHANGE);
    }
    cfg::set("desktop_image", p);
    cfg::notify();
}

impl System {
    fn build(&mut self) {
        if self.page >= more::SUB {
            self.items = more::rows(self.page, self.hwnd, &self.search.text);
            return;
        }
        let mut v: Vec<Item> = Vec::new();
        let head = |s: &str| Item::Head(s.into());
        let info = |a: &str, b: String| Item::Info(a.into(), b);
        let link = |t: &str, d: &str, id: u32, b: &'static str, target: &str| Item::Link(t.into(), d.into(), id, b, target.into());
        let sub = more::sub;
        match self.page {
            0 => {
                v.push(Item::Art(Art::Pc));
                v.push(Item::Art(Art::Numbers));
                v.push(head("Tools"));
                v.push(Item::Art(Art::Tools));
                v.push(head("General"));
                v.push(Item::Toggle("Show notifications".into(), "Banners from apps and Windows.".into(), T_NOTIFICATIONS));
                v.push(sub("Notifications for each app", "", more::NOTIFY));
                let up = unsafe { windows::Win32::System::SystemInformation::GetTickCount64() } / 1000;
                let part = |n: u64, u: &str| (n > 0).then(|| format!("{n} {u}{}", if n == 1 { "" } else { "s" }));
                let t: Vec<String> = [part(up / 86400, "day"), part(up / 3600 % 24, "hour"), part(up / 60 % 60, "minute")].into_iter().flatten().take(2).collect();
                v.push(info("Running since the last start", if t.is_empty() { "Less than a minute".into() } else { t.join(", ") }));
                v.push(sub("Rename this PC", "", more::RENAME));
                v.push(sub("System information", "Every part of this PC, with a report to copy.", more::INFO));
                v.push(sub("Environment variables", "Path and other values that programs read.", more::ENV));
                v.push(sub("Scheduled tasks", "Programs that Windows starts by itself.", more::TASKS));
            }
            1 => {
                v.push(Item::Art(Art::Volume));
                v.push(head("Play sound on"));
                let out = crate::sys::outputs();
                if out.is_empty() {
                    v.push(Item::Pick('\u{E74F}', "No output device".into(), String::new(), false, Pick::Nothing));
                }
                for (id, name, on) in out {
                    // "Speakers (Realtek Audio)": the device goes on the second line
                    let (a, b) = name.split_once(" (").map(|(a, b)| (a.to_string(), b.trim_end_matches(')').to_string())).unwrap_or((name.clone(), String::new()));
                    let l = name.to_lowercase();
                    let g = if ["head", "ear", "buds", "airpod"].iter().any(|k| l.contains(k)) { '\u{E7F6}' } else if ["hdmi", "display", "monitor", "tv"].iter().any(|k| l.contains(k)) { '\u{E7F4}' } else { '\u{E7F5}' };
                    v.push(Item::Pick(g, a, b, on, Pick::Output(id)));
                }
                v.push(sub("Sound input", "Choose a microphone and its volume.", more::SOUND));
                v.push(head("Display"));
                v.push(Item::Art(Art::Monitor));
                v.push(sub("Scale, resolution and night light", "", more::DISPLAY));
                v.push(head("Bluetooth"));
                match data(|d| d.bluetooth) {
                    Some(None) => v.push(info("Bluetooth", "Not available on this PC".into())),
                    _ => v.push(Item::Toggle("Bluetooth".into(), String::new(), T_BT)),
                }
                v.push(sub("Bluetooth devices", "Pair headphones, mice and keyboards.", more::BLUETOOTH));
                v.push(head("Other devices"));
                v.push(sub("Mouse", "Speed, buttons and wheel.", more::MOUSE));
                v.push(sub("Printers", "", more::PRINTERS));
            }
            2 => {
                v.push(Item::Art(Art::Battery));
                v.push(head("Power mode"));
                v.push(Item::Art(Art::Dials));
                v.push(head("Battery and sleep"));
                v.push(sub("Screen, sleep and energy saver", "Times, lid and power button, power plan.", more::SLEEP));
                v.push(sub("Battery health", "Capacity, and what works hardest right now.", more::BATTERY));
            }
            3 => {
                let sys = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into()).to_uppercase();
                let mut all = drives();
                all.sort_by_key(|d| !d.0.starts_with(&sys));
                for (root, label, total, free) in all {
                    let win = root.starts_with(&sys);
                    v.push(Item::Art(Art::Drive(root.clone(), format!("{label} ({})", root.trim_end_matches('\\')), total, free, win)));
                }
                v.push(head("Free up space"));
                v.push(link("Disk Cleanup", "Remove temporary files, old updates and the Recycle Bin.", A_STORAGE_CLEAN, "Clean Up\u{2026}", ""));
                v.push(link("Disks and partitions", "Every drive of this PC and how it is divided.", A_DISKS, "Open", ""));
                v.push(sub("Storage Sense", "Let Windows clean up by itself.", more::SENSE));
            }
            4 => {
                v.push(Item::Art(Art::Route));
                v.push(Item::Art(Art::Speed));
                let (wifi, busy, error) = data(|d| (d.wifi.clone(), d.busy.clone(), d.error.clone()));
                if let Some(w) = wifi.filter(|w| w.present) {
                    v.push(head("Wi-Fi"));
                    v.push(Item::Toggle("Wi-Fi".into(), String::new(), T_WIFI));
                    if w.on {
                        let mut list = w.list.clone();
                        list.sort_by_key(|n| (!n.connected, std::cmp::Reverse(n.signal)));
                        for n in list.into_iter().take(10) {
                            let sub = if busy == n.name { "Connecting\u{2026}".into() } else if n.connected { "Connected".into() } else if n.profile.is_some() { "Saved".into() } else if n.secure { String::new() } else { "Open network".into() };
                            let g = if n.signal > 70 { '\u{E701}' } else if n.signal > 45 { '\u{E874}' } else if n.signal > 20 { '\u{E873}' } else { '\u{E872}' };
                            v.push(Item::Pick(g, n.name.clone(), sub, n.connected, Pick::Net(Box::new(n))));
                        }
                        if w.blocked {
                            v.push(Item::Pick('\u{E946}', "Networks cannot be listed".into(), "Windows needs location access for this.".into(), false, Pick::Nothing));
                        }
                    }
                    if !error.is_empty() {
                        v.push(Item::Note(error));
                    }
                }
                v.push(head("Details"));
                let ip = art::address();
                v.push(info("Address in this network", if ip.is_empty() { "None".into() } else { ip }));
                v.push(sub("Network adapters", "Ethernet, Wi-Fi and VPN adapters.", more::ADAPTERS));
                v.push(sub("VPN", "", more::VPN));
                v.push(sub("Proxy", "", more::PROXY));
                v.push(Item::Toggle("Airplane mode".into(), "Turns off Wi-Fi and Bluetooth together.".into(), T_AIR));
            }
            5 => {
                v.push(head("Appearance"));
                v.push(Item::Art(Art::Modes));
                v.push(head("Accent color"));
                v.push(Item::Art(Art::Accents));
                v.push(head("Wallpaper"));
                v.push(Item::Art(Art::Walls));
                v.push(link("Choose another picture", "", A_WALLPAPER, "Choose\u{2026}", ""));
                v.push(head("Windows"));
                v.push(Item::Toggle("Transparency effects".into(), "Windows and surfaces look translucent.".into(), T_TRANSPARENCY));
                v.push(Item::Toggle("Accent color on title bars".into(), String::new(), T_ACCENT_TITLES));
                v.push(sub("Lock screen", "", more::LOCK));
                v.push(sub("Fonts", "", more::FONTS));
                v.push(sub("Accessibility", "Magnifier, Narrator and Sticky Keys.", more::ACCESS));
                v.push(link("Rusted appearance", "Fonts, menu bar, Dock, animation and pointer.", A_RUSTED, "Open", "appearance"));
            }
            6 => {
                if !self.apps_loaded {
                    self.apps = installed_apps();
                    self.apps_loaded = true;
                }
                let q = self.search.text.to_lowercase();
                if q.is_empty() {
                    v.push(Item::Art(Art::Largest));
                    v.push(link("Startup apps", "Apps that start when you sign in.", A_STARTUP, "Open", ""));
                    v.push(sub("Default apps", "Choose which apps open files and links.", more::DEFAULTS));
                    v.push(head("Installed apps"));
                    v.push(Item::Seg("Sort by".into(), vec!["Name", "Size"], self.by_size as usize));
                }
                let mut list: Vec<usize> = (0..self.apps.len()).filter(|i| q.is_empty() || self.apps[*i].name.to_lowercase().contains(&q) || self.apps[*i].publisher.to_lowercase().contains(&q)).collect();
                if self.by_size {
                    list.sort_by_key(|i| std::cmp::Reverse(self.apps[*i].size));
                }
                if list.is_empty() {
                    v.push(Item::Note("No app has that name.".into()));
                }
                v.extend(list.into_iter().map(Item::App));
            }
            7 => {
                v.push(Item::Art(Art::Portrait));
                v.push(sub("Sign-in", "Lock after sleep, password and PIN.", more::SIGNIN));
                v.push(sub("Users", "Everyone with an account on this PC.", more::USERS));
                v.push(link("Home folder", "Documents, pictures and other files of this account.", A_HOME, "Open", ""));
            }
            8 => {
                v.push(Item::Art(Art::Clock));
                v.push(sub("Date and time", "Set the time zone and sync the clock.", more::CLOCK));
                v.push(link("World clock and alarms", "", A_CLOCK, "Open", ""));
                v.push(head("Language"));
                v.push(info("Region format", reg::sz(Root::Cu, "Control Panel\\International", "LocaleName").unwrap_or_default()));
                v.push(sub("Language and region", "", more::LANGUAGE));
                v.push(sub("Typing and keyboard", "", more::TYPING));
            }
            _ => {
                v.push(Item::Art(Art::Shields));
                v.push(sub("Windows Security", "Virus protection, scans and firewall.", more::SECURITY));
                v.push(sub("Windows Update", "Look for updates and install them.", more::UPDATES));
                v.push(sub("Startup and recovery", "Restore points, advanced startup and system configuration.", more::RECOVERY));
                let used = art::recent_use();
                if !used.is_empty() {
                    v.push(head("Recently used"));
                    for (g, app, what, when) in used {
                        v.push(Item::Pick(g, app, format!("{what}, {}", when.to_lowercase()), false, Pick::Nothing));
                    }
                }
                v.push(head("Privacy"));
                v.push(Item::Toggle("Turn off the advertising ID".into(), "Apps cannot use it for personalized ads.".into(), T_ADS));
                v.push(Item::Toggle("Show file name extensions".into(), "Files show their full name, such as photo.jpg.".into(), T_EXT));
                v.push(sub("App permissions", "Camera, microphone and location.", more::PERMS));
                v.push(link("More privacy switches", "Telemetry, ads, Copilot and background apps.", A_TWEAKS, "Windows Tweaks", ""));
            }
        }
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
        (0..PAGES.len()).filter(|i| q.is_empty() && *i != 7 || !q.is_empty() && (PAGES[*i].0.to_lowercase().contains(&q) || WORDS[*i].contains(&q)))
            .chain((0..more::PAGES.len()).filter(|i| !q.is_empty() && (more::PAGES[*i].name.to_lowercase().contains(&q) || more::PAGES[*i].words.contains(&q))).map(|i| i + more::SUB))
            .collect()
    }

    fn show(&mut self, p: usize) {
        self.page = p;
        self.search.text.clear();
        self.search.focused = false;
        self.refresh_page();
        self.kit.new_page();
    }

    fn refresh_page(&mut self) {
        let h = self.hwnd;
        self.sound = None;
        match self.page {
            0 => {
                self.live.load();
                if self.specs.is_empty() {
                    let cpu = reg::sz(Root::Lm, "HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0", "ProcessorNameString").unwrap_or_default();
                    let (w, hh, hz) = art::screen_mode();
                    // the words after "with" repeat the graphics chip
                    self.specs = vec![("Processor", cpu.split(" with ").next().unwrap_or("").trim().to_string()), ("Graphics", art::graphics()), ("Memory", ui::bytes(ram_total())), ("Screen", format!("{w} \u{00D7} {hh}, {hz} Hz"))];
                }
            }
            1 => {
                self.volume = crate::sys::volume().map(|v| v.0).unwrap_or(0.0);
                self.sound = crate::sys::meter();
                let to = h.0 as isize;
                std::thread::spawn(move || {
                    let enc = brightness().map(|v| (v * 100.0).round() as isize).unwrap_or(-1);
                    unsafe {
                        let _ = PostMessageW(Some(HWND(to as _)), WM_BRIGHT, WPARAM(0), LPARAM(enc));
                    }
                });
                work(h, || {
                    let b = crate::sys::bluetooth();
                    data(|d| d.bluetooth = Some(b));
                });
            }
            2 => self.power_mode = power_mode(),
            3 => art::count(h),
            4 => {
                self.live.network();
                let to = h.0 as isize;
                work(h, move || {
                    let (w, b) = (wlan::read(), crate::sys::bluetooth());
                    data(|d| {
                        d.wifi = Some(w);
                        d.bluetooth = Some(b);
                    });
                    tell(to);
                    wlan::scan();
                    std::thread::sleep(std::time::Duration::from_secs(3));
                    let w = wlan::read();
                    data(|d| d.wifi = Some(w));
                });
            }
            5 => self.walls = art::wallpapers(),
            9 => work(h, safety),
            p if p >= more::SUB => more::load(p, h),
            _ => {}
        }
        unsafe {
            if self.sound.is_some() {
                SetTimer(Some(h), 4, 40, None);
            } else {
                let _ = KillTimer(Some(h), 4);
            }
        }
        self.build();
    }

    fn pick(&mut self, p: Pick) {
        match p {
            Pick::Output(id) => {
                crate::sys::set_output(&id);
                self.volume = crate::sys::volume().map(|v| v.0).unwrap_or(0.0);
                self.sound = crate::sys::meter();
            }
            Pick::Net(n) if n.connected => {
                if appkit::ask(self.hwnd, &format!("Disconnect from {}?", n.name)) {
                    work(self.hwnd, || {
                        wlan::disconnect();
                        std::thread::sleep(std::time::Duration::from_millis(600));
                        let w = wlan::read();
                        data(|d| d.wifi = Some(w));
                    });
                }
            }
            Pick::Net(n) if wlan::enterprise(&n) => ui::open_native("ms-settings:network-wifi"),
            Pick::Net(n) => {
                let pass = if n.secure && n.profile.is_none() {
                    match crate::popup::prompt(Some(self.hwnd), &format!("Password for {}", n.name), "", "Join") {
                        Some(p) if !p.is_empty() => p,
                        _ => return,
                    }
                } else {
                    String::new()
                };
                data(|d| {
                    d.busy = n.name.clone();
                    d.error.clear();
                });
                work(self.hwnd, move || {
                    let r = wlan::join(&n, &pass);
                    let w = wlan::read();
                    data(|d| {
                        d.busy.clear();
                        d.error = r.err().unwrap_or_default();
                        d.wifi = Some(w);
                    });
                });
            }
            Pick::Run(f) => f(self.hwnd, 0.0),
            Pick::Nothing => return,
        }
        self.build();
    }

    fn switch(&mut self, t: u32) {
        let on = !toggle_state(t);
        match t {
            T_WIFI => {
                data(|d| {
                    if let Some(w) = &mut d.wifi {
                        w.on = on;
                    }
                });
                work(self.hwnd, move || {
                    wlan::set_radio(on);
                    std::thread::sleep(std::time::Duration::from_millis(if on { 2500 } else { 300 }));
                    let w = wlan::read();
                    data(|d| d.wifi = Some(w));
                });
            }
            T_BT => {
                data(|d| d.bluetooth = Some(Some(on)));
                work(self.hwnd, move || {
                    crate::sys::set_bluetooth(on);
                    let b = crate::sys::bluetooth();
                    data(|d| d.bluetooth = Some(b));
                });
            }
            T_AIR => work(self.hwnd, move || {
                wlan::set_radio(!on);
                crate::sys::set_bluetooth(!on);
                std::thread::sleep(std::time::Duration::from_millis(if on { 300 } else { 2500 }));
                let (w, b) = (wlan::read(), crate::sys::bluetooth());
                data(|d| {
                    d.wifi = Some(w);
                    d.bluetooth = Some(b);
                });
            }),
            _ => set_toggle(t, on),
        }
        self.build();
    }

    /// A choice inside a drawn part or a segmented control
    fn option(&mut self, r: usize, o: usize) {
        match self.items.get(r) {
            Some(Item::Seg(..)) => self.by_size = o == 1,
            Some(Item::Art(Art::Dials)) => {
                set_power_mode(o);
                self.power_mode = power_mode();
            }
            Some(Item::Art(Art::Tools)) => ctx::open(&format!("rusted:{}", TOOLS[o].1)),
            Some(Item::Art(Art::Volume)) => crate::sys::toggle_mute(),
            Some(Item::Art(Art::Modes)) => {
                set_dark(o == 1);
                if cfg::s("theme") != "system" {
                    cfg::set("theme", if o == 1 { "dark" } else { "light" });
                    cfg::notify();
                }
            }
            Some(Item::Art(Art::Accents)) => {
                cfg::set("accent", &format!("{:06x}", ACCENTS[o]));
                cfg::notify();
            }
            Some(Item::Art(Art::Walls)) => {
                if let Some(p) = self.walls.get(o).cloned() {
                    set_wallpaper(&p);
                }
            }
            _ => return,
        }
        self.build();
    }

    fn act(&mut self, id: u32, target: &str) {
        match id {
            A_NATIVE => ui::open_native(target),
            A_DISKS => ctx::open("rusted:disks"),
            A_CLOCK => ctx::open("rusted:clock"),
            A_HOME => ctx::open_args("rusted:files", &std::env::var("USERPROFILE").unwrap_or_default()),
            A_RUSTED => ctx::open_args("rusted:settings", target),
            A_TWEAKS => ctx::open("rusted:tweaks"),
            A_STARTUP => ctx::open_args("rusted:tweaks", "startup"),
            A_STORAGE_CLEAN => {
                let _ = std::process::Command::new("cleanmgr.exe").spawn();
            }
            A_WALLPAPER => {
                let f = [("Pictures", "*.jpg;*.jpeg;*.png;*.bmp;*.gif;*.webp;*.jfif"), ("All Files", "*.*")];
                if let Some(p) = appkit::open_file(self.hwnd, &f) {
                    set_wallpaper(&p);
                    self.walls = art::wallpapers();
                    self.build();
                }
            }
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
                    std::thread::spawn(move || set_brightness(t));
                }
            }
            id if id >= S_ROW => {
                self.held = t;
                if done {
                    if let Some(Item::Slide(.., f)) = self.items.get((id - S_ROW) as usize).cloned() {
                        f(self.hwnd, t);
                        self.build();
                    }
                }
            }
            _ => {}
        }
    }

    /// Height of a row inside a group; None for items outside groups
    fn row_h(&self, i: usize) -> Option<f32> {
        Some(match self.items.get(i)? {
            Item::Info(..) => 38.0,
            Item::Toggle(_, d, _) | Item::Link(_, d, ..) => if d.is_empty() { 40.0 } else { 52.0 },
            Item::Sub(_, d, _) | Item::Flip(_, d, ..) | Item::Choose(_, d, ..) | Item::Do(_, d, ..) => if d.is_empty() { 40.0 } else { 52.0 },
            Item::Slide(..) => 44.0,
            Item::Font(_) => 58.0,
            Item::Seg(..) => 46.0,
            Item::Pick(_, _, sub, ..) => if sub.is_empty() { 42.0 } else { 52.0 },
            Item::App(_) => 48.0,
            _ => return None,
        })
    }

    fn art_h(&self, a: &Art, w: f32) -> f32 {
        match a {
            Art::Pc => 200.0,
            Art::Numbers => 112.0,
            Art::Tools => 96.0,
            Art::Volume => 92.0,
            Art::Monitor => 158.0,
            Art::Battery => 158.0,
            Art::Dials => 90.0,
            Art::Drive(.., false) => 84.0,
            Art::Drive(.., true) => {
                let n = data(|d| d.kinds.len()) + 1;
                let per = if w > 560.0 { 4 } else { 3 };
                84.0 + n.div_ceil(per) as f32 * 38.0
            }
            Art::Route => 140.0,
            Art::Speed => 132.0,
            Art::Modes => (((w - 28.0) / 2.0).min(270.0) * 0.6) + 48.0,
            Art::Accents => 50.0,
            Art::Walls => self.walls.len().div_ceil(4) as f32 * ((w - 36.0) / 4.0 * 0.62 + 12.0) + 8.0,
            Art::Largest => 142.0,
            Art::Portrait => 212.0,
            Art::Clock => 196.0,
            Art::Shields => 112.0,
        }
    }

    fn draw_art(&mut self, s: &mut Surface, r: usize, a: &Art, x: f32, y: f32, w: f32) {
        let id = H_ROW + r as u32;
        let base = H_OPT + r as u32 * 10;
        let hid = |k: &Kit, o: usize| k.fade(base + o as u32);
        match a {
            Art::Pc => {
                let (name, ver) = win_version();
                let host = std::env::var("COMPUTERNAME").unwrap_or_default();
                art::pc(s, x, y, w, &host, &format!("{name}, {}", ver.split("  ").next().unwrap_or("")), &self.specs);
            }
            Art::Numbers => {
                let gb = |b: u64| format!("{:.1}", b as f64 / 1024f64.powi(3));
                let cpu = self.live.cpu.last().copied().unwrap_or(0.0);
                let (used, all) = self.live.mem;
                let sys = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
                let (total, free) = drives().into_iter().find(|d| d.0.starts_with(&sys)).map(|d| (d.2, d.3)).unwrap_or((1, 0));
                let list = [
                    ("Processor", format!("{:.0}%", cpu * 100.0), "in use".to_string(), cpu, ui::BLUE),
                    ("Memory", gb(used), format!("of {} GB", gb(all)), used as f32 / all.max(1) as f32, art::PURPLE),
                    ("Storage", ui::bytes(free), "free".to_string(), 1.0 - free as f32 / total.max(1) as f32, if free * 10 < total { ui::RED } else { ui::ORANGE }),
                ];
                art::numbers(s, x, y + 4.0, w, &list, &self.live.cpu);
            }
            Art::Tools => {
                let cw = w / TOOLS.len() as f32;
                for (o, (k, _)) in TOOLS.iter().enumerate() {
                    let cx = x + cw * o as f32;
                    let f = hid(&self.kit, o);
                    if f > 0.0 {
                        s.rrect(cx + 2.0, y - 2.0, cw - 4.0, 88.0, 12.0, alpha(FG, 0.07 * f));
                    }
                    icons::draw(s, *k, cx + (cw - 50.0) / 2.0, y + 5.0, 50.0);
                    s.text(k.name(), cx + 2.0, y + 60.0, cw - 4.0, 20.0, 12.0, 400, FG, Align::C);
                    self.kit.hits.add(base + o as u32, cx, y - 2.0, cw, 88.0);
                }
            }
            Art::Volume => {
                let mute = toggle_state(T_MUTE);
                let f = hid(&self.kit, 0);
                s.circle(x + 26.0, y + 38.0, 26.0, if mute { alpha(ui::RED, 0.2 + 0.1 * f) } else { alpha(FG, 0.08 + 0.05 * f) });
                let v = self.volume;
                let g = if mute { '\u{E74F}' } else if v < 0.01 { '\u{E992}' } else if v < 0.34 { '\u{E993}' } else if v < 0.67 { '\u{E994}' } else { '\u{E995}' };
                s.glyph(g, x, y + 12.0, 52.0, 52.0, 21.0, if mute { ui::RED } else { FG });
                self.kit.hits.add(base, x, y + 12.0, 52.0, 52.0);
                let (sx, sw) = (x + 76.0, w - 76.0 - 92.0);
                art::volume(s, sx, y + 6.0, sw, v, self.live.level, mute, self.kit.fade(id));
                s.text(&if mute { "Muted".to_string() } else { format!("{:.0}%", v * 100.0) }, x + w - 88.0, y + 16.0, 88.0, 44.0, if mute { 20.0 } else { 30.0 }, 600, FG, Align::R);
                self.sliders.push((r, sx, sw, S_VOLUME));
                self.kit.hits.add(id, sx - 6.0, y, sw + 12.0, 72.0);
            }
            Art::Monitor => {
                art::monitor(s, x + 4.0, y + 4.0, 196.0, self.bright.unwrap_or(1.0));
                let tx = x + 232.0;
                let tw = x + w - tx;
                let (mw, mh, hz) = art::screen_mode();
                s.text(&format!("{mw} \u{00D7} {mh}"), tx, y + 8.0, tw, 30.0, 21.0, 600, FG, Align::L);
                s.text(&format!("{hz} Hz, scaled to {:.0}%", appkit::k() * 100.0), tx, y + 38.0, tw, 20.0, 12.5, 400, DIM, Align::L);
                match self.bright {
                    Some(b) => {
                        s.text("Brightness", tx, y + 76.0, tw, 20.0, T_BODY, 500, FG, Align::L);
                        s.text(&format!("{:.0}%", b * 100.0), tx, y + 76.0, tw, 20.0, T_BODY, 400, DIM, Align::R);
                        s.glyph('\u{E706}', tx - 3.0, y + 100.0, 22.0, 24.0, 13.0, DIM);
                        appkit::slider(s, tx + 28.0, y + 100.0, tw - 28.0, b, self.kit.fade(id) > 0.5 || self.drag == Some(S_BRIGHT));
                        self.sliders.push((r, tx + 28.0, tw - 28.0, S_BRIGHT));
                        self.kit.hits.add(id, tx + 16.0, y + 96.0, tw - 8.0, 32.0);
                    }
                    None => {
                        s.text_block("Brightness can be changed only on built-in screens.", tx, y + 78.0, tw, 12.5, 400, DIM, true);
                    }
                }
            }
            Art::Battery => art::battery(s, x, y, w, crate::sys::battery()),
            Art::Dials => {
                let cw = (w - 24.0) / 3.0;
                let list = [("Efficiency", "Saves battery", 0.16, ui::GREEN), ("Balanced", "For most work", 0.5, ui::BLUE), ("Performance", "Fast and warmer", 0.86, ui::ORANGE)];
                for (o, (n, d, t, c)) in list.into_iter().enumerate() {
                    let cx = x + (cw + 12.0) * o as f32;
                    art::dial(s, cx, y, cw, 78.0, n, d, t, c, self.power_mode == o, hid(&self.kit, o));
                    self.kit.hits.add(base + o as u32, cx, y, cw, 78.0);
                }
            }
            Art::Drive(_, label, total, free, win) => {
                let f = self.kit.fade(id);
                if *win {
                    let (k, c) = data(|d| (d.kinds.clone(), d.counting));
                    art::drive(s, x, y, w, label, *total, *free, Some((&k, c)), f);
                } else {
                    art::drive(s, x, y, w, label, *total, *free, None, f);
                }
                self.kit.hits.add(id, x, y, w, 60.0);
            }
            Art::Route => {
                let net = data(|d| d.wifi.as_ref().and_then(|w| w.list.iter().find(|n| n.connected).cloned()));
                let host = std::env::var("COMPUTERNAME").unwrap_or_default();
                let online = crate::sys::online();
                let via = net.as_ref().map(|n| n.name.clone()).unwrap_or(if online { "Network".into() } else { "No network".into() });
                art::route(s, x, y + 4.0, w, &host, &via, net.map(|n| n.signal), online);
            }
            Art::Speed => art::speed(s, x + 4.0, y, w - 8.0, &self.live.down, &self.live.up),
            Art::Modes => {
                let pw = ((w - 28.0) / 2.0).min(270.0);
                let dark = dark_apps();
                for (o, n) in ["Light", "Dark"].iter().enumerate() {
                    let cx = x + 4.0 + (pw + 20.0) * o as f32;
                    art::mode(s, cx, y + 6.0, pw, pw * 0.6, n, o == 1, dark == (o == 1), hid(&self.kit, o));
                    self.kit.hits.add(base + o as u32, cx, y + 6.0, pw, pw * 0.6 + 30.0);
                }
            }
            Art::Accents => {
                let cur = cfg::hex("accent");
                for (o, c) in ACCENTS.iter().enumerate() {
                    let cx = x + 20.0 + o as f32 * 42.0;
                    let on = cur == *c;
                    s.raw = true;
                    s.circle(cx, y + 18.0, 13.0 + 1.5 * hid(&self.kit, o), rgb(*c));
                    if on {
                        s.rrect_line(cx - 17.5, y + 0.5, 35.0, 35.0, 17.5, rgb(*c), 2.5);
                    }
                    s.raw = false;
                    self.kit.hits.add(base + o as u32, cx - 20.0, y, 40.0, 38.0);
                }
            }
            Art::Walls => {
                let pw = (w - 36.0) / 4.0;
                let ph = pw * 0.62;
                let cur = crate::desktop::picture().to_lowercase();
                for (o, p) in self.walls.clone().iter().enumerate() {
                    let (cx, cy) = (x + (o % 4) as f32 * (pw + 12.0), y + 3.0 + (o / 4) as f32 * (ph + 12.0));
                    let f = hid(&self.kit, o);
                    if !art::photo(s, p, cx, cy, pw, ph, 9.0) {
                        s.rrect(cx, cy, pw, ph, 9.0, alpha(FG, 0.07));
                    }
                    if p.to_lowercase() == cur {
                        s.rrect_line(cx - 2.5, cy - 2.5, pw + 5.0, ph + 5.0, 11.5, ACCENT, 3.0);
                    } else if f > 0.0 {
                        s.rrect_line(cx - 2.0, cy - 2.0, pw + 4.0, ph + 4.0, 11.0, alpha(FG, 0.3 * f), 2.0);
                    }
                    self.kit.hits.add(base + o as u32, cx, cy, pw, ph);
                }
            }
            Art::Largest => {
                let mut big: Vec<(String, u64)> = self.apps.iter().filter(|a| a.size > 0).map(|a| (a.name.clone(), a.size)).collect();
                let all = big.iter().map(|b| b.1).sum();
                big.sort_by_key(|b| std::cmp::Reverse(b.1));
                big.truncate(if w > 600.0 { 5 } else { 4 });
                art::largest(s, x, y, w, self.apps.len(), &big, all);
            }
            Art::Portrait => {
                let user = std::env::var("USERNAME").unwrap_or_default();
                art::wallpaper(s, x, y, w, 128.0, 14.0);
                s.circle(x + 78.0, y + 126.0, 53.0, BG);
                art::portrait(s, &user, x + 30.0, y + 78.0, 96.0);
                s.text(&user, x + 146.0, y + 136.0, w - 150.0, 34.0, 25.0, 700, FG, Align::L);
                s.text(&format!("Signed in on {}", std::env::var("COMPUTERNAME").unwrap_or_default()), x + 146.0, y + 168.0, w - 150.0, 20.0, 13.0, 400, DIM, Align::L);
            }
            Art::Clock => {
                use windows::Win32::System::Time::*;
                let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
                let mut tz = DYNAMIC_TIME_ZONE_INFORMATION::default();
                let dst = unsafe { GetDynamicTimeZoneInformation(&mut tz) } == 2;
                let bias = -(tz.Bias + if dst { tz.DaylightBias } else { tz.StandardBias });
                crate::clock::face(s, x + 86.0, y + 88.0, 80.0, t.wHour as f32 % 12.0, t.wMinute as f32 + t.wSecond as f32 / 60.0, Some(t.wSecond as f32), !cfg::light() || (6..18).contains(&t.wHour));
                let tx = x + 204.0;
                let tw = x + w - tx;
                s.text(&crate::clock::hm(t.wHour as u32, t.wMinute as u32), tx, y + 24.0, tw, 64.0, 52.0, 600, FG, Align::L);
                const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
                const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
                s.text(&format!("{}, {} {} {}", DAYS[t.wDayOfWeek as usize % 7], t.wDay, MONTHS[(t.wMonth as usize).clamp(1, 12) - 1], t.wYear), tx + 2.0, y + 90.0, tw, 24.0, 16.0, 500, FG, Align::L);
                let zone = String::from_utf16_lossy(&tz.TimeZoneKeyName[..tz.TimeZoneKeyName.iter().position(|c| *c == 0).unwrap_or(0)]);
                let sign = if bias < 0 { '\u{2212}' } else { '+' };
                let (bh, bm) = (bias.abs() / 60, bias.abs() % 60);
                let utc = if bm == 0 { format!("UTC{sign}{bh}") } else { format!("UTC{sign}{bh}:{bm:02}") };
                s.text(&format!("{zone}, {utc}"), tx + 2.0, y + 115.0, tw, 20.0, 13.0, 400, DIM, Align::L);
            }
            Art::Shields => {
                let safe = data(|d| d.safe.clone());
                art::shields(s, x + 4.0, y + 2.0, w - 8.0, safe.as_ref().map(|s| s.0), art::firewall(), safe.as_ref().map(|s| s.1.as_str()));
            }
        }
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
            let on = self.page == 7 || self.page >= more::SUB && more::about(self.page).1 == 7;
            if on {
                s.rrect(10.0, y, SIDE_W - 20.0, 50.0, 9.0, ACCENT);
            } else {
                ui::hover_row(s, 10.0, y, SIDE_W - 20.0, 50.0, self.kit.fade(id));
            }
            let ink = if on { gfx::on_accent() } else { FG };
            let user = std::env::var("USERNAME").unwrap_or_default();
            art::portrait(s, &user, 17.0, y + 7.0, 36.0);
            s.text(&user, 62.0, y + 7.0, SIDE_W - 78.0, 20.0, T_BODY, 600, ink, Align::L);
            s.text("Windows Account", 62.0, y + 25.0, SIDE_W - 78.0, 16.0, 11.0, 400, if on { ink } else { DIM }, Align::L);
            self.kit.hits.add(id, 10.0, y, SIDE_W - 20.0, 50.0);
            y += 62.0;
        }
        let nav: Vec<(usize, &str, char, u32)> = self
            .found()
            .into_iter()
            .map(|i| if i >= more::SUB { (i, more::PAGES[i - more::SUB].name, PAGES[more::PAGES[i - more::SUB].parent].1, PAGES[more::PAGES[i - more::SUB].parent].2) } else { (i, PAGES[i].0, PAGES[i].1, PAGES[i].2) })
            .collect();
        if nav.is_empty() {
            s.text("No results", 10.0, y + 10.0, SIDE_W - 20.0, 24.0, T_BODY, 400, DIM, Align::C);
        }
        let sel = if self.page >= more::SUB && self.find.text.trim().is_empty() { more::about(self.page).1 } else { self.page };
        self.kit.nav(s, &nav, &[4, 6, 8], sel, y, h, H_NAV, true);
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
                Item::Art(a) => {
                    let ah = self.art_h(&a, cw);
                    if y < h && y + ah > top {
                        self.draw_art(s, r, &a, x0, y, cw);
                    }
                    y += ah;
                }
                Item::Hero(g, t, d, c) => {
                    ui::card(s, x0, y, cw, 84.0);
                    s.circle(x0 + 46.0, y + 42.0, 26.0, alpha(c, 0.18));
                    s.glyph(g, x0 + 20.0, y + 16.0, 52.0, 52.0, 26.0, c);
                    if d.is_empty() {
                        s.text(&t, x0 + 88.0, y, cw - 104.0, 84.0, 18.0, 600, FG, Align::L);
                    } else {
                        s.text(&t, x0 + 88.0, y + 17.0, cw - 104.0, 27.0, 18.0, 600, FG, Align::L);
                        s.text(&d, x0 + 88.0, y + 45.0, cw - 104.0, 20.0, T_BODY, 400, DIM, Align::L);
                    }
                    y += 84.0 + 10.0;
                }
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
                    appkit::switch(s, &format!("sys{tid}"), tr - 40.0, y + rh / 2.0 - 12.0, toggle_state(tid), true);
                    self.kit.hits.add(id, x0, y, cw, rh);
                }
                Item::Seg(t, opts, sel) => {
                    s.text(&t, tx, y, 160.0, rh, T_BODY, 400, FG, Align::L);
                    let sw = (opts.len() as f32 * 96.0).min(cw - 160.0);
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
                Item::Sub(t, d, _) => {
                    ui::hover_row(s, x0, y, cw, rh, f);
                    two(s, &t, &d, cw - 60.0);
                    s.glyph('\u{E76C}', tr - 18.0, y, 18.0, rh, 10.0, DIM);
                    self.kit.hits.add(id, x0, y, cw, rh);
                }
                Item::Flip(t, d, on, _) => {
                    two(s, &t, &d, cw - 90.0);
                    appkit::switch(s, &format!("sub{}|{t}", self.page), tr - 40.0, y + rh / 2.0 - 12.0, on, true);
                    self.kit.hits.add(id, x0, y, cw, rh);
                }
                Item::Choose(t, d, list, at, _) => {
                    ui::hover_row(s, x0, y, cw, rh, f);
                    two(s, &t, &d, cw * 0.62);
                    let now = at.and_then(|i| list.get(i)).map(|s| s.as_str()).unwrap_or("Choose");
                    s.text(now, x0 + cw * 0.5, y, cw * 0.5 - 38.0, rh, T_BODY, 400, DIM, Align::R);
                    s.glyph('\u{E70D}', tr - 16.0, y, 16.0, rh, 9.0, DIM);
                    self.kit.hits.add(id, x0, y, cw, rh);
                }
                Item::Slide(t, v, say, _) => {
                    let v = if self.drag == Some(S_ROW + r as u32) { self.held } else { v }.clamp(0.0, 1.0);
                    s.text(&t, tx, y, cw * 0.36, rh, T_BODY, 400, FG, Align::L);
                    s.text(&say(v), tr - 100.0, y, 100.0, rh, T_BODY, 400, DIM, Align::R);
                    let (sx, sw) = (x0 + cw * 0.4, cw * 0.6 - 126.0);
                    appkit::slider(s, sx, y + rh / 2.0 - 12.0, sw, v, f > 0.5 || self.drag == Some(S_ROW + r as u32));
                    self.sliders.push((r, sx, sw, S_ROW + r as u32));
                    self.kit.hits.add(id, sx - 10.0, y, sw + 20.0, rh);
                }
                Item::Do(t, d, b, _) => {
                    let bw = s.measure(b, 13.0, 500) + 28.0;
                    two(s, &t, &d, cw - bw - 44.0);
                    appkit::button(s, tr - bw, y + rh / 2.0 - 13.0, bw, 26.0, b, f > 0.5, false, true);
                    self.kit.hits.add(id, tr - bw, y + rh / 2.0 - 13.0, bw, 26.0);
                }
                Item::Font(n) => {
                    s.text(&n, tx, y + 7.0, cw - 28.0, 16.0, 11.5, 400, DIM, Align::L);
                    s.text_in(&n, "The quick brown fox jumps over the lazy dog", tx, y + 24.0, cw - 28.0, 28.0, 18.0, FG);
                }
                Item::Pick(g, name, sub, on, p) => {
                    let live = !matches!(p, Pick::Nothing);
                    if live {
                        ui::hover_row(s, x0, y, cw, rh, f);
                        self.kit.hits.add(id, x0, y, cw, rh);
                    }
                    s.glyph(g, tx - 2.0, y, 28.0, rh, 17.0, if on { ACCENT } else if live { FG } else { DIM });
                    let lx = tx + 38.0;
                    if sub.is_empty() {
                        s.text(&name, lx, y, cw - 110.0, rh, T_BODY, 400, FG, Align::L);
                    } else {
                        s.text(&name, lx, y + 8.0, cw - 110.0, 19.0, T_BODY, if on { 600 } else { 400 }, FG, Align::L);
                        s.text(&sub, lx, y + 27.0, cw - 110.0, 17.0, 11.5, 400, DIM, Align::L);
                    }
                    if on {
                        s.glyph('\u{E73E}', tr - 22.0, y, 22.0, rh, 13.0, ACCENT);
                    } else if matches!(&p, Pick::Net(n) if n.secure) {
                        s.glyph('\u{E72E}', tr - 22.0, y, 22.0, rh, 12.0, DIM);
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
        let (title, search) = if self.page >= more::SUB {
            let (t, _, s) = more::about(self.page);
            (t, s)
        } else {
            (PAGES[self.page].0.to_string(), self.page == 6)
        };
        s.text(&title, bx + 84.0, 0.0, w - bx - 100.0, top, 15.5, 700, FG, Align::L);
        if search {
            let sw = 220.0f32.min((w - SIDE_W) * 0.4);
            self.search.draw(s, w - 14.0 - sw, 12.0, sw, 28.0, if self.page == 6 { "Search apps" } else { "Search" }, self.kit.fade(H_SEARCH));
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
                        if let Some(sid) = self.sliders.iter().find(|x| x.0 == (id - H_ROW) as usize).map(|x| x.3) {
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
                    Some(id) if (H_NAV..H_NAV + PAGES.len() as u32).contains(&id) || (H_NAV + more::SUB as u32..H_ROW).contains(&id) => self.go((id - H_NAV) as usize),
                    Some(id) if id >= H_OPT => {
                        self.option(((id - H_OPT) / 10) as usize, ((id - H_OPT) % 10) as usize);
                    }
                    Some(id) if id >= H_ROW => {
                        let r = (id - H_ROW) as usize;
                        match self.items.get(r).cloned() {
                            Some(Item::Toggle(_, _, t)) => {
                                self.switch(t);
                            }
                            Some(Item::Link(_, _, a, _, target)) => self.act(a, &target),
                            Some(Item::Pick(.., p)) => self.pick(p),
                            Some(Item::Sub(.., p)) => self.go(p),
                            Some(Item::Flip(_, _, on, f)) => {
                                f(hwnd, if on { 0.0 } else { 1.0 });
                                self.build();
                            }
                            Some(Item::Do(.., f)) => {
                                f(hwnd, 0.0);
                                self.build();
                            }
                            Some(Item::Choose(_, _, list, at, f)) => {
                                use crate::menu::Entry;
                                let names: Vec<String> = list.iter().enumerate().map(|(i, n)| if Some(i) == at { format!("\u{2713} {n}") } else { n.clone() }).collect();
                                let e: Vec<Entry> = names.iter().enumerate().map(|(i, n)| Entry::Item(i + 1, n)).collect();
                                let mut p = POINT::default();
                                unsafe {
                                    let _ = GetCursorPos(&mut p);
                                }
                                let n = crate::menu::show(&e, p.x, p.y, false);
                                if n > 0 && Some(n - 1) != at {
                                    f(hwnd, (n - 1) as f32);
                                    self.build();
                                }
                            }
                            Some(Item::Art(Art::Drive(root, ..))) => ctx::open_args("rusted:files", &root),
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
                if unsafe { IsIconic(hwnd).as_bool() } {
                    return Some(LRESULT(0));
                }
                self.beat = self.beat.wrapping_add(1);
                match self.page {
                    0 => self.live.load(),
                    1 if self.drag.is_none() => {
                        self.volume = crate::sys::volume().map(|v| v.0).unwrap_or(self.volume);
                        // devices that were plugged in or removed
                        if self.beat % 3 == 0 {
                            self.build();
                        }
                    }
                    2 | 8 => {}
                    4 => self.live.network(),
                    _ => return Some(LRESULT(0)),
                }
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_TIMER if wp.0 == 4 => {
                let now = self.sound.as_ref().and_then(|m| unsafe { m.GetPeakValue().ok() }).unwrap_or(0.0);
                // up at once, down slowly
                let next = now.max(self.live.level * 0.82);
                let next = if next < 0.004 { 0.0 } else { next };
                if (next - self.live.level).abs() > 0.002 && !unsafe { IsIconic(hwnd).as_bool() } {
                    self.live.level = next;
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
            art::WM_DATA => {
                self.build();
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_KEYDOWN => {
                use windows::Win32::UI::Input::KeyboardAndMouse::*;
                let vk = VIRTUAL_KEY(wp.0 as u16);
                if !self.search.focused && !self.find.focused {
                    if self.page >= more::SUB {
                        if matches!(vk, VK_UP | VK_DOWN) {
                            self.kit.scroll_to = (self.kit.scroll_to + if vk == VK_DOWN { 60.0 } else { -60.0 }).clamp(0.0, (self.kit.content_h - self.kit.view_h).max(0.0));
                        } else if vk == VK_ESCAPE {
                            self.step(false);
                        }
                    } else if vk == VK_DOWN && self.page + 1 < PAGES.len() {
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
    if let Some(p) = a.strip_prefix("ms-settings:").and_then(more::page_for) {
        return p;
    }
    if let Some(p) = more::PAGES.iter().position(|p| p.name.eq_ignore_ascii_case(&a)) {
        return more::SUB + p;
    }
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

/// A Windows tool that is a page of System Settings but has its own icon and window
pub fn tool(kind: Kind, page: usize) {
    open(kind, page);
}

pub fn main(arg: Option<String>) {
    open(Kind::System, arg.as_deref().map(page_for).unwrap_or(0));
}

fn open(kind: Kind, page: usize) {
    appkit::run(Spec { kind, title: kind.name().into(), w: 1080.0, h: 760.0, min: (780.0, 500.0), resizable: true }, |hwnd| {
        let mut sys = System {
            hwnd,
            kit: Kit::default(),
            page,
            items: Vec::new(),
            apps: Vec::new(),
            apps_loaded: false,
            search: Input::default(),
            find: Input::default(),
            // the way back from a detailed page leads to its main page
            trail: if page >= more::SUB { vec![more::about(page).1, page] } else { vec![page] },
            at: (page >= more::SUB) as usize,
            sliders: Vec::new(),
            drag: None,
            held: 0.0,
            volume: 0.0,
            bright: None,
            power_mode: 1,
            live: art::Live::default(),
            sound: None,
            walls: Vec::new(),
            by_size: false,
            specs: Vec::new(),
            beat: 0,
        };
        sys.refresh_page();
        sys.kit.new_page();
        unsafe {
            SetTimer(Some(hwnd), 3, 1000, None);
        }
        Box::new(sys)
    });
}
