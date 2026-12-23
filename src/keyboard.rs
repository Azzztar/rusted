//! On-screen keyboard. The window never takes the focus, so the keys go to the program that is in use.
//! Labels follow the keyboard layout of that program.
use crate::appkit::{self, App, Hits, Spec, BG};
use crate::gfx::{alpha, on_accent, Align, Surface, ACCENT, FG};
use crate::icons::Kind;
use windows::Win32::Foundation::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Label (empty = asked from the layout), scan code (0xE000 = extended), width
type Key = (&'static str, u16, f32);
const ROWS: [&[Key]; 6] = [
    &[("esc", 0x01, 1.3), ("F1", 0x3B, 1.0), ("F2", 0x3C, 1.0), ("F3", 0x3D, 1.0), ("F4", 0x3E, 1.0), ("F5", 0x3F, 1.0), ("F6", 0x40, 1.0), ("F7", 0x41, 1.0), ("F8", 0x42, 1.0), ("F9", 0x43, 1.0), ("F10", 0x44, 1.0), ("F11", 0x57, 1.0), ("F12", 0x58, 1.0), ("del", 0xE053, 1.7)],
    &[("", 0x29, 1.0), ("", 0x02, 1.0), ("", 0x03, 1.0), ("", 0x04, 1.0), ("", 0x05, 1.0), ("", 0x06, 1.0), ("", 0x07, 1.0), ("", 0x08, 1.0), ("", 0x09, 1.0), ("", 0x0A, 1.0), ("", 0x0B, 1.0), ("", 0x0C, 1.0), ("", 0x0D, 1.0), ("backspace", 0x0E, 2.0)],
    &[("tab", 0x0F, 1.5), ("", 0x10, 1.0), ("", 0x11, 1.0), ("", 0x12, 1.0), ("", 0x13, 1.0), ("", 0x14, 1.0), ("", 0x15, 1.0), ("", 0x16, 1.0), ("", 0x17, 1.0), ("", 0x18, 1.0), ("", 0x19, 1.0), ("", 0x1A, 1.0), ("", 0x1B, 1.0), ("", 0x2B, 1.5)],
    &[("caps lock", 0x3A, 1.8), ("", 0x1E, 1.0), ("", 0x1F, 1.0), ("", 0x20, 1.0), ("", 0x21, 1.0), ("", 0x22, 1.0), ("", 0x23, 1.0), ("", 0x24, 1.0), ("", 0x25, 1.0), ("", 0x26, 1.0), ("", 0x27, 1.0), ("", 0x28, 1.0), ("enter", 0x1C, 2.2)],
    &[("shift", 0x2A, 2.3), ("", 0x2C, 1.0), ("", 0x2D, 1.0), ("", 0x2E, 1.0), ("", 0x2F, 1.0), ("", 0x30, 1.0), ("", 0x31, 1.0), ("", 0x32, 1.0), ("", 0x33, 1.0), ("", 0x34, 1.0), ("", 0x35, 1.0), ("\u{2191}", 0xE048, 1.0), ("shift", 0x36, 1.7)],
    &[("ctrl", 0x1D, 1.4), ("win", 0xE05B, 1.2), ("alt", 0x38, 1.2), (" ", 0x39, 6.0), ("alt gr", 0xE038, 1.2), ("ctrl", 0xE01D, 1.0), ("\u{2190}", 0xE04B, 1.0), ("\u{2193}", 0xE050, 1.0), ("\u{2192}", 0xE04D, 1.0)],
];
const CAPS: u16 = 0x3A;

/// Which held key a scan code is: shift, ctrl, alt, win, alt gr
fn held_index(code: u16) -> Option<usize> {
    Some(match code {
        0x2A | 0x36 => 0,
        0x1D | 0xE01D => 1,
        0x38 => 2,
        0xE05B => 3,
        0xE038 => 4,
        _ => return None,
    })
}
const HELD: [u16; 5] = [0x2A, 0x1D, 0x38, 0xE05B, 0xE038];

struct Board {
    hwnd: HWND,
    hits: Hits,
    hover: Option<u32>,
    press: Option<u32>,
    /// 0 free, 1 for the next key, 2 until pressed again
    held: [u8; 5],
    layout: isize,
    waited: u32,
}

fn input(code: u16, up: bool) -> INPUT {
    let mut f = KEYEVENTF_SCANCODE;
    if code & 0xE000 == 0xE000 {
        f |= KEYEVENTF_EXTENDEDKEY;
    }
    if up {
        f |= KEYEVENTF_KEYUP;
    }
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wScan: code & 0xff, dwFlags: f, ..Default::default() } } }
}

