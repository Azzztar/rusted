//! Panels that drop down from the menu bar: Wi-Fi, Sound, Battery, Calendar and Control Center,
//! and the small display shown by the volume keys. Slow system calls run on worker threads.
use crate::appkit::{self, Hits};
use crate::cfg;
use crate::ctx;
use crate::gfx::{alpha, ease_out, on_accent, rgb, Align, Surface, ACCENT, DIM, FG, WM_MOUSELEAVE};
use crate::notify::{self, Note};
use crate::popup;
use crate::sys;
use crate::system;
use crate::ui::{self, GREEN, RED};
use crate::wlan::{self, Network, Wifi};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Instant;
use windows::Win32::Foundation::*;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Posted to the message window when a worker has new data
pub const WM_PANEL: u32 = WM_APP + 12;
/// Volume key pressed: wParam 0 = mute, 1 = up, 2 = down
pub const WM_VOLKEY: u32 = WM_APP + 13;

const M: f32 = 20.0;
const PAD: f32 = 14.0;
const T_DATA: usize = 1;
const T_HUD: usize = 2;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Page {
    Wifi,
    Sound,
    Battery,
    Calendar,
    Control,
    Notes,
    Snap,
}

#[derive(Default)]
struct Data {
    wifi: Option<Wifi>,
    busy: Option<String>,
    error: Option<String>,
    outputs: Vec<(String, String, bool)>,
    bluetooth: Option<Option<bool>>,
    bright: Option<Option<f32>>,
}

static DATA: Mutex<Data> = Mutex::new(Data { wifi: None, busy: None, error: None, outputs: Vec::new(), bluetooth: None, bright: None });

fn data<R>(f: impl FnOnce(&mut Data) -> R) -> R {
    f(&mut DATA.lock().unwrap_or_else(|e| e.into_inner()))
}

fn work(f: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        f();
        ctx::post(ctx::msg_hwnd(), WM_PANEL);
    });
}

fn load_wifi() {
    static BUSY: AtomicBool = AtomicBool::new(false);
    if BUSY.swap(true, Ordering::AcqRel) {
        return;
    }
    work(|| {
        let w = wlan::read();
        data(|d| d.wifi = Some(w));
        BUSY.store(false, Ordering::Release);
    });
}

// hit ids
const WIFI_SWITCH: u32 = 1;
const WIFI_SETTINGS: u32 = 2;
const JOIN: u32 = 3;
const JOIN_CANCEL: u32 = 4;
const LOCATION: u32 = 5;
const MUTE: u32 = 10;
const VOLUME: u32 = 11;
const SOUND_SETTINGS: u32 = 12;
const POWER_SETTINGS: u32 = 20;
const MODE: u32 = 21; // ..23
const PREV: u32 = 30;
const NEXT: u32 = 31;
const TODAY: u32 = 32;
const TIME_SETTINGS: u32 = 33;
const C_WIFI: u32 = 40;
const C_WIFI_MORE: u32 = 41;
const C_BT: u32 = 42;
const C_DARK: u32 = 43;
const C_LOCK: u32 = 44;
const C_SLEEP: u32 = 45;
const C_SETTINGS: u32 = 46;
const C_SOUND_MORE: u32 = 47;
const C_BATTERY: u32 = 48;
const BRIGHT: u32 = 49;
const N_CLEAR: u32 = 60;
const N_SETTINGS: u32 = 61;
const SNAP: u32 = 70;
const NET: u32 = 100;
const OUT: u32 = 200;
const NOTE: u32 = 1000;
const NOTE_X: u32 = 2000;

/// Window layouts: parts of the work area (x, y, width, height)
const LAYOUTS: [&[(f32, f32, f32, f32)]; 6] = [
    &[(0.0, 0.0, 0.5, 1.0), (0.5, 0.0, 0.5, 1.0)],
    &[(0.0, 0.0, 0.66, 1.0), (0.66, 0.0, 0.34, 1.0)],
    &[(0.0, 0.0, 0.34, 1.0), (0.34, 0.0, 0.33, 1.0), (0.67, 0.0, 0.33, 1.0)],
    &[(0.0, 0.0, 0.5, 1.0), (0.5, 0.0, 0.5, 0.5), (0.5, 0.5, 0.5, 0.5)],
    &[(0.0, 0.0, 0.5, 0.5), (0.5, 0.0, 0.5, 0.5), (0.0, 0.5, 0.5, 0.5), (0.5, 0.5, 0.5, 0.5)],
    &[(0.0, 0.0, 1.0, 1.0), (0.15, 0.1, 0.7, 0.8)],
];

const ROW: f32 = 34.0;
const LINK: f32 = 34.0;

pub struct Panel {
    hwnd: HWND,
    surf: Option<Surface>,
    k: f32,
    page: Option<Page>,
    /// screen x (pixels) of the right edge of the menu bar item, and y below the bar
    anchor: (i32, i32),
    geom: (i32, i32, i32, i32),
    size: (f32, f32),
    shown: Instant,
    closing: Option<Instant>,
    hits: Hits,
    hover: Option<u32>,
    drag: Option<u32>,
    sliders: Vec<(u32, f32, f32)>,
    volume: Option<(f32, bool)>,
    bright: f32,
    dark: bool,
    month: (i32, i32),
    /// secured network waiting for its password
    ask: Option<Network>,
    pass: String,
    mode: usize,
    scroll: usize,
    /// window that a layout applies to
    target: HWND,
    notes: Vec<Note>,
}

/// First weekday (0 = Sunday) and number of days
fn month_info(y: i32, m: i32) -> (i32, i32) {
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let days = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][(m - 1) as usize];
    let t = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let yy = if m < 3 { y - 1 } else { y };
    ((yy + yy / 4 - yy / 100 + yy / 400 + t[(m - 1) as usize] + 1).rem_euclid(7), days)
}

const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

fn vol_glyph(v: Option<(f32, bool)>) -> char {
    match v {
        Some((_, true)) | None => '\u{E74F}',
        Some((v, _)) if v < 0.005 => '\u{E992}',
        Some((v, _)) if v < 0.34 => '\u{E993}',
        Some((v, _)) if v < 0.67 => '\u{E994}',
        _ => '\u{E995}',
    }
}

fn signal_glyph(s: u32) -> char {
    match s {
        0..=25 => '\u{E872}',
        26..=50 => '\u{E873}',
        51..=75 => '\u{E874}',
        _ => '\u{E701}',
    }
}

/// Wide macOS slider: a filled capsule with an icon inside
fn capsule(s: &mut Surface, x: f32, y: f32, w: f32, t: f32, glyph: char) {
    let h = 26.0;
    let t = t.clamp(0.0, 1.0);
    s.rrect(x, y, w, h, h / 2.0, alpha(FG, 0.13));
    let fw = h + (w - h) * t;
    let raw = s.raw;
    s.raw = true;
    s.rrect(x, y, fw, h, h / 2.0, rgb(0xffffff));
    s.rrect_line(x + 0.5, y + 0.5, fw - 1.0, h - 1.0, h / 2.0 - 0.5, (0.0, 0.0, 0.0, 0.12), 1.0);
    s.glyph(glyph, x + 1.0, y, h, h, 12.5, (0.25, 0.25, 0.27, 1.0));
    s.raw = raw;
}

