//! Keadaan bersama: jendela-jendela Rusted, pesan antar jendela, putaran animasi (ikut vsync),
//! pemuat ikon di thread terpisah, dan daftar app.
use crate::apps::AppEntry;
use crate::gfx::Px;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::Thread;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTOPRIMARY};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const WM_TICK: u32 = WM_APP + 1;
pub const WM_REFRESH: u32 = WM_APP + 2;
pub const WM_ICON: u32 = WM_APP + 3;
pub const WM_TOGGLE_LAUNCHER: u32 = WM_APP + 4;
pub const WM_EMERGENCY: u32 = WM_APP + 5;
pub const WM_APPS: u32 = WM_APP + 6;
pub const WM_WIN_E: u32 = WM_APP + 7;

static SHELL: AtomicBool = AtomicBool::new(false);
static INSTALLED: AtomicBool = AtomicBool::new(false);
static MSG: AtomicIsize = AtomicIsize::new(0);
pub static BAR: AtomicIsize = AtomicIsize::new(0);
pub static DOCK: AtomicIsize = AtomicIsize::new(0);
pub static LAUNCHER: AtomicIsize = AtomicIsize::new(0);
pub static DESKTOP: AtomicIsize = AtomicIsize::new(0);

pub fn hwnd(a: &AtomicIsize) -> HWND {
    HWND(a.load(Ordering::Relaxed) as _)
}
pub fn set_hwnd(a: &AtomicIsize, h: HWND) {
    a.store(h.0 as isize, Ordering::Relaxed);
}
pub fn msg_hwnd() -> HWND {
    hwnd(&MSG)
}
pub fn set_msg_hwnd(h: HWND) {
    set_hwnd(&MSG, h)
}
pub fn post(h: HWND, m: u32) {
    if !h.is_invalid() {
        unsafe {
            let _ = PostMessageW(Some(h), m, WPARAM(0), LPARAM(0));
        }
    }
}

/// Rusted jadi shell (Explorer tidak jalan)
pub fn shell() -> bool {
    SHELL.load(Ordering::Relaxed)
}
pub fn set_shell(on: bool, installed: bool) {
    SHELL.store(on, Ordering::Relaxed);
    INSTALLED.store(installed, Ordering::Relaxed);
}
pub fn installed() -> bool {
    INSTALLED.load(Ordering::Relaxed)
}

pub fn scale() -> f32 {
    unsafe { GetDpiForSystem() as f32 / 96.0 }
}

/// Layar utama: (seluruh layar, area kerja)
pub fn screen() -> (RECT, RECT) {
    unsafe {
        let m = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(m, &mut mi);
        (mi.rcMonitor, mi.rcWork)
    }
}

