//! Windows that flow into the Dock and back. With a picture of the window the graphics card draws the
//! curve (gpu.rs). Without one, live DWM previews cut into strips follow the same curve.
use crate::cfg;
use crate::ctx;
use crate::gpu;
use crate::reg::{self, Root};
use crate::wins;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Instant;
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub type R4 = (f32, f32, f32, f32);

/// Sent by a Rusted app to the shell: minimize this window with the chosen effect
pub const WM_MINIMIZE: u32 = WM_APP + 71;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Side {
    Bottom,
    Left,
    Right,
}

#[derive(Clone, Copy, PartialEq)]
enum Path {
    Genie(Side),
    Scale,
    /// moves aside for Show Desktop
    Aside,
}

struct Job {
    win: HWND,
    path: Path,
    strips: Vec<isize>,
    /// drawn by the graphics card
    gpu: bool,
    src: (i32, i32),
    from: R4,
    to: R4,
    /// true = from the Dock back to its place
    back: bool,
    start: Instant,
    secs: f32,
    /// the window has been given back; keep covering it for a moment
    over: Option<Instant>,
    front: bool,
}

pub struct Genie {
    hwnd: HWND,
    org: (i32, i32),
    shown: bool,
    jobs: Vec<Job>,
    /// last place of every window on screen
    seen: HashMap<isize, RECT>,
    /// pictures of windows: many programs stop drawing as soon as they are minimized
    shots: Vec<Shot>,
    /// windows minimized by Rusted without an effect of their own
    skip: Vec<(isize, Instant)>,
}

struct Shot {
    win: isize,
    /// hidden window that holds the picture for DWM
    host: Option<HWND>,
    /// the picture for the graphics card
    pic: Option<gpu::Shared>,
    at: Instant,
}

thread_local! {
    static G: RefCell<Option<Genie>> = const { RefCell::new(None) };
}

fn g<T>(f: impl FnOnce(&mut Genie) -> T) -> Option<T> {
    G.with(|c| c.try_borrow_mut().ok().and_then(|mut o| o.as_mut().map(f)))
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Place of one strip. `a..b` = its part of the window along the way to the Dock (0..1), `p` = progress.
pub fn strip(side: Side, f: R4, t: R4, a: f32, b: f32, p: f32) -> Option<R4> {
    // work as if the Dock were at the bottom: u runs along the screen edge, v toward it
    let turn = |r: R4| match side {
        Side::Bottom => r,
        Side::Right => (r.1, r.0, r.3, r.2),
        Side::Left => (r.1, -(r.0 + r.2), r.3, r.2),
    };
    let (f, t) = (turn(f), turn(t));
    let far = (t.1 + t.3 * 0.5).max(f.1 + 60.0);
    // first the sides bend toward the icon, then the window slides along the curve
    let bend = smooth(p / 0.45);
    let slide = smooth((p - 0.18) / 0.82) * (far - f.1);
    let v0 = f.1 + f.3 * a + slide;
    let v1 = f.1 + f.3 * b + slide;
    if v0 >= far {
        return None;
    }
    let v1 = v1.min(far);
    let s = smooth(((v0 + v1) / 2.0 - f.1) / (far - f.1)) * bend;
    let u0 = f.0 + (t.0 - f.0) * s;
    let u1 = f.0 + f.2 + (t.0 + t.2 - f.0 - f.2) * s;
    let r = (u0, v0, (u1 - u0).max(1.0), (v1 - v0).max(1.0));
    Some(match side {
        Side::Bottom => r,
        Side::Right => (r.1, r.0, r.3, r.2),
        Side::Left => (-(r.1 + r.3), r.0, r.3, r.2),
    })
}

pub fn bounds(h: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe {
        if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as _, 16).is_err() {
            let _ = GetWindowRect(h, &mut r);
        }
    }
    r
}

fn r4(r: RECT) -> R4 {
    (r.left as f32, r.top as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32)
}

