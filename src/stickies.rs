//! Sticky Notes: a board with every note, and small coloured windows for the notes themselves.
//! Each note is one text file in the Rusted settings folder (first line: colour and "on top").
use crate::appkit::{self, App, Spec, BG};
use crate::cfg;
use crate::ctx;
use crate::gfx::{rgb, Align, Surface, DIM, FG};
use crate::icons::Kind;
use crate::ui::{self, Input, Kit};
use std::path::PathBuf;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;

const COLORS: [u32; 7] = [0xffe58a, 0xffc2d1, 0xb8f0c2, 0xb5dcff, 0xdcc6ff, 0xffd0a6, 0xe9e9ec];

fn dir() -> PathBuf {
    let d = cfg::dir().join("stickies");
    let _ = std::fs::create_dir_all(&d);
    d
}

#[derive(Clone)]
struct Note {
    id: String,
    color: usize,
    top: bool,
    text: String,
    time: std::time::SystemTime,
}

fn read(id: &str) -> Option<Note> {
    let p = dir().join(format!("{id}.txt"));
    let t = std::fs::read_to_string(&p).ok()?;
    let (head, text) = t.split_once('\n').unwrap_or((&t, ""));
    let mut h = head.split(' ');
    let color = h.next().and_then(|c| c.parse::<usize>().ok()).unwrap_or(0).min(COLORS.len() - 1);
    Some(Note { id: id.into(), color, top: h.next() == Some("1"), text: text.into(), time: p.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH) })
}

fn write(n: &Note) -> bool {
    std::fs::write(dir().join(format!("{}.txt", n.id)), format!("{} {}\n{}", n.color, n.top as u8, n.text)).is_ok()
}

fn all() -> Vec<Note> {
    let mut v: Vec<Note> = std::fs::read_dir(dir()).into_iter().flatten().flatten().filter_map(|e| e.file_name().to_string_lossy().strip_suffix(".txt").map(|s| s.to_string())).filter_map(|id| read(&id)).collect();
    v.sort_by(|a, b| b.time.cmp(&a.time));
    v
}

fn new_note() -> String {
    let id = format!("{}", crate::alarms::now_ms());
    write(&Note { id: id.clone(), color: 0, top: false, text: String::new(), time: std::time::SystemTime::now() });
    id
}

/// The open window of a note
fn window_of(id: &str) -> Option<HWND> {
    let n = id.parse::<usize>().ok()?;
    let mut after = None;
    unsafe {
        while let Ok(h) = FindWindowExW(None, after, w!("RustedAppstickies"), None) {
            if GetPropW(h, w!("RustedNote")).0 as usize == n {
                return Some(h);
            }
            after = Some(h);
        }
    }
    None
}

/// Bring the note's window to the front, or open one
fn show(id: &str) {
    if let Some(h) = window_of(id) {
        crate::wins::activate(h);
        return;
    }
    let _ = std::process::Command::new(std::env::current_exe().unwrap_or_default()).args(["stickies", id]).spawn();
}

fn delete(id: &str) {
    let p = dir().join(format!("{id}.txt"));
    crate::fileops::recycle_quiet(&p.to_string_lossy());
}

// ---------- board ----------

const H_NEW: u32 = 1;
const H_SEARCH: u32 = 2;
const H_NOTE: u32 = 1000;
const H_DEL: u32 = 5000;

struct Board {
    hwnd: HWND,
    kit: Kit,
    notes: Vec<Note>,
    search: Input,
    stamp: Vec<(String, std::time::SystemTime)>,
}

impl Board {
    fn load(&mut self) {
        let n = all();
        let s: Vec<_> = n.iter().map(|n| (n.id.clone(), n.time)).collect();
        if s != self.stamp {
            self.stamp = s;
            self.notes = n;
            appkit::redraw(self.hwnd);
        }
    }
}