/// Open with Windows itself, never a Rusted replacement
pub fn open_raw(target: &str) {
    unsafe {
        let t = HSTRING::from(target);
        ShellExecuteW(None, w!("open"), PCWSTR(t.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
}

/// Run typed text like the Run dialog: variables are expanded, a path may contain spaces, and
/// anything after the program name is passed on as its arguments
pub fn run(text: &str) {
    let t = crate::startup::expand(text.trim());
    let whole = t.trim_matches('"');
    if whole.contains("://") || !t.contains(' ') || std::path::Path::new(whole).exists() {
        return open(whole);
    }
    let (prog, args) = match t.strip_prefix('"').and_then(|r| r.split_once('"')) {
        Some((p, a)) => (p, a),
        None => t.split_once(' ').unwrap_or((&t, "")),
    };
    open_args(prog, args.trim());
}

pub fn open(target: &str) {
    open_args(target, "");
}

pub fn open_args(target: &str, args: &str) {
    // app Rusted: jalankan rusted.exe <app>
    let mapped = if args.is_empty() { crate::integrate::map_launch(target) } else { None };
    if let Some(k) = crate::icons::Kind::from_launch(target).or(mapped) {
        let mut c = std::process::Command::new(std::env::current_exe().unwrap_or_default());
        c.arg(k.arg());
        if !args.is_empty() {
            c.arg(args);
        } else if (k == crate::icons::Kind::System && target.to_lowercase().starts_with("ms-settings:")) || (k == crate::icons::Kind::Terminal && mapped.is_some()) {
            // keep the page that was asked for
            c.arg(target);
        }
        let _ = c.spawn();
        return;
    }
    unsafe {
        let a = HSTRING::from(args);
        let t = HSTRING::from(target);
        ShellExecuteW(None, w!("open"), PCWSTR(t.as_ptr()), if args.is_empty() { PCWSTR::null() } else { PCWSTR(a.as_ptr()) }, PCWSTR::null(), SW_SHOWNORMAL);
    }
}

// ---------- animasi ----------

static ANIM: AtomicBool = AtomicBool::new(false);
static INFLIGHT: AtomicBool = AtomicBool::new(false);
static ANIM_THREAD: OnceLock<Thread> = OnceLock::new();

/// Thread yang menunggu vsync (DwmFlush) lalu mengirim satu tick ke thread UI selama ada animasi
pub fn start_anim_thread() {
    let t = std::thread::spawn(|| loop {
        if !ANIM.load(Ordering::Acquire) {
            std::thread::park();
            continue;
        }
        if unsafe { DwmFlush() }.is_err() {
            std::thread::sleep(std::time::Duration::from_millis(7));
        }
        if !INFLIGHT.swap(true, Ordering::AcqRel) {
            post(msg_hwnd(), WM_TICK);
        }
    });
    let _ = ANIM_THREAD.set(t.thread().clone());
}

pub fn animate() {
    if !ANIM.swap(true, Ordering::AcqRel) {
        if let Some(t) = ANIM_THREAD.get() {
            t.unpark();
        }
    }
}

/// Times of every animation step, written to trace.txt when RUSTED_TRACE is set
fn tracing() -> bool {
    static T: OnceLock<bool> = OnceLock::new();
    *T.get_or_init(|| std::env::var_os("RUSTED_TRACE").is_some())
}

thread_local! {
    static TRACE: std::cell::RefCell<(Option<std::time::Instant>, String)> = const { std::cell::RefCell::new((None, String::new())) };
}

pub fn timed<T>(name: &str, f: impl FnOnce() -> T) -> T {
    if !tracing() {
        return f();
    }
    let t = std::time::Instant::now();
    let r = f();
    let ms = t.elapsed().as_secs_f32() * 1000.0;
    if ms > 0.05 {
        TRACE.with(|x| x.borrow_mut().1 += &format!(" {name}={ms:.2}"));
    }
    r
}

/// A new step of the animation begins
pub fn timed_frame() {
    if tracing() {
        TRACE.with(|x| {
            let mut x = x.borrow_mut();
            let now = std::time::Instant::now();
            let ms = x.0.map(|t| (now - t).as_secs_f32() * 1000.0).unwrap_or(0.0);
            x.0 = Some(now);
            x.1 += &format!("\n{ms:.1}");
        });
    }
}

/// Dipanggil di WM_TICK; `more` = masih ada yang bergerak
pub fn tick_done(more: bool) {
    INFLIGHT.store(false, Ordering::Release);
    if !more && tracing() {
        TRACE.with(|x| {
            use std::io::Write;
            let mut x = x.borrow_mut();
            x.0 = None;
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(crate::cfg::dir().join("trace.txt")) {
                let _ = f.write_all(format!("{}\n--", x.1).as_bytes());
            }
            x.1.clear();
        });
    }
    if !more {
        ANIM.store(false, Ordering::Release);
    }
}

// ---------- ikon ----------

pub enum Slot {
    Loading,
    Ready(Arc<Px>),
    Failed,
}

fn icons() -> &'static Mutex<HashMap<String, Slot>> {
    static I: OnceLock<Mutex<HashMap<String, Slot>>> = OnceLock::new();
    I.get_or_init(|| Mutex::new(HashMap::new()))
}

fn loader() -> &'static Mutex<Sender<(String, String, u32)>> {
    static L: OnceLock<Mutex<Sender<(String, String, u32)>>> = OnceLock::new();
    L.get_or_init(|| {
        let (tx, rx) = channel::<(String, String, u32)>();
        std::thread::spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            for (key, path, size) in rx {
                let px = if key.starts_with("t:") { crate::apps::thumb(&path, size) } else { crate::apps::icon(&path, size) };
                icons().lock().unwrap().insert(key, match px {
                    Some(p) => Slot::Ready(Arc::new(p)),
                    None => Slot::Failed,
                });
                post(msg_hwnd(), WM_ICON);
            }
        });
        Mutex::new(tx)
    })
}

/// Ikon untuk `key` (dimuat dari `path` di latar kalau belum ada), sisi terpanjang `size` px
pub fn icon(key: &str, path: &str, size: u32) -> Option<Arc<Px>> {
    let mut map = icons().lock().unwrap();
    match map.get(key) {
        Some(Slot::Ready(p)) => Some(p.clone()),
        Some(_) => None,
        None => {
            map.insert(key.to_string(), Slot::Loading);
            drop(map);
            let _ = loader().lock().unwrap().send((key.to_string(), path.to_string(), size));
            None
        }
    }
}

// ---------- daftar app ----------

fn apps_store() -> &'static Mutex<Arc<Vec<AppEntry>>> {
    static A: OnceLock<Mutex<Arc<Vec<AppEntry>>>> = OnceLock::new();
    A.get_or_init(|| Mutex::new(Arc::new(Vec::new())))
}

pub fn apps() -> Arc<Vec<AppEntry>> {
    apps_store().lock().unwrap().clone()
}

static APPS_BUSY: AtomicBool = AtomicBool::new(false);

/// Muat ulang daftar app di latar (Start menu bisa berubah setelah instal/uninstal)
pub fn reload_apps() {
    if APPS_BUSY.swap(true, Ordering::AcqRel) {
        return;
    }
    std::thread::spawn(|| {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let mut list = crate::apps::list();
        // app Rusted ikut muncul di pencarian dan Dock
        for k in crate::icons::ALL {
            list.push(AppEntry { name: k.name().into(), id: k.aumid(), lower: k.name().to_lowercase() });
        }
        list.sort_by(|a, b| a.lower.cmp(&b.lower));
        if !list.is_empty() {
            *apps_store().lock().unwrap() = Arc::new(list);
        }
        APPS_BUSY.store(false, Ordering::Release);
        post(msg_hwnd(), WM_APPS);
    });
}

/// Nama app dari id AppsFolder
pub fn app_name(id: &str) -> Option<String> {
    let l = id.to_lowercase();
    apps().iter().find(|a| a.id.to_lowercase() == l).map(|a| a.name.clone())
}