/// Windows' own effect for minimizing, restoring, opening and closing windows. Nothing is saved.
fn windows_effect(on: bool) {
    let mut a = ANIMATIONINFO { cbSize: std::mem::size_of::<ANIMATIONINFO>() as u32, iMinAnimate: on as i32 };
    unsafe {
        let _ = SystemParametersInfoW(SPI_SETANIMATION, a.cbSize, Some(&mut a as *mut _ as _), Default::default());
    }
}

fn users_choice() -> bool {
    reg::sz(Root::Cu, "Control Panel\\Desktop\\WindowMetrics", "MinAnimate").as_deref() != Some("0")
}

/// Windows' effect is off at the moment
static OFF: AtomicBool = AtomicBool::new(false);
/// it stays off because "None" was chosen
static STAY: AtomicBool = AtomicBool::new(false);
thread_local! {
    static QUIET: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Only Rusted's effect is seen for the next moment
fn quiet() {
    QUIET.with(|q| q.set(Some(Instant::now())));
    if !OFF.swap(true, Relaxed) {
        windows_effect(false);
    }
}

/// True while Windows' effect still has to be switched on again
fn quiet_over() -> bool {
    match QUIET.with(|q| q.get()) {
        Some(t) if t.elapsed().as_millis() < 260 => true,
        Some(_) => {
            QUIET.with(|q| q.set(None));
            if !STAY.load(Relaxed) {
                restore_effect();
            }
            false
        }
        None => false,
    }
}

/// Settings changed
pub fn apply() {
    let none = !cfg::b("anim_on") || cfg::s("anim_minimize") == "none";
    STAY.store(none, Relaxed);
    if none {
        windows_effect(false);
        OFF.store(true, Relaxed);
    } else {
        restore_effect();
    }
}

pub fn restore_effect() {
    if OFF.swap(false, Relaxed) {
        windows_effect(users_choice());
    }
}

/// Maximize or restore a window, with or without the smooth effect of Windows
pub fn zoom(h: HWND, max: bool) {
    let plain = !cfg::anim("anim_zoom") && users_choice();
    unsafe {
        if plain {
            windows_effect(false);
        }
        let _ = ShowWindow(h, if max { SW_MAXIMIZE } else { SW_RESTORE });
        if plain {
            windows_effect(true);
        }
    }
}

/// From a Rusted app: let the shell minimize the window, so the effect starts before it is gone
pub fn ask_minimize(h: HWND) {
    unsafe {
        if cfg::anim_speed() > 0.01 && cfg::s("anim_minimize") != "windows" {
            if let Ok(s) = FindWindowW(w!("RustedMsg"), None) {
                if PostMessageW(Some(s), WM_MINIMIZE, WPARAM(h.0 as usize), LPARAM(0)).is_ok() {
                    return;
                }
            }
        }
        let _ = ShowWindow(h, SW_MINIMIZE);
    }
}

pub fn start(hwnd: HWND) {
    unsafe {
        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
    }
    gpu::start(hwnd);
    G.with(|c| *c.borrow_mut() = Some(Genie { hwnd, org: (0, 0), shown: false, jobs: Vec::new(), seen: HashMap::new(), shots: Vec::new(), skip: Vec::new() }));
}

/// The pointer came to the Dock: a window may be called back
pub fn near() {
    if g(|s| s.shots.iter().any(|x| x.pic.is_some())).unwrap_or(false) {
        gpu::warm();
    }
}

pub fn release() {
    g(|s| {
        for j in std::mem::take(&mut s.jobs) {
            s.end(j);
        }
        for x in std::mem::take(&mut s.shots) {
            x.drop();
        }
    });
    gpu::quit();
    G.with(|c| c.borrow_mut().take());
    restore_effect();
}

/// Remember where the window in front is, for when another program minimizes it
pub fn note(h: HWND) {
    g(|s| unsafe {
        if !IsIconic(h).as_bool() && IsWindowVisible(h).as_bool() {
            if s.seen.len() > 200 {
                s.seen.retain(|k, _| IsWindow(Some(HWND(*k as _))).as_bool());
            }
            s.seen.insert(h.0 as isize, bounds(h));
        }
    });
}

/// Is one of Rusted's own minimize effects chosen?
pub fn on() -> bool {
    cfg::anim_speed() > 0.01 && matches!(cfg::s("anim_minimize").as_str(), "genie" | "scale")
}

/// The left button went down: on a minimize button the picture is taken now, while the window still
/// shows its content
pub fn pressed() {
    if !on() {
        return;
    }
    unsafe {
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let h = GetAncestor(WindowFromPoint(p), GA_ROOT);
        if h.is_invalid() || p.y - bounds(h).top > (64.0 * ctx::scale()) as i32 || !wins::is_app_window(h) {
            return;
        }
        if cfg::s("anim_minimize") == "genie" {
            gpu::warm();
        }
        let mut hit = 0usize;
        let at = LPARAM((((p.y as u32) << 16) | (p.x as u32 & 0xffff)) as i32 as isize);
        if SendMessageTimeoutW(h, WM_NCHITTEST, WPARAM(0), at, SMTO_ABORTIFHUNG, 40, Some(&mut hit)).0 != 0 && hit as u32 == HTMINBUTTON {
            g(|s| s.shoot(h, cfg::s("anim_minimize") == "genie"));
        }
    }
}

impl Shot {
    fn drop(self) {
        unsafe {
            if let Some(h) = self.host {
                let _ = DestroyWindow(h);
            }
        }
    }

    /// A picture of the window, for the graphics card or in a window of its own
    fn take(h: HWND, card: bool) -> Option<Shot> {
        let (r, mut full) = (bounds(h), RECT::default());
        unsafe {
            GetWindowRect(h, &mut full).ok()?;
            let (w, ht) = (r.right - r.left, r.bottom - r.top);
            let (fw, fh) = (full.right - full.left, full.bottom - full.top);
            if w < 40 || ht < 30 || IsIconic(h).as_bool() || !(1..=8192).contains(&fw) || !(1..=8192).contains(&fh) {
                return None;
            }
            // Windows enlarges old programs by itself and prints them small; their live picture is right
            if windows::Win32::UI::HiDpi::GetDpiForWindow(h) != (ctx::scale() * 96.0).round() as u32 {
                return None;
            }
            let screen = GetDC(None);
            let dc = CreateCompatibleDC(Some(screen));
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: fw, biHeight: -fh, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let mut made = None;
            if let Ok(b) = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0) {
                let was = SelectObject(dc, b.into());
                // 2 = with the parts drawn by the graphics card
                if windows::Win32::Storage::Xps::PrintWindow(h, dc, windows::Win32::Storage::Xps::PRINT_WINDOW_FLAGS(2)).as_bool() {
                    let (ox, oy) = ((r.left - full.left).max(0), (r.top - full.top).max(0));
                    let px = std::slice::from_raw_parts_mut(bits as *mut u32, (fw * fh) as usize);
                    let round = if IsZoomed(h).as_bool() { 0.0 } else { 8.0 * ctx::scale() };
                    for y in 0..ht.min(fh - oy) {
                        for x in 0..w.min(fw - ox) {
                            let p = &mut px[((y + oy) * fw + x + ox) as usize];
                            *p |= 0xff00_0000;
                            // round corners
                            let (dx, dy) = (round - x.min(w - 1 - x) as f32 - 0.5, round - y.min(ht - 1 - y) as f32 - 0.5);
                            if dx > 0.0 && dy > 0.0 && dx.hypot(dy) > round {
                                *p = 0;
                            }
                        }
                    }
                    if card {
                        let mut out = Vec::with_capacity((w * ht) as usize);
                        for y in 0..ht {
                            let at = ((y + oy).min(fh - 1) * fw + ox) as usize;
                            let n = w.min(fw - ox) as usize;
                            out.extend_from_slice(&px[at..at + n]);
                            out.resize(((y + 1) * w) as usize, 0);
                        }
                        let pic = std::sync::Arc::new(std::sync::Mutex::new(gpu::Pic::new(w as u32, ht as u32, out)));
                        gpu::keep(&pic);
                        SelectObject(dc, was);
                        let _ = DeleteObject(b.into());
                        let _ = DeleteDC(dc);
                        ReleaseDC(None, screen);
                        return Some(Shot { win: h.0 as isize, host: None, pic: Some(pic), at: Instant::now() });
                    }
                    let host = CreateWindowExW(WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT, w!("RustedGenie"), None, WS_POPUP, r.left, r.top, w, ht, None, None, None, None).ok()?;
                    let yes = windows::core::BOOL(1);
                    let _ = DwmSetWindowAttribute(host, DWMWA_CLOAK, &yes as *const _ as _, 4);
                    let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
                    let ok = UpdateLayeredWindow(host, Some(screen), None, Some(&SIZE { cx: w, cy: ht }), Some(dc), Some(&POINT { x: ox, y: oy }), COLORREF(0), Some(&blend), ULW_ALPHA).is_ok();
                    let _ = ShowWindow(host, SW_SHOWNA);
                    if ok {
                        made = Some(Shot { win: h.0 as isize, host: Some(host), pic: None, at: Instant::now() });
                    } else {
                        let _ = DestroyWindow(host);
                    }
                }
                SelectObject(dc, was);
                let _ = DeleteObject(b.into());
            }
            let _ = DeleteDC(dc);
            ReleaseDC(None, screen);
            made
        }
    }
}

