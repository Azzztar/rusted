//! The detailed pages of System Settings that used to open Windows Settings: display, Bluetooth, sleep,
//! battery, VPN, proxy, default apps, language, permissions and more. A page is only a list of rows;
//! what a row does is a closure, so everything about one page stays together.
use crate::appkit;
use crate::cfg;
use crate::ctx;
use crate::guard;
use crate::reg::{self, Root};
use crate::services::elevated_for;
use crate::sysart::{tell, work};
use crate::system::{Item, Pick};
use crate::tools;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use windows::core::{GUID, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Gets the window and the new value: 1/0 for a switch, the place in the list for a choice
pub type Act = Rc<dyn Fn(HWND, f32)>;

/// Pages below the ten main ones start here
pub const SUB: usize = 100;

pub struct Page {
    pub name: &'static str,
    /// main page it belongs to
    pub parent: usize,
    pub words: &'static str,
    /// beginnings of ms-settings: names that lead here
    keys: &'static [&'static str],
    /// long lists get a search field
    pub search: bool,
    rows: fn(HWND, &str) -> Vec<Item>,
    load: Option<fn()>,
}

const fn page(name: &'static str, parent: usize, words: &'static str, keys: &'static [&'static str], search: bool, rows: fn(HWND, &str) -> Vec<Item>, load: Option<fn()>) -> Page {
    Page { name, parent, words, keys, search, rows, load }
}

pub const NOTIFY: usize = SUB;
pub const RENAME: usize = SUB + 1;
pub const DISPLAY: usize = SUB + 2;
pub const BLUETOOTH: usize = SUB + 3;
pub const SOUND: usize = SUB + 4;
pub const PRINTERS: usize = SUB + 5;
pub const MOUSE: usize = SUB + 6;
pub const SLEEP: usize = SUB + 7;
pub const BATTERY: usize = SUB + 8;
pub const SENSE: usize = SUB + 9;
pub const ADAPTERS: usize = SUB + 10;
pub const VPN: usize = SUB + 11;
pub const PROXY: usize = SUB + 12;
pub const LOCK: usize = SUB + 13;
pub const FONTS: usize = SUB + 14;
pub const DEFAULTS: usize = SUB + 15;
pub const USERS: usize = SUB + 16;
pub const SIGNIN: usize = SUB + 17;
pub const CLOCK: usize = SUB + 18;
pub const ZONE: usize = SUB + 19;
pub const LANGUAGE: usize = SUB + 20;
pub const FORMAT: usize = SUB + 21;
pub const COUNTRY: usize = SUB + 22;
pub const ADDLANG: usize = SUB + 23;
pub const TYPING: usize = SUB + 24;
pub const UPDATES: usize = SUB + 25;
pub const HISTORY: usize = SUB + 26;
pub const PERMS: usize = SUB + 27;
pub const ACCESS: usize = SUB + 28;
pub const SECURITY: usize = SUB + 29;
pub const THREATS: usize = SUB + 30;
pub const FIREWALL: usize = SUB + 31;
pub const INFO: usize = SUB + 32;
pub const ENV: usize = SUB + 33;
pub const PATHS: usize = SUB + 34;
pub const TASKS: usize = SUB + 35;
pub const RECOVERY: usize = SUB + 36;
/// one page for each kind of permission
pub const CAP: usize = SUB + 37;

pub const PAGES: &[Page] = &[
    page("App Notifications", 0, "banners alerts", &["notifications"], true, notifications, Some(load_apps)),
    page("PC Name", 0, "rename device computer", &["about"], false, rename, None),
    page("Display Options", 1, "resolution refresh rate scale orientation projector second screen night light", &["display", "nightlight", "screenrotation"], false, display, None),
    page("Bluetooth Devices", 1, "pair headphones mouse keyboard", &["bluetooth", "connecteddevices", "devices"], false, bluetooth, Some(load_bluetooth)),
    page("Sound Input", 1, "microphone recording", &["sound"], false, sound, None),
    page("Printers", 1, "print scanner", &["printers"], false, printers, Some(load_printers)),
    page("Mouse", 1, "pointer speed wheel scroll button double click", &["mousetouchpad", "mouse"], false, mouse, None),
    page("Sleep and Buttons", 2, "screen turn off sleep lid power button plan energy saver", &["powersleep", "power", "batterysaver-settings"], false, sleep, None),
    page("Battery Health", 2, "capacity usage energy", &["batterysaver", "battery"], false, battery, Some(load_battery)),
    page("Storage Sense", 3, "clean temporary files recycle bin automatically", &["storagesense", "storagepolicies"], false, sense, None),
    page("Network Adapters", 4, "ethernet mac address ip", &["network-ethernet", "network-status", "network-advanced"], false, adapters, Some(load_adapters)),
    page("VPN", 4, "virtual private network", &["network-vpn"], false, vpn, Some(load_vpn)),
    page("Proxy", 4, "server script", &["network-proxy"], false, proxy, None),
    page("Lock Screen", 5, "picture", &["lockscreen"], false, lock, None),
    page("Fonts", 5, "typeface install", &["fonts"], true, fonts, Some(load_fonts)),
    page("Default Apps", 6, "browser pdf mail open with", &["defaultapps"], false, defaults, None),
    page("Users", 7, "family accounts administrator", &["otherusers", "family"], false, users, Some(load_users)),
    page("Sign-in", 7, "password pin lock wake", &["signinoptions"], false, signin, None),
    page("Date and Time", 8, "clock sync format", &["dateandtime"], false, clock, None),
    page("Time Zone", 8, "utc", &[], true, zone, None),
    page("Language and Region", 8, "display language keyboard layout format", &["regionlanguage", "regionformatting"], false, language, Some(load_languages)),
    page("Region Format", 8, "dates numbers", &[], true, format_, Some(load_formats)),
    page("Country or Region", 8, "location", &[], true, country, Some(load_countries)),
    page("Add a Language", 8, "keyboard", &[], true, add_language, Some(load_formats)),
    page("Typing", 8, "keyboard repeat cursor blink autocorrect spelling", &["typing", "keyboard"], false, typing, None),
    page("Available Updates", 9, "windows update check", &["windowsupdate-action", "windowsupdate-options", "windowsupdate"], false, guard::updates, Some(guard::load_updates)),
    page("Update History", 9, "installed updates", &["windowsupdate-history"], false, history, Some(load_history)),
    page("App Permissions", 9, "privacy camera microphone location contacts", &["privacy"], false, permissions, None),
    page("Accessibility", 5, "narrator magnifier sticky keys contrast", &["easeofaccess"], false, access, None),
    page("Windows Security", 9, "virus antivirus defender scan malware firewall protection", &["windowsdefender"], false, guard::security, Some(guard::load_security)),
    page("Threat History", 9, "virus quarantine", &[], false, guard::threats, Some(guard::load_threats)),
    page("Firewall Apps", 9, "allow app connection network", &[], true, guard::firewall, None),
    page("System Information", 0, "hardware memory processor bios graphics specs", &[], false, tools::info_page, Some(tools::load_info)),
    page("Environment Variables", 0, "path java home", &[], true, tools::env_page, None),
    page("Folders in Path", 0, "environment variable", &[], false, tools::paths_page, None),
    page("Scheduled Tasks", 0, "task scheduler automatic", &[], true, tools::tasks_page, Some(tools::load_tasks)),
    page("Startup and Recovery", 9, "system configuration safe mode restore point uefi bios advanced boot msconfig", &["recovery"], false, tools::recovery_page, None),
];

/// Title, main page and whether there is a search field
pub fn about(p: usize) -> (String, usize, bool) {
    if p >= CAP {
        let c = CAPS[(p - CAP).min(CAPS.len() - 1)];
        return (c.1.into(), 9, false);
    }
    let x = &PAGES[p - SUB];
    (x.name.into(), x.parent, x.search)
}

pub fn rows(p: usize, h: HWND, q: &str) -> Vec<Item> {
    if p >= CAP {
        return capability(p - CAP);
    }
    (PAGES[p - SUB].rows)(h, &q.to_lowercase())
}

/// Read what a page needs. Runs on a worker thread.
pub fn load(p: usize, h: HWND) {
    let f = if p >= CAP { Some(load_apps as fn()) } else { PAGES[p - SUB].load };
    if let Some(f) = f {
        work(h, f);
    }
}

/// Page for the part after "ms-settings:"
pub fn page_for(a: &str) -> Option<usize> {
    if let Some(i) = CAPS.iter().position(|c| !c.3.is_empty() && a.starts_with(c.3)) {
        return Some(CAP + i);
    }
    // the longest beginning wins: "network-vpn" before "network"
    let mut best: Option<(usize, usize)> = None;
    for (i, p) in PAGES.iter().enumerate() {
        for k in p.keys.iter().filter(|k| a.starts_with(**k)) {
            if best.map(|b| k.len() > b.1).unwrap_or(true) {
                best = Some((SUB + i, k.len()));
            }
        }
    }
    best.map(|b| b.0)
}

// ---------- rows ----------

pub fn head(s: &str) -> Item {
    Item::Head(s.into())
}
pub fn note(s: &str) -> Item {
    Item::Note(s.into())
}
pub fn info(a: &str, b: impl Into<String>) -> Item {
    Item::Info(a.into(), b.into())
}
pub fn sub(t: &str, d: &str, p: usize) -> Item {
    Item::Sub(t.into(), d.into(), p)
}
pub fn flip(t: &str, d: &str, on: bool, f: impl Fn(HWND, bool) + 'static) -> Item {
    Item::Flip(t.into(), d.into(), on, Rc::new(move |h, v| f(h, v > 0.5)))
}
pub fn choose(t: &str, d: &str, list: Vec<String>, at: Option<usize>, f: impl Fn(HWND, usize) + 'static) -> Item {
    Item::Choose(t.into(), d.into(), list, at, Rc::new(move |h, v| f(h, v as usize)))
}
fn slide(t: &str, v: f32, say: impl Fn(f32) -> String + 'static, f: impl Fn(HWND, f32) + 'static) -> Item {
    Item::Slide(t.into(), v, Rc::new(say), Rc::new(f))
}
pub fn button(t: &str, d: &str, b: &'static str, f: impl Fn(HWND) + 'static) -> Item {
    Item::Do(t.into(), d.into(), b, Rc::new(move |h, _| f(h)))
}
pub fn choice(g: char, name: &str, sub: &str, on: bool, f: impl Fn(HWND) + 'static) -> Item {
    Item::Pick(g, name.into(), sub.into(), on, Pick::Run(Rc::new(move |h, _| f(h))))
}
pub fn still(g: char, name: &str, sub: &str) -> Item {
    Item::Pick(g, name.into(), sub.into(), false, Pick::Nothing)
}
fn strings(l: &[&str]) -> Vec<String> {
    l.iter().map(|s| s.to_string()).collect()
}

// ---------- slow answers ----------

pub type Table = Vec<Vec<String>>;
static STORE: Mutex<Option<HashMap<&'static str, Table>>> = Mutex::new(None);

pub fn put(k: &'static str, v: Table) {
    STORE.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(k, v);
}
pub fn got(k: &'static str) -> Option<Table> {
    STORE.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|m| m.get(k).cloned())
}
pub fn drop_(k: &'static str) {
    if let Some(m) = STORE.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        m.remove(k);
    }
}
/// One line of text kept for a page, such as an error
pub fn word(k: &'static str) -> String {
    got(k).and_then(|t| t.first().and_then(|r| r.first().cloned())).unwrap_or_default()
}
pub fn say(k: &'static str, s: &str) {
    put(k, vec![vec![s.to_string()]]);
}

/// PowerShell with values handed over as variables, never as part of the command. Returns output and errors.
pub fn shell(cmd: &str, vars: &[(&str, &str)]) -> (String, String) {
    use std::os::windows::process::CommandExt;
    let all = format!("[Console]::OutputEncoding=[Text.Encoding]::UTF8; $ProgressPreference='SilentlyContinue'; {cmd}");
    let mut c = std::process::Command::new("powershell.exe");
    c.args(["-NoProfile", "-NonInteractive", "-Command", &all]).creation_flags(0x08000000);
    for (k, v) in vars {
        c.env(k, v);
    }
    match c.output() {
        Ok(o) => (String::from_utf8_lossy(&o.stdout).trim().to_string(), String::from_utf8_lossy(&o.stderr).trim().to_string()),
        Err(e) => (String::new(), e.to_string()),
    }
}

/// Lines of tab separated values
pub fn table(cmd: &str) -> Table {
    shell(cmd, &[]).0.lines().filter(|l| !l.trim().is_empty()).map(|l| l.split('\t').map(|c| c.trim().to_string()).collect()).collect()
}

