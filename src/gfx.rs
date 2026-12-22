//! Gambar dengan Direct2D ke bitmap 32-bit lalu ditempel ke jendela layered (alpha per piksel).
//! Satu `Surface` per jendela. Koordinat dalam DIP; `k` = skala DPI.
use std::collections::HashMap;
use std::sync::Arc;
use windows::core::{w, Interface, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::{UpdateLayeredWindow, ULW_ALPHA};
use windows_numerics::Vector2;

pub type Color = (f32, f32, f32, f32);

pub const fn rgb(h: u32) -> Color {
    (((h >> 16) & 255) as f32 / 255.0, ((h >> 8) & 255) as f32 / 255.0, (h & 255) as f32 / 255.0, 1.0)
}
pub fn alpha(c: Color, k: f32) -> Color {
    (c.0, c.1, c.2, c.3 * k)
}

pub const FG: Color = rgb(0xf5f5f7);
pub const DIM: Color = rgb(0x98989d);
pub const ACCENT: Color = rgb(0x0a84ff);
pub const WM_MOUSELEAVE: u32 = 0x02A3;

fn near(c: Color, h: u32) -> bool {
    let d = rgb(h);
    (c.0 - d.0).abs() < 0.01 && (c.1 - d.1).abs() < 0.01 && (c.2 - d.2).abs() < 0.01
}

/// Exact marker color for dark text on a light accent (never used for anything else)
const INK: Color = (0.0625, 0.0625, 0.0625, 1.0);
fn is_ink(c: Color) -> bool {
    c.0 == INK.0 && c.1 == INK.1 && c.2 == INK.2
}

/// Theme transform applied to every color drawn: the code is written for the dark theme and
/// grays are remapped for Light / Midnight / Graphite; the default blue becomes the chosen accent.
pub fn themed(c: Color) -> Color {
    use crate::cfg;
    let (r, g, b, a) = c;
    let acc = cfg::ACCENT.load(std::sync::atomic::Ordering::Relaxed);
    if acc != 0x0a84ff {
        if near(c, 0x0a84ff) {
            let x = rgb(acc);
            return (x.0, x.1, x.2, a);
        }
        if near(c, 0x339dff) {
            let x = rgb(acc);
            return (x.0 + (1.0 - x.0) * 0.18, x.1 + (1.0 - x.1) * 0.18, x.2 + (1.0 - x.2) * 0.18, a);
        }
    }
    let t = cfg::theme();
    if t == cfg::DARK {
        return c;
    }
    let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
    // pure white and the "ink on accent" black stay as they are in every theme
    if mx - mn > 0.09 || (r >= 0.999 && g >= 0.999 && b >= 0.999 && a >= 0.999) || is_ink(c) {
        return c;
    }
    let l = (r + g + b) / 3.0;
    let nl = match t {
        cfg::LIGHT => (1.0824 - 1.02 * l).clamp(0.0, 1.0),
        cfg::MIDNIGHT => {
            if l < 0.4 {
                l * 0.35
            } else {
                l
            }
        }
        _ => {
            if l < 0.4 {
                (l * 1.3 + 0.03).min(0.45)
            } else {
                l
            }
        }
    };
    let d = nl - l;
    ((r + d).clamp(0.0, 1.0), (g + d).clamp(0.0, 1.0), (b + d).clamp(0.0, 1.0), a)
}

/// Text color on top of the accent color: white, or near-black for light accents (yellow, teal)
pub fn on_accent() -> Color {
    let a = accent();
    if 0.299 * a.0 + 0.587 * a.1 + 0.114 * a.2 > 0.68 {
        INK
    } else {
        rgb(0xffffff)
    }
}

/// Accent color chosen in Settings
pub fn accent() -> Color {
    rgb(crate::cfg::ACCENT.load(std::sync::atomic::Ordering::Relaxed))
}

#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq)]
pub enum Align {
    L,
    C,
    R,
}


/// Piksel BGRA premultiplied (ikon)
pub struct Px {
    pub w: u32,
    pub h: u32,
    pub buf: Vec<u8>,
}

/// Apps that only ship a small icon come back as a small picture in the middle of a large,
/// empty one: crop to the picture and scale it up so it fills the space like other icons.
pub fn grow_small(px: Px) -> Px {
    let (w, h) = (px.w as usize, px.h as usize);
    if w < 32 || h < 32 || px.buf.len() < w * h * 4 {
        return px;
    }
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for y in 0..h {
        for x in 0..w {
            // faint frames and shadows around the picture do not count
            if px.buf[(y * w + x) * 4 + 3] > 120 {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x + 1);
                y1 = y1.max(y + 1);
            }
        }
    }
    if x1 <= x0 || y1 <= y0 {
        return px;
    }
    let side = (x1 - x0).max(y1 - y0);
    if side as f32 > w.min(h) as f32 * 0.56 {
        return px;
    }
    // square crop around the picture, a little margin like normal icons have
    let side = ((side as f32) * 1.08).ceil() as usize;
    let cx = (x0 + x1) as f32 / 2.0;
    let cy = (y0 + y1) as f32 / 2.0;
    let sx = cx - side as f32 / 2.0;
    let sy = cy - side as f32 / 2.0;
    let k = side as f32 / w as f32;
    let mut out = vec![0u8; w * h * 4];
    let at = |x: i32, y: i32, c: usize| -> f32 {
        if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 { 0.0 } else { px.buf[(y as usize * w + x as usize) * 4 + c] as f32 }
    };
    for y in 0..h {
        for x in 0..w {
            let fx = sx + (x as f32 + 0.5) * k - 0.5;
            let fy = sy + (y as f32 + 0.5) * k - 0.5;
            let (ix, iy) = (fx.floor() as i32, fy.floor() as i32);
            let (tx, ty) = (fx - ix as f32, fy - iy as f32);
            for c in 0..4 {
                let v = at(ix, iy, c) * (1.0 - tx) * (1.0 - ty) + at(ix + 1, iy, c) * tx * (1.0 - ty) + at(ix, iy + 1, c) * (1.0 - tx) * ty + at(ix + 1, iy + 1, c) * tx * ty;
                out[(y * w + x) * 4 + c] = v.round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    Px { w: px.w, h: px.h, buf: out }
}

pub struct Surface {
    dw: IDWriteFactory,
    dc_rt: ID2D1DCRenderTarget,
    rt: ID2D1RenderTarget,
    ctx: Option<ID2D1DeviceContext>,
    brush: ID2D1SolidColorBrush,
    dc: HDC,
    dib: HBITMAP,
    bits: *mut core::ffi::c_void,
    cap: (i32, i32),
    pub opacity: f32,
    /// gambar ikon/foto dengan interpolasi cepat (saat digeser atau dizoom)
    pub fast: bool,
    formats: HashMap<(u32, u32, bool), IDWriteTextFormat>,
    font_gen: u32,
    /// draw colors exactly as given (app icons, wallpapers), without the theme transform
    pub raw: bool,
    bitmaps: HashMap<String, ID2D1Bitmap>,
    icon_family: &'static str,
}

fn rf(x: f32, y: f32, w: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h }
}

/// Change only the opacity of a layered window; Windows keeps its picture
pub fn fade(hwnd: HWND, a: f32) {
    let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: (a * 255.0) as u8, AlphaFormat: AC_SRC_ALPHA as u8 };
    unsafe {
        let _ = UpdateLayeredWindow(hwnd, None, None, None, None, None, COLORREF(0), Some(&blend), ULW_ALPHA);
    }
}

impl Surface {
    pub fn new(k: f32) -> Result<Self> {
        Self::with_mode(k, false)
    }

    /// Untuk jendela app biasa: latar solid, teks ClearType
    pub fn opaque(k: f32) -> Result<Self> {
        Self::with_mode(k, true)
    }

    fn with_mode(k: f32, opaque: bool) -> Result<Self> {
        unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let dc_rt = factory.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: if opaque { D2D1_ALPHA_MODE_IGNORE } else { D2D1_ALPHA_MODE_PREMULTIPLIED } },
                dpiX: 96.0 * k,
                dpiY: 96.0 * k,
                usage: D2D1_RENDER_TARGET_USAGE_GDI_COMPATIBLE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            })?;
            dc_rt.SetTextAntialiasMode(if opaque { D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE } else { D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE });
            let rt: ID2D1RenderTarget = dc_rt.cast()?;
            let ctx = rt.cast::<ID2D1DeviceContext>().ok();
            let brush = rt.CreateSolidColorBrush(&D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 1.0 }, None)?;
            let dc = CreateCompatibleDC(None);
            // Segoe Fluent Icons ada di Windows 11, Windows 10 cuma punya Segoe MDL2 Assets
            let mut icon_family = "Segoe MDL2 Assets";
            let mut col = None;
            if dw.GetSystemFontCollection(&mut col, false).is_ok() {
                if let Some(col) = col {
                    let (mut idx, mut exists) = (0u32, windows::core::BOOL(0));
                    if col.FindFamilyName(w!("Segoe Fluent Icons"), &mut idx, &mut exists).is_ok() && exists.as_bool() {
                        icon_family = "Segoe Fluent Icons";
                    }
                }
            }
            Ok(Surface {
                dw,
                dc_rt,
                rt,
                ctx,
                brush,
                dc,
                dib: HBITMAP::default(),
                bits: std::ptr::null_mut(),
                cap: (0, 0),
                opacity: 1.0,
                fast: false,
                formats: HashMap::new(),
                font_gen: 0,
                raw: false,
                bitmaps: HashMap::new(),
                icon_family,
            })
        }
    }

    fn ensure(&mut self, w: i32, h: i32) -> Result<()> {
        if w <= self.cap.0 && h <= self.cap.1 {
            return Ok(());
        }
        let (nw, nh) = (w.max(self.cap.0), h.max(self.cap.1));
        unsafe {
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: nw,
                    biHeight: -nh,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let dib = CreateDIBSection(Some(self.dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
            SelectObject(self.dc, dib.into());
            if !self.dib.is_invalid() {
                let _ = DeleteObject(self.dib.into());
            }
            self.dib = dib;
            self.bits = bits;
        }
        self.cap = (nw, nh);
        Ok(())
    }

    /// Mulai gambar; `w`/`h` dalam piksel
    pub fn begin(&mut self, w: i32, h: i32) -> Result<()> {
        self.ensure(w, h)?;
        unsafe {
            self.dc_rt.BindDC(self.dc, &RECT { left: 0, top: 0, right: w, bottom: h })?;
            self.rt.BeginDraw();
            self.rt.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
        }
        self.opacity = 1.0;
        Ok(())
    }

    /// Start drawing on top of a part of another bitmap (wallpaper behind desktop icons)
    pub fn begin_over(&mut self, w: i32, h: i32, src: HDC, sx: i32, sy: i32) -> Result<()> {
        self.ensure(w, h)?;
        unsafe {
            let _ = BitBlt(self.dc, 0, 0, w, h, Some(src), sx, sy, SRCCOPY);
            self.dc_rt.BindDC(self.dc, &RECT { left: 0, top: 0, right: w, bottom: h })?;
            self.rt.BeginDraw();
        }
        self.opacity = 1.0;
        Ok(())
    }

    /// Finish and copy to a place in a window
    pub fn blit_at(&mut self, hdc: HDC, x: i32, y: i32, w: i32, h: i32) {
        unsafe {
            if self.rt.EndDraw(None, None).is_err() {
                self.bitmaps.clear();
            }
            let _ = BitBlt(hdc, x, y, w, h, Some(self.dc), 0, 0, SRCCOPY);
        }
    }

    pub fn present(&mut self, hwnd: HWND, x: i32, y: i32, w: i32, h: i32) {
        self.present_faded(hwnd, x, y, w, h, 1.0);
    }

    /// Show the picture with an opacity that `fade` can change without drawing again
    pub fn present_faded(&mut self, hwnd: HWND, x: i32, y: i32, w: i32, h: i32, a: f32) {
        unsafe {
            if self.rt.EndDraw(None, None).is_err() {
                // perangkat grafis hilang: bitmap lama tidak berlaku lagi
                self.bitmaps.clear();
            }
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: (a * 255.0) as u8, AlphaFormat: AC_SRC_ALPHA as u8 };
            let _ = UpdateLayeredWindow(hwnd, None, Some(&POINT { x, y }), Some(&SIZE { cx: w, cy: h }), Some(self.dc), Some(&POINT { x: 0, y: 0 }), COLORREF(0), Some(&blend), ULW_ALPHA);
        }
    }

    /// Selesai gambar lalu salin ke DC jendela biasa
    pub fn blit(&mut self, hdc: HDC, w: i32, h: i32) {
        unsafe {
            if self.rt.EndDraw(None, None).is_err() {
                self.bitmaps.clear();
            }
        }
        self.copy_to(hdc, w, h);
    }

    /// Salin gambar terakhir tanpa menggambar ulang
    pub fn copy_to(&self, hdc: HDC, w: i32, h: i32) {
        if self.dib.is_invalid() {
            return;
        }
        unsafe {
            let _ = BitBlt(hdc, 0, 0, w.min(self.cap.0), h.min(self.cap.1), Some(self.dc), 0, 0, SRCCOPY);
        }
    }

    /// Selesai gambar tanpa ditampilkan (dipakai untuk membuat ikon)
    pub fn finish(&mut self) {
        unsafe {
            let _ = self.rt.EndDraw(None, None);
            let _ = GdiFlush();
        }
    }

    /// Salinan piksel BGRA premultiplied dari pojok kiri atas
    pub fn pixels(&self, w: i32, h: i32) -> Vec<u8> {
        let mut out = vec![0u8; (w * h * 4) as usize];
        if self.bits.is_null() {
            return out;
        }
        unsafe {
            let src = std::slice::from_raw_parts(self.bits as *const u8, (self.cap.0 * self.cap.1 * 4) as usize);
            for y in 0..h as usize {
                let a = y * self.cap.0 as usize * 4;
                out[y * w as usize * 4..(y + 1) * w as usize * 4].copy_from_slice(&src[a..a + w as usize * 4]);
            }
        }
        out
    }

    /// Kotak bulat dengan gradasi vertikal
    pub fn grad(&self, x: f32, y: f32, w: f32, h: f32, r: f32, top: Color, bottom: Color) {
        let (top, bottom) = if self.raw { (top, bottom) } else { (themed(top), themed(bottom)) };
        let r = self.rad(r, w, h);
        unsafe {
            let stops = [
                D2D1_GRADIENT_STOP { position: 0.0, color: D2D1_COLOR_F { r: top.0, g: top.1, b: top.2, a: top.3 * self.opacity } },
                D2D1_GRADIENT_STOP { position: 1.0, color: D2D1_COLOR_F { r: bottom.0, g: bottom.1, b: bottom.2, a: bottom.3 * self.opacity } },
            ];
            let Ok(col) = self.rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) else { return };
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: Vector2 { X: x, Y: y }, endPoint: Vector2 { X: x, Y: y + h } };
            let Ok(b) = self.rt.CreateLinearGradientBrush(&props, None, &col) else { return };
            let rr = D2D1_ROUNDED_RECT { rect: rf(x, y, w, h), radiusX: r, radiusY: r };
            self.rt.FillRoundedRectangle(&rr, &b);
        }
    }

    /// Teks banyak baris yang dibungkus; mengembalikan tingginya
    pub fn text_block(&mut self, s: &str, x: f32, y: f32, w: f32, size: f32, weight: u32, c: Color, draw: bool) -> f32 {
        let Some(l) = self.layout(s, w, 10000.0, size, weight, false, Align::L) else { return 0.0 };
        unsafe {
            let _ = l.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
            let _ = l.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
            let mut m = DWRITE_TEXT_METRICS::default();
            let _ = l.GetMetrics(&mut m);
            if draw {
                self.rt.DrawTextLayout(Vector2 { X: x, Y: y }, &l, self.paint(c), D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
            }
            m.height
        }
    }

    /// Gambar bitmap yang sudah disimpan; false kalau tidak ada (perlu dibuat ulang)
    pub fn draw_cached(&mut self, key: &str, x: f32, y: f32, w: f32, h: f32) -> bool {
        let Some(b) = self.bitmaps.get(key) else { return false };
        let r = rf(x, y, w, h);
        unsafe {
            if let (Some(ctx), false) = (&self.ctx, self.fast) {
                ctx.DrawBitmap(b, Some(&r), self.opacity, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
            } else {
                self.rt.DrawBitmap(b, Some(&r), self.opacity, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
            }
        }
        true
    }

    /// Buang bitmap yang disimpan (gambar besar yang sudah tidak dipakai)
    pub fn forget(&mut self, key: &str) {
        self.bitmaps.remove(key);
    }

    /// Move the origin (used to place app content below the title bar)
    pub fn shift(&self, x: f32, y: f32) {
        let m = windows_numerics::Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: x, M32: y };
        unsafe { self.rt.SetTransform(&m) };
    }

    /// Scale everything drawn next around a point; `shift(0, 0)` ends it
    pub fn zoom(&self, cx: f32, cy: f32, k: f32) {
        let m = windows_numerics::Matrix3x2 { M11: k, M12: 0.0, M21: 0.0, M22: k, M31: cx - cx * k, M32: cy - cy * k };
        unsafe { self.rt.SetTransform(&m) };
    }

    /// Mirror everything drawn next from left to right in a width of `w`, `y` below the top
    pub fn flip(&self, w: f32, y: f32) {
        let m = windows_numerics::Matrix3x2 { M11: -1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: w, M32: y };
        unsafe { self.rt.SetTransform(&m) };
    }

    fn mono_layout(&mut self, s: &str, w: f32, h: f32, size: f32, bold: bool) -> Option<IDWriteTextLayout> {
        // far from the sizes used by `format`
        let key = ((size * 10.0) as u32 + 1_000_000, bold as u32, false);
        let f = match self.formats.get(&key) {
            Some(f) => f.clone(),
            None => unsafe {
                let mut name = w!("Consolas");
                let mut col = None;
                if self.dw.GetSystemFontCollection(&mut col, false).is_ok() {
                    let (mut i, mut ok) = (0u32, windows::core::BOOL(0));
                    if col.map(|c| c.FindFamilyName(w!("Cascadia Mono"), &mut i, &mut ok).is_ok() && ok.as_bool()).unwrap_or(false) {
                        name = w!("Cascadia Mono");
                    }
                }
                let f = self.dw.CreateTextFormat(name, None, DWRITE_FONT_WEIGHT(if bold { 700 } else { 400 }), DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, w!("en-us")).ok()?;
                let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                self.formats.insert(key, f.clone());
                f
            },
        };
        let wide: Vec<u16> = s.encode_utf16().collect();
        unsafe { self.dw.CreateTextLayout(&wide, &f, w.max(1.0), h.max(1.0)).ok() }
    }

    /// Size of one character of the fixed-width font
    pub fn mono_size(&mut self, size: f32) -> (f32, f32) {
        let mut m = DWRITE_TEXT_METRICS::default();
        if let Some(l) = self.mono_layout("MMMMMMMMMMMMMMMMMMMM", 4000.0, 100.0, size, false) {
            unsafe {
                let _ = l.GetMetrics(&mut m);
            }
        }
        ((m.width / 20.0).max(1.0), m.height.max(size).ceil())
    }

    /// Fixed-width text
    pub fn mono(&mut self, s: &str, x: f32, y: f32, w: f32, h: f32, size: f32, bold: bool, c: Color) {
        if let Some(l) = self.mono_layout(s, w, h, size, bold) {
            unsafe { self.rt.DrawTextLayout(Vector2 { X: x, Y: y }, &l, self.paint(c), D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT) };
        }
    }

    pub fn clip(&self, x: f32, y: f32, w: f32, h: f32) {
        unsafe { self.rt.PushAxisAlignedClip(&rf(x, y, w, h), D2D1_ANTIALIAS_MODE_ALIASED) };
    }

    pub fn unclip(&self) {
        unsafe { self.rt.PopAxisAlignedClip() };
    }

    fn rad(&self, r: f32, w: f32, h: f32) -> f32 {
        if self.raw {
            r
        } else {
            (r * crate::cfg::corners()).min(w.abs().min(h.abs()) / 2.0)
        }
    }

    fn paint(&self, c: Color) -> &ID2D1SolidColorBrush {
        let c = if self.raw { c } else { themed(c) };
        unsafe { self.brush.SetColor(&D2D1_COLOR_F { r: c.0, g: c.1, b: c.2, a: c.3 * self.opacity }) };
        &self.brush
    }

    pub fn rrect(&self, x: f32, y: f32, w: f32, h: f32, r: f32, c: Color) {
        let r = self.rad(r, w, h);
        let rr = D2D1_ROUNDED_RECT { rect: rf(x, y, w, h), radiusX: r, radiusY: r };
        unsafe { self.rt.FillRoundedRectangle(&rr, self.paint(c)) };
    }

    pub fn rrect_line(&self, x: f32, y: f32, w: f32, h: f32, r: f32, c: Color, width: f32) {
        let r = self.rad(r, w, h);
        let rr = D2D1_ROUNDED_RECT { rect: rf(x, y, w, h), radiusX: r, radiusY: r };
        unsafe { self.rt.DrawRoundedRectangle(&rr, self.paint(c), width, None) };
    }

    pub fn circle(&self, cx: f32, cy: f32, r: f32, c: Color) {
        let e = D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: r, radiusY: r };
        unsafe { self.rt.FillEllipse(&e, self.paint(c)) };
    }

    pub fn line(&self, x0: f32, y0: f32, x1: f32, y1: f32, c: Color, width: f32) {
        unsafe { self.rt.DrawLine(Vector2 { X: x0, Y: y0 }, Vector2 { X: x1, Y: y1 }, self.paint(c), width, None) };
    }

    /// Bayangan lembut: beberapa lapis kotak bulat transparan
    pub fn shadow(&self, x: f32, y: f32, w: f32, h: f32, r: f32, spread: f32, strength: f32) {
        let n = 6;
        let r = self.rad(r, w, h);
        let strength = if crate::cfg::light() { strength * 0.45 } else { strength };
        for i in 0..n {
            let t = (i + 1) as f32 / n as f32;
            let s = spread * (1.0 - t);
            let rr = D2D1_ROUNDED_RECT { rect: rf(x - s, y - s + spread * 0.35, w + s * 2.0, h + s * 2.0), radiusX: r + s, radiusY: r + s };
            unsafe {
                self.brush.SetColor(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: strength / n as f32 * self.opacity });
                self.rt.FillRoundedRectangle(&rr, &self.brush);
            }
        }
    }

    fn format(&mut self, size: f32, weight: u32, icon: bool) -> Option<IDWriteTextFormat> {
        let gen = crate::cfg::GEN.load(std::sync::atomic::Ordering::Relaxed);
        if gen != self.font_gen {
            self.font_gen = gen;
            self.formats.clear();
        }
        let key = ((size * 10.0) as u32, weight, icon);
        if let Some(f) = self.formats.get(&key) {
            return Some(f.clone());
        }
        unsafe {
            let family = HSTRING::from(if icon { self.icon_family.to_string() } else { crate::cfg::font() });
            let size = if icon { size } else { size * crate::cfg::font_scale() };
            let f = self
                .dw
                .CreateTextFormat(PCWSTR(family.as_ptr()), None, DWRITE_FONT_WEIGHT(weight as i32), DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, w!("en-us"))
                .ok()?;
            let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            if let Ok(sign) = self.dw.CreateEllipsisTrimmingSign(&f) {
                let t = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
                let _ = f.SetTrimming(&t, &sign);
            }
            self.formats.insert(key, f.clone());
            Some(f)
        }
    }

    fn layout(&mut self, s: &str, w: f32, h: f32, size: f32, weight: u32, icon: bool, al: Align) -> Option<IDWriteTextLayout> {
        let f = self.format(size, weight, icon)?;
        let wide: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            let l = self.dw.CreateTextLayout(&wide, &f, w.max(1.0), h.max(1.0)).ok()?;
            let _ = l.SetTextAlignment(match al {
                Align::L => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::C => DWRITE_TEXT_ALIGNMENT_CENTER,
                Align::R => DWRITE_TEXT_ALIGNMENT_TRAILING,
            });
            let _ = l.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            Some(l)
        }
    }

    /// Teks satu baris, di tengah vertikal kotak
    pub fn text(&mut self, s: &str, x: f32, y: f32, w: f32, h: f32, size: f32, weight: u32, c: Color, al: Align) {
        if let Some(l) = self.layout(s, w, h, size, weight, false, al) {
            unsafe { self.rt.DrawTextLayout(Vector2 { X: x, Y: y }, &l, self.paint(c), D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT) };
        }
    }

    /// One line in another font, for lists of fonts
    pub fn text_in(&mut self, family: &str, s: &str, x: f32, y: f32, w: f32, h: f32, size: f32, c: Color) {
        unsafe {
            let Ok(f) = self.dw.CreateTextFormat(&HSTRING::from(family), None, DWRITE_FONT_WEIGHT(400), DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, w!("en-us")) else { return };
            let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let wide: Vec<u16> = s.encode_utf16().collect();
            if let Ok(l) = self.dw.CreateTextLayout(&wide, &f, w.max(1.0), h.max(1.0)) {
                self.rt.DrawTextLayout(Vector2 { X: x, Y: y }, &l, self.paint(c), D2D1_DRAW_TEXT_OPTIONS_CLIP);
            }
        }
    }

    /// Glyph dari font ikon sistem
    pub fn glyph(&mut self, ch: char, x: f32, y: f32, w: f32, h: f32, size: f32, c: Color) {
        if let Some(l) = self.layout(&ch.to_string(), w, h, size, 400, true, Align::C) {
            unsafe { self.rt.DrawTextLayout(Vector2 { X: x, Y: y }, &l, self.paint(c), D2D1_DRAW_TEXT_OPTIONS_NONE) };
        }
    }

    pub fn measure(&mut self, s: &str, size: f32, weight: u32) -> f32 {
        let Some(l) = self.layout(s, 4000.0, 100.0, size, weight, false, Align::L) else { return 0.0 };
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe {
            let _ = l.GetMetrics(&mut m);
        }
        m.widthIncludingTrailingWhitespace
    }

    /// Ikon dari piksel; bitmap D2D dibuat sekali lalu disimpan
    pub fn image(&mut self, key: &str, px: &Arc<Px>, x: f32, y: f32, w: f32, h: f32) {
        if !self.bitmaps.contains_key(key) {
            let props = D2D1_BITMAP_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0,
                dpiY: 96.0,
            };
            let made = unsafe { self.rt.CreateBitmap(D2D_SIZE_U { width: px.w, height: px.h }, Some(px.buf.as_ptr() as _), px.w * 4, &props) };
            match made {
                Ok(b) => {
                    self.bitmaps.insert(key.to_string(), b);
                }
                Err(_) => return,
            }
        }
        let b = &self.bitmaps[key];
        let r = rf(x, y, w, h);
        unsafe {
            if let (Some(ctx), false) = (&self.ctx, self.fast) {
                ctx.DrawBitmap(b, Some(&r), self.opacity, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
            } else {
                self.rt.DrawBitmap(b, Some(&r), self.opacity, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
            }
        }
    }

}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            if !self.dib.is_invalid() {
                let _ = DeleteObject(self.dib.into());
            }
            let _ = DeleteDC(self.dc);
        }
    }
}