fn effect(target: Option<(R4, Side)>) -> Option<(R4, Path)> {
    if cfg::anim_speed() <= 0.01 {
        return None;
    }
    let (r, side) = target?;
    match cfg::s("anim_minimize").as_str() {
        "genie" => Some((r, Path::Genie(side))),
        "scale" => Some((r, Path::Scale)),
        _ => None,
    }
}

fn secs(p: Path) -> f32 {
    cfg::dur(match p {
        Path::Genie(_) => 0.52,
        Path::Scale => 0.3,
        Path::Aside => 0.42,
    })
}

/// Minimize a window into `target` (screen pixels); false when no effect is chosen
pub fn minimize(h: HWND, target: Option<(R4, Side)>) -> bool {
    let Some((to, path)) = effect(target) else { return false };
    let ok = g(|s| {
        ctx::timed("first:shoot", || s.shoot(h, matches!(path, Path::Genie(_))));
        ctx::timed("first:begin", || s.begin(h, path, r4(bounds(h)), to, false, true))
    })
    .unwrap_or(false);
    if ok {
        unsafe {
            // the pictures are on screen before the window goes
            let _ = DwmFlush();
            quiet();
            let _ = ShowWindowAsync(h, SW_MINIMIZE);
        }
    }
    ok
}

/// Another program minimized a window
pub fn minimized(h: HWND, target: Option<(R4, Side)>) {
    let Some((to, path)) = effect(target) else { return };
    g(|s| {
        s.skip.retain(|x| x.1.elapsed().as_secs_f32() < 1.0);
        if s.jobs.iter().any(|j| j.win == h) || s.skip.iter().any(|x| x.0 == h.0 as isize) {
            return;
        }
        let r = match s.seen.get(&(h.0 as isize)) {
            Some(r) => *r,
            None => unsafe {
                let mut p = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
                if GetWindowPlacement(h, &mut p).is_err() {
                    return;
                }
                if p.flags.0 & WPF_RESTORETOMAXIMIZED.0 != 0 { ctx::screen().1 } else { p.rcNormalPosition }
            },
        };
        // only a picture taken at the click is up to date
        s.forget(|x| x.win == h.0 as isize && x.at.elapsed().as_millis() > 1500);
        s.begin(h, path, r4(r), to, false, true);
    });
}

