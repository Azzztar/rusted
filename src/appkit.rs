//! Window frame for the Rusted apps (Files, Notes, Photos, Calculator, Tweaks, Settings):
//! a normal window that follows the Rusted theme, content drawn with Direct2D, animation through the
//! vsync tick from `ctx`, plus buttons, switches, sliders and open/save dialogs.
use crate::ctx;
use crate::gfx::{alpha, rgb, Align, Color, Surface, ACCENT, FG};
use crate::icons::{self, Kind};
use std::cell::{Cell, RefCell};
use windows::core::{w, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWINDOWATTRIBUTE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const BG: Color = rgb(0x1e1e1f);
pub const SIDEBAR: Color = rgb(0x252527);
pub const LINE: Color = (1.0, 1.0, 1.0, 0.08);

pub trait App {
    fn render(&mut self, s: &mut Surface, w: f32, h: f32);
    fn handle(&mut self, _hwnd: HWND, _m: u32, _w: WPARAM, _l: LPARAM) -> Option<LRESULT> {
        None
    }
    /// Satu langkah animasi; true kalau masih bergerak
    fn tick(&mut self) -> bool {
        false
    }
    fn resized(&mut self, _w: f32, _h: f32) {}
    /// false = batalkan penutupan (misalnya ada perubahan yang belum disimpan)
    fn close(&mut self) -> bool {
        true
    }
    /// Rusted settings changed (theme, font, app options)
    fn settings_changed(&mut self, _hwnd: HWND) {}
}

/// COLORREF (0x00BBGGRR) of a color after the theme transform
pub fn colorref(c: Color) -> COLORREF {
    let c = crate::gfx::themed(c);
    COLORREF(((c.2 * 255.0) as u32) << 16 | ((c.1 * 255.0) as u32) << 8 | (c.0 * 255.0) as u32)
}

/// Title bar follows the theme
pub fn style_caption(hwnd: HWND) {
    unsafe {
        let dark: i32 = if crate::cfg::light() { 0 } else { 1 };
        let _ = DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(20), &dark as *const _ as _, 4);
        let caption: u32 = crate::cfg::caption_color();
        let _ = DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(35), &caption as *const _ as _, 4);
    }
}

pub struct Spec {
    pub kind: Kind,
    pub title: String,
    pub w: f32,
    pub h: f32,
    pub min: (f32, f32),
    pub resizable: bool,
}

/// Height of the title bar with the window buttons (DIP)
const TB: f32 = 32.0;

/// Height of the toolbar at the top of the Mac-style apps; they draw it themselves
pub const BAR: f32 = 52.0;

/// Every app except Rusted Settings has the Mac look: one toolbar with the window buttons inside
pub fn mac() -> bool {
    MAC.with(|m| m.get())
}

/// Height of the area with the window buttons
fn frame(h: HWND) -> f32 {
    if unsafe { GetWindowLongW(h, GWL_STYLE) } as u32 & WS_CAPTION.0 != WS_CAPTION.0 {
        0.0
    } else if mac() {
        BAR
    } else {
        TB
    }
}

/// Title bar height of a window: none in full screen, or when the app draws its own toolbar
fn tb(h: HWND) -> f32 {
    if unsafe { GetWindowLongW(h, GWL_STYLE) } as u32 & WS_CAPTION.0 == WS_CAPTION.0 && !mac() {
        TB
    } else {
        0.0
    }
}

/// Pixels between the top of the window and the app's own content (for child windows)
pub fn top_px(h: HWND) -> i32 {
    (tb(h) * k()).round() as i32
}

/// Size of the area the app draws in (DIP)
pub fn content_size(h: HWND) -> (f32, f32) {
    let mut r = RECT::default();
    unsafe {
        let _ = GetClientRect(h, &mut r);
    }
    (r.right as f32 / k(), r.bottom as f32 / k() - tb(h))
}

/// Width of the sidebar drawn in this frame, so the title bar continues its color
pub fn note_side(w: f32) {
    SIDE.with(|s| s.set(w));
}

/// The app running in this process (None in the shell)
pub fn kind() -> Option<Kind> {
    KIND.with(|k| k.get())
}

const LIGHTS: [(f32, u32); 3] = [(20.0, 0xff5f57), (40.0, 0xfebc2e), (60.0, 0x28c840)];

