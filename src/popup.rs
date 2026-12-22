//! Rusted's own menus and dialogs, drawn in the macOS style instead of using Windows menus and
//! message boxes. Both run a small nested message loop and return the choice, so callers stay simple.
use crate::ctx;
use crate::gfx::{alpha, on_accent, rgb, Align, Color, Surface, ACCENT, FG};
use crate::menu::Entry;
use std::cell::Cell;
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Space around the panel for its shadow
const M: f32 = 18.0;
pub const PANEL: Color = rgb(0x28282a);

thread_local! {
    static CLOSED: Cell<bool> = const { Cell::new(false) };
}

unsafe extern "system" fn proc_(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match m {
        WM_ACTIVATE if (wp.0 & 0xffff) as u32 == WA_INACTIVE => {
            CLOSED.with(|c| c.set(true));
            // wake the nested loop
            let _ = PostMessageW(Some(h), WM_NULL, WPARAM(0), LPARAM(0));
            LRESULT(0)
        }
        WM_CLOSE => {
            CLOSED.with(|c| c.set(true));
            LRESULT(0)
        }
        _ => DefWindowProcW(h, m, wp, lp),
    }
}

fn window(owner: Option<HWND>) -> HWND {
    unsafe {
        let inst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: inst.into(), lpszClassName: w!("RustedPopup"), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() };
        RegisterClassW(&wc);
        CreateWindowExW(WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST, w!("RustedPopup"), w!("Rusted"), WS_POPUP, 0, 0, 1, 1, owner, None, Some(inst.into()), None).unwrap_or_default()
    }
}

/// Panel background shared by menus, dialogs and menu bar panels
pub fn backdrop(s: &mut Surface, x: f32, y: f32, w: f32, h: f32, r: f32) {
    s.shadow(x, y, w, h, r, 16.0, 0.42);
    s.rrect(x, y, w, h, r, alpha(PANEL, 0.975));
    s.rrect_line(x + 0.5, y + 0.5, w - 1.0, h - 1.0, r - 0.5, alpha(FG, 0.14), 1.0);
}

fn work_area(x: i32, y: i32) -> RECT {
    unsafe {
        let m = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(m, &mut mi);
        mi.rcMonitor
    }
}

fn pos(lp: LPARAM, k: f32) -> (f32, f32) {
    ((lp.0 & 0xffff) as i16 as f32 / k, ((lp.0 >> 16) & 0xffff) as i16 as f32 / k)
}

const ROW: f32 = 27.0;
const SEP: f32 = 11.0;
const PAD: f32 = 6.0;

fn height(e: &Entry) -> f32 {
    if matches!(e, Entry::Sep) {
        SEP
    } else {
        ROW
    }
}

