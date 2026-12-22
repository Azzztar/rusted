//! Catatan: editor teks ringan pengganti Notepad. Isinya kontrol EDIT bawaan Windows (cepat,
//! undo, salin-tempel, IME sudah ada), toolbar dan status bar digambar Rusted.
use crate::appkit::{self, App, Hits, Spec, BG, LINE};
use crate::gfx::{alpha, Align, Surface, DIM, FG};
use crate::icons::Kind;
use std::cell::Cell;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::{DefSubclassProc, DragAcceptFiles, DragFinish, DragQueryFileW, SetWindowSubclass, HDROP};
use windows::Win32::UI::WindowsAndMessaging::*;

const BAR: f32 = 44.0;
fn status_h() -> f32 {
    if crate::cfg::b("notes_status") {
        26.0
    } else {
        0.0
    }
}
const WM_SHORTCUT: u32 = WM_APP + 20;
const WM_FIND_KEY: u32 = WM_APP + 21;
const TIMER_POS: usize = 7;

#[derive(Clone, Copy, PartialEq)]
enum Enc {
    Utf8,
    Utf8Bom,
    Utf16,
    Ansi,
}

impl Enc {
    fn name(self) -> &'static str {
        match self {
            Enc::Utf8 => "UTF-8",
            Enc::Utf8Bom => "UTF-8 BOM",
            Enc::Utf16 => "UTF-16",
            Enc::Ansi => "ANSI",
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Btn {
    New,
    Open,
    Save,
    SaveAs,
    Find,
    Wrap,
    Smaller,
    Bigger,
}

struct Note {
    hwnd: HWND,
    edit: HWND,
    find: HWND,
    finding: bool,
    path: Option<String>,
    dirty: bool,
    loading: bool,
    wrap: bool,
    size: f32,
    font: HFONT,
    ui_font: HFONT,
    brush: HBRUSH,
    enc: Enc,
    crlf: bool,
    pos: (usize, usize),
    hits: Hits,
    hover: Option<u32>,
    w: f32,
    h: f32,
}

thread_local! {
    static PARENT: Cell<isize> = const { Cell::new(0) };
}

/// Ctrl+tombol di kotak teks diteruskan ke jendela utama
unsafe extern "system" fn edit_sub(h: HWND, m: u32, wp: WPARAM, lp: LPARAM, _id: usize, kind: usize) -> LRESULT {
    let parent = HWND(PARENT.with(|p| p.get()) as _);
    if m == WM_KEYDOWN {
        let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
        let vk = VIRTUAL_KEY(wp.0 as u16);
        if kind == 1 && matches!(vk, VK_RETURN | VK_ESCAPE | VK_F3) {
            let _ = PostMessageW(Some(parent), WM_FIND_KEY, wp, LPARAM(0));
            return LRESULT(0);
        }
        if vk == VK_F3 {
            let _ = PostMessageW(Some(parent), WM_FIND_KEY, wp, LPARAM(0));
            return LRESULT(0);
        }
        if ctrl {
            match vk {
                VK_A => {
                    SendMessageW(h, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
                    return LRESULT(0);
                }
                VK_N | VK_O | VK_S | VK_F | VK_OEM_PLUS | VK_OEM_MINUS | VK_0 | VK_ADD | VK_SUBTRACT => {
                    let _ = PostMessageW(Some(parent), WM_SHORTCUT, wp, LPARAM(0));
                    return LRESULT(0);
                }
                _ => {}
            }
        }
    }
    if m == WM_CHAR && (wp.0 == 0x7f || (kind == 1 && (wp.0 == 13 || wp.0 == 27))) {
        // Ctrl+Backspace dan Enter di kotak cari tidak menulis karakter
        return LRESULT(0);
    }
    if m == WM_MOUSEWHEEL && GetKeyState(VK_CONTROL.0 as i32) < 0 {
        let d = ((wp.0 >> 16) & 0xffff) as i16;
        let _ = PostMessageW(Some(parent), WM_SHORTCUT, WPARAM(if d > 0 { VK_OEM_PLUS.0 } else { VK_OEM_MINUS.0 } as usize), LPARAM(0));
        return LRESULT(0);
    }
    if m == WM_DROPFILES {
        return SendMessageW(parent, m, Some(wp), Some(lp));
    }
    DefSubclassProc(h, m, wp, lp)
}

fn decode(bytes: &[u8]) -> (String, Enc) {
    if let Some(r) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return (String::from_utf8_lossy(r).into_owned(), Enc::Utf8Bom);
    }
    if bytes.len() >= 2 && (bytes[..2] == [0xFF, 0xFE] || bytes[..2] == [0xFE, 0xFF]) {
        let le = bytes[0] == 0xFF;
        let u: Vec<u16> = bytes[2..].chunks_exact(2).map(|c| if le { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) }).collect();
        return (String::from_utf16_lossy(&u), Enc::Utf16);
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => (s.to_string(), Enc::Utf8),
        Err(_) => (bytes.iter().map(|b| *b as char).collect(), Enc::Ansi),
    }
}

fn encode(text: &str, enc: Enc) -> Vec<u8> {
    match enc {
        Enc::Utf8 => text.as_bytes().to_vec(),
        Enc::Utf8Bom => [&[0xEF, 0xBB, 0xBF][..], text.as_bytes()].concat(),
        Enc::Utf16 => {
            let mut v = vec![0xFF, 0xFE];
            for u in text.encode_utf16() {
                v.extend(u.to_le_bytes());
            }
            v
        }
        Enc::Ansi => {
            if text.chars().all(|c| (c as u32) < 256) {
                text.chars().map(|c| c as u8).collect()
            } else {
                text.as_bytes().to_vec()
            }
        }
    }
}

const FILTERS: [(&str, &str); 2] = [("Text Documents", "*.txt;*.md;*.log;*.ini;*.json;*.csv;*.xml;*.yml;*.yaml;*.cfg;*.rs;*.py;*.js;*.ts;*.html;*.css"), ("All Files", "*.*")];

impl Note {
    fn make_edit(&mut self) {
        unsafe {
            let text = if self.edit.is_invalid() { None } else { Some(get_text(self.edit)) };
            if !self.edit.is_invalid() {
                let _ = DestroyWindow(self.edit);
            }
            let mut style = WS_CHILD | WS_VISIBLE | WS_VSCROLL | WINDOW_STYLE((ES_MULTILINE | ES_AUTOVSCROLL | ES_NOHIDESEL | ES_WANTRETURN) as u32);
            if !self.wrap {
                style |= WS_HSCROLL | WINDOW_STYLE(ES_AUTOHSCROLL as u32);
            }
            let inst = windows::Win32::System::LibraryLoader::GetModuleHandleW(None).unwrap_or_default();
            self.edit = CreateWindowExW(WINDOW_EX_STYLE(0), w!("EDIT"), PCWSTR::null(), style, 0, 0, 10, 10, Some(self.hwnd), None, Some(inst.into()), None).unwrap_or_default();
            let _ = SetWindowTheme(self.edit, if crate::cfg::light() { w!("Explorer") } else { w!("DarkMode_Explorer") }, PCWSTR::null());
            SendMessageW(self.edit, EM_SETLIMITTEXT, Some(WPARAM(0)), Some(LPARAM(0)));
            let _ = SetWindowSubclass(self.edit, Some(edit_sub), 1, 0);
            DragAcceptFiles(self.edit, true);
            self.apply_font();
            if let Some(t) = text {
                self.loading = true;
                let _ = SetWindowTextW(self.edit, &HSTRING::from(t));
                self.loading = false;
            }
            self.layout();
            let _ = SetFocus(Some(self.edit));
        }
    }

