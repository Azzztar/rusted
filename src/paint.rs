//! Paint: brush, eraser, fill, shapes, text, colour picker and selection on a plain picture in memory.
use crate::appkit::{self, App, Spec, BG, LINE};
use crate::clip;
use crate::gfx::{alpha, rgb, Align, Px, Surface, ACCENT, DIM, FG};
use crate::icons::Kind;
use crate::menu::{self, Entry};
use crate::popup;
use crate::ui::{self, Kit};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use windows::Win32::Foundation::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, PartialEq)]
enum Tool {
    Select,
    Brush,
    Eraser,
    Fill,
    Pick,
    Text,
    Line,
    Rect,
    Round,
    Ellipse,
    Arrow,
}

const TOOLS: [(Tool, char, &str); 11] = [
    (Tool::Select, '\u{EF20}', "Select"),
    (Tool::Brush, '\u{E771}', "Brush"),
    (Tool::Eraser, '\u{E75C}', "Eraser"),
    (Tool::Fill, '\u{EB42}', "Fill"),
    (Tool::Pick, '\u{EF3C}', "Pick a color"),
    (Tool::Text, '\u{E8D2}', "Text"),
    (Tool::Line, '\0', "Line"),
    (Tool::Arrow, '\0', "Arrow"),
    (Tool::Rect, '\0', "Rectangle"),
    (Tool::Round, '\0', "Rounded rectangle"),
    (Tool::Ellipse, '\0', "Ellipse"),
];

const COLORS: [u32; 20] = [
    0x000000, 0x5a5a5e, 0x9b1c1c, 0xff3b30, 0xff9500, 0xffcc00, 0x34c759, 0x00c7be, 0x007aff, 0x5856d6, 0xffffff, 0xc7c7cc, 0xa2845e, 0xff8a80, 0xffd6a5, 0xfff3b0, 0xb7f0c5, 0xa5e8ff, 0x9ec5ff, 0xe0b0ff,
];

const SIDE: f32 = 108.0;
const TOP: f32 = 52.0;
const FOOT: f32 = 28.0;

const H_TOOL: u32 = 10;
const H_COLOR: u32 = 100;
const H_UNDO: u32 = 1;
const H_REDO: u32 = 2;
const H_FILE: u32 = 3;
const H_IMAGE: u32 = 4;
const H_SHAPE: u32 = 5;
const H_SIZE: u32 = 6;
const H_SAVE: u32 = 7;
const H_CUSTOM: u32 = 8;
const H_COPY: u32 = 9;

type Rc = (i32, i32, i32, i32);

/// What a change replaced: either a part of the picture, or the whole picture when its size changed
struct Undo {
    size: (i32, i32),
    at: Rc,
    px: Vec<u8>,
}

struct Paint {
    hwnd: HWND,
    kit: Kit,
    w: i32,
    h: i32,
    px: Vec<u8>,
    shot: Arc<Px>,
    changed: bool,
    undo: Vec<Undo>,
    redo: Vec<Undo>,
    /// picture before the stroke in progress
    base: Option<Vec<u8>>,
    dirty_rc: Rc,
    tool: Tool,
    color: u32,
    size: f32,
    filled: bool,
    zoom: f32,
    pan: (f32, f32),
    view: (f32, f32),
    from: (f32, f32),
    last: (f32, f32),
    sel: Option<Rc>,
    /// lifted or pasted pixels and where they float
    float: Option<(Rc, Vec<u8>)>,
    moving: Option<(f32, f32)>,
    slide: bool,
    file: Option<PathBuf>,
    dirty: bool,
}

fn bgr(c: u32) -> [f32; 3] {
    [(c & 255) as f32, (c >> 8 & 255) as f32, (c >> 16 & 255) as f32]
}

fn norm(a: (f32, f32), b: (f32, f32)) -> Rc {
    (a.0.min(b.0).floor() as i32, a.1.min(b.1).floor() as i32, a.0.max(b.0).ceil() as i32, a.1.max(b.1).ceil() as i32)
}

/// Distance from a point to a line segment
fn seg(px: f32, py: f32, a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l = dx * dx + dy * dy;
    let t = if l > 0.0 { (((px - a.0) * dx + (py - a.1) * dy) / l).clamp(0.0, 1.0) } else { 0.0 };
    ((px - a.0 - dx * t).powi(2) + (py - a.1 - dy * t).powi(2)).sqrt()
}

impl Paint {
    fn blank(&mut self, w: i32, h: i32) {
        (self.w, self.h) = (w, h);
        self.px = vec![255; (w * h * 4) as usize];
        self.undo.clear();
        self.redo.clear();
        self.sel = None;
        self.float = None;
        self.changed = true;
        self.dirty = false;
        self.fit();
    }

    fn fit(&mut self) {
        let (vw, vh) = self.view;
        let k = appkit::k();
        self.zoom = ((vw - 40.0) / self.w as f32).min((vh - 40.0) / self.h as f32).min(1.0 / k).max(0.02);
        self.pan = (0.0, 0.0);
    }

    /// Left top corner of the picture on screen
    fn origin(&self) -> (f32, f32) {
        let (vw, vh) = self.view;
        (SIDE + (vw - self.w as f32 * self.zoom) / 2.0 + self.pan.0, TOP + (vh - self.h as f32 * self.zoom) / 2.0 + self.pan.1)
    }

    fn to_px(&self, x: f32, y: f32) -> (f32, f32) {
        let o = self.origin();
        ((x - o.0) / self.zoom, (y - o.1) / self.zoom)
    }