/// Bring a minimized window back out of the Dock; false = the caller restores it itself
pub fn restore(h: HWND, target: Option<(R4, Side)>) -> bool {
    let Some((to, path)) = effect(target) else { return false };
    g(|s| {
        if let Some(i) = s.jobs.iter().position(|j| j.win == h) {
            // clicked again while it was still moving
            let j = s.jobs.remove(i);
            s.end(j);
            return false;
        }
        let Some(r) = s.seen.get(&(h.0 as isize)).copied() else { return false };
        s.begin(h, path, r4(r), to, true, true)
    })
    .unwrap_or(false)
}

/// Show Desktop: windows glide past the nearest side, or come back. `list` = back to front.
pub fn aside(list: &[HWND], back: bool) -> bool {
    if !cfg::anim("anim_desktop") {
        return false;
    }
    let (mon, _) = ctx::screen();
    let any = g(|s| {
        let mut any = false;
        for (i, h) in list.iter().enumerate() {
            let r = if back { s.seen.get(&(h.0 as isize)).copied() } else { Some(bounds(*h)) };
            let Some(r) = r else { continue };
            let top = back && i + 1 == list.len();
            if !back {
                s.seen.insert(h.0 as isize, r);
                s.forget(|x| x.win == h.0 as isize);
            }
            // a window that is fully behind another one does not have to move
            let covered = list[i + 1..].iter().filter_map(|o| if back { s.seen.get(&(o.0 as isize)).copied() } else { Some(bounds(*o)) }).any(|o| o.left <= r.left && o.top <= r.top && o.right >= r.right && o.bottom >= r.bottom);
            if covered {
                if !back {
                    s.skip.push((h.0 as isize, Instant::now()));
                } else {
                    s.jobs.push(Job { win: *h, path: Path::Aside, strips: Vec::new(), gpu: false, src: (0, 0), from: r4(r), to: r4(r), back, start: Instant::now(), secs: secs(Path::Aside), over: None, front: top });
                }
                continue;
            }
            if !back {
                s.shoot(*h, false);
            }
            let f = r4(r);
            let left = f.0 + f.2 / 2.0 < (mon.left + mon.right) as f32 / 2.0;
            let x = if left { mon.left as f32 - f.2 - 40.0 } else { mon.right as f32 + 40.0 };
            any |= s.begin(*h, Path::Aside, f, (x, f.1, f.2, f.3), back, top);
        }
        any
    })
    .unwrap_or(false);
    if any && !back {
        unsafe {
            let _ = DwmFlush();
            quiet();
            for h in list {
                let _ = ShowWindowAsync(*h, SW_MINIMIZE);
            }
        }
    }
    any
}

