//! Registry Editor: keys on the left, values on the right. Values can be added, changed, renamed and
//! deleted where this account may write; the rest needs the Windows editor with administrator rights.
use crate::appkit::{self, App, Spec, BG};
use crate::clip;
use crate::ctx;
use crate::gfx::{alpha, Align, Surface, DIM, FG};
use crate::icons::Kind;
use crate::menu::{self, Entry};
use crate::popup;
use crate::ui::{self, Kit, T_BODY, T_SMALL};
use windows::core::{HSTRING, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const ROOTS: [(&str, HKEY); 5] = [
    ("HKEY_CURRENT_USER", HKEY_CURRENT_USER),
    ("HKEY_LOCAL_MACHINE", HKEY_LOCAL_MACHINE),
    ("HKEY_CLASSES_ROOT", HKEY_CLASSES_ROOT),
    ("HKEY_USERS", HKEY_USERS),
    ("HKEY_CURRENT_CONFIG", HKEY_CURRENT_CONFIG),
];
const SHORT: [&str; 5] = ["HKCU", "HKLM", "HKCR", "HKU", "HKCC"];

#[derive(Clone)]
struct Row {
    root: usize,
    path: String,
    name: String,
    depth: usize,
    open: bool,
    kids: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct Value {
    name: String,
    ty: u32,
    data: Vec<u8>,
}

const TREE_W: f32 = 320.0;
const ROW: f32 = 28.0;
const TOP: f32 = 52.0;
const H_GO: u32 = 1;
const H_NEW: u32 = 2;
const H_NATIVE: u32 = 3;
const H_RELOAD: u32 = 4;
const H_TREE: u32 = 1000;
const H_VAL: u32 = 1_000_000;

struct Registry {
    hwnd: HWND,
    kit: Kit,
    rows: Vec<Row>,
    sel: usize,
    vals: Vec<Value>,
    pick: Option<usize>,
    /// the tree scrolls apart from the values
    tree: (f32, f32),
    denied: bool,
}

struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

fn open(root: usize, path: &str, write: bool) -> Result<Key, WIN32_ERROR> {
    let mut k = HKEY::default();
    let e = unsafe { RegOpenKeyExW(ROOTS[root].1, &HSTRING::from(path), None, if write { KEY_READ | KEY_WRITE } else { KEY_READ }, &mut k) };
    if e == ERROR_SUCCESS { Ok(Key(k)) } else { Err(e) }
}

fn has_kids(root: usize, path: &str) -> bool {
    let Ok(k) = open(root, path, false) else { return false };
    let mut n = 0u32;
    unsafe {
        let _ = RegQueryInfoKeyW(k.0, None, None, None, Some(&mut n), None, None, None, None, None, None, None);
    }
    n > 0
}

fn keys(root: usize, path: &str) -> Vec<String> {
    let mut v = Vec::new();
    let Ok(k) = open(root, path, false) else { return v };
    unsafe {
        for i in 0.. {
            let mut b = [0u16; 260];
            let mut n = 260u32;
            if RegEnumKeyExW(k.0, i, Some(PWSTR(b.as_mut_ptr())), &mut n, None, None, None, None) != ERROR_SUCCESS {
                break;
            }
            v.push(String::from_utf16_lossy(&b[..n as usize]));
        }
    }
    v.sort_by_key(|n| n.to_lowercase());
    v
}

fn values(root: usize, path: &str) -> Result<Vec<Value>, WIN32_ERROR> {
    let k = open(root, path, false)?;
    let mut v = Vec::new();
    unsafe {
        let (mut nl, mut dl) = (0u32, 0u32);
        let _ = RegQueryInfoKeyW(k.0, None, None, None, None, None, None, None, Some(&mut nl), Some(&mut dl), None, None);
        let mut nb = vec![0u16; nl as usize + 2];
        let mut db = vec![0u8; dl as usize + 16];
        for i in 0.. {
            let (mut n, mut d, mut ty) = (nb.len() as u32, db.len() as u32, 0u32);
            let e = RegEnumValueW(k.0, i, Some(PWSTR(nb.as_mut_ptr())), &mut n, None, Some(&mut ty), Some(db.as_mut_ptr()), Some(&mut d));
            if e == ERROR_MORE_DATA {
                continue;
            }
            if e != ERROR_SUCCESS {
                break;
            }
            v.push(Value { name: String::from_utf16_lossy(&nb[..n as usize]), ty, data: db[..d as usize].to_vec() });
        }
    }
    v.sort_by_key(|x| x.name.to_lowercase());
    if v.first().map(|x| !x.name.is_empty()).unwrap_or(true) {
        v.insert(0, Value { name: String::new(), ty: 1, data: Vec::new() });
    }
    Ok(v)
}

fn type_name(t: u32) -> &'static str {
    match t {
        0 => "None",
        1 => "String",
        2 => "Expandable string",
        3 => "Binary",
        4 => "Number (32-bit)",
        7 => "List of strings",
        11 => "Number (64-bit)",
        _ => "Other",
    }
}

fn text(b: &[u8]) -> String {
    let w: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    String::from_utf16_lossy(&w)
}

fn number(v: &Value) -> Option<u64> {
    match (v.ty, v.data.len()) {
        (4, 4) => Some(u32::from_le_bytes(v.data[..4].try_into().ok()?) as u64),
        (11, 8) => Some(u64::from_le_bytes(v.data[..8].try_into().ok()?)),
        _ => None,
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02X}")).collect::<Vec<_>>().join(" ")
}

fn shown(v: &Value) -> String {
    match v.ty {
        1 | 2 if v.data.is_empty() && v.name.is_empty() => "(not set)".into(),
        1 | 2 => text(&v.data).trim_end_matches('\0').replace(['\n', '\r'], " "),
        7 => text(&v.data).trim_end_matches('\0').replace('\0', "  |  "),
        _ => match number(v) {
            Some(n) => format!("{n}  (0x{n:X})"),
            None if v.data.is_empty() => "(empty)".into(),
            None => hex(&v.data[..v.data.len().min(64)]),
        },
    }
}

/// Text for the edit box; None when this value cannot be edited as text without a loss
fn editable(v: &Value) -> Option<String> {
    match v.ty {
        1 | 2 => {
            let t = text(&v.data).trim_end_matches('\0').to_string();
            (!t.contains(['\n', '\r', '\0'])).then_some(t)
        }
        7 => {
            let t = text(&v.data).trim_end_matches('\0').to_string();
            (!t.contains(['|', '\n', '\r'])).then(|| t.replace('\0', "|"))
        }
        4 | 11 => number(v).map(|n| n.to_string()),
        3 | 0 if v.data.len() <= 512 => Some(hex(&v.data)),
        _ => None,
    }
}

fn wide(t: &str) -> Vec<u8> {
    t.encode_utf16().chain(std::iter::once(0)).flat_map(|c| c.to_le_bytes()).collect()
}

/// Typed text back to stored bytes
fn parse(ty: u32, t: &str) -> Option<Vec<u8>> {
    let num = |t: &str| {
        let t = t.trim();
        match t.strip_prefix("0x").or(t.strip_prefix("0X")) {
            Some(h) => u64::from_str_radix(h, 16).ok(),
            None => t.parse::<u64>().ok(),
        }
    };
    Some(match ty {
        1 | 2 => wide(t),
        7 => {
            let mut b: Vec<u8> = t.split('|').filter(|x| !x.is_empty()).flat_map(wide).collect();
            b.extend([0, 0]);
            b
        }
        4 => u32::try_from(num(t)?).ok()?.to_le_bytes().to_vec(),
        11 => num(t)?.to_le_bytes().to_vec(),
        _ => {
            let h: String = t.chars().filter(|c| !c.is_whitespace() && *c != ',').collect();
            if h.len() % 2 != 0 || !h.is_ascii() {
                return None;
            }
            (0..h.len() / 2).map(|i| u8::from_str_radix(&h[i * 2..i * 2 + 2], 16).ok()).collect::<Option<_>>()?
        }
    })
}

impl Registry {
    fn row(&self) -> Row {
        self.rows[self.sel.min(self.rows.len() - 1)].clone()
    }

    fn full(&self, r: &Row) -> String {
        if r.path.is_empty() { ROOTS[r.root].0.into() } else { format!("{}\\{}", ROOTS[r.root].0, r.path) }
    }

    fn expand(&mut self, i: usize) {
        let r = self.rows[i].clone();
        if r.open {
            return;
        }
        let kids: Vec<Row> = keys(r.root, &r.path)
            .into_iter()
            .map(|n| {
                let path = if r.path.is_empty() { n.clone() } else { format!("{}\\{n}", r.path) };
                // asked again when the row is first drawn: a key can have thousands of children
                Row { root: r.root, path, name: n, depth: r.depth + 1, open: false, kids: true }
            })
            .collect();
        self.rows[i].open = !kids.is_empty();
        self.rows[i].kids = !kids.is_empty();
        if self.sel > i {
            self.sel += kids.len();
        }
        self.rows.splice(i + 1..i + 1, kids);
    }

    fn collapse(&mut self, i: usize) {
        let d = self.rows[i].depth;
        let end = (i + 1..self.rows.len()).find(|j| self.rows[*j].depth <= d).unwrap_or(self.rows.len());
        self.rows.drain(i + 1..end);
        self.rows[i].open = false;
        if self.sel > i && self.sel < end {
            self.select(i);
        } else if self.sel >= end {
            self.sel -= end - i - 1;
        }
    }

    fn select(&mut self, i: usize) {
        self.sel = i;
        self.pick = None;
        self.kit.scroll = 0.0;
        self.kit.scroll_to = 0.0;
        self.reload();
    }

    fn reload(&mut self) {
        let r = self.row();
        let v = values(r.root, &r.path);
        self.denied = v.is_err();
        self.vals = v.unwrap_or_default();
        appkit::redraw(self.hwnd);
    }

    /// Open the tree down to a key
    fn go(&mut self, p: &str) -> bool {
        let p = p.trim().trim_matches('"').trim_start_matches("Computer\\").trim_matches('\\');
        let (a, rest) = p.split_once('\\').unwrap_or((p, ""));
        let Some(root) = (0..5).find(|i| a.eq_ignore_ascii_case(ROOTS[*i].0) || a.eq_ignore_ascii_case(SHORT[*i])) else { return false };
        let Some(mut i) = self.rows.iter().position(|r| r.depth == 0 && r.root == root) else { return false };
        for part in rest.split('\\').filter(|x| !x.is_empty()) {
            self.expand(i);
            let d = self.rows[i].depth;
            match (i + 1..self.rows.len()).take_while(|j| self.rows[*j].depth > d).find(|j| self.rows[*j].depth == d + 1 && self.rows[*j].name.eq_ignore_ascii_case(part)) {
                Some(j) => i = j,
                None => return false,
            }
        }
        self.select(i);
        self.tree.1 = (i as f32 * ROW - 200.0).max(0.0);
        ctx::animate();
        true
    }

    fn fail(&self, e: WIN32_ERROR) {
        appkit::warn(self.hwnd, &if e == ERROR_ACCESS_DENIED { "This key can only be changed with administrator rights. Use \"Windows Editor\" in the toolbar for it.".to_string() } else { format!("Windows could not make this change. {}", windows::core::Error::from(e.to_hresult()).message()) });
    }

    fn write(&mut self, v: &Value) -> bool {
        let r = self.row();
        let e = match open(r.root, &r.path, true) {
            Ok(k) => unsafe { RegSetValueExW(k.0, &HSTRING::from(v.name.as_str()), None, REG_VALUE_TYPE(v.ty), Some(&v.data)) },
            Err(e) => e,
        };
        if e != ERROR_SUCCESS {
            self.fail(e);
        }
        self.reload();
        e == ERROR_SUCCESS
    }

    fn edit(&mut self, i: usize) {
        let Some(v) = self.vals.get(i).cloned() else { return };
        let Some(old) = editable(&v) else {
            appkit::warn(self.hwnd, "This value cannot be shown in one line. Use \"Windows Editor\" in the toolbar to change it.");
            return;
        };
        let name = if v.name.is_empty() { "(Default)" } else { &v.name };
        let hint = match v.ty {
            7 => " (separate the lines with |)",
            4 | 11 => " (a number, or 0x for hexadecimal)",
            0 | 3 => " (pairs of hexadecimal digits)",
            _ => "",
        };
        let Some(t) = popup::prompt(Some(self.hwnd), &format!("{name}{hint}"), &old, "Save") else { return };
        match parse(v.ty, &t) {
            _ if t == old && !(v.data.is_empty() && v.ty == 1) => {}
            Some(d) => drop(self.write(&Value { data: d, ..v })),
            None => appkit::warn(self.hwnd, "This is not valid for this type of value. Nothing was changed."),
        }
    }

    fn new_value(&mut self, ty: u32) {
        let Some(n) = popup::prompt(Some(self.hwnd), "Name of the new value", "", "Next").filter(|n| !n.trim().is_empty()) else { return };
        if self.vals.iter().any(|v| v.name.eq_ignore_ascii_case(&n)) {
            appkit::warn(self.hwnd, "A value with this name already exists.");
            return;
        }
        let data = parse(ty, if matches!(ty, 4 | 11) { "0" } else { "" }).unwrap_or_default();
        if self.write(&Value { name: n.clone(), ty, data }) {
            if let Some(i) = self.vals.iter().position(|v| v.name == n) {
                self.pick = Some(i);
                self.edit(i);
            }
        }
    }

    fn new_key(&mut self) {
        let Some(n) = popup::prompt(Some(self.hwnd), "Name of the new key", "", "Create").filter(|n| !n.trim().is_empty() && !n.contains('\\')) else { return };
        let r = self.row();
        let e = match open(r.root, &r.path, true) {
            Ok(k) => unsafe {
                let mut out = HKEY::default();
                let e = RegCreateKeyW(k.0, &HSTRING::from(n.as_str()), &mut out);
                let _ = RegCloseKey(out);
                e
            },
            Err(x) => x,
        };
        if e != ERROR_SUCCESS {
            return self.fail(e);
        }
        let i = self.sel;
        if self.rows[i].open {
            self.collapse(i);
        }
        self.go(&format!("{}\\{n}", self.full(&r)));
    }

    fn delete_key(&mut self) {
        let r = self.row();
        if r.path.is_empty() {
            return;
        }
        if !appkit::ask(self.hwnd, &format!("Delete the key {} with everything in it? This cannot be undone and can stop programs or Windows from working.", self.full(&r))) {
            return;
        }
        let e = unsafe { RegDeleteTreeW(ROOTS[r.root].1, &HSTRING::from(r.path.as_str())) };
        if e != ERROR_SUCCESS {
            return self.fail(e);
        }
        let i = self.sel;
        let up = (0..i).rev().find(|j| self.rows[*j].depth < r.depth).unwrap_or(0);
        self.collapse(i);
        self.rows.remove(i);
        self.select(up);
    }

    fn delete_value(&mut self, i: usize) {
        let Some(v) = self.vals.get(i).cloned() else { return };
        if !appkit::ask(self.hwnd, &format!("Delete the value {}? This cannot be undone.", if v.name.is_empty() { "(Default)" } else { &v.name })) {
            return;
        }
        let r = self.row();
        let e = match open(r.root, &r.path, true) {
            Ok(k) => unsafe { RegDeleteValueW(k.0, &HSTRING::from(v.name.as_str())) },
            Err(e) => e,
        };
        if e != ERROR_SUCCESS {
            self.fail(e);
        }
        self.pick = None;
        self.reload();
    }

    fn rename(&mut self, i: usize) {
        let Some(v) = self.vals.get(i).filter(|v| !v.name.is_empty()).cloned() else { return };
        let Some(n) = popup::prompt(Some(self.hwnd), "New name", &v.name, "Rename").filter(|n| !n.is_empty() && *n != v.name) else { return };
        if !n.eq_ignore_ascii_case(&v.name) && self.vals.iter().any(|x| x.name.eq_ignore_ascii_case(&n)) {
            appkit::warn(self.hwnd, "A value with this name already exists.");
            return;
        }
        let r = self.row();
        // only the upper or lower case changes: the old name has to go first
        let same = n.eq_ignore_ascii_case(&v.name);
        let drop_old = || match open(r.root, &r.path, true) {
            Ok(k) => unsafe { RegDeleteValueW(k.0, &HSTRING::from(v.name.as_str())) },
            Err(e) => e,
        };
        if same {
            let e = drop_old();
            if e != ERROR_SUCCESS {
                return self.fail(e);
            }
        }
        if self.write(&Value { name: n, ..v.clone() }) && !same {
            let _ = drop_old();
        }
        self.reload();
    }

    fn cursor() -> (i32, i32) {
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
        }
        (p.x, p.y)
    }

    fn new_menu(&mut self) {
        let p = Self::cursor();
        match menu::show(&[Entry::Item(1, "Key\u{2026}"), Entry::Sep, Entry::Item(2, "String\u{2026}"), Entry::Item(3, "Number (32-bit)\u{2026}"), Entry::Item(4, "Number (64-bit)\u{2026}"), Entry::Item(5, "Expandable String\u{2026}"), Entry::Item(6, "List of Strings\u{2026}"), Entry::Item(7, "Binary\u{2026}")], p.0, p.1, false) {
            1 => self.new_key(),
            n @ 2..=7 => self.new_value([1, 4, 11, 2, 7, 3][n - 2]),
            _ => {}
        }
    }
}