impl App for Board {
    fn render(&mut self, s: &mut Surface, w: f32, h: f32) {
        self.kit.hits.clear();
        s.rrect(0.0, 0.0, w, h, 0.0, BG);
        let x = 26.0;
        let cw = w - 52.0;
        self.kit.heading(s, "Sticky Notes", "", x, 20.0, 260.0);
        appkit::button(s, w - 26.0 - 110.0, 26.0, 110.0, 32.0, "New Note", self.kit.hover == Some(H_NEW), true, true);
        self.kit.hits.add(H_NEW, w - 136.0, 26.0, 110.0, 32.0);
        let sw = (w - 420.0).clamp(120.0, 240.0);
        self.search.draw(s, w - 148.0 - sw, 25.0, sw, 34.0, "Search notes", self.kit.fade(H_SEARCH));
        self.kit.hits.add(H_SEARCH, w - 148.0 - sw, 25.0, sw, 34.0);
        let ly = 82.0;
        self.kit.view_h = h - ly - 12.0;
        s.clip(0.0, ly, w, self.kit.view_h);
        self.kit.content_begin(s);
        let q = self.search.text.to_lowercase();
        let list: Vec<(usize, Note)> = self.notes.iter().cloned().enumerate().filter(|(_, n)| n.text.to_lowercase().contains(&q)).collect();
        if list.is_empty() {
            s.glyph('\u{E70B}', 0.0, ly + 80.0, w, 60.0, 40.0, crate::gfx::alpha(DIM, 0.5));
            s.text(if q.is_empty() { "No notes yet" } else { "No notes match" }, 0.0, ly + 146.0, w, 24.0, ui::T_BODY, 600, FG, Align::C);
        }
        let cols = ((cw + 14.0) / 214.0).floor().max(1.0) as usize;
        let nw = (cw - 14.0 * (cols - 1) as f32) / cols as f32;
        for (i, (idx, n)) in list.iter().enumerate() {
            let (nx, ny) = (x + (i % cols) as f32 * (nw + 14.0), ly + 4.0 - self.kit.scroll + self.kit.rise() + (i / cols) as f32 * 174.0);
            if ny > h || ny < ly - 170.0 {
                continue;
            }
            let id = H_NOTE + *idx as u32;
            let del = H_DEL + *idx as u32;
            let f = self.kit.fade(id).max(self.kit.fade(del));
            let ny = ny - 2.0 * f;
            s.shadow(nx, ny, nw, 160.0, 14.0, 6.0 + 8.0 * f, 0.3);
            s.raw = true;
            s.rrect(nx, ny, nw, 160.0, 14.0, rgb(COLORS[n.color]));
            let ink = rgb(0x2a2412);
            s.clip(nx + 14.0, ny + 14.0, nw - 28.0, 132.0);
            if n.text.trim().is_empty() {
                s.text("Empty note", nx + 14.0, ny + 14.0, nw - 28.0, 20.0, 13.0, 400, crate::gfx::alpha(ink, 0.5), Align::L);
            } else {
                let t: String = n.text.chars().take(600).collect();
                s.text_block(&t, nx + 14.0, ny + 14.0, nw - 28.0, 13.0, 400, ink, true);
            }
            s.unclip();
            if f > 0.02 {
                s.rrect(nx + nw - 38.0, ny + 8.0, 30.0, 28.0, 8.0, (1.0, 1.0, 1.0, 0.65 * f));
                s.glyph('\u{E74D}', nx + nw - 38.0, ny + 8.0, 30.0, 28.0, 12.0, crate::gfx::alpha(ink, f));
            }
            s.raw = false;
            self.kit.hits.add(id, nx, ny, nw, 160.0);
            self.kit.hits.add(del, nx + nw - 38.0, ny + 8.0, 30.0, 28.0);
        }
        self.kit.content_h = list.len().div_ceil(cols) as f32 * 174.0;
        self.kit.content_end(s);
        s.unclip();
        self.kit.scrollbar(s, w - 12.0, ly, self.kit.view_h);
    }

    fn tick(&mut self) -> bool {
        self.kit.tick() || self.search.focused
    }

