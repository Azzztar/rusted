//! Screenshot: the screen is frozen, then an area, a window or everything can be picked. The picture
//! goes to the clipboard and to Pictures\Screenshots.
use crate::appkit;
use crate::ctx;
use crate::gfx::{alpha, Align, Px, Surface, ACCENT, FG};
use crate::wins;
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;
use windows::core::{w, BOOL};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Area,
    Window,
    Full,
}

struct Shot {
    hwnd: HWND,
    surf: Surface,
    k: f32,
    /// all screens together
    at: (i32, i32),
    size: (i32, i32),
    /// main screen, relative to the picture
    main: RECT,
    pic: Arc<Px>,
    wins: Vec<RECT>,
    mode: Mode,
    start: Option<(i32, i32)>,
    cur: (i32, i32),
    hover: Option<usize>,
    done: Option<RECT>,
}

thread_local! {
    static SHOT: RefCell<Option<Shot>> = const { RefCell::new(None) };
}

/// Copy a part of the screen as BGRA
pub fn grab(x: i32, y: i32, w: i32, h: i32) -> Option<Px> {
    unsafe {
        let sc = GetDC(None);
        let dc = CreateCompatibleDC(Some(sc));
        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: 40, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() }, ..Default::default() };
        let mut bits = std::ptr::null_mut();
        let bmp = CreateDIBSection(Some(dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        let old = SelectObject(dc, bmp.into());
        let ok = BitBlt(dc, 0, 0, w, h, Some(sc), x, y, SRCCOPY).is_ok();
        let _ = GdiFlush();
        let mut buf = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize).to_vec();
        SelectObject(dc, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(dc);
        ReleaseDC(None, sc);
        buf.chunks_exact_mut(4).for_each(|p| p[3] = 255);
        ok.then_some(Px { w: w as u32, h: h as u32, buf })
    }
}

/// Pictures\<sub>, created when needed
pub fn pictures(sub: &str) -> PathBuf {
    use windows::Win32::UI::Shell::*;
    let base = unsafe {
        SHGetKnownFolderPath(&FOLDERID_Pictures, KF_FLAG_DEFAULT, None).ok().and_then(|p| {
            let s = p.to_string().ok();
            windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
            s
        })
    };
    let d = base.map(PathBuf::from).unwrap_or_else(|| PathBuf::from(std::env::var("USERPROFILE").unwrap_or_default()).join("Pictures")).join(sub);
    let _ = std::fs::create_dir_all(&d);
    d
}

