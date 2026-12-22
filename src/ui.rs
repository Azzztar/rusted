//! Shared look and motion for the Rusted apps: a sidebar whose selection glides between items,
//! pages that fade and rise in, smooth scrolling, hover highlights that fade, cards, search fields,
//! meters and small graphs. Everything is drawn with `Surface`, animated through the vsync tick.
use crate::appkit::{self, Hits, BAR, BG, LINE, SIDEBAR};
use crate::cfg;
use crate::ctx;
use crate::gfx::{alpha, ease_out, Align, Color, Surface, ACCENT, DIM, FG, WM_MOUSELEAVE};
use std::collections::HashMap;
use std::time::Instant;
use windows::Win32::Foundation::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::WindowsAndMessaging::*;

// type scale used by every Rusted app
pub const T_TITLE: f32 = 20.0;
pub const T_BODY: f32 = 13.0;
pub const T_SMALL: f32 = 12.0;

pub const SIDE_W: f32 = 224.0;
pub const NAV_H: f32 = 30.0;

/// Approach `target` from `v` at a frame-rate independent rate; true while still moving
pub fn approach(v: &mut f32, target: f32, rate: f32, dt: f32) -> bool {
    let speed = cfg::anim_speed();
    if speed <= 0.01 {
        *v = target;
        return false;
    }
    let k = 1.0 - (-dt * rate * speed).exp();
    let d = target - *v;
    if d.abs() < 0.002 * (1.0 + target.abs()) {
        *v = target;
        false
    } else {
        *v += d * k;
        true
    }
}

/// Content that is scrolled past its end gives way a little and springs back
pub fn rubber(pull: f32, extra: f32, max: f32) -> f32 {
    if extra == 0.0 || max <= 0.0 || !cfg::anim("anim_scroll") {
        return pull;
    }
    (pull + extra * 0.55).clamp(-80.0, 80.0)
}

pub struct Kit {
    pub hits: Hits,
    pub hover: Option<u32>,
    fades: HashMap<u32, f32>,
    pub scroll: f32,
    pub scroll_to: f32,
    /// how far the content is pulled past its end
    pull: f32,
    pub content_h: f32,
    pub view_h: f32,
    /// sidebar highlight position (animated) and target
    sel_y: f32,
    sel_to: f32,
    sel_init: bool,
    /// page entrance 0..1
    page_at: Instant,
    last: Instant,
    tracking: bool,
    pub mouse: (f32, f32),
    pub down: bool,
}

impl Default for Kit {
    fn default() -> Self {
        Kit {
            hits: Hits::default(),
            hover: None,
            fades: HashMap::new(),
            scroll: 0.0,
            scroll_to: 0.0,
            pull: 0.0,
            content_h: 0.0,
            view_h: 0.0,
            sel_y: 0.0,
            sel_to: 0.0,
            sel_init: false,
            page_at: Instant::now(),
            last: Instant::now(),
            tracking: false,
            mouse: (-1.0, -1.0),
            down: false,
        }
    }
}

impl Kit {
    /// A new page: content fades and rises in, scroll goes back to the top
    pub fn new_page(&mut self) {
        self.page_at = Instant::now();
        self.scroll = 0.0;
        self.scroll_to = 0.0;
        ctx::animate();
    }

    /// Entrance progress of the current page (0..1)
    pub fn page_t(&self) -> f32 {
        let d = cfg::dur_of("anim_pages", 0.3);
        if d <= 0.0 {
            1.0
        } else {
            ease_out(self.page_at.elapsed().as_secs_f32() / d)
        }
    }

    /// Hover highlight strength for a hit id (0..1, fades in and out)
    pub fn fade(&self, id: u32) -> f32 {
        *self.fades.get(&id).unwrap_or(&0.0)
    }

