//! Magnifier: makes the whole screen larger and follows the pointer.
use crate::appkit::{self, App, Hits, Spec, BG};
use crate::cfg;
use crate::gfx::{Align, Surface, DIM, FG};
use crate::icons::Kind;
use windows::Win32::Foundation::*;
use windows::Win32::UI::Magnification::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// From the keyboard: +1 larger, -1 smaller, 0 close
pub const WM_ZOOM: u32 = WM_APP + 71;

struct Lens {
    hwnd: HWND,
    hits: Hits,
    hover: Option<u32>,
    want: f32,
    now: f32,
    last: (i32, i32),
    ready: bool,
}

/// Top left corner of the part that is shown: the pointer keeps its relative place, so every edge can be reached
fn corner(p: (i32, i32), z: f32) -> (i32, i32) {
    let k = 1.0 - 1.0 / z.max(1.0);
    ((p.0 as f32 * k).round() as i32, (p.1 as f32 * k).round() as i32)
}

impl Lens {
    fn zoom(&mut self, by: f32) {
        self.want = (self.want + by).clamp(1.0, 8.0);
        cfg::set("magnifier_zoom", &format!("{:.2}", self.want.max(1.5)));
        appkit::redraw(self.hwnd);
    }
    fn tick(&mut self) {
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
        }
        let d = self.want - self.now;
        let moving = d.abs() > 0.004;
        self.now = if moving && cfg::anim("anim_zoom") { self.now + d * 0.24 } else { self.want };
        if moving || (p.x, p.y) != self.last {
            self.last = (p.x, p.y);
            let c = corner(self.last, self.now);
            unsafe {
                let _ = MagSetFullscreenTransform(self.now, c.0, c.1);
            }
        }
    }
}

impl Drop for Lens {
    fn drop(&mut self) {
        unsafe {
            let _ = MagSetFullscreenTransform(1.0, 0, 0);
            let _ = MagUninitialize();
        }
    }
}

impl App for Lens {
    fn render(&mut self, s: &mut Surface, w: f32, h: f32) {
        s.rrect(0.0, 0.0, w, h, 0.0, BG);
        self.hits.clear();
        let y = h - 52.0;
        let on = |id: u32| self.hover == Some(id);
        appkit::button(s, 18.0, y, 52.0, 34.0, "\u{2212}", on(1), false, self.want > 1.0);
        appkit::button(s, w - 70.0, y, 52.0, 34.0, "+", on(2), false, self.want < 8.0);
        self.hits.add(1, 18.0, y, 52.0, 34.0);
        self.hits.add(2, w - 70.0, y, 52.0, 34.0);
        s.text(&format!("{:.0}%", self.want * 100.0), 70.0, y, w - 140.0, 34.0, 20.0, 600, FG, Align::C);
        s.text(if self.ready { "Win + and Win \u{2212} change the size, Win+Esc closes" } else { "Windows did not allow Rusted to magnify the screen" }, 10.0, y - 32.0, w - 20.0, 20.0, 12.0, 400, DIM, Align::C);
    }

    fn handle(&mut self, hwnd: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match m {
            WM_TIMER if wp.0 == 9 => {
                self.tick();
                Some(LRESULT(0))
            }
            WM_ZOOM => {
                match wp.0 as i32 {
                    0 => unsafe {
                        let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                    },
                    d => self.zoom(d as f32 * 0.5),
                }
                Some(LRESULT(0))
            }
            WM_MOUSEMOVE => {
                let (x, y) = appkit::mouse(lp);
                let n = self.hits.at(x, y);
                if n != self.hover {
                    self.hover = n;
                    appkit::redraw(hwnd);
                }
                None
            }
            WM_LBUTTONUP => {
                let (x, y) = appkit::mouse(lp);
                match self.hits.at(x, y) {
                    Some(1) => self.zoom(-0.5),
                    Some(2) => self.zoom(0.5),
                    _ => {}
                }
                Some(LRESULT(0))
            }
            _ => None,
        }
    }
}

pub fn main() {
    // a second start makes the picture larger
    if let Ok(h) = unsafe { FindWindowW(windows::core::w!("RustedAppmagnifier"), None) } {
        unsafe {
            let _ = PostMessageW(Some(h), WM_ZOOM, WPARAM(1), LPARAM(0));
        }
        return;
    }
    appkit::run(Spec { kind: Kind::Magnifier, title: "Magnifier".into(), w: 330.0, h: 140.0, min: (330.0, 140.0), resizable: false }, |hwnd| {
        let ready = unsafe { MagInitialize() }.as_bool();
        unsafe {
            let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            SetTimer(Some(hwnd), 9, 10, None);
        }
        Box::new(Lens { hwnd, hits: Hits::default(), hover: None, want: cfg::f("magnifier_zoom").clamp(1.5, 8.0), now: 1.0, last: (-1, -1), ready })
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_edge_can_be_reached() {
        assert_eq!(super::corner((0, 0), 2.0), (0, 0));
        assert_eq!(super::corner((1920, 1200), 2.0), (960, 600));
        assert_eq!(super::corner((500, 500), 1.0), (0, 0));
    }
}
