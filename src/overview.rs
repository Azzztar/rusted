//! Task View: every open window as a live preview, gliding from its place on screen into a grid, with
//! the virtual desktops on top. The previews are drawn by Windows itself, on a sheet of glass above
//! this window. Titles and backdrop are drawn once and only fade, so a step costs almost nothing.
use crate::cfg;
use crate::ctx;
use crate::gfx::{self, alpha, Align, Surface, ACCENT, FG};
use crate::reg::{self, Root};
use crate::wins::{self, Win};
use std::time::Instant;
use windows::core::BOOL;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

struct Item {
    win: Win,
    name: String,
    icon: String,
    thumb: isize,
    /// where the window is on screen, and its place in the grid (pixels, relative to this window)
    from: (f32, f32, f32, f32),
    to: (f32, f32, f32, f32),
}

pub struct Overview {
    hwnd: HWND,
    /// holds the previews; the mouse goes through it
    glass: HWND,
    /// has to be drawn again when everything has arrived
    stale: bool,
    surf: Option<Surface>,
    k: f32,
    geom: (i32, i32, i32, i32),
    items: Vec<Item>,
    sel: usize,
    hover: Option<usize>,
    over_close: bool,
    shown: Instant,
    closing: Option<(Instant, Option<usize>)>,
    desks: Vec<String>,
    desk: usize,
    desk_hits: Vec<(f32, f32, f32, f32)>,
    desk_hover: Option<usize>,
}

const VD: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\VirtualDesktops";
const CAP: f32 = 34.0;
const TOP: f32 = 84.0;

/// Names of the virtual desktops and which one is in use
fn desktops() -> (Vec<String>, usize) {
    let ids = reg::raw(Root::Cu, VD, "VirtualDesktopIDs").map(|r| r.1).unwrap_or_default();
    let cur = reg::raw(Root::Cu, VD, "CurrentVirtualDesktop").map(|r| r.1).unwrap_or_default();
    let mut names = Vec::new();
    let mut at = 0;
    for (i, id) in ids.chunks_exact(16).enumerate() {
        if id == cur {
            at = i;
        }
        let g = windows::core::GUID { data1: u32::from_le_bytes([id[0], id[1], id[2], id[3]]), data2: u16::from_le_bytes([id[4], id[5]]), data3: u16::from_le_bytes([id[6], id[7]]), data4: [id[8], id[9], id[10], id[11], id[12], id[13], id[14], id[15]] };
        let name = reg::sz(Root::Cu, &format!("{VD}\\Desktops\\{{{g:?}}}"), "Name").filter(|n| !n.is_empty());
        names.push(name.unwrap_or_else(|| format!("Desktop {}", i + 1)));
    }
    if names.is_empty() {
        names.push("Desktop 1".into());
    }
    (names, at)
}

/// Virtual desktops can only be changed through the Windows shortcuts: Win+Ctrl+key
fn shortcut(vk: VIRTUAL_KEY, times: usize) {
    let mk = |k: VIRTUAL_KEY, up: bool| {
        let ext = matches!(k, VK_LEFT | VK_RIGHT | VK_LWIN);
        let mut f = KEYBD_EVENT_FLAGS(0);
        if ext {
            f |= KEYEVENTF_EXTENDEDKEY;
        }
        if up {
            f |= KEYEVENTF_KEYUP;
        }
        INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: k, dwFlags: f, ..Default::default() } } }
    };
    let mut v = vec![mk(VK_LWIN, false), mk(VK_CONTROL, false)];
    for _ in 0..times {
        v.push(mk(vk, false));
        v.push(mk(vk, true));
    }
    v.extend([mk(VK_CONTROL, true), mk(VK_LWIN, true)]);
    unsafe { SendInput(&v, std::mem::size_of::<INPUT>() as i32) };
}