    pub fn tick(&mut self) -> bool {
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f32().min(0.05);
        self.last = now;
        let mut moving = false;
        if let Some(h) = self.hover {
            self.fades.entry(h).or_insert(0.0);
        }
        let hover = self.hover;
        self.fades.retain(|id, v| {
            let t = if Some(*id) == hover { 1.0 } else { 0.0 };
            if approach(v, t, 20.0, dt) {
                moving = true;
            }
            !(t == 0.0 && *v <= 0.001)
        });
        let max = (self.content_h - self.view_h).max(0.0);
        self.scroll_to = self.scroll_to.clamp(0.0, max);
        moving |= approach(&mut self.pull, 0.0, 9.0, dt);
        if cfg::anim("anim_scroll") {
            moving |= approach(&mut self.scroll, self.scroll_to + self.pull, 16.0, dt);
        } else {
            self.scroll = self.scroll_to;
        }
        moving |= approach(&mut self.sel_y, self.sel_to, 18.0, dt);
        moving |= self.page_t() < 1.0;
        moving
    }

    /// Mouse moved: update the hovered id; returns true when the window should be redrawn
    pub fn mouse_move(&mut self, hwnd: HWND, lp: LPARAM) -> bool {
        let (x, y) = appkit::mouse(lp);
        self.mouse = (x, y);
        if !self.tracking {
            let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
            unsafe {
                let _ = TrackMouseEvent(&mut t);
            }
            self.tracking = true;
        }
        let h = self.hits.at(x, y);
        if h != self.hover {
            self.hover = h;
            ctx::animate();
            return true;
        }
        false
    }

    pub fn leave(&mut self) {
        self.tracking = false;
        self.mouse = (-1.0, -1.0);
        if self.hover.take().is_some() {
            ctx::animate();
        }
    }

    pub fn wheel(&mut self, wp: WPARAM) {
        let d = ((wp.0 >> 16) & 0xffff) as i16 as f32 / 120.0;
        let max = (self.content_h - self.view_h).max(0.0);
        let to = self.scroll_to - d * 96.0;
        self.scroll_to = to.clamp(0.0, max);
        self.pull = rubber(self.pull, to - self.scroll_to, max);
        ctx::animate();
    }

