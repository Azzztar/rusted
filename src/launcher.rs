//! Spotlight-style search: a search field near the top of the screen and a list of results with icons.
//! Enter opens the selection; the last row runs the text like the Run dialog.
//! Width, rows, position and screen dimming come from settings.
use crate::apps::{self, AppEntry};
use crate::cfg;
use crate::ctx;
use crate::gfx::{self, alpha, ease_out, Align, Surface, ACCENT, DIM, FG};
use std::time::Instant;
use windows::Win32::Foundation::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const FIELD_H: f32 = 58.0;
const ROW_H: f32 = 46.0;
const MARGIN: f32 = 30.0;
/// Row with Sleep, Restart and Shut Down at the bottom of the panel
const FOOT_H: f32 = 52.0;
const POWER: [(&str, char, usize); 3] = [("Sleep", '\u{E708}', 10), ("Restart", '\u{E777}', 11), ("Shut Down", '\u{E7E8}', 12)];
const TIMER_CARET: usize = 1;

pub struct Launcher {
    hwnd: HWND,
    /// dibuang saat launcher tertutup supaya memorinya kembali
    surf: Option<Surface>,
    k: f32,
    open: bool,
    query: String,
    results: Vec<AppEntry>,
    sel: usize,
    scroll: usize,
    shown_at: Instant,
    closing: Option<Instant>,
    caret: bool,
    geom: (i32, i32, i32, i32),
    hover: Option<usize>,
    w: f32,
    rows: usize,
    /// top-left of the panel inside the window (DIP)
    org: (f32, f32),
    dim: bool,
    /// opened with Win+R: only runs what is typed
    run: bool,
    /// power buttons on screen (x, y, w, h), the one under the pointer and the one chosen with Tab
    foot: Vec<(f32, f32, f32, f32)>,
    foot_hover: Option<usize>,
    foot_sel: Option<usize>,
    /// height of the list and place of the highlight, both glide
    tall: f32,
    glide: f32,
    last: Instant,
}

impl Launcher {
    pub fn new(hwnd: HWND) -> Self {
        let k = ctx::scale();
        Launcher {
            hwnd,
            surf: None,
            k,
            open: false,
            query: String::new(),
            results: Vec::new(),
            sel: 0,
            scroll: 0,
            shown_at: Instant::now(),
            closing: None,
            caret: true,
            geom: (0, 0, 0, 0),
            hover: None,
            w: 660.0,
            rows: 8,
            org: (MARGIN, MARGIN),
            dim: false,
            run: false,
            foot: Vec::new(),
            foot_hover: None,
            foot_sel: None,
            tall: 0.0,
            glide: 0.0,
            last: Instant::now(),
        }
    }

    pub fn settings_changed(&mut self) {
        if self.open {
            self.finish_hide();
        }
    }

    pub fn toggle(&mut self) {
        if self.open {
            self.hide();
        } else {
            self.show();
        }
    }

    pub fn is_open(&self) -> bool {
        self.open && self.closing.is_none()
    }

    /// The Run dialog (Win+R)
    pub fn toggle_run(&mut self) {
        if self.open && self.closing.is_none() {
            self.hide();
        } else {
            self.show_as(true);
        }
    }

    pub fn show(&mut self) {
        self.show_as(false);
    }