    fn handle(&mut self, hwnd: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        if let Some(r) = self.kit.common(hwnd, m, wp, lp) {
            return Some(r);
        }
        match m {
            WM_TIMER if wp.0 == 1 => {
                self.load();
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                let id = self.kit.clicked(lp);
                self.search.focused = id == Some(H_SEARCH);
                match id {
                    Some(H_NEW) => show(&new_note()),
                    Some(n) if n >= H_DEL => {
                        if let Some(n) = self.notes.get((n - H_DEL) as usize).cloned() {
                            if n.text.trim().is_empty() || appkit::ask(hwnd, "Move this note to the Recycle Bin?") {
                                if let Some(h) = window_of(&n.id) {
                                    unsafe {
                                        let _ = PostMessageW(Some(h), WM_GONE, WPARAM(0), LPARAM(0));
                                    }
                                    std::thread::sleep(std::time::Duration::from_millis(120));
                                }
                                delete(&n.id);
                            }
                        }
                    }
                    Some(n) if n >= H_NOTE => {
                        if let Some(n) = self.notes.get((n - H_NOTE) as usize) {
                            show(&n.id);
                        }
                    }
                    _ => {}
                }
                self.load();
                ctx::animate();
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_CHAR => {
                self.search.focused = true;
                self.search.key(m, wp);
                self.kit.scroll_to = 0.0;
                ctx::animate();
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            _ => None,
        }
    }
}

// ---------- one note ----------

/// The note was deleted from the board: close without saving
const WM_GONE: u32 = WM_APP + 71;
const H_TOP: u32 = 1;
const H_BIN: u32 = 2;
const H_ADD: u32 = 3;
const H_BOARD: u32 = 4;
const H_COLOR: u32 = 10;
const BAR: f32 = 38.0;

struct One {
    hwnd: HWND,
    kit: Kit,
    note: Note,
    edit: HWND,
    brush: HBRUSH,
    gone: bool,
}

unsafe extern "system" fn edit_sub(h: HWND, m: u32, wp: WPARAM, lp: LPARAM, _id: usize, _r: usize) -> LRESULT {
    // Ctrl+A
    if m == WM_CHAR && wp.0 == 1 {
        SendMessageW(h, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
        return LRESULT(0);
    }
    if m == WM_CHAR && wp.0 == 27 {
        return LRESULT(0);
    }
    DefSubclassProc(h, m, wp, lp)
}

impl One {
    fn text(&self) -> String {
        unsafe {
            let n = GetWindowTextLengthW(self.edit);
            let mut b = vec![0u16; n as usize + 1];
            let g = GetWindowTextW(self.edit, &mut b);
            String::from_utf16_lossy(&b[..g as usize]).replace("\r\n", "\n")
        }
    }

    fn save(&mut self) {
        let t = self.text();
        if !self.gone && t != self.note.text {
            self.note.text = t;
            write(&self.note);
        }
    }

    fn look(&mut self) {
        unsafe {
            let c = COLORS[self.note.color];
            if !self.brush.is_invalid() {
                let _ = DeleteObject(self.brush.into());
            }
            self.brush = CreateSolidBrush(COLORREF((c & 255) << 16 | c & 0xff00 | c >> 16));
            let _ = SetWindowPos(self.hwnd, Some(if self.note.top { HWND_TOPMOST } else { HWND_NOTOPMOST }), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            let _ = InvalidateRect(Some(self.edit), None, true);
        }
        appkit::redraw(self.hwnd);
    }

    fn place(&self) {
        let (w, h) = appkit::content_size(self.hwnd);
        let k = appkit::k();
        unsafe {
            let _ = MoveWindow(self.edit, (14.0 * k) as i32, appkit::top_px(self.hwnd) + (8.0 * k) as i32, ((w - 20.0) * k) as i32, ((h - BAR - 12.0) * k) as i32, true);
        }
    }
}

impl App for One {
    fn render(&mut self, s: &mut Surface, w: f32, h: f32) {
        self.kit.hits.clear();
        s.raw = true;
        let c = rgb(COLORS[self.note.color]);
        s.rrect(0.0, 0.0, w, h, 0.0, c);
        s.rrect(0.0, h - BAR, w, BAR, 0.0, (0.0, 0.0, 0.0, 0.06));
        let ink = rgb(0x3a3320);
        for (i, c) in COLORS.iter().enumerate() {
            let x = 14.0 + i as f32 * 19.0;
            s.circle(x + 7.0, h - BAR / 2.0, 7.0, rgb(*c));
            s.rrect_line(x, h - BAR / 2.0 - 7.0, 14.0, 14.0, 7.0, crate::gfx::alpha(ink, if i == self.note.color { 0.9 } else { 0.25 }), if i == self.note.color { 1.8 } else { 1.0 });
            self.kit.hits.add(H_COLOR + i as u32, x - 2.0, h - BAR, 19.0, BAR);
        }
        for (i, (id, g)) in [(H_BIN, '\u{E74D}'), (H_TOP, if self.note.top { '\u{E840}' } else { '\u{E718}' }), (H_BOARD, '\u{E8A9}'), (H_ADD, '\u{E710}')].into_iter().enumerate() {
            let x = w - 34.0 - i as f32 * 28.0;
            if self.kit.hover == Some(id) {
                s.rrect(x, h - BAR + 5.0, 28.0, 28.0, 8.0, (0.0, 0.0, 0.0, 0.1));
            }
            s.glyph(g, x, h - BAR + 5.0, 28.0, 28.0, 12.5, ink);
            self.kit.hits.add(id, x, h - BAR + 5.0, 28.0, 28.0);
        }
        s.raw = false;
    }

    fn tick(&mut self) -> bool {
        self.kit.tick()
    }

    fn resized(&mut self, _: f32, _: f32) {
        self.place();
    }

    fn close(&mut self) -> bool {
        self.save();
        // an empty note is not kept
        if !self.gone && self.note.text.trim().is_empty() {
            let _ = std::fs::remove_file(dir().join(format!("{}.txt", self.note.id)));
        }
        true
    }

    fn handle(&mut self, hwnd: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        if let Some(r) = self.kit.common(hwnd, m, wp, lp) {
            return Some(r);
        }
        match m {
            WM_CTLCOLOREDIT => unsafe {
                let dc = HDC(wp.0 as _);
                let c = COLORS[self.note.color];
                SetTextColor(dc, COLORREF(0x12242a));
                SetBkColor(dc, COLORREF((c & 255) << 16 | c & 0xff00 | c >> 16));
                Some(LRESULT(self.brush.0 as isize))
            },
            WM_GONE => {
                self.gone = true;
                unsafe {
                    let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
                Some(LRESULT(0))
            }
            WM_SETFOCUS => {
                unsafe {
                    let _ = SetFocus(Some(self.edit));
                }
                Some(LRESULT(0))
            }
            WM_TIMER if wp.0 == 1 => {
                self.save();
                Some(LRESULT(0))
            }
            WM_ENDSESSION => {
                self.save();
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                match self.kit.clicked(lp) {
                    Some(H_TOP) => {
                        self.note.top = !self.note.top;
                        self.note.text = self.text();
                        write(&self.note);
                        self.look();
                    }
                    Some(H_ADD) => show(&new_note()),
                    Some(H_BOARD) => {
                        let _ = std::process::Command::new(std::env::current_exe().unwrap_or_default()).arg("stickies").spawn();
                    }
                    Some(H_BIN) => {
                        self.save();
                        if self.note.text.trim().is_empty() || appkit::ask(hwnd, "Move this note to the Recycle Bin?") {
                            self.gone = true;
                            delete(&self.note.id);
                            unsafe {
                                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                            }
                        }
                    }
                    Some(n) if n >= H_COLOR => {
                        self.note.color = (n - H_COLOR) as usize;
                        self.note.text = self.text();
                        write(&self.note);
                        self.look();
                    }
                    _ => {}
                }
                unsafe {
                    let _ = SetFocus(Some(self.edit));
                }
                Some(LRESULT(0))
            }
            _ => None,
        }
    }
}

pub fn main(id: Option<String>) {
    match id.as_deref().and_then(read) {
        None => appkit::run(Spec { kind: Kind::Stickies, title: "Sticky Notes".into(), w: 820.0, h: 600.0, min: (560.0, 360.0), resizable: true }, |hwnd| {
            let mut b = Board { hwnd, kit: Kit::default(), notes: Vec::new(), search: Input::default(), stamp: vec![(String::new(), std::time::UNIX_EPOCH)] };
            b.load();
            b.kit.new_page();
            unsafe { SetTimer(Some(hwnd), 1, 1000, None) };
            Box::new(b)
        }),
        Some(note) => appkit::run(Spec { kind: Kind::Stickies, title: "Sticky Note".into(), w: 290.0, h: 290.0, min: (260.0, 180.0), resizable: true }, |hwnd| {
            let mut o = One { hwnd, kit: Kit::default(), note, edit: HWND::default(), brush: HBRUSH::default(), gone: false };
            unsafe {
                let _ = SetPropW(hwnd, w!("RustedNote"), Some(HANDLE(o.note.id.parse::<usize>().unwrap_or(0) as _)));
                let inst = windows::Win32::System::LibraryLoader::GetModuleHandleW(None).unwrap_or_default();
                o.edit = CreateWindowExW(WINDOW_EX_STYLE(0), w!("EDIT"), PCWSTR::null(), WS_CHILD | WS_VISIBLE | WINDOW_STYLE((ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32), 0, 0, 10, 10, Some(hwnd), None, Some(inst.into()), None).unwrap_or_default();
                let f = CreateFontW(-(15.0 * appkit::k()) as i32, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, &HSTRING::from(cfg::s("font")));
                SendMessageW(o.edit, WM_SETFONT, Some(WPARAM(f.0 as usize)), Some(LPARAM(1)));
                let _ = SetWindowSubclass(o.edit, Some(edit_sub), 1, 0);
                let _ = SetWindowTextW(o.edit, &HSTRING::from(o.note.text.replace('\n', "\r\n")));
                // new windows are spread out a little
                let mut r = RECT::default();
                let _ = GetWindowRect(hwnd, &mut r);
                let n = o.note.id.bytes().map(|b| b as i32).sum::<i32>() % 9 - 4;
                let _ = SetWindowPos(hwnd, None, r.left + n * 46, r.top + n * 24, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                // opened again after an update: back where it was
                let p: Vec<i32> = std::env::var("RUSTED_RECT").unwrap_or_default().split(',').filter_map(|v| v.parse().ok()).collect();
                if let [x, y, w, h] = p[..] {
                    let _ = SetWindowPos(hwnd, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
                }
                SetTimer(Some(hwnd), 1, 1500, None);
                o.place();
                o.look();
            }
            Box::new(o)
        }),
    }
}
