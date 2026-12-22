//! Kalkulator ala macOS: tombol bulat, operator oranye, angka besar di atas.
use crate::appkit::{self, App, Hits, Spec, BG};
use crate::clip;
use crate::gfx::{alpha, rgb, Align, Surface, FG};
use crate::icons::Kind;
use windows::Win32::Foundation::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const KEYS: [&str; 19] = ["AC", "±", "%", "÷", "7", "8", "9", "×", "4", "5", "6", "−", "1", "2", "3", "+", "0", ",", "="];

struct Calc {
    hwnd: HWND,
    entry: String,
    acc: Option<f64>,
    op: Option<char>,
    fresh: bool,
    repeat: Option<(char, f64)>,
    error: bool,
    hits: Hits,
    hover: Option<u32>,
    press: Option<u32>,
}

fn apply(a: f64, op: char, b: f64) -> f64 {
    match op {
        '+' => a + b,
        '−' => a - b,
        '×' => a * b,
        '÷' => a / b,
        _ => b,
    }
}

/// (thousands separator, decimal separator) from settings
fn seps() -> (char, char) {
    match crate::cfg::s("calc_format").as_str() {
        "id" => ('.', ','),
        "space" => ('\u{202F}', '.'),
        "plain" => ('\0', '.'),
        _ => (',', '.'),
    }
}

/// Number for display with the chosen separators
#[allow(dead_code)]
fn fmt(v: f64) -> String {
    if !v.is_finite() {
        return "Error".into();
    }
    let a = v.abs();
    if a != 0.0 && (a >= 1e15 || a < 1e-9) {
        return format!("{v:e}").replace('.', &seps().1.to_string());
    }
    let s = format!("{:.10}", v);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    group(s)
}

fn group(s: &str) -> String {
    let (neg, s) = match s.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, s),
    };
    let (int, frac) = match s.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (s, None),
    };
    let mut out = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 && seps().0 != '\0' {
            out.push(seps().0);
        }
        out.push(c);
    }
    if let Some(f) = frac {
        out.push(seps().1);
        out.push_str(f);
    }
    if neg && out != "0" {
        out.insert(0, '-');
    }
    out
}

impl Calc {
    fn value(&self) -> f64 {
        self.entry.parse().unwrap_or(0.0)
    }

    fn display(&self) -> String {
        if self.error {
            return "Error".into();
        }
        group(&self.entry)
    }

    fn set(&mut self, v: f64) {
        if !v.is_finite() {
            self.error = true;
            self.entry = "0".into();
            return;
        }
        let a = v.abs();
        self.entry = if a != 0.0 && (a >= 1e15 || a < 1e-9) {
            format!("{v}")
        } else {
            format!("{:.10}", v).trim_end_matches('0').trim_end_matches('.').to_string()
        };
    }

    fn press_key(&mut self, k: &str) {
        if self.error && k != "AC" && k != "C" {
            self.reset();
        }
        match k {
            "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" => {
                if self.fresh {
                    self.entry = k.into();
                    self.fresh = false;
                } else if self.entry == "0" {
                    self.entry = k.into();
                } else if self.entry.chars().filter(|c| c.is_ascii_digit()).count() < 15 {
                    self.entry.push_str(k);
                }
            }
            "," => {
                if self.fresh {
                    self.entry = "0.".into();
                    self.fresh = false;
                } else if !self.entry.contains('.') {
                    self.entry.push('.');
                }
            }
            "AC" => self.reset(),
            "C" => {
                self.entry = "0".into();
                self.fresh = false;
            }
            "±" => {
                if let Some(r) = self.entry.strip_prefix('-') {
                    self.entry = r.into();
                } else if self.entry != "0" {
                    self.entry.insert(0, '-');
                }
            }
            "%" => {
                let v = self.value() / 100.0;
                self.set(v);
            }
            "+" | "−" | "×" | "÷" => {
                let op = k.chars().next().unwrap();
                if let (Some(a), Some(o), false) = (self.acc, self.op, self.fresh) {
                    let r = apply(a, o, self.value());
                    self.set(r);
                }
                self.acc = Some(self.value());
                self.op = Some(op);
                self.fresh = true;
                self.repeat = None;
            }
            "=" => {
                if let (Some(a), Some(o)) = (self.acc, self.op) {
                    let b = self.value();
                    let r = apply(a, o, b);
                    self.repeat = Some((o, b));
                    self.set(r);
                    self.acc = None;
                    self.op = None;
                } else if let Some((o, b)) = self.repeat {
                    let r = apply(self.value(), o, b);
                    self.set(r);
                }
                self.fresh = true;
            }
            "⌫" => {
                if !self.fresh {
                    self.entry.pop();
                    if self.entry.is_empty() || self.entry == "-" {
                        self.entry = "0".into();
                    }
                }
            }
            _ => {}
        }
        appkit::redraw(self.hwnd);
    }

    fn reset(&mut self) {
        self.entry = "0".into();
        self.acc = None;
        self.op = None;
        self.fresh = false;
        self.repeat = None;
        self.error = false;
    }

    fn label(&self, i: usize) -> &'static str {
        if i == 0 && (self.entry != "0" && !self.fresh) {
            "C"
        } else if i == 17 {
            if seps().1 == ',' {
                ","
            } else {
                "."
            }
        } else {
            KEYS[i]
        }
    }
}

