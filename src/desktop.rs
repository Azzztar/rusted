//! Desktop while Rusted is the shell: the wallpaper (Windows wallpaper, an image, a color or a gradient)
//! is drawn once into a bitmap and the window always stays at the bottom. It is also registered as the
//! "shell window" so an Explorer opened later only acts as a file manager.
use crate::cfg;
use crate::ctx;
use crate::gfx::{alpha, Align, Surface, ACCENT};
use crate::menu::{self, Entry};
use windows::core::{s, w, HSTRING};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::UI::WindowsAndMessaging::*;

pub struct Desktop {
    hwnd: HWND,
    bmp: HBITMAP,
    /// the picture before a change, a bitmap for mixing, and when the change began
    old: HBITMAP,
    mix: HBITMAP,
    since: Option<std::time::Instant>,
    size: (i32, i32),
    k: f32,
    items: Vec<Item>,
    sel: Vec<bool>,
    hover: Option<usize>,
    press: Option<(i32, i32, usize)>,
    last: Option<(usize, std::time::Instant)>,
    tile: Option<Surface>,
    /// folder times at the last look, to notice changes
    stamp: Vec<Option<std::time::SystemTime>>,
}

#[derive(Clone)]
struct Item {
    name: String,
    path: String,
    /// special folders cannot be renamed or deleted
    fixed: bool,
}

const BIN: &str = "::{645FF040-5081-101B-9F08-00AA002F954E}";
const TW: f32 = 98.0;
const TH: f32 = 102.0;

impl Desktop {
    pub fn new(hwnd: HWND) -> Self {
        let mut d = Desktop { hwnd, bmp: HBITMAP::default(), old: HBITMAP::default(), mix: HBITMAP::default(), since: None, size: (0, 0), k: ctx::scale(), items: Vec::new(), sel: Vec::new(), hover: None, press: None, last: None, tile: None, stamp: Vec::new() };
        d.load();
        d.scan();
        unsafe { windows::Win32::UI::Shell::DragAcceptFiles(hwnd, true) };
        // only the shell itself may own the desktop
        if !ctx::shell() {
            return d;
        }
        unsafe {
            if let Ok(u) = GetModuleHandleW(w!("user32.dll")) {
                if let Some(f) = GetProcAddress(u, s!("SetShellWindow")) {
                    let f: extern "system" fn(HWND) -> windows::core::BOOL = std::mem::transmute(f);
                    let _ = f(hwnd);
                }
            }
        }
        d
    }