fn light_at(x: f32, y: f32) -> Option<usize> {
    let ok = if mac() { (y - BAR / 2.0).abs() <= 10.0 } else { (4.0..TB).contains(&y) };
    if !ok {
        return None;
    }
    LIGHTS.iter().position(|l| (x - l.0).abs() <= 10.0)
}

/// Title bar: red, yellow and green buttons on the left, the title in the middle
fn draw_title(h: HWND, s: &mut Surface, w: f32) {
    let side = SIDE.with(|c| c.get()).min(w);
    let resizable = unsafe { GetWindowLongW(h, GWL_STYLE) } as u32 & WS_THICKFRAME.0 != 0;
    let active = unsafe { GetForegroundWindow() } == h;
    s.opacity = 1.0;
    let mid = frame(h) / 2.0;
    if !mac() {
        s.rrect(0.0, 0.0, w, TB, 0.0, BG);
        if side > 0.0 {
            s.rrect(0.0, 0.0, side, TB, 0.0, SIDEBAR);
            s.line(side - 0.5, 0.0, side - 0.5, TB, LINE, 1.0);
        }
        let title = crate::wins::title_of(h);
        let left = side.max(84.0);
        let right = if side > 0.0 { 20.0 } else { 84.0 };
        s.text(&title, left, 0.0, (w - left - right).max(1.0), TB, 13.0, 600, alpha(FG, if active { 0.85 } else { 0.45 }), Align::C);
    }
    let (over, press) = LIGHT.with(|l| l.get());
    for (i, (x, c)) in LIGHTS.iter().enumerate() {
        let on = (active || over.is_some()) && (i != 2 || resizable);
        if on {
            s.raw = true;
            let c = rgb(*c);
            let d = if press == Some(i) { 0.75 } else { 1.0 };
            s.circle(*x, mid, 6.5, (c.0 * d, c.1 * d, c.2 * d, 1.0));
            if over.is_some() {
                // small, bold signs
                let (cy, ink, t) = (mid, (0.0, 0.0, 0.0, 0.72), 1.5);
                match i {
                    0 => {
                        s.line(x - 1.9, cy - 1.9, x + 1.9, cy + 1.9, ink, t);
                        s.line(x - 1.9, cy + 1.9, x + 1.9, cy - 1.9, ink, t);
                    }
                    1 => s.line(x - 2.5, cy, x + 2.5, cy, ink, t),
                    _ => s.rrect_line(x - 1.9, cy - 1.9, 3.8, 3.8, 0.6, ink, t),
                }
            }
            s.raw = false;
        } else {
            s.circle(*x, mid, 6.5, alpha(FG, 0.2));
        }
    }
}

thread_local! {
    static SIDE: Cell<f32> = const { Cell::new(0.0) };
    static MAC: Cell<bool> = const { Cell::new(false) };
    /// clickable areas of the last frame: the rest of the toolbar moves the window
    static HOT: RefCell<Vec<(f32, f32, f32, f32)>> = const { RefCell::new(Vec::new()) };
    static KIND: Cell<Option<Kind>> = const { Cell::new(None) };
    /// window button under the pointer, and the pressed one
    static LIGHT: Cell<(Option<usize>, Option<usize>)> = const { Cell::new((None, None)) };
    static APP: RefCell<Option<Box<dyn App>>> = RefCell::new(None);
    static SURF: RefCell<Option<Surface>> = const { RefCell::new(None) };
    static K: Cell<f32> = const { Cell::new(1.0) };
    static MIN: Cell<(f32, f32)> = const { Cell::new((300.0, 200.0)) };
}

/// Skala DPI jendela app
pub fn k() -> f32 {
    K.with(|k| k.get())
}

pub fn redraw(h: HWND) {
    unsafe {
        let _ = InvalidateRect(Some(h), None, false);
    }
}

/// Posisi mouse dari lParam dalam DIP
pub fn mouse(l: LPARAM) -> (f32, f32) {
    let k = k();
    ((l.0 & 0xffff) as i16 as f32 / k, ((l.0 >> 16) & 0xffff) as i16 as f32 / k)
}

pub fn set_title(h: HWND, t: &str) {
    unsafe {
        let _ = SetWindowTextW(h, &HSTRING::from(t));
    }
}

