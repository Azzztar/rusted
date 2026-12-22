//! Clipboard history (Win+V) and the emoji panel (Win+.), one small window with two tabs.
//! The history lives in memory only and skips what programs such as password managers mark as private.
use crate::cfg;
use crate::clip;
use crate::ctx;
use crate::emoji::EMOJI;
use crate::gfx::{self, alpha, ease_out, Align, Px, Surface, ACCENT, DIM, FG};
use crate::popup;
use std::sync::Arc;
use std::time::Instant;
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const M: f32 = 20.0;
const W: f32 = 372.0;
const H: f32 = 430.0;
const TOP: f32 = 96.0;
const CELL: f32 = 42.0;
const COLS: usize = 8;
const KEEP: usize = 40;

#[derive(Clone)]
enum Data {
    Text(String),
    Files(Vec<String>),
    /// CF_DIB block as copied, plus a small picture of it
    Image(Arc<Vec<u8>>, Option<Arc<Px>>, (u32, u32)),
}

#[derive(Clone)]
struct Clip {
    id: u64,
    data: Data,
    pinned: bool,
}

pub struct Palette {
    hwnd: HWND,
    surf: Option<Surface>,
    k: f32,
    tab: usize,
    clips: Vec<Clip>,
    next: u64,
    query: String,
    sel: usize,
    hover: Option<usize>,
    tab_hover: Option<usize>,
    scroll: f32,
    shown: Instant,
    open: bool,
    back: HWND,
    geom: (i32, i32, i32, i32),
    recent: Vec<String>,
    /// our own SetClipboardData must not be added again
    skip: bool,
}

/// Bytes of a clipboard format
unsafe fn block(fmt: u32, max: usize) -> Option<Vec<u8>> {
    let h = HGLOBAL(GetClipboardData(fmt).ok()?.0);
    let n = GlobalSize(h);
    if n == 0 || n > max {
        return None;
    }
    let p = GlobalLock(h) as *const u8;
    if p.is_null() {
        return None;
    }
    let v = std::slice::from_raw_parts(p, n).to_vec();
    let _ = GlobalUnlock(h);
    Some(v)
}

/// Small picture of an uncompressed 24 or 32-bit DIB
fn dib_thumb(b: &[u8]) -> Option<(Px, (u32, u32))> {
    let r = |o: usize| b.get(o..o + 4).map(|x| i32::from_le_bytes([x[0], x[1], x[2], x[3]]));
    let (head, w, h) = (r(0)? as usize, r(4)?, r(8)?);
    let bits = u16::from_le_bytes([*b.get(14)?, *b.get(15)?]) as usize;
    let comp = r(16)?;
    if !(bits == 24 || bits == 32) || !(comp == 0 || comp == 3) || w <= 0 || h == 0 {
        return None;
    }
    let (w, hh) = (w as usize, h.unsigned_abs() as usize);
    let off = head + if comp == 3 && head == 40 { 12 } else { 0 };
    let stride = (w * bits / 8).div_ceil(4) * 4;
    if b.len() < off + stride * hh {
        return None;
    }
    let k = (300.0 / w as f32).min(120.0 / hh as f32).min(1.0);
    let (tw, th) = (((w as f32 * k) as usize).max(1), ((hh as f32 * k) as usize).max(1));
    let mut out = vec![255u8; tw * th * 4];
    for y in 0..th {
        for x in 0..tw {
            // average the source pixels behind each small pixel
            let (x0, x1) = (x * w / tw, ((x + 1) * w / tw).max(x * w / tw + 1));
            let (y0, y1) = (y * hh / th, ((y + 1) * hh / th).max(y * hh / th + 1));
            let (mut s, mut n) = ([0u32; 3], 0u32);
            for sy in (y0..y1).step_by(((y1 - y0) / 4).max(1)) {
                let row = if h > 0 { hh - 1 - sy } else { sy };
                for sx in (x0..x1).step_by(((x1 - x0) / 4).max(1)) {
                    let i = off + row * stride + sx * bits / 8;
                    for c in 0..3 {
                        s[c] += b[i + c] as u32;
                    }
                    n += 1;
                }
            }
            for c in 0..3 {
                out[(y * tw + x) * 4 + c] = (s[c] / n.max(1)) as u8;
            }
        }
    }
    Some((Px { w: tw as u32, h: th as u32, buf: out }, (w as u32, hh as u32)))
}