    fn apply_font(&mut self) {
        let k = appkit::k();
        unsafe {
            let px = -(self.size * k * 96.0 / 72.0) as i32;
            let f = CreateFontW(px, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, (FIXED_PITCH.0 | FF_MODERN.0) as u32, &windows::core::HSTRING::from(crate::cfg::s("notes_font")));
            SendMessageW(self.edit, WM_SETFONT, Some(WPARAM(f.0 as usize)), Some(LPARAM(1)));
            if !self.font.is_invalid() {
                let _ = DeleteObject(self.font.into());
            }
            self.font = f;
            let m = (14.0 * k) as isize;
            SendMessageW(self.edit, EM_SETMARGINS, Some(WPARAM((EC_LEFTMARGIN | EC_RIGHTMARGIN) as usize)), Some(LPARAM(m | (m << 16))));
        }
    }

    fn layout(&mut self) {
        let k = appkit::k();
        unsafe {
            let mut r = RECT::default();
            let _ = GetClientRect(self.hwnd, &mut r);
            let t0 = appkit::top_px(self.hwnd);
            let top = t0 + (BAR * k) as i32;
            let bottom = r.bottom - (status_h() * k) as i32;
            let _ = MoveWindow(self.edit, 0, top, r.right, (bottom - top).max(0), true);
            if !self.find.is_invalid() {
                let fw = (220.0 * k) as i32;
                let _ = MoveWindow(self.find, r.right - fw - (12.0 * k) as i32, t0 + (10.0 * k) as i32, fw, (24.0 * k) as i32, true);
            }
        }
    }