unsafe extern "system" fn proc_(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match m {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(h, &mut ps);
            let mut r = RECT::default();
            let _ = GetClientRect(h, &mut r);
            let (w, hh) = (r.right.max(1), r.bottom.max(1));
            let k = k();
            let drawn = APP.with(|a| {
                let Ok(mut a) = a.try_borrow_mut() else { return false };
                let Some(app) = a.as_mut() else { return false };
                SURF.with(|s| {
                    let Ok(mut s) = s.try_borrow_mut() else { return false };
                    let Some(s) = s.as_mut() else { return false };
                    if s.begin(w, hh).is_err() {
                        return false;
                    }
                    let (fw, fh, t) = (w as f32 / k, hh as f32 / k, tb(h));
                    note_side(0.0);
                    s.shift(0.0, t);
                    s.clip(0.0, 0.0, fw, fh - t);
                    ctx::timed("paint", || app.render(s, fw, fh - t));
                    s.unclip();
                    s.shift(0.0, 0.0);
                    if frame(h) > 0.0 {
                        draw_title(h, s, fw);
                    }
                    ctx::timed("copy", || s.blit(dc, w, hh));
                    true
                })
            });
            if !drawn {
                // app sedang sibuk (dialog atau menu terbuka): tampilkan gambar terakhir
                SURF.with(|s| {
                    if let Ok(s) = s.try_borrow() {
                        if let Some(s) = s.as_ref() {
                            s.copy_to(dc, w, hh);
                        }
                    }
                });
            }
            let _ = EndPaint(h, &ps);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        // the whole window is drawn by Rusted: no Windows title bar
        WM_NCCALCSIZE if wp.0 != 0 => {
            if IsZoomed(h).as_bool() {
                let p = &mut *(lp.0 as *mut NCCALCSIZE_PARAMS);
                let b = GetSystemMetrics(SM_CXFRAME) + GetSystemMetrics(SM_CXPADDEDBORDER);
                p.rgrc[0].left += b;
                p.rgrc[0].right -= b;
                p.rgrc[0].top += b;
                p.rgrc[0].bottom -= b;
            }
            LRESULT(0)
        }
        WM_NCHITTEST => {
            let mut r = RECT::default();
            let _ = GetWindowRect(h, &mut r);
            let k = k();
            let (sx, sy) = ((lp.0 & 0xffff) as i16 as i32, ((lp.0 >> 16) & 0xffff) as i16 as i32);
            let (x, y) = ((sx - r.left) as f32 / k, (sy - r.top) as f32 / k);
            let (w, hh) = ((r.right - r.left) as f32 / k, (r.bottom - r.top) as f32 / k);
            let sizable = GetWindowLongW(h, GWL_STYLE) as u32 & WS_THICKFRAME.0 != 0 && !IsZoomed(h).as_bool();
            if sizable {
                let e = 6.0;
                let (l, rt, t, b) = (x < e, x >= w - e, y < e, y >= hh - e);
                let c = match (l, rt, t, b) {
                    (true, _, true, _) => HTTOPLEFT,
                    (_, true, true, _) => HTTOPRIGHT,
                    (true, _, _, true) => HTBOTTOMLEFT,
                    (_, true, _, true) => HTBOTTOMRIGHT,
                    (true, ..) => HTLEFT,
                    (_, true, ..) => HTRIGHT,
                    (_, _, true, _) => HTTOP,
                    (_, _, _, true) => HTBOTTOM,
                    _ => 0,
                };
                if c != 0 {
                    return LRESULT(c as isize);
                }
            }
            let hot = mac() && HOT.with(|l| l.borrow().iter().any(|a| x >= a.0 && x < a.0 + a.2 && y >= a.1 && y < a.1 + a.3));
            LRESULT(if y < frame(h) && light_at(x, y).is_none() && !hot { HTCAPTION } else { HTCLIENT } as isize)
        }
        WM_NCACTIVATE => {
            redraw(h);
            DefWindowProcW(h, m, wp, LPARAM(-1))
        }
        WM_SETTEXT => {
            let r = DefWindowProcW(h, m, wp, lp);
            redraw(h);
            r
        }
        WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_LBUTTONDBLCLK if frame(h) > 0.0 && title_mouse(h, m, lp) => LRESULT(0),
        crate::gfx::WM_MOUSELEAVE => {
            if LIGHT.with(|l| l.replace((None, None))).0.is_some() {
                redraw(h);
            }
            pass(h, m, wp, lp)
        }
        WM_SIZE => {
            let k = k();
            let (w, hh) = ((lp.0 & 0xffff) as f32 / k, ((lp.0 >> 16) & 0xffff) as f32 / k);
            APP.with(|a| {
                if let Ok(mut a) = a.try_borrow_mut() {
                    if let Some(a) = a.as_mut() {
                        a.resized(w, (hh - tb(h)).max(1.0));
                    }
                }
            });
            redraw(h);
            pass(h, m, wp, lp)
        }
        WM_GETMINMAXINFO => {
            let mi = &mut *(lp.0 as *mut MINMAXINFO);
            let (mw, mh) = MIN.with(|m| m.get());
            mi.ptMinTrackSize = POINT { x: (mw * k()) as i32, y: (mh * k()) as i32 };
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let k = ((wp.0 >> 16) & 0xffff) as f32 / 96.0;
            K.with(|c| c.set(k));
            SURF.with(|s| {
                if let Ok(mut s) = s.try_borrow_mut() {
                    *s = Surface::opaque(k).ok();
                }
            });
            let r = &*(lp.0 as *const RECT);
            let _ = SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            LRESULT(0)
        }
        ctx::WM_ICON => {
            redraw(h);
            LRESULT(0)
        }
        ctx::WM_TICK => {
            ctx::timed_frame();
            let more = APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(|a| a.tick())).unwrap_or(false));
            ctx::tick_done(more);
            redraw(h);
            LRESULT(0)
        }
        m if m == crate::cfg::changed_msg() || (m == WM_SETTINGCHANGE && crate::cfg::s("theme") == "system") => {
            crate::cfg::reload();
            crate::menu::dark();
            style_caption(h);
            APP.with(|a| {
                if let Ok(mut a) = a.try_borrow_mut() {
                    if let Some(a) = a.as_mut() {
                        a.settings_changed(h);
                    }
                }
            });
            let _ = RedrawWindow(Some(h), None, None, RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_FRAME);
            pass(h, m, wp, lp)
        }
        WM_CLOSE => {
            let ok = APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(|a| a.close())).unwrap_or(true));
            if ok {
                let _ = DestroyWindow(h);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => pass(h, m, wp, lp),
    }
}