pub fn cell(r: &[String], i: usize) -> &str {
    r.get(i).map(|s| s.as_str()).unwrap_or("")
}

/// A value inside single quotes for PowerShell, which also accepts curly ones as quotes
pub fn quoted(s: &str) -> String {
    let mut o = String::from("'");
    for c in s.chars().filter(|c| !c.is_control()) {
        if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}') {
            o.push(c);
        }
        o.push(c);
    }
    o.push('\'');
    o
}

fn base64(b: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut o = String::new();
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            o.push(if i <= c.len() { A[(n >> (18 - i * 6)) as usize & 63] as char } else { '=' });
        }
    }
    o
}

/// Arguments for a hidden PowerShell that runs the command
pub fn encoded(cmd: &str) -> String {
    let wide: Vec<u8> = cmd.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    format!("-NoProfile -NonInteractive -WindowStyle Hidden -EncodedCommand {}", base64(&wide))
}

/// Run a command as administrator; Windows asks the user first
pub fn admin(cmd: &str) -> Result<(), &'static str> {
    match elevated_for("powershell.exe", &encoded(&format!("$ErrorActionPreference='Stop'; try {{ {cmd}; exit 0 }} catch {{ exit 1 }}")), 600_000) {
        Some(0) => Ok(()),
        Some(_) => Err("Windows did not accept this change."),
        None => Err("Administrator rights are needed for this change."),
    }
}

/// Run something slow and show what went wrong; `again` refreshes the page
pub fn later(h: HWND, f: impl FnOnce() -> Result<(), String> + Send + 'static, again: Option<fn()>) {
    let to = h.0 as isize;
    work(h, move || {
        let r = f();
        if let Some(a) = again {
            a();
        }
        tell(to);
        if let Err(e) = r {
            appkit::warn(HWND(to as _), &e);
        }
    });
}

pub fn changed(what: PCWSTR) {
    unsafe {
        let mut r = 0usize;
        let _ = SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(what.as_ptr() as isize), SMTO_ABORTIFHUNG, 300, Some(&mut r));
    }
}

// ---------- apps by id ----------

fn load_apps() {
    if got("apps").is_none() {
        put("apps", crate::apps::list().into_iter().map(|a| vec![a.name, a.id]).collect());
    }
}

/// Name of an app from its id or the family name of its package
fn app_called(id: &str) -> Option<String> {
    let l = id.to_lowercase();
    got("apps")?.into_iter().find(|a| {
        let x = a[1].to_lowercase();
        x == l || x.strip_prefix(&l).map(|r| r.starts_with('!')).unwrap_or(false)
    }).map(|a| a[0].clone())
}

// ---------- system ----------

const TOASTS: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Notifications\\Settings";

fn notifications(_: HWND, q: &str) -> Vec<Item> {
    let mut v = Vec::new();
    if got("apps").is_none() {
        return vec![note("Looking for apps\u{2026}")];
    }
    let mut list: Vec<(String, String)> = reg::subkeys(Root::Cu, TOASTS).into_iter().filter_map(|id| Some((app_called(&id)?, id))).filter(|a| a.0.to_lowercase().contains(q)).collect();
    list.sort_by_key(|a| a.0.to_lowercase());
    list.dedup_by(|a, b| a.0 == b.0);
    if list.is_empty() {
        v.push(note(if q.is_empty() { "No app has sent a notification yet." } else { "No app has that name." }));
        return v;
    }
    v.push(head("Apps that may send notifications"));
    for (name, id) in list {
        let p = format!("{TOASTS}\\{id}");
        let on = reg::dword(Root::Cu, &p, "Enabled") != Some(0);
        v.push(flip(&name, "", on, move |_, on| {
            reg::set_dword(Root::Cu, &p, "Enabled", on as u32);
        }));
    }
    v
}

fn good_name(n: &str) -> bool {
    (1..=15).contains(&n.len()) && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') && !n.starts_with('-') && !n.ends_with('-') && !n.chars().all(|c| c.is_ascii_digit())
}

fn rename(_: HWND, _: &str) -> Vec<Item> {
    let now = std::env::var("COMPUTERNAME").unwrap_or_default();
    let next = reg::sz(Root::Lm, "SYSTEM\\CurrentControlSet\\Control\\ComputerName\\ComputerName", "ComputerName").unwrap_or_default();
    let mut v = vec![head("Name"), info("This PC", now.clone())];
    let waiting = word("renamed");
    if !waiting.is_empty() && next.eq_ignore_ascii_case(&waiting) {
        v.push(info("After the next restart", waiting));
    }
    v.push(button("Change the name", "Other devices in your network see it. Needs administrator rights and a restart.", "Rename\u{2026}", move |h| {
        let Some(n) = crate::popup::prompt(Some(h), "New name for this PC", &now, "Rename").map(|n| n.trim().to_string()) else { return };
        if n == now {
            return;
        }
        if !good_name(&n) {
            appkit::warn(h, "Use 1 to 15 letters, digits and hyphens. The name cannot be only digits.");
            return;
        }
        later(h, move || {
            admin(&format!("Rename-Computer -NewName {} -Force", quoted(&n)))?;
            say("renamed", &n);
            Ok(())
        }, None);
    }));
    v
}

// ---------- display ----------

use windows::Win32::Graphics::Gdi::{ChangeDisplaySettingsExW, EnumDisplayDevicesW, EnumDisplaySettingsW, CDS_TYPE, CDS_UPDATEREGISTRY, DEVMODEW, DEVMODE_DISPLAY_ORIENTATION, DISPLAY_DEVICEW, DISPLAY_DEVICE_ACTIVE, DISP_CHANGE_SUCCESSFUL, DM_DISPLAYFREQUENCY, DM_DISPLAYORIENTATION, DM_PELSHEIGHT, DM_PELSWIDTH, ENUM_CURRENT_SETTINGS, ENUM_DISPLAY_SETTINGS_MODE};

fn utf16(b: &[u16]) -> String {
    String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(b.len())])
}

fn mode(dev: &str, n: ENUM_DISPLAY_SETTINGS_MODE) -> Option<DEVMODEW> {
    let mut m = DEVMODEW { dmSize: std::mem::size_of::<DEVMODEW>() as u16, ..Default::default() };
    unsafe { EnumDisplaySettingsW(&HSTRING::from(dev), n, &mut m) }.as_bool().then_some(m)
}

fn turned(m: &DEVMODEW) -> u32 {
    unsafe { m.Anonymous1.Anonymous2.dmDisplayOrientation.0 }
}

/// Screens in use: device and name
fn screens() -> Vec<(String, String)> {
    let mut out = Vec::new();
    for i in 0..16 {
        let mut d = DISPLAY_DEVICEW { cb: std::mem::size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
        if !unsafe { EnumDisplayDevicesW(PCWSTR::null(), i, &mut d, 0) }.as_bool() {
            break;
        }
        if !d.StateFlags.contains(DISPLAY_DEVICE_ACTIVE) {
            continue;
        }
        let dev = utf16(&d.DeviceName);
        let mut m = DISPLAY_DEVICEW { cb: d.cb, ..Default::default() };
        let _ = unsafe { EnumDisplayDevicesW(&HSTRING::from(dev.as_str()), 0, &mut m, 0) };
        let name = utf16(&m.DeviceString);
        out.push((dev, if name.is_empty() || name.contains("PnP") { format!("Screen {}", out.len() + 1) } else { name }));
    }
    out
}

static TRIAL: AtomicU32 = AtomicU32::new(0);

/// Try a mode; without an answer the old one returns after 15 seconds
fn try_mode(h: HWND, dev: &str, m: DEVMODEW) {
    let d = HSTRING::from(dev);
    if unsafe { ChangeDisplaySettingsExW(&d, Some(&m), None, CDS_TYPE(0), None) } != DISP_CHANGE_SUCCESSFUL {
        appkit::warn(h, "This screen does not support that mode.");
        return;
    }
    let me = TRIAL.fetch_add(1, Ordering::SeqCst) + 1;
    let (to, back) = (h.0 as isize, dev.to_string());
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(15));
        // whoever changes the number first decides
        if TRIAL.compare_exchange(me, me + 1, Ordering::SeqCst, Ordering::SeqCst).is_ok() {
            unsafe {
                let _ = ChangeDisplaySettingsExW(&HSTRING::from(back.as_str()), None, None, CDS_TYPE(0), None);
            }
            tell(to);
        }
    });
    let keep = crate::popup::dialog(Some(h), "Keep this display setting?\nThe earlier one returns in 15 seconds.", &["Keep", "Go Back"], 1) == 0;
    if TRIAL.compare_exchange(me, me + 1, Ordering::SeqCst, Ordering::SeqCst).is_err() {
        return;
    }
    unsafe {
        let _ = if keep { ChangeDisplaySettingsExW(&d, Some(&m), None, CDS_UPDATEREGISTRY, None) } else { ChangeDisplaySettingsExW(&d, None, None, CDS_TYPE(0), None) };
    }
}

const SCALES: [u32; 12] = [100, 125, 150, 175, 200, 225, 250, 300, 350, 400, 450, 500];

#[repr(C)]
struct ScaleGet {
    head: windows::Win32::Devices::Display::DISPLAYCONFIG_DEVICE_INFO_HEADER,
    min: i32,
    cur: i32,
    max: i32,
}
#[repr(C)]
struct ScaleSet {
    head: windows::Win32::Devices::Display::DISPLAYCONFIG_DEVICE_INFO_HEADER,
    to: i32,
}

/// Adapter and source behind a device name such as \\.\DISPLAY1
fn source(dev: &str) -> Option<(LUID, u32)> {
    use windows::Win32::Devices::Display::*;
    unsafe {
        let (mut np, mut nm) = (0, 0);
        GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm).ok().ok()?;
        let mut p = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
        let mut m = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
        QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut np, p.as_mut_ptr(), &mut nm, m.as_mut_ptr(), None).ok().ok()?;
        for x in &p[..np as usize] {
            let mut n = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
            n.header = DISPLAYCONFIG_DEVICE_INFO_HEADER { r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, size: std::mem::size_of_val(&n) as u32, adapterId: x.sourceInfo.adapterId, id: x.sourceInfo.id };
            if DisplayConfigGetDeviceInfo(&mut n.header) == 0 && utf16(&n.viewGdiDeviceName) == dev {
                return Some((x.sourceInfo.adapterId, x.sourceInfo.id));
            }
        }
    }
    None
}

