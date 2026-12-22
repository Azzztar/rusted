//! Notifications: Windows keeps every notification, Rusted reads that list, shows its own banner in the
//! corner and lists them in the menu bar. The Windows banner is kept off screen while this works.
use crate::cfg;
use crate::ctx;
use crate::gfx::{alpha, Align, Surface, ACCENT, DIM, FG};
use crate::popup;
use crate::ui;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};
use std::thread::Thread;
use std::time::Instant;
use windows::core::w;
use windows::UI::Notifications::Management::{UserNotificationListener, UserNotificationListenerAccessStatus};
use windows::UI::Notifications::{KnownNotificationBindings, NotificationKinds};
use windows::Win32::Foundation::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// The list changed (wParam 1 = there is something new to show)
pub const WM_NOTE: u32 = WM_APP + 18;

#[derive(Clone, Debug)]
pub struct Note {
    /// 0 for messages made by Rusted itself (alarms, screenshots)
    pub id: u32,
    pub app: String,
    pub aumid: String,
    pub title: String,
    pub body: String,
    /// Windows file time
    pub time: i64,
    /// opened when the banner is clicked, instead of the app
    pub target: String,
}

static LIST: Mutex<Vec<Note>> = Mutex::new(Vec::new());
static NEW: Mutex<Vec<Note>> = Mutex::new(Vec::new());
static OWN: Mutex<Vec<Note>> = Mutex::new(Vec::new());
/// Windows lets Rusted read notifications
static ALLOWED: AtomicBool = AtomicBool::new(false);
static ON: AtomicBool = AtomicBool::new(false);
pub static UNREAD: AtomicU32 = AtomicU32::new(0);
static WORKER: OnceLock<Thread> = OnceLock::new();

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn list() -> Vec<Note> {
    let mut v = lock(&OWN).clone();
    v.extend(lock(&LIST).iter().cloned());
    v.sort_by_key(|n| -n.time);
    v
}

pub fn allowed() -> bool {
    ALLOWED.load(Ordering::Relaxed)
}

/// Focus Assist / Do Not Disturb (0 = off)
fn quiet() -> bool {
    type Query = unsafe extern "system" fn(*const u64, *const core::ffi::c_void, *const core::ffi::c_void, *mut u32, *mut core::ffi::c_void, *mut u32) -> i32;
    unsafe {
        let Ok(nt) = windows::Win32::System::LibraryLoader::GetModuleHandleW(w!("ntdll.dll")) else { return false };
        let Some(f) = windows::Win32::System::LibraryLoader::GetProcAddress(nt, windows::core::s!("NtQueryWnfStateData")) else { return false };
        let f: Query = std::mem::transmute(f);
        let name = 0x0D83063EA3BF1C75u64;
        let (mut stamp, mut v, mut n) = (0u32, 0u32, 4u32);
        f(&name, std::ptr::null(), std::ptr::null(), &mut stamp, &mut v as *mut _ as _, &mut n) >= 0 && n == 4 && v != 0
    }
}

fn filetime_now() -> i64 {
    let f = unsafe { windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() };
    ((f.dwHighDateTime as i64) << 32) | f.dwLowDateTime as i64
}

/// A message from Rusted itself
pub fn own(app: &str, title: &str, body: &str, target: &str) {
    let n = Note { id: 0, app: app.into(), aumid: String::new(), title: title.into(), body: body.into(), time: filetime_now(), target: target.into() };
    {
        let mut o = lock(&OWN);
        o.insert(0, n.clone());
        o.truncate(20);
    }
    lock(&NEW).push(n);
    UNREAD.fetch_add(1, Ordering::Relaxed);
    unsafe {
        let _ = PostMessageW(Some(ctx::msg_hwnd()), WM_NOTE, WPARAM(1), LPARAM(0));
    }
}