/// Mouse on the window buttons; true when the message was used
unsafe fn title_mouse(h: HWND, m: u32, lp: LPARAM) -> bool {
    // the app is dragging something (a slider, a selection): leave the mouse to it
    if windows::Win32::UI::Input::KeyboardAndMouse::GetCapture() == h {
        return false;
    }
    let (x, y) = mouse(lp);
    let at = light_at(x, y);
    let (over, press) = LIGHT.with(|l| l.get());
    let next = match m {
        WM_MOUSEMOVE => (at, press),
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => (at, at),
        _ => (at, None),
    };
    if next != (over, press) {
        LIGHT.with(|l| l.set(next));
        redraw(h);
        if at.is_some() {
            use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
            let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            let _ = TrackMouseEvent(&mut t);
        }
    }
    if m == WM_LBUTTONUP && press.is_some() {
        if press == at {
            match at {
                Some(0) => {
                    let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
                Some(1) => {
                    crate::genie::ask_minimize(h);
                }
                Some(2) if GetWindowLongW(h, GWL_STYLE) as u32 & WS_THICKFRAME.0 != 0 => {
                    crate::genie::zoom(h, !IsZoomed(h).as_bool());
                }
                _ => {}
            }
        }
        return true;
    }
    at.is_some()
}

unsafe fn pass(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // apps work in their own coordinates, below the title bar
    let raw = lp;
    let lp = match m {
        WM_MOUSEMOVE..=WM_MBUTTONDBLCLK | WM_XBUTTONDOWN | WM_XBUTTONUP | WM_XBUTTONDBLCLK => {
            let y = ((lp.0 >> 16) & 0xffff) as i16 as i32 - top_px(h);
            LPARAM((((y as i16 as u16 as u32) << 16) | (lp.0 as u32 & 0xffff)) as i32 as isize)
        }
        _ => lp,
    };
    let r = APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().and_then(|a| a.handle(h, m, wp, lp))));
    match r {
        Some(r) => r,
        None => DefWindowProcW(h, m, wp, raw),
    }
}