/// One step; true while a window is on its way
pub fn tick() -> bool {
    let (more, ready) = g(|s| s.step()).unwrap_or((false, Vec::new()));
    // outside of the borrow: activating a window can call back into Rusted
    for (h, front) in ready {
        quiet();
        unsafe {
            if front {
                let _ = ShowWindow(h, SW_RESTORE);
            } else {
                let _ = ShowWindowAsync(h, SW_SHOWNOACTIVATE);
            }
        }
        if front {
            wins::activate_now(h);
        }
    }
    quiet_over() || more
}

impl Genie {
    fn forget(&mut self, which: impl Fn(&Shot) -> bool) {
        let (gone, keep): (Vec<Shot>, Vec<Shot>) = std::mem::take(&mut self.shots).into_iter().partition(|x| which(x));
        self.shots = keep;
        for x in gone {
            x.drop();
        }
    }

    /// Take a picture of a window; a few are kept for the way back
    fn shoot(&mut self, h: HWND, card: bool) {
        if self.shots.iter().any(|x| x.win == h.0 as isize && x.at.elapsed().as_millis() < 400) {
            return;
        }
        self.forget(|x| x.win == h.0 as isize || unsafe { !IsWindow(Some(HWND(x.win as _))).as_bool() });
        if self.shots.len() >= 5 {
            let x = self.shots.remove(0);
            x.drop();
        }
        self.shots.extend(Shot::take(h, card));
    }