fn key(vk: VIRTUAL_KEY, up: bool) -> INPUT {
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, ..Default::default() } } }
}

fn send(v: &[INPUT]) {
    unsafe { SendInput(v, std::mem::size_of::<INPUT>() as i32) };
}

impl Palette {
    pub fn new(hwnd: HWND) -> Self {
        Palette { hwnd, surf: None, k: 1.0, tab: 0, clips: Vec::new(), next: 1, query: String::new(), sel: 0, hover: None, tab_hover: None, scroll: 0.0, shown: Instant::now(), open: false, back: HWND::default(), geom: (0, 0, 0, 0), recent: Vec::new(), skip: false }
    }

    /// The clipboard changed
    pub fn copied(&mut self) {
        if !cfg::b("clipboard_history") {
            self.clips.clear();
            return;
        }
        if std::mem::take(&mut self.skip) {
            return;
        }
        let data = unsafe {
            if OpenClipboard(Some(self.hwnd)).is_err() {
                return;
            }
            let private = IsClipboardFormatAvailable(RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing"))).is_ok()
                || IsClipboardFormatAvailable(RegisterClipboardFormatW(w!("Clipboard Viewer Ignore"))).is_ok()
                || block(RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory")), 64).map(|b| b.iter().take(4).all(|x| *x == 0)).unwrap_or(false);
            let d = if private {
                None
            } else if IsClipboardFormatAvailable(15).is_ok() {
                // files
                let _ = CloseClipboard();
                let f = clip::get_files(self.hwnd).map(|f| Data::Files(f.0));
                let _ = OpenClipboard(Some(self.hwnd));
                f
            } else if let Some(b) = block(13, 2_000_000) {
                let u: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
                Some(Data::Text(String::from_utf16_lossy(&u))).filter(|t| !matches!(t, Data::Text(t) if t.trim().is_empty()))
            } else {
                block(8, 40_000_000).map(|b| {
                    let t = dib_thumb(&b);
                    let size = t.as_ref().map(|t| t.1).unwrap_or((0, 0));
                    Data::Image(Arc::new(b), t.map(|t| Arc::new(t.0)), size)
                })
            };
            let _ = CloseClipboard();
            d
        };
        let Some(data) = data else { return };
        let same = |c: &Clip| match (&c.data, &data) {
            (Data::Text(a), Data::Text(b)) => a == b,
            (Data::Files(a), Data::Files(b)) => a == b,
            (Data::Image(a, ..), Data::Image(b, ..)) => a == b,
            _ => false,
        };
        let pinned = self.clips.iter().find(|c| same(c)).map(|c| c.pinned).unwrap_or(false);
        self.clips.retain(|c| !same(c));
        self.clips.insert(0, Clip { id: self.next, data, pinned });
        self.next += 1;
        // keep at most 40 entries and 4 pictures (pinned ones stay)
        let (mut n, mut imgs) = (0, 0);
        self.clips.retain(|c| {
            n += 1;
            let img = matches!(c.data, Data::Image(..));
            imgs += img as usize;
            c.pinned || (n <= KEEP && (!img || imgs <= 4))
        });
        if self.open {
            self.render();
        }
    }

    pub fn clear(&mut self) {
        self.clips.retain(|c| c.pinned);
    }

    pub fn toggle(&mut self, tab: usize) {
        if self.open && self.tab == tab {
            self.hide(true);
            return;
        }
        if !self.open {
            self.back = unsafe { GetForegroundWindow() };
            self.place();
        }
        self.tab = tab;
        self.query.clear();
        self.sel = 0;
        self.scroll = 0.0;
        self.hover = None;
        self.k = ctx::scale();
        if self.surf.is_none() {
            self.surf = Surface::new(self.k).ok();
        }
        self.open = true;
        self.shown = Instant::now();
        self.render();
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
        }
        crate::wins::activate(self.hwnd);
        ctx::animate();
    }

    /// Next to the text cursor, or the mouse pointer when the program does not tell where it is
    fn place(&mut self) {
        self.k = ctx::scale();
        let k = self.k;
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
            let mut g = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
            let t = GetWindowThreadProcessId(self.back, None);
            if GetGUIThreadInfo(t, &mut g).is_ok() && !g.hwndCaret.is_invalid() && g.rcCaret.bottom > g.rcCaret.top {
                let mut c = POINT { x: g.rcCaret.left, y: g.rcCaret.bottom };
                if windows::Win32::Graphics::Gdi::ClientToScreen(g.hwndCaret, &mut c).as_bool() {
                    p = c;
                }
            }
        }
        let (mon, work) = ctx::screen();
        let (gw, gh) = (((W + M * 2.0) * k) as i32, ((H + M * 2.0) * k) as i32);
        let m = (M * k) as i32;
        let gap = (8.0 * k) as i32;
        let x = (p.x - m).clamp(mon.left - m + gap, (mon.right - gw + m - gap).max(mon.left));
        let mut y = p.y - m + gap;
        if y + gh - m > work.bottom {
            y = (p.y - gh + m - (26.0 * k) as i32).max(work.top - m + gap);
        }
        self.geom = (x, y.min(work.bottom - gh + m), gw, gh);
    }