impl App for Calc {
    fn settings_changed(&mut self, hwnd: HWND) {
        unsafe {
            let _ = SetWindowPos(hwnd, Some(if crate::cfg::b("calc_ontop") { HWND_TOPMOST } else { HWND_NOTOPMOST }), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }

    fn render(&mut self, s: &mut Surface, w: f32, h: f32) {
        s.rrect(0.0, 0.0, w, h, 0.0, BG);
        self.hits.clear();
        let pad = 12.0;
        let gap = 10.0;
        let bw = (w - pad * 2.0 - gap * 3.0) / 4.0;
        let rows = 5.0;
        let bh = bw.min((h - 110.0 - pad - gap * 4.0) / rows);
        let top = h - pad - bh * rows - gap * 4.0;
        // layar angka, mengecil kalau panjang
        let text = self.display();
        let mut size = 64.0;
        while size > 22.0 && s.measure(&text, size, 300) > w - pad * 2.0 - 8.0 {
            size -= 2.0;
        }
        s.text(&text, pad, top - 96.0, w - pad * 2.0 - 6.0, 90.0, size, 300, FG, Align::R);
        for i in 0..KEYS.len() {
            let (r, c) = if i < 16 { (i / 4, i % 4) } else { (4, if i == 16 { 0 } else { i - 15 }) };
            let wide = i == 16;
            let x = pad + c as f32 * (bw + gap);
            let y = top + r as f32 * (bh + gap);
            let bwid = if wide { bw * 2.0 + gap } else { bw };
            let label = self.label(i);
            let is_op = c == 3 || i == 18;
            let is_fn = r == 0 && c < 3;
            let active_op = is_op && i != 18 && self.fresh && self.op == label.chars().next();
            let mut bg = if is_op { rgb(0xff9f0a) } else if is_fn { rgb(0x5c5c5f) } else { rgb(0x333336) };
            let mut ink = FG;
            if active_op {
                bg = rgb(0xffffff);
                ink = rgb(0xff9f0a);
            }
            if self.press == Some(i as u32) {
                bg = (bg.0 + (1.0 - bg.0) * 0.35, bg.1 + (1.0 - bg.1) * 0.35, bg.2 + (1.0 - bg.2) * 0.35, 1.0);
            } else if self.hover == Some(i as u32) {
                bg = (bg.0 + (1.0 - bg.0) * 0.12, bg.1 + (1.0 - bg.1) * 0.12, bg.2 + (1.0 - bg.2) * 0.12, 1.0);
            }
            s.rrect(x, y, bwid, bh, bh / 2.0, bg);
            let fs = if is_op { bh * 0.46 } else { bh * 0.38 };
            if wide {
                s.text(label, x + bh * 0.38, y, bh, bh, fs, 400, ink, Align::L);
            } else {
                s.text(label, x, y - if is_op { 2.0 } else { 0.0 }, bwid, bh, fs, if is_fn { 500 } else { 400 }, ink, Align::C);
            }
            self.hits.add(i as u32, x, y, bwid, bh);
        }
        let _ = alpha(FG, 1.0);
    }

    fn handle(&mut self, _h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match m {
            WM_MOUSEMOVE => {
                let (x, y) = appkit::mouse(lp);
                let h = self.hits.at(x, y);
                if h != self.hover {
                    self.hover = h;
                    appkit::redraw(self.hwnd);
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONDOWN => {
                let (x, y) = appkit::mouse(lp);
                self.press = self.hits.at(x, y);
                appkit::redraw(self.hwnd);
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                let (x, y) = appkit::mouse(lp);
                if let (Some(p), Some(h)) = (self.press.take(), self.hits.at(x, y)) {
                    if p == h {
                        let l = if p == 17 { "," } else { self.label(p as usize) };
                        self.press_key(l);
                    }
                }
                appkit::redraw(self.hwnd);
                Some(LRESULT(0))
            }
            WM_KEYDOWN => {
                let vk = VIRTUAL_KEY(wp.0 as u16);
                let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
                match vk {
                    VK_BACK => self.press_key("⌫"),
                    VK_ESCAPE | VK_DELETE => self.press_key("AC"),
                    VK_RETURN => self.press_key("="),
                    VK_C if ctrl => clip::set_text(self.hwnd, &self.display()),
                    VK_V if ctrl => {
                        if let Some(t) = clip::get_text(self.hwnd) {
                            let (th, dec) = seps();
                            let t: String = t.trim().chars().filter(|c| *c != th && *c != ' ').map(|c| if c == dec { '.' } else { c }).collect();
                            if let Ok(v) = t.parse::<f64>() {
                                self.set(v);
                                self.fresh = false;
                                appkit::redraw(self.hwnd);
                            }
                        }
                    }
                    _ => return None,
                }
                Some(LRESULT(0))
            }
            WM_CHAR => {
                let c = char::from_u32(wp.0 as u32).unwrap_or('\0');
                let k = match c {
                    '0'..='9' => c.to_string(),
                    '.' | ',' => ",".into(),
                    '+' => "+".into(),
                    '-' => "−".into(),
                    '*' | 'x' | 'X' => "×".into(),
                    '/' | ':' => "÷".into(),
                    '%' => "%".into(),
                    '=' => "=".into(),
                    _ => return Some(LRESULT(0)),
                };
                self.press_key(&k);
                Some(LRESULT(0))
            }
            WM_MOUSELEAVE_ => None,
            _ => None,
        }
    }
}

const WM_MOUSELEAVE_: u32 = crate::gfx::WM_MOUSELEAVE;

pub fn main() {
    appkit::run(Spec { kind: Kind::Calculator, title: "Calculator".into(), w: 300.0, h: 500.0, min: (260.0, 420.0), resizable: true }, |hwnd| {
        if crate::cfg::b("calc_ontop") {
            unsafe {
                let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
        Box::new(Calc { hwnd, entry: "0".into(), acc: None, op: None, fresh: false, repeat: None, error: false, hits: Hits::default(), hover: None, press: None })
    });
}
