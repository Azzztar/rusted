//! Foto: penampil gambar ringan. Zoom halus dengan roda mouse, geser dengan seret, panah untuk
//! foto sebelumnya/berikutnya di folder yang sama, putar, layar penuh, hapus ke Tempat Sampah.
use crate::appkit::{self, App, Hits, Spec};
use crate::ctx;
use crate::fileops;
use crate::gfx::{alpha, rgb, Align, Px, Surface, DIM, FG};
use crate::icons::Kind;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;
use windows::core::HSTRING;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::*;

pub const EXTS: [&str; 13] = ["jpg", "jpeg", "png", "bmp", "gif", "tif", "tiff", "webp", "heic", "heif", "ico", "jfif", "avif"];
const BG: (f32, f32, f32, f32) = (0.07, 0.07, 0.075, 1.0);

pub fn is_image(p: &Path) -> bool {
    p.extension().map(|e| EXTS.contains(&e.to_string_lossy().to_lowercase().as_str())).unwrap_or(false)
}

#[derive(Clone, Copy, PartialEq)]
enum Btn {
    Prev,
    Next,
    Out,
    In,
    Fit,
    Rotate,
    Delete,
    Full,
}

struct Viewer {
    hwnd: HWND,
    files: Vec<PathBuf>,
    idx: usize,
    /// piksel hasil baca; dilepas setelah jadi bitmap Direct2D supaya memori tidak dobel
    img: Option<Arc<Px>>,
    dims: Option<(u32, u32)>,
    /// ukuran asli (sebelum diperkecil saat dibaca)
    orig: (u32, u32),
    key: String,
    rot: u32,
    fit: bool,
    scale: f32,
    target: f32,
    pan: (f32, f32),
    target_pan: (f32, f32),
    drag: Option<(f32, f32, (f32, f32))>,
    error: Option<String>,
    hits: Hits,
    hover: Option<u32>,
    shown: Instant,
    ui: f32,
    size: (f32, f32),
    full: Option<(WINDOWPLACEMENT, i32)>,
    last_key: String,
}

fn decode(path: &Path, max: u32, rot: u32) -> Result<(Px, (u32, u32)), String> {
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).map_err(|e| e.message())?;
        let dec = wic
            .CreateDecoderFromFilename(&HSTRING::from(path.as_os_str()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)
            .map_err(|_| "This file format is not supported, or the file is damaged.".to_string())?;
        let frame = dec.GetFrame(0).map_err(|e| e.message())?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h).map_err(|e| e.message())?;
        let mut src: IWICBitmapSource = frame.cast().map_err(|e| e.message())?;
        let k = (max as f32 / w.max(h) as f32).min(1.0);
        if k < 1.0 {
            let sc = wic.CreateBitmapScaler().map_err(|e| e.message())?;
            sc.Initialize(&src, ((w as f32 * k) as u32).max(1), ((h as f32 * k) as u32).max(1), WICBitmapInterpolationModeFant).map_err(|e| e.message())?;
            src = sc.cast().map_err(|e| e.message())?;
        }
        if rot % 4 != 0 {
            let r = wic.CreateBitmapFlipRotator().map_err(|e| e.message())?;
            let opt = match rot % 4 {
                1 => WICBitmapTransformRotate90,
                2 => WICBitmapTransformRotate180,
                _ => WICBitmapTransformRotate270,
            };
            r.Initialize(&src, opt).map_err(|e| e.message())?;
            src = r.cast().map_err(|e| e.message())?;
        }
        let conv = wic.CreateFormatConverter().map_err(|e| e.message())?;
        conv.Initialize(&src, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).map_err(|e| e.message())?;
        let (mut cw, mut ch) = (0u32, 0u32);
        conv.GetSize(&mut cw, &mut ch).map_err(|e| e.message())?;
        let mut buf = vec![0u8; (cw * ch * 4) as usize];
        conv.CopyPixels(std::ptr::null(), cw * 4, &mut buf).map_err(|e| e.message())?;
        let orig = if rot % 2 == 1 { (h, w) } else { (w, h) };
        Ok((Px { w: cw, h: ch, buf }, orig))
    }
}