impl Panel {
    pub fn new(hwnd: HWND) -> Self {
        Panel {
            hwnd,
            surf: None,
            k: ctx::scale(),
            page: None,
            anchor: (0, 0),
            geom: (0, 0, 0, 0),
            size: (0.0, 0.0),
            shown: Instant::now(),
            closing: None,
            hits: Hits::default(),
            hover: None,
            drag: None,
            sliders: Vec::new(),
            volume: None,
            bright: 0.5,
            dark: true,
            month: (2026, 1),
            ask: None,
            pass: String::new(),
            mode: 1,
            scroll: 0,
            target: HWND::default(),
            notes: Vec::new(),
        }
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub fn page(&self) -> Option<Page> {
        if self.closing.is_some() {
            None
        } else {
            self.page
        }
    }

    /// Open a page under a menu bar item, or close it when it is already open
    pub fn toggle(&mut self, page: Page, x: i32, y: i32) {
        if self.page() == Some(page) {
            self.hide();
            return;
        }
        let was = self.page().is_some();
        self.k = ctx::scale();
        if self.surf.is_none() {
            self.surf = Surface::new(self.k).ok();
        }
        self.anchor = (x, y);
        self.closing = None;
        if page == Page::Snap {
            let fg = unsafe { GetForegroundWindow() };
            self.target = if crate::wins::is_app_window(fg) { fg } else { HWND::default() };
        }
        self.shown = if was { Instant::now() - std::time::Duration::from_secs(1) } else { Instant::now() };
        self.open_page(page);
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
            crate::wins::activate(self.hwnd);
            let _ = SetFocus(Some(self.hwnd));
            SetTimer(Some(self.hwnd), T_DATA, 3000, None);
        }
        ctx::animate();
    }

    fn open_page(&mut self, page: Page) {
        self.page = Some(page);
        self.hover = None;
        self.drag = None;
        self.ask = None;
        self.pass.clear();
        self.scroll = 0;
        self.volume = sys::volume();
        data(|d| {
            d.error = None;
            d.outputs = sys::outputs();
        });
        match page {
            Page::Wifi => {
                load_wifi();
                std::thread::spawn(wlan::scan);
            }
            Page::Battery => self.mode = system::power_mode(),
            Page::Calendar => {
                let t = unsafe { GetLocalTime() };
                self.month = (t.wYear as i32, t.wMonth as i32);
            }
            Page::Control => {
                self.dark = system::dark_apps();
                load_wifi();
                work(|| {
                    let b = sys::bluetooth();
                    data(|d| d.bluetooth = Some(b));
                });
                work(|| {
                    let b = system::brightness();
                    data(|d| d.bright = Some(b));
                });
            }
            Page::Sound | Page::Snap => {}
            Page::Notes => {
                self.notes = notify::list();
                notify::poke();
                notify::UNREAD.store(0, Ordering::Relaxed);
            }
        }
        if let Some(Some(b)) = data(|d| d.bright) {
            self.bright = b;
        }
        self.place();
        self.render();
    }

    pub fn hide(&mut self) {
        if self.page.is_some() && self.closing.is_none() {
            self.closing = Some(Instant::now());
            ctx::animate();
        }
    }