/// Possible scales, the one in use and how far the first is from the recommended one. Windows has no
/// public call for this; its own Settings use the numbers -3 (read) and -4 (write).
fn scales(dev: &str) -> Option<(Vec<u32>, usize, i32)> {
    use windows::Win32::Devices::Display::*;
    let (a, id) = source(dev)?;
    let mut g = ScaleGet { head: DISPLAYCONFIG_DEVICE_INFO_HEADER { r#type: DISPLAYCONFIG_DEVICE_INFO_TYPE(-3), size: std::mem::size_of::<ScaleGet>() as u32, adapterId: a, id }, min: 0, cur: 0, max: 0 };
    if unsafe { DisplayConfigGetDeviceInfo(&mut g.head) } != 0 || g.min > 0 || g.max < 0 {
        return None;
    }
    let n = (g.max - g.min + 1) as usize;
    let list = SCALES.get(..n)?.to_vec();
    let cur = (g.cur - g.min).clamp(0, n as i32 - 1) as usize;
    Some((list, cur, g.min))
}

fn set_scale(dev: &str, rel: i32) -> bool {
    use windows::Win32::Devices::Display::*;
    let Some((a, id)) = source(dev) else { return false };
    let s = ScaleSet { head: DISPLAYCONFIG_DEVICE_INFO_HEADER { r#type: DISPLAYCONFIG_DEVICE_INFO_TYPE(-4), size: std::mem::size_of::<ScaleSet>() as u32, adapterId: a, id }, to: rel };
    unsafe { DisplayConfigSetDeviceInfo(&s.head) == 0 }
}

const NIGHT: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\CloudStore\\Store\\DefaultAccount\\Current\\default$windows.data.bluelightreduction.bluelightreductionstate\\windows.data.bluelightreduction.bluelightreductionstate";

/// The stored state of night light and the same record switched. None when Windows keeps it in an unknown form.
fn night(b: &[u8]) -> Option<(bool, Vec<u8>)> {
    let on = match (b.get(18)?, b.len()) {
        (0x15, 41..=45) if b[23..25] == [0x10, 0x00] => true,
        (0x13, 39..=43) => false,
        _ => return None,
    };
    let mut n = b.to_vec();
    if on {
        n.drain(23..25);
        n[18] = 0x13;
    } else {
        n.splice(23..23, [0x10, 0x00]);
        n[18] = 0x15;
    }
    // the time stamp has to be newer
    for x in &mut n[10..15] {
        if *x != 0xff {
            *x += 1;
            break;
        }
    }
    Some((on, n))
}

fn display(_: HWND, _: &str) -> Vec<Item> {
    let mut v = Vec::new();
    let all = screens();
    for (dev, name) in &all {
        let Some(cur) = mode(dev, ENUM_CURRENT_SETTINGS) else { continue };
        v.push(head(name));
        let mut modes: Vec<DEVMODEW> = (0..).map_while(|n| mode(dev, ENUM_DISPLAY_SETTINGS_MODE(n))).filter(|m| m.dmBitsPerPel == cur.dmBitsPerPel).collect();
        let mut sizes: Vec<(u32, u32)> = modes.iter().map(|m| (m.dmPelsWidth, m.dmPelsHeight)).filter(|s| s.0.max(s.1) >= 800).collect();
        let now = (cur.dmPelsWidth, cur.dmPelsHeight);
        sizes.push(now);
        sizes.sort_by_key(|s| std::cmp::Reverse((s.0 * s.1, s.0)));
        sizes.dedup();
        let (d, list) = (dev.clone(), sizes.clone());
        let best = |m: &DEVMODEW| (m.dmDisplayFrequency == cur.dmDisplayFrequency, m.dmDisplayFrequency);
        modes.sort_by_key(|m| std::cmp::Reverse(best(m)));
        let rates_from = modes.clone();
        v.push(choose("Resolution", "", sizes.iter().map(|s| format!("{} \u{00D7} {}", s.0, s.1)).collect(), sizes.iter().position(|s| *s == now), move |h, i| {
            if let Some(m) = modes.iter().find(|m| (m.dmPelsWidth, m.dmPelsHeight) == list[i]) {
                let m = DEVMODEW { dmFields: DM_PELSWIDTH | DM_PELSHEIGHT | DM_DISPLAYFREQUENCY, ..*m };
                try_mode(h, &d, m);
            }
        }));
        let mut rates: Vec<u32> = rates_from.iter().filter(|m| (m.dmPelsWidth, m.dmPelsHeight) == now).map(|m| m.dmDisplayFrequency).filter(|r| *r > 1).collect();
        rates.push(cur.dmDisplayFrequency);
        rates.sort_by_key(|r| std::cmp::Reverse(*r));
        rates.dedup();
        let (d, list) = (dev.clone(), rates.clone());
        v.push(choose("Refresh rate", "", rates.iter().map(|r| format!("{r} Hz")).collect(), rates.iter().position(|r| *r == cur.dmDisplayFrequency), move |h, i| {
            try_mode(h, &d, DEVMODEW { dmDisplayFrequency: list[i], dmFields: DM_PELSWIDTH | DM_PELSHEIGHT | DM_DISPLAYFREQUENCY, ..cur });
        }));
        if let Some((list, at, min)) = scales(dev) {
            let d = dev.clone();
            let rec = (-min) as usize;
            let names = list.iter().enumerate().map(|(i, s)| if i == rec { format!("{s}% (recommended)") } else { format!("{s}%") }).collect();
            v.push(choose("Scale", "Size of text, apps and other items.", names, Some(at), move |h, i| {
                if !set_scale(&d, i as i32 + min) {
                    appkit::warn(h, "Windows did not accept this scale.");
                }
            }));
        }
        let d = dev.clone();
        v.push(choose("Orientation", "", strings(&["Landscape", "Portrait", "Landscape (flipped)", "Portrait (flipped)"]), Some(turned(&cur) as usize), move |h, i| {
            let mut m = DEVMODEW { dmFields: DM_PELSWIDTH | DM_PELSHEIGHT | DM_DISPLAYORIENTATION, ..cur };
            if (turned(&cur) as usize + i) % 2 == 1 {
                std::mem::swap(&mut m.dmPelsWidth, &mut m.dmPelsHeight);
            }
            m.Anonymous1.Anonymous2.dmDisplayOrientation = DEVMODE_DISPLAY_ORIENTATION(i as u32);
            try_mode(h, &d, m);
        }));
    }
    v.push(head("Second screen"));
    v.push(choose("Show on", "Used when another screen or projector is connected.", strings(&["This screen only", "Both, the same picture", "Both, more space", "Second screen only"]), None, |_, i| {
        let _ = std::process::Command::new("DisplaySwitch.exe").arg(["/internal", "/clone", "/extend", "/external"][i]).spawn();
    }));
    if let Some((on, _)) = reg::raw(Root::Cu, NIGHT, "Data").and_then(|r| night(&r.1)) {
        v.push(head("Night light"));
        v.push(flip("Night light", "Warmer colors that are easier on the eyes in the evening.", on, |_, _| {
            if let Some((_, n)) = reg::raw(Root::Cu, NIGHT, "Data").and_then(|r| night(&r.1)) {
                reg::set_binary(Root::Cu, NIGHT, "Data", &n);
            }
        }));
    }
    v
}

// ---------- bluetooth ----------

fn bt_list(paired: bool) -> windows::core::Result<Table> {
    use windows::Devices::Bluetooth::*;
    use windows::Devices::Enumeration::DeviceInformation;
    let mut out: Table = Vec::new();
    let mut add = |sel: HSTRING, le: bool| -> windows::core::Result<()> {
        for d in DeviceInformation::FindAllAsyncAqsFilter(&sel)?.join()? {
            let (id, name) = (d.Id()?, d.Name()?.to_string());
            if name.trim().is_empty() || out.iter().any(|r| r[0] == name) {
                continue;
            }
            let on = if !paired {
                false
            } else if le {
                BluetoothLEDevice::FromIdAsync(&id).and_then(|a| a.join()).and_then(|d| d.ConnectionStatus()).map(|s| s == BluetoothConnectionStatus::Connected).unwrap_or(false)
            } else {
                BluetoothDevice::FromIdAsync(&id).and_then(|a| a.join()).and_then(|d| d.ConnectionStatus()).map(|s| s == BluetoothConnectionStatus::Connected).unwrap_or(false)
            };
            out.push(vec![name, id.to_string(), (on as u8).to_string()]);
        }
        Ok(())
    };
    add(BluetoothDevice::GetDeviceSelectorFromPairingState(paired)?, false)?;
    let _ = add(BluetoothLEDevice::GetDeviceSelectorFromPairingState(paired)?, true);
    out.sort_by_key(|r| (r[2] == "0", r[0].to_lowercase()));
    Ok(out)
}

fn load_bluetooth() {
    let b = crate::sys::bluetooth();
    crate::sysart::data(|d| d.bluetooth = Some(b));
    put("bt", bt_list(true).unwrap_or_default());
}

/// Pair with a device. Codes are always shown to the user before they are accepted.
fn pair(h: isize, id: &str) -> Result<(), String> {
    use windows::Devices::Enumeration::*;
    use windows::Foundation::TypedEventHandler;
    let go = || -> windows::core::Result<DevicePairingResultStatus> {
        let d = DeviceInformation::CreateFromIdAsync(&HSTRING::from(id))?.join()?;
        let name = d.Name()?.to_string();
        let c = d.Pairing()?.Custom()?;
        let t = c.PairingRequested(&TypedEventHandler::<DeviceInformationCustomPairing, DevicePairingRequestedEventArgs>::new(move |_, a| {
            let Some(a) = a.as_ref() else { return Ok(()) };
            let own = Some(HWND(h as _));
            let kind = a.PairingKind()?;
            if kind == DevicePairingKinds::ConfirmOnly {
                a.Accept()?;
            } else if kind == DevicePairingKinds::ConfirmPinMatch {
                if crate::popup::dialog(own, &format!("Does {name} show this code?\n{}", a.Pin()?), &["Yes, Pair", "Cancel"], 1) == 0 {
                    a.Accept()?;
                }
            } else if kind == DevicePairingKinds::DisplayPin {
                say("bt_note", &format!("Type {} on {name}, then press Enter there.", a.Pin()?));
                tell(h);
                a.Accept()?;
            } else if kind == DevicePairingKinds::ProvidePin {
                if let Some(p) = crate::popup::prompt(own, &format!("Code of {name}"), "", "Pair") {
                    a.AcceptWithPin(&HSTRING::from(p.trim()))?;
                }
            }
            Ok(())
        }))?;
        let r = c.PairAsync(DevicePairingKinds::ConfirmOnly | DevicePairingKinds::ConfirmPinMatch | DevicePairingKinds::DisplayPin | DevicePairingKinds::ProvidePin)?.join()?.Status();
        let _ = c.RemovePairingRequested(t);
        r
    };
    match go() {
        Ok(s) if s == DevicePairingResultStatus::Paired || s == DevicePairingResultStatus::AlreadyPaired => Ok(()),
        _ => Err("The device could not be paired. Check that it is on, close by and ready to pair.".into()),
    }
}

fn bluetooth(_: HWND, _: &str) -> Vec<Item> {
    let radio = crate::sysart::data(|d| d.bluetooth);
    if radio == Some(None) {
        return vec![info("Bluetooth", "Not available on this PC")];
    }
    let on = radio == Some(Some(true));
    let mut v = vec![flip("Bluetooth", "", on, |h, on| {
        crate::sysart::data(|d| d.bluetooth = Some(Some(on)));
        work(h, move || {
            crate::sys::set_bluetooth(on);
            load_bluetooth();
        });
    })];
    if radio == Some(Some(false)) {
        return v;
    }
    v.push(head("My devices"));
    match got("bt") {
        None => v.push(note("Looking for devices\u{2026}")),
        Some(l) if l.is_empty() => v.push(still('\u{E702}', "No paired devices", "")),
        Some(l) => {
            for r in l {
                let (name, id, c) = (r[0].clone(), r[1].clone(), r[2] == "1");
                v.push(choice('\u{E702}', &name.clone(), if c { "Connected" } else { "Paired, not connected. Turn the device on to connect it." }, c, move |h| {
                    if !appkit::ask(h, &format!("Remove {name}? You have to pair it again to use it.")) {
                        return;
                    }
                    let id = id.clone();
                    later(h, move || {
                        use windows::Devices::Enumeration::*;
                        let r = DeviceInformation::CreateFromIdAsync(&HSTRING::from(id.as_str())).and_then(|a| a.join()).and_then(|d| d.Pairing()).and_then(|p| p.UnpairAsync()).and_then(|a| a.join()).and_then(|r| r.Status());
                        if r == Ok(DeviceUnpairingResultStatus::Unpaired) { Ok(()) } else { Err("The device could not be removed.".into()) }
                    }, Some(load_bluetooth));
                }));
            }
        }
    }
    v.push(head("Nearby devices"));
    let busy = word("bt_busy");
    v.push(button("Find new devices", "Put the device in pairing mode first.", if busy == "find" { "Searching\u{2026}" } else { "Search" }, |h| {
        if !word("bt_busy").is_empty() {
            return;
        }
        say("bt_busy", "find");
        work(h, || {
            put("bt_new", bt_list(false).unwrap_or_default());
            drop_("bt_busy");
        });
    }));
    for r in got("bt_new").unwrap_or_default() {
        let (name, id) = (r[0].clone(), r[1].clone());
        v.push(choice('\u{E710}', &name, if busy == id { "Pairing\u{2026}" } else { "Ready to pair" }, false, move |h| {
            if !word("bt_busy").is_empty() {
                return;
            }
            say("bt_busy", &id);
            let (id, to) = (id.clone(), h.0 as isize);
            later(h, move || {
                let r = pair(to, &id);
                drop_("bt_busy");
                drop_("bt_note");
                if r.is_ok() {
                    drop_("bt_new");
                }
                r
            }, Some(load_bluetooth));
        }));
    }
    if got("bt_new").is_some_and(|l| l.is_empty()) && busy.is_empty() {
        v.push(still('\u{E711}', "Nothing found", ""));
    }
    let n = word("bt_note");
    if !n.is_empty() {
        v.push(note(&n));
    }
    v
}

// ---------- sound, printers, mouse ----------

fn sound(_: HWND, _: &str) -> Vec<Item> {
    let mut v = vec![head("Record sound with")];
    let list = crate::sys::inputs();
    if list.is_empty() {
        v.push(still('\u{E720}', "No microphone", ""));
    }
    for (id, name, on) in list {
        v.push(choice('\u{E720}', &name, "", on, move |_| {
            crate::sys::set_output(&id);
        }));
    }
    if let Some((vol, mute)) = crate::sys::mic() {
        v.push(head("Microphone"));
        v.push(slide("Input volume", vol, |t| format!("{:.0}%", t * 100.0), |_, t| crate::sys::set_mic(Some(t), None)));
        v.push(flip("Mute", "", mute, |_, on| crate::sys::set_mic(None, Some(on))));
    }
    v.push(sub("Apps that may use the microphone", "", CAP + 1));
    v
}

fn load_printers() {
    put("print", table("Get-CimInstance Win32_Printer | ForEach-Object { \"$($_.Name)`t$($_.Default)`t$($_.DriverName)`t$($_.WorkOffline)\" }"));
}

fn printui(args: &str, name: &str) {
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("rundll32.exe").raw_arg(format!("printui.dll,PrintUIEntry {args}{}", if name.is_empty() { String::new() } else { format!(" /n \"{}\"", name.replace('"', "")) })).spawn();
}

fn printers(_: HWND, _: &str) -> Vec<Item> {
    let mut v = vec![head("Printers")];
    match got("print") {
        None => v.push(note("Looking for printers\u{2026}")),
        Some(l) if l.is_empty() => v.push(still('\u{E749}', "No printers", "")),
        Some(l) => {
            for r in l {
                let (name, def) = (r[0].clone(), cell(&r, 1) == "True");
                let about = [if def { "Default" } else { "" }, if cell(&r, 3) == "True" { "Offline" } else { "" }, cell(&r, 2)].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("  \u{00B7}  ");
                v.push(choice('\u{E749}', &name.clone(), &about, def, move |h| {
                    let mut p = POINT::default();
                    unsafe {
                        let _ = GetCursorPos(&mut p);
                    }
                    use crate::menu::Entry::*;
                    match crate::menu::show(&[Item(1, "Use as Default"), Item(2, "Show Print Queue"), Item(3, "Print a Test Page"), Sep, Item(4, "Remove\u{2026}")], p.x, p.y, false) {
                        1 => {
                            let n = name.clone();
                            later(h, move || {
                                // otherwise Windows picks the last used one
                                reg::set_dword(Root::Cu, "Software\\Microsoft\\Windows NT\\CurrentVersion\\Windows", "LegacyDefaultPrinterMode", 1);
                                let e = shell("Get-CimInstance Win32_Printer | Where-Object Name -eq $env:RP | Invoke-CimMethod -MethodName SetDefaultPrinter | Out-Null", &[("RP", &n)]).1;
                                if e.is_empty() { Ok(()) } else { Err("The default printer could not be changed.".into()) }
                            }, Some(load_printers));
                        }
                        2 => printui("/o", &name),
                        3 => printui("/k", &name),
                        4 if appkit::ask(h, &format!("Remove the printer {name}?")) => {
                            let n = name.clone();
                            later(h, move || {
                                let e = shell("Remove-Printer -Name $env:RP", &[("RP", &n)]).1;
                                if e.is_empty() { Ok(()) } else { Err("The printer could not be removed.".into()) }
                            }, Some(load_printers));
                        }
                        _ => {}
                    }
                }));
            }
        }
    }
    v.push(head("Add"));
    v.push(button("Add a printer", "Find a printer in your network or on this PC.", "Add\u{2026}", |_| printui("/il", "")));
    v
}

fn spi(what: SYSTEM_PARAMETERS_INFO_ACTION, n: u32, p: *mut core::ffi::c_void, save: bool) -> bool {
    let f = if save { SPIF_UPDATEINIFILE | SPIF_SENDCHANGE } else { SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0) };
    unsafe { SystemParametersInfoW(what, n, Some(p), f) }.is_ok()
}

fn spi_get(what: SYSTEM_PARAMETERS_INFO_ACTION) -> u32 {
    let mut v = 0u32;
    spi(what, 0, &mut v as *mut _ as _, false);
    v
}

fn mouse(_: HWND, _: &str) -> Vec<Item> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetDoubleClickTime, SwapMouseButton};
    let mut acc = [0i32; 3];
    spi(SPI_GETMOUSE, 0, acc.as_mut_ptr() as _, false);
    let left = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } == 0;
    let at = |t: f32| 1 + (t * 19.0).round() as u32;
    let dbl = |t: f32| 900 - (t * 700.0).round() as u32;
    vec![
        head("Pointer"),
        slide("Speed", (spi_get(SPI_GETMOUSESPEED).clamp(1, 20) - 1) as f32 / 19.0, move |t| at(t).to_string(), move |_, t| {
            spi(SPI_SETMOUSESPEED, 0, at(t) as usize as _, true);
        }),
        flip("Enhance precision", "The pointer moves farther when the mouse moves fast.", acc[2] != 0, |_, on| {
            let mut a = if on { [6i32, 10, 1] } else { [0, 0, 0] };
            spi(SPI_SETMOUSE, 0, a.as_mut_ptr() as _, true);
        }),
        Item::Link("Pointer style and size".into(), "macOS, Neon, Gold and more.".into(), crate::system::A_RUSTED, "Open", "pointer".into()),
        head("Buttons and wheel"),
        choose("Main button", "", strings(&["Left", "Right"]), Some(!left as usize), |_, i| {
            unsafe {
                let _ = SwapMouseButton(i == 1);
            }
            reg::set_sz(Root::Cu, "Control Panel\\Mouse", "SwapMouseButtons", if i == 1 { "1" } else { "0" });
        }),
        slide("Double-click speed", (900.0 - unsafe { GetDoubleClickTime() } as f32) / 700.0, move |t| format!("{} ms", dbl(t)), move |_, t| {
            spi(SPI_SETDOUBLECLICKTIME, dbl(t), std::ptr::null_mut(), true);
        }),
        slide("Lines per wheel step", (spi_get(SPI_GETWHEELSCROLLLINES).clamp(1, 15) - 1) as f32 / 14.0, |t| format!("{}", 1 + (t * 14.0).round() as u32), |_, t| {
            spi(SPI_SETWHEELSCROLLLINES, 1 + (t * 14.0).round() as u32, std::ptr::null_mut(), true);
        }),
        Item::Link("Touchpad gestures".into(), "Windows offers these only in its own window.".into(), crate::system::A_NATIVE, "Windows Settings", "ms-settings:devices-touchpad".into()),
    ]
}