    pub fn hide(&mut self, back: bool) {
        if !self.open {
            return;
        }
        self.open = false;
        self.surf = None;
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
            if back && !self.back.is_invalid() {
                let _ = SetForegroundWindow(self.back);
            }
        }
    }

    pub fn release(&mut self) {
        self.surf = None;
    }

    pub fn tick(&mut self) -> bool {
        if !self.open {
            return false;
        }
        self.render();
        self.shown.elapsed().as_secs_f32() < cfg::dur_of("anim_panels", 0.3)
    }

    fn found(&self) -> Vec<usize> {
        let q = self.query.to_lowercase();
        let mut v: Vec<usize> = (0..self.clips.len())
            .filter(|i| {
                q.is_empty()
                    || match &self.clips[*i].data {
                        Data::Text(t) => t.to_lowercase().contains(&q),
                        Data::Files(f) => f.iter().any(|f| f.to_lowercase().contains(&q)),
                        Data::Image(..) => "image picture".contains(&q),
                    }
            })
            .collect();
        v.sort_by_key(|i| !self.clips[*i].pinned);
        v
    }

    fn emoji(&self) -> Vec<String> {
        let q = self.query.to_lowercase();
        let mut v: Vec<String> = if q.is_empty() { self.recent.clone() } else { Vec::new() };
        // recently used ones fill whole rows, so the rest keeps its place
        while v.len() % COLS != 0 {
            v.push(String::new());
        }
        for (cat, list) in EMOJI {
            for (e, words) in *list {
                if q.is_empty() || words.contains(&q) || cat.to_lowercase().starts_with(&q) {
                    v.push(e.to_string());
                }
            }
        }
        v
    }

    fn row_h(c: &Clip) -> f32 {
        if matches!(c.data, Data::Image(_, Some(_), _)) {
            92.0
        } else {
            54.0
        }
    }

    fn content(&self) -> f32 {
        if self.tab == 0 {
            self.found().iter().map(|i| Self::row_h(&self.clips[*i]) + 6.0).sum()
        } else {
            self.emoji().len().div_ceil(COLS) as f32 * CELL
        }
    }

    fn render(&mut self) {
        let Some(mut surf) = self.surf.take() else { return };
        let (gx, gy, gw, gh) = self.geom;
        if surf.begin(gw, gh).is_ok() {
            let s = &mut surf;
            let t = ease_out(self.shown.elapsed().as_secs_f32() / cfg::dur_of("anim_panels", 0.3).max(0.001));
            // colored emoji cannot be faded, so that tab appears at once
            s.opacity = if self.tab == 1 { 1.0 } else { t };
            s.zoom(M + W / 2.0, M, 0.92 + 0.08 * gfx::spring(self.shown.elapsed().as_secs_f32() / cfg::dur_of("anim_panels", 0.3).max(0.001)));
            popup::backdrop(s, M, M, W, H, 16.0);
            for (i, l) in ["Clipboard", "Emoji & Symbols"].iter().enumerate() {
                let (tx, tw) = (M + 12.0 + i as f32 * ((W - 24.0) / 2.0), (W - 24.0) / 2.0 - 4.0);
                if self.tab == i || self.tab_hover == Some(i) {
                    s.rrect(tx, M + 12.0, tw, 30.0, 9.0, alpha(FG, if self.tab == i { 0.16 } else { 0.07 }));
                }
                s.text(l, tx, M + 12.0, tw, 30.0, 13.0, if self.tab == i { 600 } else { 400 }, FG, Align::C);
            }
            s.rrect(M + 12.0, M + 50.0, W - 24.0, 32.0, 9.0, alpha(FG, 0.07));
            s.glyph('\u{E721}', M + 16.0, M + 50.0, 26.0, 32.0, 12.0, DIM);
            let hint = if self.tab == 0 { "Search the clipboard" } else { "Search emoji" };
            let (q, ink) = if self.query.is_empty() { (hint, DIM) } else { (self.query.as_str(), FG) };
            s.text(q, M + 44.0, M + 50.0, W - 60.0, 32.0, 13.5, 400, ink, Align::L);
            let view = H - TOP - 12.0;
            s.clip(M + 8.0, M + TOP, W - 16.0, view);
            let mut y = M + TOP - self.scroll;
            if self.tab == 0 {
                let list = self.found();
                if list.is_empty() {
                    let m = if !cfg::b("clipboard_history") { "Clipboard history is turned off in Rusted Settings." } else if self.query.is_empty() { "Things you copy appear here." } else { "Nothing matches your search." };
                    s.text(m, M, y + 90.0, W, 24.0, 13.0, 400, DIM, Align::C);
                }
                for (n, i) in list.iter().enumerate() {
                    let c = &self.clips[*i];
                    let rh = Self::row_h(c);
                    if y + rh > M + TOP - 4.0 && y < M + H {
                        let on = n == self.sel;
                        s.rrect(M + 12.0, y, W - 24.0, rh, 10.0, if on { alpha(ACCENT, 0.32) } else { alpha(FG, if self.hover == Some(n) { 0.11 } else { 0.06 }) });
                        let (tx, tw) = (M + 24.0, W - 88.0);
                        match &c.data {
                            Data::Text(t) => {
                                let mut lines = t.lines().map(|l| l.trim()).filter(|l| !l.is_empty());
                                let (a, b) = (lines.next().unwrap_or(""), lines.next());
                                let cut = |l: &str| l.chars().take(200).collect::<String>();
                                if let Some(b) = b {
                                    s.text(&cut(a), tx, y + 7.0, tw, 20.0, 13.0, 400, FG, Align::L);
                                    s.text(&cut(b), tx, y + 27.0, tw, 20.0, 13.0, 400, DIM, Align::L);
                                } else {
                                    s.text(&cut(a), tx, y, tw, rh, 13.0, 400, FG, Align::L);
                                }
                            }
                            Data::Files(f) => {
                                let name = f.first().map(|f| f.rsplit('\\').next().unwrap_or(f).to_string()).unwrap_or_default();
                                s.glyph('\u{E8A5}', tx - 4.0, y, 26.0, rh, 16.0, DIM);
                                s.text(&if f.len() > 1 { format!("{name} and {} more", f.len() - 1) } else { name }, tx + 28.0, y, tw - 28.0, rh, 13.0, 400, FG, Align::L);
                            }
                            Data::Image(_, Some(px), size) => {
                                let z = (rh - 16.0) / px.h as f32;
                                let z = z.min(200.0 / px.w as f32);
                                s.image(&format!("clip{}", c.id), px, tx, y + 8.0, px.w as f32 * z, px.h as f32 * z);
                                s.text(&format!("{} \u{00D7} {}", size.0, size.1), M + W - 130.0, y + rh - 26.0, 90.0, 18.0, 11.0, 400, DIM, Align::R);
                            }
                            Data::Image(..) => s.text("Picture", tx, y, tw, rh, 13.0, 400, FG, Align::L),
                        }
                        let show = self.hover == Some(n) || on;
                        if c.pinned || show {
                            s.glyph(if c.pinned { '\u{E840}' } else { '\u{E718}' }, M + W - 62.0, y + 4.0, 22.0, 24.0, 11.5, if c.pinned { ACCENT } else { DIM });
                        }
                        if show {
                            s.glyph('\u{E8BB}', M + W - 40.0, y + 4.0, 22.0, 24.0, 8.5, DIM);
                        }
                    }
                    y += rh + 6.0;
                }
            } else {
                let left = M + (W - COLS as f32 * CELL) / 2.0;
                for (n, e) in self.emoji().iter().enumerate() {
                    let (cx, cy) = (left + (n % COLS) as f32 * CELL, y + (n / COLS) as f32 * CELL);
                    if e.is_empty() || cy + CELL < M + TOP || cy > M + H {
                        continue;
                    }
                    if n == self.sel || self.hover == Some(n) {
                        s.rrect(cx + 2.0, cy + 2.0, CELL - 4.0, CELL - 4.0, 9.0, if n == self.sel { alpha(ACCENT, 0.45) } else { alpha(FG, 0.12) });
                    }
                    s.text(e, cx, cy, CELL, CELL, 22.0, 400, FG, Align::C);
                }
            }
            s.unclip();
            let full = self.content();
            if full > view {
                let bh = (view * view / full).max(24.0);
                s.rrect(M + W - 7.0, M + TOP + (view - bh) * (self.scroll / (full - view)).clamp(0.0, 1.0), 3.0, bh, 1.5, alpha(FG, 0.3));
            }
            s.opacity = 1.0;
            s.shift(0.0, 0.0);
            surf.present(self.hwnd, gx, gy, gw, gh);
        }
        self.surf = Some(surf);
        let _ = gfx::on_accent;
    }

    /// Item under the pointer, and which part of it (0 = item, 1 = pin, 2 = remove)
    fn at(&self, x: f32, y: f32) -> Option<(usize, u8)> {
        if !(M + TOP..M + H - 12.0).contains(&y) || x < M + 8.0 || x > M + W - 8.0 {
            return None;
        }
        let yy = y - M - TOP + self.scroll;
        if self.tab == 1 {
            let left = M + (W - COLS as f32 * CELL) / 2.0;
            if x < left || x >= left + COLS as f32 * CELL {
                return None;
            }
            let n = (yy / CELL) as usize * COLS + ((x - left) / CELL) as usize;
            return self.emoji().get(n).filter(|e| !e.is_empty()).map(|_| (n, 0));
        }
        let mut top = 0.0;
        for (n, i) in self.found().iter().enumerate() {
            let h = Self::row_h(&self.clips[*i]);
            if yy >= top && yy < top + h {
                let part = if yy - top < 30.0 && x > M + W - 41.0 { 2 } else if yy - top < 30.0 && x > M + W - 64.0 { 1 } else { 0 };
                return Some((n, part));
            }
            top += h + 6.0;
        }
        None
    }

    fn choose(&mut self, n: usize) {
        if self.tab == 1 {
            let Some(e) = self.emoji().get(n).cloned().filter(|e| !e.is_empty()) else { return };
            self.recent.retain(|r| *r != e);
            self.recent.insert(0, e.clone());
            self.recent.truncate(COLS);
            self.hide(true);
            std::thread::spawn(move || {
                // the other window needs a moment to get the keyboard back
                std::thread::sleep(std::time::Duration::from_millis(70));
                let mut v = Vec::new();
                for u in e.encode_utf16() {
                    for up in [false, true] {
                        v.push(INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wScan: u, dwFlags: if up { KEYEVENTF_UNICODE | KEYEVENTF_KEYUP } else { KEYEVENTF_UNICODE }, ..Default::default() } } });
                    }
                }
                send(&v);
            });
            return;
        }
        let Some(c) = self.found().get(n).map(|i| self.clips[*i].clone()) else { return };
        self.skip = true;
        match &c.data {
            Data::Text(t) => clip::set_text(self.hwnd, t),
            Data::Files(f) => clip::set_files(self.hwnd, f, false),
            Data::Image(b, ..) => clip::set_dib(self.hwnd, b),
        }
        self.hide(true);
        std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(80));
            send(&[key(VK_CONTROL, false), key(VK_V, false), key(VK_V, true), key(VK_CONTROL, true)]);
        });
    }

    fn select(&mut self, n: usize) {
        self.sel = n;
        let view = H - TOP - 12.0;
        let (top, h) = if self.tab == 1 {
            ((n / COLS) as f32 * CELL, CELL)
        } else {
            let f = self.found();
            (f.iter().take(n).map(|i| Self::row_h(&self.clips[*i]) + 6.0).sum(), f.get(n).map(|i| Self::row_h(&self.clips[*i])).unwrap_or(0.0))
        };
        if top < self.scroll {
            self.scroll = top;
        } else if top + h > self.scroll + view {
            self.scroll = top + h - view;
        }
        self.render();
    }

    pub fn handle(&mut self, m: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        if !self.open {
            return None;
        }
        let (x, y) = ((l.0 & 0xffff) as i16 as f32 / self.k, ((l.0 >> 16) & 0xffff) as i16 as f32 / self.k);
        let tab = (M + 12.0..M + 42.0).contains(&y).then(|| ((x - M - 12.0) / ((W - 24.0) / 2.0)).floor()).filter(|t| (0.0..2.0).contains(t)).map(|t| t as usize);
        match m {
            WM_ACTIVATE => {
                if (w.0 & 0xffff) as u32 == WA_INACTIVE {
                    self.hide(false);
                }
                Some(LRESULT(0))
            }
            WM_MOUSEMOVE => {
                let h = self.at(x, y).map(|a| a.0);
                if h != self.hover || tab != self.tab_hover {
                    self.hover = h;
                    self.tab_hover = tab;
                    self.render();
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                if let Some(t) = tab {
                    self.tab = t;
                    self.query.clear();
                    self.sel = 0;
                    self.scroll = 0.0;
                    self.render();
                } else {
                    match self.at(x, y) {
                        Some((n, 0)) => self.choose(n),
                        Some((n, part)) => {
                            let i = self.found()[n];
                            if part == 1 {
                                self.clips[i].pinned = !self.clips[i].pinned;
                            } else {
                                self.clips.remove(i);
                            }
                            self.scroll = self.scroll.min((self.content() - (H - TOP - 12.0)).max(0.0));
                            self.render();
                        }
                        None => {}
                    }
                }
                Some(LRESULT(0))
            }
            WM_MOUSEWHEEL => {
                let d = ((w.0 >> 16) & 0xffff) as i16 as f32 / 120.0;
                self.scroll = (self.scroll - d * 84.0).clamp(0.0, (self.content() - (H - TOP - 12.0)).max(0.0));
                self.render();
                Some(LRESULT(0))
            }
            WM_KEYDOWN => {
                let n = if self.tab == 0 { self.found().len() } else { self.emoji().len() };
                let step = if self.tab == 0 { 1 } else { COLS };
                match VIRTUAL_KEY(w.0 as u16) {
                    VK_ESCAPE => self.hide(true),
                    VK_RETURN => self.choose(self.sel),
                    VK_TAB => {
                        self.tab = 1 - self.tab;
                        self.query.clear();
                        self.sel = 0;
                        self.scroll = 0.0;
                        self.render();
                    }
                    VK_DOWN if self.sel + step < n => self.select(self.sel + step),
                    VK_UP if self.sel >= step => self.select(self.sel - step),
                    VK_RIGHT if self.tab == 1 && self.sel + 1 < n => self.select(self.sel + 1),
                    VK_LEFT if self.tab == 1 && self.sel > 0 => self.select(self.sel - 1),
                    VK_DELETE if self.tab == 0 => {
                        if let Some(i) = self.found().get(self.sel).copied() {
                            self.clips.remove(i);
                            self.render();
                        }
                    }
                    _ => {}
                }
                Some(LRESULT(0))
            }
            WM_CHAR => {
                let c = w.0 as u32;
                if c == 8 {
                    self.query.pop();
                } else if c >= 32 && c != 127 {
                    self.query.extend(char::from_u32(c));
                } else {
                    return Some(LRESULT(0));
                }
                self.sel = 0;
                self.scroll = 0.0;
                self.render();
                Some(LRESULT(0))
            }
            _ => None,
        }
    }
}