/// Show a menu at a screen point (pixels); returns the chosen id, 0 when dismissed
pub fn menu(entries: &[Entry], x: i32, y: i32, above: bool) -> usize {
    let k = ctx::scale();
    let Ok(mut surf) = Surface::new(k) else { return 0 };
    let prev = unsafe { GetForegroundWindow() };
    let h = window(None);
    if h.is_invalid() {
        return 0;
    }
    let mut w = 150.0f32;
    for e in entries {
        if let Entry::Item(_, l) | Entry::Off(l) = e {
            w = w.max(surf.measure(l, 13.5, 400) + 44.0);
        }
    }
    let w = w.min(460.0).ceil();
    let full: f32 = entries.iter().map(height).sum::<f32>();
    let mon = work_area(x, y);
    let room = if above { y - mon.top } else { (mon.bottom - y).max((mon.bottom - mon.top) / 2) } as f32 / k - 12.0;
    let view = full.min((room - PAD * 2.0).max(ROW * 4.0));
    let ph = view + PAD * 2.0;
    let (pw_px, ph_px) = ((w * k) as i32, (ph * k) as i32);
    let gap = (4.0 * k) as i32;
    let px = x.min(mon.right - pw_px - gap).max(mon.left + gap);
    let py = if above { y - ph_px } else { y }.min(mon.bottom - ph_px - gap).max(mon.top + gap);
    let m_px = (M * k) as i32;
    let geom = (px - m_px, py - m_px, pw_px + m_px * 2, ph_px + m_px * 2);

    let mut scroll = 0.0f32;
    let mut sel: Option<usize> = None;
    let draw = |surf: &mut Surface, sel: Option<usize>, scroll: f32, op: f32| {
        if surf.begin(geom.2, geom.3).is_err() {
            return;
        }
        let s = surf;
        s.opacity = op;
        backdrop(s, M, M, w, ph, 10.0);
        s.clip(M, M + PAD, w, view);
        let mut ry = M + PAD - scroll;
        for (i, e) in entries.iter().enumerate() {
            let rh = height(e);
            if ry + rh > M && ry < M + ph {
                match e {
                    Entry::Sep => s.line(M + 14.0, ry + rh / 2.0, M + w - 14.0, ry + rh / 2.0, alpha(FG, 0.12), 1.0),
                    Entry::Off(l) => s.text(l, M + 18.0, ry, w - 30.0, rh, 13.5, 400, alpha(FG, 0.38), Align::L),
                    Entry::Item(_, l) => {
                        let on = sel == Some(i);
                        if on {
                            s.rrect(M + PAD, ry, w - PAD * 2.0, rh, 6.0, ACCENT);
                        }
                        s.text(l, M + 18.0, ry, w - 30.0, rh, 13.5, 400, if on { on_accent() } else { FG }, Align::L);
                    }
                }
            }
            ry += rh;
        }
        s.unclip();
        if full > view {
            let bh = (view * view / full).max(24.0);
            let by = M + PAD + (view - bh) * (scroll / (full - view));
            s.rrect(M + w - 5.0, by, 3.0, bh, 1.5, alpha(FG, 0.3));
        }
        s.present(h, geom.0, geom.1, geom.2, geom.3);
    };
    let at = |mx: f32, my: f32, scroll: f32| -> Option<usize> {
        if mx < M || mx > M + w || my < M + PAD || my > M + PAD + view {
            return None;
        }
        let mut ry = M + PAD - scroll;
        for (i, e) in entries.iter().enumerate() {
            let rh = height(e);
            if my >= ry && my < ry + rh {
                return matches!(e, Entry::Item(..)).then_some(i);
            }
            ry += rh;
        }
        None
    };
    let inside = |mx: f32, my: f32| mx >= M && mx <= M + w && my >= M && my <= M + ph;

    CLOSED.with(|c| c.set(false));
    draw(&mut surf, sel, scroll, 1.0);
    let mut chosen = 0;
    let lively = crate::cfg::anim("anim_menus");
    unsafe {
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
        crate::wins::activate(h);
        CLOSED.with(|c| c.set(false));
        SetCapture(h);
        let mut m = MSG::default();
        loop {
            if !GetMessageW(&mut m, None, 0, 0).as_bool() {
                PostQuitMessage(m.wParam.0 as i32);
                break;
            }
            let mut handled = m.hwnd == h;
            if handled {
                let (mx, my) = pos(m.lParam, k);
                match m.message {
                    WM_MOUSEMOVE => {
                        let n = at(mx, my, scroll);
                        if n != sel {
                            sel = n;
                            draw(&mut surf, sel, scroll, 1.0);
                        }
                    }
                    WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN if !inside(mx, my) => break,
                    WM_LBUTTONUP | WM_RBUTTONUP => {
                        if let Some(i) = at(mx, my, scroll) {
                            if let Entry::Item(id, _) = &entries[i] {
                                chosen = *id;
                            }
                            break;
                        }
                        // Windows drops the capture on button up in some cases
                        SetCapture(h);
                    }
                    WM_MOUSEWHEEL => {
                        let d = ((m.wParam.0 >> 16) & 0xffff) as i16 as f32 / 120.0;
                        scroll = (scroll - d * ROW * 3.0).clamp(0.0, (full - view).max(0.0));
                        draw(&mut surf, sel, scroll, 1.0);
                    }
                    WM_KEYDOWN | WM_SYSKEYDOWN => {
                        let vk = VIRTUAL_KEY(m.wParam.0 as u16);
                        let step: i32 = match vk {
                            VK_ESCAPE => break,
                            VK_RETURN | VK_SPACE => {
                                if let Some(Entry::Item(id, _)) = sel.map(|i| &entries[i]) {
                                    chosen = *id;
                                    break;
                                }
                                0
                            }
                            VK_DOWN => 1,
                            VK_UP => -1,
                            _ => 0,
                        };
                        if step != 0 && entries.iter().any(|e| matches!(e, Entry::Item(..))) {
                            let n = entries.len() as i32;
                            let mut i = sel.map(|s| s as i32).unwrap_or(if step > 0 { -1 } else { n });
                            loop {
                                i = (i + step).rem_euclid(n);
                                if matches!(entries[i as usize], Entry::Item(..)) {
                                    break;
                                }
                            }
                            sel = Some(i as usize);
                            let top: f32 = entries[..i as usize].iter().map(height).sum();
                            if top < scroll {
                                scroll = top;
                            } else if top + ROW > scroll + view {
                                scroll = top + ROW - view;
                            }
                            draw(&mut surf, sel, scroll, 1.0);
                        }
                    }
                    _ => handled = false,
                }
            }
            if !handled {
                let _ = TranslateMessage(&m);
                DispatchMessageW(&m);
            }
            if CLOSED.with(|c| c.get()) {
                break;
            }
        }
        let _ = ReleaseCapture();
        if lively {
            // the chosen item blinks once, then the menu fades away
            if chosen > 0 {
                for (s, ms) in [(None, 45), (sel, 55)] {
                    draw(&mut surf, s, scroll, 1.0);
                    std::thread::sleep(std::time::Duration::from_millis(ms));
                }
            }
            let (t0, d) = (std::time::Instant::now(), crate::cfg::dur(0.11));
            loop {
                let t = t0.elapsed().as_secs_f32() / d;
                if t >= 1.0 {
                    break;
                }
                draw(&mut surf, sel.filter(|_| chosen > 0), scroll, 1.0 - t);
                let _ = windows::Win32::Graphics::Dwm::DwmFlush();
            }
        }
        if GetForegroundWindow() == h && !prev.is_invalid() {
            let _ = SetForegroundWindow(prev);
        }
        let _ = DestroyWindow(h);
    }
    chosen
}