fn read(l: &UserNotificationListener) -> windows::core::Result<Vec<Note>> {
    let mut out = Vec::new();
    for n in l.GetNotificationsAsync(NotificationKinds::Toast)?.join()? {
        let mut texts = Vec::new();
        if let Ok(b) = n.Notification().and_then(|x| x.Visual()).and_then(|v| v.GetBinding(&KnownNotificationBindings::ToastGeneric()?)) {
            if let Ok(t) = b.GetTextElements() {
                texts = t.into_iter().filter_map(|t| t.Text().ok()).map(|t| t.to_string()).filter(|t| !t.trim().is_empty()).collect();
            }
        }
        let info = n.AppInfo();
        let app = info.as_ref().ok().and_then(|a| a.DisplayInfo().ok()).and_then(|d| d.DisplayName().ok()).map(|s| s.to_string()).unwrap_or_default();
        let aumid = info.ok().and_then(|a| a.AppUserModelId().ok()).map(|s| s.to_string()).unwrap_or_default();
        let mut t = texts.into_iter();
        out.push(Note {
            id: n.Id()?,
            title: t.next().unwrap_or_else(|| app.clone()),
            body: t.collect::<Vec<_>>().join("\n"),
            app,
            aumid,
            time: n.CreationTime().map(|t| t.UniversalTime).unwrap_or(0),
            target: String::new(),
        });
    }
    Ok(out)
}

/// Turn reading on or off (settings)
pub fn enable(on: bool) {
    ON.store(on, Ordering::Relaxed);
    if !on {
        ALLOWED.store(false, Ordering::Relaxed);
        lock(&LIST).clear();
        return;
    }
    if WORKER.get().is_some() {
        poke();
        return;
    }
    let t = std::thread::spawn(|| {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let mut seen: Option<HashSet<u32>> = None;
        loop {
            if ON.load(Ordering::Relaxed) {
                let l = UserNotificationListener::Current();
                let ok = l.as_ref().ok().and_then(|l| l.GetAccessStatus().ok().map(|s| if s == UserNotificationListenerAccessStatus::Unspecified { l.RequestAccessAsync().and_then(|o| o.join()).unwrap_or(s) } else { s })) == Some(UserNotificationListenerAccessStatus::Allowed);
                if let (true, Ok(l)) = (ok, l) {
                    if let Ok(now) = read(&l) {
                        ALLOWED.store(true, Ordering::Relaxed);
                        let ids: HashSet<u32> = now.iter().map(|n| n.id).collect();
                        let fresh: Vec<Note> = match &seen {
                            Some(s) => now.iter().filter(|n| !s.contains(&n.id)).cloned().collect(),
                            None => Vec::new(),
                        };
                        let changed = seen.as_ref() != Some(&ids);
                        seen = Some(ids);
                        *lock(&LIST) = now;
                        if changed {
                            UNREAD.fetch_add(fresh.len() as u32, Ordering::Relaxed);
                            let show = !fresh.is_empty() && !quiet();
                            if show {
                                lock(&NEW).extend(fresh);
                            }
                            unsafe {
                                let _ = PostMessageW(Some(ctx::msg_hwnd()), WM_NOTE, WPARAM(show as usize), LPARAM(0));
                            }
                        }
                    }
                } else {
                    ALLOWED.store(false, Ordering::Relaxed);
                }
            }
            std::thread::park_timeout(std::time::Duration::from_secs(4));
        }
    });
    let _ = WORKER.set(t.thread().clone());
}

/// Look again right away
pub fn poke() {
    if let Some(t) = WORKER.get() {
        t.unpark();
    }
}

pub fn remove(id: u32, time: i64) {
    if id == 0 {
        lock(&OWN).retain(|n| n.time != time);
        return;
    }
    lock(&LIST).retain(|n| n.id != id);
    std::thread::spawn(move || {
        if let Ok(l) = UserNotificationListener::Current() {
            let _ = l.RemoveNotification(id);
        }
    });
}

pub fn clear() {
    lock(&OWN).clear();
    lock(&LIST).clear();
    std::thread::spawn(|| {
        if let Ok(l) = UserNotificationListener::Current() {
            let _ = l.ClearNotifications();
        }
    });
}