    fn show_as(&mut self, run: bool) {
        self.run = run;
        self.foot_hover = None;
        self.foot_sel = None;
        self.k = ctx::scale();
        self.surf = Surface::new(self.k).ok();
        self.open = true;
        self.closing = None;
        self.query.clear();
        self.filter();
        self.shown_at = Instant::now();
        self.w = cfg::f("launcher_width").clamp(420.0, 1100.0);
        self.rows = cfg::f("launcher_rows").clamp(3.0, 14.0) as usize;
        self.dim = cfg::b("launcher_dim");
        let (mon, _) = ctx::screen();
        let pos = cfg::f("launcher_position").clamp(0.02, 0.6);
        let w = ((self.w + MARGIN * 2.0) * self.k) as i32;
        let h = ((FIELD_H + ROW_H * self.rows as f32 + 16.0 + FOOT_H + MARGIN * 2.0) * self.k) as i32;
        let x = mon.left + (mon.right - mon.left - w) / 2;
        let y = mon.top + ((mon.bottom - mon.top) as f32 * pos) as i32;
        if self.dim {
            // the window covers the screen so everything behind can be darkened
            self.geom = (mon.left, mon.top, mon.right - mon.left, mon.bottom - mon.top);
            self.org = ((x - mon.left) as f32 / self.k + MARGIN, (y - mon.top) as f32 / self.k + MARGIN);
        } else {
            self.geom = (x, y, w, h);
            self.org = (MARGIN, MARGIN);
        }
        self.tall = self.list_h();
        self.glide = 0.0;
        let (x, y, w, h) = self.geom;
        self.render();
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), x, y, w, h, SWP_SHOWWINDOW);
            crate::wins::activate(self.hwnd);
            let _ = SetFocus(Some(self.hwnd));
            SetTimer(Some(self.hwnd), TIMER_CARET, 530, None);
        }
        ctx::animate();
        // daftar app diperbarui diam-diam supaya app baru ikut muncul
        ctx::reload_apps();
    }

    pub fn hide(&mut self) {
        if self.open && self.closing.is_none() {
            self.closing = Some(Instant::now());
            ctx::animate();
        }
    }

    fn finish_hide(&mut self) {
        self.open = false;
        self.closing = None;
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_CARET);
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
        self.surf = None;
    }

    pub fn apps_changed(&mut self) {
        if self.open {
            self.filter();
            self.render();
        }
    }

    fn filter(&mut self) {
        let q = self.query.trim().to_lowercase();
        let all = ctx::apps();
        if self.run {
            self.results = if q.is_empty() { Vec::new() } else { vec![AppEntry { name: format!("Run \u{201C}{}\u{201D}", self.query.trim()), id: String::new(), lower: String::new() }] };
            self.sel = 0;
            self.scroll = 0;
            return;
        }
        let mut scored: Vec<(u32, &AppEntry)> = all.iter().filter(|a| crate::integrate::map_launch(&a.launch()).is_none()).map(|a| (apps::score(a, &q), a)).filter(|(s, _)| *s > 0).collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.lower.cmp(&b.1.lower)));
        self.results = scored.into_iter().map(|(_, a)| a.clone()).collect();
        if !q.is_empty() {
            // last row: run the text as typed (command, path or web address)
            if cfg::b("launcher_run_row") || self.results.is_empty() {
                self.results.push(AppEntry { name: format!("Run \u{201C}{}\u{201D}", self.query.trim()), id: String::new(), lower: String::new() });
            }
        }
        self.sel = 0;
        self.scroll = 0;
    }

    fn list_h(&self) -> f32 {
        let rows = self.results.len().min(self.rows);
        FIELD_H + if rows > 0 { ROW_H * rows as f32 + 16.0 } else { 0.0 }
    }

    /// Move the highlight and the height of the list toward their places
    fn follow(&mut self) -> bool {
        let dt = self.last.elapsed().as_secs_f32().min(0.05);
        self.last = Instant::now();
        let (h, g) = (self.list_h(), self.sel as f32 - self.scroll as f32);
        if !cfg::anim("anim_search") {
            (self.tall, self.glide) = (h, g);
            return false;
        }
        crate::ui::approach(&mut self.tall, h, 24.0, dt) | crate::ui::approach(&mut self.glide, g, 32.0, dt)
    }

    fn launch(&mut self, i: usize) {
        let Some(a) = self.results.get(i).cloned() else { return };
        self.hide();
        if a.id.is_empty() {
            let q = self.query.trim().to_string();
            if !q.is_empty() {
                ctx::run(&q);
            }
        } else {
            ctx::open(&a.launch());
        }
    }

    /// Satu langkah animasi buka/tutup; true kalau masih bergerak
    pub fn tick(&mut self) -> bool {
        if !self.open {
            return false;
        }
        if let Some(c) = self.closing {
            if c.elapsed().as_secs_f32() >= cfg::dur_of("anim_search", 0.13) {
                self.finish_hide();
                return false;
            }
            self.render();
            return true;
        }
        let more = self.follow();
        self.render();
        more || self.shown_at.elapsed().as_secs_f32() < cfg::dur_of("anim_search", 0.32)
    }

    fn render(&mut self) {
        if !self.open {
            return;
        }
        if (self.tall - self.list_h()).abs() > 0.01 || (self.glide - (self.sel as f32 - self.scroll as f32)).abs() > 0.001 {
            if cfg::anim("anim_search") {
                ctx::animate();
            } else {
                self.follow();
            }
        }
        let (gx, gy, gw, gh) = self.geom;
        let Some(s) = self.surf.as_mut() else { return };
        if s.begin(gw, gh).is_err() {
            return;
        }
        let frac = |e: f32, d: f32| if d <= 0.0 { 1.0 } else { e / d };
        let t = match self.closing {
            Some(c) => 1.0 - ease_out(frac(c.elapsed().as_secs_f32(), cfg::dur_of("anim_search", 0.13))),
            None => ease_out(frac(self.shown_at.elapsed().as_secs_f32(), cfg::dur_of("anim_search", 0.32))),
        };
        let pw = self.w;
        let rows = self.results.len().min(self.rows);
        let list_h = self.tall;
        let body_h = list_h + FOOT_H;
        if self.dim {
            s.raw = true;
            s.rrect(0.0, 0.0, gw as f32 / self.k, gh as f32 / self.k, 0.0, (0.0, 0.0, 0.0, 0.35 * t));
            s.raw = false;
        }
        // appear: pops out of its middle
        let (x, y) = (self.org.0, self.org.1);
        let grow = match self.closing {
            Some(_) => 0.97 + 0.03 * t,
            None => 0.93 + 0.07 * gfx::spring(frac(self.shown_at.elapsed().as_secs_f32(), cfg::dur_of("anim_search", 0.32))),
        };
        s.zoom(x + pw / 2.0, y + FIELD_H, grow);
        s.opacity = t;
        s.shadow(x, y, pw, body_h, 18.0, 22.0, 0.55);
        s.opacity = t;
        s.rrect(x, y, pw, body_h, 18.0, (0.09, 0.09, 0.10, 1.0));
        s.rrect_line(x + 0.5, y + 0.5, pw - 1.0, body_h - 1.0, 17.5, (1.0, 1.0, 1.0, 0.14), 1.0);
        s.glyph('\u{E721}', x + 14.0, y, 34.0, FIELD_H, 18.0, DIM);
        if self.query.is_empty() {
            s.text(if self.run { "Run a program, folder, document or web address" } else { "Search apps or type a command" }, x + 54.0, y, pw - 70.0, FIELD_H, 21.0, 400, alpha(DIM, 0.8), Align::L);
            if self.caret {
                s.rrect(x + 53.0, y + 17.0, 2.0, FIELD_H - 34.0, 1.0, ACCENT);
            }
        } else {
            let tw = s.measure(&self.query, 21.0, 400);
            s.text(&self.query, x + 54.0, y, pw - 70.0, FIELD_H, 21.0, 400, FG, Align::L);
            if self.caret {
                s.rrect(x + 55.0 + tw.min(pw - 72.0), y + 17.0, 2.0, FIELD_H - 34.0, 1.0, ACCENT);
            }
        }
        if rows > 0 {
            s.line(x, y + FIELD_H, x + pw, y + FIELD_H, (1.0, 1.0, 1.0, 0.08), 1.0);
            let ry0 = y + FIELD_H + 8.0;
            s.clip(x, y + FIELD_H, pw, (list_h - FIELD_H).max(0.0));
            if (-0.6..rows as f32).contains(&self.glide) {
                s.rrect(x + 8.0, ry0 + self.glide * ROW_H, pw - 16.0, ROW_H, 10.0, ACCENT);
            }
            for r in 0..rows {
                let i = self.scroll + r;
                let Some(a) = self.results.get(i) else { break };
                let ry = ry0 + r as f32 * ROW_H;
                if i != self.sel && self.hover == Some(i) {
                    s.rrect(x + 8.0, ry, pw - 16.0, ROW_H, 10.0, alpha(FG, 0.07));
                }
                let isz = 30.0;
                if a.id.is_empty() {
                    s.glyph('\u{E756}', x + 18.0, ry, isz, ROW_H, 18.0, if i == self.sel { gfx::on_accent() } else { FG });
                } else {
                    let launch = a.launch();
                    let key = format!("s|{launch}");
                    if let Some(k) = crate::icons::Kind::from_launch(&launch) {
                        crate::icons::draw(s, k, x + 18.0, ry + (ROW_H - isz) / 2.0, isz);
                    } else {
                    match ctx::icon(&key, &launch, 64) {
                        Some(px) => s.image(&key, &px, x + 18.0, ry + (ROW_H - isz) / 2.0, isz, isz),
                        None => gfx::placeholder(s, &a.name, x + 18.0, ry + (ROW_H - isz) / 2.0, isz),
                    }
                    }
                }
                let ink = if i == self.sel { gfx::on_accent() } else { FG };
                s.text(&a.name, x + 60.0, ry, pw - 140.0, ROW_H, 15.0, if i == self.sel { 600 } else { 400 }, ink, Align::L);
                if i == self.sel {
                    s.text("\u{21B5}", x + pw - 56.0, ry, 36.0, ROW_H, 14.0, 400, alpha(ink, 0.8), Align::C);
                }
            }
        }
        if rows > 0 {
            s.unclip();
        }
        // power buttons
        let fy = y + list_h;
        s.line(x, fy, x + pw, fy, (1.0, 1.0, 1.0, 0.08), 1.0);
        self.foot.clear();
        let mut bx = x + pw - 12.0;
        for (i, (label, g, _)) in POWER.iter().enumerate().rev() {
            let bw = s.measure(label, 13.0, 500) + 46.0;
            bx -= bw;
            let (by, bh) = (fy + 10.0, FOOT_H - 20.0);
            let on = self.foot_sel == Some(i);
            let bg = if on { ACCENT } else { alpha(FG, if self.foot_hover == Some(i) { 0.16 } else { 0.07 }) };
            s.rrect(bx, by, bw, bh, 9.0, bg);
            let ink = if on { gfx::on_accent() } else { FG };
            s.glyph(*g, bx + 10.0, by, 20.0, bh, 14.0, ink);
            s.text(label, bx + 34.0, by, bw - 40.0, bh, 13.0, 500, ink, Align::L);
            self.foot.push((bx, self.org.1 + list_h + 10.0, bw, bh));
            bx -= 8.0;
        }
        self.foot.reverse();
        s.text("Tab for power options", x + 20.0, fy, (bx - x - 24.0).max(1.0), FOOT_H, 12.0, 400, alpha(DIM, 0.8), Align::L);
        s.opacity = 1.0;
        s.shift(0.0, 0.0);
        s.present(self.hwnd, gx, gy, gw, gh);
    }

    fn foot_at(&self, l: LPARAM) -> Option<usize> {
        let x = (l.0 & 0xffff) as i16 as f32 / self.k;
        let y = ((l.0 >> 16) & 0xffff) as i16 as f32 / self.k;
        self.foot.iter().position(|r| x >= r.0 && x < r.0 + r.2 && y >= r.1 && y < r.1 + r.3)
    }

    /// Restart and Shut Down ask first; the question is shown by the message window once Search is gone
    fn power(&mut self, i: usize) {
        self.hide();
        unsafe {
            let _ = PostMessageW(Some(ctx::msg_hwnd()), crate::WM_SHORTCUT, WPARAM(POWER[i].2), LPARAM(0));
        }
    }

    fn row_at(&self, l: LPARAM) -> Option<usize> {
        let x = (l.0 & 0xffff) as i16 as f32 / self.k;
        let y = ((l.0 >> 16) & 0xffff) as i16 as f32 / self.k;
        let ry0 = self.org.1 + FIELD_H + 8.0;
        if x < self.org.0 || x > self.org.0 + self.w || y < ry0 {
            return None;
        }
        let r = ((y - ry0) / ROW_H) as usize;
        (r < self.rows && self.scroll + r < self.results.len()).then_some(self.scroll + r)
    }

    fn move_sel(&mut self, d: i32) {
        if self.results.is_empty() {
            return;
        }
        let n = self.results.len() as i32;
        self.sel = (self.sel as i32 + d).clamp(0, n - 1) as usize;
        if self.sel < self.scroll {
            self.scroll = self.sel;
        }
        if self.sel >= self.scroll + self.rows {
            self.scroll = self.sel + 1 - self.rows;
        }
        self.render();
    }

    pub fn handle(&mut self, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_ACTIVATE => {
                if (w.0 & 0xffff) as u32 == WA_INACTIVE {
                    self.hide();
                }
                Some(LRESULT(0))
            }
            WM_TIMER if w.0 == TIMER_CARET => {
                self.caret = !self.caret;
                self.render();
                Some(LRESULT(0))
            }
            WM_KEYDOWN => {
                let vk = VIRTUAL_KEY(w.0 as u16);
                let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
                match vk {
                    VK_ESCAPE => {
                        if self.query.is_empty() {
                            self.hide();
                        } else {
                            self.query.clear();
                            self.filter();
                            self.render();
                        }
                    }
                    VK_TAB => {
                        let back = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
                        self.foot_sel = match (self.foot_sel, back) {
                            (None, false) => Some(0),
                            (None, true) => Some(2),
                            (Some(i), false) => (i < 2).then_some(i + 1),
                            (Some(i), true) => i.checked_sub(1),
                        };
                        self.render();
                    }
                    VK_LEFT | VK_RIGHT if self.foot_sel.is_some() => {
                        let d = if vk == VK_LEFT { 2 } else { 1 };
                        self.foot_sel = self.foot_sel.map(|i| (i + d) % 3);
                        self.render();
                    }
                    VK_RETURN if self.foot_sel.is_some() => self.power(self.foot_sel.unwrap_or(0)),
                    VK_RETURN => self.launch(self.sel),
                    VK_DOWN => self.move_sel(1),
                    VK_UP => self.move_sel(-1),
                    VK_NEXT => self.move_sel(self.rows as i32),
                    VK_PRIOR => self.move_sel(-(self.rows as i32)),
                    VK_BACK if ctrl => {
                        self.query.clear();
                        self.filter();
                        self.render();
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
                    if let Some(ch) = char::from_u32(c) {
                        self.query.push(ch);
                    }
                } else {
                    return Some(LRESULT(0));
                }
                self.caret = true;
                self.foot_sel = None;
                self.filter();
                self.render();
                Some(LRESULT(0))
            }
            WM_MOUSEMOVE => {
                let (h, f) = (self.row_at(l), self.foot_at(l));
                if h != self.hover || f != self.foot_hover {
                    self.hover = h;
                    self.foot_hover = f;
                    self.render();
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                if let Some(i) = self.foot_at(l) {
                    self.power(i);
                } else if let Some(i) = self.row_at(l) {
                    self.launch(i);
                } else if self.dim {
                    let x = (l.0 & 0xffff) as i16 as f32 / self.k;
                    let y = ((l.0 >> 16) & 0xffff) as i16 as f32 / self.k;
                    let (ox, oy) = self.org;
                    if x < ox || x > ox + self.w || y < oy || y > oy + FIELD_H + ROW_H * self.rows as f32 + 16.0 + FOOT_H {
                        self.hide();
                    }
                }
                Some(LRESULT(0))
            }
            WM_MOUSEWHEEL => {
                let d = ((w.0 >> 16) & 0xffff) as i16 as i32 / 120;
                let max = self.results.len().saturating_sub(self.rows) as i32;
                self.scroll = (self.scroll as i32 - d * 3).clamp(0, max) as usize;
                self.sel = self.sel.clamp(self.scroll, self.scroll + self.rows - 1);
                self.render();
                Some(LRESULT(0))
            }
            _ => None,
        }
    }
}