    fn blend(&mut self, x: i32, y: i32, c: [f32; 3], a: f32) {
        if a <= 0.0 || x < 0 || y < 0 || x >= self.w || y >= self.h {
            return;
        }
        let i = ((y * self.w + x) * 4) as usize;
        for j in 0..3 {
            let o = self.px[i + j] as f32;
            self.px[i + j] = (o + (c[j] - o) * a).round() as u8;
        }
        self.px[i + 3] = 255;
    }

    fn touch(&mut self, r: Rc) {
        let d = &mut self.dirty_rc;
        *d = (d.0.min(r.0), d.1.min(r.1), d.2.max(r.2), d.3.max(r.3));
        self.changed = true;
    }

    fn begin(&mut self) {
        self.base = Some(self.px.clone());
        self.dirty_rc = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    }

    /// Keep what the change replaced
    fn commit(&mut self) {
        let Some(base) = self.base.take() else { return };
        let d = self.dirty_rc;
        let r = (d.0.max(0), d.1.max(0), d.2.min(self.w), d.3.min(self.h));
        if r.2 <= r.0 || r.3 <= r.1 {
            return;
        }
        let px = cut(&base, self.w, r);
        self.push(Undo { size: (self.w, self.h), at: r, px });
    }

    fn push(&mut self, u: Undo) {
        self.undo.push(u);
        self.redo.clear();
        // at most 60 steps and about 300 MB
        while self.undo.len() > 60 || self.undo.iter().map(|u| u.px.len()).sum::<usize>() > 300_000_000 {
            self.undo.remove(0);
        }
        self.dirty = true;
        self.changed = true;
        self.title();
    }

    fn whole(&mut self) {
        let u = Undo { size: (self.w, self.h), at: (0, 0, self.w, self.h), px: self.px.clone() };
        self.push(u);
    }

    fn step(&mut self, back: bool) {
        self.drop_float();
        let Some(u) = (if back { self.undo.pop() } else { self.redo.pop() }) else { return };
        let whole = u.size != (self.w, self.h) || u.at == (0, 0, u.size.0, u.size.1);
        let other = if whole {
            let o = Undo { size: (self.w, self.h), at: (0, 0, self.w, self.h), px: std::mem::replace(&mut self.px, u.px) };
            (self.w, self.h) = u.size;
            o
        } else {
            let o = Undo { size: u.size, at: u.at, px: cut(&self.px, self.w, u.at) };
            put(&mut self.px, self.w, self.h, &u.px, u.at);
            o
        };
        if back { &mut self.redo } else { &mut self.undo }.push(other);
        self.sel = None;
        self.changed = true;
        self.dirty = true;
        self.title();
    }

    fn stroke(&mut self, a: (f32, f32), b: (f32, f32), c: [f32; 3], size: f32) {
        let r = size / 2.0;
        let n = norm(a, b);
        let e = r.ceil() as i32 + 1;
        let rc = ((n.0 - e).max(0), (n.1 - e).max(0), (n.2 + e).min(self.w), (n.3 + e).min(self.h));
        for y in rc.1..rc.3 {
            for x in rc.0..rc.2 {
                let d = seg(x as f32 + 0.5, y as f32 + 0.5, a, b);
                self.blend(x, y, c, (r - d + 0.5).clamp(0.0, 1.0));
            }
        }
        self.touch(rc);
    }