/// Buat jendela app lalu jalankan sampai ditutup
pub fn run(spec: Spec, make: impl FnOnce(HWND) -> Box<dyn App>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        crate::cfg::init();
        crate::menu::dark();
        // a single sticky note keeps its own small frame
        MAC.with(|m| m.set(spec.kind != Kind::Settings && spec.title != "Sticky Note"));
        let aumid = HSTRING::from(spec.kind.aumid());
        let _ = SetCurrentProcessExplicitAppUserModelID(&aumid);
        let inst = GetModuleHandleW(None).unwrap_or_default();
        let class = HSTRING::from(format!("RustedApp{}", spec.kind.arg()));
        let big = icons::hicon(spec.kind, 48);
        let small = icons::hicon(spec.kind, 20);
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(proc_),
            hInstance: inst.into(),
            lpszClassName: PCWSTR(class.as_ptr()),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: big.unwrap_or_default(),
            hIconSm: small.unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let k0 = GetDpiForSystem() as f32 / 96.0;
        MIN.with(|m| m.set(spec.min));
        let (_, work) = ctx::screen();
        let (w, h) = (((spec.w * k0) as i32).min(work.right - work.left), ((spec.h * k0) as i32).min(work.bottom - work.top));
        let x = work.left + (work.right - work.left - w) / 2;
        let y = work.top + (work.bottom - work.top - h) / 2;
        let style = WS_CLIPCHILDREN | if spec.resizable { WS_OVERLAPPEDWINDOW } else { WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX };
        let Ok(hwnd) = CreateWindowExW(WINDOW_EX_STYLE(0), PCWSTR(class.as_ptr()), &HSTRING::from(spec.title.as_str()), style, x, y, w, h, None, None, Some(inst.into()), None) else { return };
        K.with(|c| c.set(GetDpiForWindow(hwnd) as f32 / 96.0));
        // title bar matches the content
        style_caption(hwnd);
        KIND.with(|c| c.set(Some(spec.kind)));
        let round: i32 = 2;
        let _ = DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(33), &round as *const _ as _, 4);
        let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
        set_window_aumid(hwnd, &spec.kind.aumid());
        ctx::set_msg_hwnd(hwnd);
        ctx::start_anim_thread();
        SURF.with(|s| *s.borrow_mut() = Surface::opaque(k()).ok());
        let app = make(hwnd);
        APP.with(|a| *a.borrow_mut() = Some(app));
        // the on-screen keyboard must not take the focus
        let quiet = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE.0 != 0;
        let _ = ShowWindow(hwnd, if quiet { SW_SHOWNOACTIVATE } else { SW_SHOW });
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        // drawing objects must be released before the process ends: left to the thread cleanup at exit,
        // Direct2D uses its thread pool after Windows has already shut it down and the process crashes
        let app = APP.with(|a| a.borrow_mut().take());
        drop(app);
        let surf = SURF.with(|s| s.borrow_mut().take());
        drop(surf);
    }
}

/// AUMID di properti jendela supaya Dock (dan taskbar Windows) mengenali app ini
fn set_window_aumid(hwnd: HWND, id: &str) {
    const PKEY_AUMID: PROPERTYKEY = PROPERTYKEY { fmtid: windows::core::GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3), pid: 5 };
    unsafe {
        let Ok(store): windows::core::Result<IPropertyStore> = SHGetPropertyStoreForWindow(hwnd) else { return };
        use windows::Win32::System::Com::StructuredStorage::*;
        use windows::Win32::System::Variant::VT_LPWSTR;
        // VT_LPWSTR yang dialokasikan CoTaskMemAlloc (dibebaskan PropVariantClear)
        let wide: Vec<u16> = id.encode_utf16().chain(std::iter::once(0)).collect();
        let mem = CoTaskMemAlloc(wide.len() * 2) as *mut u16;
        if mem.is_null() {
            return;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), mem, wide.len());
        let mut v = PROPVARIANT::default();
        (*v.Anonymous.Anonymous).vt = VT_LPWSTR;
        (*v.Anonymous.Anonymous).Anonymous.pwszVal = PWSTR(mem);
        let _ = store.SetValue(&PKEY_AUMID, &v);
        let _ = store.Commit();
        let _ = PropVariantClear(&mut v);
    }
}