    fn begin(&mut self, h: HWND, path: Path, from: R4, to: R4, back: bool, front: bool) -> bool {
        if from.2 < 40.0 || from.3 < 30.0 {
            return false;
        }
        self.show();
        let shot = self.shots.iter().find(|x| x.win == h.0 as isize);
        if let (Path::Genie(side), Some(pic)) = (path, shot.and_then(|x| x.pic.clone())) {
            if gpu::play(h.0 as isize, side, from, to, back, secs(path), pic) {
                self.jobs.push(Job { win: h, path, strips: Vec::new(), gpu: true, src: (0, 0), from, to, back, start: Instant::now(), secs: secs(path), over: None, front });
                ctx::animate();
                return true;
            }
        }
        let mut strips = Vec::new();
        let along = if matches!(path, Path::Genie(Side::Left | Side::Right)) { from.2 } else { from.3 };
        let n = if let Path::Genie(_) = path { ((along / 14.0) as usize).clamp(20, 72) } else { 1 };
        let source = self.shots.iter().find(|x| x.win == h.0 as isize).and_then(|x| x.host).unwrap_or(h);
        for _ in 0..n {
            match unsafe { DwmRegisterThumbnail(self.hwnd, source) } {
                Ok(t) => strips.push(t),
                Err(_) => break,
            }
        }
        let src = strips.first().and_then(|t| unsafe { DwmQueryThumbnailSourceSize(*t) }.ok()).unwrap_or_default();
        let j = Job { win: h, path, strips, gpu: false, src: (src.cx, src.cy), from, to, back, start: Instant::now(), secs: secs(path), over: None, front };
        if j.strips.len() < n || src.cx < 8 || src.cy < 8 {
            self.end(j);
            return false;
        }
        self.draw(&j, if back { 1.0 } else { 0.0 });
        self.jobs.push(j);
        ctx::animate();
        true
    }

    fn show(&mut self) {
        if self.shown {
            return;
        }
        unsafe {
            let (x, y) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
            let (w, h) = (GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN));
            self.org = (x, y);
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
        self.shown = true;
    }