pub fn open(n: &Note) {
    if !n.target.is_empty() {
        ctx::run(&n.target);
    } else if !n.aumid.is_empty() {
        // an open window of that app comes to the front, otherwise the app starts
        match crate::wins::list().into_iter().find(|w| w.aumid.as_deref().map(|a| a.eq_ignore_ascii_case(&n.aumid)).unwrap_or(false)) {
            Some(w) => crate::wins::activate(w.hwnd),
            None => ctx::open(&format!("shell:AppsFolder\\{}", n.aumid)),
        }
    }
}

pub fn ago(time: i64) -> String {
    let s = (filetime_now() - time).max(0) / 10_000_000;
    match s {
        0..=59 => "now".into(),
        60..=3599 => format!("{}m ago", s / 60),
        3600..=86399 => format!("{}h ago", s / 3600),
        _ => format!("{}d ago", s / 86400),
    }
}

/// Icon of the app that sent a notification
pub fn draw_icon(s: &mut Surface, n: &Note, x: f32, y: f32, size: f32) {
    let own = crate::icons::ALL.into_iter().find(|k| k.name() == n.app && n.id == 0).or_else(|| crate::icons::Kind::from_aumid(&n.aumid));
    if let Some(k) = own {
        crate::icons::draw(s, k, x, y, size);
        return;
    }
    let path = format!("shell:AppsFolder\\{}", n.aumid);
    let key = format!("s|{path}");
    match if n.aumid.is_empty() { None } else { ctx::icon(&key, &path, 64) } {
        Some(px) => s.image(&key, &px, x, y, size, size),
        None => crate::gfx::placeholder(s, if n.app.is_empty() { "?" } else { &n.app }, x, y, size),
    }
}

// ---------- banner ----------

const M: f32 = 20.0;
const W: f32 = 344.0;
const HOLD: f32 = 5.5;

pub struct Banner {
    hwnd: HWND,
    surf: Option<Surface>,
    k: f32,
    queue: Vec<Note>,
    note: Option<Note>,
    shown: Instant,
    until: Instant,
    over: bool,
    geom: (i32, i32, i32, i32),
    h: f32,
    slide: f32,
    last: Instant,
    /// sliding out
    out: bool,
}

impl Banner {
    pub fn new(hwnd: HWND) -> Self {
        let n = Instant::now();
        Banner { hwnd, surf: None, k: ctx::scale(), queue: Vec::new(), note: None, shown: n, until: n, over: false, geom: (0, 0, 0, 0), h: 80.0, slide: 0.0, last: n, out: false }
    }

    pub fn fresh(&mut self) {
        let new: Vec<Note> = std::mem::take(&mut *lock(&NEW));
        if !cfg::b("notify_banner") {
            return;
        }
        self.queue.extend(new);
        let n = self.queue.len();
        if n > 5 {
            self.queue.drain(..n - 5);
        }
        if self.note.is_none() {
            self.next();
        }
    }