impl App for Registry {
    fn render(&mut self, s: &mut Surface, w: f32, h: f32) {
        self.kit.hits.clear();
        s.rrect(0.0, 0.0, w, h, 0.0, BG);
        // toolbar
        let r = self.row();
        let full = self.full(&r);
        let hov = self.kit.hover;
        let left = TREE_W + 12.0;
        let bw = w - left - 14.0 - 128.0 - 84.0 - 40.0 - 8.0;
        s.rrect(left, 11.0, bw, 30.0, 15.0, alpha(FG, 0.07 + 0.05 * self.kit.fade(H_GO)));
        s.text(&full, left + 14.0, 10.0, bw - 28.0, 32.0, 13.0, 400, FG, Align::L);
        self.kit.hits.add(H_GO, left, 10.0, bw, 32.0);
        let mut x = left + bw + 8.0;
        appkit::icon_button(s, x, 10.0, 32.0, '\u{E72C}', hov == Some(H_RELOAD), true);
        self.kit.hits.add(H_RELOAD, x, 10.0, 32.0, 32.0);
        x += 40.0;
        appkit::button(s, x, 10.0, 76.0, 32.0, "New", hov == Some(H_NEW), true, !self.denied);
        self.kit.hits.add(H_NEW, x, 10.0, 76.0, 32.0);
        x += 84.0;
        appkit::button(s, x, 10.0, 128.0, 32.0, "Windows Editor", hov == Some(H_NATIVE), false, true);
        self.kit.hits.add(H_NATIVE, x, 10.0, 128.0, 32.0);
        // tree
        let th = h - TOP;
        ui::side(s, TREE_W, h);
        s.clip(0.0, TOP, TREE_W, th);
        let max = (self.rows.len() as f32 * ROW + 16.0 - th).max(0.0);
        self.tree.1 = self.tree.1.clamp(0.0, max);
        let from = (self.tree.0 / ROW).floor().max(0.0) as usize;
        for i in from..self.rows.len() {
            let y = TOP + 4.0 - self.tree.0 + i as f32 * ROW;
            if y > h {
                break;
            }
            if self.rows[i].kids && !self.rows[i].open {
                self.rows[i].kids = has_kids(self.rows[i].root, &self.rows[i].path);
            }
            let r = &self.rows[i];
            let id = H_TREE + i as u32;
            let x = 8.0 + r.depth as f32 * 16.0;
            let (mut ink, mut dim) = (FG, DIM);
            if i == self.sel {
                ink = ui::selected(s, 8.0, y + 1.0, TREE_W - 16.0, ROW - 2.0);
                dim = ink;
            } else {
                ui::hover_row(s, 6.0, y + 1.0, TREE_W - 12.0, ROW - 2.0, self.kit.fade(id));
            }
            if r.kids {
                s.glyph(if r.open { '\u{E70D}' } else { '\u{E76C}' }, x + 2.0, y, 18.0, ROW, 8.5, dim);
            }
            s.glyph(if r.depth == 0 { '\u{E7F8}' } else { '\u{E8B7}' }, x + 18.0, y, 20.0, ROW, 13.0, if i == self.sel { ink } else if r.depth == 0 { ui::BLUE } else { crate::gfx::rgb(0xffc83d) });
            s.text(&r.name, x + 42.0, y, TREE_W - x - 54.0, ROW, 12.5, if r.depth == 0 { 500 } else { 400 }, ink, Align::L);
            self.kit.hits.add(id, 0.0, y.max(TOP), TREE_W, ROW);
        }
        s.unclip();
        if max > 0.0 {
            let t = th * th / (max + th);
            s.rrect(TREE_W - 8.0, TOP + 2.0 + (th - t - 4.0) * self.tree.0 / max, 4.0, t.max(24.0), 2.0, alpha(FG, 0.2));
        }
        // values
        let x = TREE_W + 12.0;
        let cw = w - x - 14.0;
        let (nw, tw) = (cw * 0.32, 130.0);
        s.text("Name", x + 38.0, TOP + 6.0, nw, 24.0, T_SMALL, 600, DIM, Align::L);
        s.text("Type", x + nw + 14.0, TOP + 6.0, tw, 24.0, T_SMALL, 600, DIM, Align::L);
        s.text("Data", x + nw + tw + 20.0, TOP + 6.0, 200.0, 24.0, T_SMALL, 600, DIM, Align::L);
        let ly = TOP + 34.0;
        self.kit.view_h = h - ly - 8.0;
        s.clip(x, ly, cw, self.kit.view_h);
        if self.denied {
            s.glyph('\u{E72E}', x, ly + 60.0, cw, 50.0, 34.0, alpha(DIM, 0.6));
            s.text("Windows does not allow this account to read this key.", x, ly + 120.0, cw, 24.0, T_BODY, 500, DIM, Align::C);
        }
        for (i, v) in self.vals.iter().enumerate() {
            let y = ly - self.kit.scroll + i as f32 * 32.0;
            if y > h || y + 32.0 < ly {
                continue;
            }
            let id = H_VAL + i as u32;
            let (mut ink, mut dim) = (FG, DIM);
            if self.pick == Some(i) {
                ink = ui::selected(s, x, y + 1.0, cw, 30.0);
                dim = ink;
            } else {
                if i % 2 == 1 {
                    s.rrect(x, y + 1.0, cw, 30.0, 7.0, alpha(FG, 0.03));
                }
                ui::hover_row(s, x, y + 1.0, cw, 30.0, self.kit.fade(id));
            }
            let str = matches!(v.ty, 1 | 2 | 7);
            s.glyph(if str { '\u{E8D2}' } else { '\u{E8EF}' }, x + 8.0, y, 24.0, 32.0, 13.0, if str { ui::ORANGE } else { ui::TEAL });
            s.text(if v.name.is_empty() { "(Default)" } else { &v.name }, x + 38.0, y, nw - 30.0, 32.0, 12.5, 400, ink, Align::L);
            s.text(type_name(v.ty), x + nw + 14.0, y, tw, 32.0, 12.0, 400, dim, Align::L);
            let t: String = shown(v).chars().take(240).collect();
            s.text(&t, x + nw + tw + 20.0, y, cw - nw - tw - 30.0, 32.0, 12.5, 400, ink, Align::L);
            self.kit.hits.add(id, x, y.max(ly), cw, 32.0);
        }
        s.unclip();
        self.kit.content_h = self.vals.len() as f32 * 32.0;
        self.kit.scrollbar(s, w - 9.0, ly, self.kit.view_h);
    }