    /// Shapes are drawn again from the untouched picture on every move
    fn shape(&mut self, a: (f32, f32), mut b: (f32, f32), square: bool) {
        if let Some(base) = &self.base {
            let r = self.dirty_rc;
            if r.2 > r.0 {
                let r = (r.0.max(0), r.1.max(0), r.2.min(self.w), r.3.min(self.h));
                if r.2 > r.0 && r.3 > r.1 {
                    let old = cut(base, self.w, r);
                    put(&mut self.px, self.w, self.h, &old, r);
                }
            }
        }
        if square {
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            if matches!(self.tool, Tool::Line | Tool::Arrow) {
                let l = (dx * dx + dy * dy).sqrt();
                let t = (dy.atan2(dx) / std::f32::consts::FRAC_PI_4).round() * std::f32::consts::FRAC_PI_4;
                b = (a.0 + l * t.cos(), a.1 + l * t.sin());
            } else {
                let m = dx.abs().max(dy.abs());
                b = (a.0 + m * if dx < 0.0 { -1.0 } else { 1.0 }, a.1 + m * if dy < 0.0 { -1.0 } else { 1.0 });
            }
        }
        let c = bgr(self.color);
        let size = self.size;
        match self.tool {
            Tool::Line => self.stroke(a, b, c, size),
            Tool::Arrow => {
                self.stroke(a, b, c, size);
                let t = (b.1 - a.1).atan2(b.0 - a.0);
                let l = (size * 4.0).max(14.0);
                for d in [2.6f32, -2.6] {
                    self.stroke(b, (b.0 + l * (t + d).cos(), b.1 + l * (t + d).sin()), c, size);
                }
            }
            _ => {
                let n = norm(a, b);
                let e = (size / 2.0).ceil() as i32 + 1;
                let rc = ((n.0 - e).max(0), (n.1 - e).max(0), (n.2 + e).min(self.w), (n.3 + e).min(self.h));
                let (cx, cy) = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
                let (hw, hh) = (((b.0 - a.0) / 2.0).abs(), ((b.1 - a.1) / 2.0).abs());
                let round = if self.tool == Tool::Round { hw.min(hh) * 0.3 } else { 0.0 };
                for y in rc.1..rc.3 {
                    for x in rc.0..rc.2 {
                        let (px, py) = ((x as f32 + 0.5 - cx).abs(), (y as f32 + 0.5 - cy).abs());
                        // signed distance to the outline (negative inside)
                        let d = if self.tool == Tool::Ellipse {
                            let (rx, ry) = (hw.max(0.5), hh.max(0.5));
                            let q = ((px / rx).powi(2) + (py / ry).powi(2)).sqrt();
                            let g = ((px / (rx * rx)).powi(2) + (py / (ry * ry)).powi(2)).sqrt();
                            if g > 0.0 { q * (q - 1.0) / g } else { -rx.min(ry) }
                        } else {
                            let (qx, qy) = (px - hw + round, py - hh + round);
                            (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - round
                        };
                        let cov = if self.filled { 0.5 - d } else { size / 2.0 - d.abs() + 0.5 };
                        self.blend(x, y, c, cov.clamp(0.0, 1.0));
                    }
                }
                self.touch(rc);
            }
        }
    }

    fn fill(&mut self, x: i32, y: i32) {
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            return;
        }
        let at = |p: &[u8], i: usize| [p[i * 4] as i32, p[i * 4 + 1] as i32, p[i * 4 + 2] as i32];
        let (w, h) = (self.w as usize, self.h as usize);
        let start = y as usize * w + x as usize;
        let from = at(&self.px, start);
        let c = bgr(self.color);
        let close = |a: [i32; 3]| (0..3).all(|j| (a[j] - from[j]).abs() <= 24);
        self.begin();
        let mut seen = vec![false; w * h];
        let mut todo = vec![start];
        seen[start] = true;
        let mut rc = (x, y, x + 1, y + 1);
        while let Some(i) = todo.pop() {
            let (px, py) = ((i % w) as i32, (i / w) as i32);
            rc = (rc.0.min(px), rc.1.min(py), rc.2.max(px + 1), rc.3.max(py + 1));
            for j in 0..3 {
                self.px[i * 4 + j] = c[j] as u8;
            }
            let mut go = |n: usize, px: &[u8]| {
                if !seen[n] && close(at(px, n)) {
                    seen[n] = true;
                    todo.push(n);
                }
            };
            if px > 0 {
                go(i - 1, &self.px);
            }
            if (px as usize) < w - 1 {
                go(i + 1, &self.px);
            }
            if py > 0 {
                go(i - w, &self.px);
            }
            if (py as usize) < h - 1 {
                go(i + w, &self.px);
            }
        }
        self.touch(rc);
        self.commit();
    }

    fn type_text(&mut self, x: f32, y: f32) {
        let Some(t) = popup::prompt(Some(self.hwnd), "Text", "", "Insert").filter(|t| !t.trim().is_empty()) else { return };
        let size = (self.size * 3.0).max(14.0);
        let Ok(mut s) = Surface::new(1.0) else { return };
        let tw = s.measure(&t, size, 400).ceil() as i32 + 8;
        let th = (size * 1.5).ceil() as i32;
        if tw > 12000 || s.begin(tw, th).is_err() {
            return;
        }
        s.raw = true;
        s.text(&t, 2.0, 0.0, tw as f32, th as f32, size, 400, rgb(self.color), Align::L);
        s.finish();
        // floats first, so it can be moved into place
        self.drop_float();
        let (x, y) = (x as i32, y as i32 - th / 2);
        self.float = Some(((x, y, x + tw, y + th), s.pixels(tw, th)));
        self.tool = Tool::Select;
        self.changed = true;
    }

    /// Put floating pixels down
    fn drop_float(&mut self) {
        let Some((r, px)) = self.float.take() else { return };
        if self.base.is_none() {
            self.begin();
        }
        over(&mut self.px, self.w, self.h, &px, r);
        self.touch(r);
        self.commit();
        self.sel = None;
    }

    /// Selected pixels
    fn grab(&self) -> Option<(i32, i32, Vec<u8>)> {
        if let Some((r, p)) = &self.float {
            return Some((r.2 - r.0, r.3 - r.1, p.clone()));
        }
        self.sel.map(|r| (r.2 - r.0, r.3 - r.1, cut(&self.px, self.w, r)))
    }

    fn erase_sel(&mut self) {
        if self.float.take().is_some() {
            // the place it was lifted from stays empty
            self.commit();
        } else if let Some(r) = self.sel {
            self.begin();
            put(&mut self.px, self.w, self.h, &vec![255; ((r.2 - r.0) * (r.3 - r.1) * 4) as usize], r);
            self.touch(r);
            self.commit();
        }
        self.sel = None;
        self.changed = true;
    }

    fn copy(&self, all: bool) {
        if let Some((w, h, mut p)) = self.grab().or_else(|| all.then(|| (self.w, self.h, self.px.clone()))) {
            // see-through parts become white
            for q in p.chunks_exact_mut(4) {
                let a = 255 - q[3];
                q[..3].iter_mut().for_each(|c| *c = c.saturating_add(a));
                q[3] = 255;
            }
            clip::set_image(self.hwnd, w as u32, h as u32, &p);
        }
    }