    /// Common mouse handling; returns Some for messages it used (click ids come back through `clicked`)
    pub fn common(&mut self, hwnd: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match m {
            WM_MOUSEMOVE => {
                if self.mouse_move(hwnd, lp) {
                    appkit::redraw(hwnd);
                }
                None
            }
            WM_MOUSELEAVE => {
                self.leave();
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_MOUSEWHEEL => {
                self.wheel(wp);
                Some(LRESULT(0))
            }
            _ => None,
        }
    }

    /// Hit id under the pointer at a button-up message
    pub fn clicked(&self, lp: LPARAM) -> Option<u32> {
        let (x, y) = appkit::mouse(lp);
        self.hits.at(x, y)
    }

    /// Sidebar with plain navigation items, under the window buttons.
    /// `gaps` are indexes before which a small space is left. Hit ids are `base + index`.
    pub fn sidebar(&mut self, s: &mut Surface, items: &[(&str, char)], gaps: &[usize], sel: usize, h: f32, base: u32) {
        side(s, SIDE_W, h);
        let list: Vec<(usize, &str, char, u32)> = items.iter().enumerate().map(|(i, x)| (i, x.0, x.1, 0)).collect();
        self.nav(s, &list, gaps, sel, BAR + 4.0, h, base, false);
    }

    /// Navigation items; the selection glides between them. With `tiles` every item has a colored
    /// icon and the selection is filled with the accent color, as in System Settings on a Mac.
    #[allow(clippy::too_many_arguments)]
    pub fn nav(&mut self, s: &mut Surface, items: &[(usize, &str, char, u32)], gaps: &[usize], sel: usize, top: f32, h: f32, base: u32, tiles: bool) {
        let mut y = top;
        let mut ys = Vec::with_capacity(items.len());
        for (n, it) in items.iter().enumerate() {
            if n > 0 && gaps.contains(&it.0) {
                y += 12.0;
            }
            ys.push(y);
            y += NAV_H + 1.0;
        }
        let at = items.iter().position(|i| i.0 == sel);
        if let Some(target) = at.map(|n| ys[n]) {
            if !self.sel_init {
                self.sel_y = target;
                self.sel_init = true;
            }
            if (self.sel_to - target).abs() > 0.1 {
                self.sel_to = target;
                ctx::animate();
            }
            s.rrect(10.0, self.sel_y, SIDE_W - 20.0, NAV_H, 8.0, if tiles { ACCENT } else { alpha(FG, 0.11) });
        }
        for (n, (i, name, g, c)) in items.iter().enumerate() {
            let iy = ys[n];
            let id = base + *i as u32;
            let on = *i == sel;
            let f = self.fade(id);
            if !on && f > 0.0 {
                s.rrect(10.0, iy, SIDE_W - 20.0, NAV_H, 8.0, alpha(FG, 0.05 * f));
            }
            if tiles {
                tile(s, *g, *c, 18.0, iy + (NAV_H - 20.0) / 2.0, 20.0);
            } else {
                s.glyph(*g, 17.0, iy, 22.0, NAV_H, 14.5, ACCENT);
            }
            let ink = if on && tiles { crate::gfx::on_accent() } else { FG };
            s.text(name, 46.0, iy, SIDE_W - 60.0, NAV_H, T_BODY, if on { 500 } else { 400 }, ink, Align::L);
            if iy + NAV_H < h {
                self.hits.add(id, 10.0, iy, SIDE_W - 20.0, NAV_H);
            }
        }
    }

    /// Vertical offset for content during the page entrance
    pub fn rise(&self) -> f32 {
        (1.0 - self.page_t()) * 16.0
    }

    /// Start drawing page content: sets opacity for the entrance
    pub fn content_begin(&self, s: &mut Surface) {
        s.opacity = self.page_t();
    }

    pub fn content_end(&self, s: &mut Surface) {
        s.opacity = 1.0;
    }

    /// Scrollbar on the right edge of a scrolling area
    pub fn scrollbar(&self, s: &mut Surface, x: f32, y: f32, h: f32) {
        let max = (self.content_h - self.view_h).max(0.0);
        if max <= 0.0 {
            return;
        }
        let bh = (h * h / self.content_h).max(30.0);
        let by = y + (h - bh) * (self.scroll / max).clamp(0.0, 1.0);
        s.rrect(x, by, 4.0, bh, 2.0, alpha(FG, 0.22));
    }
}

/// Background of a sidebar over the full height of the window
pub fn side(s: &mut Surface, w: f32, h: f32) {
    s.rrect(0.0, 0.0, w, h, 0.0, SIDEBAR);
    s.line(w - 0.5, 0.0, w - 0.5, h, LINE, 1.0);
}

/// Toolbar from `left` to `right` with a title, and a small second line when `sub` is not empty.
/// Without a sidebar (`left` = 0) the title starts after the window buttons.
pub fn bar(s: &mut Surface, left: f32, right: f32, title: &str, sub: &str) {
    s.rrect(left, 0.0, right - left, BAR, 0.0, BG);
    let x = if left < 1.0 { 90.0 } else { left + 24.0 };
    let w = (right - x - 16.0).max(10.0);
    if sub.is_empty() {
        s.text(title, x, 0.0, w, BAR, 15.5, 700, FG, Align::L);
    } else {
        s.text(title, x, 8.0, w, 20.0, 14.5, 700, FG, Align::L);
        s.text(sub, x, 27.0, w, 16.0, 11.5, 400, DIM, Align::L);
    }
}

/// Thin line under the toolbar, only while content is scrolled under it
pub fn bar_edge(s: &mut Surface, left: f32, right: f32, scroll: f32) {
    let t = (scroll / 12.0).clamp(0.0, 1.0);
    if t > 0.0 {
        s.line(left, BAR - 0.5, right, BAR - 0.5, alpha(FG, 0.1 * t), 1.0);
    }
}

/// Colored rounded icon, as in System Settings
pub fn tile(s: &mut Surface, g: char, c: u32, x: f32, y: f32, size: f32) {
    let c = crate::gfx::rgb(c);
    let raw = s.raw;
    s.raw = true;
    s.grad(x, y, size, size, size * 0.26, (c.0 * 0.85 + 0.15, c.1 * 0.85 + 0.15, c.2 * 0.85 + 0.15, 1.0), (c.0 * 0.86, c.1 * 0.86, c.2 * 0.86, 1.0));
    s.glyph(g, x, y, size, size, (size * 0.58).round(), WHITE);
    s.raw = raw;
}

/// Section label above a group
pub fn section(s: &mut Surface, text: &str, x: f32, y: f32, w: f32) {
    s.text(text, x + 4.0, y, w, 20.0, T_BODY, 600, FG, Align::L);
}

/// Background of a group of rows
pub fn card(s: &mut Surface, x: f32, y: f32, w: f32, h: f32) {
    s.rrect(x, y, w, h, 11.0, alpha(FG, 0.05));
}

/// Selected row of a list and the ink for its text
pub fn selected(s: &mut Surface, x: f32, y: f32, w: f32, h: f32) -> Color {
    s.rrect(x, y, w, h, 7.0, ACCENT);
    crate::gfx::on_accent()
}

/// Hover wash for a row inside a card
pub fn hover_row(s: &mut Surface, x: f32, y: f32, w: f32, h: f32, f: f32) {
    if f > 0.0 {
        s.rrect(x, y, w, h, 8.0, alpha(FG, 0.06 * f));
    }
}

/// Horizontal meter (storage, memory, battery)
pub fn meter(s: &mut Surface, x: f32, y: f32, w: f32, h: f32, t: f32, c: Color) {
    s.rrect(x, y, w, h, h / 2.0, alpha(FG, 0.10));
    let t = t.clamp(0.0, 1.0);
    if t > 0.0 {
        s.rrect(x, y, (w * t).max(h), h, h / 2.0, c);
    }
}

/// Small line graph of values in 0..1 (oldest first), with a soft fill under the line
pub fn graph(s: &mut Surface, values: &[f32], x: f32, y: f32, w: f32, h: f32, c: Color, slots: usize) {
    s.rrect(x, y, w, h, 10.0, alpha(FG, 0.035));
    for i in 1..4 {
        let gy = y + h * i as f32 / 4.0;
        s.line(x + 8.0, gy, x + w - 8.0, gy, alpha(FG, 0.05), 1.0);
    }
    if values.len() < 2 {
        return;
    }
    let slots = slots.max(2);
    let step = w / (slots - 1) as f32;
    let n = values.len().min(slots);
    let vals = &values[values.len() - n..];
    let x0 = x + w - step * (n - 1) as f32;
    let pt = |i: usize| (x0 + step * i as f32, y + h - 2.0 - (h - 6.0) * vals[i].clamp(0.0, 1.0));
    // fill: thin vertical strips under the line
    for i in 0..n - 1 {
        let (ax, ay) = pt(i);
        let (bx, by) = pt(i + 1);
        let top = ay.min(by);
        s.rrect(ax, top, (bx - ax) + 0.6, y + h - top, 0.0, alpha(c, 0.14));
    }
    for i in 0..n - 1 {
        let (ax, ay) = pt(i);
        let (bx, by) = pt(i + 1);
        s.line(ax, ay, bx, by, c, 2.0);
    }
    let (lx, ly) = pt(n - 1);
    s.circle(lx, ly, 3.5, c);
}

/// Single-line text input drawn by the app (search fields)
#[derive(Default)]
pub struct Input {
    pub text: String,
    pub focused: bool,
}

impl Input {
    /// Keyboard for a focused field; true when the text changed
    pub fn key(&mut self, m: u32, wp: WPARAM) -> bool {
        if !self.focused {
            return false;
        }
        match m {
            WM_CHAR => {
                let c = wp.0 as u32;
                match c {
                    8 => {
                        self.text.pop();
                        true
                    }
                    127 => {
                        // Ctrl+Backspace: remove the last word
                        let t = self.text.trim_end().to_string();
                        let cut = t.rfind(' ').map(|i| i + 1).unwrap_or(0);
                        self.text.truncate(cut);
                        true
                    }
                    27 => {
                        let had = !self.text.is_empty();
                        self.text.clear();
                        had
                    }
                    c if c >= 32 => {
                        if let Some(ch) = char::from_u32(c) {
                            self.text.push(ch);
                        }
                        true
                    }
                    _ => false,
                }
            }
            _ => false,
        }
    }