// ---------- power ----------

const G_VIDEO: (u128, u128) = (0x7516b95f_f776_4464_8c53_06167f40cc99, 0x3c0bc021_c8a8_4e07_a973_6b14cbcb2b7e);
const G_SLEEP: (u128, u128) = (0x238c9fa8_0aad_41ed_83f4_97be242c8f20, 0x29f6c1db_86da_48c5_9fdb_f2b67b1f44da);
const G_LID: (u128, u128) = (0x4f971e89_eebd_4455_a8de_9e59040e7347, 0x5ca83367_6e45_459f_a27b_476b1d01c936);
const G_POWER: (u128, u128) = (0x4f971e89_eebd_4455_a8de_9e59040e7347, 0x7648efa3_dd9c_4e3e_b566_50f929386280);
const G_SAVER: (u128, u128) = (0xde830923_a562_41af_a086_e3a2c6bad2da, 0xe69653ca_cf7f_4f05_aa73_cb833fa90ad4);
const G_WAKE: (u128, u128) = (0xfea3413e_7e05_4911_9a71_700331f1c294, 0x0e796bdb_100d_47d6_a2d5_f7d2daa51f51);

fn plan() -> Option<GUID> {
    use windows::Win32::System::Power::PowerGetActiveScheme;
    let mut p: *mut GUID = std::ptr::null_mut();
    unsafe {
        PowerGetActiveScheme(None, &mut p).ok().ok()?;
        let g = *p;
        let _ = LocalFree(Some(HLOCAL(p as _)));
        Some(g)
    }
}

fn power_get(s: (u128, u128), plugged: bool) -> Option<u32> {
    use windows::Win32::System::Power::*;
    let g = plan()?;
    let (a, b) = (GUID::from_u128(s.0), GUID::from_u128(s.1));
    let mut v = 0;
    let r = unsafe { if plugged { PowerReadACValueIndex(None, Some(&g), Some(&a), Some(&b), &mut v).0 } else { PowerReadDCValueIndex(None, Some(&g), Some(&a), Some(&b), &mut v) } };
    (r == 0).then_some(v)
}

fn power_set(s: (u128, u128), plugged: bool, v: u32) -> bool {
    use windows::Win32::System::Power::*;
    let Some(g) = plan() else { return false };
    let (a, b) = (GUID::from_u128(s.0), GUID::from_u128(s.1));
    unsafe {
        let r = if plugged { PowerWriteACValueIndex(None, &g, Some(&a), Some(&b), v).0 } else { PowerWriteDCValueIndex(None, &g, Some(&a), Some(&b), v) };
        // values count only after the plan is chosen again
        r == 0 && PowerSetActiveScheme(None, Some(&g)).is_ok()
    }
}

fn plans() -> Vec<(GUID, String)> {
    use windows::Win32::System::Power::*;
    let mut out = Vec::new();
    for i in 0..32 {
        let mut g = GUID::zeroed();
        let mut n = 16;
        unsafe {
            if PowerEnumerate(None, None, None, ACCESS_SCHEME, i, Some(&mut g as *mut _ as _), &mut n).is_err() {
                break;
            }
            let mut b = [0u16; 128];
            let mut n = 256;
            let _ = PowerReadFriendlyName(None, Some(&g), None, None, Some(b.as_mut_ptr() as _), &mut n);
            out.push((g, utf16(&b)));
        }
    }
    out
}

const TIMES: [u32; 11] = [60, 120, 180, 300, 600, 900, 1200, 1800, 3600, 7200, 0];

fn span(s: u32) -> String {
    match s {
        0 => "Never".into(),
        60 => "1 minute".into(),
        3600 => "1 hour".into(),
        s if s % 3600 == 0 => format!("{} hours", s / 3600),
        s if s < 60 => format!("{s} seconds"),
        s => format!("{} minutes", s / 60),
    }
}

fn when(t: &str, s: (u128, u128), plugged: bool) -> Item {
    let cur = power_get(s, plugged);
    let mut l = TIMES.to_vec();
    if let Some(c) = cur.filter(|c| !l.contains(c)) {
        l.insert(0, c);
    }
    choose(t, "", l.iter().map(|t| span(*t)).collect(), cur.and_then(|c| l.iter().position(|t| *t == c)), move |h, i| {
        if !power_set(s, plugged, l[i]) {
            appkit::warn(h, "Windows did not accept this change.");
        }
    })
}

fn does(t: &str, s: (u128, u128), plugged: bool) -> Item {
    choose(t, "", strings(&["Do nothing", "Sleep", "Hibernate", "Shut down"]), power_get(s, plugged).map(|v| v as usize).filter(|v| *v < 4), move |h, i| {
        if !power_set(s, plugged, i as u32) {
            appkit::warn(h, "Windows did not accept this change.");
        }
    })
}

fn sleep(_: HWND, _: &str) -> Vec<Item> {
    use windows::System::Power::{EnergySaverStatus, PowerManager};
    let bat = crate::sys::battery().is_some();
    let mut v = Vec::new();
    let all = plans();
    let cur = plan();
    if all.len() > 1 {
        v.push(head("Power plan"));
        let ids: Vec<GUID> = all.iter().map(|p| p.0).collect();
        v.push(choose("Plan", "The settings below belong to this plan.", all.iter().map(|p| p.1.clone()).collect(), ids.iter().position(|g| Some(*g) == cur), move |h, i| {
            if unsafe { windows::Win32::System::Power::PowerSetActiveScheme(None, Some(&ids[i])) }.is_err() {
                appkit::warn(h, "Windows did not accept this plan.");
            }
        }));
    }
    if bat {
        v.push(head("Energy saver"));
        let st = PowerManager::EnergySaverStatus().unwrap_or(EnergySaverStatus::Disabled);
        v.push(info("Now", if st == EnergySaverStatus::On { "On" } else if st == EnergySaverStatus::Off { "Off" } else { "Not active" }));
        const AT: [u32; 7] = [0, 10, 20, 30, 40, 50, 100];
        let mut l = AT.to_vec();
        let c = power_get(G_SAVER, false);
        if let Some(c) = c.filter(|c| !l.contains(c)) {
            l.push(c);
            l.sort();
        }
        let names = l.iter().map(|p| match p { 0 => "Never".to_string(), 100 => "Always on battery".into(), p => format!("At {p}%") }).collect();
        v.push(choose("Turn on", "Saves energy by limiting background work and brightness.", names, c.and_then(|c| l.iter().position(|x| *x == c)), move |h, i| {
            if !power_set(G_SAVER, false, l[i]) {
                appkit::warn(h, "Windows did not accept this change.");
            }
        }));
        v.push(head("On battery"));
        v.push(when("Turn off the screen after", G_VIDEO, false));
        v.push(when("Sleep after", G_SLEEP, false));
        v.push(does("Closing the lid", G_LID, false));
        v.push(does("Power button", G_POWER, false));
    }
    v.push(head(if bat { "Plugged in" } else { "Screen and sleep" }));
    v.push(when("Turn off the screen after", G_VIDEO, true));
    v.push(when("Sleep after", G_SLEEP, true));
    if bat {
        v.push(does("Closing the lid", G_LID, true));
    }
    v.push(does("Power button", G_POWER, true));
    v
}