    fn title(&self) -> String {
        let name = self.path.as_deref().and_then(|p| std::path::Path::new(p).file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "Untitled".into());
        format!("{}{}", if self.dirty { "• " } else { "" }, name)
    }

    fn refresh_title(&self) {
        appkit::set_title(self.hwnd, &self.title());
        appkit::redraw(self.hwnd);
    }

    fn load(&mut self, path: &str) {
        let Ok(bytes) = std::fs::read(path) else {
            appkit::warn(self.hwnd, &format!("Notes cannot open \u{201C}{path}\u{201D}."));
            return;
        };
        let (text, enc) = decode(&bytes);
        self.crlf = text.contains("\r\n") || !text.contains('\n');
        let norm = text.replace("\r\n", "\n").replace('\n', "\r\n");
        self.loading = true;
        unsafe {
            let _ = SetWindowTextW(self.edit, &HSTRING::from(norm));
            SendMessageW(self.edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(0)));
        }
        self.loading = false;
        self.enc = enc;
        self.path = Some(path.to_string());
        self.dirty = false;
        self.refresh_title();
    }

    /// Simpan; false kalau dibatalkan atau gagal
    fn save(&mut self, ask_path: bool) -> bool {
        let path = match (&self.path, ask_path) {
            (Some(p), false) => p.clone(),
            _ => {
                let name = self.path.as_deref().and_then(|p| std::path::Path::new(p).file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "Untitled.txt".into());
                match appkit::save_file(self.hwnd, &name, &FILTERS, "txt") {
                    Some(p) => p,
                    None => return false,
                }
            }
        };
        let mut text = get_text(self.edit);
        if !self.crlf {
            text = text.replace("\r\n", "\n");
        }
        let bytes = encode(&text, self.enc);
        // tulis ke file sementara dulu supaya file lama tidak rusak kalau gagal di tengah
        let tmp = format!("{path}.rusted-tmp");
        let mut ok = std::fs::write(&tmp, &bytes).is_ok() && std::fs::rename(&tmp, &path).is_ok();
        if !ok {
            // replacing can fail (encrypted or protected file, folder without create rights): write in place
            let _ = std::fs::remove_file(&tmp);
            ok = std::fs::write(&path, &bytes).is_ok();
        }
        if !ok {
            appkit::warn(self.hwnd, &format!("The file could not be saved to \u{201C}{path}\u{201D}."));
            return false;
        }
        self.path = Some(path);
        self.dirty = false;
        self.refresh_title();
        true
    }

    /// Ada perubahan yang belum disimpan: tanya dulu. false = batal
    fn confirm_discard(&mut self) -> bool {
        if !self.dirty {
            return true;
        }
        match appkit::ask3(self.hwnd, &format!("Do you want to save changes to {}?", self.title().trim_start_matches("• "))) {
            1 => self.save(false),
            2 => true,
            _ => false,
        }
    }

    fn open_dialog(&mut self) {
        if !self.confirm_discard() {
            return;
        }
        if let Some(p) = appkit::open_file(self.hwnd, &FILTERS) {
            self.load(&p);
        }
    }

