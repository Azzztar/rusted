//! Jendela app yang terbuka (yang biasanya muncul di taskbar), pindah ke jendela, dan nama app.
use std::cell::RefCell;
use std::collections::HashMap;
use windows::core::{BOOL, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PROPVARIANT};
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{keybd_event, KEYEVENTF_KEYUP, VK_MENU};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::WindowsAndMessaging::*;

const PKEY_AUMID: PROPERTYKEY = PROPERTYKEY { fmtid: windows::core::GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3), pid: 5 };

#[derive(Clone)]
pub struct Win {
    pub hwnd: HWND,
    pub exe: String,
    pub aumid: Option<String>,
    pub title: String,
}

pub fn class_of(h: HWND) -> String {
    let mut b = [0u16; 128];
    let n = unsafe { GetClassNameW(h, &mut b) };
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}

/// The title without what follows a dash: "Report - Word" becomes "Report"
pub fn short(t: &str) -> &str {
    let end = [" - ", " \u{2013} ", " \u{2014} "].iter().filter_map(|d| t.find(d)).filter(|i| !t[..*i].trim().is_empty()).min().unwrap_or(t.len());
    t[..end].trim()
}

/// The title to show for a window. Rusted's own titles are only file names, which stay complete.
pub fn label(w: &Win) -> &str {
    if w.exe.to_lowercase().ends_with("\\rusted.exe") {
        w.title.trim()
    } else {
        short(&w.title)
    }
}

pub fn title_of(h: HWND) -> String {
    let mut b = [0u16; 512];
    let n = unsafe { GetWindowTextW(h, &mut b) };
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}

pub fn exe_of(h: HWND) -> String {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let mut buf = [0u16; 1024];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(p);
        if ok {
            String::from_utf16_lossy(&buf[..n as usize])
        } else {
            String::new()
        }
    }
}

pub fn aumid_of(h: HWND) -> Option<String> {
    unsafe {
        let store: IPropertyStore = SHGetPropertyStoreForWindow(h).ok()?;
        let mut v: PROPVARIANT = store.GetValue(&PKEY_AUMID).ok()?;
        let s = v.to_string();
        let _ = PropVariantClear(&mut v);
        if !s.is_empty() {
            return Some(s);
        }
    }
    // app Store: AUMID dari paket prosesnya
    use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 256];
        let mut n = buf.len() as u32;
        let r = GetApplicationUserModelId(p, &mut n, Some(PWSTR(buf.as_mut_ptr())));
        let _ = CloseHandle(p);
        (r.0 == 0 && n > 1).then(|| String::from_utf16_lossy(&buf[..(n - 1) as usize]))
    }
}

fn cloaked(h: HWND) -> bool {
    let mut c = 0u32;
    unsafe {
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut c as *mut _ as _, 4);
    }
    c != 0
}

/// Jendela yang pantas muncul di Dock
pub fn is_app_window(h: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(h).as_bool() {
            return false;
        }
        let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
        let owner = GetWindow(h, GW_OWNER).unwrap_or_default();
        let app = ex & WS_EX_APPWINDOW.0 != 0;
        if !app && (ex & WS_EX_TOOLWINDOW.0 != 0 || !owner.is_invalid()) {
            return false;
        }
        if ex & WS_EX_NOACTIVATE.0 != 0 && !app {
            return false;
        }
        if cloaked(h) {
            return false;
        }
        if GetWindowTextLengthW(h) == 0 {
            return false;
        }
        let cls = class_of(h);
        !matches!(cls.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "Windows.UI.Core.CoreWindow")
            && !is_shell_class(&cls)
    }
}

/// Jendela shell Rusted sendiri (bukan app Rusted seperti Berkas)
pub fn is_shell_class(cls: &str) -> bool {
    matches!(cls, "RustedMsg" | "RustedBar" | "RustedDock" | "RustedLauncher" | "RustedDesktop" | "RustedPanel" | "RustedHud" | "RustedSwitcher" | "RustedPopup" | "RustedBanner" | "RustedOverview" | "RustedGenie" | "RustedPalette")
}

thread_local! {
    /// AUMID per jendela (mahal dibaca, jarang berubah)
    static AUMIDS: RefCell<HashMap<isize, (String, Option<String>)>> = RefCell::new(HashMap::new());
}