fn tag<'a>(x: &'a str, t: &str) -> Option<&'a str> {
    let a = x.find(&format!("<{t}>"))? + t.len() + 2;
    Some(x[a..].split('<').next()?.trim())
}

fn load_battery() {
    use std::os::windows::process::CommandExt;
    let f = std::env::temp_dir().join(format!("rusted-battery-{}.xml", std::process::id()));
    let _ = std::process::Command::new("powercfg.exe").args(["/batteryreport", "/xml", "/duration", "1", "/output"]).arg(&f).creation_flags(0x08000000).output();
    let x = std::fs::read_to_string(&f).unwrap_or_default();
    let _ = std::fs::remove_file(&f);
    let g = |t: &str| tag(&x, t).unwrap_or("").to_string();
    put("bat", vec![vec![g("DesignCapacity"), g("FullChargeCapacity"), g("CycleCount"), g("Chemistry"), g("Manufacturer")]]);
    // processor time of three seconds, added up by program
    put("hungry", table("$n=[Environment]::ProcessorCount; $a=@{}; Get-Process | ForEach-Object { $a[$_.Id]=$_.TotalProcessorTime.TotalMilliseconds }; Start-Sleep 3; Get-Process | Where-Object { $_.Id -gt 4 -and $a.ContainsKey($_.Id) } | ForEach-Object { [pscustomobject]@{N=$(if ($_.Description) { $_.Description } else { $_.ProcessName }); T=$_.TotalProcessorTime.TotalMilliseconds-$a[$_.Id]} } | Group-Object N | ForEach-Object { [pscustomobject]@{N=$_.Name; T=($_.Group | Measure-Object T -Sum).Sum/30/$n} } | Where-Object T -ge 0.1 | Sort-Object T -Descending | Select-Object -First 8 | ForEach-Object { \"$($_.N)`t$($_.T.ToString('0.0', [cultureinfo]::InvariantCulture))\" }"));
}

fn battery(_: HWND, _: &str) -> Vec<Item> {
    if crate::sys::battery().is_none() {
        return vec![info("Battery", "This PC has no battery")];
    }
    let mut v = vec![head("Health")];
    match got("bat").and_then(|b| b.first().cloned()) {
        None => v.push(note("Reading the battery\u{2026}")),
        Some(b) => {
            let (d, f): (f64, f64) = (cell(&b, 0).parse().unwrap_or(0.0), cell(&b, 1).parse().unwrap_or(0.0));
            if d > 0.0 && f > 0.0 {
                v.push(info("Capacity compared to new", format!("{:.0}%", (f / d * 100.0).min(100.0))));
                v.push(info("Holds now", format!("{:.1} Wh", f / 1000.0)));
                v.push(info("Held when new", format!("{:.1} Wh", d / 1000.0)));
            } else {
                v.push(info("Capacity", "Not reported by this battery"));
            }
            if cell(&b, 2).parse::<u32>().unwrap_or(0) > 0 {
                v.push(info("Charge cycles", cell(&b, 2)));
            }
        }
    }
    v.push(head("Working hardest right now"));
    match got("hungry") {
        None => v.push(note("Measuring for three seconds\u{2026}")),
        Some(l) if l.is_empty() => v.push(still('\u{E73E}', "Nothing stands out", "")),
        Some(l) => v.extend(l.iter().map(|r| info(cell(r, 0), format!("{}% of the processor", cell(r, 1))))),
    }
    v.push(button("Measure again", "", "Measure", |h| {
        drop_("hungry");
        work(h, load_battery);
    }));
    v
}

// ---------- storage ----------

const POLICY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\StorageSense\\Parameters\\StoragePolicy";

fn sense(_: HWND, _: &str) -> Vec<Item> {
    let get = |n: &str| reg::dword(Root::Cu, POLICY, n);
    let set = |n: &'static str, v: u32| {
        reg::set_dword(Root::Cu, POLICY, n, v);
    };
    let days = [0u32, 1, 14, 30, 60];
    let names = |never: &str| -> Vec<String> { days.iter().map(|d| match d { 0 => never.to_string(), 1 => "1 day".into(), d => format!("{d} days") }).collect() };
    // a switch and a number of days belong together
    let after = |sw: &str, n: &str| if get(sw) == Some(1) { days.iter().position(|d| Some(*d) == get(n)) } else { Some(0) };
    let on = get("01") == Some(1);
    let mut v = vec![
        head("Clean up automatically"),
        flip("Storage Sense", "Windows removes files that are no longer needed.", on, move |_, on| set("01", on as u32)),
    ];
    if on {
        let every = [0u32, 1, 7, 30];
        v.push(choose("Run", "", strings(&["When space is low", "Every day", "Every week", "Every month"]), every.iter().position(|d| Some(*d) == get("2048").or(Some(0))), move |_, i| set("2048", every[i])));
        v.push(flip("Delete temporary files", "Files that apps no longer use.", get("04") == Some(1), move |_, on| set("04", on as u32)));
        v.push(choose("Empty the Recycle Bin of files older than", "", names("Never"), after("08", "256"), move |_, i| {
            set("08", (i > 0) as u32);
            set("256", days[i]);
        }));
        v.push(choose("Delete downloads not opened for", "Files in your Downloads folder are deleted for good.", names("Never"), after("32", "512"), move |_, i| {
            set("32", (i > 0) as u32);
            set("512", days[i]);
        }));
    }
    v
}

// ---------- network ----------

fn load_adapters() {
    put("net", table("Get-NetAdapter | Sort-Object Name | ForEach-Object { $i=(Get-NetIPAddress -InterfaceIndex $_.ifIndex -ErrorAction SilentlyContinue | Where-Object { $_.AddressFamily -eq 'IPv4' -and $_.AddressState -eq 'Preferred' } | Select-Object -First 1).IPAddress; \"$($_.Name)`t$($_.InterfaceDescription)`t$($_.Status)`t$($_.LinkSpeed)`t$($_.MacAddress)`t$i\" }"));
}

fn adapters(_: HWND, _: &str) -> Vec<Item> {
    let Some(l) = got("net") else { return vec![note("Looking for adapters\u{2026}")] };
    let mut v = Vec::new();
    for r in l {
        let (name, off) = (r[0].clone(), cell(&r, 2) == "Disabled");
        let up = cell(&r, 2) == "Up";
        v.push(head(&name));
        v.push(info("Hardware", cell(&r, 1)));
        v.push(info("State", if up { format!("Connected, {}", cell(&r, 3)) } else if off { "Turned off".into() } else { "Not connected".into() }));
        if !cell(&r, 5).is_empty() {
            v.push(info("IP address", cell(&r, 5)));
        }
        v.push(info("MAC address", cell(&r, 4).replace('-', ":")));
        v.push(button("Adapter", "Needs administrator rights.", if off { "Turn On" } else { "Turn Off\u{2026}" }, move |h| {
            if !off && !appkit::ask(h, &format!("Turn off {name}? Connections through it end.")) {
                return;
            }
            let n = name.clone();
            later(h, move || {
                admin(&format!("{}-NetAdapter -Name {} -Confirm:$false", if off { "Enable" } else { "Disable" }, quoted(&n)))?;
                std::thread::sleep(std::time::Duration::from_secs(2));
                Ok(())
            }, Some(load_adapters));
        }));
    }
    v
}

fn load_vpn() {
    put("vpn", table("Get-VpnConnection -ErrorAction SilentlyContinue | ForEach-Object { \"$($_.Name)`t$($_.ServerAddress)`t$($_.ConnectionStatus)\" }"));
}

fn vpn(_: HWND, _: &str) -> Vec<Item> {
    let mut v = vec![head("Connections")];
    match got("vpn") {
        None => v.push(note("Looking for connections\u{2026}")),
        Some(l) if l.is_empty() => v.push(still('\u{E705}', "No VPN connections", "VPN apps with their own window are not listed here.")),
        Some(l) => {
            for r in l {
                let (name, on) = (r[0].clone(), cell(&r, 2) == "Connected");
                v.push(choice('\u{E705}', &name.clone(), &format!("{}  \u{00B7}  {}", if on { "Connected" } else { "Not connected" }, cell(&r, 1)), on, move |h| {
                    let mut p = POINT::default();
                    unsafe {
                        let _ = GetCursorPos(&mut p);
                    }
                    use crate::menu::Entry::*;
                    let n = name.clone();
                    match crate::menu::show(&[Item(1, if on { "Disconnect" } else { "Connect" }), Sep, Item(2, "Remove\u{2026}")], p.x, p.y, false) {
                        1 => later(h, move || {
                            use std::os::windows::process::CommandExt;
                            let mut c = std::process::Command::new("rasdial.exe");
                            c.arg(&n).creation_flags(0x08000000);
                            if on {
                                c.arg("/disconnect");
                            }
                            if !c.output().map(|o| o.status.success()).unwrap_or(false) && !on {
                                // no saved password: Windows asks for it
                                let _ = std::process::Command::new("rasphone.exe").args(["-d", &n]).status();
                            }
                            Ok(())
                        }, Some(load_vpn)),
                        2 if appkit::ask(h, &format!("Remove the VPN connection {n}?")) => later(h, move || {
                            let e = shell("Remove-VpnConnection -Name $env:RV -Force", &[("RV", &n)]).1;
                            if e.is_empty() { Ok(()) } else { Err("The connection could not be removed.".into()) }
                        }, Some(load_vpn)),
                        _ => {}
                    }
                }));
            }
        }
    }
    v.push(head("Add"));
    v.push(button("New VPN connection", "You need the server address from your company or provider.", "Add\u{2026}", |h| {
        let ask = |t: &str| crate::popup::prompt(Some(h), t, "", "Next").map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        let Some(name) = ask("Name of the connection") else { return };
        let Some(server) = ask("Server name or address") else { return };
        later(h, move || {
            let e = shell("Add-VpnConnection -Name $env:RV -ServerAddress $env:RS -TunnelType Automatic -RememberCredential", &[("RV", &name), ("RS", &server)]).1;
            if e.is_empty() { Ok(()) } else { Err("Windows did not accept this connection. Check the name and the address.".into()) }
        }, Some(load_vpn));
    }));
    v
}

const INET: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings";

/// Tell running programs about new proxy settings
fn inet_changed() {
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    unsafe {
        let Ok(l) = LoadLibraryW(windows::core::w!("wininet.dll")) else { return };
        let Some(f) = GetProcAddress(l, windows::core::s!("InternetSetOptionW")) else { return };
        let f: unsafe extern "system" fn(*const u8, u32, *const u8, u32) -> i32 = std::mem::transmute(f);
        // settings changed, refresh
        f(std::ptr::null(), 39, std::ptr::null(), 0);
        f(std::ptr::null(), 37, std::ptr::null(), 0);
    }
}

fn proxy(_: HWND, _: &str) -> Vec<Item> {
    let on = reg::dword(Root::Cu, INET, "ProxyEnable") == Some(1);
    let server = reg::sz(Root::Cu, INET, "ProxyServer").unwrap_or_default();
    let script = reg::sz(Root::Cu, INET, "AutoConfigURL").unwrap_or_default();
    let skip = reg::sz(Root::Cu, INET, "ProxyOverride").unwrap_or_default();
    let edit = |t: &'static str, d: &str, name: &'static str, cur: String| {
        button(t, &if cur.is_empty() { d.to_string() } else { cur.clone() }, "Edit\u{2026}", move |h| {
            let Some(n) = crate::popup::prompt(Some(h), t, &cur, "Save") else { return };
            let n = n.trim();
            if n.is_empty() {
                reg::delete_value(Root::Cu, INET, name);
                if name == "ProxyServer" {
                    reg::set_dword(Root::Cu, INET, "ProxyEnable", 0);
                }
            } else {
                reg::set_sz(Root::Cu, INET, name, n);
            }
            inet_changed();
        })
    };
    let has = !server.is_empty();
    vec![
        head("Proxy server"),
        flip("Use a proxy server", "Websites are reached through another computer.", on, move |h, on| {
            if on && !has {
                appkit::warn(h, "Enter the address of the server first.");
                return;
            }
            reg::set_dword(Root::Cu, INET, "ProxyEnable", on as u32);
            inet_changed();
        }),
        edit("Server and port", "For example proxy.example.com:8080", "ProxyServer", server),
        edit("Addresses without the proxy", "Separate them with semicolons.", "ProxyOverride", skip),
        head("Setup script"),
        edit("Script address", "Leave it empty to use no script.", "AutoConfigURL", script),
    ]
}