    fn paste(&mut self) {
        let Some((w, h, p)) = clip::get_image(self.hwnd) else { return };
        self.drop_float();
        let (w, h) = (w as i32, h as i32);
        if w > self.w || h > self.h {
            let (nw, nh) = (w.max(self.w), h.max(self.h));
            self.resize(nw, nh, false);
        }
        self.float = Some(((0, 0, w, h), p));
        self.sel = None;
        self.tool = Tool::Select;
        self.changed = true;
    }

    fn resize(&mut self, w: i32, h: i32, scale: bool) {
        self.drop_float();
        self.whole();
        let old = std::mem::replace(&mut self.px, vec![255; (w * h * 4) as usize]);
        let (ow, oh) = (self.w, self.h);
        (self.w, self.h) = (w, h);
        if scale {
            let (fx, fy) = (ow as f32 / w as f32, oh as f32 / h as f32);
            for y in 0..h {
                for x in 0..w {
                    let (sx, sy) = (((x as f32 + 0.5) * fx - 0.5).clamp(0.0, ow as f32 - 1.0), ((y as f32 + 0.5) * fy - 0.5).clamp(0.0, oh as f32 - 1.0));
                    let (x0, y0) = (sx as i32, sy as i32);
                    let (x1, y1) = ((x0 + 1).min(ow - 1), (y0 + 1).min(oh - 1));
                    let (tx, ty) = (sx - x0 as f32, sy - y0 as f32);
                    let g = |x: i32, y: i32, c: usize| old[((y * ow + x) * 4) as usize + c] as f32;
                    let o = ((y * w + x) * 4) as usize;
                    for c in 0..3 {
                        let a = g(x0, y0, c) * (1.0 - tx) + g(x1, y0, c) * tx;
                        let b = g(x0, y1, c) * (1.0 - tx) + g(x1, y1, c) * tx;
                        self.px[o + c] = (a * (1.0 - ty) + b * ty).round() as u8;
                    }
                }
            }
        } else {
            put(&mut self.px, w, h, &old, (0, 0, ow, oh));
        }
        self.changed = true;
        self.fit();
    }

    /// Turn (90 degrees clockwise) or mirror
    fn turn(&mut self, how: u8) {
        self.drop_float();
        self.whole();
        let (w, h) = (self.w, self.h);
        let (nw, nh) = if how == 0 { (h, w) } else { (w, h) };
        let mut out = vec![255u8; self.px.len()];
        for y in 0..h {
            for x in 0..w {
                let (nx, ny) = match how {
                    0 => (h - 1 - y, x),
                    1 => (w - 1 - x, y),
                    _ => (x, h - 1 - y),
                };
                let (i, o) = (((y * w + x) * 4) as usize, ((ny * nw + nx) * 4) as usize);
                out[o..o + 4].copy_from_slice(&self.px[i..i + 4]);
            }
        }
        self.px = out;
        (self.w, self.h) = (nw, nh);
        self.sel = None;
        self.changed = true;
        self.fit();
    }

    fn crop(&mut self) {
        let Some(r) = self.sel else { return };
        self.drop_float();
        self.whole();
        self.px = cut(&self.px, self.w, r);
        (self.w, self.h) = (r.2 - r.0, r.3 - r.1);
        self.sel = None;
        self.changed = true;
        self.fit();
    }

    fn title(&self) {
        let n = self.file.as_ref().and_then(|f| f.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "Untitled".into());
        appkit::set_title(self.hwnd, &format!("{n}{}", if self.dirty { " \u{2022}" } else { "" }));
    }

    fn open(&mut self, p: &Path) {
        match crate::foto::read(p) {
            Ok(mut i) => {
                for q in i.buf.chunks_exact_mut(4) {
                    let a = 255 - q[3];
                    q[..3].iter_mut().for_each(|c| *c = c.saturating_add(a));
                    q[3] = 255;
                }
                self.blank(i.w as i32, i.h as i32);
                self.px = i.buf;
                self.file = Some(p.to_path_buf());
                self.title();
            }
            Err(e) => appkit::warn(self.hwnd, &e),
        }
    }

    fn save(&mut self, ask: bool) -> bool {
        self.drop_float();
        let p = match &self.file {
            Some(f) if !ask => f.clone(),
            _ => match appkit::save_file(self.hwnd, "Untitled.png", &[("Pictures", "*.png;*.jpg;*.jpeg;*.bmp;*.tif")], "png") {
                Some(p) => PathBuf::from(p),
                None => return false,
            },
        };
        match crate::foto::save(&p, self.w as u32, self.h as u32, &self.px) {
            Ok(()) => {
                self.file = Some(p);
                self.dirty = false;
                self.title();
                true
            }
            Err(e) => {
                appkit::warn(self.hwnd, &format!("The picture could not be saved. {e}"));
                false
            }
        }
    }

    /// Unsaved changes: save, throw away, or stay
    fn leave(&mut self) -> bool {
        if !self.dirty && self.float.is_none() {
            return true;
        }
        match appkit::ask3(self.hwnd, "Do you want to save the changes to this picture?") {
            1 => self.save(false),
            2 => true,
            _ => false,
        }
    }

    fn file_menu(&mut self) {
        let p = self.under(H_FILE);
        match menu::show(&[Entry::Item(1, "New\tCtrl+N"), Entry::Item(2, "Open\u{2026}\tCtrl+O"), Entry::Sep, Entry::Item(3, "Save\tCtrl+S"), Entry::Item(4, "Save As\u{2026}")], p.0, p.1, false) {
            1 => self.new_file(),
            2 => self.ask_open(),
            3 => drop(self.save(false)),
            4 => drop(self.save(true)),
            _ => {}
        }
    }