    pub fn place(&mut self) {
        let (mon, _) = ctx::screen();
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_BOTTOM), mon.left, mon.top, mon.right - mon.left, mon.bottom - mon.top, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
    }

    /// Muat ulang wallpaper (dipanggil juga saat wallpaper atau resolusi berubah)
    pub fn load(&mut self) {
        let (mon, _) = ctx::screen();
        let (w, h) = (mon.right - mon.left, mon.bottom - mon.top);
        let pixels = background(w as u32, h as u32);
        unsafe {
            self.settle();
            if !self.bmp.is_invalid() {
                let mut b = BITMAP::default();
                let same = self.size == (w, h) && GetObjectW(self.bmp.into(), std::mem::size_of::<BITMAP>() as i32, Some(&mut b as *mut _ as _)) > 0 && !b.bmBits.is_null() && std::slice::from_raw_parts(b.bmBits as *const u8, (w * h * 4) as usize) == pixels.as_slice();
                if same {
                    return;
                }
                if cfg::anim("anim_wallpaper") && self.size == (w, h) {
                    self.old = self.bmp;
                } else {
                    let _ = DeleteObject(self.bmp.into());
                }
                self.bmp = HBITMAP::default();
            }
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            if let Ok(b) = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0) {
                let dst = std::slice::from_raw_parts_mut(bits as *mut u8, (w * h * 4) as usize);
                if pixels.len() == dst.len() {
                    dst.copy_from_slice(&pixels);
                }
                self.bmp = b;
                self.size = (w, h);
            }
            if !self.old.is_invalid() && !self.bmp.is_invalid() {
                if let Ok(b) = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0) {
                    self.mix = b;
                    self.since = Some(std::time::Instant::now());
                    ctx::animate();
                }
            }
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
        if self.k != ctx::scale() {
            self.k = ctx::scale();
            self.tile = None;
        }
    }

    /// The change of the background is over
    fn settle(&mut self) {
        self.since = None;
        for b in [&mut self.old, &mut self.mix] {
            if !b.is_invalid() {
                unsafe {
                    let _ = DeleteObject((*b).into());
                }
                *b = HBITMAP::default();
            }
        }
    }

    pub fn tick(&mut self) -> bool {
        let Some(t) = self.since else { return false };
        if t.elapsed().as_secs_f32() >= cfg::dur(0.7) {
            self.settle();
        }
        self.redraw();
        self.since.is_some()
    }

    fn folder() -> std::path::PathBuf {
        use windows::Win32::UI::Shell::*;
        unsafe {
            SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None)
                .ok()
                .and_then(|p| {
                    let s = p.to_string().ok();
                    CoTaskMemFree(Some(p.0 as _));
                    s
                })
                .map(Into::into)
                .unwrap_or_else(|| std::path::Path::new(&std::env::var("USERPROFILE").unwrap_or_default()).join("Desktop"))
        }
    }

    fn folders() -> [std::path::PathBuf; 2] {
        [Self::folder(), std::path::Path::new(&std::env::var("PUBLIC").unwrap_or_else(|_| "C:\\Users\\Public".into())).join("Desktop")]
    }

    /// Read the desktop folders again
    fn scan(&mut self) {
        use std::os::windows::fs::MetadataExt;
        self.stamp = Self::folders().iter().map(|f| std::fs::metadata(f).and_then(|m| m.modified()).ok()).collect();
        let mut v = Vec::new();
        if cfg::b("desktop_icons") {
            for f in Self::folders() {
                for e in std::fs::read_dir(f).into_iter().flatten().flatten() {
                    let hide = e.metadata().map(|m| m.file_attributes() & 6 != 0).unwrap_or(false);
                    let full = e.file_name().to_string_lossy().to_string();
                    if hide || full.eq_ignore_ascii_case("desktop.ini") {
                        continue;
                    }
                    let short = [".lnk", ".url"].iter().any(|x| full.to_lowercase().ends_with(x));
                    v.push(Item { name: if short { full[..full.len() - 4].to_string() } else { full }, path: e.path().to_string_lossy().to_string(), fixed: false });
                }
            }
            v.sort_by_key(|i| i.name.to_lowercase());
            v.insert(0, Item { name: "Recycle Bin".into(), path: BIN.into(), fixed: true });
        }
        let was: Vec<String> = self.items.iter().zip(&self.sel).filter(|s| *s.1).map(|i| i.0.path.clone()).collect();
        self.sel = v.iter().map(|i| was.contains(&i.path)).collect();
        self.items = v;
        self.hover = None;
        self.press = None;
        self.redraw();
    }

    /// Called now and then: look for new or removed files
    pub fn poll(&mut self) {
        let s: Vec<_> = Self::folders().iter().map(|f| std::fs::metadata(f).and_then(|m| m.modified()).ok()).collect();
        if s != self.stamp {
            self.scan();
        }
    }

    pub fn settings_changed(&mut self) {
        self.scan();
    }

    pub fn redraw(&self) {
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    fn touch(&self, i: usize) {
        let r = self.rect(i);
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), Some(&r), false);
        }
    }

    fn only(&mut self, i: Option<usize>) {
        for j in 0..self.sel.len() {
            let on = Some(j) == i;
            if self.sel[j] != on {
                self.sel[j] = on;
                self.touch(j);
            }
        }
    }

    fn pt(l: LPARAM) -> (i32, i32) {
        ((l.0 & 0xffff) as i16 as i32, ((l.0 >> 16) & 0xffff) as i16 as i32)
    }

    /// Columns from the right edge, top to bottom, clear of the menu bar and the Dock
    fn rect(&self, i: usize) -> RECT {
        let k = self.k;
        let side = cfg::s("dock_position");
        let dock = |s: &str| if side == s { 96.0 } else { 14.0 };
        let top = ((crate::bar::space() + 14.0) * k) as i32;
        let (w, h) = ((TW * k) as i32, (TH * k) as i32);
        let gap = (6.0 * k) as i32;
        let rows = ((self.size.1 - top - (dock("bottom") * k) as i32) / (h + gap)).max(1) as usize;
        let x = self.size.0 - (dock("right") * k) as i32 - w - (i / rows) as i32 * (w + gap);
        let y = top + (i % rows) as i32 * (h + gap);
        RECT { left: x, top: y, right: x + w, bottom: y + h }
    }

    fn at(&self, x: i32, y: i32) -> Option<usize> {
        (0..self.items.len()).find(|i| {
            let r = self.rect(*i);
            x >= r.left && x < r.right && y >= r.top && y < r.bottom
        })
    }

    fn paint(&mut self) {
        unsafe {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(self.hwnd, &mut ps);
            let mem = CreateCompatibleDC(Some(dc));
            let old = SelectObject(mem, if self.since.is_some() { self.mix } else { self.bmp }.into());
            if let Some(t) = self.since {
                let a = crate::gfx::ease_out(t.elapsed().as_secs_f32() / cfg::dur(0.7).max(0.001));
                let two = CreateCompatibleDC(Some(dc));
                let was = SelectObject(two, self.old.into());
                let (w, h) = self.size;
                let _ = BitBlt(mem, 0, 0, w, h, Some(two), 0, 0, SRCCOPY);
                SelectObject(two, self.bmp.into());
                let _ = AlphaBlend(mem, 0, 0, w, h, two, 0, 0, w, h, BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: (a * 255.0) as u8, AlphaFormat: 0 });
                SelectObject(two, was);
                let _ = DeleteDC(two);
            }
            if self.tile.is_none() && !self.items.is_empty() {
                self.tile = Surface::new(self.k).ok();
            }
            if let Some(mut s) = self.tile.take() {
                for i in 0..self.items.len() {
                    let r = self.rect(i);
                    let mut x = RECT::default();
                    if !IntersectRect(&mut x, &r, &ps.rcPaint).as_bool() {
                        continue;
                    }
                    let (w, h) = (r.right - r.left, r.bottom - r.top);
                    if s.begin_over(w, h, mem, r.left, r.top).is_err() {
                        continue;
                    }
                    self.tile(&mut s, i);
                    s.blit_at(dc, r.left, r.top, w, h);
                    ExcludeClipRect(dc, r.left, r.top, r.right, r.bottom);
                }
                self.tile = Some(s);
            }
            let _ = BitBlt(dc, 0, 0, self.size.0, self.size.1, Some(mem), 0, 0, SRCCOPY);
            SelectObject(mem, old);
            let _ = DeleteDC(mem);
            let _ = EndPaint(self.hwnd, &ps);
        }
    }

    fn tile(&self, s: &mut Surface, i: usize) {
        let it = &self.items[i];
        let white = (1.0, 1.0, 1.0, 1.0);
        s.raw = true;
        if self.sel[i] {
            s.rrect(14.0, 2.0, TW - 28.0, 66.0, 12.0, (1.0, 1.0, 1.0, 0.2));
            s.rrect_line(14.5, 2.5, TW - 29.0, 65.0, 11.5, (1.0, 1.0, 1.0, 0.25), 1.0);
        } else if self.hover == Some(i) {
            s.rrect(14.0, 2.0, TW - 28.0, 66.0, 12.0, (1.0, 1.0, 1.0, 0.1));
        }
        let size = 52.0;
        let key = format!("s|{}", it.path);
        let key = if crate::foto::is_image(std::path::Path::new(&it.path)) { format!("t:{key}") } else { key };
        match ctx::icon(&key, &it.path, 96) {
            Some(px) => {
                let z = size / px.w.max(px.h) as f32;
                let (w, h) = (px.w as f32 * z, px.h as f32 * z);
                s.image(&key, &px, (TW - w) / 2.0, 9.0 + (size - h) / 2.0, w, h);
            }
            None => crate::gfx::placeholder(s, &it.name, (TW - size) / 2.0, 9.0, size),
        }
        // the name on up to two lines
        let mut a = if it.path.to_lowercase().ends_with(".lnk") { crate::wins::short(&it.name).to_string() } else { it.name.clone() };
        let mut b = String::new();
        if s.measure(&a, 12.0, 600) > TW - 10.0 {
            let n = a.chars().count();
            let mut cut = n;
            while cut > 1 && s.measure(&a.chars().take(cut).collect::<String>(), 12.0, 600) > TW - 10.0 {
                cut -= 1;
            }
            let head: String = a.chars().take(cut).collect();
            let brk = head.rfind([' ', '-', '_']).map(|p| p + 1).filter(|p| *p > head.len() / 3).unwrap_or(head.len());
            b = a[brk..].trim().to_string();
            a = a[..brk].trim().to_string();
        }
        let lines = if b.is_empty() { vec![a] } else { vec![a, b] };
        if self.sel[i] {
            let w = lines.iter().map(|l| s.measure(l, 12.0, 600)).fold(0.0, f32::max).min(TW - 10.0) + 10.0;
            s.rrect((TW - w) / 2.0, 70.0, w, lines.len() as f32 * 15.0 + 2.0, 5.0, ACCENT);
        }
        for (n, l) in lines.iter().enumerate() {
            let y = 71.0 + n as f32 * 15.0;
            if !self.sel[i] {
                for (dx, dy, o) in [(0.0, 1.0, 0.7), (1.0, 0.5, 0.35), (-1.0, 0.5, 0.35)] {
                    s.text(l, 3.0 + dx, y + dy, TW - 6.0, 15.0, 12.0, 600, (0.0, 0.0, 0.0, o), Align::C);
                }
            }
            s.text(l, 3.0, y, TW - 6.0, 15.0, 12.0, 600, white, Align::C);
        }
        s.raw = false;
        let _ = alpha;
    }

    fn open(&self, i: usize) {
        let Some(it) = self.items.get(i) else { return };
        if it.path == BIN {
            ctx::open_args("rusted:files", "recyclebin");
        } else if std::path::Path::new(&it.path).is_dir() {
            ctx::open_args("rusted:files", &it.path);
        } else {
            crate::berkas::open_path(std::path::Path::new(&it.path));
        }
    }

    fn chosen(&self) -> Vec<String> {
        self.items.iter().zip(&self.sel).filter(|(i, s)| **s && !i.fixed).map(|(i, _)| i.path.clone()).collect()
    }

    /// Drag a file from the desktop into another window
    fn drag(&mut self, i: usize) {
        use windows::Win32::UI::Shell::*;
        let Some(it) = self.items.get(i).filter(|i| !i.fixed).cloned() else { return };
        unsafe {
            let _ = windows::Win32::System::Ole::OleInitialize(None);
            let Ok(item): windows::core::Result<IShellItem> = SHCreateItemFromParsingName(&HSTRING::from(it.path.as_str()), None) else { return };
            let Ok(data) = item.BindToHandler::<_, IDataObject>(None, &BHID_DataObject) else { return };
            use windows::Win32::System::Ole::{DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE};
            let _ = SHDoDragDrop(Some(self.hwnd), &data, None, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK);
        }
        self.scan();
    }

    fn item_menu(&mut self, i: usize, p: POINT) {
        if !self.sel[i] {
            self.only(Some(i));
        }
        let it = self.items[i].clone();
        if it.fixed {
            match menu::show(&[Entry::Item(1, "Open"), Entry::Sep, Entry::Item(2, "Empty Recycle Bin\u{2026}")], p.x, p.y, false) {
                1 => self.open(i),
                2 => crate::trash::empty(None),
                _ => {}
            }
            return;
        }
        let files = self.chosen();
        let one = files.len() == 1;
        let mut e = vec![Entry::Item(1, "Open")];
        if one {
            e.push(Entry::Item(2, "Open With\u{2026}"));
        }
        e.extend([Entry::Sep, Entry::Item(3, "Copy"), Entry::Item(4, "Cut"), Entry::Sep]);
        if one {
            e.push(Entry::Item(5, "Rename\u{2026}"));
        }
        e.push(Entry::Item(6, "Move to Recycle Bin"));
        if one {
            e.extend([Entry::Sep, Entry::Item(7, "Show in Files"), Entry::Item(8, "Properties")]);
        }
        match menu::show(&e, p.x, p.y, false) {
            1 => (0..self.items.len()).filter(|j| self.sel[*j]).for_each(|j| self.open(j)),
            2 => crate::appkit::shell_open(&it.path, true),
            3 => crate::clip::set_files(self.hwnd, &files, false),
            4 => crate::clip::set_files(self.hwnd, &files, true),
            5 => {
                let old = std::path::PathBuf::from(&it.path);
                let ext = old.extension().map(|e| format!(".{}", e.to_string_lossy())).filter(|e| !it.name.ends_with(e.as_str())).unwrap_or_default();
                if let Some(n) = crate::popup::prompt(None, "Rename", &it.name, "Rename").map(|n| n.trim().to_string()).filter(|n| !n.is_empty() && *n != it.name) {
                    let to = old.with_file_name(format!("{n}{ext}"));
                    crate::fileops::rename(self.hwnd, &it.path, &to.to_string_lossy());
                }
            }
            6 => {
                crate::fileops::recycle(self.hwnd, &files);
            }
            7 => ctx::open_args("rusted:files", &it.path),
            8 => crate::appkit::properties(&it.path),
            _ => {}
        }
        self.scan();
    }

    fn menu(&mut self, p: POINT) {
        let paste = crate::clip::get_files(self.hwnd).map(|f| !f.0.is_empty()).unwrap_or(false);
        let mut e = vec![Entry::Item(6, "New Folder"), Entry::Item(7, "New Text Document")];
        if paste {
            e.push(Entry::Item(8, "Paste"));
        }
        e.extend([
            Entry::Sep,
            Entry::Item(9, "Refresh"),
            Entry::Item(10, if cfg::b("desktop_icons") { "Hide Icons" } else { "Show Icons" }),
            Entry::Sep,
            Entry::Item(1, "Change Desktop Background\u{2026}"),
            Entry::Item(5, "Rusted Settings\u{2026}"),
            Entry::Item(2, "Display Settings"),
            Entry::Sep,
            Entry::Item(3, "Open Terminal"),
            Entry::Item(4, "Open Files"),
        ]);
        let dir = Self::folder();
        let free = |base: &str, ext: &str| (1..).map(|n| dir.join(if n == 1 { format!("{base}{ext}") } else { format!("{base} ({n}){ext}") })).find(|p| !p.exists());
        match menu::show(&e, p.x, p.y, false) {
            1 => ctx::open_args("rusted:settings", "desktop"),
            5 => ctx::open("rusted:settings"),
            2 => ctx::open_args("rusted:system", "ms-settings:display"),
            3 => ctx::open_args("rusted:terminal", &dir.to_string_lossy()),
            4 => ctx::post(ctx::msg_hwnd(), ctx::WM_WIN_E),
            6 => {
                let _ = free("New Folder", "").map(std::fs::create_dir);
            }
            7 => {
                let _ = free("New Text Document", ".txt").map(|p| std::fs::write(p, b""));
            }
            8 => {
                if let Some((f, cut)) = crate::clip::get_files(self.hwnd) {
                    let d = dir.to_string_lossy().to_string();
                    if cut {
                        crate::fileops::moveto(self.hwnd, &f, &d);
                    } else {
                        crate::fileops::copy(self.hwnd, &f, &d);
                    }
                }
            }
            10 => {
                cfg::set("desktop_icons", if cfg::b("desktop_icons") { "0" } else { "1" });
                cfg::notify();
            }
            _ => {}
        }
        self.scan();
    }

    pub fn handle(&mut self, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_PAINT => {
                self.paint();
                Some(LRESULT(0))
            }
            WM_ERASEBKGND => Some(LRESULT(1)),
            WM_WINDOWPOSCHANGING => unsafe {
                // selalu di bawah semua jendela
                let wp = &mut *(l.0 as *mut WINDOWPOS);
                wp.hwndInsertAfter = HWND_BOTTOM;
                wp.flags &= !SWP_NOZORDER;
                Some(LRESULT(0))
            },
            WM_SETTINGCHANGE if w.0 as u32 == SPI_SETDESKWALLPAPER.0 => {
                self.load();
                Some(LRESULT(0))
            }
            WM_MOUSEACTIVATE if !ctx::shell() => Some(LRESULT(MA_NOACTIVATE as isize)),
            WM_MOUSEMOVE => {
                let (x, y) = Self::pt(l);
                if let Some((px, py, i)) = self.press {
                    if (x - px).abs() + (y - py).abs() > (8.0 * self.k) as i32 {
                        self.press = None;
                        self.drag(i);
                    }
                    return Some(LRESULT(0));
                }
                let h = self.at(x, y);
                if h != self.hover {
                    for i in [self.hover, h].into_iter().flatten() {
                        self.touch(i);
                    }
                    self.hover = h;
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONDOWN => {
                // give Explorer's desktop the focus, so open menus close and no app stays in front
                if !ctx::shell() {
                    unsafe {
                        let p = GetShellWindow();
                        if !p.is_invalid() {
                            let _ = SetForegroundWindow(p);
                        }
                    }
                }
                let (x, y) = Self::pt(l);
                let i = self.at(x, y);
                let ctrl = w.0 & 8 != 0;
                match i {
                    Some(i) if ctrl => self.sel[i] = !self.sel[i],
                    Some(i) if !self.sel[i] => self.only(Some(i)),
                    Some(_) => {}
                    None => self.only(None),
                }
                if let Some(i) = i {
                    self.touch(i);
                    let twice = self.last.map(|(j, t)| i == j && t.elapsed().as_millis() < unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() } as u128).unwrap_or(false);
                    if twice {
                        self.last = None;
                        self.open(i);
                    } else {
                        self.last = Some((i, std::time::Instant::now()));
                        self.press = Some((x, y, i));
                    }
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                self.press = None;
                Some(LRESULT(0))
            }
            WM_DROPFILES => {
                let files = crate::clip::dropped(windows::Win32::UI::Shell::HDROP(w.0 as _));
                let to = Self::folder();
                let (same, other): (Vec<String>, Vec<String>) = files.into_iter().filter(|f| std::path::Path::new(f).parent() != Some(to.as_path())).partition(|f| f.get(..2) == to.to_string_lossy().get(..2));
                let dest = to.to_string_lossy().to_string();
                if !same.is_empty() {
                    crate::fileops::moveto(self.hwnd, &same, &dest);
                }
                if !other.is_empty() {
                    crate::fileops::copy(self.hwnd, &other, &dest);
                }
                self.scan();
                Some(LRESULT(0))
            }
            WM_RBUTTONUP => {
                let (x, y) = Self::pt(l);
                let mut p = POINT::default();
                unsafe {
                    let _ = GetCursorPos(&mut p);
                }
                match self.at(x, y) {
                    Some(i) => self.item_menu(i, p),
                    None => {
                        self.only(None);
                        self.menu(p);
                    }
                }
                Some(LRESULT(0))
            }
            _ => None,
        }
    }
}