    fn next(&mut self) {
        if self.queue.is_empty() {
            self.note = None;
            self.surf = None;
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            return;
        }
        let n = self.queue.remove(0);
        self.k = ctx::scale();
        if self.surf.is_none() {
            self.surf = Surface::new(self.k).ok();
        }
        let Some(s) = self.surf.as_mut() else { return };
        let _ = s.begin(8, 8);
        let bh = if n.body.is_empty() { 0.0 } else { s.text_block(&n.body, 0.0, 0.0, W - 78.0, 12.5, 400, FG, false).min(68.0) };
        s.finish();
        self.h = 42.0 + 20.0 + bh + 12.0;
        self.note = Some(n);
        self.shown = Instant::now();
        self.last = Instant::now();
        self.until = Instant::now() + std::time::Duration::from_secs_f32(HOLD);
        self.slide = 0.0;
        self.out = false;
        self.over = false;
        let (mon, _) = ctx::screen();
        let (gw, gh) = (((W + M * 2.0) * self.k) as i32, ((self.h + M * 2.0) * self.k) as i32);
        self.geom = (mon.right - gw + ((M - 12.0) * self.k) as i32, mon.top + ((crate::bar::space() + 10.0 - M) * self.k) as i32, gw, gh);
        self.render();
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            SetTimer(Some(self.hwnd), 1, (HOLD * 1000.0) as u32 + 30, None);
        }
        ctx::animate();
    }

    pub fn release(&mut self) {
        self.surf = None;
    }

    pub fn tick(&mut self) -> bool {
        if self.note.is_none() {
            return false;
        }
        let dt = self.last.elapsed().as_secs_f32().min(0.05);
        self.last = Instant::now();
        let moving = ui::approach(&mut self.slide, if self.out { 0.0 } else { 1.0 }, 11.0, dt);
        if !cfg::anim("anim_banner") {
            self.slide = if self.out { 0.0 } else { 1.0 };
        }
        if self.out && self.slide < 0.02 {
            self.next();
            return self.note.is_some();
        }
        self.render();
        moving
    }

    fn dismiss(&mut self) {
        self.out = true;
        self.last = Instant::now();
        ctx::animate();
    }

    pub fn render(&mut self) {
        let (Some(n), Some(s)) = (self.note.clone(), self.surf.as_mut()) else { return };
        let (gx, gy, gw, gh) = self.geom;
        if s.begin(gw, gh).is_err() {
            return;
        }
        let x = M + (1.0 - self.slide) * (W + 12.0);
        let y = M;
        s.opacity = (self.slide * 2.5).min(1.0);
        popup::backdrop(s, x, y, W, self.h, 18.0);
        draw_icon(s, &n, x + 14.0, y + 14.0, 38.0);
        let tx = x + 64.0;
        s.text(&n.app, tx, y + 10.0, W - 140.0, 16.0, 11.5, 600, DIM, Align::L);
        s.text(&n.title, tx, y + 27.0, W - 78.0, 20.0, 13.5, 600, FG, Align::L);
        if !n.body.is_empty() {
            s.clip(tx, y + 48.0, W - 74.0, self.h - 56.0);
            s.text_block(&n.body, tx, y + 48.0, W - 78.0, 12.5, 400, alpha(FG, 0.85), true);
            s.unclip();
        }
        if self.over {
            s.circle(x + W - 20.0, y + 18.0, 9.0, alpha(FG, 0.16));
            s.glyph('\u{E8BB}', x + W - 29.0, y + 9.0, 18.0, 18.0, 8.0, FG);
        } else {
            s.circle(x + W - 20.0, y + 18.0, 3.0, ACCENT);
        }
        s.opacity = 1.0;
        s.present(self.hwnd, gx, gy, gw, gh);
    }

    pub fn handle(&mut self, m: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        let (x, y) = ((l.0 & 0xffff) as i16 as f32 / self.k - M, ((l.0 >> 16) & 0xffff) as i16 as f32 / self.k - M);
        match m {
            WM_TIMER if w.0 == 1 => {
                unsafe {
                    let _ = KillTimer(Some(self.hwnd), 1);
                }
                if self.over {
                    unsafe { SetTimer(Some(self.hwnd), 1, 1500, None) };
                } else {
                    self.dismiss();
                }
                Some(LRESULT(0))
            }
            WM_MOUSEMOVE => {
                if !self.over {
                    self.over = true;
                    use windows::Win32::UI::Input::KeyboardAndMouse::*;
                    let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
                    unsafe {
                        let _ = TrackMouseEvent(&mut t);
                    }
                    self.render();
                }
                Some(LRESULT(0))
            }
            crate::gfx::WM_MOUSELEAVE => {
                self.over = false;
                self.render();
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                if let Some(n) = self.note.clone().filter(|_| !self.out) {
                    if x < W - 34.0 || y > 32.0 {
                        open(&n);
                        remove(n.id, n.time);
                    }
                    self.dismiss();
                }
                Some(LRESULT(0))
            }
            WM_MOUSEACTIVATE => Some(LRESULT(MA_NOACTIVATE as isize)),
            _ => None,
        }
    }
}
