//! Terminal: PowerShell, Command Prompt or WSL in tabs. Windows runs the program in a pseudo console
//! and sends text with control codes; this file keeps the screen those codes describe and draws it.
use crate::appkit::{self, App, Spec};
use crate::clip;
use crate::ctx;
use crate::gfx::{alpha, rgb, Color, Surface, ACCENT, DIM, FG};
use crate::icons::Kind;
use crate::menu::{self, Entry};
use crate::ui::Kit;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use windows::core::{HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::{ReadFile, WriteFile};
use windows::Win32::System::Console::*;
use windows::Win32::System::Pipes::CreatePipe;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const WM_OUT: u32 = WM_APP + 70;
const WM_GONE: u32 = WM_APP + 71;
const TABS: f32 = appkit::BAR;
const PAD: f32 = 10.0;
const KEEP: usize = 8000;
const H_NEW: u32 = 1;
const H_PICK: u32 = 2;
const H_TAB: u32 = 100;
const H_CLOSE: u32 = 500;

const PALETTE: [u32; 16] = [0x1c1c1e, 0xff5f57, 0x32d15a, 0xf5c542, 0x3d9bff, 0xc678f0, 0x3fc7d9, 0xd0d0d5, 0x77777d, 0xff8078, 0x62e884, 0xffd966, 0x74b8ff, 0xdc9bff, 0x78e2ee, 0xffffff];
const PAPER: u32 = 0x161618;
const INK: u32 = 0xe8e8ec;

// ---------- screen ----------

/// None = the default colour
#[derive(Clone, Copy, PartialEq, Debug, Default)]
struct Look {
    fg: Option<u32>,
    bg: Option<u32>,
    bold: bool,
    dim: bool,
    under: bool,
    swap: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct Cell {
    /// '\0' = second half of a wide character
    c: char,
    look: Look,
}

const EMPTY: Cell = Cell { c: ' ', look: Look { fg: None, bg: None, bold: false, dim: false, under: false, swap: false } };

#[derive(Default, PartialEq)]
enum State {
    #[default]
    Plain,
    Esc,
    /// one more character belongs to the code (character set)
    Skip,
    Csi,
    Osc,
    /// text to ignore up to its end mark
    Dcs,
}

struct Screen {
    w: usize,
    h: usize,
    grid: Vec<Vec<Cell>>,
    past: Vec<Vec<Cell>>,
    x: usize,
    y: usize,
    /// the last column was written: the next character goes to a new line
    wrap: bool,
    look: Look,
    saved: (usize, usize, Look),
    top: usize,
    bottom: usize,
    /// the normal screen while a full-screen program runs
    other: Option<(Vec<Vec<Cell>>, usize, usize)>,
    cursor: bool,
    app_keys: bool,
    bracket: bool,
    title: String,
    state: State,
    buf: String,
    half: Vec<u8>,
    /// answers to questions from the program
    reply: Vec<u8>,
}

fn color256(n: u32) -> u32 {
    match n {
        0..=15 => PALETTE[n as usize],
        16..=231 => {
            let n = n - 16;
            let v = |x: u32| if x == 0 { 0 } else { 55 + x * 40 };
            v(n / 36) << 16 | v(n / 6 % 6) << 8 | v(n % 6)
        }
        _ => {
            let g = (8 + (n.min(255) - 232) * 10).min(255);
            g << 16 | g << 8 | g
        }
    }
}

/// Two columns wide (East Asian and emoji), or none (combining marks)
fn width(c: char) -> usize {
    match c as u32 {
        0x300..=0x36f | 0x200b..=0x200f | 0xfe00..=0xfe0f | 0x20d0..=0x20ff => 0,
        0x1100..=0x115f | 0x2e80..=0x303e | 0x3041..=0xa4cf | 0xac00..=0xd7a3 | 0xf900..=0xfaff | 0xfe30..=0xfe6f | 0xff00..=0xff60 | 0xffe0..=0xffe6 | 0x1f300..=0x1f64f | 0x1f680..=0x1f6ff | 0x1f900..=0x1f9ff | 0x20000..=0x3fffd => 2,
        _ => 1,
    }
}

impl Screen {
    fn new(w: usize, h: usize) -> Self {
        Screen { w, h, grid: vec![vec![EMPTY; w]; h], past: Vec::new(), x: 0, y: 0, wrap: false, look: Look::default(), saved: (0, 0, Look::default()), top: 0, bottom: h - 1, other: None, cursor: true, app_keys: false, bracket: false, title: String::new(), state: State::Plain, buf: String::new(), half: Vec::new(), reply: Vec::new() }
    }

    fn blank(&self) -> Cell {
        // erased space keeps the background colour
        Cell { c: ' ', look: Look { bg: self.look.bg, ..Default::default() } }
    }

    fn resize(&mut self, w: usize, h: usize) {
        if (w, h) == (self.w, self.h) {
            return;
        }
        let fix = |g: &mut Vec<Vec<Cell>>, y: &mut usize, past: Option<&mut Vec<Vec<Cell>>>| {
            // empty lines at the bottom go first, then lines move up into the history
            while g.len() > h && *y + 1 < g.len() && g.last().map(|l| l.iter().all(|c| *c == EMPTY)).unwrap_or(false) {
                g.pop();
            }
            if g.len() > h {
                let n = g.len() - h;
                let up: Vec<_> = g.drain(..n).collect();
                if let Some(p) = past {
                    p.extend(up);
                }
                *y = y.saturating_sub(n);
            }
            g.resize(h, vec![EMPTY; w]);
            g.iter_mut().for_each(|l| l.resize(w, EMPTY));
        };
        let alt = self.other.is_some();
        let mut past = std::mem::take(&mut self.past);
        fix(&mut self.grid, &mut self.y, if alt { None } else { Some(&mut past) });
        if let Some(o) = &mut self.other {
            fix(&mut o.0, &mut o.2, Some(&mut past));
            o.1 = o.1.min(w - 1);
        }
        self.past = past;
        (self.w, self.h) = (w, h);
        (self.top, self.bottom) = (0, h - 1);
        self.x = self.x.min(w - 1);
        self.y = self.y.min(h - 1);
        self.wrap = false;
    }

    fn up(&mut self, n: usize) {
        for _ in 0..n.min(self.bottom - self.top + 1) {
            let l = self.grid.remove(self.top);
            if self.top == 0 && self.other.is_none() {
                self.past.push(l);
                if self.past.len() > KEEP + 500 {
                    self.past.drain(..500);
                }
            }
            let b = vec![self.blank(); self.w];
            self.grid.insert(self.bottom, b);
        }
    }

    fn down(&mut self, n: usize) {
        for _ in 0..n.min(self.bottom - self.top + 1) {
            self.grid.remove(self.bottom);
            let b = vec![self.blank(); self.w];
            self.grid.insert(self.top, b);
        }
    }

    fn feed_line(&mut self) {
        self.wrap = false;
        if self.y == self.bottom {
            self.up(1);
        } else if self.y + 1 < self.h {
            self.y += 1;
        }
    }

    fn put(&mut self, c: char) {
        let n = width(c);
        if n == 0 {
            return;
        }
        if self.wrap || self.x + n > self.w {
            self.x = 0;
            self.feed_line();
        }
        let (x, y) = (self.x, self.y);
        // half of a wide character that is written over disappears
        if self.grid[y][x].c == '\0' && x > 0 {
            self.grid[y][x - 1].c = ' ';
        }
        if x + n < self.w && self.grid[y][x + n].c == '\0' {
            self.grid[y][x + n].c = ' ';
        }
        self.grid[y][x] = Cell { c, look: self.look };
        if n == 2 && x + 1 < self.w {
            self.grid[y][x + 1] = Cell { c: '\0', look: self.look };
        }
        if x + n >= self.w {
            self.x = self.w - 1;
            self.wrap = true;
        } else {
            self.x = x + n;
        }
    }

    fn input(&mut self, b: &[u8]) {
        let mut v = std::mem::take(&mut self.half);
        v.extend_from_slice(b);
        let mut at = 0;
        while at < v.len() {
            match std::str::from_utf8(&v[at..]) {
                Ok(t) => {
                    t.chars().for_each(|c| self.char(c));
                    break;
                }
                Err(e) => {
                    let ok = at + e.valid_up_to();
                    let t = String::from_utf8_lossy(&v[at..ok]).to_string();
                    t.chars().for_each(|c| self.char(c));
                    match e.error_len() {
                        // a character is cut in two: wait for the rest
                        None => {
                            self.half = v[ok..].to_vec();
                            break;
                        }
                        Some(n) => {
                            self.char('\u{FFFD}');
                            at = ok + n;
                        }
                    }
                }
            }
        }
    }

    fn char(&mut self, c: char) {
        match self.state {
            State::Plain => match c {
                '\x1b' => self.state = State::Esc,
                '\r' => {
                    self.x = 0;
                    self.wrap = false;
                }
                '\n' | '\x0b' | '\x0c' => self.feed_line(),
                '\x08' => {
                    self.x = self.x.saturating_sub(1);
                    self.wrap = false;
                }
                '\t' => self.x = ((self.x / 8 + 1) * 8).min(self.w - 1),
                c if c < ' ' || c == '\x7f' => {}
                c => self.put(c),
            },
            State::Esc => {
                self.state = State::Plain;
                self.buf.clear();
                match c {
                    '[' => self.state = State::Csi,
                    ']' => self.state = State::Osc,
                    'P' | 'X' | '^' | '_' => self.state = State::Dcs,
                    '(' | ')' | '*' | '+' | '#' | '%' => self.state = State::Skip,
                    '7' => self.saved = (self.x, self.y, self.look),
                    '8' => self.restore(),
                    'D' => self.feed_line(),
                    'E' => {
                        self.x = 0;
                        self.feed_line();
                    }
                    'M' => {
                        if self.y == self.top {
                            self.down(1);
                        } else {
                            self.y = self.y.saturating_sub(1);
                        }
                    }
                    'c' => {
                        let past = std::mem::take(&mut self.past);
                        *self = Screen::new(self.w, self.h);
                        self.past = past;
                    }
                    _ => {}
                }
            }
            State::Skip => self.state = State::Plain,
            State::Csi => match c {
                '\x1b' => self.state = State::Esc,
                '@'..='~' => {
                    self.state = State::Plain;
                    let b = std::mem::take(&mut self.buf);
                    self.csi(&b, c);
                }
                c if c < ' ' => {
                    self.state = State::Plain;
                    self.char(c);
                    self.state = State::Csi;
                }
                c if self.buf.len() < 256 => self.buf.push(c),
                _ => {}
            },
            State::Osc => match c {
                '\x07' | '\x1b' => {
                    // ESC \ also ends it: the backslash is then taken as an unknown code
                    self.state = if c == '\x07' { State::Plain } else { State::Esc };
                    if let Some(t) = self.buf.strip_prefix("0;").or(self.buf.strip_prefix("2;")) {
                        self.title = t.to_string();
                    }
                }
                c if self.buf.len() < 4096 => self.buf.push(c),
                _ => {}
            },
            State::Dcs => {
                if c == '\x1b' {
                    self.state = State::Esc;
                } else if c == '\x07' {
                    self.state = State::Plain;
                }
            }
        }
    }

    fn restore(&mut self) {
        (self.x, self.y, self.look) = (self.saved.0.min(self.w - 1), self.saved.1.min(self.h - 1), self.saved.2);
        self.wrap = false;
    }

    fn erase(&mut self, y: usize, a: usize, b: usize) {
        let e = self.blank();
        if let Some(l) = self.grid.get_mut(y) {
            let b = b.min(l.len());
            if a < b {
                l[a..b].fill(e);
            }
        }
    }

    fn csi(&mut self, b: &str, c: char) {
        let private = b.starts_with(['?', '>', '=', '<']);
        let body = b.trim_start_matches(['?', '>', '=', '<']);
        let inter = body.ends_with([' ', '!', '$', '"', '\'']);
        let p: Vec<usize> = body.trim_end_matches([' ', '!', '$', '"', '\'']).split(';').map(|x| x.split(':').next().unwrap_or("").parse::<usize>().unwrap_or(0).min(9999)).collect();
        let raw = |i: usize| p.get(i).copied().unwrap_or(0);
        // a missing or zero number means one
        let n = raw(0).max(1);
        if private {
            if b.starts_with('?') && (c == 'h' || c == 'l') {
                for m in &p {
                    self.mode(*m, c == 'h');
                }
            } else if b.starts_with('>') && c == 'c' {
                self.reply.extend(b"\x1b[>0;10;1c");
            }
            return;
        }
        if inter {
            return;
        }
        if c != 'm' && c != 'n' {
            self.wrap = false;
        }
        match c {
            'A' => self.y = self.y.saturating_sub(n).max(if self.y >= self.top { self.top } else { 0 }),
            'B' | 'e' => self.y = (self.y + n).min(if self.y <= self.bottom { self.bottom } else { self.h - 1 }),
            'C' | 'a' => self.x = (self.x + n).min(self.w - 1),
            'D' => self.x = self.x.saturating_sub(n),
            'E' => (self.x, self.y) = (0, (self.y + n).min(self.h - 1)),
            'F' => (self.x, self.y) = (0, self.y.saturating_sub(n)),
            'G' | '`' => self.x = (n - 1).min(self.w - 1),
            'd' => self.y = (n - 1).min(self.h - 1),
            'H' | 'f' => (self.y, self.x) = ((n - 1).min(self.h - 1), (raw(1).max(1) - 1).min(self.w - 1)),
            'J' => match raw(0) {
                0 => {
                    self.erase(self.y, self.x, self.w);
                    for y in self.y + 1..self.h {
                        self.erase(y, 0, self.w);
                    }
                }
                1 => {
                    for y in 0..self.y {
                        self.erase(y, 0, self.w);
                    }
                    self.erase(self.y, 0, self.x + 1);
                }
                2 => {
                    for y in 0..self.h {
                        self.erase(y, 0, self.w);
                    }
                }
                _ => self.past.clear(),
            },
            'K' => match raw(0) {
                0 => self.erase(self.y, self.x, self.w),
                1 => self.erase(self.y, 0, self.x + 1),
                _ => self.erase(self.y, 0, self.w),
            },
            'X' => self.erase(self.y, self.x, self.x + n),
            'P' | '@' => {
                let e = self.blank();
                let (x, w) = (self.x, self.w);
                let l = &mut self.grid[self.y];
                for _ in 0..n.min(w - x) {
                    if c == 'P' {
                        l.remove(x);
                        l.push(e);
                    } else {
                        l.insert(x, e);
                        l.pop();
                    }
                }
            }
            'L' | 'M' if self.y >= self.top && self.y <= self.bottom => {
                let t = std::mem::replace(&mut self.top, self.y);
                if c == 'L' {
                    self.down(n);
                } else {
                    // deleted lines do not belong in the history
                    let keep = self.past.len();
                    self.up(n);
                    self.past.truncate(keep);
                }
                self.top = t;
            }
            'S' => self.up(n),
            'T' => self.down(n),
            'r' => {
                let b = if raw(1) == 0 { self.h } else { raw(1).min(self.h) };
                if n < b {
                    (self.top, self.bottom) = (n - 1, b - 1);
                    (self.x, self.y) = (0, 0);
                }
            }
            's' => self.saved = (self.x, self.y, self.look),
            'u' => self.restore(),
            'c' => self.reply.extend(b"\x1b[?61;6;22c"),
            'n' if raw(0) == 6 => self.reply.extend(format!("\x1b[{};{}R", self.y + 1, self.x + 1).bytes()),
            'n' if raw(0) == 5 => self.reply.extend(b"\x1b[0n"),
            'm' => self.sgr(body),
            _ => {}
        }
    }

    fn mode(&mut self, m: usize, on: bool) {
        match m {
            1 => self.app_keys = on,
            25 => self.cursor = on,
            2004 => self.bracket = on,
            47 | 1047 | 1049 => {
                if on && self.other.is_none() {
                    let g = std::mem::replace(&mut self.grid, vec![vec![EMPTY; self.w]; self.h]);
                    self.other = Some((g, self.x, self.y));
                } else if !on {
                    if let Some((g, x, y)) = self.other.take() {
                        (self.grid, self.x, self.y) = (g, x, y);
                    }
                }
                (self.top, self.bottom, self.wrap) = (0, self.h - 1, false);
            }
            _ => {}
        }
    }

    fn sgr(&mut self, b: &str) {
        let p: Vec<u32> = b.split([';', ':']).map(|x| x.parse().unwrap_or(0)).collect();
        let mut i = 0;
        while i < p.len() {
            let l = &mut self.look;
            match p[i] {
                0 => *l = Look::default(),
                1 => l.bold = true,
                2 => l.dim = true,
                4 => l.under = true,
                7 => l.swap = true,
                22 => (l.bold, l.dim) = (false, false),
                24 => l.under = false,
                27 => l.swap = false,
                n @ 30..=37 => l.fg = Some(PALETTE[n as usize - 30]),
                39 => l.fg = None,
                n @ 40..=47 => l.bg = Some(PALETTE[n as usize - 40]),
                49 => l.bg = None,
                n @ 90..=97 => l.fg = Some(PALETTE[n as usize - 82]),
                n @ 100..=107 => l.bg = Some(PALETTE[n as usize - 92]),
                n @ (38 | 48) => {
                    let c = match p.get(i + 1) {
                        Some(5) => {
                            i += 2;
                            p.get(i).map(|n| color256(*n))
                        }
                        Some(2) => {
                            // 38:2::r:g:b carries an empty colour space first
                            if b.contains("::") {
                                i += 1;
                            }
                            i += 4;
                            (i < p.len()).then(|| (p[i - 2] & 255) << 16 | (p[i - 1] & 255) << 8 | p[i] & 255)
                        }
                        _ => None,
                    };
                    if c.is_some() {
                        if n == 38 {
                            l.fg = c;
                        } else {
                            l.bg = c;
                        }
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }

    /// Line counted from the start of the history
    fn line(&self, i: usize) -> Option<&Vec<Cell>> {
        if i < self.past.len() { self.past.get(i) } else { self.grid.get(i - self.past.len()) }
    }

    fn text(&self, a: (usize, usize), b: (usize, usize)) -> String {
        let (a, b) = if a <= b { (a, b) } else { (b, a) };
        let mut out = Vec::new();
        for i in a.0..=b.0 {
            let Some(l) = self.line(i) else { break };
            let from = if i == a.0 { a.1 } else { 0 };
            let to = if i == b.0 { (b.1 + 1).min(l.len()) } else { l.len() };
            let t: String = l[from.min(to)..to].iter().map(|c| c.c).filter(|c| *c != '\0').collect();
            out.push(t.trim_end().to_string());
        }
        out.join("\r\n")
    }
}

// ---------- program ----------

struct Tab {
    id: usize,
    name: String,
    scr: Screen,
    con: HPCON,
    input: HANDLE,
    process: HANDLE,
    out: Arc<Mutex<Vec<u8>>>,
    posted: Arc<AtomicBool>,
    /// lines scrolled back from the bottom
    back: usize,
    sel: Option<((usize, usize), (usize, usize))>,
}

impl Drop for Tab {
    fn drop(&mut self) {
        unsafe {
            // also ends the programs in it; the reader thread keeps the pipe empty meanwhile
            ClosePseudoConsole(self.con);
            let _ = CloseHandle(self.input);
            let _ = CloseHandle(self.process);
        }
    }
}

fn start(hwnd: HWND, id: usize, name: &str, cmd: &str, dir: &str, w: usize, h: usize) -> windows::core::Result<Tab> {
    unsafe {
        let (mut ir, mut iw, mut or, mut ow) = (HANDLE::default(), HANDLE::default(), HANDLE::default(), HANDLE::default());
        CreatePipe(&mut ir, &mut iw, None, 0)?;
        CreatePipe(&mut or, &mut ow, None, 0)?;
        let con = CreatePseudoConsole(COORD { X: w as i16, Y: h as i16 }, ir, ow, 0);
        let _ = CloseHandle(ir);
        let _ = CloseHandle(ow);
        let con = con?;
        let mut size = 0usize;
        let _ = InitializeProcThreadAttributeList(None, 1, None, &mut size);
        let mut mem = vec![0u64; size / 8 + 1];
        let list = LPPROC_THREAD_ATTRIBUTE_LIST(mem.as_mut_ptr() as _);
        InitializeProcThreadAttributeList(Some(list), 1, None, &mut size)?;
        UpdateProcThreadAttribute(list, 0, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize, Some(con.0 as *const _), std::mem::size_of::<HPCON>(), None, None)?;
        // no handles of our own: otherwise the program would write to them instead of the console
        let si = STARTUPINFOEXW { StartupInfo: STARTUPINFOW { cb: std::mem::size_of::<STARTUPINFOEXW>() as u32, dwFlags: STARTF_USESTDHANDLES, ..Default::default() }, lpAttributeList: list };
        let mut pi = PROCESS_INFORMATION::default();
        let mut line: Vec<u16> = cmd.encode_utf16().chain(std::iter::once(0)).collect();
        let d = HSTRING::from(dir);
        let r = CreateProcessW(PCWSTR::null(), Some(PWSTR(line.as_mut_ptr())), None, None, false, EXTENDED_STARTUPINFO_PRESENT, None, &d, &si.StartupInfo, &mut pi);
        DeleteProcThreadAttributeList(list);
        if let Err(e) = r {
            ClosePseudoConsole(con);
            return Err(e);
        }
        let _ = CloseHandle(pi.hThread);
        let out = Arc::new(Mutex::new(Vec::new()));
        let posted = Arc::new(AtomicBool::new(false));
        let (o, p, win, rd) = (out.clone(), posted.clone(), hwnd.0 as isize, or.0 as isize);
        std::thread::spawn(move || {
            let mut b = vec![0u8; 65536];
            loop {
                let mut n = 0u32;
                if ReadFile(HANDLE(rd as _), Some(&mut b), Some(&mut n), None).is_err() || n == 0 {
                    break;
                }
                // a program that prints without end waits for the window
                while o.lock().unwrap_or_else(|e| e.into_inner()).len() > 4_000_000 && IsWindow(Some(HWND(win as _))).as_bool() {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                o.lock().unwrap_or_else(|e| e.into_inner()).extend_from_slice(&b[..n as usize]);
                if !p.swap(true, Ordering::AcqRel) {
                    let _ = PostMessageW(Some(HWND(win as _)), WM_OUT, WPARAM(id), LPARAM(0));
                }
            }
            let _ = CloseHandle(HANDLE(rd as _));
        });
        let mut wait = HANDLE::default();
        let me = GetCurrentProcess();
        if DuplicateHandle(me, pi.hProcess, me, &mut wait, 0, false, DUPLICATE_SAME_ACCESS).is_ok() {
            let wait = wait.0 as isize;
            std::thread::spawn(move || {
                WaitForSingleObject(HANDLE(wait as _), INFINITE);
                let _ = CloseHandle(HANDLE(wait as _));
                // the last output is still on its way
                std::thread::sleep(std::time::Duration::from_millis(120));
                let _ = PostMessageW(Some(HWND(win as _)), WM_GONE, WPARAM(id), LPARAM(0));
            });
        }
        Ok(Tab { id, name: name.into(), scr: Screen::new(w, h), con, input: iw, process: pi.hProcess, out, posted, back: 0, sel: None })
    }
}

impl Tab {
    fn send(&self, b: &[u8]) {
        let mut b = b;
        while !b.is_empty() {
            let mut n = 0u32;
            if unsafe { WriteFile(self.input, Some(b), Some(&mut n), None) }.is_err() || n == 0 {
                break;
            }
            b = &b[n as usize..];
        }
    }
}

// ---------- window ----------

struct Terminal {
    hwnd: HWND,
    kit: Kit,
    tabs: Vec<Tab>,
    cur: usize,
    next: usize,
    dir: String,
    size: f32,
    cell: (f32, f32),
    grid: (usize, usize),
    drag: bool,
    high: u16,
    blink: bool,
    /// the key that was just handled also sends a character
    eat: bool,
}

fn shells() -> Vec<(&'static str, String)> {
    let win = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    let mut v = Vec::new();
    let seven = std::env::var("ProgramFiles").unwrap_or_default() + "\\PowerShell\\7\\pwsh.exe";
    if std::path::Path::new(&seven).exists() {
        v.push(("PowerShell 7", format!("\"{seven}\" -NoLogo")));
    }
    v.push(("PowerShell", format!("\"{win}\\System32\\WindowsPowerShell\\v1.0\\powershell.exe\" -NoLogo")));
    v.push(("Command Prompt", format!("\"{win}\\System32\\cmd.exe\"")));
    if !crate::reg::subkeys(crate::reg::Root::Cu, "Software\\Microsoft\\Windows\\CurrentVersion\\Lxss").is_empty() {
        v.push(("Linux (WSL)", format!("\"{win}\\System32\\wsl.exe\"")));
    }
    v
}

impl Terminal {
    fn add(&mut self, i: usize) {
        let s = shells();
        let (name, cmd) = &s[i.min(s.len() - 1)];
        self.next += 1;
        match start(self.hwnd, self.next, name, cmd, &self.dir, self.grid.0, self.grid.1) {
            Ok(t) => {
                self.tabs.push(t);
                self.cur = self.tabs.len() - 1;
                self.title();
            }
            Err(e) => appkit::warn(self.hwnd, &format!("{name} could not be started. {}", e.message())),
        }
    }

    fn remove(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        drop(self.tabs.remove(i));
        if self.cur > i || self.cur >= self.tabs.len() {
            self.cur = self.cur.saturating_sub(1);
        }
        if self.tabs.is_empty() {
            unsafe {
                let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
        self.title();
    }

    fn label(t: &Tab) -> String {
        // programs without a title of their own report their path
        let n = t.scr.title.trim();
        if n.is_empty() || n.to_lowercase().ends_with(".exe") { t.name.clone() } else { n.into() }
    }

    fn title(&self) {
        if let Some(t) = self.tabs.get(self.cur) {
            appkit::set_title(self.hwnd, &Self::label(t));
        }
    }

    fn fit(&mut self, w: f32, h: f32) {
        let g = ((((w - PAD * 2.0) / self.cell.0) as usize).clamp(10, 500), (((h - TABS - PAD * 1.5) / self.cell.1) as usize).clamp(3, 300));
        if g != self.grid {
            self.grid = g;
            for t in &mut self.tabs {
                t.scr.resize(g.0, g.1);
                t.sel = None;
                t.back = t.back.min(t.scr.past.len());
                unsafe {
                    let _ = ResizePseudoConsole(t.con, COORD { X: g.0 as i16, Y: g.1 as i16 });
                }
            }
        }
    }

    fn at(&self, x: f32, y: f32) -> (usize, usize) {
        let Some(t) = self.tabs.get(self.cur) else { return (0, 0) };
        let c = (((x - PAD) / self.cell.0).max(0.0) as usize).min(self.grid.0 - 1);
        let r = (((y - TABS - PAD / 2.0) / self.cell.1).max(0.0) as usize).min(self.grid.1 - 1);
        (t.scr.past.len() - t.back + r, c)
    }

    fn copy(&mut self) -> bool {
        let h = self.hwnd;
        let Some(t) = self.tabs.get_mut(self.cur) else { return false };
        let Some((a, b)) = t.sel.take() else { return false };
        clip::set_text(h, &t.scr.text(a, b));
        true
    }

    fn paste(&mut self) {
        let Some(p) = clip::get_text(self.hwnd) else { return };
        let lines = p.trim_end().lines().count();
        let bracket = self.tabs.get(self.cur).map(|t| t.scr.bracket).unwrap_or(false);
        if lines > 1 && !bracket && !appkit::ask(self.hwnd, &format!("Paste {lines} lines? Each line is run as a command right away.")) {
            return;
        }
        if let Some(t) = self.tabs.get_mut(self.cur) {
            t.back = 0;
            // the end mark inside the text must not end the paste early
            let p = p.replace("\r\n", "\r").replace('\n', "\r").replace('\x1b', "");
            t.send(&if bracket { format!("\x1b[200~{p}\x1b[201~") } else { p }.into_bytes());
        }
    }

    fn key(&mut self, vk: VIRTUAL_KEY) -> bool {
        let down = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) } < 0;
        let (ctrl, shift, alt) = (down(VK_CONTROL), down(VK_SHIFT), down(VK_MENU));
        if ctrl && shift && !alt {
            match vk {
                VK_C => {
                    self.copy();
                    return true;
                }
                VK_V => {
                    self.paste();
                    return true;
                }
                VK_T => {
                    self.add(0);
                    return true;
                }
                VK_W => {
                    self.remove(self.cur);
                    return true;
                }
                _ => {}
            }
        }
        if ctrl && !alt {
            match vk {
                VK_C if self.tabs.get(self.cur).map(|t| t.sel.is_some()).unwrap_or(false) => return self.copy(),
                VK_V => {
                    self.paste();
                    return true;
                }
                VK_TAB if !self.tabs.is_empty() => {
                    let n = self.tabs.len();
                    self.cur = (self.cur + if shift { n - 1 } else { 1 }) % n;
                    self.title();
                    return true;
                }
                VK_OEM_PLUS | VK_OEM_MINUS | VK_0 => {
                    self.size = if vk == VK_0 { 14.0 } else { (self.size + if vk == VK_OEM_PLUS { 1.0 } else { -1.0 }).clamp(8.0, 32.0) };
                    self.cell = (0.0, 0.0);
                    return true;
                }
                _ => {}
            }
        }
        let Some(t) = self.tabs.get_mut(self.cur) else { return false };
        if shift && !ctrl && matches!(vk, VK_PRIOR | VK_NEXT) {
            let n = self.grid.1.saturating_sub(2);
            t.back = if vk == VK_PRIOR { (t.back + n).min(t.scr.past.len()) } else { t.back.saturating_sub(n) };
            return true;
        }
        let m = 1 + shift as u8 + 2 * alt as u8 + 4 * ctrl as u8;
        let letter = |c: char| if m > 1 { format!("\x1b[1;{m}{c}") } else if t.scr.app_keys { format!("\x1bO{c}") } else { format!("\x1b[{c}") };
        let tilde = |n: u8| if m > 1 { format!("\x1b[{n};{m}~") } else { format!("\x1b[{n}~") };
        let f = |c: char| if m > 1 { format!("\x1b[1;{m}{c}") } else { format!("\x1bO{c}") };
        let s = match vk {
            VK_UP => letter('A'),
            VK_DOWN => letter('B'),
            VK_RIGHT => letter('C'),
            VK_LEFT => letter('D'),
            VK_HOME => letter('H'),
            VK_END => letter('F'),
            VK_INSERT => tilde(2),
            VK_DELETE => tilde(3),
            VK_PRIOR => tilde(5),
            VK_NEXT => tilde(6),
            VK_F1 => f('P'),
            VK_F2 => f('Q'),
            VK_F3 => f('R'),
            VK_F4 => f('S'),
            VK_F5 => tilde(15),
            VK_F6 => tilde(17),
            VK_F7 => tilde(18),
            VK_F8 => tilde(19),
            VK_F9 => tilde(20),
            VK_F10 => tilde(21),
            VK_F11 => tilde(23),
            VK_F12 => tilde(24),
            VK_TAB if shift => "\x1b[Z".into(),
            _ => return false,
        };
        t.back = 0;
        t.sel = None;
        t.send(s.as_bytes());
        true
    }
}

impl App for Terminal {
    fn render(&mut self, s: &mut Surface, w: f32, h: f32) {
        self.kit.hits.clear();
        if self.cell.0 == 0.0 {
            self.cell = s.mono_size(self.size);
        }
        self.fit(w, h);
        s.raw = true;
        s.rrect(0.0, 0.0, w, h, 0.0, rgb(PAPER));
        s.raw = false;
        // tabs
        s.rrect(0.0, 0.0, w, TABS, 0.0, appkit::BG);
        let n = self.tabs.len().max(1) as f32;
        let tw = ((w - 90.0 - 82.0) / n).min(210.0);
        for (i, t) in self.tabs.iter().enumerate() {
            let x = 88.0 + i as f32 * tw;
            let (a, b) = (H_TAB + i as u32, H_CLOSE + i as u32);
            let on = i == self.cur;
            if on {
                s.rrect(x, 11.0, tw - 4.0, 30.0, 15.0, alpha(FG, 0.12));
            } else {
                s.rrect(x, 11.0, tw - 4.0, 30.0, 15.0, alpha(FG, 0.06 * self.kit.fade(a)));
            }
            s.text(&Self::label(t), x + 12.0, 11.0, tw - 44.0, 29.0, 12.5, if on { 600 } else { 400 }, if on { FG } else { DIM }, crate::gfx::Align::L);
            self.kit.hits.add(a, x, 11.0, tw - 4.0, 29.0);
            if tw > 70.0 {
                s.glyph('\u{E8BB}', x + tw - 30.0, 13.0, 22.0, 25.0, 8.5, if self.kit.hover == Some(b) { FG } else { DIM });
                self.kit.hits.add(b, x + tw - 30.0, 13.0, 22.0, 25.0);
            }
        }
        let x = 90.0 + n * tw;
        appkit::icon_button(s, x, 12.5, 27.0, '\u{E710}', self.kit.hover == Some(H_NEW), true);
        appkit::icon_button(s, x + 29.0, 12.5, 27.0, '\u{E70D}', self.kit.hover == Some(H_PICK), true);
        self.kit.hits.add(H_NEW, x, 12.5, 27.0, 27.0);
        self.kit.hits.add(H_PICK, x + 29.0, 12.5, 27.0, 27.0);
        // text
        let Some(t) = self.tabs.get(self.cur) else { return };
        let (cw, ch) = self.cell;
        let first = t.scr.past.len() - t.back;
        let sel = t.sel.map(|(a, b)| if a <= b { (a, b) } else { (b, a) });
        s.raw = true;
        s.clip(0.0, TABS, w, h - TABS);
        for r in 0..self.grid.1 {
            let Some(l) = t.scr.line(first + r) else { break };
            let y = TABS + PAD / 2.0 + r as f32 * ch;
            let mut i = 0;
            let len = l.len().min(self.grid.0);
            while i < len {
                let look = l[i].look;
                let mut j = i + 1;
                // plain characters of one look are drawn together, others on their own
                let simple = |c: char| (' '..'\x7f').contains(&c);
                if simple(l[i].c) {
                    while j < len && l[j].look == look && simple(l[j].c) {
                        j += 1;
                    }
                } else {
                    while j < len && l[j].c == '\0' {
                        j += 1;
                    }
                }
                let (mut fg, mut bg) = (look.fg.unwrap_or(INK), look.bg);
                if look.swap {
                    (fg, bg) = (bg.unwrap_or(PAPER), Some(fg));
                }
                let x = PAD + i as f32 * cw;
                let rw = (j - i) as f32 * cw;
                if let Some(b) = bg {
                    s.rrect(x, y, rw + 0.4, ch + 0.4, 0.0, rgb(b));
                }
                let mut c: Color = rgb(fg);
                if look.dim {
                    c.3 = 0.6;
                }
                let text: String = l[i..j].iter().map(|c| c.c).filter(|c| *c != '\0').collect();
                if !text.trim().is_empty() {
                    s.mono(&text, x, y, rw + cw, ch, self.size, look.bold, c);
                }
                if look.under {
                    s.line(x, y + ch - 1.5, x + rw, y + ch - 1.5, c, 1.0);
                }
                i = j;
            }
            if let Some((a, b)) = sel {
                let n = first + r;
                if n >= a.0 && n <= b.0 {
                    let from = if n == a.0 { a.1 } else { 0 };
                    let to = if n == b.0 { b.1 + 1 } else { self.grid.0 };
                    s.rrect(PAD + from as f32 * cw, y, (to.max(from) - from) as f32 * cw, ch, 0.0, (0.35, 0.6, 1.0, 0.35));
                }
            }
        }
        if t.scr.cursor && t.back == 0 {
            let (x, y) = (PAD + t.scr.x as f32 * cw, TABS + PAD / 2.0 + t.scr.y as f32 * ch);
            let focus = unsafe { GetFocus() } == self.hwnd;
            if !focus {
                s.rrect_line(x + 0.5, y + 0.5, cw - 1.0, ch - 1.0, 0.0, rgb(INK), 1.0);
            } else if self.blink {
                s.rrect(x, y + 1.0, 2.0, ch - 2.0, 0.0, crate::gfx::themed(ACCENT));
            }
        }
        s.unclip();
        let total = t.scr.past.len() as f32 + self.grid.1 as f32;
        if t.back > 0 {
            let vh = h - TABS - 6.0;
            let bh = (vh * self.grid.1 as f32 / total).max(24.0);
            s.rrect(w - 7.0, TABS + 3.0 + (vh - bh) * first as f32 / t.scr.past.len().max(1) as f32, 4.0, bh, 2.0, (1.0, 1.0, 1.0, 0.35));
        }
        s.raw = false;
    }

    fn tick(&mut self) -> bool {
        self.kit.tick()
    }

    fn close(&mut self) -> bool {
        self.tabs.clear();
        true
    }

    fn handle(&mut self, hwnd: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        if m == WM_MOUSEWHEEL {
            let d = ((wp.0 >> 16) & 0xffff) as i16 as i32 / 40;
            let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
            if ctrl {
                self.size = (self.size + d.signum() as f32).clamp(8.0, 32.0);
                self.cell = (0.0, 0.0);
            } else if let Some(t) = self.tabs.get_mut(self.cur) {
                if t.scr.other.is_some() {
                    // full-screen programs have no history: move inside the program
                    let k: &[u8] = if d > 0 { b"\x1b[A" } else { b"\x1b[B" };
                    for _ in 0..d.abs() {
                        t.send(k);
                    }
                } else {
                    t.back = (t.back as i32 + d).clamp(0, t.scr.past.len() as i32) as usize;
                }
            }
            appkit::redraw(hwnd);
            return Some(LRESULT(0));
        }
        if let Some(r) = self.kit.common(hwnd, m, wp, lp) {
            return Some(r);
        }
        let (x, y) = appkit::mouse(lp);
        match m {
            WM_OUT => {
                let cur = self.cur;
                if let Some((i, t)) = self.tabs.iter_mut().enumerate().find(|(_, t)| t.id == wp.0) {
                    t.posted.store(false, Ordering::Release);
                    let b = std::mem::take(&mut *t.out.lock().unwrap_or_else(|e| e.into_inner()));
                    let before = (t.scr.past.len(), t.scr.title.clone());
                    t.scr.input(&b);
                    if !t.scr.reply.is_empty() {
                        let r = std::mem::take(&mut t.scr.reply);
                        t.send(&r);
                    }
                    if t.back > 0 {
                        // keep the lines that are being read in place
                        t.back = (t.back + t.scr.past.len().saturating_sub(before.0)).min(t.scr.past.len());
                    }
                    let named = t.scr.title != before.1;
                    if named && i == cur {
                        self.title();
                    }
                    self.blink = true;
                    appkit::redraw(hwnd);
                }
                Some(LRESULT(0))
            }
            WM_GONE => {
                if let Some(i) = self.tabs.iter().position(|t| t.id == wp.0) {
                    self.remove(i);
                    appkit::redraw(hwnd);
                }
                Some(LRESULT(0))
            }
            WM_TIMER if wp.0 == 1 => {
                self.blink = !self.blink;
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_SETFOCUS | WM_KILLFOCUS => {
                self.blink = true;
                appkit::redraw(hwnd);
                None
            }
            WM_LBUTTONDOWN if y > TABS => {
                let p = self.at(x, y);
                if let Some(t) = self.tabs.get_mut(self.cur) {
                    t.sel = Some((p, p));
                    self.drag = false;
                    unsafe { SetCapture(hwnd) };
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONDBLCLK if y > TABS => {
                let p = self.at(x, y);
                if let Some(t) = self.tabs.get_mut(self.cur) {
                    if let Some(l) = t.scr.line(p.0) {
                        let word = |c: char| !c.is_whitespace() && !"\"'()[]{}<>|;,".contains(c);
                        if l.get(p.1).map(|c| word(c.c)).unwrap_or(false) {
                            let a = (0..p.1).rev().take_while(|i| word(l[*i].c)).last().unwrap_or(p.1);
                            let b = (p.1..l.len()).take_while(|i| word(l[*i].c)).last().unwrap_or(p.1);
                            t.sel = Some(((p.0, a), (p.0, b)));
                        }
                    }
                }
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_MOUSEMOVE if unsafe { GetCapture() } == hwnd => {
                let p = self.at(x, y);
                if let Some(t) = self.tabs.get_mut(self.cur) {
                    // above or below the text: scroll along
                    if y < TABS {
                        t.back = (t.back + 1).min(t.scr.past.len());
                    } else if y > appkit::content_size(hwnd).1 {
                        t.back = t.back.saturating_sub(1);
                    }
                    if let Some((a, b)) = &mut t.sel {
                        *b = p;
                        self.drag |= *a != p;
                    }
                }
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                if unsafe { GetCapture() } == hwnd {
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    if !self.drag {
                        if let Some(t) = self.tabs.get_mut(self.cur) {
                            t.sel = None;
                        }
                    }
                    appkit::redraw(hwnd);
                    return Some(LRESULT(0));
                }
                match self.kit.clicked(lp) {
                    Some(H_NEW) => self.add(0),
                    Some(H_PICK) => {
                        let mut p = POINT::default();
                        unsafe {
                            let _ = GetCursorPos(&mut p);
                        }
                        let s = shells();
                        let e: Vec<Entry> = s.iter().enumerate().map(|(i, s)| Entry::Item(i + 1, s.0)).collect();
                        let n = menu::show(&e, p.x, p.y, false);
                        if n > 0 {
                            self.add(n - 1);
                        }
                    }
                    Some(n) if n >= H_CLOSE => self.remove((n - H_CLOSE) as usize),
                    Some(n) if n >= H_TAB => {
                        self.cur = (n - H_TAB) as usize;
                        self.title();
                    }
                    _ => {}
                }
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_RBUTTONUP if y > TABS => {
                if !self.copy() {
                    self.paste();
                }
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let vk = VIRTUAL_KEY(wp.0 as u16);
                // Alt+F4 and Alt+Space belong to Windows
                if m == WM_SYSKEYDOWN && matches!(vk, VK_F4 | VK_SPACE | VK_MENU) {
                    return None;
                }
                self.eat = self.key(vk);
                self.blink = true;
                appkit::redraw(hwnd);
                if self.eat || m == WM_KEYDOWN { Some(LRESULT(0)) } else { None }
            }
            WM_CHAR | WM_SYSCHAR => {
                if std::mem::take(&mut self.eat) {
                    return Some(LRESULT(0));
                }
                let u = wp.0 as u16;
                if m == WM_SYSCHAR && u == 32 {
                    return None;
                }
                let c = if (0xD800..0xDC00).contains(&u) {
                    self.high = u;
                    return Some(LRESULT(0));
                } else if (0xDC00..0xE000).contains(&u) {
                    char::decode_utf16([self.high, u]).next().and_then(|r| r.ok())
                } else {
                    char::from_u32(u as u32)
                };
                if let (Some(c), Some(t)) = (c, self.tabs.get_mut(self.cur)) {
                    t.back = 0;
                    t.sel = None;
                    let mut b = Vec::new();
                    if m == WM_SYSCHAR {
                        b.push(0x1b);
                    }
                    match c {
                        '\x08' => b.push(0x7f),
                        '\x7f' => b.push(0x08),
                        c => b.extend(c.to_string().bytes()),
                    }
                    t.send(&b);
                }
                Some(LRESULT(0))
            }
            _ => None,
        }
    }
}

pub fn main(dir: Option<String>) {
    appkit::run(Spec { kind: Kind::Terminal, title: "Terminal".into(), w: 900.0, h: 560.0, min: (420.0, 260.0), resizable: true }, |hwnd| {
        // the name of the program that was asked for picks the shell
        let want = dir.as_deref().unwrap_or("").to_lowercase();
        let pick = if want.ends_with("cmd.exe") || want == "cmd" { shells().iter().position(|s| s.0 == "Command Prompt") } else if want.contains("powershell") { shells().iter().position(|s| s.0 == "PowerShell") } else { None };
        let dir = dir.filter(|d| std::path::Path::new(d).is_dir()).or_else(|| std::env::var("USERPROFILE").ok()).unwrap_or_else(|| "C:\\".into());
        let mut t = Terminal { hwnd, kit: Kit::default(), tabs: Vec::new(), cur: 0, next: 0, dir, size: 14.0, cell: (0.0, 0.0), grid: (100, 28), drag: false, high: 0, blink: true, eat: false };
        if let Ok(mut s) = Surface::new(appkit::k()) {
            t.cell = s.mono_size(t.size);
            let (w, h) = appkit::content_size(hwnd);
            t.fit(w, h);
        }
        t.add(pick.unwrap_or(0));
        unsafe { SetTimer(Some(hwnd), 1, 530, None) };
        let _ = ctx::shell();
        Box::new(t)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row(s: &Screen, y: usize) -> String {
        s.grid[y].iter().map(|c| c.c).collect::<String>().trim_end().to_string()
    }
    #[test]
    fn screen() {
        let mut s = Screen::new(10, 3);
        s.input(b"one\r\ntwo\r\nthree\r\nfour");
        assert_eq!((row(&s, 0), row(&s, 2), s.past.len()), ("two".into(), "four".into(), 1));
        s.input(b"\x1b[1;1H\x1b[31mX\x1b[0m\x1b[K");
        assert_eq!((row(&s, 0).as_str(), s.grid[0][0].look.fg), ("X", Some(PALETTE[1])));
        // wrapping waits for the next character
        s.input(b"\x1b[2J\x1b[H0123456789");
        assert_eq!((s.x, s.y), (9, 0));
        s.input(b"a");
        assert_eq!((row(&s, 1).as_str(), s.x, s.y), ("a", 1, 1));
        // full-screen programs give the old screen back
        s.input(b"\x1b[?1049h\x1b[2Jzz\x1b[?1049l");
        assert_eq!(row(&s, 1), "a");
        // characters cut in two, wide characters, titles, questions
        s.input(b"\x1b[2J\x1b[H\xc3");
        s.input(b"\xa9\xe4\xb8\xad\x1b]0;hey\x07\x1b[6n");
        assert_eq!((row(&s, 0).as_str(), s.x, s.title.as_str(), s.reply.as_slice()), ("\u{e9}\u{4e2d}\0", 3, "hey", &b"\x1b[1;4R"[..]));
        s.input(b"\x1b[38;2;1;2;3m\x1b[48;5;196mq");
        assert_eq!((s.look.fg, s.look.bg), (Some(0x010203), Some(0xff0000)));
        // scroll area and line insertion
        s.input(b"\x1b[0m\x1b[2J\x1b[Ha\r\nb\r\nc\x1b[2;3r\x1b[2;1H\x1b[M");
        assert_eq!((row(&s, 0), row(&s, 1), row(&s, 2)), ("a".into(), "c".into(), "".into()));
        s.resize(4, 2);
        s.resize(20, 5);
        assert!(s.grid.len() == 5 && s.grid.iter().all(|l| l.len() == 20));
        for b in 0..=255u8 {
            s.input(&[0x1b, b'[', b, b'9', b'9', b'9', b]);
        }
    }
}