impl Overview {
    pub fn new(hwnd: HWND) -> Self {
        let glass = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP,
                windows::core::w!("RustedGenie"),
                None,
                WS_POPUP,
                0,
                0,
                0,
                0,
                // stays above its owner
                Some(hwnd),
                None,
                None,
                None,
            )
        }
        .unwrap_or(hwnd);
        Overview { hwnd, glass, stale: false, surf: None, k: 1.0, geom: (0, 0, 0, 0), items: Vec::new(), sel: 0, hover: None, over_close: false, shown: Instant::now(), closing: None, desks: Vec::new(), desk: 0, desk_hits: Vec::new(), desk_hover: None }
    }

    pub fn toggle(&mut self) {
        if self.surf.is_some() {
            self.close(None);
        } else {
            self.open();
        }
    }

    fn open(&mut self) {
        self.k = ctx::scale();
        self.surf = Surface::new(self.k).ok();
        let (mon, _) = ctx::screen();
        self.geom = (mon.left, mon.top, mon.right - mon.left, mon.bottom - mon.top);
        (self.desks, self.desk) = desktops();
        self.closing = None;
        self.hover = None;
        self.desk_hover = None;
        self.sel = 0;
        // front window first
        let mut order: Vec<HWND> = Vec::new();
        unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
            (*(l.0 as *mut Vec<HWND>)).push(h);
            TRUE
        }
        unsafe {
            let _ = EnumWindows(Some(cb), LPARAM(&mut order as *mut _ as isize));
        }
        let mut list = wins::list();
        list.sort_by_key(|w| order.iter().position(|h| *h == w.hwnd).unwrap_or(usize::MAX));
        self.items.clear();
        for w in list.into_iter().take(40) {
            let thumb = unsafe { DwmRegisterThumbnail(self.glass, w.hwnd) }.unwrap_or(0);
            let mut r = RECT::default();
            unsafe {
                if IsIconic(w.hwnd).as_bool() {
                    // minimized: grows from the bottom of the screen
                    r = RECT { left: (mon.left + mon.right) / 2 - 80, right: (mon.left + mon.right) / 2 + 80, top: mon.bottom - 90, bottom: mon.bottom };
                } else if DwmGetWindowAttribute(w.hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as _, 16).is_err() {
                    let _ = GetWindowRect(w.hwnd, &mut r);
                }
            }
            let from = ((r.left - mon.left) as f32, (r.top - mon.top) as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32);
            let name = wins::app_name(&w);
            let icon = match &w.aumid {
                Some(a) => format!("shell:AppsFolder\\{a}"),
                None => w.exe.clone(),
            };
            self.items.push(Item { name, icon, thumb, from, to: from, win: w });
        }
        self.layout();
        self.shown = Instant::now();
        ctx::timed("open:draw", || self.render());
        self.place(0.0);
        let (x, y, w, h) = self.geom;
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), x, y, w, h, SWP_SHOWWINDOW);
            let _ = SetWindowPos(self.glass, Some(HWND_TOPMOST), x, y, w, h, SWP_SHOWWINDOW | SWP_NOACTIVATE);
        }
        ctx::timed("open:front", || wins::activate(self.hwnd));
        // the way starts when everything is ready
        self.shown = Instant::now();
        ctx::animate();
    }

    /// Rows of equal height; the height is the largest that fits
    fn layout(&mut self) {
        let k = self.k;
        let (w, h) = (self.geom.2 as f32, self.geom.3 as f32);
        let (pad, gap, cap, top) = (70.0 * k, 28.0 * k, CAP * k, TOP * k);
        let room = (w - pad * 2.0, h - top - 60.0 * k);
        let sizes: Vec<(f32, f32)> = self
            .items
            .iter()
            .map(|i| {
                let mut s = SIZE::default();
                if i.thumb != 0 {
                    s = unsafe { DwmQueryThumbnailSourceSize(i.thumb) }.unwrap_or_default();
                }
                if s.cx < 20 || s.cy < 20 {
                    (640.0, 400.0)
                } else {
                    (s.cx as f32, s.cy as f32)
                }
            })
            .collect();
        let rows_for = |rh: f32| -> Vec<Vec<(usize, f32, f32)>> {
            let mut rows: Vec<Vec<(usize, f32, f32)>> = vec![Vec::new()];
            let mut x = 0.0;
            for (i, (sw, sh)) in sizes.iter().enumerate() {
                let z = (rh / sh).min(1.0).min(room.0 / sw);
                let (tw, th) = (sw * z, sh * z);
                let cw = tw.max(150.0 * k);
                if x > 0.0 && x + cw > room.0 {
                    rows.push(Vec::new());
                    x = 0.0;
                }
                if let Some(r) = rows.last_mut() {
                    r.push((i, tw, th));
                }
                x += cw + gap;
            }
            rows
        };
        let mut rh = room.1 - cap;
        while rh > 60.0 * k && rows_for(rh).len() as f32 * (rh + cap + gap) - gap > room.1 {
            rh *= 0.95;
        }
        // one or two windows should not fill the whole screen
        rh = rh.min(h * 0.62);
        let rows = rows_for(rh);
        let total = rows.len() as f32 * (rh + cap + gap) - gap;
        let mut y = top + (room.1 - total).max(0.0) / 2.0;
        for r in rows {
            let rw: f32 = r.iter().map(|(_, tw, _)| tw.max(150.0 * k)).sum::<f32>() + gap * (r.len().max(1) - 1) as f32;
            let mut x = (w - rw) / 2.0;
            for (i, tw, th) in r {
                let cw = tw.max(150.0 * k);
                self.items[i].to = (x + (cw - tw) / 2.0, y + cap + (rh - th) / 2.0, tw, th);
                x += cw + gap;
            }
            y += rh + cap + gap;
        }
    }

    fn close(&mut self, pick: Option<usize>) {
        if self.surf.is_some() && self.closing.is_none() {
            self.closing = Some((Instant::now(), pick));
            if let Some(i) = pick.and_then(|p| self.items.get(p)) {
                wins::activate_now(i.win.hwnd);
            }
            ctx::animate();
        }
    }

    fn finish(&mut self) {
        for i in self.items.drain(..) {
            if i.thumb != 0 {
                unsafe {
                    let _ = DwmUnregisterThumbnail(i.thumb);
                }
            }
        }
        self.surf = None;
        self.closing = None;
        unsafe {
            let _ = ShowWindow(self.glass, SW_HIDE);
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    pub fn release(&mut self) {
        self.finish();
    }

    fn progress(&self) -> f32 {
        let d = |t: Instant, s: f32| gfx::ease_out(t.elapsed().as_secs_f32() / cfg::dur_of("anim_overview", s).max(0.001));
        match self.closing {
            Some((t, _)) => 1.0 - d(t, 0.24),
            None => d(self.shown, 0.38),
        }
    }

    pub fn tick(&mut self) -> bool {
        if self.surf.is_none() {
            return false;
        }
        if let Some((t, _)) = self.closing {
            if t.elapsed().as_secs_f32() >= cfg::dur_of("anim_overview", 0.24) {
                self.finish();
                return false;
            }
        }
        let t = self.progress();
        gfx::fade(self.hwnd, t);
        self.place(t);
        let moving = self.moving();
        if !moving && self.stale {
            self.render();
        }
        moving
    }

    fn moving(&self) -> bool {
        self.closing.is_some() || self.shown.elapsed().as_secs_f32() < cfg::dur_of("anim_overview", 0.42)
    }

    pub fn icons_changed(&mut self) {
        if self.moving() {
            self.stale = true;
        } else {
            self.render();
        }
    }

    /// Move the previews; `t` = 0 on screen, 1 in the grid
    fn place(&self, t: f32) {
        for it in self.items.iter().filter(|i| i.thumb != 0) {
            let p = |a: f32, b: f32| a + (b - a) * t;
            let r = (p(it.from.0, it.to.0), p(it.from.1, it.to.1), p(it.from.2, it.to.2), p(it.from.3, it.to.3));
            let props = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY,
                rcDestination: RECT { left: r.0.round() as i32, top: r.1.round() as i32, right: (r.0 + r.2).round() as i32, bottom: (r.1 + r.3).round() as i32 },
                opacity: if unsafe { IsIconic(it.win.hwnd) }.as_bool() { (t * 255.0) as u8 } else { 255 },
                fVisible: TRUE,
                ..Default::default()
            };
            unsafe {
                let _ = DwmUpdateThumbnailProperties(it.thumb, &props);
            }
        }
    }

    pub fn render(&mut self) {
        let t = self.progress();
        // the highlight waits until its window has arrived
        let opening = self.closing.is_none() && self.moving();
        self.stale = opening;
        let k = self.k;
        let (gx, gy, gw, gh) = self.geom;
        let Some(s) = self.surf.as_mut() else { return };
        if s.begin(gw, gh).is_err() {
            return;
        }
        let (w, h) = (gw as f32 / k, gh as f32 / k);
        s.raw = true;
        s.rrect(0.0, 0.0, w, h, 0.0, (0.05, 0.05, 0.07, 0.82));
        // desktops
        self.desk_hits.clear();
        let bw = 128.0;
        let n = self.desks.len();
        let mut x = (w - (n as f32 * (bw + 8.0) + 36.0)) / 2.0;
        let white = (1.0, 1.0, 1.0, 1.0);
        for i in 0..=n {
            let cw = if i == n { 36.0 } else { bw };
            let on = i == self.desk && i < n;
            s.rrect(x, 26.0, cw, 36.0, 12.0, (1.0, 1.0, 1.0, if on { 0.26 } else if self.desk_hover == Some(i) { 0.18 } else { 0.09 }));
            if i == n {
                s.glyph('\u{E710}', x, 26.0, cw, 36.0, 13.0, white);
            } else {
                s.text(&self.desks[i], x + 10.0, 26.0, cw - 20.0, 36.0, 13.0, if on { 600 } else { 400 }, white, Align::C);
            }
            self.desk_hits.push((x, 26.0, cw, 36.0));
            x += cw + 8.0;
        }
        if self.items.is_empty() {
            s.text("No open windows", 0.0, h / 2.0 - 20.0, w, 40.0, 20.0, 600, (1.0, 1.0, 1.0, 0.7), Align::C);
        }
        for (i, it) in self.items.iter().enumerate() {
            let r = it.to;
            let (dx, dy, dw, dh) = (r.0 / k, r.1 / k, r.2 / k, r.3 / k);
            let on = !opening && (self.hover == Some(i) || (self.hover.is_none() && self.sel == i));
            s.raw = false;
            if on {
                s.rrect(dx - 7.0, dy - CAP - 1.0, dw + 14.0, dh + CAP + 8.0, 12.0, alpha(ACCENT, 0.9));
            }
            if it.thumb == 0 {
                s.rrect(dx, dy, dw, dh, 8.0, (0.15, 0.15, 0.17, 1.0));
            }
            let title = Some(wins::label(&it.win)).filter(|t| !t.is_empty()).unwrap_or(&it.name);
            let isz = 20.0;
            let ink = if on { gfx::on_accent() } else { white };
            let rusted = it.icon.strip_prefix("shell:AppsFolder\\").and_then(crate::icons::Kind::from_aumid);
            if let Some(kd) = rusted {
                crate::icons::draw(s, kd, dx, dy - 28.0, isz);
            } else {
                let key = format!("w|{}", it.icon);
                match ctx::icon(&key, &it.icon, (84.0 * k) as u32) {
                    Some(px) => s.image(&key, &px, dx, dy - 28.0, isz, isz),
                    None => gfx::placeholder(s, &it.name, dx, dy - 28.0, isz),
                }
            }
            s.raw = true;
            s.text(title, dx + 26.0, dy - 30.0, (dw - 54.0).max(40.0), 24.0, 12.5, 600, ink, Align::L);
            if on && self.hover == Some(i) {
                s.circle(dx + dw - 12.0, dy - 18.0, 10.0, if self.over_close { (1.0, 0.27, 0.23, 1.0) } else { (0.0, 0.0, 0.0, 0.35) });
                s.glyph('\u{E8BB}', dx + dw - 22.0, dy - 28.0, 20.0, 20.0, 8.5, white);
            }
        }
        let _ = FG;
        s.raw = false;
        s.opacity = 1.0;
        s.present_faded(self.hwnd, gx, gy, gw, gh, t);
    }

    fn go(&mut self, i: usize) {
        self.finish();
        let (cur, n) = (self.desk, self.desks.len());
        if i == n {
            shortcut(VK_D, 1);
        } else if i > cur {
            shortcut(VK_RIGHT, i - cur);
        } else if i < cur {
            shortcut(VK_LEFT, cur - i);
        }
    }

    pub fn handle(&mut self, m: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        if self.surf.is_none() {
            return None;
        }
        let (px, py) = ((l.0 & 0xffff) as i16 as f32, ((l.0 >> 16) & 0xffff) as i16 as f32);
        let cap = CAP * self.k;
        let at = self.items.iter().position(|i| px >= i.to.0 && px < i.to.0 + i.to.2 && py >= i.to.1 - cap && py < i.to.1 + i.to.3);
        let (dx, dy) = (px / self.k, py / self.k);
        let desk = self.desk_hits.iter().position(|r| dx >= r.0 && dx < r.0 + r.2 && dy >= r.1 && dy < r.1 + r.3);
        let close = at.map(|i| {
            let t = self.items[i].to;
            px > t.0 + t.2 - 26.0 * self.k && py < t.1
        });
        match m {
            WM_ACTIVATE => {
                if (w.0 & 0xffff) as u32 == WA_INACTIVE {
                    self.close(None);
                }
                Some(LRESULT(0))
            }
            WM_MOUSEMOVE => {
                if at != self.hover || desk != self.desk_hover || close.unwrap_or(false) != self.over_close {
                    self.hover = at;
                    self.desk_hover = desk;
                    self.over_close = close.unwrap_or(false);
                    self.render();
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONUP | WM_MBUTTONUP => {
                match (at, desk) {
                    (_, Some(d)) => self.go(d),
                    (Some(i), _) if close == Some(true) || m == WM_MBUTTONUP => {
                        let it = self.items.remove(i);
                        unsafe {
                            let _ = DwmUnregisterThumbnail(it.thumb);
                        }
                        wins::close(it.win.hwnd);
                        self.hover = None;
                        self.sel = self.sel.min(self.items.len().saturating_sub(1));
                        self.layout();
                        self.place(1.0);
                        self.render();
                    }
                    (Some(i), _) => self.close(Some(i)),
                    _ => self.close(None),
                }
                Some(LRESULT(0))
            }
            WM_KEYDOWN => {
                let n = self.items.len();
                match VIRTUAL_KEY(w.0 as u16) {
                    VK_ESCAPE => self.close(None),
                    VK_RETURN | VK_SPACE if n > 0 => self.close(Some(self.sel)),
                    VK_RIGHT | VK_DOWN | VK_TAB if n > 0 => {
                        self.sel = (self.sel + 1) % n;
                        self.hover = None;
                        self.render();
                    }
                    VK_LEFT | VK_UP if n > 0 => {
                        self.sel = (self.sel + n - 1) % n;
                        self.hover = None;
                        self.render();
                    }
                    _ => {}
                }
                Some(LRESULT(0))
            }
            _ => None,
        }
    }
}