    fn new_file(&mut self) {
        if self.leave() {
            self.file = None;
            self.blank(1280, 800);
            self.title();
        }
    }

    fn ask_open(&mut self) {
        if self.leave() {
            if let Some(p) = appkit::open_file(self.hwnd, &[("Pictures", "*.png;*.jpg;*.jpeg;*.bmp;*.gif;*.webp;*.tif;*.tiff;*.jfif")]) {
                self.open(Path::new(&p));
            }
        }
    }

    fn image_menu(&mut self) {
        let p = self.under(H_IMAGE);
        let mut e = Vec::new();
        if self.sel.is_some() {
            e.extend([Entry::Item(1, "Crop to Selection"), Entry::Sep]);
        }
        e.extend([Entry::Item(2, "Resize Picture\u{2026}"), Entry::Item(3, "Canvas Size\u{2026}"), Entry::Sep, Entry::Item(4, "Turn Right"), Entry::Item(5, "Flip Horizontally"), Entry::Item(6, "Flip Vertically")]);
        match menu::show(&e, p.0, p.1, false) {
            1 => self.crop(),
            n @ (2 | 3) => {
                let q = if n == 2 { "Picture size in pixels (width x height)" } else { "Canvas size in pixels (width x height)" };
                if let Some(t) = popup::prompt(Some(self.hwnd), q, &format!("{} x {}", self.w, self.h), "Apply") {
                    let v: Vec<i32> = t.split(|c: char| !c.is_ascii_digit()).filter_map(|x| x.parse().ok()).collect();
                    match v.as_slice() {
                        [w, h] if (1..=12000).contains(w) && (1..=12000).contains(h) => self.resize(*w, *h, n == 2),
                        _ => appkit::warn(self.hwnd, "Enter two numbers from 1 to 12000, for example 1280 x 800."),
                    }
                }
            }
            4 => self.turn(0),
            5 => self.turn(1),
            6 => self.turn(2),
            _ => {}
        }
    }

    /// Screen position below a toolbar button
    fn under(&self, id: u32) -> (i32, i32) {
        let x = if id == H_FILE { 12.0 } else { 84.0 };
        let mut p = POINT { x: (x * appkit::k()) as i32, y: ((TOP - 6.0) * appkit::k()) as i32 + appkit::top_px(self.hwnd) };
        unsafe {
            let _ = windows::Win32::Graphics::Gdi::ClientToScreen(self.hwnd, &mut p);
        }
        (p.x, p.y)
    }

    fn set_size(&mut self, x: f32) {
        self.size = (1.0 + ((x - 360.0) / 150.0).clamp(0.0, 1.0) * 59.0).round();
    }
}

/// Copy a part of a picture out
fn cut(p: &[u8], w: i32, r: Rc) -> Vec<u8> {
    let mut o = Vec::with_capacity(((r.2 - r.0) * (r.3 - r.1) * 4) as usize);
    for y in r.1..r.3 {
        let i = ((y * w + r.0) * 4) as usize;
        o.extend_from_slice(&p[i..i + ((r.2 - r.0) * 4) as usize]);
    }
    o
}

/// Copy pixels in, clipped to the picture
fn put(p: &mut [u8], w: i32, h: i32, src: &[u8], r: Rc) {
    let sw = r.2 - r.0;
    let (x0, x1) = (r.0.max(0), r.2.min(w));
    if x1 <= x0 {
        return;
    }
    for y in r.1.max(0)..r.3.min(h) {
        let (o, i) = (((y * w + x0) * 4) as usize, (((y - r.1) * sw + x0 - r.0) * 4) as usize);
        let n = ((x1 - x0) * 4) as usize;
        p[o..o + n].copy_from_slice(&src[i..i + n]);
    }
}

/// Draw premultiplied pixels on top
fn over(p: &mut [u8], w: i32, h: i32, src: &[u8], r: Rc) {
    let sw = r.2 - r.0;
    for y in r.1.max(0)..r.3.min(h) {
        for x in r.0.max(0)..r.2.min(w) {
            let (o, i) = (((y * w + x) * 4) as usize, (((y - r.1) * sw + x - r.0) * 4) as usize);
            let a = 255 - src[i + 3] as u32;
            for c in 0..3 {
                p[o + c] = (src[i + c] as u32 + (p[o + c] as u32 * a + 127) / 255).min(255) as u8;
            }
        }
    }
}