use windows::core::Interface;

impl Viewer {
    fn open(&mut self, path: &Path) {
        let dir = path.parent().map(|p| p.to_path_buf()).unwrap_or_default();
        let mut files: Vec<PathBuf> = std::fs::read_dir(&dir).map(|rd| rd.flatten().map(|e| e.path()).filter(|p| is_image(p)).collect()).unwrap_or_default();
        files.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default());
        self.idx = files.iter().position(|p| p == path).unwrap_or(0);
        if files.is_empty() {
            files.push(path.to_path_buf());
        }
        self.files = files;
        self.rot = 0;
        self.load();
    }

    fn load(&mut self) {
        let Some(p) = self.files.get(self.idx).cloned() else { return };
        let (mon, _) = ctx::screen();
        let max = (((mon.right - mon.left).max(mon.bottom - mon.top)) as f32 * 1.5) as u32;
        let max = max.clamp(2048, 6144);
        match decode(&p, max, self.rot) {
            Ok((px, orig)) => {
                self.dims = Some((px.w, px.h));
                self.img = Some(Arc::new(px));
                self.orig = orig;
                self.error = None;
            }
            Err(e) => {
                self.img = None;
                self.dims = None;
                self.error = Some(e);
            }
        }
        self.key = format!("{}#{}#{}", p.display(), self.rot, self.idx);
        self.fit = true;
        self.pan = (0.0, 0.0);
        self.target_pan = (0.0, 0.0);
        self.scale = self.fit_scale();
        self.target = self.scale;
        let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        appkit::set_title(self.hwnd, &name);
        appkit::redraw(self.hwnd);
    }

    /// Skala layar per piksel gambar yang dibaca
    fn fit_scale(&self) -> f32 {
        let Some((iw, ih)) = self.dims else { return 1.0 };
        let (w, h) = self.size;
        let (iw, ih) = (iw as f32, ih as f32);
        let one = self.one();
        ((w - 40.0) / iw).min((h - 40.0) / ih).min(one).max(0.001)
    }

    /// Skala 100% (satu piksel asli = satu piksel layar)
    fn one(&self) -> f32 {
        let Some((iw, _)) = self.dims else { return 1.0 };
        self.orig.0.max(1) as f32 / iw.max(1) as f32 / appkit::k()
    }

    fn zoom_to(&mut self, s: f32, cx: f32, cy: f32) {
        let one = self.one();
        let s = s.clamp(self.fit_scale().min(one) * 0.5, one * 16.0);
        // titik di bawah kursor tetap di tempat
        let (w, h) = self.size;
        let (ox, oy) = (cx - w / 2.0 - self.target_pan.0, cy - h / 2.0 - self.target_pan.1);
        let k = s / self.target;
        self.target_pan = (self.target_pan.0 - ox * (k - 1.0), self.target_pan.1 - oy * (k - 1.0));
        self.target = s;
        self.fit = false;
        self.clamp_pan();
        ctx::animate();
    }

    fn clamp_pan(&mut self) {
        let Some((iw, ih)) = self.dims else { return };
        let (w, h) = self.size;
        let (iw, ih) = (iw as f32 * self.target, ih as f32 * self.target);
        let mx = ((iw - w) / 2.0).max(0.0);
        let my = ((ih - h) / 2.0).max(0.0);
        self.target_pan = (self.target_pan.0.clamp(-mx, mx), self.target_pan.1.clamp(-my, my));
    }

    fn set_fit(&mut self) {
        self.fit = true;
        self.target = self.fit_scale();
        self.target_pan = (0.0, 0.0);
        ctx::animate();
    }

    fn step(&mut self, d: i32) {
        if self.files.is_empty() {
            return;
        }
        let n = self.files.len() as i32;
        let next = self.idx as i32 + d;
        if !crate::cfg::b("photos_loop") && (next < 0 || next >= n) {
            return;
        }
        self.idx = (next.rem_euclid(n)) as usize;
        self.rot = 0;
        self.load();
    }

    fn delete(&mut self) {
        let Some(p) = self.files.get(self.idx).cloned() else { return };
        if fileops::recycle(self.hwnd, &[p.to_string_lossy().to_string()]) && !p.exists() {
            self.files.remove(self.idx);
            if self.files.is_empty() {
                self.img = None;
                self.dims = None;
                self.error = None;
                appkit::set_title(self.hwnd, "Photos");
                appkit::redraw(self.hwnd);
                return;
            }
            self.idx = self.idx.min(self.files.len() - 1);
            self.load();
        }
    }

    fn fullscreen(&mut self) {
        unsafe {
            match self.full.take() {
                Some((wp, style)) => {
                    SetWindowLongW(self.hwnd, GWL_STYLE, style);
                    let _ = SetWindowPlacement(self.hwnd, &wp);
                    let _ = SetWindowPos(self.hwnd, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED);
                }
                None => {
                    let mut wp = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
                    let _ = GetWindowPlacement(self.hwnd, &mut wp);
                    let style = GetWindowLongW(self.hwnd, GWL_STYLE);
                    self.full = Some((wp, style));
                    let (mon, _) = ctx::screen();
                    SetWindowLongW(self.hwnd, GWL_STYLE, (WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN).0 as i32);
                    let _ = SetWindowPos(self.hwnd, Some(HWND_TOP), mon.left, mon.top, mon.right - mon.left, mon.bottom - mon.top, SWP_FRAMECHANGED);
                }
            }
        }
    }

    fn click(&mut self, b: Btn) {
        let (w, h) = self.size;
        match b {
            Btn::Prev => self.step(-1),
            Btn::Next => self.step(1),
            Btn::In => self.zoom_to(self.target * 1.25, w / 2.0, h / 2.0),
            Btn::Out => self.zoom_to(self.target / 1.25, w / 2.0, h / 2.0),
            Btn::Fit => {
                if self.fit {
                    let one = self.one();
                    self.zoom_to(one, w / 2.0, h / 2.0);
                } else {
                    self.set_fit();
                }
            }
            Btn::Rotate => {
                self.rot = (self.rot + 1) % 4;
                let keep = self.idx;
                self.load();
                self.idx = keep;
            }
            Btn::Delete => self.delete(),
            Btn::Full => self.fullscreen(),
        }
    }

    fn poke_ui(&mut self) {
        self.shown = Instant::now();
        ctx::animate();
    }
}

