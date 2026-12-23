//! Screen clock: a large clock over every screen when the PC is not used. The first touch hands over
//! to the real lock screen of Windows, which asks for the PIN or password.
use crate::cfg;
use crate::ctx;
use crate::gfx::{Align, Px, Surface};
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;
use windows::core::{w, BOOL};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::WindowsAndMessaging::*;

/// Touching the PC this soon does not lock it
const GRACE: f32 = 5.0;

struct Face {
    hwnd: HWND,
    at: RECT,
    surf: Surface,
    main: bool,
}

struct Saver {
    faces: Vec<Face>,
    pic: Option<Arc<Px>>,
    start: Instant,
    input: u32,
    preview: bool,
    leaving: Option<Instant>,
    minute: i64,
    alpha: f32,
}

thread_local! {
    static SAVER: RefCell<Option<Saver>> = const { RefCell::new(None) };
}
static TOUCHED: AtomicBool = AtomicBool::new(false);

fn last_input() -> u32 {
    let mut i = LASTINPUTINFO { cbSize: 8, dwTime: 0 };
    unsafe {
        let _ = GetLastInputInfo(&mut i);
    }
    i.dwTime
}

/// Seconds since the last key press or mouse movement
fn idle() -> u32 {
    unsafe { windows::Win32::System::SystemInformation::GetTickCount() }.wrapping_sub(last_input()) / 1000
}

/// A video or a presentation keeps the screen on
fn screen_wanted() -> bool {
    use windows::Win32::System::Power::{CallNtPowerInformation, SystemExecutionState};
    let mut s = 0u32;
    let r = unsafe { CallNtPowerInformation(SystemExecutionState, None, 0, Some(&mut s as *mut _ as _), 4) };
    // ES_DISPLAY_REQUIRED
    r.is_ok() && s & 2 != 0
}

/// The lock screen is showing: programs cannot reach it
fn locked() -> bool {
    use windows::Win32::System::StationsAndDesktops::{CloseDesktop, OpenInputDesktop, DESKTOP_CONTROL_FLAGS, DESKTOP_READOBJECTS};
    unsafe {
        match OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS) {
            Ok(d) => {
                let _ = CloseDesktop(d);
                false
            }
            Err(_) => true,
        }
    }
}

/// Called by the shell every few seconds
pub fn check() {
    let min: u32 = cfg::s("saver_after").parse().unwrap_or(0);
    if min == 0 || idle() < min * 60 || screen_wanted() || crate::wins::fullscreen(unsafe { GetForegroundWindow() }) || locked() {
        return;
    }
    if unsafe { FindWindowW(w!("RustedSaver"), None) }.is_ok() {
        return;
    }
    let _ = std::process::Command::new(std::env::current_exe().unwrap_or_default()).arg("saver").spawn();
}

unsafe extern "system" fn keys(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // the key only wakes the screen; no program behind the clock gets it
        if wp.0 as u32 == WM_KEYDOWN || wp.0 as u32 == WM_SYSKEYDOWN {
            TOUCHED.store(true, Ordering::Relaxed);
            return LRESULT(1);
        }
    }
    CallNextHookEx(None, code, wp, lp)
}

unsafe extern "system" fn monitors(_: HMONITOR, _: HDC, r: *mut RECT, l: LPARAM) -> BOOL {
    (*(l.0 as *mut Vec<RECT>)).push(*r);
    TRUE
}

impl Saver {
    fn draw(&mut self) {
        let style = cfg::s("saver_style");
        let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
        let time = if cfg::b("bar_24h") { format!("{}:{:02}", t.wHour, t.wMinute) } else { format!("{}:{:02}", (t.wHour + 11) % 12 + 1, t.wMinute) };
        let date = crate::clock::date_line(&t);
        let bat = crate::sys::battery();
        // moves a little every minute so that nothing burns in
        let m = self.minute as f32;
        let (ox, oy) = ((m * 1.7).sin() * 14.0, (m * 1.1).cos() * 10.0);
        let k = ctx::scale();
        for f in &mut self.faces {
            let (pw, ph) = (f.at.right - f.at.left, f.at.bottom - f.at.top);
            let (w, h) = (pw as f32 / k, ph as f32 / k);
            if f.surf.begin(pw, ph).is_err() {
                continue;
            }
            let s = &mut f.surf;
            s.raw = true;
            s.rrect(0.0, 0.0, w, h, 0.0, (0.0, 0.0, 0.0, 1.0));
            match (&self.pic, style.as_str()) {
                (Some(p), "wallpaper") => {
                    // fills the screen; the middle of the picture stays in the middle
                    let z = (w / p.w as f32).max(h / p.h as f32);
                    let (iw, ih) = (p.w as f32 * z, p.h as f32 * z);
                    s.image("saver", p, (w - iw) / 2.0, (h - ih) / 2.0, iw, ih);
                    s.grad(0.0, 0.0, w, h, 0.0, (0.0, 0.0, 0.0, 0.30), (0.0, 0.0, 0.0, 0.42));
                }
                (_, "color") => {
                    let a = crate::gfx::accent();
                    s.grad(0.0, 0.0, w, h, 0.0, (a.0 * 0.55, a.1 * 0.55, a.2 * 0.6, 1.0), (a.0 * 0.12, a.1 * 0.12, a.2 * 0.18, 1.0));
                }
                _ => {}
            }
            if f.main {
                let big = (h * 0.21).clamp(90.0, 240.0);
                let y = h * 0.14 + oy;
                let white = |a: f32| (1.0, 1.0, 1.0, a);
                s.text(&date, ox, y, w, 34.0, (big * 0.135).max(18.0), 500, white(0.92), Align::C);
                s.text(&time, ox, y + 30.0, w, big * 1.25, big, 600, white(0.96), Align::C);
                let hint = if self.preview { "Move the mouse to close".to_string() } else { "Touch any key to continue".to_string() };
                s.text(&hint, ox, h - 74.0 + oy, w, 24.0, 14.0, 400, white(0.72), Align::C);
                if let Some((p, ac)) = bat {
                    s.text(&format!("{p}%{}", if ac { ", charging" } else { "" }), ox, h - 50.0 + oy, w, 22.0, 13.0, 400, white(0.55), Align::C);
                }
            }
            s.raw = false;
            s.present_faded(f.hwnd, f.at.left, f.at.top, pw, ph, self.alpha);
        }
    }