// ---------- personalization ----------

fn lock_picture(h: HWND, p: String) {
    later(h, move || {
        use windows::Storage::{FileAccessMode, StorageFile};
        let r = StorageFile::GetFileFromPathAsync(&HSTRING::from(p.as_str())).and_then(|a| a.join()).and_then(|f| f.OpenAsync(FileAccessMode::Read)).and_then(|a| a.join()).and_then(|s| windows::System::UserProfile::LockScreen::SetImageStreamAsync(&s)).and_then(|a| a.join());
        r.map_err(|_| "Windows did not accept this picture for the lock screen.".to_string())
    }, None);
}

fn lock(_: HWND, _: &str) -> Vec<Item> {
    const ADS: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\ContentDeliveryManager";
    const AFTER: [&str; 7] = ["0", "1", "2", "3", "5", "10", "15"];
    const STYLE: [&str; 3] = ["wallpaper", "color", "black"];
    let (after, style) = (cfg::s("saver_after"), cfg::s("saver_style"));
    let on = after != "0";
    let mut v = vec![
        head("Screen clock"),
        choose("Show a large clock", "When this PC is not used. Videos and full-screen programs are not covered.", strings(&["Never", "After 1 minute", "After 2 minutes", "After 3 minutes", "After 5 minutes", "After 10 minutes", "After 15 minutes"]), AFTER.iter().position(|a| *a == after), |_, i| {
            cfg::set("saver_after", AFTER[i]);
            cfg::notify();
        }),
        choose("Background", "", strings(&["Wallpaper", "Accent Color", "Black"]), STYLE.iter().position(|a| *a == style), |_, i| {
            cfg::set("saver_style", STYLE[i]);
            cfg::notify();
        }),
    ];
    if on {
        v.push(flip("Lock when the clock closes", "Windows then asks for your PIN or password. The clock itself does not protect this PC.", cfg::b("saver_lock"), |_, on| {
            cfg::set("saver_lock", if on { "1" } else { "0" });
            cfg::notify();
        }));
    }
    v.push(button("Try it", "", "Show Now", |_| {
        let _ = std::process::Command::new(std::env::current_exe().unwrap_or_default()).args(["saver", "preview"]).spawn();
    }));
    v.extend([
        head("Windows lock screen"),
        button("Match the wallpaper", "Uses your desktop picture on the lock screen.", "Use Wallpaper", |h| {
            let p = crate::desktop::picture();
            if std::path::Path::new(&p).is_file() {
                lock_picture(h, p);
            } else {
                appkit::warn(h, "The desktop has no picture right now.");
            }
        }),
        button("Another picture", "Shown before you sign in.", "Choose\u{2026}", |h| {
            if let Some(p) = appkit::open_file(h, &[("Pictures", "*.jpg;*.jpeg;*.png;*.bmp"), ("All Files", "*.*")]) {
                lock_picture(h, p);
            }
        }),
        flip("Tips and facts on the lock screen", "", reg::dword(Root::Cu, ADS, "RotatingLockScreenOverlayEnabled") != Some(0), |_, on| {
            reg::set_dword(Root::Cu, ADS, "RotatingLockScreenOverlayEnabled", on as u32);
        }),
        button("Lock now", "", "Lock", |_| crate::sys::power(crate::sys::Power::Lock)),
    ]);
    v
}

fn load_fonts() {
    if got("fonts").is_none() {
        put("fonts", crate::gfx::font_families().into_iter().map(|f| vec![f]).collect());
    }
}