/// "2026-12-22 19.06.12"
pub fn stamp() -> String {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{}-{:02}-{:02} {:02}.{:02}.{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

impl Shot {
    fn picked(&self) -> Option<RECT> {
        match self.mode {
            Mode::Full => None,
            Mode::Window => self.hover.map(|i| self.wins[i]),
            Mode::Area => self.start.map(|s| RECT { left: s.0.min(self.cur.0), top: s.1.min(self.cur.1), right: s.0.max(self.cur.0), bottom: s.1.max(self.cur.1) }),
        }
    }

    fn bar(&self) -> (f32, f32, f32, f32) {
        let k = self.k;
        let (l, r, t) = (self.main.left as f32 / k, self.main.right as f32 / k, self.main.top as f32 / k);
        let w = 436.0;
        ((l + r - w) / 2.0, t + 56.0, w, 52.0)
    }

    fn button(&self, i: usize) -> (f32, f32, f32, f32) {
        let (x, y, _, _) = self.bar();
        if i == 3 {
            (x + 8.0 + 3.0 * 126.0, y + 8.0, 42.0, 36.0)
        } else {
            (x + 8.0 + i as f32 * 126.0, y + 8.0, 120.0, 36.0)
        }
    }

    fn render(&mut self, dc: HDC) {
        let (w, h) = self.size;
        if self.surf.begin(w, h).is_err() {
            return;
        }
        let k = self.k;
        let (fw, fh) = (w as f32 / k, h as f32 / k);
        let pick = self.picked().map(|r| (r.left as f32 / k, r.top as f32 / k, (r.right - r.left) as f32 / k, (r.bottom - r.top) as f32 / k));
        let bar = self.bar();
        let btn: Vec<_> = (0..4).map(|i| self.button(i)).collect();
        let s = &mut self.surf;
        s.raw = true;
        s.fast = true;
        s.image("screen", &self.pic, 0.0, 0.0, fw, fh);
        s.rrect(0.0, 0.0, fw, fh, 0.0, (0.0, 0.0, 0.0, 0.42));
        if let Some((x, y, pw, ph)) = pick.filter(|p| p.2 > 0.5 && p.3 > 0.5) {
            s.clip(x, y, pw, ph);
            s.image("screen", &self.pic, 0.0, 0.0, fw, fh);
            s.unclip();
            s.rrect_line(x - 0.5, y - 0.5, pw + 1.0, ph + 1.0, 0.0, (1.0, 1.0, 1.0, 0.95), 1.5);
            let l = format!("{} \u{00D7} {}", (pw * k).round(), (ph * k).round());
            let lw = s.measure(&l, 12.0, 600) + 18.0;
            let ly = if y + ph + 34.0 < fh { y + ph + 8.0 } else { y + ph - 34.0 };
            s.rrect(x + (pw - lw) / 2.0, ly, lw, 24.0, 12.0, (0.0, 0.0, 0.0, 0.75));
            s.text(&l, x + (pw - lw) / 2.0, ly, lw, 24.0, 12.0, 600, (1.0, 1.0, 1.0, 1.0), Align::C);
        }
        s.raw = false;
        if self.start.is_none() {
            let (x, y, bw, bh) = bar;
            s.shadow(x, y, bw, bh, 16.0, 18.0, 0.5);
            s.rrect(x, y, bw, bh, 16.0, crate::popup::PANEL);
            s.rrect_line(x + 0.5, y + 0.5, bw - 1.0, bh - 1.0, 15.5, alpha(FG, 0.12), 1.0);
            let (mx, my) = (self.cur.0 as f32 / k, self.cur.1 as f32 / k);
            for (i, (l, g, m)) in [("Area", '\u{E7A8}', Some(Mode::Area)), ("Window", '\u{E737}', Some(Mode::Window)), ("Full Screen", '\u{E7F4}', Some(Mode::Full)), ("", '\u{E8BB}', None)].into_iter().enumerate() {
                let r = btn[i];
                let on = m == Some(self.mode);
                let hot = mx >= r.0 && mx < r.0 + r.2 && my >= r.1 && my < r.1 + r.3;
                if on || hot {
                    s.rrect(r.0, r.1, r.2, r.3, 10.0, if on { ACCENT } else { alpha(FG, 0.12) });
                }
                let ink = if on { crate::gfx::on_accent() } else { FG };
                if l.is_empty() {
                    s.glyph(g, r.0, r.1, r.2, r.3, 11.0, ink);
                } else {
                    s.glyph(g, r.0 + 8.0, r.1, 24.0, r.3, 14.0, ink);
                    s.text(l, r.0 + 36.0, r.1, r.2 - 40.0, r.3, 13.0, 600, ink, Align::L);
                }
            }
        }
        self.surf.blit(dc, w, h);
    }

    fn on_button(&self, x: i32, y: i32) -> Option<usize> {
        let (mx, my) = (x as f32 / self.k, y as f32 / self.k);
        (0..4).find(|i| {
            let r = self.button(*i);
            mx >= r.0 && mx < r.0 + r.2 && my >= r.1 && my < r.1 + r.3
        })
    }

    fn finish(&mut self, r: Option<RECT>) {
        self.done = r;
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

unsafe extern "system" fn proc_(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let (x, y) = ((lp.0 & 0xffff) as i16 as i32, ((lp.0 >> 16) & 0xffff) as i16 as i32);
    // destroying the window comes back here, so the borrow must end first
    enum Do {
        No,
        Redraw,
        End(Option<RECT>),
    }
    let act = SHOT.with(|s| {
        let Ok(mut s) = s.try_borrow_mut() else { return None };
        let s = s.as_mut()?;
        Some(match m {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(h, &mut ps);
                s.render(dc);
                let _ = EndPaint(h, &ps);
                Do::No
            }
            WM_ERASEBKGND => Do::No,
            WM_MOUSEMOVE => {
                s.cur = (x, y);
                if s.mode == Mode::Window {
                    s.hover = s.wins.iter().position(|r| x >= r.left && x < r.right && y >= r.top && y < r.bottom);
                }
                Do::Redraw
            }
            WM_LBUTTONDOWN => {
                s.cur = (x, y);
                match s.on_button(x, y) {
                    Some(3) => Do::End(None),
                    Some(2) => Do::End(Some(RECT { left: 0, top: 0, right: s.size.0, bottom: s.size.1 })),
                    Some(i) => {
                        s.mode = [Mode::Area, Mode::Window][i];
                        s.hover = None;
                        Do::Redraw
                    }
                    None if s.mode == Mode::Window => match s.hover {
                        Some(i) => Do::End(Some(s.wins[i])),
                        None => Do::No,
                    },
                    None => {
                        s.start = Some((x, y));
                        SetCapture(h);
                        Do::Redraw
                    }
                }
            }
            WM_LBUTTONUP if s.start.is_some() => {
                let _ = ReleaseCapture();
                s.cur = (x, y);
                let r = s.picked().unwrap_or_default();
                if r.right - r.left > 3 && r.bottom - r.top > 3 {
                    Do::End(Some(r))
                } else {
                    s.start = None;
                    Do::Redraw
                }
            }
            WM_RBUTTONUP => Do::End(None),
            WM_KEYDOWN if wp.0 as u16 == VK_ESCAPE.0 => Do::End(None),
            WM_KEYDOWN if wp.0 as u16 == VK_RETURN.0 => Do::End(Some(RECT { left: 0, top: 0, right: s.size.0, bottom: s.size.1 })),
            WM_ACTIVATE if wp.0 & 0xffff == 0 => Do::End(None),
            _ => return None,
        })
    });
    match act {
        None => {
            if m == WM_DESTROY {
                PostQuitMessage(0);
            }
            DefWindowProcW(h, m, wp, lp)
        }
        Some(Do::No) => LRESULT(if m == WM_ERASEBKGND { 1 } else { 0 }),
        Some(Do::Redraw) => {
            appkit::redraw(h);
            LRESULT(0)
        }
        Some(Do::End(r)) => {
            SHOT.with(|s| {
                if let Ok(mut s) = s.try_borrow_mut() {
                    if let Some(s) = s.as_mut() {
                        if s.done.is_none() {
                            s.finish(r);
                        }
                    }
                }
            });
            LRESULT(0)
        }
    }
}

/// Windows on screen from front to back
fn windows_at(x: i32, y: i32) -> Vec<RECT> {
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        let v = &mut *(l.0 as *mut Vec<RECT>);
        if IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool() && wins::is_app_window(h) {
            let mut c = 0u32;
            let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut c as *mut _ as _, 4);
            let mut r = RECT::default();
            if c == 0 && DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as _, 16).is_ok() && r.right - r.left > 40 {
                v.push(r);
            }
        }
        TRUE
    }
    let mut v: Vec<RECT> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut v as *mut _ as isize));
    }
    v.iter().map(|r| RECT { left: r.left - x, top: r.top - y, right: r.right - x, bottom: r.bottom - y }).collect()
}