// ---------- komponen ----------

/// Daftar area yang bisa diklik pada frame terakhir
#[derive(Default)]
pub struct Hits {
    list: Vec<(u32, f32, f32, f32, f32)>,
    /// scrolled content above this line is under the toolbar and cannot be clicked
    pub floor: f32,
}

impl Hits {
    pub fn clear(&mut self) {
        self.list.clear();
        self.floor = 0.0;
        HOT.with(|l| l.borrow_mut().clear());
    }
    pub fn add(&mut self, id: u32, x: f32, y: f32, w: f32, h: f32) {
        let (y, h) = if y < self.floor { (self.floor, h - (self.floor - y)) } else { (y, h) };
        if h <= 0.0 {
            return;
        }
        if y < BAR {
            HOT.with(|l| l.borrow_mut().push((x, y, w, h)));
        }
        self.list.push((id, x, y, w, h));
    }
    pub fn at(&self, x: f32, y: f32) -> Option<u32> {
        self.list.iter().rev().find(|(_, hx, hy, hw, hh)| x >= *hx && x < hx + hw && y >= *hy && y < hy + hh).map(|h| h.0)
    }
}

/// Text button; `primary` = accent color
pub fn button(s: &mut Surface, x: f32, y: f32, w: f32, h: f32, label: &str, hover: bool, primary: bool, enabled: bool) {
    let bg = if !enabled {
        alpha(FG, 0.06)
    } else if primary {
        if hover { rgb(0x339dff) } else { ACCENT }
    } else if hover {
        alpha(FG, 0.16)
    } else {
        alpha(FG, 0.10)
    };
    if mac() {
        let bh = h.min(28.0).max(h - 6.0);
        s.rrect(x, y + (h - bh) / 2.0, w, bh, bh / 2.0, bg);
    } else {
        s.rrect(x, y, w, h, 7.0, bg);
    }
    let ink = if !enabled { alpha(FG, 0.35) } else if primary { crate::gfx::on_accent() } else { FG };
    s.text(label, x, y, w, h, 13.0, 500, ink, Align::C);
}

/// Tombol ikon kecil di toolbar
pub fn icon_button(s: &mut Surface, x: f32, y: f32, size: f32, glyph: char, hover: bool, enabled: bool) {
    if hover && enabled {
        s.rrect(x, y, size, size, if mac() { size / 2.0 } else { 7.0 }, alpha(FG, 0.12));
    }
    s.glyph(glyph, x, y, size, size, 15.0, if enabled { FG } else { alpha(FG, 0.3) });
}

thread_local! {
    /// where moving parts of controls are now, by name
    static GLIDE: RefCell<std::collections::HashMap<u64, (f32, std::time::Instant)>> = RefCell::new(std::collections::HashMap::new());
    static MOVING: Cell<bool> = const { Cell::new(false) };
}