pub fn list() -> Vec<Win> {
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        let out = &mut *(l.0 as *mut Vec<HWND>);
        if is_app_window(h) {
            out.push(h);
        }
        TRUE
    }
    let mut hs: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut hs as *mut _ as isize));
    }
    let me = std::process::id();
    let mut out = Vec::new();
    AUMIDS.with(|cache| {
        let mut cache = cache.borrow_mut();
        cache.retain(|k, _| hs.iter().any(|h| h.0 as isize == *k));
        for h in hs {
            let mut pid = 0;
            unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
            if pid == me {
                continue;
            }
            let (exe, aumid) = cache.entry(h.0 as isize).or_insert_with(|| (exe_of(h), aumid_of(h))).clone();
            out.push(Win { hwnd: h, exe, aumid, title: title_of(h) });
        }
    });
    // urutan stabil: menurut handle (urutan z berubah tiap pindah jendela)
    out.sort_by_key(|w| w.hwnd.0 as isize);
    out
}

/// The maximized window that covers the desktop, when the app in front is not a normal window
pub fn maximized() -> Option<HWND> {
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        if is_app_window(h) && !IsIconic(h).as_bool() {
            // only the window on top counts
            if IsZoomed(h).as_bool() {
                *(l.0 as *mut HWND) = h;
            }
            return FALSE;
        }
        TRUE
    }
    let mut out = HWND::default();
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut out as *mut _ as isize));
    }
    (!out.is_invalid()).then_some(out)
}

/// The window in use; a minimized one can still count as the front one for Windows
pub fn front() -> HWND {
    unsafe {
        let h = GetForegroundWindow();
        if IsIconic(h).as_bool() {
            HWND::default()
        } else {
            h
        }
    }
}

/// Without Explorer, Windows leaves minimized windows on the screen as small title bars. They go out
/// of sight only when the arrangement says "hide" and a task window is registered.
pub fn hide_minimized(task: HWND) {
    unsafe {
        let n = std::mem::size_of::<MINIMIZEDMETRICS>() as u32;
        let mut m = MINIMIZEDMETRICS { cbSize: n, ..Default::default() };
        if SystemParametersInfoW(SPI_GETMINIMIZEDMETRICS, n, Some(&mut m as *mut _ as _), Default::default()).is_ok() && m.iArrange.0 & ARW_HIDE == 0 {
            m.iArrange = MINIMIZEDMETRICS_ARRANGE(ARW_HIDE);
            let _ = SystemParametersInfoW(SPI_SETMINIMIZEDMETRICS, n, Some(&mut m as *mut _ as _), Default::default());
        }
        taskman(task);
        // the ones that are already on the screen
        unsafe extern "system" fn cb(h: HWND, _: LPARAM) -> BOOL {
            let mut r = RECT::default();
            if IsIconic(h).as_bool() && is_app_window(h) && GetWindowRect(h, &mut r).is_ok() && r.left > -10000 {
                let _ = SetWindowPos(h, None, -32000, -32000, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
            }
            TRUE
        }
        let _ = EnumWindows(Some(cb), LPARAM(0));
    }
}

/// Register the task window of the shell; an empty handle gives the place free for Explorer
pub fn taskman(h: HWND) {
    unsafe {
        let Ok(u) = windows::Win32::System::LibraryLoader::GetModuleHandleW(windows::core::w!("user32.dll")) else { return };
        if let Some(f) = windows::Win32::System::LibraryLoader::GetProcAddress(u, windows::core::s!("SetTaskmanWindow")) {
            let f: extern "system" fn(HWND) -> BOOL = std::mem::transmute(f);
            let _ = f(h);
        }
    }
}

/// Bawa jendela ke depan (pulihkan kalau diminimalkan)
pub fn activate(h: HWND) {
    if unsafe { IsIconic(h) }.as_bool() && crate::genie::restore(h, crate::dock::target(h)) {
        return;
    }
    activate_now(h);
}

/// Without the Dock effect
pub fn activate_now(h: HWND) {
    unsafe {
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        if !SetForegroundWindow(h).as_bool() {
            // Windows hanya mengizinkan pindah fokus setelah ada input: tekan Alt sebentar
            keybd_event(VK_MENU.0 as u8, 0, Default::default(), 0);
            keybd_event(VK_MENU.0 as u8, 0, KEYEVENTF_KEYUP, 0);
            let _ = SetForegroundWindow(h);
        }
    }
}

/// Place a window in a part of the work area of its screen
pub fn snap(h: HWND, z: (f32, f32, f32, f32)) {
    if h.is_invalid() {
        return;
    }
    unsafe {
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi);
        let a = mi.rcWork;
        let (w, hh) = ((a.right - a.left) as f32, (a.bottom - a.top) as f32);
        if z == (0.0, 0.0, 1.0, 1.0) {
            let _ = ShowWindow(h, SW_MAXIMIZE);
            return;
        }
        if IsZoomed(h).as_bool() || IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        // windows have an invisible border for resizing: make the visible edges meet
        let (mut o, mut v) = (RECT::default(), RECT::default());
        let _ = GetWindowRect(h, &mut o);
        if DwmGetWindowAttribute(h, windows::Win32::Graphics::Dwm::DWMWA_EXTENDED_FRAME_BOUNDS, &mut v as *mut _ as _, 16).is_err() {
            v = o;
        }
        let (x, y) = (a.left + (z.0 * w).round() as i32, a.top + (z.1 * hh).round() as i32);
        let (r, b) = (a.left + ((z.0 + z.2) * w).round() as i32, a.top + ((z.1 + z.3) * hh).round() as i32);
        let (l, t) = (x + o.left - v.left, y + o.top - v.top);
        let _ = SetWindowPos(h, None, l, t, r + o.right - v.right - l, b + o.bottom - v.bottom - t, SWP_NOZORDER | SWP_ASYNCWINDOWPOS);
        activate(h);
    }
}