    fn new_doc(&mut self) {
        if !self.confirm_discard() {
            return;
        }
        self.loading = true;
        unsafe {
            let _ = SetWindowTextW(self.edit, w!(""));
        }
        self.loading = false;
        self.path = None;
        self.dirty = false;
        self.enc = Enc::Utf8;
        self.crlf = true;
        self.refresh_title();
    }

    fn zoom(&mut self, d: f32) {
        self.size = if d == 0.0 { crate::cfg::f("notes_size").clamp(7.0, 40.0) } else { (self.size + d).clamp(7.0, 40.0) };
        self.apply_font();
        appkit::redraw(self.hwnd);
    }

    fn toggle_find(&mut self) {
        unsafe {
            if self.find.is_invalid() {
                let inst = windows::Win32::System::LibraryLoader::GetModuleHandleW(None).unwrap_or_default();
                self.find = CreateWindowExW(WINDOW_EX_STYLE(0), w!("EDIT"), PCWSTR::null(), WS_CHILD | WINDOW_STYLE(ES_AUTOHSCROLL as u32), 0, 0, 10, 10, Some(self.hwnd), None, Some(inst.into()), None).unwrap_or_default();
                SendMessageW(self.find, WM_SETFONT, Some(WPARAM(self.ui_font.0 as usize)), Some(LPARAM(1)));
                let _ = SetWindowSubclass(self.find, Some(edit_sub), 2, 1);
                SendMessageW(self.find, EM_SETCUEBANNER, Some(WPARAM(1)), Some(LPARAM(w!("Find…").as_ptr() as isize)));
            }
            self.finding = !self.finding;
            let _ = ShowWindow(self.find, if self.finding { SW_SHOW } else { SW_HIDE });
            self.layout();
            let _ = SetFocus(Some(if self.finding { self.find } else { self.edit }));
            if self.finding {
                SendMessageW(self.find, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
            }
        }
        appkit::redraw(self.hwnd);
    }

    fn find_next(&mut self) {
        let q = get_text(self.find).to_lowercase();
        if q.is_empty() {
            return;
        }
        let text: Vec<u16> = get_text(self.edit).to_lowercase().encode_utf16().collect();
        let qq: Vec<u16> = q.encode_utf16().collect();
        let (mut _a, mut b) = (0u32, 0u32);
        unsafe {
            SendMessageW(self.edit, EM_GETSEL, Some(WPARAM(&mut _a as *mut u32 as usize)), Some(LPARAM(&mut b as *mut u32 as isize)));
        }
        let start = b as usize;
        let find = |from: usize| (from..text.len().saturating_sub(qq.len() - 1)).find(|i| text[*i..*i + qq.len()] == qq[..]);
        let hit = find(start).or_else(|| find(0));
        unsafe {
            match hit {
                Some(i) => {
                    SendMessageW(self.edit, EM_SETSEL, Some(WPARAM(i)), Some(LPARAM((i + qq.len()) as isize)));
                    SendMessageW(self.edit, EM_SCROLLCARET, None, None);
                }
                None => {
                    let _ = windows::Win32::System::Diagnostics::Debug::MessageBeep(MB_ICONWARNING);
                }
            }
        }
    }

    fn caret(&self) -> (usize, usize) {
        unsafe {
            let (mut a, mut b) = (0u32, 0u32);
            SendMessageW(self.edit, EM_GETSEL, Some(WPARAM(&mut a as *mut u32 as usize)), Some(LPARAM(&mut b as *mut u32 as isize)));
            let line = SendMessageW(self.edit, EM_LINEFROMCHAR, Some(WPARAM(b as usize)), None).0 as usize;
            let start = SendMessageW(self.edit, EM_LINEINDEX, Some(WPARAM(line)), None).0 as usize;
            (line + 1, b as usize - start + 1)
        }
    }

    fn click(&mut self, b: Btn) {
        match b {
            Btn::New => self.new_doc(),
            Btn::Open => self.open_dialog(),
            Btn::Save => {
                self.save(false);
            }
            Btn::SaveAs => {
                self.save(true);
            }
            Btn::Find => self.toggle_find(),
            Btn::Wrap => {
                self.wrap = !self.wrap;
                let dirty = self.dirty;
                self.make_edit();
                self.dirty = dirty;
                appkit::redraw(self.hwnd);
            }
            Btn::Smaller => self.zoom(-1.0),
            Btn::Bigger => self.zoom(1.0),
        }
    }
}

fn get_text(h: HWND) -> String {
    unsafe {
        let n = GetWindowTextLengthW(h);
        let mut buf = vec![0u16; n as usize + 1];
        let got = GetWindowTextW(h, &mut buf);
        String::from_utf16_lossy(&buf[..got as usize])
    }
}

const BTNS: [(Btn, char, &str); 8] = [
    (Btn::New, '\u{E8A5}', "New"),
    (Btn::Open, '\u{E8E5}', "Open"),
    (Btn::Save, '\u{E74E}', "Save"),
    (Btn::SaveAs, '\u{E792}', "Save As"),
    (Btn::Find, '\u{E721}', "Find"),
    (Btn::Wrap, '\u{E751}', "Word Wrap"),
    (Btn::Smaller, '\u{E71F}', "Zoom Out"),
    (Btn::Bigger, '\u{E8A3}', "Zoom In"),
];

impl App for Note {
    fn render(&mut self, s: &mut Surface, w: f32, h: f32) {
        self.w = w;
        self.h = h;
        s.rrect(0.0, 0.0, w, h, 0.0, BG);
        self.hits.clear();
        let mut x = 10.0;
        for (i, (b, g, _)) in BTNS.iter().enumerate() {
            if i == 4 || i == 6 {
                s.line(x + 3.0, 12.0, x + 3.0, BAR - 12.0, LINE, 1.0);
                x += 8.0;
            }
            let on = (*b == Btn::Wrap && self.wrap) || (*b == Btn::Find && self.finding);
            if on {
                s.rrect(x, 7.0, 30.0, 30.0, 7.0, alpha(FG, 0.16));
            }
            appkit::icon_button(s, x, 7.0, 30.0, *g, self.hover == Some(i as u32), true);
            self.hits.add(i as u32, x, 7.0, 30.0, 30.0);
            x += 32.0;
        }
        if !self.finding {
            let t = self.title();
            s.text(&t, x + 10.0, 0.0, w - x - 20.0, BAR, 13.0, 600, alpha(FG, 0.85), Align::R);
        }
        s.line(0.0, BAR - 0.5, w, BAR - 0.5, LINE, 1.0);
        let sh = status_h();
        if sh <= 0.0 {
            return;
        }
        let sy = h - sh;
        s.rrect(0.0, sy, w, sh, 0.0, BG);
        s.line(0.0, sy + 0.5, w, sy + 0.5, LINE, 1.0);
        let (l, c) = self.pos;
        let st = format!("Ln {l}, Col {c}");
        s.text(&st, 14.0, sy, 300.0, sh, 12.0, 400, DIM, Align::L);
        let right = format!("{}    {}    {}%", self.enc.name(), if self.crlf { "CRLF" } else { "LF" }, (self.size / 11.0 * 100.0).round());
        s.text(&right, w - 314.0, sy, 300.0, sh, 12.0, 400, DIM, Align::R);
    }