const BTNS: [(Btn, char); 8] = [
    (Btn::Prev, '\u{E76B}'),
    (Btn::Out, '\u{E71F}'),
    (Btn::Fit, '\u{E9A6}'),
    (Btn::In, '\u{E8A3}'),
    (Btn::Rotate, '\u{E7AD}'),
    (Btn::Full, '\u{E740}'),
    (Btn::Delete, '\u{E74D}'),
    (Btn::Next, '\u{E76C}'),
];

impl App for Viewer {
    fn render(&mut self, s: &mut Surface, w: f32, h: f32) {
        if (w, h) != self.size {
            self.size = (w, h);
            if self.fit {
                self.target = self.fit_scale();
                self.scale = self.target;
            }
        }
        match crate::cfg::s("photos_bg").as_str() {
            "theme" => s.rrect(0.0, 0.0, w, h, 0.0, crate::appkit::BG),
            "gray" => {
                s.raw = true;
                s.rrect(0.0, 0.0, w, h, 0.0, (0.25, 0.25, 0.26, 1.0));
                s.raw = false;
            }
            "white" => {
                s.raw = true;
                s.rrect(0.0, 0.0, w, h, 0.0, (1.0, 1.0, 1.0, 1.0));
                s.raw = false;
            }
            _ => {
                s.raw = true;
                s.rrect(0.0, 0.0, w, h, 0.0, BG);
                s.raw = false;
            }
        }
        self.hits.clear();
        if let Some((pw, ph)) = self.dims {
            if self.last_key != self.key {
                let old = std::mem::replace(&mut self.last_key, self.key.clone());
                s.forget(&old);
            }
            let (iw, ih) = (pw as f32 * self.scale, ph as f32 * self.scale);
            let x = (w - iw) / 2.0 + self.pan.0;
            let y = (h - ih) / 2.0 + self.pan.1;
            s.fast = !crate::cfg::b("photos_smooth") || (self.scale - self.target).abs() > 0.001 || self.drag.is_some();
            if let Some(img) = self.img.take() {
                s.image(&self.key, &img, x, y, iw, ih);
            } else if !s.draw_cached(&self.key, x, y, iw, ih) {
                // bitmap hilang (perangkat grafis berganti): baca ulang
                s.fast = false;
                let (keep_s, keep_t, keep_p, keep_tp, keep_fit) = (self.scale, self.target, self.pan, self.target_pan, self.fit);
                self.load();
                (self.scale, self.target, self.pan, self.target_pan, self.fit) = (keep_s, keep_t, keep_p, keep_tp, keep_fit);
            }
            s.fast = false;
        } else {
            let msg = self.error.clone().unwrap_or_else(|| "Drag a photo here, or press Ctrl+O to open one".into());
            s.glyph('\u{EB9F}', 0.0, h / 2.0 - 80.0, w, 60.0, 44.0, alpha(DIM, 0.7));
            s.text(&msg, 20.0, h / 2.0 - 10.0, w - 40.0, 30.0, 14.0, 400, DIM, Align::C);
        }
        // kapsul hitam di bawah (gaya notch Vane), memudar saat mouse diam
        if self.ui > 0.01 {
            s.opacity = self.ui;
            let n = BTNS.len() as f32;
            let bw = 36.0;
            let label_w = 64.0;
            let pw = n * bw + label_w + 20.0;
            let px = (w - pw) / 2.0;
            let py = h - 64.0;
            s.shadow(px, py, pw, 46.0, 23.0, 12.0, 0.45);
            s.rrect(px, py, pw, 46.0, 23.0, (0.0, 0.0, 0.0, 0.86));
            s.rrect_line(px + 0.5, py + 0.5, pw - 1.0, 45.0, 22.5, (1.0, 1.0, 1.0, 0.12), 1.0);
            let mut x = px + 10.0;
            for (i, (b, g)) in BTNS.iter().enumerate() {
                if i == 3 {
                    let pct = format!("{}%", (self.target / self.one() * 100.0).round());
                    s.text(&pct, x, py, label_w, 46.0, 12.5, 600, FG, Align::C);
                    x += label_w;
                }
                let hv = self.hover == Some(i as u32);
                if hv {
                    s.circle(x + bw / 2.0, py + 23.0, 16.0, alpha(FG, 0.16));
                }
                let c = if *b == Btn::Delete { rgb(0xff6961) } else { FG };
                s.glyph(*g, x, py, bw, 46.0, 15.0, c);
                self.hits.add(i as u32, x, py, bw, 46.0);
                x += bw;
            }
            if !self.files.is_empty() {
                let name = self.files.get(self.idx).and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                let info = format!("{}   {} / {}   {} × {}", name, self.idx + 1, self.files.len(), self.orig.0, self.orig.1);
                let tw = s.measure(&info, 12.0, 500).min(w - 130.0) + 24.0;
                s.rrect(86.0, 11.0, tw, 30.0, 15.0, (0.0, 0.0, 0.0, 0.7));
                s.text(&info, 98.0, 11.0, tw - 24.0, 30.0, 12.0, 500, FG, Align::L);
            }
            s.opacity = 1.0;
        }
    }

