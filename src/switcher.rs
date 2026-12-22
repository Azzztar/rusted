//! Alt+Tab: Rusted's own app switcher, a row of large icons like the macOS one.
use crate::cfg;
use crate::ctx;
use crate::gfx::{self, alpha, Align, Surface, FG};
use crate::popup;
use crate::wins::{self, Win};
use std::time::Instant;
use windows::core::BOOL;
use windows::Win32::Foundation::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// wParam: 1 = next, 2 = previous, 3 = open the selected window, 4 = cancel
pub const WM_SWITCH: u32 = WM_APP + 14;

const M: f32 = 20.0;
const PAD: f32 = 16.0;

pub struct Switcher {
    hwnd: HWND,
    surf: Option<Surface>,
    k: f32,
    list: Vec<(Win, String, String)>,
    sel: usize,
    cell: f32,
    cols: usize,
    geom: (i32, i32, i32, i32),
    /// pointer position when the switcher opened: only a real move changes the selection
    mouse: Option<isize>,
    /// place of the highlight (column, row), and when the panel opened or began to close
    glide: (f32, f32),
    from: Instant,
    out: Option<Instant>,
    last: Instant,
}

/// Open windows, most recently used first
fn recent() -> Vec<Win> {
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        (*(l.0 as *mut Vec<isize>)).push(h.0 as isize);
        TRUE
    }
    let mut z: Vec<isize> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut z as *mut _ as isize));
    }
    let mut l = wins::list();
    l.sort_by_key(|w| z.iter().position(|h| *h == w.hwnd.0 as isize).unwrap_or(usize::MAX));
    // minimized windows sit at the bottom of the z order but keep their place among themselves
    l.sort_by_key(|w| unsafe { IsIconic(w.hwnd).as_bool() });
    l
}

impl Switcher {
    pub fn new(hwnd: HWND) -> Self {
        Switcher { hwnd, surf: None, k: 1.0, list: Vec::new(), sel: 0, cell: 112.0, cols: 1, geom: (0, 0, 0, 0), mouse: None, glide: (0.0, 0.0), from: Instant::now(), out: None, last: Instant::now() }
    }

    fn open(&self) -> bool {
        self.surf.is_some() && self.out.is_none()
    }

    pub fn step(&mut self, back: bool) {
        let fresh = !self.open();
        if fresh {
            self.out = None;
            self.list = recent()
                .into_iter()
                .map(|w| {
                    let icon = match &w.aumid {
                        Some(a) => format!("shell:AppsFolder\\{a}"),
                        None => w.exe.clone(),
                    };
                    let name = wins::app_name(&w);
                    (w, icon, name)
                })
                .collect();
            if self.list.is_empty() {
                return;
            }
            self.k = ctx::scale();
            self.surf = Surface::new(self.k).ok();
            self.sel = 0;
            self.mouse = None;
            let (mon, _) = ctx::screen();
            let room = (mon.right - mon.left) as f32 / self.k - 120.0;
            let n = self.list.len();
            self.cell = (room / n as f32).clamp(84.0, 116.0);
            self.cols = ((room / self.cell) as usize).clamp(1, n);
            let rows = n.div_ceil(self.cols);
            let w = (self.cols as f32 * self.cell + PAD * 2.0).max(280.0);
            let h = rows as f32 * self.cell + 34.0 + PAD * 2.0;
            let (gw, gh) = (((w + M * 2.0) * self.k) as i32, ((h + M * 2.0) * self.k) as i32);
            self.geom = ((mon.left + mon.right - gw) / 2, (mon.top + mon.bottom - gh) / 2, gw, gh);
            // the window in front is the first entry: start from the one before it
            let front = unsafe { GetForegroundWindow() };
            if self.list[0].0.hwnd != front {
                self.sel = n - 1;
            }
        }
        let n = self.list.len();
        self.sel = (self.sel + if back { n - 1 } else { 1 }) % n;
        if fresh {
            self.glide = self.place();
            self.from = Instant::now();
        }
        self.last = Instant::now();
        crate::ctx::animate();
        self.render();
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
    }

    pub fn finish(&mut self, open: bool) {
        if !self.open() {
            return;
        }
        if cfg::anim("anim_switcher") {
            self.out = Some(Instant::now());
            crate::ctx::animate();
        } else {
            self.gone();
        }
        if open {
            if let Some((w, ..)) = self.list.get(self.sel) {
                wins::activate(w.hwnd);
            }
        }
        if self.surf.is_none() {
            self.list.clear();
        }
    }