/// Ikon pengganti selagi ikon asli belum dimuat: kotak bulat dengan huruf depan nama
pub fn placeholder(s: &mut Surface, name: &str, x: f32, y: f32, size: f32) {
    s.rrect(x + size * 0.06, y + size * 0.06, size * 0.88, size * 0.88, size * 0.22, rgb(0x3a3a3c));
    let ch: String = name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
    s.text(&ch, x, y, size, size, size * 0.42, 600, FG, Align::C);
}

/// Ease-out halus (kubik)
pub fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// 0 to 1 with a small bounce past the end, like panels and menus on a Mac
pub fn spring(t: f32) -> f32 {
    if t >= 1.0 {
        return 1.0;
    }
    let t = t.max(0.0);
    1.0 - (-6.2 * t).exp() * ((9.0 * t).cos() + 0.5 * (9.0 * t).sin()) * (1.0 - t)
}

/// Installed font family names, sorted
pub fn font_families() -> Vec<String> {
    let mut out = Vec::new();
    unsafe {
        let Ok(dw) = DWriteCreateFactory::<IDWriteFactory>(DWRITE_FACTORY_TYPE_SHARED) else { return out };
        let mut col = None;
        if dw.GetSystemFontCollection(&mut col, false).is_err() {
            return out;
        }
        let Some(col) = col else { return out };
        for i in 0..col.GetFontFamilyCount() {
            let Ok(fam) = col.GetFontFamily(i) else { continue };
            let Ok(names) = fam.GetFamilyNames() else { continue };
            let (mut idx, mut exists) = (0u32, windows::core::BOOL(0));
            let _ = names.FindLocaleName(w!("en-us"), &mut idx, &mut exists);
            if !exists.as_bool() {
                idx = 0;
            }
            let len = names.GetStringLength(idx).unwrap_or(0);
            let mut buf = vec![0u16; len as usize + 1];
            if names.GetString(idx, &mut buf).is_ok() {
                let n = String::from_utf16_lossy(&buf[..len as usize]);
                // skip symbol and vertical fonts
                if !n.starts_with('@') && !n.contains("Symbol") && !n.contains("MDL2") && !n.contains("Fluent Icons") && !n.contains("Emoji") && !n.contains("Webdings") && !n.contains("Wingdings") && !n.contains("Marlett") {
                    out.push(n);
                }
            }
        }
    }
    out.sort_by_key(|a| a.to_lowercase());
    out.dedup();
    out
}
