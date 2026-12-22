//! Windows' own banners and panels that Rusted replaces: the notification banner, Start, Search,
//! Quick Settings, the notification center and the snap suggestions. Everything is given back on exit.
use crate::cfg;
use crate::reg::{self, Root};
use crate::wins;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Ui {
    Banner,
    Search,
    Control,
    Notes,
    Widgets,
}

static PANELS: AtomicBool = AtomicBool::new(false);
/// Until this moment Quick Settings may open: Win+P and Win+K live in it and Rusted has no version of them
static ALLOW: AtomicU64 = AtomicU64::new(0);
/// Windows taken off the screen, to give back later
static HIDDEN: Mutex<Vec<isize>> = Mutex::new(Vec::new());

fn ticks() -> u64 {
    unsafe { windows::Win32::System::SystemInformation::GetTickCount64() }
}

pub fn allow_quick_settings() {
    ALLOW.store(ticks() + 2500, Ordering::Relaxed);
}

/// Which part of Windows a top level window is
pub fn what(h: HWND) -> Option<Ui> {
    let cls = wins::class_of(h);
    let core = cls == "Windows.UI.Core.CoreWindow";
    // small windows that belong to Start
    let pop = cls == "Xaml_WindowedPopupClass";
    if !core && !pop && cls != "ControlCenterWindow" && !cls.starts_with("WidgetBoard") && !cls.starts_with("WindowsDashboard") {
        return None;
    }
    let exe = wins::exe_of(h).to_lowercase();
    match exe.rsplit('\\').next().unwrap_or("") {
        "startmenuexperiencehost.exe" | "searchhost.exe" if core || pop => Some(Ui::Search),
        "shellhost.exe" | "explorer.exe" if !core && !pop => Some(Ui::Control),
        "widgetboard.exe" | "widgets.exe" => Some(Ui::Widgets),
        "shellexperiencehost.exe" if core => match wins::title_of(h).as_str() {
            "New notification" | "Notifikasi baru" | "Pemberitahuan baru" => Some(Ui::Banner),
            _ => Some(Ui::Notes),
        },
        _ => None,
    }
}

fn hide(h: HWND) {
    if unsafe { IsWindowVisible(h) }.as_bool() {
        unsafe {
            let _ = ShowWindowAsync(h, SW_HIDE);
        }
        let mut l = HIDDEN.lock().unwrap_or_else(|e| e.into_inner());
        if !l.contains(&(h.0 as isize)) {
            l.push(h.0 as isize);
        }
    }
}

fn give_back(only: impl Fn(HWND) -> bool) {
    let mut l = HIDDEN.lock().unwrap_or_else(|e| e.into_inner());
    l.retain(|&v| {
        let h = HWND(v as _);
        if !only(h) {
            return true;
        }
        // Windows shows Quick Settings itself when it opens; shown from here it would stay on the screen
        if unsafe { IsWindow(Some(h)) }.as_bool() && what(h) != Some(Ui::Control) {
            unsafe {
                let _ = ShowWindowAsync(h, SW_SHOWNA);
            }
        }
        false
    });
}

/// The banner window always exists and Windows only uncovers it, so it stays hidden while Rusted shows
/// its own banners (and is given back when Rusted cannot read notifications)
fn banner_wanted() -> bool {
    crate::notify::allowed() && cfg::b("notify_banner")
}

/// A window appeared or was uncovered
pub fn shown(h: HWND) {
    match what(h) {
        Some(Ui::Banner) if banner_wanted() => {
            hide(h);
            crate::notify::poke();
        }
        // Start is two windows, and only one of them comes to the front
        Some(Ui::Search) if PANELS.load(Ordering::Relaxed) => hide(h),
        Some(Ui::Control) if PANELS.load(Ordering::Relaxed) && ticks() >= ALLOW.load(Ordering::Relaxed) => hide(h),
        _ => {}
    }
}

/// A window came to the front: the Rusted part that replaces it
pub fn front(h: HWND) -> Option<Ui> {
    if !PANELS.load(Ordering::Relaxed) {
        return None;
    }
    let u = what(h).filter(|u| *u != Ui::Banner)?;
    if u == Ui::Control && ticks() < ALLOW.load(Ordering::Relaxed) {
        HIDDEN.lock().unwrap_or_else(|e| e.into_inner()).retain(|v| *v != h.0 as isize);
        return None;
    }
    hide(h);
    Some(u)
}