    fn tick(&mut self) -> bool {
        let m = ui::approach(&mut self.tree.0, self.tree.1, 16.0, 1.0 / 60.0);
        self.kit.tick() || m
    }

    fn handle(&mut self, hwnd: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        if m == WM_MOUSEWHEEL && self.kit.mouse.0 < TREE_W {
            self.tree.1 = (self.tree.1 - ((wp.0 >> 16) & 0xffff) as i16 as f32 / 120.0 * 96.0).max(0.0);
            ctx::animate();
            return Some(LRESULT(0));
        }
        if let Some(r) = self.kit.common(hwnd, m, wp, lp) {
            return Some(r);
        }
        match m {
            WM_LBUTTONUP => {
                match self.kit.clicked(lp) {
                    Some(H_GO) => {
                        let f = self.full(&self.row());
                        if let Some(p) = popup::prompt(Some(hwnd), "Go to key", &f, "Go") {
                            if !self.go(&p) {
                                appkit::warn(hwnd, "This key does not exist.");
                            }
                        }
                    }
                    Some(H_RELOAD) => self.reload(),
                    Some(H_NEW) if !self.denied => self.new_menu(),
                    Some(H_NATIVE) => ui::open_native("regedit.exe"),
                    Some(n) if n >= H_VAL => self.pick = Some((n - H_VAL) as usize),
                    Some(n) if n >= H_TREE => {
                        let i = (n - H_TREE) as usize;
                        let arrow = 8.0 + self.rows[i].depth as f32 * 16.0;
                        let x = appkit::mouse(lp).0;
                        if x >= arrow - 4.0 && x < arrow + 20.0 {
                            if self.rows[i].open { self.collapse(i) } else { self.expand(i) }
                        } else {
                            self.select(i);
                        }
                    }
                    _ => {}
                }
                ctx::animate();
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_LBUTTONDBLCLK => {
                match self.kit.clicked(lp) {
                    Some(n) if n >= H_VAL => self.edit((n - H_VAL) as usize),
                    Some(n) if n >= H_TREE => {
                        let i = (n - H_TREE) as usize;
                        if self.rows[i].open { self.collapse(i) } else { self.expand(i) }
                    }
                    _ => {}
                }
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_RBUTTONUP => {
                let p = Self::cursor();
                match self.kit.clicked(lp) {
                    Some(n) if n >= H_VAL => {
                        let i = (n - H_VAL) as usize;
                        self.pick = Some(i);
                        let named = !self.vals[i].name.is_empty();
                        let ren = if named { Entry::Item(2, "Rename\u{2026}") } else { Entry::Off("Rename\u{2026}") };
                        match menu::show(&[Entry::Item(1, "Edit\u{2026}"), ren, Entry::Item(3, "Copy Data"), Entry::Sep, Entry::Item(4, "Delete\u{2026}")], p.0, p.1, false) {
                            1 => self.edit(i),
                            2 => self.rename(i),
                            3 => clip::set_text(hwnd, &editable(&self.vals[i]).unwrap_or_else(|| shown(&self.vals[i]))),
                            4 => self.delete_value(i),
                            _ => {}
                        }
                    }
                    Some(n) if n >= H_TREE => {
                        let i = (n - H_TREE) as usize;
                        self.select(i);
                        let del = if self.rows[i].path.is_empty() { Entry::Off("Delete Key\u{2026}") } else { Entry::Item(3, "Delete Key\u{2026}") };
                        match menu::show(&[Entry::Item(1, "New Key\u{2026}"), Entry::Item(2, "Copy Key Name"), Entry::Sep, del], p.0, p.1, false) {
                            1 => self.new_key(),
                            2 => clip::set_text(hwnd, &self.full(&self.row())),
                            3 => self.delete_key(),
                            _ => {}
                        }
                    }
                    None if appkit::mouse(lp).0 > TREE_W && !self.denied => self.new_menu(),
                    _ => {}
                }
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_KEYDOWN => {
                let i = self.sel;
                match VIRTUAL_KEY(wp.0 as u16) {
                    VK_UP if i > 0 => self.select(i - 1),
                    VK_DOWN if i + 1 < self.rows.len() => self.select(i + 1),
                    VK_RIGHT => self.expand(i),
                    VK_LEFT if self.rows[i].open => self.collapse(i),
                    VK_LEFT => {
                        let d = self.rows[i].depth;
                        if let Some(j) = (0..i).rev().find(|j| self.rows[*j].depth < d) {
                            self.select(j);
                        }
                    }
                    VK_F5 => self.reload(),
                    VK_RETURN => {
                        if let Some(p) = self.pick {
                            self.edit(p);
                        }
                    }
                    VK_DELETE => {
                        if let Some(p) = self.pick {
                            self.delete_value(p);
                        }
                    }
                    _ => return None,
                }
                let y = self.sel as f32 * ROW;
                let (_, h) = appkit::content_size(hwnd);
                if y < self.tree.1 {
                    self.tree.1 = y;
                } else if y > self.tree.1 + h - TOP - ROW * 2.0 {
                    self.tree.1 = y - (h - TOP) + ROW * 2.0;
                }
                ctx::animate();
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            _ => None,
        }
    }
}

pub fn main(path: Option<String>) {
    appkit::run(Spec { kind: Kind::Registry, title: "Registry Editor".into(), w: 1040.0, h: 680.0, min: (760.0, 420.0), resizable: true }, |hwnd| {
        let rows = (0..5).map(|i| Row { root: i, path: String::new(), name: ROOTS[i].0.into(), depth: 0, open: false, kids: true }).collect();
        let mut r = Registry { hwnd, kit: Kit::default(), rows, sel: 0, vals: Vec::new(), pick: None, tree: (0.0, 0.0), denied: false };
        r.reload();
        if let Some(p) = path {
            r.go(&p);
        }
        Box::new(r)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn round_trip() {
        for (ty, t) in [(1, "hello"), (2, "%PATH%"), (7, "a|b|c"), (4, "255"), (11, "18446744073709551615"), (3, "01 AB FF")] {
            let v = Value { name: "x".into(), ty, data: parse(ty, t).unwrap() };
            assert_eq!(editable(&v).unwrap(), t);
        }
        assert_eq!(parse(4, "0x10"), Some(vec![16, 0, 0, 0]));
        assert_eq!(parse(4, "4294967296"), None);
        assert_eq!(parse(3, "0"), None);
    }
}