    pub fn draw(&self, s: &mut Surface, x: f32, y: f32, w: f32, h: f32, placeholder: &str, hover: f32) {
        s.rrect(x, y, w, h, h / 2.0, alpha(FG, 0.07 + 0.04 * hover));
        if self.focused {
            s.rrect_line(x + 0.5, y + 0.5, w - 1.0, h - 1.0, h / 2.0 - 0.5, alpha(ACCENT, 0.9), 1.5);
        }
        s.glyph('\u{E721}', x + 8.0, y, 24.0, h, 12.5, DIM);
        if self.text.is_empty() {
            s.text(placeholder, x + 34.0, y, w - 44.0, h, T_BODY - 0.5, 400, alpha(DIM, 0.9), Align::L);
        } else {
            s.text(&self.text, x + 34.0, y, w - 44.0, h, T_BODY - 0.5, 400, FG, Align::L);
        }
        if self.focused {
            let tw = if self.text.is_empty() { 0.0 } else { s.measure(&self.text, T_BODY - 0.5, 400) };
            let blink = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0) / 530) % 2 == 0;
            if blink {
                s.rrect(x + 34.0 + tw.min(w - 50.0) + 1.0, y + h * 0.25, 1.5, h * 0.5, 0.5, ACCENT);
            }
        }
    }
}