/// The key with everything that is held around it
fn stroke(code: u16, held: &[u8; 5]) -> Vec<(u16, bool)> {
    let mut v: Vec<(u16, bool)> = (0..5).filter(|i| held[*i] > 0).map(|i| (HELD[i], false)).collect();
    v.push((code, false));
    v.push((code, true));
    v.extend((0..5).rev().filter(|i| held[*i] > 0).map(|i| (HELD[i], true)));
    v
}

fn layout() -> isize {
    unsafe { GetKeyboardLayout(GetWindowThreadProcessId(GetForegroundWindow(), None)).0 as isize }
}

fn caps_on() -> bool {
    unsafe { GetKeyState(VK_CAPITAL.0 as i32) & 1 != 0 }
}

/// What a key types in the layout
fn label(code: u16, layout: isize, shift: bool, gr: bool) -> String {
    let l = HKL(layout as _);
    unsafe {
        let vk = MapVirtualKeyExW(code as u32, MAPVK_VSC_TO_VK_EX, Some(l));
        let mut st = [0u8; 256];
        if shift {
            st[VK_SHIFT.0 as usize] = 0x80;
        }
        if gr {
            st[VK_CONTROL.0 as usize] = 0x80;
            st[VK_MENU.0 as usize] = 0x80;
        }
        if caps_on() {
            st[VK_CAPITAL.0 as usize] = 1;
        }
        let mut b = [0u16; 8];
        // 4 = do not disturb a dead key that waits
        let n = ToUnicodeEx(vk, code as u32, &st, &mut b, 4, Some(l));
        String::from_utf16_lossy(&b[..n.unsigned_abs().min(2) as usize]).chars().filter(|c| !c.is_control()).collect()
    }
}

impl Board {
    fn send(&mut self, id: u32) {
        let code = ROWS[(id / 100) as usize][(id % 100) as usize].1;
        if let Some(i) = held_index(code) {
            // Win alone opens Search, like the real key
            if i == 3 && self.held[3] == 1 {
                self.held[3] = 0;
                self.play(vec![(HELD[3], false), (HELD[3], true)]);
            } else {
                self.held[i] = (self.held[i] + 1) % 3;
            }
        } else {
            self.play(stroke(code, &self.held));
            self.held.iter_mut().filter(|h| **h == 1).for_each(|h| *h = 0);
        }
        appkit::redraw(self.hwnd);
    }
    fn play(&self, l: Vec<(u16, bool)>) {
        let l: Vec<INPUT> = l.into_iter().map(|(c, up)| input(c, up)).collect();
        unsafe {
            SendInput(&l, std::mem::size_of::<INPUT>() as i32);
        }
    }
    fn stop(&mut self) {
        if self.press.take().is_some() {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), 8);
                let _ = ReleaseCapture();
            }
            appkit::redraw(self.hwnd);
        }
    }
}