    /// true = finished
    fn step(&mut self) -> bool {
        if let Some(t) = self.leaving {
            return t.elapsed().as_millis() > 1500;
        }
        let shown = self.start.elapsed().as_secs_f32();
        let now = last_input();
        if self.preview && shown < 0.8 {
            // the click that opened the preview
            self.input = now;
            TOUCHED.store(false, Ordering::Relaxed);
        } else if now != self.input || TOUCHED.load(Ordering::Relaxed) {
            if self.preview || shown < GRACE || !cfg::b("saver_lock") {
                return true;
            }
            // stays in front until the lock screen covers it
            crate::sys::power(crate::sys::Power::Lock);
            self.leaving = Some(Instant::now());
            return false;
        }
        let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
        let minute = t.wDay as i64 * 1440 + t.wHour as i64 * 60 + t.wMinute as i64;
        let a = if cfg::anim("anim_wallpaper") { (shown / 0.6).min(1.0) } else { 1.0 };
        if minute != self.minute {
            self.minute = minute;
            self.alpha = a;
            self.draw();
        } else if a != self.alpha {
            self.alpha = a;
            for f in &self.faces {
                crate::gfx::fade(f.hwnd, a);
            }
        }
        false
    }
}

unsafe extern "system" fn proc_(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match m {
        WM_TIMER => {
            let end = SAVER.with(|s| s.try_borrow_mut().ok().and_then(|mut s| s.as_mut().map(|s| s.step()))).unwrap_or(false);
            if end {
                PostQuitMessage(0);
            } else if SAVER.with(|s| s.try_borrow().ok().and_then(|s| s.as_ref().map(|s| s.alpha >= 1.0))).unwrap_or(false) {
                SetTimer(Some(h), 1, 60, None);
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            SetCursor(None);
            LRESULT(1)
        }
        WM_CLOSE => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(h, m, wp, lp),
    }
}

pub fn main(preview: bool) {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        if FindWindowW(w!("RustedSaver"), None).is_ok() {
            return;
        }
        crate::cfg::init();
        let input = last_input();
        let inst = GetModuleHandleW(None).unwrap_or_default();
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: inst.into(), lpszClassName: w!("RustedSaver"), ..Default::default() });
        let mut all: Vec<RECT> = Vec::new();
        let _ = EnumDisplayMonitors(None, None, Some(monitors), LPARAM(&mut all as *mut _ as isize));
        let main = ctx::screen().0;
        let pic = if cfg::s("saver_style") == "wallpaper" {
            let (w, h) = ((main.right - main.left) as u32, (main.bottom - main.top) as u32);
            crate::desktop::cover(&crate::desktop::picture(), w, h, "fill", [0, 0, 0]).map(|buf| Arc::new(Px { w, h, buf }))
        } else {
            None
        };
        let mut faces = Vec::new();
        for r in all {
            let Ok(hwnd) = CreateWindowExW(WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE, w!("RustedSaver"), w!("Screen Clock"), WS_POPUP, r.left, r.top, r.right - r.left, r.bottom - r.top, None, None, Some(inst.into()), None) else { continue };
            let Ok(surf) = Surface::new(ctx::scale()) else { continue };
            faces.push(Face { hwnd, at: r, surf, main: r == main });
        }
        let Some(first) = faces.first().map(|f| f.hwnd) else { return };
        let windows: Vec<HWND> = faces.iter().map(|f| f.hwnd).collect();
        let mut s = Saver { faces, pic, start: Instant::now(), input, preview, leaving: None, minute: -1, alpha: 0.0 };
        s.step();
        SAVER.with(|c| *c.borrow_mut() = Some(s));
        for h in windows {
            let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
        let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keys), Some(inst.into()), 0);
        SetTimer(Some(first), 1, 15, None);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            DispatchMessageW(&m);
        }
        if let Ok(h) = hook {
            let _ = UnhookWindowsHookEx(h);
        }
        // drawing objects go before the process ends (see appkit::run)
        drop(SAVER.with(|c| c.borrow_mut().take()));
    }
}