    fn resized(&mut self, _w: f32, _h: f32) {
        if !self.edit.is_invalid() {
            self.layout();
        }
    }

    fn close(&mut self) -> bool {
        self.confirm_discard()
    }

    fn settings_changed(&mut self, _hwnd: HWND) {
        unsafe {
            let _ = DeleteObject(self.brush.into());
            self.brush = CreateSolidBrush(appkit::colorref(BG));
            let _ = SetWindowTheme(self.edit, if crate::cfg::light() { w!("Explorer") } else { w!("DarkMode_Explorer") }, PCWSTR::null());
        }
        self.apply_font();
        self.layout();
        unsafe {
            let _ = InvalidateRect(Some(self.edit), None, true);
        }
    }

    fn handle(&mut self, hwnd: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match m {
            WM_CTLCOLOREDIT => unsafe {
                let dc = HDC(wp.0 as _);
                SetTextColor(dc, appkit::colorref(FG));
                SetBkColor(dc, appkit::colorref(BG));
                Some(LRESULT(self.brush.0 as isize))
            },
            WM_COMMAND => {
                if (wp.0 >> 16) as u32 == EN_CHANGE && HWND(lp.0 as _) == self.edit && !self.loading && !self.dirty {
                    self.dirty = true;
                    self.refresh_title();
                }
                None
            }
            WM_SETFOCUS => {
                unsafe {
                    let _ = SetFocus(Some(if self.finding { self.find } else { self.edit }));
                }
                Some(LRESULT(0))
            }
            WM_TIMER if wp.0 == TIMER_POS => {
                let p = self.caret();
                if p != self.pos {
                    self.pos = p;
                    unsafe {
                        let k = appkit::k();
                        let r = RECT { left: 0, top: ((self.h - status_h()) * k) as i32, right: (self.w * k) as i32 + 1, bottom: (self.h * k) as i32 + 1 };
                        let _ = InvalidateRect(Some(hwnd), Some(&r), false);
                    }
                }
                Some(LRESULT(0))
            }
            WM_SHORTCUT => {
                let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
                match VIRTUAL_KEY(wp.0 as u16) {
                    VK_N => self.new_doc(),
                    VK_O => self.open_dialog(),
                    VK_S => {
                        self.save(shift);
                    }
                    VK_F => self.toggle_find(),
                    VK_OEM_PLUS | VK_ADD => self.zoom(1.0),
                    VK_OEM_MINUS | VK_SUBTRACT => self.zoom(-1.0),
                    VK_0 => self.zoom(0.0),
                    _ => {}
                }
                Some(LRESULT(0))
            }
            WM_FIND_KEY => {
                match VIRTUAL_KEY(wp.0 as u16) {
                    VK_ESCAPE => {
                        if self.finding {
                            self.toggle_find();
                        }
                    }
                    _ => {
                        if !self.finding {
                            self.toggle_find();
                        } else {
                            self.find_next();
                        }
                    }
                }
                Some(LRESULT(0))
            }
            WM_DROPFILES => {
                let drop = HDROP(wp.0 as _);
                let mut buf = [0u16; 1024];
                let n = unsafe { DragQueryFileW(drop, 0, Some(&mut buf)) };
                unsafe { DragFinish(drop) };
                if n > 0 && self.confirm_discard() {
                    let p = String::from_utf16_lossy(&buf[..n as usize]);
                    self.load(&p);
                }
                Some(LRESULT(0))
            }
            WM_MOUSEMOVE => {
                let (x, y) = appkit::mouse(lp);
                let h = self.hits.at(x, y);
                if h != self.hover {
                    self.hover = h;
                    appkit::redraw(hwnd);
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                let (x, y) = appkit::mouse(lp);
                if let Some(i) = self.hits.at(x, y) {
                    self.click(BTNS[i as usize].0);
                }
                Some(LRESULT(0))
            }
            _ => None,
        }
    }
}

pub fn main(file: Option<String>) {
    appkit::run(Spec { kind: Kind::Notes, title: "Notes".into(), w: 900.0, h: 640.0, min: (420.0, 260.0), resizable: true }, |hwnd| {
        PARENT.with(|p| p.set(hwnd.0 as isize));
        let k = appkit::k();
        let ui_font = unsafe { CreateFontW(-(13.0 * k) as i32, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Segoe UI")) };
        let mut n = Note {
            hwnd,
            edit: HWND::default(),
            find: HWND::default(),
            finding: false,
            path: None,
            dirty: false,
            loading: false,
            wrap: crate::cfg::b("notes_wrap"),
            size: crate::cfg::f("notes_size").clamp(7.0, 40.0),
            font: HFONT::default(),
            ui_font,
            brush: unsafe { CreateSolidBrush(appkit::colorref(BG)) },
            enc: Enc::Utf8,
            crlf: true,
            pos: (1, 1),
            hits: Hits::default(),
            hover: None,
            w: 0.0,
            h: 0.0,
        };
        unsafe {
            DragAcceptFiles(hwnd, true);
            SetTimer(Some(hwnd), TIMER_POS, 250, None);
        }
        n.make_edit();
        if let Some(f) = file {
            n.load(&f);
        } else {
            n.refresh_title();
        }
        Box::new(n)
    });
}