/// Value of a moving part that follows `target` smoothly; `name` tells the parts of a window apart
pub fn glide(name: &str, target: f32) -> f32 {
    use std::hash::{Hash, Hasher};
    if !crate::cfg::anim("anim_controls") {
        return target;
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    name.hash(&mut h);
    GLIDE.with(|g| {
        let mut g = g.borrow_mut();
        if g.len() > 600 {
            g.clear();
        }
        let now = std::time::Instant::now();
        let e = g.entry(h.finish()).or_insert((target, now));
        let dt = now.duration_since(e.1).as_secs_f32();
        e.1 = now;
        if crate::ui::approach(&mut e.0, target, 20.0, if dt > 0.05 { 1.0 / 60.0 } else { dt }) {
            MOVING.with(|m| m.set(true));
            ctx::animate();
        }
        e.0
    })
}

/// A control moved since the last question (the panels of the shell draw only when asked to)
pub fn moving() -> bool {
    MOVING.with(|m| m.replace(false))
}

/// Switch that slides to its new position
pub fn switch(s: &mut Surface, name: &str, x: f32, y: f32, on: bool, enabled: bool) {
    let t = glide(name, on as u8 as f32);
    toggle(s, x, y, t, enabled);
}

/// macOS-style switch; `t` = position 0..1 (animated by the caller)
pub fn toggle(s: &mut Surface, x: f32, y: f32, t: f32, enabled: bool) {
    let (w, h) = (40.0, 24.0);
    let off = crate::gfx::themed(alpha(FG, 0.18));
    let on = rgb(crate::cfg::TOGGLE.load(std::sync::atomic::Ordering::Relaxed));
    let raw = s.raw;
    s.raw = true;
    let c = (off.0 + (on.0 - off.0) * t, off.1 + (on.1 - off.1) * t, off.2 + (on.2 - off.2) * t, off.3 + (on.3 - off.3) * t);
    s.opacity = if enabled { 1.0 } else { 0.4 };
    if mac() {
        // flat track with a wide knob
        let (th, kw) = (20.0, 24.0);
        let ty = y + (h - th) / 2.0;
        s.rrect(x, ty, w, th, th / 2.0, c);
        s.rrect(x + 2.0 + (w - kw - 4.0) * t, ty + 2.0, kw, th - 4.0, th / 2.0 - 2.0, rgb(0xffffff));
        s.opacity = 1.0;
        s.raw = raw;
        return;
    }
    s.rrect(x, y, w, h, h / 2.0, c);
    s.circle(x + h / 2.0 + (w - h) * t, y + h / 2.0, h / 2.0 - 2.0, rgb(0xffffff));
    s.opacity = 1.0;
    s.raw = raw;
}

/// Horizontal slider; `t` = 0..1
pub fn slider(s: &mut Surface, x: f32, y: f32, w: f32, t: f32, hover: bool) {
    let t = t.clamp(0.0, 1.0);
    let cy = y + 12.0;
    s.rrect(x, cy - 2.0, w, 4.0, 2.0, alpha(FG, 0.18));
    s.rrect(x, cy - 2.0, w * t, 4.0, 2.0, ACCENT);
    let kx = x + w * t;
    if mac() {
        let (kw, kh) = if hover { (24.0, 17.0) } else { (22.0, 15.0) };
        let kx = (x + w * t).clamp(x + kw / 2.0, x + w - kw / 2.0);
        s.shadow(kx - kw / 2.0, cy - kh / 2.0, kw, kh, kh / 2.0, 3.0, 0.3);
        let raw = s.raw;
        s.raw = true;
        s.rrect(kx - kw / 2.0, cy - kh / 2.0, kw, kh, kh / 2.0, rgb(0xffffff));
        s.raw = raw;
        return;
    }
    s.circle(kx, cy, if hover { 9.0 } else { 8.0 }, (0.0, 0.0, 0.0, 0.25));
    let raw = s.raw;
    s.raw = true;
    s.circle(kx, cy, if hover { 8.0 } else { 7.0 }, rgb(0xffffff));
    s.raw = raw;
}

/// Segmented control: returns nothing, hit areas are added by the caller with `segment_rects`
pub fn segmented(s: &mut Surface, x: f32, y: f32, w: f32, labels: &[&str], sel: usize, hover: Option<usize>) {
    let h = 28.0;
    let n = labels.len().max(1) as f32;
    let sw = w / n;
    // the marker slides to the chosen part
    let at = (sel < labels.len()).then(|| x + sw * glide(&format!("{x}{w}{}", labels.join("|")), sel as f32));
    if mac() {
        s.rrect(x, y, w, h, h / 2.0, alpha(FG, 0.07));
        if let Some(px) = at {
            s.rrect(px + 2.0, y + 2.0, sw - 4.0, h - 4.0, h / 2.0 - 2.0, alpha(FG, 0.17));
        }
        for (i, l) in labels.iter().enumerate() {
            let sx = x + sw * i as f32;
            let on = i == sel;
            if !on && hover == Some(i) {
                s.rrect(sx + 2.0, y + 2.0, sw - 4.0, h - 4.0, h / 2.0 - 2.0, alpha(FG, 0.05));
            }
            s.text(l, sx, y, sw, h, 12.5, if on { 600 } else { 400 }, FG, Align::C);
        }
        return;
    }
    s.rrect(x, y, w, h, 7.0, alpha(FG, 0.08));
    if let Some(px) = at {
        s.rrect(px + 2.0, y + 2.0, sw - 4.0, h - 4.0, 6.0, ACCENT);
    }
    for (i, l) in labels.iter().enumerate() {
        let sx = x + sw * i as f32;
        if i != sel && hover == Some(i) {
            s.rrect(sx + 2.0, y + 2.0, sw - 4.0, h - 4.0, 6.0, alpha(FG, 0.08));
        }
        s.text(l, sx, y, sw, h, 12.5, if i == sel { 600 } else { 400 }, if i == sel { crate::gfx::on_accent() } else { FG }, Align::C);
    }
}

// ---------- dialog file ----------

/// Rusted Files as a dialog in its own process; this window waits for the answer
fn dialog(owner: HWND, mode: &str, exts: &str, name: &str) -> Option<String> {
    use windows::Win32::System::Threading::INFINITE;
    use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let out = std::env::temp_dir().join(format!("rusted-pick-{}-{}.txt", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let _ = std::fs::remove_file(&out);
    let mut c = std::process::Command::new(std::env::current_exe().ok()?).arg("pick").arg(mode).arg(&out).arg(exts).arg(name).spawn().ok()?;
    unsafe {
        let _ = AllowSetForegroundWindow(c.id());
        let _ = EnableWindow(owner, false);
        let h = HANDLE(std::os::windows::io::AsRawHandle::as_raw_handle(&c) as _);
        loop {
            let r = MsgWaitForMultipleObjects(Some(&[h]), false, INFINITE, QS_ALLINPUT);
            if r.0 != 1 {
                break;
            }
            let mut m = MSG::default();
            while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                if m.message == WM_QUIT {
                    let _ = c.kill();
                    PostQuitMessage(0);
                    let _ = EnableWindow(owner, true);
                    return None;
                }
                let _ = TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
        let _ = c.wait();
        let _ = EnableWindow(owner, true);
        let _ = SetForegroundWindow(owner);
    }
    let r = std::fs::read_to_string(&out).ok().filter(|s| !s.is_empty());
    let _ = std::fs::remove_file(&out);
    r
}

pub fn open_file(owner: HWND, list: &[(&str, &str)]) -> Option<String> {
    let e = list.first().map(|l| l.1).unwrap_or("");
    dialog(owner, "open", if e.contains("*.*") { "" } else { e }, "")
}

pub fn pick_folder(owner: HWND) -> Option<String> {
    dialog(owner, "folder", "", "")
}

pub fn save_file(owner: HWND, name: &str, list: &[(&str, &str)], ext: &str) -> Option<String> {
    // the default extension comes first
    let first = format!("*.{ext}");
    let mut v = vec![first.clone()];
    let e = list.first().map(|l| l.1).unwrap_or("");
    v.extend(e.split(';').filter(|x| *x != first && *x != "*.*").map(|x| x.to_string()));
    dialog(owner, "save", &v.join(";"), name)
}

/// Ask yes/no/cancel. 1 = yes, 2 = no, 0 = cancel
pub fn ask3(owner: HWND, text: &str) -> u8 {
    match crate::popup::dialog(Some(owner), text, &["Save", "Don\u{2019}t Save", "Cancel"], 2) {
        0 => 1,
        1 => 2,
        _ => 0,
    }
}

pub fn ask(owner: HWND, text: &str) -> bool {
    crate::popup::dialog(Some(owner), text, &["Continue", "Cancel"], 1) == 0
}

pub fn warn(owner: HWND, text: &str) {
    crate::popup::dialog(Some(owner), text, &["OK"], 0);
}

/// Buka file dengan app bawaannya (atau dialog "Buka dengan" kalau `choose`)
pub fn shell_open(path: &str, choose: bool) {
    unsafe {
        let p = HSTRING::from(path);
        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_INVOKEIDLIST,
            lpVerb: if choose { w!("openas") } else { PCWSTR::null() },
            lpFile: PCWSTR(p.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        let _ = ShellExecuteExW(&mut info);
    }
}

pub fn properties(path: &str) {
    unsafe {
        let p = HSTRING::from(path);
        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_INVOKEIDLIST,
            lpVerb: w!("properties"),
            lpFile: PCWSTR(p.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        let _ = ShellExecuteExW(&mut info);
    }
}