/// Split a message into the bold line and the smaller text below it
fn parts(text: &str) -> (String, String) {
    if let Some((a, b)) = text.split_once("\n\n") {
        return (a.replace('\n', " "), b.to_string());
    }
    for mark in ["? ", ". "] {
        if let Some(i) = text.find(mark) {
            return (text[..=i].to_string(), text[i + 2..].to_string());
        }
    }
    (text.to_string(), String::new())
}

/// Modal dialog in the macOS alert style. `buttons[0]` is the default (Enter); Esc chooses `cancel`.
/// Returns the index of the pressed button.
pub fn dialog(owner: Option<HWND>, text: &str, buttons: &[&str], cancel: usize) -> usize {
    let k = ctx::scale();
    let Ok(mut surf) = Surface::new(k) else { return cancel };
    let (title, body) = parts(text);
    let w = 300.0f32.max(if body.len() > 220 { 380.0 } else { 0.0 });
    let tw = w - 40.0;
    // sizes are measured with the same text layout that draws them
    let _ = surf.begin(8, 8);
    let th = surf.text_block(&title, 0.0, 0.0, tw, 14.0, 700, FG, false);
    let bh = if body.is_empty() { 0.0 } else { surf.text_block(&body, 0.0, 0.0, tw, 12.5, 400, FG, false) + 8.0 };
    surf.finish();
    let side = buttons.len() == 2 && buttons.iter().all(|b| b.len() < 16);
    let rows = if side { 1 } else { buttons.len() };
    let ph = 22.0 + 60.0 + 14.0 + th + bh + 18.0 + rows as f32 * 38.0 + 12.0;
    let h = window(owner);
    if h.is_invalid() {
        return cancel;
    }
    let prev = unsafe { GetForegroundWindow() };
    let (wp, hp) = (((w + M * 2.0) * k) as i32, ((ph + M * 2.0) * k) as i32);
    let mut r = RECT::default();
    let on_owner = owner.map(|o| unsafe { GetWindowRect(o, &mut r).is_ok() && !IsIconic(o).as_bool() }).unwrap_or(false);
    let mon = if on_owner { work_area((r.left + r.right) / 2, (r.top + r.bottom) / 2) } else { ctx::screen().0 };
    if !on_owner {
        r = mon;
        r.bottom = mon.top + (mon.bottom - mon.top) * 3 / 4;
    }
    let gx = ((r.left + r.right - wp) / 2).clamp(mon.left, (mon.right - wp).max(mon.left));
    let gy = ((r.top + r.bottom - hp) / 2).clamp(mon.top, (mon.bottom - hp).max(mon.top));

    let rects: Vec<(f32, f32, f32, f32)> = (0..buttons.len())
        .map(|i| {
            let y0 = M + ph - 12.0 - rows as f32 * 38.0;
            if side {
                // the default button is on the right, like macOS
                let bw = (tw - 8.0) / 2.0;
                (M + 20.0 + if i == 0 { bw + 8.0 } else { 0.0 }, y0, bw, 32.0)
            } else {
                (M + 20.0, y0 + i as f32 * 38.0, tw, 32.0)
            }
        })
        .collect();
    let mut hover: Option<usize> = None;
    let mut focus = 0usize;
    let mut press: Option<usize> = None;
    let kind = crate::appkit::kind();
    let look = std::cell::Cell::new((1.0f32, 1.0f32));
    let draw = |surf: &mut Surface, hover: Option<usize>, press: Option<usize>, focus: usize| {
        if surf.begin(wp, hp).is_err() {
            return;
        }
        let s = surf;
        let (op, grow) = look.get();
        s.opacity = op;
        s.zoom(M + w / 2.0, M + ph / 2.0, grow);
        backdrop(s, M, M, w, ph, 16.0);
        let ix = M + (w - 60.0) / 2.0;
        match kind {
            Some(kd) => crate::icons::draw(s, kd, ix, M + 22.0, 60.0),
            None => crate::icons::draw_logo(s, ix, M + 22.0, 60.0),
        }
        let mut y = M + 96.0;
        if surf_lines(th, 14.0) == 1 {
            s.text(&title, M + 20.0, y, tw, th, 14.0, 700, FG, Align::C);
        } else {
            s.text_block(&title, M + 20.0, y, tw, 14.0, 700, FG, true);
        }
        y += th + 8.0;
        if !body.is_empty() {
            if surf_lines(bh - 8.0, 12.5) == 1 {
                s.text(&body, M + 20.0, y, tw, bh - 8.0, 12.5, 400, alpha(FG, 0.78), Align::C);
            } else {
                s.text_block(&body, M + 20.0, y, tw, 12.5, 400, alpha(FG, 0.78), true);
            }
        }
        for (i, (bx, by, bw, bh)) in rects.iter().copied().enumerate() {
            let primary = i == 0;
            s.rrect(bx, by, bw, bh, 8.0, if primary { ACCENT } else { alpha(FG, 0.12) });
            if hover == Some(i) || press == Some(i) {
                s.rrect(bx, by, bw, bh, 8.0, alpha(FG, if press == Some(i) { 0.18 } else { 0.08 }));
            }
            if focus == i && !primary {
                s.rrect_line(bx + 1.0, by + 1.0, bw - 2.0, bh - 2.0, 7.0, ACCENT, 2.0);
            }
            s.text(buttons[i], bx, by, bw, bh, 13.0, 600, if primary { on_accent() } else { FG }, Align::C);
        }
        s.opacity = 1.0;
        s.shift(0.0, 0.0);
        s.present(h, gx, gy, wp, hp);
    };
    let at = |x: f32, y: f32| rects.iter().position(|r| x >= r.0 && x < r.0 + r.2 && y >= r.1 && y < r.1 + r.3);
    let mut result = cancel;
    unsafe {
        if let Some(o) = owner {
            let _ = EnableWindow(o, false);
        }
        let d = crate::cfg::dur_of("anim_menus", 0.3);
        if d > 0.0 {
            look.set((0.0, 0.9));
        }
        draw(&mut surf, hover, press, focus);
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
        crate::wins::activate(h);
        CLOSED.with(|c| c.set(false));
        let t0 = std::time::Instant::now();
        while look.get().0 < 1.0 || look.get().1 != 1.0 {
            let t = (t0.elapsed().as_secs_f32() / d).min(1.0);
            look.set((crate::gfx::ease_out(t * 2.0), if t >= 1.0 { 1.0 } else { 0.9 + 0.1 * crate::gfx::spring(t) }));
            draw(&mut surf, hover, press, focus);
            let _ = windows::Win32::Graphics::Dwm::DwmFlush();
        }
        let mut m = MSG::default();
        loop {
            if !GetMessageW(&mut m, None, 0, 0).as_bool() {
                PostQuitMessage(m.wParam.0 as i32);
                break;
            }
            let mut handled = m.hwnd == h;
            if handled {
                let (mx, my) = pos(m.lParam, k);
                match m.message {
                    WM_MOUSEMOVE => {
                        let n = at(mx, my);
                        if n != hover {
                            hover = n;
                            draw(&mut surf, hover, press, focus);
                        }
                    }
                    WM_LBUTTONDOWN => {
                        press = at(mx, my);
                        draw(&mut surf, hover, press, focus);
                    }
                    WM_LBUTTONUP => {
                        if let Some(i) = press.take().filter(|p| at(mx, my) == Some(*p)) {
                            result = i;
                            break;
                        }
                        draw(&mut surf, hover, press, focus);
                    }
                    WM_KEYDOWN => match VIRTUAL_KEY(m.wParam.0 as u16) {
                        VK_ESCAPE => break,
                        VK_RETURN | VK_SPACE => {
                            result = focus;
                            break;
                        }
                        VK_TAB | VK_RIGHT | VK_LEFT | VK_DOWN | VK_UP => {
                            focus = (focus + 1) % buttons.len();
                            draw(&mut surf, hover, press, focus);
                        }
                        _ => {}
                    },
                    WM_SYSKEYDOWN if m.wParam.0 as u16 == VK_F4.0 => break,
                    _ => handled = false,
                }
            }
            if !handled {
                let _ = TranslateMessage(&m);
                DispatchMessageW(&m);
            }
            if !IsWindow(Some(h)).as_bool() {
                break;
            }
        }
        // the owner must be enabled again before the dialog goes away, or Windows activates another app
        if let Some(o) = owner {
            let _ = EnableWindow(o, true);
        }
        let back = owner.unwrap_or(prev);
        if GetForegroundWindow() == h && !back.is_invalid() {
            let _ = SetForegroundWindow(back);
        }
        let _ = DestroyWindow(h);
    }
    result
}