    fn draw(&self, j: &Job, p: f32) {
        let n = j.strips.len() as f32;
        for (i, t) in j.strips.iter().enumerate() {
            let (a, b) = (i as f32 / n, (i + 1) as f32 / n);
            let (sw, sh) = (j.src.0 as f32, j.src.1 as f32);
            let full = RECT { left: 0, top: 0, right: j.src.0, bottom: j.src.1 };
            let mix = |a: f32, b: f32, k: f32| a + (b - a) * k;
            let (at, cut) = match j.path {
                Path::Genie(side) => {
                    let cut = match side {
                        Side::Bottom => RECT { top: (sh * a) as i32, bottom: ((sh * b) as i32).max((sh * a) as i32 + 1), ..full },
                        Side::Right => RECT { left: (sw * a) as i32, right: ((sw * b) as i32).max((sw * a) as i32 + 1), ..full },
                        Side::Left => RECT { left: (sw * (1.0 - b)) as i32, right: ((sw * (1.0 - a)) as i32).max((sw * (1.0 - b)) as i32 + 1), ..full },
                    };
                    (strip(side, j.from, j.to, a, b, p), cut)
                }
                _ => {
                    let k = smooth(p);
                    let mut to = j.to;
                    if j.path == Path::Scale {
                        // keep the shape of the window
                        let z = (j.to.2 / j.from.2).min(j.to.3 / j.from.3);
                        let (w, h) = (j.from.2 * z, j.from.3 * z);
                        to = (j.to.0 + (j.to.2 - w) / 2.0, j.to.1 + (j.to.3 - h) / 2.0, w, h);
                    }
                    (Some((mix(j.from.0, to.0, k), mix(j.from.1, to.1, k), mix(j.from.2, to.2, k), mix(j.from.3, to.3, k))), full)
                }
            };
            let fade = if j.path == Path::Aside { 1.0 } else { 1.0 - ((p - 0.86) / 0.14).clamp(0.0, 1.0) };
            let r = at.unwrap_or_default();
            let (x, y) = (r.0 - self.org.0 as f32, r.1 - self.org.1 as f32);
            // shared edges are rounded the same way, so no gaps open between strips
            let props = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_RECTSOURCE | DWM_TNP_VISIBLE | DWM_TNP_OPACITY,
                rcDestination: RECT { left: x.round() as i32, top: y.round() as i32, right: ((x + r.2).round() as i32).max(x.round() as i32 + 1), bottom: ((y + r.3).round() as i32).max(y.round() as i32 + 1) },
                rcSource: cut,
                opacity: (fade * 255.0) as u8,
                fVisible: at.is_some().into(),
                ..Default::default()
            };
            unsafe {
                let _ = DwmUpdateThumbnailProperties(*t, &props);
            }
        }
    }

    fn end(&mut self, j: Job) {
        if j.gpu {
            gpu::stop(j.win.0 as isize);
        }
        for t in j.strips {
            unsafe {
                let _ = DwmUnregisterThumbnail(t);
            }
        }
        if j.back {
            self.forget(|x| x.win == j.win.0 as isize);
        }
        if self.jobs.is_empty() && self.shown {
            self.shown = false;
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
    }

    fn step(&mut self) -> (bool, Vec<(HWND, bool)>) {
        let mut ready = Vec::new();
        let mut jobs = std::mem::take(&mut self.jobs);
        let mut done = Vec::new();
        let mut i = 0;
        while i < jobs.len() {
            let j = &mut jobs[i];
            let t = if j.secs <= 0.0 { 1.0 } else { (j.start.elapsed().as_secs_f32() / j.secs).min(1.0) };
            let gone = unsafe { !IsWindow(Some(j.win)).as_bool() };
            if gone || (t >= 1.0 && (!j.back || j.over.map(|o| o.elapsed().as_millis() > 170).unwrap_or(false))) {
                done.push(jobs.remove(i));
                continue;
            }
            if t >= 1.0 && j.over.is_none() {
                j.over = Some(Instant::now());
                ready.push((j.win, j.front));
            }
            self.draw(j, if j.back { 1.0 - t } else { t });
            i += 1;
        }
        self.jobs = jobs;
        for j in done {
            self.end(j);
        }
        (!self.jobs.is_empty(), ready)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_start_at_the_window_and_end_in_the_icon() {
        let (f, t) = ((100.0, 80.0, 800.0, 600.0), (900.0, 1000.0, 50.0, 50.0));
        for side in [Side::Bottom, Side::Left, Side::Right] {
            let t = match side {
                Side::Bottom => t,
                Side::Left => (0.0, 500.0, 50.0, 50.0),
                Side::Right => (1870.0, 500.0, 50.0, 50.0),
            };
            let first = strip(side, f, t, 0.0, 0.1, 0.0).unwrap();
            let last = strip(side, f, t, 0.9, 1.0, 0.0).unwrap();
            let (l, r) = (first.0.min(last.0), (first.0 + first.2).max(last.0 + last.2));
            assert!((l - 100.0).abs() < 0.5 && (r - 900.0).abs() < 0.5, "{side:?} {first:?} {last:?}");
            // the far edge has left, everything else is gone into the icon
            assert!(strip(side, f, t, 0.0, 0.1, 1.0).is_none());
            for k in 0..20 {
                if let Some(s) = strip(side, f, t, 0.4, 0.5, k as f32 / 20.0) {
                    assert!(s.2 > 0.0 && s.3 > 0.0);
                }
            }
        }
    }
}