fn fonts(_: HWND, q: &str) -> Vec<Item> {
    let Some(l) = got("fonts") else { return vec![note("Looking for fonts\u{2026}")] };
    let mut v = Vec::new();
    if q.is_empty() {
        v.push(button("Install a font", "TrueType and OpenType files.", "Choose\u{2026}", |h| {
            if let Some(p) = appkit::open_file(h, &[("Fonts", "*.ttf;*.otf;*.ttc")]) {
                use windows::Win32::UI::Shell::ShellExecuteW;
                unsafe {
                    ShellExecuteW(Some(h), windows::core::w!("install"), &HSTRING::from(p.as_str()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
                }
                drop_("fonts");
                work(h, || {
                    std::thread::sleep(std::time::Duration::from_secs(3));
                    load_fonts();
                });
            }
        }));
        v.push(head(&format!("{} fonts", l.len())));
    }
    let n = v.len();
    v.extend(l.into_iter().filter(|f| f[0].to_lowercase().contains(q)).map(|f| Item::Font(f[0].clone())));
    if v.len() == n {
        v.push(note("No font has that name."));
    }
    v
}

fn access(_: HWND, _: &str) -> Vec<Item> {
    use windows::Win32::UI::Accessibility::{STICKYKEYS, STICKYKEYS_FLAGS};
    let mut k = STICKYKEYS { cbSize: std::mem::size_of::<STICKYKEYS>() as u32, ..Default::default() };
    spi(SPI_GETSTICKYKEYS, k.cbSize, &mut k as *mut _ as _, false);
    let sticky = |bit: u32| {
        move |_: HWND, on: bool| {
            let mut n = STICKYKEYS { dwFlags: STICKYKEYS_FLAGS(if on { k.dwFlags.0 | bit } else { k.dwFlags.0 & !bit }), ..k };
            spi(SPI_SETSTICKYKEYS, n.cbSize, &mut n as *mut _ as _, true);
        }
    };
    let tool = |t: &str, d: &str, exe: &'static str| button(t, d, "Open", move |_| ctx::open_raw(exe));
    vec![
        head("Tools"),
        button("Magnifier", "Makes the screen larger. Win+Plus opens it, Win+Esc closes it.", "Open", |_| ctx::open("rusted:magnifier")),
        tool("Narrator", "Reads the screen aloud. Win+Ctrl+Enter turns it off.", "narrator.exe"),
        button("On-Screen Keyboard", "Win+Ctrl+O opens it.", "Open", |_| ctx::open("rusted:keyboard")),
        head("Keyboard"),
        flip("Sticky Keys", "Press Shift, Ctrl, Alt and Win one after another instead of together.", k.dwFlags.0 & 1 != 0, sticky(1)),
        flip("Shortcut for Sticky Keys", "Pressing Shift five times turns them on.", k.dwFlags.0 & 4 != 0, sticky(4)),
        head("Motion"),
        flip("Animations in Windows", "Used by Windows and many programs.", spi_get(SPI_GETCLIENTAREAANIMATION) != 0, |_, on| {
            spi(SPI_SETCLIENTAREAANIMATION, 0, on as usize as _, true);
        }),
        Item::Link("Text size in Rusted".into(), String::new(), crate::system::A_RUSTED, "Open", "appearance".into()),
        Item::Link("Contrast themes and color filters".into(), "Windows offers these only in its own window.".into(), crate::system::A_NATIVE, "Windows Settings", "ms-settings:easeofaccess-highcontrast".into()),
    ]
}

// ---------- default apps ----------

/// Name, what Windows calls it, whether it is a kind of link
const KINDS: &[(&str, char, &str, bool)] = &[
    ("Web browser", '\u{E774}', "http", true),
    ("Mail", '\u{E715}', "mailto", true),
    ("PDF documents", '\u{EA90}', ".pdf", false),
    ("Text files", '\u{E8A5}', ".txt", false),
    ("Photos (JPG)", '\u{EB9F}', ".jpg", false),
    ("Pictures (PNG)", '\u{EB9F}', ".png", false),
    ("Music (MP3)", '\u{E8D6}', ".mp3", false),
    ("Videos (MP4)", '\u{E8B2}', ".mp4", false),
    ("Web pages (HTML)", '\u{E943}', ".html", false),
    ("Compressed folders (ZIP)", '\u{F012}', ".zip", false),
];

fn opens(kind: &str) -> String {
    use windows::Win32::UI::Shell::{AssocQueryStringW, ASSOCF_NONE, ASSOCSTR_FRIENDLYAPPNAME};
    let mut b = [0u16; 260];
    let mut n = b.len() as u32;
    let r = unsafe { AssocQueryStringW(ASSOCF_NONE, ASSOCSTR_FRIENDLYAPPNAME, &HSTRING::from(kind), PCWSTR::null(), Some(windows::core::PWSTR(b.as_mut_ptr())), &mut n) };
    if r.is_ok() { utf16(&b) } else { String::new() }
}

/// Windows lets only its own chooser change a default app
fn choose_app(h: HWND, kind: &str, link: bool) {
    use windows::Win32::UI::Shell::{SHOpenWithDialog, OAIF_ALLOW_REGISTRATION, OAIF_FORCE_REGISTRATION, OAIF_REGISTER_EXT, OAIF_URL_PROTOCOL, OPENASINFO};
    let f = HSTRING::from(if link { kind.to_string() } else { format!("file{kind}") });
    let mut flags = OAIF_ALLOW_REGISTRATION | OAIF_REGISTER_EXT | OAIF_FORCE_REGISTRATION;
    if link {
        flags |= OAIF_URL_PROTOCOL;
    }
    crate::ui::allow_native();
    unsafe {
        let _ = SHOpenWithDialog(Some(h), &OPENASINFO { pcszFile: PCWSTR(f.as_ptr()), pcszClass: PCWSTR::null(), oaifInFlags: flags });
    }
}

fn defaults(_: HWND, _: &str) -> Vec<Item> {
    let mut v = vec![head("Open with")];
    for (name, g, kind, link) in KINDS {
        let app = opens(kind);
        v.push(choice(*g, name, if app.is_empty() { "Not set" } else { &app }, false, move |h| choose_app(h, kind, *link)));
    }
    v.push(button("Another file type", "Enter an ending such as .docx.", "Choose\u{2026}", |h| {
        let Some(k) = crate::popup::prompt(Some(h), "File name ending", ".", "Next") else { return };
        let k = format!(".{}", k.trim().trim_start_matches('.'));
        if k.len() > 1 && k[1..].chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-') {
            choose_app(h, &k, false);
        }
    }));
    v.push(note("Windows confirms each change in its own window: select the app and choose Always."));
    v.push(Item::Link("Windows apps that Rusted replaces".into(), String::new(), crate::system::A_RUSTED, "Open", "defaultapps".into()));
    v
}

// ---------- accounts ----------

fn load_users() {
    put("users", table("$a=@(Get-LocalGroupMember -SID S-1-5-32-544 -ErrorAction SilentlyContinue | ForEach-Object { $_.SID.Value }); Get-LocalUser | Where-Object Enabled | ForEach-Object { \"$($_.Name)`t$($_.FullName)`t$($_.PrincipalSource)`t$($a -contains $_.SID.Value)\" }"));
}

fn users(_: HWND, _: &str) -> Vec<Item> {
    let me = std::env::var("USERNAME").unwrap_or_default().to_lowercase();
    let mut v = vec![head("People on this PC")];
    match got("users") {
        None => v.push(note("Looking for accounts\u{2026}")),
        Some(l) => {
            for r in l {
                let name = if cell(&r, 1).is_empty() { r[0].clone() } else { r[1].clone() };
                let mine = r[0].to_lowercase() == me;
                let about = [if cell(&r, 3) == "True" { "Administrator" } else { "Standard user" }, if cell(&r, 2) == "MicrosoftAccount" { "Microsoft account" } else { "Local account" }].join("  \u{00B7}  ");
                v.push(Item::Pick('\u{E77B}', name, about, mine, Pick::Nothing));
            }
        }
    }
    v.push(head("Add"));
    v.push(button("New local account", "A standard user without a password. The person can set one after signing in.", "Add\u{2026}", |h| {
        let Some(n) = crate::popup::prompt(Some(h), "Name of the new user", "", "Add").map(|n| n.trim().to_string()) else { return };
        if n.is_empty() || n.chars().count() > 20 || n.chars().any(|c| "\"/\\[]:;|=,+*?<>@".contains(c) || c.is_control()) || n.ends_with('.') {
            appkit::warn(h, "Use up to 20 letters, digits or spaces, without special signs.");
            return;
        }
        later(h, move || Ok(admin(&format!("$u=New-LocalUser -Name {} -NoPassword; Add-LocalGroupMember -SID S-1-5-32-545 -Member $u", quoted(&n)))?), Some(load_users));
    }));
    v
}

fn signin(_: HWND, _: &str) -> Vec<Item> {
    let bat = crate::sys::battery().is_some();
    let mut v = vec![head("Ask to sign in again")];
    let row = |t: &str, plugged: bool| {
        flip(t, "Needs administrator rights.", power_get(G_WAKE, plugged) != Some(0), move |h, on| {
            if !on && !appkit::ask(h, "Turn this off? Anyone who wakes the PC can then use it without signing in.") {
                return;
            }
            // Windows protects this one
            later(h, move || Ok(admin(&format!("powercfg /set{}valueindex scheme_current sub_none consolelock {}; if ($LASTEXITCODE) {{ throw 'x' }}; powercfg /setactive scheme_current", if plugged { "ac" } else { "dc" }, on as u32))?), None);
        })
    };
    if bat {
        v.push(row("After sleep, on battery", false));
        v.push(row("After sleep, plugged in", true));
    } else {
        v.push(row("After sleep", true));
    }
    v.push(button("Lock now", "", "Lock", |_| crate::sys::power(crate::sys::Power::Lock)));
    v.push(head("Password, PIN and Windows Hello"));
    v.push(Item::Link("Change how you sign in".into(), "For your safety Windows allows this only in its own window.".into(), crate::system::A_NATIVE, "Windows Settings", "ms-settings:signinoptions".into()));
    v.push(Item::Link("Account picture".into(), String::new(), crate::system::A_NATIVE, "Windows Settings", "ms-settings:yourinfo".into()));
    v
}

// ---------- time and language ----------

const INTL: &str = "Control Panel\\International";

fn sample(f: &str) -> String {
    use windows::Win32::Globalization::{GetDateFormatEx, ENUM_DATE_FORMATS_FLAGS};
    let mut b = [0u16; 80];
    unsafe { GetDateFormatEx(PCWSTR::null(), ENUM_DATE_FORMATS_FLAGS(0), None, &HSTRING::from(f), Some(&mut b), PCWSTR::null()) };
    utf16(&b)
}

fn clock(_: HWND, _: &str) -> Vec<Item> {
    let auto = reg::sz(Root::Lm, "SYSTEM\\CurrentControlSet\\Services\\W32Time\\Parameters", "Type").map(|t| t != "NoSync").unwrap_or(false);
    let zone_auto = reg::service_start("tzautoupdate") == Some(3);
    let mut v = vec![
        head("Clock"),
        flip("Set the time automatically", "Needs administrator rights.", auto, |h, on| {
            later(h, move || Ok(admin(&format!("Set-ItemProperty 'HKLM:\\SYSTEM\\CurrentControlSet\\Services\\W32Time\\Parameters' Type {}; if ({}) {{ Set-Service w32time -StartupType Manual; Restart-Service w32time -Force; w32tm /resync | Out-Null }}", if on { "NTP" } else { "NoSync" }, if on { "$true" } else { "$false" }))?), None);
        }),
    ];
    if auto {
        v.push(button("Sync the clock", "Compares it with a time server. Needs administrator rights.", "Sync Now", |h| {
            later(h, || Ok(admin("Start-Service w32time; w32tm /resync /force | Out-Null; if ($LASTEXITCODE) { throw 'x' }")?), None);
        }));
    } else {
        v.push(button("Set the date and time", "Needs administrator rights.", "Change\u{2026}", |h| {
            let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
            let now = format!("{}-{:02}-{:02} {:02}:{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute);
            let Some(n) = crate::popup::prompt(Some(h), "Year-month-day hour:minute", &now, "Set") else { return };
            let n = n.trim().to_string();
            if n.is_empty() || !n.chars().all(|c| c.is_ascii_digit() || "-: ".contains(c)) {
                appkit::warn(h, "Enter it like 2026-12-31 18:30.");
                return;
            }
            later(h, move || Ok(admin(&format!("Set-Date ([datetime]::ParseExact({}, 'yyyy-MM-dd HH:mm', $null)) | Out-Null", quoted(&n)))?), None);
        }));
    }
    v.push(head("Time zone"));
    v.push(flip("Set the time zone automatically", "Uses your location. Needs administrator rights.", zone_auto, |h, on| {
        later(h, move || Ok(admin(&format!("Set-ItemProperty 'HKLM:\\SYSTEM\\CurrentControlSet\\Services\\tzautoupdate' Start {}", if on { 3 } else { 4 }))?), None);
    }));
    v.push(sub("Time zone", &zone_now().1, ZONE));
    v.push(head("Format"));
    v.push(flip("24-hour time in Rusted", "", cfg::b("bar_24h"), |_, on| {
        cfg::set("bar_24h", if on { "1" } else { "0" });
        cfg::notify();
    }));
    let cur = reg::sz(Root::Cu, INTL, "sShortDate").unwrap_or_default();
    let mut l = strings(&["dd/MM/yyyy", "d/M/yyyy", "M/d/yyyy", "yyyy-MM-dd", "dd.MM.yyyy", "dd-MMM-yy"]);
    if !l.contains(&cur) && !cur.is_empty() {
        l.insert(0, cur.clone());
    }
    v.push(choose("Short date in Windows", "", l.iter().map(|f| sample(f)).collect(), l.iter().position(|f| *f == cur), move |_, i| {
        reg::set_sz(Root::Cu, INTL, "sShortDate", &l[i]);
        changed(windows::core::w!("intl"));
    }));
    v
}

use windows::Win32::System::Time::{EnumDynamicTimeZoneInformation, GetDynamicTimeZoneInformation, SetDynamicTimeZoneInformation, DYNAMIC_TIME_ZONE_INFORMATION};

fn zone_name(z: &DYNAMIC_TIME_ZONE_INFORMATION) -> String {
    let k = utf16(&z.TimeZoneKeyName);
    // "(UTC+07:00) Bangkok, Hanoi, Jakarta"
    reg::sz(Root::Lm, &format!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Time Zones\\{k}"), "Display").unwrap_or(k)
}

fn zone_now() -> (String, String) {
    let mut z = DYNAMIC_TIME_ZONE_INFORMATION::default();
    unsafe { GetDynamicTimeZoneInformation(&mut z) };
    (utf16(&z.TimeZoneKeyName), zone_name(&z))
}

fn zone(_: HWND, q: &str) -> Vec<Item> {
    let cur = zone_now().0;
    let mut l: Vec<DYNAMIC_TIME_ZONE_INFORMATION> = Vec::new();
    for i in 0.. {
        let mut z = DYNAMIC_TIME_ZONE_INFORMATION::default();
        if unsafe { EnumDynamicTimeZoneInformation(i, &mut z) } != 0 {
            break;
        }
        l.push(z);
    }
    let mut l: Vec<(String, DYNAMIC_TIME_ZONE_INFORMATION)> = l.into_iter().map(|z| (zone_name(&z), z)).collect();
    // by the offset in the name, which knows about recent changes
    l.sort_by_cached_key(|(n, _)| {
        let m = |a: usize| n.get(a..a + 2).and_then(|x| x.parse::<i32>().ok()).unwrap_or(0);
        let t = m(5) * 60 + m(8);
        (if n.get(4..5) == Some("-") { -t } else { t }, n.clone())
    });
    let mut v: Vec<Item> = l
        .into_iter()
        .filter(|(n, z)| n.to_lowercase().contains(q) || utf16(&z.TimeZoneKeyName).to_lowercase().contains(q))
        .map(|(n, z)| {
            choice('\u{E774}', &n, "", utf16(&z.TimeZoneKeyName) == cur, move |h| {
                crate::sys::privilege(windows::core::w!("SeTimeZonePrivilege"));
                if unsafe { SetDynamicTimeZoneInformation(&z) }.is_err() {
                    appkit::warn(h, "Windows did not accept this time zone.");
                }
                changed(windows::core::w!("intl"));
            })
        })
        .collect();
    if v.is_empty() {
        v.push(note("No time zone has that name."));
    }
    v
}

fn load_languages() {
    put("langs", table("(Get-WinUserLanguageList) | ForEach-Object { \"$($_.LanguageTag)\" }"));
    say("home", &shell("$g=(Get-WinHomeLocation).GeoId; ([cultureinfo]::GetCultures('SpecificCultures') | ForEach-Object { [Globalization.RegionInfo]$_.Name } | Where-Object GeoId -eq $g | Select-Object -First 1).EnglishName", &[]).0);
}

/// Change the list of languages with a line of PowerShell that edits $l
fn edit_languages(h: HWND, tag: String, change: &'static str) {
    later(h, move || {
        let e = shell(&format!("$ErrorActionPreference='Stop'; $l=Get-WinUserLanguageList; {change}; if ($l.Count) {{ Set-WinUserLanguageList $l -Force -WarningAction SilentlyContinue }}"), &[("RL", &tag)]).1;
        if e.is_empty() { Ok(()) } else { Err("Windows did not accept this language.".into()) }
    }, Some(load_languages));
}

fn culture() -> String {
    reg::sz(Root::Cu, INTL, "LocaleName").unwrap_or_default()
}

fn language(_: HWND, _: &str) -> Vec<Item> {
    let mut v = vec![head("Languages")];
    match got("langs") {
        None => v.push(note("Reading the languages\u{2026}")),
        Some(l) => {
            let many = l.len() > 1;
            for (i, r) in l.into_iter().enumerate() {
                let tag = r[0].clone();
                let name = english(&tag).unwrap_or_else(|| tag.clone());
                v.push(choice('\u{F2B7}', &name.clone(), if i == 0 { "Preferred" } else { "" }, i == 0, move |h| {
                    if !many {
                        return;
                    }
                    let mut p = POINT::default();
                    unsafe {
                        let _ = GetCursorPos(&mut p);
                    }
                    use crate::menu::Entry::*;
                    let top = if i == 0 { Off("Preferred Language") } else { Item(1, "Make Preferred") };
                    match crate::menu::show(&[top, Sep, Item(2, "Remove\u{2026}")], p.x, p.y, false) {
                        1 => edit_languages(h, tag.clone(), "$x=$l | Where-Object LanguageTag -eq $env:RL; [void]$l.Remove($x); $l.Insert(0,$x)"),
                        2 if appkit::ask(h, &format!("Remove {name} and its keyboards?")) => edit_languages(h, tag.clone(), "[void]$l.RemoveAll({ $args[0].LanguageTag -eq $env:RL })"),
                        _ => {}
                    }
                }));
            }
        }
    }
    v.push(sub("Add a language", "For typing, apps and websites. Win+Space switches between keyboards.", ADDLANG));
    v.push(head("Region"));
    v.push(sub("Country or region", &word("home"), COUNTRY));
    let cur = culture();
    v.push(sub("Region format", &english(&cur).unwrap_or(cur), FORMAT));
    v.push(note("Some apps show the change after you sign in again."));
    v
}

fn english(tag: &str) -> Option<String> {
    use windows::Win32::Globalization::GetLocaleInfoEx;
    let mut b = [0u16; 128];
    // LOCALE_SENGLISHDISPLAYNAME
    let n = unsafe { GetLocaleInfoEx(&HSTRING::from(tag), 0x72, Some(&mut b)) };
    (n > 1).then(|| utf16(&b))
}

fn load_formats() {
    use windows::Win32::Globalization::EnumSystemLocalesEx;
    if got("locales").is_some() {
        return;
    }
    unsafe extern "system" fn cb(p: PCWSTR, _: u32, l: LPARAM) -> windows::core::BOOL {
        if let Ok(s) = p.to_string() {
            (*(l.0 as *mut Vec<String>)).push(s);
        }
        TRUE
    }
    let mut l: Vec<String> = Vec::new();
    unsafe {
        // LOCALE_WINDOWS
        let _ = EnumSystemLocalesEx(Some(cb), 1, LPARAM(&mut l as *mut _ as isize), None);
    }
    // only complete ones such as id-ID
    let mut t: Table = l.into_iter().filter(|t| t.contains('-')).filter_map(|t| Some(vec![english(&t)?, t])).filter(|r| r[0].contains('(')).collect();
    t.sort();
    put("locales", t);
}

fn pick_from(key: &'static str, q: &str, g: char, cur: &str, f: impl Fn(HWND, &str) + Clone + 'static) -> Vec<Item> {
    let Some(l) = got(key) else { return vec![note("Reading the list\u{2026}")] };
    let mut v: Vec<Item> = l
        .into_iter()
        .filter(|r| r[0].to_lowercase().contains(q))
        .map(|r| {
            let (f, id) = (f.clone(), cell(&r, 1).to_string());
            choice(g, &r[0], "", id == cur || r[0] == cur, move |h| f(h, &id))
        })
        .collect();
    if v.is_empty() {
        v.push(note("Nothing has that name."));
    }
    v
}

fn format_(_: HWND, q: &str) -> Vec<Item> {
    pick_from("locales", q, '\u{E775}', &culture(), |h, id| {
        let id = id.to_string();
        later(h, move || {
            let e = shell("Set-Culture $env:RL", &[("RL", &id)]).1;
            changed(windows::core::w!("intl"));
            if e.is_empty() { Ok(()) } else { Err("Windows did not accept this format.".into()) }
        }, None);
    })
}

fn load_countries() {
    if got("lands").is_none() {
        put("lands", table("[cultureinfo]::GetCultures('SpecificCultures') | ForEach-Object { [Globalization.RegionInfo]$_.Name } | Where-Object { $_.GeoId -gt 0 -and $_.GeoId -lt 100000 } | Sort-Object GeoId -Unique | Sort-Object EnglishName | ForEach-Object { \"$($_.EnglishName)`t$($_.GeoId)\" }"));
    }
}

fn country(_: HWND, q: &str) -> Vec<Item> {
    pick_from("lands", q, '\u{E774}', &word("home"), |h, id| {
        let id = id.to_string();
        later(h, move || {
            let e = shell("Set-WinHomeLocation -GeoId ([int]$env:RL)", &[("RL", &id)]).1;
            if e.is_empty() { Ok(()) } else { Err("Windows did not accept this region.".into()) }
        }, Some(load_languages));
    })
}

fn add_language(_: HWND, q: &str) -> Vec<Item> {
    pick_from("locales", q, '\u{F2B7}', "", |h, id| {
        if appkit::ask(h, &format!("Add {}?", english(id).unwrap_or_default())) {
            edit_languages(h, id.to_string(), "if (-not ($l | Where-Object LanguageTag -eq $env:RL)) { $l.Add($env:RL) }");
        }
    })
}

fn typing(_: HWND, _: &str) -> Vec<Item> {
    use windows::Win32::UI::WindowsAndMessaging::{GetCaretBlinkTime, SetCaretBlinkTime};
    const TIP: &str = "Software\\Microsoft\\TabletTip\\1.7";
    const HW: &str = "Software\\Microsoft\\Input\\Settings";
    let bit = |t: &str, d: &str, p: &'static str, n: &'static str, def: bool| flip(t, d, reg::dword(Root::Cu, p, n).map(|v| v != 0).unwrap_or(def), move |_, on| {
        reg::set_dword(Root::Cu, p, n, on as u32);
    });
    let blink = unsafe { GetCaretBlinkTime() };
    vec![
        head("Holding a key"),
        slide("Delay before it repeats", spi_get(SPI_GETKEYBOARDDELAY).min(3) as f32 / 3.0, |t| ["Short", "Medium", "Long", "Very long"][(t * 3.0).round() as usize].into(), |_, t| {
            spi(SPI_SETKEYBOARDDELAY, (t * 3.0).round() as u32, std::ptr::null_mut(), true);
        }),
        slide("Repeat speed", spi_get(SPI_GETKEYBOARDSPEED).min(31) as f32 / 31.0, |t| format!("{:.0} per second", 2.5 + t * 27.5), |_, t| {
            spi(SPI_SETKEYBOARDSPEED, (t * 31.0).round() as u32, std::ptr::null_mut(), true);
        }),
        head("Text cursor"),
        slide("Blink speed", if blink == u32::MAX { 0.0 } else { (1200.0 - blink as f32) / 1000.0 }.clamp(0.0, 1.0), |t| if t < 0.02 { "Steady".into() } else { format!("{:.0} ms", 1200.0 - t * 1000.0) }, |_, t| {
            let ms = if t < 0.02 { u32::MAX } else { (1200.0 - t * 1000.0).round() as u32 };
            unsafe {
                let _ = SetCaretBlinkTime(ms);
            }
            reg::set_sz(Root::Cu, "Control Panel\\Desktop", "CursorBlinkRate", &if ms == u32::MAX { "-1".to_string() } else { ms.to_string() });
        }),
        head("Suggestions"),
        bit("Correct misspelled words", "In apps that use the Windows spelling help.", TIP, "EnableAutocorrection", true),
        bit("Highlight misspelled words", "", TIP, "EnableSpellchecking", true),
        bit("Show suggestions while typing", "On the physical keyboard.", HW, "EnableHwkbTextPrediction", false),
    ]
}

// ---------- updates ----------

fn load_history() {
    if got("history").is_none() {
        put("history", table("$s=(New-Object -ComObject Microsoft.Update.Session).CreateUpdateSearcher(); $n=$s.GetTotalHistoryCount(); if ($n) { $s.QueryHistory(0,[Math]::Min($n,60)) | Where-Object Title | ForEach-Object { \"$($_.Title -replace \"`t\",' ')`t$($_.Date.ToLocalTime().ToString('d MMMM yyyy', [cultureinfo]'en-US'))`t$($_.ResultCode)\" } }"));
    }
}

fn history(_: HWND, _: &str) -> Vec<Item> {
    let Some(l) = got("history") else { return vec![note("Reading the history\u{2026}")] };
    if l.is_empty() {
        return vec![note("No updates have been installed yet.")];
    }
    l.iter()
        .map(|r| {
            let ok = matches!(cell(r, 2), "2" | "3");
            still(if ok { '\u{E73E}' } else { '\u{E7BA}' }, &cell(r, 0).replace(" - ", ", "), &format!("{} {}", if ok { "Installed on" } else { "Not installed, tried on" }, cell(r, 1)))
        })
        .collect()
}

// ---------- permissions ----------

const CONSENT: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore";

/// Name in Windows, title, sign, ms-settings: name
const CAPS: &[(&str, &str, char, &str)] = &[
    ("webcam", "Camera", '\u{E722}', "privacy-webcam"),
    ("microphone", "Microphone", '\u{E720}', "privacy-microphone"),
    ("location", "Location", '\u{E81D}', "privacy-location"),
    ("contacts", "Contacts", '\u{E77B}', "privacy-contacts"),
    ("appointments", "Calendar", '\u{E787}', "privacy-calendar"),
    ("email", "Email", '\u{E715}', "privacy-email"),
    ("userNotificationListener", "Notifications of Other Apps", '\u{EA8F}', "privacy-notifications"),
    ("userAccountInformation", "Account Information", '\u{E779}', "privacy-accountinfo"),
    ("documentsLibrary", "Documents", '\u{E8A5}', "privacy-documents"),
    ("picturesLibrary", "Pictures", '\u{EB9F}', "privacy-pictures"),
    ("videosLibrary", "Videos", '\u{E8B2}', "privacy-videos"),
    ("broadFileSystemAccess", "All Files", '\u{E8B7}', "privacy-broadfilesystemaccess"),
    ("radios", "Radios", '\u{E701}', "privacy-radios"),
];

fn allowed(p: &str) -> bool {
    reg::sz(Root::Cu, p, "Value").map(|v| v == "Allow").unwrap_or(false)
}

fn permissions(_: HWND, _: &str) -> Vec<Item> {
    let mut v = vec![head("What apps may use")];
    for (i, c) in CAPS.iter().enumerate() {
        v.push(sub(c.1, if allowed(&format!("{CONSENT}\\{}", c.0)) { "Allowed for the apps you choose" } else { "Off for all apps" }, CAP + i));
    }
    v
}

fn capability(i: usize) -> Vec<Item> {
    let Some(&(key, title, _, _)) = CAPS.get(i) else { return Vec::new() };
    let base = format!("{CONSENT}\\{key}");
    let set = |p: String| {
        move |_: HWND, on: bool| {
            reg::set_sz(Root::Cu, &p, "Value", if on { "Allow" } else { "Deny" });
        }
    };
    let mut v = Vec::new();
    if reg::sz(Root::Lm, &base, "Value").as_deref() == Some("Deny") {
        v.push(button("Turned off for this PC", "Needs administrator rights.", "Turn On", move |h| {
            later(h, move || Ok(admin(&format!("Set-ItemProperty 'HKLM:\\{CONSENT}\\{key}' Value Allow"))?), None);
        }));
        return v;
    }
    let on = allowed(&base);
    v.push(flip("Allow apps to use this", "", on, set(base.clone())));
    if !on {
        return v;
    }
    let desk = format!("{base}\\NonPackaged");
    if reg::exists(Root::Cu, &desk) {
        v.push(flip("Allow desktop programs", "Programs that do not come from the Microsoft Store. Windows cannot limit all of them.", allowed(&desk), set(desk.clone())));
    }
    if got("apps").is_none() {
        v.push(note("Looking for apps\u{2026}"));
        return v;
    }
    let mut l: Vec<(String, String)> = reg::subkeys(Root::Cu, &base).into_iter().filter(|s| s != "NonPackaged").filter_map(|s| Some((app_called(&s)?, format!("{base}\\{s}")))).collect();
    l.sort_by_key(|a| a.0.to_lowercase());
    v.push(head(&format!("Apps that asked for {}", title.to_lowercase())));
    if l.is_empty() {
        v.push(still('\u{E73E}', "None", ""));
    }
    for (name, p) in l {
        v.push(flip(&name, "", allowed(&p), set(p.clone())));
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_quotes() {
        assert!(good_name("STUDIO-PC") && !good_name("12345") && !good_name("a b") && !good_name("-x") && !good_name("abcdefghijklmnop"));
        assert_eq!(quoted("a'b\u{2019}c\n"), "'a''b\u{2019}\u{2019}c'");
        assert_eq!((base64(b"M"), base64(b"Ma"), base64(b"Man")), ("TQ==".into(), "TWE=".into(), "TWFu".into()));
    }

    #[test]
    fn links_find_their_page() {
        assert_eq!(page_for("network-vpn"), Some(VPN));
        assert_eq!(page_for("batterysaver-settings"), Some(SLEEP));
        assert_eq!(page_for("privacy-location"), Some(CAP + 2));
        assert_eq!(page_for("privacy"), Some(PERMS));
        assert_eq!(page_for("windowsupdate-history"), Some(HISTORY));
        assert_eq!(page_for("network"), None);
        assert_eq!(PAGES.len(), CAP - SUB);
        for (i, n) in [(NOTIFY, "App Notifications"), (SLEEP, "Sleep and Buttons"), (DEFAULTS, "Default Apps"), (TYPING, "Typing"), (ACCESS, "Accessibility")] {
            assert_eq!(PAGES[i - SUB].name, n);
        }
    }

    /// Writes only values that are already set. Run by hand: cargo test real_pc -- --ignored --nocapture
    #[test]
    #[ignore]
    fn real_pc() {
        for (d, n) in screens() {
            let m = mode(&d, ENUM_CURRENT_SETTINGS).unwrap();
            let m = DEVMODEW { dmFields: DM_PELSWIDTH | DM_PELSHEIGHT | DM_DISPLAYFREQUENCY, ..m };
            let r = unsafe { ChangeDisplaySettingsExW(&HSTRING::from(d.as_str()), Some(&m), None, windows::Win32::Graphics::Gdi::CDS_TEST, None) };
            assert_eq!(r, DISP_CHANGE_SUCCESSFUL);
            let s = scales(&d);
            println!("{d} {n} {:?}", s);
            if let Some((_, at, min)) = s {
                assert!(set_scale(&d, at as i32 + min));
                assert_eq!(scales(&d).unwrap().1, at);
            }
        }
        for s in [G_VIDEO, G_SLEEP, G_LID, G_POWER, G_SAVER] {
            for plugged in [true, false] {
                let v = power_get(s, plugged);
                println!("{plugged} {v:?}");
                if let Some(v) = v {
                    assert!(power_set(s, plugged, v));
                    assert_eq!(power_get(s, plugged), Some(v));
                }
            }
        }
        println!("{:?}", plans().iter().map(|p| p.1.clone()).collect::<Vec<_>>());
        load_languages();
        load_adapters();
        load_battery();
        for k in ["langs", "home", "net", "bat", "hungry"] {
            println!("{k}: {:?}", got(k));
        }
        guard::load_updates();
        println!("updates: {:?} {}", got("updates"), word("updates_error"));
    }

    #[test]
    fn night_light_switches_and_returns() {
        let mut off = vec![0u8; 41];
        off[..24].copy_from_slice(&[0x43, 0x42, 1, 0, 10, 2, 1, 0, 0x2a, 6, 0xff, 5, 5, 5, 5, 0x2a, 0x2b, 0x0e, 0x13, 0x43, 0x42, 1, 0, 0xd0]);
        let (was, on) = night(&off).unwrap();
        assert!(!was && on.len() == 43 && on[18] == 0x15 && on[23..25] == [0x10, 0] && on[11] == 6);
        let (was, back) = night(&on).unwrap();
        assert!(was && back.len() == 41 && back[23..] == off[23..]);
        assert!(night(&[0; 10]).is_none());
    }
}