impl App for Paint {
    fn render(&mut self, s: &mut Surface, w: f32, h: f32) {
        self.kit.hits.clear();
        let view = (w - SIDE, h - TOP - FOOT);
        if self.view != view {
            let first = self.view.0 == 0.0;
            self.view = view;
            if first {
                self.fit();
            }
        }
        s.rrect(0.0, 0.0, w, h, 0.0, rgb(0x161617));
        if self.changed {
            self.changed = false;
            let mut buf = self.px.clone();
            if let Some((r, p)) = &self.float {
                over(&mut buf, self.w, self.h, p, *r);
            }
            self.shot = Arc::new(Px { w: self.w as u32, h: self.h as u32, buf });
            s.forget("canvas");
        }
        let (ox, oy) = self.origin();
        let z = self.zoom;
        s.clip(SIDE, TOP, view.0, view.1);
        s.shadow(ox, oy, self.w as f32 * z, self.h as f32 * z, 0.0, 12.0, 0.35);
        s.fast = z * appkit::k() >= 1.0;
        s.image("canvas", &self.shot, ox, oy, self.w as f32 * z, self.h as f32 * z);
        s.fast = false;
        if let Some(r) = self.float.as_ref().map(|f| f.0).or(self.sel) {
            let (x, y, rw, rh) = (ox + r.0 as f32 * z, oy + r.1 as f32 * z, (r.2 - r.0) as f32 * z, (r.3 - r.1) as f32 * z);
            s.raw = true;
            s.rrect_line(x, y, rw, rh, 0.0, (0.0, 0.0, 0.0, 0.7), 2.5);
            s.rrect_line(x, y, rw, rh, 0.0, (1.0, 1.0, 1.0, 1.0), 1.0);
            s.raw = false;
        }
        // brush outline under the pointer
        let (mx, my) = self.kit.mouse;
        if matches!(self.tool, Tool::Brush | Tool::Eraser) && mx > SIDE && my > TOP && my < h - FOOT {
            let d = self.size * z;
            s.raw = true;
            s.rrect_line(mx - d / 2.0, my - d / 2.0, d, d, d / 2.0, (0.0, 0.0, 0.0, 0.6), 2.0);
            s.rrect_line(mx - d / 2.0, my - d / 2.0, d, d, d / 2.0, (1.0, 1.0, 1.0, 0.9), 1.0);
            s.raw = false;
        }
        s.unclip();

        // toolbar
        s.rrect(SIDE, 0.0, w - SIDE, TOP, 0.0, BG);
        s.line(SIDE, TOP - 0.5, w, TOP - 0.5, LINE, 1.0);
        let hov = self.kit.hover;
        for (id, x, bw, l) in [(H_FILE, SIDE + 12.0, 60.0, "File"), (H_IMAGE, SIDE + 78.0, 72.0, "Image")] {
            s.rrect(x, 11.0, bw, 30.0, 15.0, alpha(FG, if hov == Some(id) { 0.14 } else { 0.07 }));
            s.text(l, x + 12.0, 11.0, bw - 30.0, 30.0, 13.0, 600, FG, Align::L);
            s.glyph('\u{E70D}', x + bw - 22.0, 11.0, 16.0, 30.0, 8.0, DIM);
            self.kit.hits.add(id, x, 11.0, bw, 30.0);
        }
        for (id, x, g, on) in [(H_UNDO, SIDE + 158.0, '\u{E7A7}', !self.undo.is_empty()), (H_REDO, SIDE + 190.0, '\u{E7A6}', !self.redo.is_empty()), (H_COPY, SIDE + 222.0, '\u{E8C8}', true), (H_SAVE, SIDE + 254.0, '\u{E74E}', self.dirty)] {
            appkit::icon_button(s, x, 11.0, 30.0, g, hov == Some(id), on);
            self.kit.hits.add(id, x, 11.0, 30.0, 30.0);
        }
        s.text("Size", SIDE + 294.0, 11.0, 34.0, 30.0, 12.0, 500, DIM, Align::L);
        appkit::slider(s, SIDE + 328.0, 14.0, 110.0, (self.size - 1.0) / 59.0, hov == Some(H_SIZE));
        self.kit.hits.add(H_SIZE, SIDE + 320.0, 11.0, 126.0, 30.0);
        s.text(&format!("{} px", self.size), SIDE + 446.0, 11.0, 46.0, 30.0, 12.0, 500, FG, Align::L);
        appkit::segmented(s, SIDE + 490.0, 12.0, 116.0, &["Outline", "Filled"], self.filled as usize, None);
        self.kit.hits.add(H_SHAPE, SIDE + 490.0, 12.0, 116.0, 28.0);

        // tools and colours
        crate::ui::side(s, SIDE, h);
        for (i, (t, g, _)) in TOOLS.iter().enumerate() {
            let (x, y) = (12.0 + (i % 2) as f32 * 44.0, TOP + 10.0 + (i / 2) as f32 * 40.0);
            let id = H_TOOL + i as u32;
            let on = *t == self.tool;
            if on || hov == Some(id) {
                s.rrect(x, y, 40.0, 36.0, 9.0, if on { ACCENT } else { alpha(FG, 0.1) });
            }
            let ink = if on { crate::gfx::on_accent() } else { FG };
            let (l, tp) = (x + 11.0, y + 10.0);
            match t {
                Tool::Line => s.line(l, tp + 16.0, l + 18.0, tp, ink, 2.0),
                Tool::Arrow => {
                    s.line(l, tp + 16.0, l + 18.0, tp, ink, 2.0);
                    s.line(l + 18.0, tp, l + 9.0, tp + 1.0, ink, 2.0);
                    s.line(l + 18.0, tp, l + 16.0, tp + 9.0, ink, 2.0);
                }
                Tool::Rect => s.rrect_line(l, tp + 1.0, 18.0, 14.0, 0.0, ink, 1.8),
                Tool::Round => s.rrect_line(l, tp + 1.0, 18.0, 14.0, 5.0, ink, 1.8),
                Tool::Ellipse => s.rrect_line(l, tp, 18.0, 16.0, 8.0, ink, 1.8),
                _ => s.glyph(*g, x, y, 40.0, 36.0, 15.0, ink),
            }
            self.kit.hits.add(id, x, y, 40.0, 36.0);
        }
        let cy = TOP + 10.0 + 6.0 * 40.0 + 12.0;
        s.raw = true;
        s.rrect(12.0, cy, 84.0, 30.0, 9.0, rgb(self.color));
        s.rrect_line(12.5, cy + 0.5, 83.0, 29.0, 8.5, (0.5, 0.5, 0.5, 0.6), 1.0);
        s.raw = false;
        self.kit.hits.add(H_CUSTOM, 12.0, cy, 84.0, 30.0);
        for (i, c) in COLORS.iter().enumerate() {
            let (x, y) = (14.0 + (i % 4) as f32 * 21.0, cy + 42.0 + (i / 4) as f32 * 21.0);
            let id = H_COLOR + i as u32;
            s.raw = true;
            s.circle(x + 8.5, y + 8.5, if hov == Some(id) { 9.5 } else { 8.0 }, rgb(*c));
            s.rrect_line(x + 0.5, y + 0.5, 16.0, 16.0, 8.0, (0.5, 0.5, 0.5, 0.5), 1.0);
            s.raw = false;
            self.kit.hits.add(id, x - 2.0, y - 2.0, 21.0, 21.0);
        }
        // footer
        s.rrect(SIDE, h - FOOT, w - SIDE, FOOT, 0.0, BG);
        s.line(SIDE, h - FOOT + 0.5, w, h - FOOT + 0.5, LINE, 1.0);
        let tip = hov.and_then(|h| h.checked_sub(H_TOOL)).and_then(|i| TOOLS.get(i as usize)).map(|t| t.2.to_string()).unwrap_or_else(|| format!("{} \u{00D7} {} px", self.w, self.h));
        s.text(&tip, SIDE + 14.0, h - FOOT, 300.0, FOOT, 12.0, 400, DIM, Align::L);
        s.text(&format!("{}%", (z * appkit::k() * 100.0).round()), w - 114.0, h - FOOT, 100.0, FOOT, 12.0, 400, DIM, Align::R);
        let _ = ui::GREEN;
    }