    fn finish_hide(&mut self) {
        self.page = None;
        self.closing = None;
        self.pass.clear();
        self.ask = None;
        self.surf = None;
        unsafe {
            let _ = KillTimer(Some(self.hwnd), T_DATA);
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    pub fn release(&mut self) {
        self.surf = None;
    }

    pub fn tick(&mut self) -> bool {
        if self.page.is_none() {
            return false;
        }
        if let Some(c) = self.closing {
            if c.elapsed().as_secs_f32() >= cfg::dur_of("anim_panels", 0.13) {
                self.finish_hide();
                return false;
            }
            self.render();
            return true;
        }
        self.render();
        appkit::moving() || self.shown.elapsed().as_secs_f32() < cfg::dur_of("anim_panels", 0.34)
    }

    /// A worker finished
    pub fn data_ready(&mut self) {
        if self.page().is_none() {
            return;
        }
        if self.drag != Some(BRIGHT) {
            if let Some(Some(b)) = data(|d| d.bright) {
                self.bright = b;
            }
        }
        if self.page == Some(Page::Notes) {
            self.notes = notify::list();
        }
        self.place();
        self.render();
    }

    /// Volume changed elsewhere (keys, wheel on the bar)
    pub fn refresh_volume(&mut self) {
        if self.page().is_some() && self.drag.is_none() {
            let v = sys::volume();
            if v != self.volume {
                self.volume = v;
                self.render();
            }
        }
    }

    const NETS: usize = 9;
    const NOTES: usize = 8;

    fn measure(&self) -> (f32, f32) {
        match self.page {
            Some(Page::Wifi) => {
                let h = data(|d| match &d.wifi {
                    _ if self.ask.is_some() => 150.0,
                    None => 40.0,
                    Some(w) if !w.present || !w.on => 40.0,
                    Some(w) if w.blocked => 100.0,
                    Some(w) => 24.0 + w.list.len().clamp(1, Self::NETS) as f32 * ROW,
                } + if d.error.is_some() || d.busy.is_some() { 26.0 } else { 0.0 });
                (300.0, 44.0 + h + 12.0 + LINK)
            }
            Some(Page::Sound) => (300.0, 40.0 + 38.0 + 30.0 + data(|d| d.outputs.len().clamp(1, 8)) as f32 * ROW + 12.0 + LINK),
            Some(Page::Battery) => (300.0, 44.0 + 50.0 + 26.0 + 38.0 + 12.0 + LINK),
            Some(Page::Calendar) => (300.0, 74.0 + 34.0 + 24.0 + 6.0 * 34.0 + 12.0 + LINK),
            Some(Page::Control) => {
                let b = data(|d| d.bright.map(|b| b.is_some()).unwrap_or(true));
                (330.0, 132.0 + 10.0 + 64.0 + if b { 72.0 } else { 0.0 } + 72.0 + if sys::battery().is_some() { 44.0 } else { -10.0 })
            }
            Some(Page::Notes) => (350.0, 44.0 + self.notes.len().clamp(1, Self::NOTES) as f32 * 68.0 + 8.0 + LINK),
            Some(Page::Snap) => (330.0, 44.0 + 2.0 * 74.0 + 4.0),
            None => (0.0, 0.0),
        }
    }

    fn place(&mut self) {
        let (w, h) = self.measure();
        let h = h + PAD * 2.0;
        self.size = (w, h);
        let (mon, _) = ctx::screen();
        let m = (M * self.k) as i32;
        let (pw, ph) = ((w * self.k) as i32, (h * self.k) as i32);
        let edge = (8.0 * self.k) as i32;
        let x = (self.anchor.0 - pw / 2).min(mon.right - pw - edge).max(mon.left + edge);
        let y = self.anchor.1 + (6.0 * self.k) as i32;
        self.geom = (x - m, y - m, pw + m * 2, ph + m * 2);
    }

    pub fn render(&mut self) {
        let Some(page) = self.page else { return };
        let Some(mut surf) = self.surf.take() else { return };
        let (gx, gy, gw, gh) = self.geom;
        if surf.begin(gw, gh).is_ok() {
            let t = match self.closing {
                Some(c) => 1.0 - ease_out(c.elapsed().as_secs_f32() / cfg::dur_of("anim_panels", 0.13).max(0.001)),
                None => ease_out(self.shown.elapsed().as_secs_f32() / cfg::dur_of("anim_panels", 0.34).max(0.001)),
            };
            let s = &mut surf;
            s.opacity = t;
            self.hits.clear();
            self.sliders.clear();
            let y = M;
            let (w, h) = self.size;
            // grows out of its menu bar item
            let grow = match self.closing {
                Some(_) => 0.96 + 0.04 * t,
                None => 0.86 + 0.14 * crate::gfx::spring(self.shown.elapsed().as_secs_f32() / cfg::dur_of("anim_panels", 0.34).max(0.001)),
            };
            s.zoom((self.anchor.0 - gx) as f32 / self.k, M, grow);
            popup::backdrop(s, M, y, w, h, 14.0);
            let (x, y, w) = (M + PAD, y + PAD, w - PAD * 2.0);
            match page {
                Page::Wifi => self.draw_wifi(s, x, y, w),
                Page::Sound => self.draw_sound(s, x, y, w),
                Page::Battery => self.draw_battery(s, x, y, w),
                Page::Calendar => self.draw_calendar(s, x, y, w),
                Page::Control => self.draw_control(s, x, y, w),
                Page::Notes => self.draw_notes(s, x, y, w),
                Page::Snap => self.draw_snap(s, x, y, w),
            }
            s.opacity = 1.0;
            s.shift(0.0, 0.0);
            surf.present(self.hwnd, gx, gy, gw, gh);
        }
        self.surf = Some(surf);
    }

    fn draw_notes(&mut self, s: &mut Surface, x: f32, y: f32, w: f32) {
        s.text("Notifications", x + 4.0, y, w - 90.0, 30.0, 15.0, 700, FG, Align::L);
        if !self.notes.is_empty() {
            appkit::button(s, x + w - 72.0, y + 2.0, 72.0, 26.0, "Clear All", self.hov(N_CLEAR), false, true);
            self.hits.add(N_CLEAR, x + w - 72.0, y + 2.0, 72.0, 26.0);
        }
        let mut ry = y + 40.0;
        self.scroll = self.scroll.min(self.notes.len().saturating_sub(Self::NOTES));
        if self.notes.is_empty() {
            let t = if notify::allowed() || !cfg::b("notify_banner") { "No notifications" } else { "Windows does not allow access to notifications" };
            s.text(t, x, ry, w, 60.0, 13.0, 400, DIM, Align::C);
            ry += 68.0;
        }
        for (i, n) in self.notes.clone().into_iter().enumerate().skip(self.scroll).take(Self::NOTES) {
            let id = NOTE + i as u32;
            let hot = self.hov(id) || self.hov(NOTE_X + i as u32);
            s.rrect(x, ry, w, 62.0, 12.0, alpha(FG, if hot { 0.11 } else { 0.06 }));
            notify::draw_icon(s, &n, x + 10.0, ry + 13.0, 36.0);
            s.text(&n.title, x + 56.0, ry + 8.0, w - 136.0, 20.0, 13.0, 600, FG, Align::L);
            let b = if n.body.is_empty() { n.app.clone() } else { n.body.replace('\n', "  ") };
            s.text(&b, x + 56.0, ry + 28.0, w - 68.0, 22.0, 12.0, 400, DIM, Align::L);
            self.hits.add(id, x, ry, w, 62.0);
            if hot {
                s.glyph('\u{E8BB}', x + w - 28.0, ry + 6.0, 22.0, 22.0, 8.5, if self.hov(NOTE_X + i as u32) { FG } else { DIM });
                self.hits.add(NOTE_X + i as u32, x + w - 32.0, ry + 4.0, 28.0, 26.0);
            } else {
                s.text(&notify::ago(n.time), x + w - 82.0, ry + 8.0, 72.0, 20.0, 11.0, 400, DIM, Align::R);
            }
            ry += 68.0;
        }
        self.link(s, N_SETTINGS, "Notification Settings\u{2026}", x, ry + 8.0, w);
    }

    fn draw_snap(&mut self, s: &mut Surface, x: f32, y: f32, w: f32) {
        s.text("Window Layouts", x + 4.0, y, w, 30.0, 15.0, 700, FG, Align::L);
        let (cw, ch) = ((w - 20.0) / 3.0, 64.0);
        for (i, l) in LAYOUTS.iter().enumerate() {
            let (bx, by) = (x + (i % 3) as f32 * (cw + 10.0), y + 42.0 + (i / 3) as f32 * (ch + 10.0));
            for (j, z) in l.iter().enumerate() {
                let id = SNAP + (i * 5 + j) as u32;
                let (zx, zy, zw, zh) = (bx + z.0 * cw + 1.5, by + z.1 * ch + 1.5, z.2 * cw - 3.0, z.3 * ch - 3.0);
                let hot = self.hov(id);
                s.rrect(zx, zy, zw, zh, 6.0, if hot { ACCENT } else { alpha(FG, 0.16) });
                if !hot {
                    s.rrect_line(zx + 0.5, zy + 0.5, zw - 1.0, zh - 1.0, 5.5, alpha(FG, 0.12), 1.0);
                }
                self.hits.add(id, zx, zy, zw, zh);
            }
        }
    }

    fn hov(&self, id: u32) -> bool {
        self.hover == Some(id)
    }

    /// "… Settings…" row at the bottom of a panel
    fn link(&mut self, s: &mut Surface, id: u32, label: &str, x: f32, y: f32, w: f32) {
        s.line(x, y - 6.0, x + w, y - 6.0, alpha(FG, 0.1), 1.0);
        if self.hov(id) {
            s.rrect(x - 6.0, y, w + 12.0, LINK - 4.0, 7.0, alpha(FG, 0.1));
        }
        s.text(label, x + 2.0, y, w, LINK - 4.0, 13.0, 400, FG, Align::L);
        self.hits.add(id, x - 6.0, y, w + 12.0, LINK - 4.0);
    }

    fn row(&mut self, s: &mut Surface, id: u32, x: f32, y: f32, w: f32) {
        if self.hov(id) {
            s.rrect(x - 6.0, y, w + 12.0, ROW, 8.0, alpha(FG, 0.1));
        }
        self.hits.add(id, x - 6.0, y, w + 12.0, ROW);
    }

    /// Round icon that is filled with the accent color when active
    fn badge(s: &mut Surface, x: f32, y: f32, size: f32, g: char, on: bool) {
        s.circle(x + size / 2.0, y + size / 2.0, size / 2.0, if on { ACCENT } else { alpha(FG, 0.14) });
        s.glyph(g, x, y, size, size, size * 0.48, if on { on_accent() } else { FG });
    }

    fn draw_wifi(&mut self, s: &mut Surface, x: f32, y: f32, w: f32) {
        let (wifi, busy, error) = data(|d| (d.wifi.clone(), d.busy.clone(), d.error.clone()));
        s.text("Wi-Fi", x + 2.0, y, 160.0, 28.0, 14.5, 700, FG, Align::L);
        let on = wifi.as_ref().map(|w| w.on && w.present).unwrap_or(false);
        let present = wifi.as_ref().map(|w| w.present).unwrap_or(false);
        let op = s.opacity;
        if present {
            appkit::switch(s, "panel-wifi", x + w - 40.0, y + 2.0, on, true);
            s.opacity = op;
            self.hits.add(WIFI_SWITCH, x + w - 44.0, y, 48.0, 28.0);
        }
        let mut cy = y + 44.0;
        s.line(x, y + 36.0, x + w, y + 36.0, alpha(FG, 0.1), 1.0);
        if let Some(n) = self.ask.clone() {
            s.text(&format!("Password for \u{201C}{}\u{201D}", n.name), x + 2.0, cy, w - 4.0, 24.0, 13.0, 600, FG, Align::L);
            s.rrect(x, cy + 32.0, w, 34.0, 8.0, alpha(FG, 0.08));
            s.rrect_line(x + 0.75, cy + 32.75, w - 1.5, 32.5, 7.5, ACCENT, 1.5);
            let dots: String = "\u{2022}".repeat(self.pass.chars().count());
            if dots.is_empty() {
                s.text("Password", x + 12.0, cy + 32.0, w - 24.0, 34.0, 13.0, 400, DIM, Align::L);
            } else {
                s.text(&dots, x + 12.0, cy + 32.0, w - 24.0, 34.0, 15.0, 500, FG, Align::L);
            }
            let bw = (w - 8.0) / 2.0;
            let ready = self.pass.chars().count() >= 8;
            appkit::button(s, x, cy + 84.0, bw, 32.0, "Cancel", self.hov(JOIN_CANCEL), false, true);
            appkit::button(s, x + bw + 8.0, cy + 84.0, bw, 32.0, "Join", self.hov(JOIN), true, ready);
            self.hits.add(JOIN_CANCEL, x, cy + 84.0, bw, 32.0);
            if ready {
                self.hits.add(JOIN, x + bw + 8.0, cy + 84.0, bw, 32.0);
            }
            cy += 150.0;
        } else {
            match &wifi {
                None => {
                    s.text("Looking for networks\u{2026}", x + 2.0, cy, w, 30.0, 13.0, 400, DIM, Align::L);
                    cy += 40.0;
                }
                Some(v) if !v.present => {
                    s.text(if sys::online() { "Connected through a cable" } else { "No Wi-Fi adapter was found" }, x + 2.0, cy, w, 30.0, 13.0, 400, DIM, Align::L);
                    cy += 40.0;
                }
                Some(v) if !v.on => {
                    s.text("Wi-Fi is off", x + 2.0, cy, w, 30.0, 13.0, 400, DIM, Align::L);
                    cy += 40.0;
                }
                Some(v) if v.blocked => {
                    s.text_block("Windows shows the network list only when location access is on.", x + 2.0, cy, w - 4.0, 12.5, 400, DIM, true);
                    appkit::button(s, x, cy + 52.0, w, 32.0, "Location Settings", self.hov(LOCATION), false, true);
                    self.hits.add(LOCATION, x, cy + 52.0, w, 32.0);
                    cy += 100.0;
                }
                Some(v) => {
                    s.text("Networks", x + 2.0, cy - 2.0, w, 20.0, 11.5, 600, DIM, Align::L);
                    cy += 24.0;
                    if v.list.is_empty() {
                        s.text("No networks in range", x + 2.0, cy, w, ROW, 13.0, 400, DIM, Align::L);
                        cy += ROW;
                    }
                    let max = v.list.len().saturating_sub(Self::NETS);
                    self.scroll = self.scroll.min(max);
                    for (i, n) in v.list.iter().enumerate().skip(self.scroll).take(Self::NETS) {
                        self.row(s, NET + i as u32, x, cy, w);
                        Self::badge(s, x, cy + 4.0, 26.0, signal_glyph(n.signal), n.connected);
                        s.text(&n.name, x + 36.0, cy, w - 66.0, ROW, 13.0, if n.connected { 600 } else { 400 }, FG, Align::L);
                        if n.secure {
                            s.glyph('\u{E72E}', x + w - 22.0, cy, 20.0, ROW, 11.0, DIM);
                        }
                        cy += ROW;
                    }
                }
            }
        }
        if let Some(b) = busy {
            s.text(&format!("Joining {b}\u{2026}"), x + 2.0, cy, w, 24.0, 12.0, 400, DIM, Align::L);
            cy += 26.0;
        } else if let Some(e) = error {
            s.text(&e, x + 2.0, cy, w, 24.0, 12.0, 400, RED, Align::L);
            cy += 26.0;
        }
        self.link(s, WIFI_SETTINGS, "Network Settings\u{2026}", x, cy + 12.0, w);
    }

    fn slider(&mut self, s: &mut Surface, id: u32, x: f32, y: f32, w: f32, t: f32, g: char) {
        capsule(s, x, y, w, t, g);
        self.sliders.push((id, x, w));
        self.hits.add(id, x, y - 4.0, w, 34.0);
    }

    fn draw_sound(&mut self, s: &mut Surface, x: f32, y: f32, w: f32) {
        s.text("Sound", x + 2.0, y, 160.0, 28.0, 14.5, 700, FG, Align::L);
        let v = self.volume;
        let label = match v {
            Some((_, true)) => "Muted".to_string(),
            Some((v, _)) => format!("{}%", (v * 100.0).round()),
            None => String::new(),
        };
        s.text(&label, x + w - 100.0, y, 98.0, 28.0, 12.5, 500, DIM, Align::R);
        let muted = v.map(|v| v.1).unwrap_or(true);
        self.slider(s, VOLUME, x, y + 40.0, w - 36.0, if muted { 0.0 } else { v.map(|v| v.0).unwrap_or(0.0) }, vol_glyph(v));
        Self::badge(s, x + w - 26.0, y + 40.0, 26.0, '\u{E74F}', muted);
        self.hits.add(MUTE, x + w - 30.0, y + 36.0, 34.0, 34.0);
        let mut cy = y + 78.0;
        s.line(x, cy, x + w, cy, alpha(FG, 0.1), 1.0);
        s.text("Output", x + 2.0, cy + 7.0, w, 20.0, 11.5, 600, DIM, Align::L);
        cy += 30.0;
        let outs = data(|d| d.outputs.clone());
        if outs.is_empty() {
            s.text("No output devices", x + 2.0, cy, w, ROW, 13.0, 400, DIM, Align::L);
            cy += ROW;
        }
        for (i, (_, name, on)) in outs.iter().enumerate().take(8) {
            self.row(s, OUT + i as u32, x, cy, w);
            let l = name.to_lowercase();
            let g = if l.contains("head") || l.contains("ear") || l.contains("buds") { '\u{E7F6}' } else if l.contains("hdmi") || l.contains("display") || l.contains("monitor") { '\u{E7F4}' } else { '\u{E7F5}' };
            Self::badge(s, x, cy + 4.0, 26.0, g, *on);
            s.text(name, x + 36.0, cy, w - 40.0, ROW, 13.0, if *on { 600 } else { 400 }, FG, Align::L);
            cy += ROW;
        }
        self.link(s, SOUND_SETTINGS, "Sound Settings\u{2026}", x, cy + 12.0, w);
    }

    fn draw_battery(&mut self, s: &mut Surface, x: f32, y: f32, w: f32) {
        let b = sys::battery();
        s.text("Battery", x + 2.0, y, 160.0, 28.0, 14.5, 700, FG, Align::L);
        let (pct, plugged) = b.unwrap_or((100, true));
        s.text(&format!("{pct}%"), x + w - 100.0, y, 98.0, 28.0, 14.5, 600, FG, Align::R);
        ui::meter(s, x, y + 38.0, w, 8.0, pct as f32 / 100.0, if pct <= 20 && !plugged { RED } else { GREEN });
        let state = if plugged {
            if pct >= 100 { "Fully charged".to_string() } else { "Power source: Power adapter".to_string() }
        } else {
            match sys::battery_left() {
                Some(t) if t >= 3600 => format!("About {} h {} min remaining", t / 3600, t % 3600 / 60),
                Some(t) => format!("About {} min remaining", t / 60),
                None => "Power source: Battery".to_string(),
            }
        };
        s.text(&state, x + 2.0, y + 54.0, w, 24.0, 12.5, 400, DIM, Align::L);
        let my = y + 94.0;
        s.line(x, my - 8.0, x + w, my - 8.0, alpha(FG, 0.1), 1.0);
        s.text("Power Mode", x + 2.0, my, w, 20.0, 11.5, 600, DIM, Align::L);
        let labels = ["Efficiency", "Balanced", "Performance"];
        let hover = self.hover.filter(|h| (MODE..MODE + 3).contains(h)).map(|h| (h - MODE) as usize);
        appkit::segmented(s, x, my + 26.0, w, &labels, self.mode, hover);
        for i in 0..3 {
            self.hits.add(MODE + i, x + w / 3.0 * i as f32, my + 26.0, w / 3.0, 28.0);
        }
        self.link(s, POWER_SETTINGS, "Battery Settings\u{2026}", x, y + 170.0, w);
    }

    fn draw_calendar(&mut self, s: &mut Surface, x: f32, y: f32, w: f32) {
        let t = unsafe { GetLocalTime() };
        let time = if cfg::b("bar_24h") {
            format!("{:02}:{:02}", t.wHour, t.wMinute)
        } else {
            format!("{}:{:02} {}", if t.wHour % 12 == 0 { 12 } else { t.wHour % 12 }, t.wMinute, if t.wHour < 12 { "AM" } else { "PM" })
        };
        s.text(&time, x + 2.0, y - 2.0, w, 40.0, 30.0, 300, FG, Align::L);
        s.text(&format!("{}, {} {}", DAYS[t.wDayOfWeek as usize % 7], MONTHS[(t.wMonth as usize + 11) % 12], t.wDay), x + 2.0, y + 38.0, w, 22.0, 13.0, 500, DIM, Align::L);
        s.line(x, y + 68.0, x + w, y + 68.0, alpha(FG, 0.1), 1.0);
        let hy = y + 76.0;
        let (yy, mm) = self.month;
        s.text(&format!("{} {}", MONTHS[(mm - 1) as usize], yy), x + 2.0, hy, 190.0, 28.0, 14.0, 700, FG, Align::L);
        for (id, g, bx) in [(PREV, '\u{E76B}', x + w - 84.0), (TODAY, '\u{E915}', x + w - 56.0), (NEXT, '\u{E76C}', x + w - 28.0)] {
            if self.hov(id) {
                s.rrect(bx, hy, 28.0, 28.0, 7.0, alpha(FG, 0.12));
            }
            if id == TODAY {
                s.circle(bx + 14.0, hy + 14.0, 3.0, FG);
            } else {
                s.glyph(g, bx, hy, 28.0, 28.0, 11.0, FG);
            }
            self.hits.add(id, bx, hy, 28.0, 28.0);
        }
        let cw = w / 7.0;
        let gy = hy + 34.0;
        for (i, d) in ["S", "M", "T", "W", "T", "F", "S"].iter().enumerate() {
            s.text(d, x + cw * i as f32, gy, cw, 22.0, 11.5, 600, DIM, Align::C);
        }
        let (first, days) = month_info(yy, mm);
        let before = month_info(if mm == 1 { yy - 1 } else { yy }, if mm == 1 { 12 } else { mm - 1 }).1;
        for c in 0..42 {
            let d = c - first + 1;
            let (cx, cy) = (x + cw * (c % 7) as f32, gy + 24.0 + (c / 7) as f32 * 34.0);
            let today = d == t.wDay as i32 && mm == t.wMonth as i32 && yy == t.wYear as i32;
            if today {
                s.circle(cx + cw / 2.0, cy + 17.0, 15.0, ACCENT);
            }
            let (n, inside) = if d < 1 { (before + d, false) } else if d > days { (d - days, false) } else { (d, true) };
            let ink = if today { on_accent() } else if !inside { alpha(FG, 0.25) } else if c % 7 == 0 || c % 7 == 6 { alpha(FG, 0.6) } else { FG };
            s.text(&n.to_string(), cx, cy, cw, 34.0, 13.0, if today { 700 } else { 400 }, ink, Align::C);
        }
        self.link(s, TIME_SETTINGS, "Date & Time Settings\u{2026}", x, y + 74.0 + 34.0 + 24.0 + 204.0 + 12.0, w);
    }

    fn tile(s: &mut Surface, x: f32, y: f32, w: f32, h: f32) {
        s.rrect(x, y, w, h, 12.0, alpha(FG, 0.07));
        s.rrect_line(x + 0.5, y + 0.5, w - 1.0, h - 1.0, 11.5, alpha(FG, 0.06), 1.0);
    }

    fn draw_control(&mut self, s: &mut Surface, x: f32, y: f32, w: f32) {
        let (wifi, bt, bright) = data(|d| (d.wifi.clone(), d.bluetooth, d.bright));
        let half = (w - 10.0) / 2.0;
        // connections
        Self::tile(s, x, y, half + 24.0, 132.0);
        let cw = half + 24.0;
        let on = wifi.as_ref().map(|w| w.on && w.present).unwrap_or(false);
        let net = wifi.as_ref().and_then(|w| w.list.iter().find(|n| n.connected).map(|n| n.name.clone()));
        let sub = match (&wifi, &net) {
            (_, Some(n)) => n.clone(),
            (Some(w), _) if !w.present => "Not available".into(),
            (Some(_), _) if on => if sys::online() { "Connected".into() } else { "Not connected".into() },
            (Some(_), _) => "Off".into(),
            _ => "\u{2026}".into(),
        };
        let bt_sub = match bt {
            None => "\u{2026}",
            Some(None) => "Not available",
            Some(Some(true)) => "On",
            Some(Some(false)) => "Off",
        };
        for (i, (id, more, g, name, sub, on)) in [
            (C_WIFI, C_WIFI_MORE, '\u{E701}', "Wi-Fi", sub.as_str(), on),
            (C_BT, C_BT, '\u{E702}', "Bluetooth", bt_sub, bt == Some(Some(true))),
        ]
        .into_iter()
        .enumerate()
        {
            let ry = y + 14.0 + i as f32 * 54.0;
            if self.hov(more) && more != id {
                s.rrect(x + 48.0, ry - 3.0, cw - 54.0, 46.0, 8.0, alpha(FG, 0.08));
            }
            Self::badge(s, x + 12.0, ry + 3.0, 34.0, g, on);
            s.text(name, x + 56.0, ry + 1.0, cw - 64.0, 20.0, 13.0, 600, FG, Align::L);
            s.text(sub, x + 56.0, ry + 20.0, cw - 64.0, 18.0, 11.5, 400, DIM, Align::L);
            if more != id {
                self.hits.add(more, x + 48.0, ry - 3.0, cw - 54.0, 46.0);
                self.hits.add(id, x + 8.0, ry - 1.0, 40.0, 42.0);
            } else {
                self.hits.add(id, x + 8.0, ry - 3.0, cw - 14.0, 46.0);
            }
        }
        // dark mode and settings
        let (rx, rw) = (x + cw + 10.0, w - cw - 10.0);
        for (i, (id, g, name, on)) in [(C_DARK, '\u{E708}', "Dark", self.dark), (C_SETTINGS, '\u{E713}', "Settings", false)].into_iter().enumerate() {
            let ry = y + i as f32 * 71.0;
            Self::tile(s, rx, ry, rw, 61.0);
            if self.hov(id) {
                s.rrect(rx, ry, rw, 61.0, 12.0, alpha(FG, 0.06));
            }
            Self::badge(s, rx + 10.0, ry + 14.0, 32.0, g, on);
            s.text(name, rx + 49.0, ry, rw - 52.0, 61.0, 12.5, 600, FG, Align::L);
            self.hits.add(id, rx, ry, rw, 61.0);
        }
        let mut cy = y + 142.0;
        for (i, (id, g, name)) in [(C_LOCK, '\u{E72E}', "Lock Screen"), (C_SLEEP, '\u{E708}', "Sleep")].into_iter().enumerate() {
            let bx = x + i as f32 * (half + 10.0);
            Self::tile(s, bx, cy, half, 54.0);
            if self.hov(id) {
                s.rrect(bx, cy, half, 54.0, 12.0, alpha(FG, 0.06));
            }
            let g = if id == C_SLEEP { '\u{E7E8}' } else { g };
            Self::badge(s, bx + 11.0, cy + 11.0, 32.0, g, false);
            s.text(name, bx + 52.0, cy, half - 56.0, 54.0, 12.5, 600, FG, Align::L);
            self.hits.add(id, bx, cy, half, 54.0);
        }
        cy += 64.0;
        if bright.map(|b| b.is_some()).unwrap_or(true) {
            Self::tile(s, x, cy, w, 62.0);
            s.text("Display", x + 14.0, cy + 6.0, w, 20.0, 12.5, 600, FG, Align::L);
            self.slider(s, BRIGHT, x + 12.0, cy + 28.0, w - 24.0, self.bright, '\u{E706}');
            cy += 72.0;
        }
        Self::tile(s, x, cy, w, 62.0);
        s.text("Sound", x + 14.0, cy + 6.0, w, 20.0, 12.5, 600, FG, Align::L);
        let v = self.volume;
        let t = match v {
            Some((v, false)) => v,
            _ => 0.0,
        };
        self.slider(s, VOLUME, x + 12.0, cy + 28.0, w - 56.0, t, vol_glyph(v));
        Self::badge(s, x + w - 38.0, cy + 28.0, 26.0, '\u{E7F5}', false);
        self.hits.add(C_SOUND_MORE, x + w - 42.0, cy + 24.0, 34.0, 34.0);
        cy += 72.0;
        if let Some((p, plugged)) = sys::battery() {
            Self::tile(s, x, cy, w, 44.0);
            if self.hov(C_BATTERY) {
                s.rrect(x, cy, w, 44.0, 12.0, alpha(FG, 0.06));
            }
            s.text("Battery", x + 14.0, cy, 120.0, 44.0, 12.5, 600, FG, Align::L);
            s.text(&format!("{p}%{}", if plugged { ", plugged in" } else { "" }), x + w - 164.0, cy, 150.0, 44.0, 12.5, 400, DIM, Align::R);
            self.hits.add(C_BATTERY, x, cy, w, 44.0);
        }
    }

    fn slide(&mut self, id: u32, mx: f32, done: bool) {
        let Some(&(_, sx, sw)) = self.sliders.iter().find(|s| s.0 == id) else { return };
        let t = ((mx - sx - 13.0) / (sw - 26.0)).clamp(0.0, 1.0);
        if id == VOLUME {
            sys::set_volume(t);
            self.volume = Some((t, false));
        } else {
            self.bright = t;
            data(|d| d.bright = Some(Some(t)));
            if done {
                std::thread::spawn(move || system::set_brightness(t));
            }
        }
        self.render();
    }

    fn join(&mut self, n: Network, pass: String) {
        if data(|d| d.busy.is_some()) {
            return;
        }
        data(|d| {
            d.busy = Some(n.name.clone());
            d.error = None;
        });
        work(move || {
            let r = wlan::join(&n, &pass);
            let w = wlan::read();
            data(|d| {
                d.busy = None;
                d.error = r.err();
                d.wifi = Some(w);
            });
        });
        self.ask = None;
        self.pass.clear();
        self.place();
        self.render();
    }

    fn set_wifi(&mut self) {
        let on = !data(|d| d.wifi.as_ref().map(|w| w.on).unwrap_or(false));
        data(|d| {
            if let Some(w) = d.wifi.as_mut() {
                w.on = on;
                w.list.clear();
            }
        });
        work(move || {
            let ok = wlan::set_radio(on);
            std::thread::sleep(std::time::Duration::from_millis(if on { 1500 } else { 200 }));
            let w = wlan::read();
            data(|d| {
                d.wifi = Some(w);
                d.error = (!ok).then(|| "Wi-Fi could not be changed.".to_string());
            });
        });
        self.place();
        self.render();
    }

    fn go(&mut self, target: &str) {
        ctx::open_args("rusted:system", target);
        self.hide();
    }

    fn click(&mut self, id: u32) {
        match id {
            WIFI_SWITCH | C_WIFI => self.set_wifi(),
            WIFI_SETTINGS => self.go("network"),
            LOCATION => {
                ctx::open_args("rusted:system", "ms-settings:privacy-location");
                self.hide();
            }
            JOIN => {
                if let Some(n) = self.ask.clone() {
                    let p = std::mem::take(&mut self.pass);
                    self.join(n, p);
                }
            }
            JOIN_CANCEL => {
                self.ask = None;
                self.pass.clear();
                self.place();
                self.render();
            }
            MUTE => {
                sys::toggle_mute();
                self.volume = sys::volume();
                self.render();
            }
            SOUND_SETTINGS => self.go("sound"),
            POWER_SETTINGS => self.go("power"),
            TIME_SETTINGS => self.go("time"),
            MODE..=23 => {
                system::set_power_mode((id - MODE) as usize);
                self.mode = system::power_mode();
                self.render();
            }
            PREV | NEXT => {
                let (y, m) = self.month;
                let n = y * 12 + m - 1 + if id == NEXT { 1 } else { -1 };
                self.month = (n.div_euclid(12), n.rem_euclid(12) + 1);
                self.render();
            }
            TODAY => {
                let t = unsafe { GetLocalTime() };
                self.month = (t.wYear as i32, t.wMonth as i32);
                self.render();
            }
            C_WIFI_MORE => self.open_page(Page::Wifi),
            C_SOUND_MORE => self.open_page(Page::Sound),
            C_BATTERY => self.open_page(Page::Battery),
            C_BT => {
                let on = match data(|d| d.bluetooth) {
                    Some(Some(b)) => !b,
                    _ => return,
                };
                data(|d| d.bluetooth = Some(Some(on)));
                work(move || {
                    sys::set_bluetooth(on);
                    let b = sys::bluetooth();
                    data(|d| d.bluetooth = Some(b));
                });
                self.render();
            }
            C_DARK => {
                self.dark = !self.dark;
                let on = self.dark;
                // telling every window about the change can take a moment
                std::thread::spawn(move || system::set_dark(on));
                self.render();
            }
            C_SETTINGS => {
                ctx::open("rusted:system");
                self.hide();
            }
            N_CLEAR => {
                notify::clear();
                self.notes.clear();
                self.place();
                self.render();
            }
            N_SETTINGS => {
                self.hide();
                ctx::open_args("rusted:settings", "notifications");
            }
            n if (SNAP..NET).contains(&n) => {
                self.hide();
                let (i, j) = (((n - SNAP) / 5) as usize, ((n - SNAP) % 5) as usize);
                if let Some(z) = LAYOUTS.get(i).and_then(|l| l.get(j)) {
                    crate::wins::snap(self.target, *z);
                }
            }
            n if n >= NOTE => {
                let i = ((n - NOTE) % 1000) as usize;
                let Some(note) = self.notes.get(i).cloned() else { return };
                notify::remove(note.id, note.time);
                self.notes.remove(i);
                self.hover = None;
                if n < NOTE_X {
                    self.hide();
                    notify::open(&note);
                } else {
                    self.place();
                    self.render();
                }
            }
            C_LOCK => {
                self.hide();
                sys::power(sys::Power::Lock);
            }
            C_SLEEP => {
                self.hide();
                std::thread::spawn(|| sys::power(sys::Power::Sleep));
            }
            n if (NET..OUT).contains(&n) => {
                let Some(net) = data(|d| d.wifi.as_ref().and_then(|w| w.list.get((n - NET) as usize).cloned())) else { return };
                if net.connected {
                    work(|| {
                        wlan::disconnect();
                        std::thread::sleep(std::time::Duration::from_millis(700));
                        let w = wlan::read();
                        data(|d| d.wifi = Some(w));
                    });
                } else if wlan::enterprise(&net) {
                    // needs a user name or certificate: Windows handles those
                    ui::open_native("ms-settings:network-wifi");
                    self.hide();
                } else if net.secure && net.profile.is_none() {
                    data(|d| d.error = None);
                    self.ask = Some(net);
                    self.pass.clear();
                    self.place();
                    self.render();
                } else {
                    self.join(net, String::new());
                }
            }
            n if n >= OUT => {
                if let Some(o) = data(|d| d.outputs.get((n - OUT) as usize).cloned()) {
                    sys::set_output(&o.0);
                    data(|d| d.outputs = sys::outputs());
                    self.volume = sys::volume();
                    self.render();
                }
            }
            _ => {}
        }
    }

    pub fn handle(&mut self, m: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        let (x, y) = ((l.0 & 0xffff) as i16 as f32 / self.k, ((l.0 >> 16) & 0xffff) as i16 as f32 / self.k);
        match m {
            WM_ACTIVATE => {
                if (w.0 & 0xffff) as u32 == WA_INACTIVE {
                    self.hide();
                }
                Some(LRESULT(0))
            }
            WM_TIMER if w.0 == T_DATA => {
                match self.page() {
                    Some(Page::Wifi) if self.ask.is_none() => load_wifi(),
                    Some(_) => {
                        self.refresh_volume();
                        self.render();
                    }
                    None => {}
                }
                Some(LRESULT(0))
            }
            WM_MOUSEMOVE => {
                if let Some(d) = self.drag {
                    self.slide(d, x, false);
                    return Some(LRESULT(0));
                }
                let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
                unsafe {
                    let _ = TrackMouseEvent(&mut t);
                }
                let h = self.hits.at(x, y);
                if h != self.hover {
                    self.hover = h;
                    self.render();
                }
                Some(LRESULT(0))
            }
            WM_MOUSELEAVE => {
                self.hover = None;
                self.render();
                Some(LRESULT(0))
            }
            WM_LBUTTONDOWN => {
                if let Some(id) = self.hits.at(x, y).filter(|i| *i == VOLUME || *i == BRIGHT) {
                    self.drag = Some(id);
                    unsafe { SetCapture(self.hwnd) };
                    self.slide(id, x, false);
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                if let Some(d) = self.drag.take() {
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    self.slide(d, x, true);
                } else if let Some(id) = self.hits.at(x, y) {
                    self.click(id);
                }
                Some(LRESULT(0))
            }
            WM_MOUSEWHEEL => {
                let d = ((w.0 >> 16) & 0xffff) as i16 as f32 / 120.0;
                match self.page() {
                    Some(Page::Wifi | Page::Notes) => {
                        self.scroll = (self.scroll as i32 - d as i32).max(0) as usize;
                        self.render();
                    }
                    Some(Page::Calendar) => self.click(if d > 0.0 { PREV } else { NEXT }),
                    Some(Page::Sound | Page::Control) => {
                        sys::change_volume(d * 0.04);
                        self.volume = sys::volume();
                        self.render();
                    }
                    _ => {}
                }
                Some(LRESULT(0))
            }
            WM_KEYDOWN => {
                match VIRTUAL_KEY(w.0 as u16) {
                    VK_ESCAPE if self.ask.is_some() => self.click(JOIN_CANCEL),
                    VK_ESCAPE => self.hide(),
                    VK_RETURN if self.ask.is_some() && self.pass.chars().count() >= 8 => self.click(JOIN),
                    VK_LEFT if self.page() == Some(Page::Calendar) => self.click(PREV),
                    VK_RIGHT if self.page() == Some(Page::Calendar) => self.click(NEXT),
                    _ => {}
                }
                Some(LRESULT(0))
            }
            WM_CHAR if self.ask.is_some() => {
                match w.0 as u32 {
                    8 => {
                        self.pass.pop();
                    }
                    c if c >= 32 && c != 127 && self.pass.chars().count() < 63 => {
                        if let Some(c) = char::from_u32(c) {
                            self.pass.push(c);
                        }
                    }
                    _ => {}
                }
                self.render();
                Some(LRESULT(0))
            }
            _ => None,
        }
    }
}

/// Small display in the top right corner while the volume keys are used
pub struct Hud {
    hwnd: HWND,
    surf: Option<Surface>,
    k: f32,
    until: Instant,
    from: Instant,
    on: bool,
    level: f32,
    vol: Option<(f32, bool)>,
    /// brightness is shown instead of the volume
    bright: Option<f32>,
    last: Instant,
}

const HUD_HOLD: f32 = 1.4;

impl Hud {
    pub fn new(hwnd: HWND) -> Self {
        Hud { hwnd, surf: None, k: ctx::scale(), until: Instant::now(), from: Instant::now(), on: false, level: 0.0, vol: None, bright: None, last: Instant::now() }
    }

    pub fn show(&mut self) {
        if self.bright.take().is_some() {
            self.on = false;
        }
        self.vol = sys::volume();
        self.appear();
    }

    pub fn show_bright(&mut self, v: f32) {
        if self.bright.replace(v).is_none() {
            self.on = false;
        }
        self.appear();
    }

    fn appear(&mut self) {
        self.until = Instant::now() + std::time::Duration::from_secs_f32(HUD_HOLD);
        if !self.on {
            self.k = ctx::scale();
            self.surf = Surface::new(self.k).ok();
            self.on = true;
            self.from = Instant::now();
            self.level = self.target();
            self.render();
            unsafe {
                let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            }
        }
        self.last = Instant::now();
        unsafe { SetTimer(Some(self.hwnd), T_HUD, (HUD_HOLD * 1000.0) as u32 + 20, None) };
        ctx::animate();
    }

    fn target(&self) -> f32 {
        if let Some(b) = self.bright {
            return b;
        }
        match self.vol {
            Some((v, false)) => v,
            _ => 0.0,
        }
    }

    pub fn release(&mut self) {
        self.surf = None;
    }

    pub fn tick(&mut self) -> bool {
        if !self.on {
            return false;
        }
        let dt = self.last.elapsed().as_secs_f32().min(0.05);
        self.last = Instant::now();
        let t = self.target();
        let moving = ui::approach(&mut self.level, t, 22.0, dt);
        let past = Instant::now().saturating_duration_since(self.until).as_secs_f32();
        if past > cfg::dur_of("anim_panels", 0.25) {
            self.on = false;
            self.surf = None;
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            return false;
        }
        self.render();
        moving || past > 0.0 || self.from.elapsed().as_secs_f32() < cfg::dur_of("anim_panels", 0.4)
    }

    fn render(&mut self) {
        let (w, h) = (268.0, 66.0);
        let k = self.k;
        let (gw, gh) = (((w + M * 2.0) * k) as i32, ((h + M * 2.0) * k) as i32);
        let (mon, _) = ctx::screen();
        let gx = mon.right - gw + ((M - 12.0) * k) as i32;
        let gy = mon.top + ((crate::bar::space() + 10.0 - M) * k) as i32;
        let past = Instant::now().saturating_duration_since(self.until).as_secs_f32();
        let op = 1.0 - (past / cfg::dur_of("anim_panels", 0.25).max(0.001)).clamp(0.0, 1.0);
        let pop = self.from.elapsed().as_secs_f32() / cfg::dur_of("anim_panels", 0.36).max(0.001);
        let op = op * ease_out(pop * 1.6);
        let (vol, level, hwnd, bright) = (self.vol, self.level, self.hwnd, self.bright);
        let Some(s) = self.surf.as_mut() else { return };
        if s.begin(gw, gh).is_err() {
            return;
        }
        s.opacity = op;
        s.zoom(M + w, M, if past > 0.0 { 0.94 + 0.06 * op } else { 0.88 + 0.12 * crate::gfx::spring(pop) });
        popup::backdrop(s, M, M, w, h, 18.0);
        s.text(if bright.is_some() { "Display" } else { "Sound" }, M + 18.0, M + 8.0, 120.0, 20.0, 12.5, 600, FG, Align::L);
        let label = match vol {
            _ if bright.is_some() => format!("{}%", (bright.unwrap_or(0.0) * 100.0).round()),
            Some((_, true)) | None => "Muted".to_string(),
            Some((v, _)) => format!("{}%", (v * 100.0).round()),
        };
        s.text(&label, M + w - 118.0, M + 8.0, 100.0, 20.0, 12.0, 500, DIM, Align::R);
        s.glyph(if bright.is_some() { '\u{E706}' } else { vol_glyph(vol) }, M + 14.0, M + 30.0, 24.0, 24.0, 14.0, FG);
        let (bx, bw) = (M + 46.0, w - 64.0);
        s.rrect(bx, M + 39.0, bw, 6.0, 3.0, alpha(FG, 0.18));
        if level > 0.003 {
            s.rrect(bx, M + 39.0, (bw * level).max(6.0), 6.0, 3.0, FG);
        }
        s.opacity = 1.0;
        s.shift(0.0, 0.0);
        s.present(hwnd, gx, gy, gw, gh);
    }

    pub fn handle(&mut self, m: u32, w: WPARAM, _l: LPARAM) -> Option<LRESULT> {
        match m {
            WM_TIMER if w.0 == T_HUD => {
                unsafe {
                    let _ = KillTimer(Some(self.hwnd), T_HUD);
                }
                ctx::animate();
                Some(LRESULT(0))
            }
            WM_NCHITTEST => Some(LRESULT(HTTRANSPARENT as isize)),
            WM_MOUSEACTIVATE => Some(LRESULT(MA_NOACTIVATE as isize)),
            _ => None,
        }
    }
}