/// Copy, save, and tell the shell to show a banner
fn deliver(p: &Px, r: RECT) {
    let (l, t) = (r.left.max(0) as usize, r.top.max(0) as usize);
    let (rr, b) = ((r.right.max(0) as usize).min(p.w as usize), (r.bottom.max(0) as usize).min(p.h as usize));
    if rr <= l || b <= t {
        return;
    }
    let (w, h) = (rr - l, b - t);
    let mut out = Vec::with_capacity(w * h * 4);
    for y in t..b {
        let o = (y * p.w as usize + l) * 4;
        out.extend_from_slice(&p.buf[o..o + w * 4]);
    }
    unsafe {
        // the clipboard needs a window as its owner
        if let Ok(o) = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), None, WS_POPUP, 0, 0, 0, 0, None, None, None, None) {
            crate::clip::set_image(o, w as u32, h as u32, &out);
            let _ = DestroyWindow(o);
        }
    }
    let f = pictures("Screenshots").join(format!("Screenshot {}.png", stamp()));
    match crate::foto::save(&f, w as u32, h as u32, &out) {
        Ok(()) => crate::alarms::banner("Screenshot", "Screenshot copied", &format!("Saved as {}", f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()), &f.to_string_lossy()),
        Err(e) => crate::alarms::banner("Screenshot", "Screenshot copied", &format!("It could not be saved: {e}"), ""),
    }
}

pub fn main(arg: Option<String>) {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        // Search or a menu may still be on its way out
        std::thread::sleep(std::time::Duration::from_millis(160));
        let (x, y) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
        let (w, h) = (GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN));
        let Some(pic) = grab(x, y, w, h) else { return };
        let pic = Arc::new(pic);
        if arg.as_deref() == Some("full") {
            return deliver(&pic, RECT { left: 0, top: 0, right: w, bottom: h });
        }
        let inst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: inst.into(), lpszClassName: w!("RustedAppscreenshot"), hCursor: LoadCursorW(None, IDC_CROSS).unwrap_or_default(), ..Default::default() };
        RegisterClassW(&wc);
        let Ok(hwnd) = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW, w!("RustedAppscreenshot"), w!("Screenshot"), WS_POPUP, x, y, w, h, None, None, Some(inst.into()), None) else { return };
        let k = ctx::scale();
        let Ok(surf) = Surface::opaque(k) else { return };
        let (m, _) = ctx::screen();
        let mode = if arg.as_deref() == Some("window") { Mode::Window } else { Mode::Area };
        SHOT.with(|s| {
            *s.borrow_mut() = Some(Shot {
                hwnd,
                surf,
                k,
                at: (x, y),
                size: (w, h),
                main: RECT { left: m.left - x, top: m.top - y, right: m.right - x, bottom: m.bottom - y },
                pic,
                wins: windows_at(x, y),
                mode,
                start: None,
                cur: (-1, -1),
                hover: None,
                done: None,
            })
        });
        let _ = ShowWindow(hwnd, SW_SHOW);
        wins::activate(hwnd);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if let Some(s) = SHOT.with(|s| s.borrow_mut().take()) {
            let (pic, r) = (s.pic.clone(), s.done);
            let _ = s.at;
            drop(s);
            if let Some(r) = r {
                deliver(&pic, r);
            }
        }
    }
}