    fn tick(&mut self) -> bool {
        self.kit.tick()
    }

    fn close(&mut self) -> bool {
        self.leave()
    }

    fn handle(&mut self, hwnd: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
        let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
        if m != WM_MOUSEWHEEL {
            if let Some(r) = self.kit.common(hwnd, m, wp, lp) {
                return Some(r);
            }
        }
        let (x, y) = appkit::mouse(lp);
        let p = self.to_px(x, y);
        let on_canvas = x > SIDE && y > TOP && y < TOP + self.view.1;
        match m {
            WM_MOUSEWHEEL => {
                let d = ((wp.0 >> 16) & 0xffff) as i16 as f32 / 120.0;
                if ctrl {
                    let (mx, my) = self.kit.mouse;
                    let a = self.to_px(mx, my);
                    self.zoom = (self.zoom * 1.2f32.powf(d)).clamp(0.02, 32.0);
                    let b = self.to_px(mx, my);
                    self.pan.0 += (b.0 - a.0) * self.zoom;
                    self.pan.1 += (b.1 - a.1) * self.zoom;
                } else if shift {
                    self.pan.0 += d * 60.0;
                } else {
                    self.pan.1 += d * 60.0;
                }
                // part of the picture stays in view
                let (hw, hh) = ((self.w as f32 * self.zoom + self.view.0) / 2.0 - 40.0, (self.h as f32 * self.zoom + self.view.1) / 2.0 - 40.0);
                self.pan = (self.pan.0.clamp(-hw, hw), self.pan.1.clamp(-hh, hh));
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                if self.kit.clicked(lp) == Some(H_SIZE) {
                    self.slide = true;
                    self.set_size(x);
                    unsafe { SetCapture(hwnd) };
                } else if on_canvas && self.kit.clicked(lp).is_none() {
                    match self.tool {
                        Tool::Fill => self.fill(p.0.floor() as i32, p.1.floor() as i32),
                        Tool::Pick => {
                            let (px, py) = (p.0.floor() as i32, p.1.floor() as i32);
                            if px >= 0 && py >= 0 && px < self.w && py < self.h {
                                let i = ((py * self.w + px) * 4) as usize;
                                self.color = (self.px[i + 2] as u32) << 16 | (self.px[i + 1] as u32) << 8 | self.px[i] as u32;
                                self.tool = Tool::Brush;
                            }
                        }
                        Tool::Text => self.type_text(p.0, p.1),
                        Tool::Select => {
                            let r = self.float.as_ref().map(|f| f.0).or(self.sel);
                            let inside = r.map(|r| p.0 >= r.0 as f32 && p.0 < r.2 as f32 && p.1 >= r.1 as f32 && p.1 < r.3 as f32).unwrap_or(false);
                            if inside {
                                if self.float.is_none() {
                                    if let Some(r) = self.sel.take() {
                                        // lift the selection
                                        self.begin();
                                        let px = cut(&self.px, self.w, r);
                                        put(&mut self.px, self.w, self.h, &vec![255; px.len()], r);
                                        self.touch(r);
                                        self.float = Some((r, px));
                                    }
                                }
                                self.moving = Some(p);
                            } else {
                                self.drop_float();
                                self.sel = None;
                                self.from = p;
                                self.moving = None;
                                self.last = p;
                                self.base = None;
                            }
                            unsafe { SetCapture(hwnd) };
                        }
                        _ => {
                            self.begin();
                            self.from = p;
                            self.last = p;
                            match self.tool {
                                Tool::Brush => self.stroke(p, p, bgr(self.color), self.size),
                                Tool::Eraser => self.stroke(p, p, [255.0; 3], self.size),
                                _ => {}
                            }
                            unsafe { SetCapture(hwnd) };
                        }
                    }
                }
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_MOUSEMOVE => {
                let held = unsafe { GetCapture() } == hwnd;
                if self.slide {
                    self.set_size(x);
                } else if held {
                    match self.tool {
                        Tool::Brush => self.stroke(self.last, p, bgr(self.color), self.size),
                        Tool::Eraser => self.stroke(self.last, p, [255.0; 3], self.size),
                        Tool::Select => {
                            if let (Some(a), Some((r, _))) = (self.moving, self.float.as_mut()) {
                                let (dx, dy) = ((p.0 - a.0).round() as i32, (p.1 - a.1).round() as i32);
                                *r = (r.0 + dx, r.1 + dy, r.2 + dx, r.3 + dy);
                                self.moving = Some((a.0 + dx as f32, a.1 + dy as f32));
                                self.changed = true;
                            } else {
                                let r = norm(self.from, p);
                                let r = (r.0.max(0), r.1.max(0), r.2.min(self.w), r.3.min(self.h));
                                self.sel = (r.2 - r.0 > 1 && r.3 - r.1 > 1).then_some(r);
                            }
                        }
                        _ => self.shape(self.from, p, shift),
                    }
                    self.last = p;
                }
                if held || matches!(self.tool, Tool::Brush | Tool::Eraser) {
                    appkit::redraw(hwnd);
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                let held = unsafe { GetCapture() } == hwnd;
                if held {
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    if !self.slide && self.tool != Tool::Select {
                        self.commit();
                    }
                    self.slide = false;
                    self.moving = None;
                    appkit::redraw(hwnd);
                    return Some(LRESULT(0));
                }
                match self.kit.clicked(lp) {
                    Some(H_FILE) => self.file_menu(),
                    Some(H_IMAGE) => self.image_menu(),
                    Some(H_UNDO) => self.step(true),
                    Some(H_REDO) => self.step(false),
                    Some(H_COPY) => self.copy(true),
                    Some(H_SAVE) => drop(self.save(false)),
                    Some(H_SHAPE) => self.filled = !self.filled,
                    Some(H_CUSTOM) => {
                        if let Some(t) = popup::prompt(Some(hwnd), "Color code (for example #3366FF)", &format!("#{:06X}", self.color), "Use") {
                            match u32::from_str_radix(t.trim().trim_start_matches('#'), 16) {
                                Ok(c) if t.trim().trim_start_matches('#').len() == 6 => self.color = c,
                                _ => appkit::warn(hwnd, "Enter six digits, for example #3366FF."),
                            }
                        }
                    }
                    Some(n) if (H_COLOR..H_COLOR + 20).contains(&n) => self.color = COLORS[(n - H_COLOR) as usize],
                    Some(n) if (H_TOOL..H_TOOL + 11).contains(&n) => {
                        self.drop_float();
                        self.sel = None;
                        self.tool = TOOLS[(n - H_TOOL) as usize].0;
                    }
                    _ => {}
                }
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_KEYDOWN => {
                match VIRTUAL_KEY(wp.0 as u16) {
                    VK_Z if ctrl && shift => self.step(false),
                    VK_Z if ctrl => self.step(true),
                    VK_Y if ctrl => self.step(false),
                    VK_S if ctrl => drop(self.save(shift)),
                    VK_O if ctrl => self.ask_open(),
                    VK_N if ctrl => self.new_file(),
                    VK_C if ctrl => self.copy(false),
                    VK_X if ctrl => {
                        self.copy(false);
                        self.erase_sel();
                    }
                    VK_V if ctrl => self.paste(),
                    VK_A if ctrl => {
                        self.drop_float();
                        self.tool = Tool::Select;
                        self.sel = Some((0, 0, self.w, self.h));
                    }
                    VK_0 if ctrl => self.fit(),
                    VK_DELETE => self.erase_sel(),
                    VK_ESCAPE => {
                        self.drop_float();
                        self.sel = None;
                    }
                    VK_OEM_4 => self.size = (self.size - 1.0).max(1.0),
                    VK_OEM_6 => self.size = (self.size + 1.0).min(60.0),
                    _ => return None,
                }
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            _ => None,
        }
    }
}

pub fn main(file: Option<String>) {
    appkit::run(Spec { kind: Kind::Paint, title: "Untitled".into(), w: 1100.0, h: 740.0, min: (720.0, 560.0), resizable: true }, |hwnd| {
        let mut p = Paint {
            hwnd,
            kit: Kit::default(),
            w: 1,
            h: 1,
            px: Vec::new(),
            shot: Arc::new(Px { w: 1, h: 1, buf: vec![255; 4] }),
            changed: true,
            undo: Vec::new(),
            redo: Vec::new(),
            base: None,
            dirty_rc: (0, 0, 0, 0),
            tool: Tool::Brush,
            color: 0,
            size: 6.0,
            filled: false,
            zoom: 1.0,
            pan: (0.0, 0.0),
            view: (0.0, 0.0),
            from: (0.0, 0.0),
            last: (0.0, 0.0),
            sel: None,
            float: None,
            moving: None,
            slide: false,
            file: None,
            dirty: false,
        };
        p.blank(1280, 800);
        if let Some(f) = file.filter(|f| Path::new(f).is_file()) {
            p.open(Path::new(&f));
        }
        Box::new(p)
    });
}