    fn gone(&mut self) {
        self.surf = None;
        self.out = None;
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    fn place(&self) -> (f32, f32) {
        ((self.sel % self.cols) as f32, (self.sel / self.cols) as f32)
    }

    pub fn tick(&mut self) -> bool {
        if self.surf.is_none() {
            return false;
        }
        if let Some(o) = self.out {
            if o.elapsed().as_secs_f32() >= cfg::dur_of("anim_switcher", 0.14) {
                self.gone();
                self.list.clear();
                return false;
            }
            self.render();
            return true;
        }
        let dt = self.last.elapsed().as_secs_f32().min(0.05);
        self.last = Instant::now();
        let to = self.place();
        let more = crate::ui::approach(&mut self.glide.0, to.0, 26.0, dt) | crate::ui::approach(&mut self.glide.1, to.1, 26.0, dt);
        if !cfg::anim("anim_switcher") {
            self.glide = to;
        }
        self.render();
        more || self.from.elapsed().as_secs_f32() < cfg::dur_of("anim_switcher", 0.26)
    }

    pub fn release(&mut self) {
        self.surf = None;
    }

    pub fn render(&mut self) {
        let Some(s) = self.surf.as_mut() else { return };
        let (gx, gy, gw, gh) = self.geom;
        if s.begin(gw, gh).is_err() {
            return;
        }
        let (w, h) = (gw as f32 / self.k - M * 2.0, gh as f32 / self.k - M * 2.0);
        let pop = self.from.elapsed().as_secs_f32() / cfg::dur_of("anim_switcher", 0.24).max(0.001);
        let fade = self.out.map(|o| 1.0 - o.elapsed().as_secs_f32() / cfg::dur_of("anim_switcher", 0.14).max(0.001)).unwrap_or(1.0).clamp(0.0, 1.0);
        s.opacity = gfx::ease_out(pop * 1.5) * fade;
        s.zoom(M + w / 2.0, M + h / 2.0, 0.94 + 0.06 * gfx::spring(pop));
        popup::backdrop(s, M, M, w, h, 22.0);
        let c = self.cell;
        let left = (w - self.cols as f32 * c) / 2.0;
        s.rrect(M + left + self.glide.0 * c + 2.0, M + PAD + self.glide.1 * c + 2.0, c - 4.0, c - 4.0, 16.0, alpha(FG, 0.16));
        for (i, (_, icon, name)) in self.list.iter().enumerate() {
            let (x, y) = (M + left + (i % self.cols) as f32 * c, M + PAD + (i / self.cols) as f32 * c);
            let size = c - 32.0;
            let (ix, iy) = (x + 16.0, y + 16.0);
            let rusted = icon.strip_prefix("shell:AppsFolder\\").and_then(crate::icons::Kind::from_aumid);
            if let Some(k) = rusted {
                crate::icons::draw(s, k, ix, iy, size);
                continue;
            }
            let key = format!("w|{icon}");
            match ctx::icon(&key, icon, (size * self.k) as u32) {
                Some(px) => s.image(&key, &px, ix, iy, size, size),
                None => gfx::placeholder(s, name, ix, iy, size),
            }
        }
        if let Some((win, _, name)) = self.list.get(self.sel) {
            let t = Some(crate::wins::label(win)).filter(|t| !t.is_empty()).unwrap_or(name);
            s.text(t, M + PAD, M + h - PAD - 26.0, w - PAD * 2.0, 26.0, 13.5, 600, FG, Align::C);
        }
        s.opacity = 1.0;
        s.shift(0.0, 0.0);
        s.present(self.hwnd, gx, gy, gw, gh);
    }

    pub fn handle(&mut self, m: u32, _w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        match m {
            WM_MOUSEMOVE if self.mouse.is_none() || self.mouse == Some(l.0) => {
                self.mouse = Some(l.0);
                Some(LRESULT(0))
            }
            WM_MOUSEMOVE | WM_LBUTTONUP => {
                let left = (self.geom.2 as f32 / self.k - M * 2.0 - self.cols as f32 * self.cell) / 2.0;
                let (x, y) = ((l.0 & 0xffff) as i16 as f32 / self.k - M - left, ((l.0 >> 16) & 0xffff) as i16 as f32 / self.k - M - PAD);
                if x >= 0.0 && y >= 0.0 && x < self.cols as f32 * self.cell {
                    let i = (y / self.cell) as usize * self.cols + (x / self.cell) as usize;
                    if i < self.list.len() {
                        if i != self.sel {
                            self.sel = i;
                            crate::ctx::animate();
                            self.render();
                        }
                        if m == WM_LBUTTONUP {
                            self.finish(true);
                        }
                    }
                }
                Some(LRESULT(0))
            }
            WM_MOUSEACTIVATE => Some(LRESULT(MA_NOACTIVATE as isize)),
            _ => None,
        }
    }
}