/// Wallpaper scaled to the screen (Fill, Fit, Stretch or Center); BGRA pixels
/// The picture behind the desktop; empty = a color or a gradient
pub fn picture() -> String {
    match cfg::s("desktop_source").as_str() {
        "image" => cfg::s("desktop_image"),
        "color" | "gradient" => String::new(),
        _ => {
            let mut path = [0u16; 1024];
            unsafe {
                let _ = SystemParametersInfoW(SPI_GETDESKWALLPAPER, path.len() as u32, Some(path.as_mut_ptr() as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
            }
            let n = path.iter().position(|c| *c == 0).unwrap_or(0);
            String::from_utf16_lossy(&path[..n])
        }
    }
}

/// The desktop background as BGRA pixels
pub fn background(w: u32, h: u32) -> Vec<u8> {
    let base = crate::gfx::rgb(cfg::hex("desktop_color"));
    let fill = [(base.2 * 255.0) as u8, (base.1 * 255.0) as u8, (base.0 * 255.0) as u8];
    let p = picture();
    let size = (w * h * 4) as usize;
    if !p.is_empty() {
        if let Some(px) = cover(&p, w, h, &cfg::s("desktop_fit"), fill).filter(|px| px.len() == size) {
            return px;
        }
    }
    // no image: a solid color, or a gradient from the accent color
    let solid = cfg::s("desktop_source") == "color";
    let acc = crate::gfx::accent();
    let mut dst = Vec::with_capacity(size);
    for y in 0..h {
        let t = y as f32 / h as f32;
        let px = if solid {
            [fill[0], fill[1], fill[2], 255]
        } else {
            [(acc.2 * 120.0 * (1.0 - t) + 22.0) as u8, (acc.1 * 120.0 * (1.0 - t) + 14.0) as u8, (acc.0 * 120.0 * (1.0 - t) + 12.0) as u8, 255]
        };
        for _ in 0..w {
            dst.extend_from_slice(&px);
        }
    }
    dst
}

pub fn cover(path: &str, w: u32, h: u32, fit: &str, fill: [u8; 3]) -> Option<Vec<u8>> {
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let dec = wic.CreateDecoderFromFilename(&HSTRING::from(path), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).ok()?;
        let frame = dec.GetFrame(0).ok()?;
        let (mut iw, mut ih) = (0u32, 0u32);
        frame.GetSize(&mut iw, &mut ih).ok()?;
        let (sw, sh) = match fit {
            "stretch" => (w, h),
            "center" => (iw.min(w * 2), ih.min(h * 2)),
            "fit" => {
                let k = (w as f32 / iw as f32).min(h as f32 / ih as f32);
                (((iw as f32 * k) as u32).clamp(1, w), ((ih as f32 * k) as u32).clamp(1, h))
            }
            _ => {
                let k = (w as f32 / iw as f32).max(h as f32 / ih as f32);
                (((iw as f32 * k).ceil() as u32).max(w), ((ih as f32 * k).ceil() as u32).max(h))
            }
        };
        let scaler = wic.CreateBitmapScaler().ok()?;
        scaler.Initialize(&frame, sw, sh, WICBitmapInterpolationModeFant).ok()?;
        let conv = wic.CreateFormatConverter().ok()?;
        conv.Initialize(&scaler, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        let mut buf = vec![0u8; (w * h * 4) as usize];
        for p in buf.chunks_exact_mut(4) {
            p[0] = fill[0];
            p[1] = fill[1];
            p[2] = fill[2];
            p[3] = 255;
        }
        // part of the image that is visible and where it goes on screen
        let (cw, ch) = (sw.min(w), sh.min(h));
        let src = WICRect { X: ((sw - cw) / 2) as i32, Y: ((sh - ch) / 2) as i32, Width: cw as i32, Height: ch as i32 };
        let mut part = vec![0u8; (cw * ch * 4) as usize];
        conv.CopyPixels(&src, cw * 4, &mut part).ok()?;
        let (dx, dy) = ((w - cw) / 2, (h - ch) / 2);
        for row in 0..ch {
            let d = (((dy + row) * w + dx) * 4) as usize;
            let s = (row * cw * 4) as usize;
            buf[d..d + (cw * 4) as usize].copy_from_slice(&part[s..s + (cw * 4) as usize]);
        }
        Some(buf)
    }
}