fn surf_lines(h: f32, size: f32) -> u32 {
    (h / (size * 1.33 * crate::cfg::font_scale())).round().max(1.0) as u32
}

/// Ask for one line of text; None when cancelled
pub fn prompt(owner: Option<HWND>, title: &str, initial: &str, ok: &str) -> Option<String> {
    let k = ctx::scale();
    let mut surf = Surface::new(k).ok()?;
    let (w, ph) = (360.0f32, 142.0f32);
    let h = window(owner);
    if h.is_invalid() {
        return None;
    }
    let prev = unsafe { GetForegroundWindow() };
    let (wp, hp) = (((w + M * 2.0) * k) as i32, ((ph + M * 2.0) * k) as i32);
    let mut r = RECT::default();
    if !owner.map(|o| unsafe { GetWindowRect(o, &mut r).is_ok() }).unwrap_or(false) {
        r = ctx::screen().0;
    }
    let mon = work_area((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    let gx = ((r.left + r.right - wp) / 2).clamp(mon.left, (mon.right - wp).max(mon.left));
    let gy = ((r.top + r.bottom - hp) / 2).clamp(mon.top, (mon.bottom - hp).max(mon.top));
    let bw = (w - 48.0) / 2.0;
    let rects = [(M + 28.0 + bw, M + ph - 48.0, bw, 32.0), (M + 20.0, M + ph - 48.0, bw, 32.0)];
    let (mut text, mut all, mut hover) = (initial.to_string(), !initial.is_empty(), None::<usize>);
    let draw = |s: &mut Surface, text: &str, all: bool, hover: Option<usize>| {
        if s.begin(wp, hp).is_err() {
            return;
        }
        backdrop(s, M, M, w, ph, 16.0);
        s.text(title, M + 20.0, M + 14.0, w - 40.0, 22.0, 13.5, 700, FG, Align::L);
        let (fx, fy, fw) = (M + 20.0, M + 44.0, w - 40.0);
        s.rrect(fx, fy, fw, 32.0, 8.0, alpha(FG, 0.08));
        s.rrect_line(fx + 0.5, fy + 0.5, fw - 1.0, 31.0, 7.5, ACCENT, 1.5);
        let tw = s.measure(text, 13.5, 400);
        // keep the end of a long text in view
        let dx = (tw - (fw - 24.0)).max(0.0);
        s.clip(fx + 8.0, fy, fw - 16.0, 32.0);
        if all {
            s.rrect(fx + 10.0 - dx, fy + 6.0, tw + 4.0, 20.0, 3.0, alpha(ACCENT, 0.45));
        }
        s.text(text, fx + 12.0 - dx, fy, tw + 20.0, 32.0, 13.5, 400, FG, Align::L);
        s.rrect(fx + 13.0 - dx + tw, fy + 7.0, 1.5, 18.0, 0.5, ACCENT);
        s.unclip();
        for (i, (bx, by, bw, bh)) in rects.iter().copied().enumerate() {
            s.rrect(bx, by, bw, bh, 8.0, if i == 0 { ACCENT } else { alpha(FG, 0.12) });
            if hover == Some(i) {
                s.rrect(bx, by, bw, bh, 8.0, alpha(FG, 0.08));
            }
            s.text(if i == 0 { ok } else { "Cancel" }, bx, by, bw, bh, 13.0, 600, if i == 0 { on_accent() } else { FG }, Align::C);
        }
        s.present(h, gx, gy, wp, hp);
    };
    let mut result = None;
    unsafe {
        if let Some(o) = owner {
            let _ = EnableWindow(o, false);
        }
        draw(&mut surf, &text, all, hover);
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
        crate::wins::activate(h);
        let mut m = MSG::default();
        loop {
            if !GetMessageW(&mut m, None, 0, 0).as_bool() {
                PostQuitMessage(m.wParam.0 as i32);
                break;
            }
            let (mx, my) = pos(m.lParam, k);
            let at = rects.iter().position(|r| mx >= r.0 && mx < r.0 + r.2 && my >= r.1 && my < r.1 + r.3);
            match m.message {
                _ if m.hwnd != h => {
                    let _ = TranslateMessage(&m);
                    DispatchMessageW(&m);
                    continue;
                }
                WM_MOUSEMOVE if at != hover => hover = at,
                WM_LBUTTONUP if at == Some(0) => {
                    result = Some(text.clone());
                    break;
                }
                WM_LBUTTONUP if at == Some(1) => break,
                WM_LBUTTONUP => all = false,
                WM_KEYDOWN => match VIRTUAL_KEY(m.wParam.0 as u16) {
                    VK_ESCAPE => break,
                    VK_RETURN => {
                        result = Some(text.clone());
                        break;
                    }
                    VK_LEFT | VK_RIGHT | VK_END => all = false,
                    _ => {
                        let _ = TranslateMessage(&m);
                    }
                },
                WM_CHAR => {
                    let c = m.wParam.0 as u32;
                    if c == 1 {
                        all = true;
                    } else if c == 3 {
                        crate::clip::set_text(h, &text);
                    } else {
                        if all && (c == 8 || c == 22 || c >= 32) {
                            text.clear();
                            all = false;
                            if c == 8 {
                                draw(&mut surf, &text, all, hover);
                                continue;
                            }
                        }
                        if c == 8 {
                            text.pop();
                        } else if c == 22 {
                            text.extend(crate::clip::get_text(h).unwrap_or_default().chars().filter(|c| !c.is_control()));
                        } else if c >= 32 && c != 127 {
                            text.extend(char::from_u32(c));
                        }
                    }
                }
                _ => {
                    let _ = TranslateMessage(&m);
                    DispatchMessageW(&m);
                    continue;
                }
            }
            draw(&mut surf, &text, all, hover);
        }
        if let Some(o) = owner {
            let _ = EnableWindow(o, true);
        }
        let back = owner.unwrap_or(prev);
        if GetForegroundWindow() == h && !back.is_invalid() {
            let _ = SetForegroundWindow(back);
        }
        let _ = DestroyWindow(h);
    }
    result
}