/// Windows must close the panel itself, otherwise it keeps the keyboard while it cannot be seen
fn close(u: Ui, h: HWND) {
    static LAST: AtomicU64 = AtomicU64::new(0);
    if unsafe { GetForegroundWindow() } != h {
        return;
    }
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    // Start opens and closes with the same key and needs a moment in between
    if ticks() - LAST.load(Ordering::Relaxed) < 450 {
        return;
    }
    LAST.store(ticks(), Ordering::Relaxed);
    let mk = |key, flags| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: key, wScan: 0, dwFlags: flags, time: 0, dwExtraInfo: OWN_KEY } } };
    let (down, up) = (KEYBD_EVENT_FLAGS(0), KEYEVENTF_KEYUP);
    let keys = match u {
        Ui::Search => vec![mk(VK_LWIN, down), mk(VK_LWIN, up)],
        // Quick Settings does not listen to Esc while it is hidden
        Ui::Control => vec![mk(VK_LWIN, down), mk(VK_A, down), mk(VK_A, up), mk(VK_LWIN, up)],
        _ => vec![mk(VK_ESCAPE, down), mk(VK_ESCAPE, up)],
    };
    unsafe { SendInput(&keys, std::mem::size_of::<INPUT>() as i32) };
}

/// Marks keys pressed by Rusted itself, so its keyboard hook leaves them alone
pub const OWN_KEY: usize = 0x5255_5354;

/// A Windows panel that is still in front although Rusted took its place: close it.
/// Returns true when the keyboard must go to another window.
pub fn stuck() -> bool {
    let h = unsafe { GetForegroundWindow() };
    if !PANELS.load(Ordering::Relaxed) || ticks() < ALLOW.load(Ordering::Relaxed) + 20_000 {
        return false;
    }
    match what(h) {
        Some(u) if u != Ui::Banner => {
            close(u, h);
            hide(h);
            true
        }
        _ => false,
    }
}

/// Regular check: these processes restart now and then with new windows
pub fn sweep() {
    let (banner, panels) = (banner_wanted(), PANELS.load(Ordering::Relaxed));
    if !banner {
        give_back(|h| what(h) == Some(Ui::Banner));
    }
    let mut after = None;
    while let Ok(h) = unsafe { FindWindowExW(None, after, w!("Windows.UI.Core.CoreWindow"), PCWSTR::null()) } {
        if unsafe { IsWindowVisible(h) }.as_bool() {
            match what(h) {
                Some(Ui::Banner) if banner => hide(h),
                Some(Ui::Search) if panels => hide(h),
                _ => {}
            }
        }
        after = Some(h);
    }
}

// ---------- snap suggestions ----------

const ADV: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced";
/// the layouts over the maximize button, and the bar at the top while a window is dragged
const SNAP: [&str; 2] = ["EnableSnapAssistFlyout", "EnableSnapBar"];

fn snap_file() -> std::path::PathBuf {
    cfg::dir().join("snap.txt")
}

fn snap(off: bool) {
    let f = snap_file();
    if off && !f.exists() {
        let was: Vec<String> = SNAP.iter().map(|n| reg::dword(Root::Cu, ADV, n).map(|v| v.to_string()).unwrap_or_else(|| "-".into())).collect();
        let _ = std::fs::create_dir_all(cfg::dir());
        // without the old values nothing is changed
        if std::fs::write(&f, was.join("\n")).is_ok() {
            for n in SNAP {
                reg::set_dword(Root::Cu, ADV, n, 0);
            }
        }
    } else if !off {
        let Ok(t) = std::fs::read_to_string(&f) else { return };
        for (n, v) in SNAP.iter().zip(t.lines()) {
            match v.trim().parse() {
                Ok(v) => reg::set_dword(Root::Cu, ADV, n, v),
                Err(_) => reg::delete_value(Root::Cu, ADV, n),
            };
        }
        let _ = std::fs::remove_file(f);
    }
}

pub fn apply(shell: bool) {
    let on = cfg::b("windows_panels");
    PANELS.store(on, Ordering::Relaxed);
    if !on {
        give_back(|h| what(h) != Some(Ui::Banner));
    }
    if !shell {
        snap(on);
    }
    sweep();
}

/// Rusted is closing (or crashed): everything back to Windows
pub fn restore() {
    PANELS.store(false, Ordering::Relaxed);
    give_back(|_| true);
    snap(false);
}