    fn tick(&mut self) -> bool {
        let mut more = false;
        let k = 0.28;
        if (self.scale - self.target).abs() > self.target * 0.001 {
            self.scale += (self.target - self.scale) * k;
            more = true;
        } else {
            self.scale = self.target;
        }
        for (a, b) in [(&mut self.pan.0, self.target_pan.0), (&mut self.pan.1, self.target_pan.1)] {
            if (*a - b).abs() > 0.3 {
                *a += (b - *a) * k;
                more = true;
            } else {
                *a = b;
            }
        }
        let idle = self.shown.elapsed().as_secs_f32();
        let want = if idle < 2.2 || self.hover.is_some() || self.dims.is_none() { 1.0 } else { 0.0 };
        if (self.ui - want).abs() > 0.01 {
            self.ui += (want - self.ui) * 0.2;
            more = true;
        } else {
            self.ui = want;
        }
        if want == 1.0 && idle < 2.3 {
            more = true;
        }
        more
    }

    fn handle(&mut self, hwnd: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match m {
            WM_MOUSEWHEEL => {
                let d = ((wp.0 >> 16) & 0xffff) as i16 as f32 / 120.0;
                let mut p = POINT { x: (lp.0 & 0xffff) as i16 as i32, y: ((lp.0 >> 16) & 0xffff) as i16 as i32 };
                unsafe {
                    let _ = windows::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut p);
                }
                p.y -= appkit::top_px(hwnd);
                let k = appkit::k();
                self.zoom_to(self.target * 1.18f32.powf(d), p.x as f32 / k, p.y as f32 / k);
                Some(LRESULT(0))
            }
            WM_LBUTTONDOWN => {
                let (x, y) = appkit::mouse(lp);
                if self.hits.at(x, y).is_none() {
                    self.drag = Some((x, y, self.target_pan));
                    unsafe { SetCapture(hwnd) };
                }
                Some(LRESULT(0))
            }
            WM_MOUSEMOVE => {
                let (x, y) = appkit::mouse(lp);
                if let Some((sx, sy, p0)) = self.drag {
                    self.target_pan = (p0.0 + x - sx, p0.1 + y - sy);
                    self.clamp_pan();
                    self.pan = self.target_pan;
                    appkit::redraw(hwnd);
                }
                let h = self.hits.at(x, y);
                if h != self.hover {
                    self.hover = h;
                    appkit::redraw(hwnd);
                }
                self.poke_ui();
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                let (x, y) = appkit::mouse(lp);
                if self.drag.take().is_some() {
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                }
                if let Some(i) = self.hits.at(x, y) {
                    self.click(BTNS[i as usize].0);
                }
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_LBUTTONDBLCLK => {
                let (x, y) = appkit::mouse(lp);
                if self.fit {
                    let one = self.one();
                    self.zoom_to(one, x, y);
                } else {
                    self.set_fit();
                }
                Some(LRESULT(0))
            }
            WM_KEYDOWN => {
                let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
                let (w, h) = self.size;
                match VIRTUAL_KEY(wp.0 as u16) {
                    VK_LEFT | VK_PRIOR => self.step(-1),
                    VK_RIGHT | VK_NEXT | VK_SPACE => self.step(1),
                    VK_HOME => {
                        self.idx = 0;
                        self.load();
                    }
                    VK_END => {
                        self.idx = self.files.len().saturating_sub(1);
                        self.load();
                    }
                    VK_DELETE => self.delete(),
                    VK_R => self.click(Btn::Rotate),
                    VK_F11 | VK_F => self.fullscreen(),
                    VK_ESCAPE => {
                        if self.full.is_some() {
                            self.fullscreen();
                        }
                    }
                    VK_0 if ctrl => self.set_fit(),
                    VK_1 if ctrl => {
                        let one = self.one();
                        self.zoom_to(one, w / 2.0, h / 2.0);
                    }
                    VK_OEM_PLUS | VK_ADD => self.zoom_to(self.target * 1.25, w / 2.0, h / 2.0),
                    VK_OEM_MINUS | VK_SUBTRACT => self.zoom_to(self.target / 1.25, w / 2.0, h / 2.0),
                    VK_O if ctrl => {
                        let f = [("Images", "*.jpg;*.jpeg;*.png;*.bmp;*.gif;*.tif;*.tiff;*.webp;*.heic;*.ico;*.jfif;*.avif"), ("All Files", "*.*")];
                        if let Some(p) = appkit::open_file(hwnd, &f) {
                            self.open(Path::new(&p));
                        }
                    }
                    _ => return None,
                }
                self.poke_ui();
                Some(LRESULT(0))
            }
            WM_DROPFILES => {
                let drop = HDROP(wp.0 as _);
                let mut buf = [0u16; 1024];
                let n = unsafe { DragQueryFileW(drop, 0, Some(&mut buf)) };
                unsafe { DragFinish(drop) };
                if n > 0 {
                    let p = String::from_utf16_lossy(&buf[..n as usize]);
                    self.open(Path::new(&p));
                }
                Some(LRESULT(0))
            }
            _ => None,
        }
    }
}