#[allow(dead_code)]
/// Pill-shaped tab bar; returns the x positions so the caller can add hit areas
pub fn tabs(s: &mut Surface, kit: &Kit, labels: &[&str], sel: usize, x: f32, y: f32, base: u32) -> Vec<(f32, f32)> {
    let mut out = Vec::new();
    let mut cx = x;
    let h = 30.0;
    for (i, l) in labels.iter().enumerate() {
        let w = s.measure(l, T_BODY - 0.5, 600) + 28.0;
        let id = base + i as u32;
        if i == sel {
            s.rrect(cx, y, w, h, h / 2.0, alpha(FG, 0.14));
        } else {
            let f = kit.fade(id);
            if f > 0.0 {
                s.rrect(cx, y, w, h, h / 2.0, alpha(FG, 0.07 * f));
            }
        }
        s.text(l, cx, y, w, h, T_BODY - 0.5, if i == sel { 600 } else { 500 }, if i == sel { FG } else { DIM }, Align::C);
        out.push((cx, w));
        cx += w + 6.0;
    }
    out
}

/// Format bytes as "1.2 GB"
pub fn bytes(b: u64) -> String {
    let b = b as f64;
    if b >= 1024.0 * 1024.0 * 1024.0 * 1024.0 {
        format!("{:.1} TB", b / 1024f64.powi(4))
    } else if b >= 1024.0 * 1024.0 * 1024.0 {
        format!("{:.1} GB", b / 1024f64.powi(3))
    } else if b >= 1024.0 * 1024.0 {
        format!("{:.1} MB", b / 1024f64.powi(2))
    } else if b >= 1024.0 {
        format!("{:.0} KB", b / 1024.0)
    } else {
        format!("{b:.0} B")
    }
}

/// Mark that the next native Windows app started from Rusted must not be replaced by a Rusted app
/// (for "More in Windows Settings" and similar links)
pub fn allow_native() {
    let _ = std::fs::create_dir_all(cfg::dir());
    let _ = std::fs::write(cfg::dir().join("native.txt"), b"1");
}

/// Open something with Windows itself, skipping the Rusted replacement
pub fn open_native(target: &str) {
    allow_native();
    ctx::open_raw(target);
}

pub const WHITE: Color = crate::gfx::rgb(0xffffff);
pub const GREEN: Color = crate::gfx::rgb(0x30d158);
pub const ORANGE: Color = crate::gfx::rgb(0xff9f0a);
pub const RED: Color = crate::gfx::rgb(0xff453a);
pub const PURPLE: Color = crate::gfx::rgb(0xbf5af2);
pub const TEAL: Color = crate::gfx::rgb(0x64d2ff);
pub const BLUE: Color = crate::gfx::rgb(0x0a84ff);