impl App for Board {
    fn render(&mut self, s: &mut Surface, w: f32, h: f32) {
        s.rrect(0.0, 0.0, w, h, 0.0, BG);
        self.hits.clear();
        let (pad, gap, top) = (10.0, 5.0, 40.0);
        let kh = (h - top - pad - gap * 5.0) / 6.0;
        let shift = self.held[0] > 0;
        for (r, row) in ROWS.iter().enumerate() {
            let units: f32 = row.iter().map(|k| k.2).sum();
            let u = (w - pad * 2.0 - gap * (row.len() as f32 - 1.0)) / units;
            let mut x = pad;
            for (i, (name, code, wide)) in row.iter().enumerate() {
                let id = (r * 100 + i) as u32;
                let (kw, y) = (u * wide, top + r as f32 * (kh + gap));
                let mode = held_index(*code).map(|i| self.held[i]).unwrap_or(if *code == CAPS && caps_on() { 2 } else { 0 });
                let bg = if self.press == Some(id) { alpha(FG, 0.34) } else if mode == 2 { ACCENT } else if mode == 1 { alpha(FG, 0.30) } else if self.hover == Some(id) { alpha(FG, 0.17) } else { alpha(FG, 0.10) };
                s.rrect(x, y, kw, kh, 7.0, bg);
                let ink = if mode == 2 { on_accent() } else { FG };
                let l = if name.is_empty() { label(*code, self.layout, shift, self.held[4] > 0) } else { name.to_string() };
                s.text(&l, x, y, kw, kh, if name.is_empty() { 18.0 } else { 12.5 }, if name.is_empty() { 500 } else { 400 }, ink, Align::C);
                self.hits.add(id + 1000, x, y, kw, kh);
                x += kw + gap;
            }
        }
    }

    fn handle(&mut self, hwnd: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        let hit = |b: &Self| {
            let (x, y) = appkit::mouse(lp);
            b.hits.at(x, y).map(|i| i - 1000)
        };
        match m {
            WM_MOUSEACTIVATE => Some(LRESULT(MA_NOACTIVATE as isize)),
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                if let Some(id) = hit(self) {
                    self.press = Some(id);
                    self.waited = 0;
                    unsafe {
                        SetCapture(hwnd);
                        SetTimer(Some(hwnd), 8, 45, None);
                    }
                    self.send(id);
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONUP | WM_CAPTURECHANGED => {
                self.stop();
                Some(LRESULT(0))
            }
            WM_MOUSEMOVE => {
                let n = hit(self);
                if n != self.hover {
                    self.hover = n;
                    appkit::redraw(hwnd);
                }
                None
            }
            crate::gfx::WM_MOUSELEAVE => {
                self.hover = None;
                appkit::redraw(hwnd);
                None
            }
            // a key that is held down repeats
            WM_TIMER if wp.0 == 8 => {
                self.waited += 1;
                if let Some(id) = self.press.filter(|_| self.waited > 9) {
                    let code = ROWS[(id / 100) as usize][(id % 100) as usize].1;
                    if held_index(code).is_none() && code != CAPS {
                        self.play(stroke(code, &self.held));
                    }
                }
                Some(LRESULT(0))
            }
            WM_TIMER if wp.0 == 9 => {
                let l = layout();
                if l != self.layout && l != 0 {
                    self.layout = l;
                    appkit::redraw(hwnd);
                }
                Some(LRESULT(0))
            }
            _ => None,
        }
    }
}

pub fn main() {
    if unsafe { FindWindowW(windows::core::w!("RustedAppkeyboard"), None) }.is_ok() {
        return;
    }
    appkit::run(Spec { kind: Kind::Keyboard, title: "Keyboard".into(), w: 860.0, h: 330.0, min: (560.0, 240.0), resizable: true }, |hwnd| {
        unsafe {
            let ex = GetWindowLongW(hwnd, GWL_EXSTYLE);
            SetWindowLongW(hwnd, GWL_EXSTYLE, ex | WS_EX_NOACTIVATE.0 as i32 | WS_EX_APPWINDOW.0 as i32);
            // at the bottom, above the Dock
            let work = crate::ctx::screen().1;
            let mut r = RECT::default();
            let _ = GetWindowRect(hwnd, &mut r);
            let y = work.bottom - (r.bottom - r.top) - (96.0 * crate::ctx::scale()) as i32;
            let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), r.left, y.max(work.top), 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
            SetTimer(Some(hwnd), 9, 500, None);
        }
        Box::new(Board { hwnd, hits: Hits::default(), hover: None, press: None, held: [0; 5], layout: layout(), waited: 0 })
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn held_keys_surround_the_key() {
        assert_eq!(stroke(0x1E, &[0; 5]), vec![(0x1E, false), (0x1E, true)]);
        assert_eq!(stroke(0x2E, &[1, 2, 0, 0, 0]), vec![(0x2A, false), (0x1D, false), (0x2E, false), (0x2E, true), (0x1D, true), (0x2A, true)]);
    }
}