pub fn minimize(h: HWND) {
    if crate::genie::minimize(h, crate::dock::target(h)) {
        return;
    }
    unsafe {
        let _ = ShowWindow(h, SW_MINIMIZE);
    }
}

pub fn close(h: HWND) {
    unsafe {
        let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

pub fn force_quit(h: HWND) {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if pid == std::process::id() {
            return;
        }
        if let Ok(p) = OpenProcess(PROCESS_TERMINATE, false, pid) {
            let _ = TerminateProcess(p, 1);
            let _ = CloseHandle(p);
        }
    }
}

/// Jendela depan menutupi seluruh layar (game, video layar penuh, presentasi)
pub fn fullscreen(h: HWND) -> bool {
    if h.is_invalid() {
        return false;
    }
    let cls = class_of(h);
    if matches!(cls.as_str(), "Progman" | "WorkerW") || is_shell_class(&cls) {
        return false;
    }
    unsafe {
        let mut r = RECT::default();
        if GetWindowRect(h, &mut r).is_err() {
            return false;
        }
        let m = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(m, &mut mi);
        let s = GetWindowLongW(h, GWL_STYLE) as u32;
        let m = mi.rcMonitor;
        r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom && s & WS_CAPTION.0 != WS_CAPTION.0
    }
}

thread_local! {
    static NAMES: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
}

/// Nama app untuk menu bar: dari daftar app (AUMID), keterangan file exe, atau nama file
pub fn app_name(w: &Win) -> String {
    short(&full_name(w)).to_string()
}

fn full_name(w: &Win) -> String {
    if let Some(a) = &w.aumid {
        if let Some(n) = crate::ctx::app_name(a) {
            return n;
        }
    }
    let exe = w.exe.clone();
    if exe.to_lowercase().ends_with("\\explorer.exe") {
        return crate::ctx::app_name("Microsoft.Windows.Explorer").unwrap_or_else(|| "File Explorer".into());
    }
    if exe.to_lowercase().ends_with("applicationframehost.exe") {
        return w.title.clone();
    }
    NAMES.with(|n| {
        n.borrow_mut()
            .entry(exe.clone())
            .or_insert_with(|| {
                file_description(&exe).unwrap_or_else(|| std::path::Path::new(&exe).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default())
            })
            .clone()
    })
}

fn file_description(exe: &str) -> Option<String> {
    unsafe {
        let p = HSTRING::from(exe);
        let size = GetFileVersionInfoSizeW(PCWSTR(p.as_ptr()), None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(PCWSTR(p.as_ptr()), None, size, data.as_mut_ptr() as _).ok()?;
        let mut ptr = std::ptr::null_mut();
        let mut len = 0u32;
        let mut lang = (0x0409u16, 0x04B0u16);
        if VerQueryValueW(data.as_ptr() as _, &HSTRING::from("\\VarFileInfo\\Translation"), &mut ptr, &mut len).as_bool() && len >= 4 {
            let t = ptr as *const u16;
            lang = (*t, *t.add(1));
        }
        let key = format!("\\StringFileInfo\\{:04x}{:04x}\\FileDescription", lang.0, lang.1);
        if !VerQueryValueW(data.as_ptr() as _, &HSTRING::from(key), &mut ptr, &mut len).as_bool() || len == 0 {
            return None;
        }
        let s = std::slice::from_raw_parts(ptr as *const u16, len as usize);
        let s = String::from_utf16_lossy(s).trim_end_matches('\0').trim().to_string();
        (!s.is_empty()).then_some(s)
    }
}

#[cfg(test)]
mod tests {
    use super::short;
    #[test]
    fn titles() {
        for (a, b) in [("Report - Word", "Report"), ("Chat \u{2014} Mail", "Chat"), ("a.rs - app - Visual Studio Code", "a.rs"), ("Tab \u{2013} Edge", "Tab"), ("Wi-Fi", "Wi-Fi"), (" - x", "- x"), ("", "")] {
            assert_eq!(short(a), b);
        }
    }
}