pub fn main(file: Option<String>) {
    appkit::run(Spec { kind: Kind::Photos, title: "Photos".into(), w: 1100.0, h: 760.0, min: (420.0, 300.0), resizable: true }, |hwnd| {
        unsafe { DragAcceptFiles(hwnd, true) };
        let mut r = RECT::default();
        unsafe {
            let _ = GetClientRect(hwnd, &mut r);
        }
        let k = appkit::k();
        let mut v = Viewer {
            hwnd,
            files: Vec::new(),
            idx: 0,
            img: None,
            dims: None,
            orig: (0, 0),
            key: String::new(),
            rot: 0,
            fit: true,
            scale: 1.0,
            target: 1.0,
            pan: (0.0, 0.0),
            target_pan: (0.0, 0.0),
            drag: None,
            error: None,
            hits: Hits::default(),
            hover: None,
            shown: Instant::now(),
            ui: 1.0,
            size: (r.right as f32 / k, r.bottom as f32 / k),
            full: None,
            last_key: String::new(),
        };
        if let Some(f) = file {
            v.open(Path::new(&f));
        }
        ctx::animate();
        Box::new(v)
    });
}

/// Read a picture at full size (at most 12000 pixels on a side)
pub fn read(path: &Path) -> Result<Px, String> {
    decode(path, 12000, 0).map(|d| d.0)
}

/// Save a picture (BGRA, top row first); the format follows the file name
pub fn save(path: &Path, w: u32, h: u32, bgra: &[u8]) -> Result<(), String> {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let go = || -> windows::core::Result<()> {
        unsafe {
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let st = wic.CreateStream()?;
            st.InitializeFromFilename(&HSTRING::from(path.as_os_str()), GENERIC_WRITE.0)?;
            let kind = match ext.as_str() {
                "jpg" | "jpeg" | "jfif" => GUID_ContainerFormatJpeg,
                "bmp" => GUID_ContainerFormatBmp,
                "gif" => GUID_ContainerFormatGif,
                "tif" | "tiff" => GUID_ContainerFormatTiff,
                _ => GUID_ContainerFormatPng,
            };
            let enc = wic.CreateEncoder(&kind, std::ptr::null())?;
            enc.Initialize(&st, WICBitmapEncoderNoCache)?;
            let mut f = None;
            enc.CreateNewFrame(&mut f, std::ptr::null_mut())?;
            let f = f.ok_or_else(windows::core::Error::empty)?;
            f.Initialize(None)?;
            f.SetSize(w, h)?;
            let bmp = wic.CreateBitmapFromMemory(w, h, &GUID_WICPixelFormat32bppPBGRA, w * 4, bgra)?;
            let png = matches!(ext.as_str(), "png" | "tif" | "tiff");
            let mut fmt = if png { GUID_WICPixelFormat32bppBGRA } else { GUID_WICPixelFormat24bppBGR };
            f.SetPixelFormat(&mut fmt)?;
            let conv = wic.CreateFormatConverter()?;
            conv.Initialize(&bmp, &fmt, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut)?;
            f.WriteSource(&conv, std::ptr::null())?;
            f.Commit()?;
            enc.Commit()
        }
    };
    go().map_err(|e| e.message())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn save_and_read() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let px: Vec<u8> = [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255], [9, 8, 7, 255]].concat();
        for e in ["png", "bmp", "tif", "jpg", "gif"] {
            let f = std::env::temp_dir().join(format!("rusted-save-{}.{e}", std::process::id()));
            save(&f, 2, 2, &px).unwrap_or_else(|x| panic!("{e}: {x}"));
            let r = read(&f).unwrap();
            assert_eq!((r.w, r.h), (2, 2), "{e}");
            if !matches!(e, "jpg" | "gif") {
                assert_eq!(r.buf, px, "{e}");
            }
            std::fs::remove_file(f).unwrap();
        }
    }
}
