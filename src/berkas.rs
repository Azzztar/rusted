//! Berkas: pengelola file ringan pengganti File Explorer. Sidebar Favorit/Lokasi, jalur yang bisa
//! diklik, tampilan daftar atau ikon, cari di folder, salin/potong/tempel, ganti nama, hapus ke
//! Tempat Sampah, folder baru, dan menu shell Windows lengkap lewat "Opsi lainnya".
use crate::appkit::{self, App, Hits, Spec, BG, LINE, SIDEBAR};
use crate::clip;
use crate::ctx;
use crate::fileops;
use crate::gfx::{self, alpha, Align, Surface, ACCENT, DIM, FG};
use crate::icons::Kind;
use crate::menu::{self, Entry as M};
use std::cell::Cell;
use std::collections::HashMap;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use windows::core::{w, HSTRING, PCSTR, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Threading::WaitForSingleObject;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const TOOL: f32 = 52.0;
/// Not a real folder: the Recycle Bin
const BIN: &str = "recyclebin:";
const PICK_H: f32 = 60.0;
const WM_DONE: u32 = WM_APP + 32;

#[derive(Clone, PartialEq)]
enum Place {
    Pc,
    Bin,
    /// archive, and the folder inside it
    Zip(PathBuf, String),
    Dir,
}

fn place_of(p: &Path) -> Place {
    if p.as_os_str().is_empty() {
        Place::Pc
    } else if p.as_os_str() == BIN {
        Place::Bin
    } else if let Some((z, i)) = crate::archive::split(p) {
        Place::Zip(z, i)
    } else {
        Place::Dir
    }
}

/// Files as an Open or Save dialog for the other Rusted apps
struct Pick {
    save: bool,
    folder: bool,
    exts: Vec<String>,
    name: String,
    /// typing goes to the name, not to the search
    typing: bool,
    ext: String,
    out: PathBuf,
}

/// Name as shown: without the extension when "Show file name extensions" is off
fn shown(it: &Item) -> String {
    if it.dir || crate::cfg::b("files_extensions") {
        return it.name.clone();
    }
    match it.name.rfind('.') {
        Some(i) if i > 0 => it.name[..i].to_string(),
        _ => it.name.clone(),
    }
}

fn side_w() -> f32 {
    if crate::cfg::b("files_sidebar") {
        210.0
    } else {
        0.0
    }
}
const HEAD: f32 = 28.0;
fn row_h() -> f32 {
    crate::cfg::f("files_row").clamp(22.0, 48.0)
}
const STATUS: f32 = 26.0;
const CELL_W: f32 = 112.0;
const CELL_H: f32 = 116.0;
const WM_WATCH: u32 = WM_APP + 30;
const WM_EDIT_KEY: u32 = WM_APP + 31;
const T_WATCH: usize = 9;

const TEXT_EXT: [&str; 20] = ["txt", "md", "log", "ini", "cfg", "json", "csv", "xml", "yml", "yaml", "toml", "rs", "py", "js", "ts", "css", "bat", "ps1", "sh", "gitignore"];
const OWN_ICON: [&str; 8] = ["exe", "lnk", "ico", "url", "msc", "cpl", "scr", "appref-ms"];

#[derive(Clone)]
struct Item {
    name: String,
    lower: String,
    path: PathBuf,
    dir: bool,
    size: u64,
    time: u64,
    ext: String,
    /// keterangan tambahan (ruang kosong drive)
    note: String,
}

#[derive(Clone, Copy, PartialEq)]
enum Col {
    Name,
    Date,
    Size,
    Type,
}

#[derive(Clone, Copy, PartialEq)]
enum Edit {
    None,
    Rename(usize),
    Path,
}

// id area klik
const H_BACK: u32 = 1;
const H_FWD: u32 = 2;
const H_UP: u32 = 3;
const H_VIEW: u32 = 4;
const H_NEWDIR: u32 = 5;
const H_SEARCH: u32 = 6;
const H_PATHBAR: u32 = 7;
const H_PICK_OK: u32 = 8;
const H_PICK_NO: u32 = 9;
const H_PICK_NAME: u32 = 10;
const H_CRUMB: u32 = 100;
const H_SIDE: u32 = 300;
const H_COL: u32 = 400;
const H_CONTENT: u32 = 500;

struct Berkas {
    hwnd: HWND,
    cwd: PathBuf,
    items: Vec<Item>,
    view: Vec<usize>,
    sel: Vec<bool>,
    anchor: usize,
    focus: usize,
    back: Vec<PathBuf>,
    fwd: Vec<PathBuf>,
    sort: (Col, bool),
    grid: bool,
    hidden: bool,
    filter: String,
    scroll: f32,
    target: f32,
    hits: Hits,
    hover: Option<u32>,
    hover_item: Option<usize>,
    side: Vec<(String, PathBuf, char, bool)>,
    crumbs: Vec<PathBuf>,
    edit: HWND,
    editing: Edit,
    size: (f32, f32),
    types: HashMap<String, String>,
    free: String,
    watch_gen: Arc<AtomicU64>,
    watch_path: Arc<Mutex<PathBuf>>,
    error: Option<String>,
    press: Option<(f32, f32, Instant)>,
    place: Place,
    /// contents of the open archive, with its path
    zip: Option<(PathBuf, Vec<crate::archive::Entry>)>,
    busy: Option<&'static str>,
    pick: Option<Pick>,
}

thread_local! {
    static PARENT: Cell<isize> = const { Cell::new(0) };
}

unsafe extern "system" fn edit_sub(h: HWND, m: u32, wp: WPARAM, lp: LPARAM, _id: usize, _r: usize) -> LRESULT {
    let parent = HWND(PARENT.with(|p| p.get()) as _);
    if m == WM_KEYDOWN && matches!(VIRTUAL_KEY(wp.0 as u16), VK_RETURN | VK_ESCAPE) {
        let _ = PostMessageW(Some(parent), WM_EDIT_KEY, wp, LPARAM(0));
        return LRESULT(0);
    }
    if m == WM_CHAR && (wp.0 == 13 || wp.0 == 27) {
        return LRESULT(0);
    }
    if m == WM_KILLFOCUS {
        let _ = PostMessageW(Some(parent), WM_EDIT_KEY, WPARAM(VK_RETURN.0 as usize), LPARAM(1));
    }
    DefSubclassProc(h, m, wp, lp)
}

fn known(id: &windows::core::GUID) -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
        s.map(PathBuf::from)
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn fmt_size(b: u64) -> String {
    let units = ["B", "KB", "MB", "GB", "TB"];
    let mut v = b as f64;
    let mut u = 0;
    while v >= 1024.0 && u < 4 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 {
        format!("{b} B")
    } else {
        format!("{:.1} {}", v, units[u])
    }
}

fn fmt_time(ft: u64) -> String {
    if ft == 0 {
        return String::new();
    }
    const BULAN: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    unsafe {
        let f = FILETIME { dwLowDateTime: ft as u32, dwHighDateTime: (ft >> 32) as u32 };
        let mut l = FILETIME::default();
        let mut st = SYSTEMTIME::default();
        if FileTimeToLocalFileTime(&f, &mut l).is_err() || windows::Win32::System::Time::FileTimeToSystemTime(&l, &mut st).is_err() {
            return String::new();
        }
        let mon = BULAN[(st.wMonth as usize + 11) % 12];
        if crate::cfg::b("bar_24h") {
            format!("{mon} {}, {}  {:02}:{:02}", st.wDay, st.wYear, st.wHour, st.wMinute)
        } else {
            let h = match st.wHour % 12 {
                0 => 12,
                h => h,
            };
            format!("{mon} {}, {}  {}:{:02} {}", st.wDay, st.wYear, h, st.wMinute, if st.wHour < 12 { "AM" } else { "PM" })
        }
    }
}

fn drives() -> Vec<Item> {
    let mut out = Vec::new();
    unsafe {
        let mask = GetLogicalDrives();
        for i in 0..26 {
            if mask & (1 << i) == 0 {
                continue;
            }
            let root = format!("{}:\\", (b'A' + i as u8) as char);
            let w = HSTRING::from(root.as_str());
            let mut label = [0u16; 128];
            let _ = GetVolumeInformationW(&w, Some(&mut label), None, None, None, None);
            let n = label.iter().position(|c| *c == 0).unwrap_or(0);
            let label = String::from_utf16_lossy(&label[..n]);
            let (mut free, mut total) = (0u64, 0u64);
            let _ = GetDiskFreeSpaceExW(&w, Some(&mut free), Some(&mut total), None);
            let name = format!("{} ({})", if label.is_empty() { "Local Disk".to_string() } else { label }, &root[..2]);
            out.push(Item {
                lower: name.to_lowercase(),
                name,
                path: PathBuf::from(&root),
                dir: true,
                size: total,
                time: 0,
                ext: String::new(),
                note: if total > 0 { format!("{} free of {}", fmt_size(free), fmt_size(total)) } else { String::new() },
            });
        }
    }
    out
}

fn is_text(ext: &str) -> bool {
    TEXT_EXT.contains(&ext)
}

/// Buka file: foto dan teks memakai app Rusted, lainnya app bawaan Windows
pub fn open_path(p: &Path) {
    let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let exe = std::env::current_exe().unwrap_or_default();
    if crate::foto::is_image(p) {
        let _ = std::process::Command::new(exe).arg("photos").arg(p).spawn();
    } else if is_text(&ext) || (p.extension().is_none() && p.metadata().map(|m| m.len() < 2_000_000).unwrap_or(false) && p.file_name().map(|n| n.to_string_lossy().starts_with('.')).unwrap_or(false)) {
        let _ = std::process::Command::new(exe).arg("notes").arg(p).spawn();
    } else {
        appkit::shell_open(&p.to_string_lossy(), false);
    }
}

impl Berkas {
    fn navigate(&mut self, p: PathBuf, record: bool) {
        if record && p != self.cwd {
            let old = std::mem::replace(&mut self.cwd, p);
            self.back.push(old);
            self.fwd.clear();
        } else {
            self.cwd = p;
        }
        self.filter.clear();
        self.scroll = 0.0;
        self.target = 0.0;
        self.load(None);
        *self.watch_path.lock().unwrap() = if self.place == Place::Dir { self.cwd.clone() } else { PathBuf::new() };
        self.watch_gen.fetch_add(1, Ordering::Release);
    }

    /// Baca isi folder; `keep` = nama yang tetap dipilih
    fn load(&mut self, keep: Option<Vec<String>>) {
        self.error = None;
        let mut items = Vec::new();
        self.place = place_of(&self.cwd);
        if !matches!(self.place, Place::Zip(..)) {
            self.zip = None;
        }
        if self.place == Place::Pc {
            items = drives();
        } else if self.place == Place::Bin {
            for t in crate::trash::list() {
                let ext = if t.dir { String::new() } else { Path::new(&t.name).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default() };
                items.push(Item { lower: t.name.to_lowercase(), name: t.name, path: t.item, dir: t.dir, size: t.size, time: t.time, ext, note: t.from.parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default() });
            }
        } else if let Place::Zip(z, inner) = self.place.clone() {
            if self.zip.as_ref().map(|x| x.0 != z).unwrap_or(true) {
                match crate::archive::list(&z) {
                    Ok(l) => self.zip = Some((z, l)),
                    Err(e) => self.error = Some(e),
                }
            }
            if let Some((_, l)) = &self.zip {
                for e in crate::archive::children(l, &inner) {
                    let name = e.path.rsplit('/').next().unwrap_or("").to_string();
                    let ext = if e.dir { String::new() } else { Path::new(&name).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default() };
                    items.push(Item { lower: name.to_lowercase(), path: self.cwd.join(&name), name, dir: e.dir, size: e.size, time: e.time, ext, note: String::new() });
                }
            }
        } else {
            match std::fs::read_dir(&self.cwd) {
                Ok(rd) => {
                    for e in rd.flatten() {
                        let Ok(m) = e.metadata() else { continue };
                        let attr = m.file_attributes();
                        if !self.hidden && (attr & 2 != 0 || attr & 4 != 0) {
                            continue;
                        }
                        let name = e.file_name().to_string_lossy().to_string();
                        let dir = m.is_dir();
                        let ext = if dir { String::new() } else { Path::new(&name).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default() };
                        items.push(Item { lower: name.to_lowercase(), name, path: e.path(), dir, size: if dir { 0 } else { m.len() }, time: m.last_write_time(), ext, note: String::new() });
                    }
                }
                Err(e) => {
                    self.error = Some(match e.kind() {
                        std::io::ErrorKind::PermissionDenied => "You do not have permission to open this folder.".into(),
                        std::io::ErrorKind::NotFound => "This folder no longer exists.".into(),
                        _ => format!("The folder could not be opened: {e}"),
                    })
                }
            }
        }
        if let Some(p) = &self.pick {
            items.retain(|i| i.dir || (!p.folder && (p.exts.is_empty() || p.exts.contains(&i.ext))));
        }
        self.items = items;
        self.free = if self.place != Place::Dir {
            String::new()
        } else {
            let mut free = 0u64;
            unsafe {
                let _ = GetDiskFreeSpaceExW(&HSTRING::from(self.cwd.as_os_str()), Some(&mut free), None, None);
            }
            format!("{} available", fmt_size(free))
        };
        self.resort();
        if let Some(names) = keep {
            for (vi, ii) in self.view.iter().enumerate() {
                if names.contains(&self.items[*ii].name) {
                    self.sel[vi] = true;
                    self.focus = vi;
                }
            }
        }
        let title = self.title();
        if self.pick.is_none() {
            appkit::set_title(self.hwnd, &title);
        }
        self.crumbs.clear();
        appkit::redraw(self.hwnd);
    }

    fn title(&self) -> String {
        if self.cwd.as_os_str().is_empty() {
            return "This PC".into();
        }
        if self.place == Place::Bin {
            return "Recycle Bin".into();
        }
        self.cwd.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| self.cwd.to_string_lossy().to_string())
    }

    fn resort(&mut self) {
        let q = self.filter.to_lowercase();
        let mut v: Vec<usize> = (0..self.items.len()).filter(|i| q.is_empty() || self.items[*i].lower.contains(&q)).collect();
        let (col, asc) = self.sort;
        let it = &self.items;
        let types = &self.types;
        let folders_first = crate::cfg::b("files_folders_first");
        v.sort_by(|a, b| {
            let (x, y) = (&it[*a], &it[*b]);
            let first = if folders_first { y.dir.cmp(&x.dir) } else { std::cmp::Ordering::Equal };
            let o = first.then_with(|| {
                let o = match col {
                    Col::Name => natural(&x.lower, &y.lower),
                    Col::Date => x.time.cmp(&y.time),
                    Col::Size => x.size.cmp(&y.size),
                    Col::Type => types.get(&x.ext).cmp(&types.get(&y.ext)).then(x.ext.cmp(&y.ext)),
                };
                if asc {
                    o
                } else {
                    o.reverse()
                }
            });
            o.then_with(|| natural(&x.lower, &y.lower))
        });
        self.view = v;
        self.sel = vec![false; self.view.len()];
        self.focus = 0;
        self.anchor = 0;
    }

    fn type_name(&mut self, it: &Item) -> String {
        if self.place == Place::Bin {
            return it.note.clone();
        }
        if it.dir {
            return if it.note.is_empty() { "Folder".into() } else { it.note.clone() };
        }
        if let Some(t) = self.types.get(&it.ext) {
            return t.clone();
        }
        let t = unsafe {
            let mut info = SHFILEINFOW::default();
            let p = HSTRING::from(format!("x.{}", it.ext));
            SHGetFileInfoW(&p, FILE_ATTRIBUTE_NORMAL, Some(&mut info), std::mem::size_of::<SHFILEINFOW>() as u32, SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES);
            let n = info.szTypeName.iter().position(|c| *c == 0).unwrap_or(0);
            String::from_utf16_lossy(&info.szTypeName[..n])
        };
        let t = if t.is_empty() { format!("{} File", it.ext.to_uppercase()) } else { t };
        self.types.insert(it.ext.clone(), t.clone());
        t
    }

    fn selected(&self) -> Vec<PathBuf> {
        self.view.iter().enumerate().filter(|(i, _)| self.sel[*i]).map(|(_, ii)| self.items[*ii].path.clone()).collect()
    }

    fn selected_str(&self) -> Vec<String> {
        self.selected().iter().map(|p| p.to_string_lossy().to_string()).collect()
    }

    fn select_only(&mut self, i: usize) {
        self.sel.iter_mut().for_each(|s| *s = false);
        if i < self.sel.len() {
            self.sel[i] = true;
            self.focus = i;
            self.anchor = i;
        }
    }

    fn open_index(&mut self, i: usize) {
        let Some(ii) = self.view.get(i) else { return };
        let it = self.items[*ii].clone();
        if self.place == Place::Bin {
            let q = format!("\u{201C}{}\u{201D} is in the Recycle Bin. Restore it to {}?", it.name, it.note);
            if crate::popup::dialog(Some(self.hwnd), &q, &["Restore", "Cancel"], 1) == 0 {
                self.select_only(i);
                self.restore();
            }
        } else if it.dir || (it.ext == "zip" && self.place == Place::Dir && self.pick.is_none()) {
            self.navigate(it.path, true);
        } else if self.pick.is_some() {
            self.select_only(i);
            self.pick_done();
        } else if let Place::Zip(z, _) = self.place.clone() {
            // opened from a temporary copy
            self.unpack(z, vec![self.inner(&it)], crate::archive::temp(), Some(it.name));
        } else if it.ext == "lnk" {
            appkit::shell_open(&it.path.to_string_lossy(), false);
        } else {
            open_path(&it.path);
        }
    }

    /// Path of an item inside the open archive
    fn inner(&self, it: &Item) -> String {
        match &self.place {
            Place::Zip(_, i) if !i.is_empty() => format!("{i}/{}", it.name),
            _ => it.name.clone(),
        }
    }

    fn worker(&mut self, what: &'static str, f: impl FnOnce() -> Result<Option<PathBuf>, String> + Send + 'static) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(what);
        let h = self.hwnd.0 as isize;
        std::thread::spawn(move || {
            let r = Box::new(f());
            unsafe {
                let _ = PostMessageW(Some(HWND(h as _)), WM_DONE, WPARAM(0), LPARAM(Box::into_raw(r) as isize));
            }
        });
        appkit::redraw(self.hwnd);
    }

    /// Extract in the background; `open` = file to open afterwards
    fn unpack(&mut self, zip: PathBuf, names: Vec<String>, to: PathBuf, open: Option<String>) {
        self.worker("Extracting\u{2026}", move || {
            crate::archive::extract(&zip, &names, &to)?;
            Ok(open.map(|_| names.first().map(|n| to.join(n.replace('/', "\\"))).unwrap_or_default()))
        });
    }

    fn extract_all(&mut self, zip: &Path) {
        let stem = zip.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let to = crate::archive::free_name(zip.parent().unwrap_or(Path::new("C:\\")), &stem, "");
        let z = zip.to_path_buf();
        self.worker("Extracting\u{2026}", move || {
            crate::archive::extract(&z, &[], &to)?;
            Ok(Some(to))
        });
    }

    fn compress(&mut self) {
        let sel = self.selected();
        let names: Vec<String> = sel.iter().filter_map(|p| p.file_name().map(|n| n.to_string_lossy().to_string())).collect();
        if names.is_empty() {
            return;
        }
        let stem = if names.len() == 1 { sel[0].file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default() } else { "Archive".into() };
        let dir = self.cwd.clone();
        let zip = crate::archive::free_name(&dir, &stem, ".zip");
        self.worker("Compressing\u{2026}", move || crate::archive::pack(&zip, &dir, &names).map(|_| None));
    }

    fn restore(&mut self) {
        let mut err = None;
        for p in self.selected() {
            if let Err(e) = crate::trash::restore(&p) {
                err = Some(e);
            }
        }
        self.load(None);
        if let Some(e) = err {
            appkit::warn(self.hwnd, &format!("An item could not be restored. {e}"));
        }
    }

    fn empty_bin(&mut self) {
        crate::trash::empty(Some(self.hwnd));
        self.load(None);
    }

    /// Answer of the Open or Save dialog
    fn pick_done(&mut self) {
        let Some(p) = &self.pick else { return };
        let sel = self.view.iter().enumerate().find(|(i, _)| self.sel[*i]).map(|(_, ii)| self.items[*ii].clone());
        let path = if p.save {
            let mut n = p.name.trim().to_string();
            if n.is_empty() || self.place != Place::Dir {
                return;
            }
            if n.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) {
                appkit::warn(self.hwnd, "A file name cannot contain any of the following characters: \\ / : * ? \" < > |");
                return;
            }
            let has = Path::new(&n).extension().map(|e| e.to_string_lossy().to_lowercase()).map(|e| p.exts.is_empty() || p.exts.contains(&e)).unwrap_or(false);
            if !has && !p.ext.is_empty() {
                n = format!("{n}.{}", p.ext);
            }
            let t = self.cwd.join(&n);
            if t.exists() && crate::popup::dialog(Some(self.hwnd), &format!("\u{201C}{n}\u{201D} already exists. Do you want to replace it?"), &["Replace", "Cancel"], 1) != 0 {
                return;
            }
            t
        } else if p.folder {
            match sel.filter(|s| s.dir) {
                Some(s) => s.path,
                None if self.place == Place::Dir => self.cwd.clone(),
                None => return,
            }
        } else {
            match sel {
                Some(s) if s.dir => return self.navigate(s.path, true),
                Some(s) => s.path,
                None => return,
            }
        };
        let _ = std::fs::write(crate::cfg::dir().join("lastdir.txt"), self.cwd.to_string_lossy().as_bytes());
        let _ = std::fs::write(&p.out, path.to_string_lossy().as_bytes());
        unsafe {
            let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }

    fn up(&mut self) {
        if self.cwd.as_os_str().is_empty() {
            return;
        }
        let parent = self.cwd.parent().map(|p| p.to_path_buf()).unwrap_or_default();
        let from = self.cwd.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| self.cwd.to_string_lossy().to_string());
        self.navigate(parent, true);
        // pilih folder asal supaya mudah lanjut
        if let Some(vi) = self.view.iter().position(|ii| self.items[*ii].name == from || self.items[*ii].path.to_string_lossy().starts_with(&from)) {
            self.select_only(vi);
            self.ensure_visible();
        }
    }

    fn go_back(&mut self) {
        if let Some(p) = self.back.pop() {
            let cur = std::mem::replace(&mut self.cwd, p.clone());
            self.fwd.push(cur);
            self.navigate(p, false);
        }
    }

    fn go_fwd(&mut self) {
        if let Some(p) = self.fwd.pop() {
            let cur = std::mem::replace(&mut self.cwd, p.clone());
            self.back.push(cur);
            self.navigate(p, false);
        }
    }

    fn content_rect(&self) -> (f32, f32, f32, f32) {
        let (w, h) = self.size;
        let top = TOOL + if self.grid { 0.0 } else { HEAD };
        (side_w(), top, w - side_w(), h - top - STATUS - if self.pick.is_some() { PICK_H } else { 0.0 })
    }

    fn cols(&self) -> usize {
        let (_, _, cw, _) = self.content_rect();
        ((cw - 16.0) / CELL_W).floor().max(1.0) as usize
    }

    fn content_height(&self) -> f32 {
        let n = self.view.len();
        if self.grid {
            (n.div_ceil(self.cols())) as f32 * CELL_H + 16.0
        } else {
            n as f32 * row_h() + 8.0
        }
    }

    fn max_scroll(&self) -> f32 {
        let (_, _, _, ch) = self.content_rect();
        (self.content_height() - ch).max(0.0)
    }

    /// Posisi item i (relatif atas konten, belum dikurangi scroll)
    fn item_pos(&self, i: usize) -> (f32, f32, f32, f32) {
        let (cx, _, cw, _) = self.content_rect();
        if self.grid {
            let c = self.cols();
            let total = c as f32 * CELL_W;
            let ox = cx + ((cw - total) / 2.0).max(8.0);
            (ox + (i % c) as f32 * CELL_W, 8.0 + (i / c) as f32 * CELL_H, CELL_W, CELL_H)
        } else {
            (cx + 8.0, 4.0 + i as f32 * row_h(), cw - 16.0, row_h())
        }
    }

    fn index_at(&self, x: f32, y: f32) -> Option<usize> {
        let (cx, cy, cw, ch) = self.content_rect();
        if x < cx || x > cx + cw || y < cy || y > cy + ch {
            return None;
        }
        let yy = y - cy + self.scroll;
        if self.grid {
            let c = self.cols();
            let total = c as f32 * CELL_W;
            let ox = cx + ((cw - total) / 2.0).max(8.0);
            let col = ((x - ox) / CELL_W).floor();
            let row = ((yy - 8.0) / CELL_H).floor();
            if col < 0.0 || col >= c as f32 || row < 0.0 {
                return None;
            }
            let i = row as usize * c + col as usize;
            (i < self.view.len()).then_some(i)
        } else {
            let i = ((yy - 4.0) / row_h()).floor();
            (i >= 0.0 && (i as usize) < self.view.len()).then_some(i as usize)
        }
    }

    fn ensure_visible(&mut self) {
        let (_, _, _, ch) = self.content_rect();
        let (_, y, _, h) = self.item_pos(self.focus);
        if y < self.target {
            self.target = y - 4.0;
        } else if y + h > self.target + ch {
            self.target = y + h - ch + 4.0;
        }
        self.target = self.target.clamp(0.0, self.max_scroll());
        ctx::animate();
    }

    fn move_focus(&mut self, d: i32, shift: bool) {
        if self.view.is_empty() {
            return;
        }
        let n = self.view.len() as i32;
        let f = (self.focus as i32 + d).clamp(0, n - 1) as usize;
        if shift {
            let (a, b) = (self.anchor.min(f), self.anchor.max(f));
            self.sel.iter_mut().enumerate().for_each(|(i, s)| *s = i >= a && i <= b);
            self.focus = f;
        } else {
            self.select_only(f);
        }
        self.ensure_visible();
        appkit::redraw(self.hwnd);
    }

    fn start_edit(&mut self, mode: Edit) {
        let k = appkit::k();
        let (text, x, y, w) = match mode {
            Edit::Rename(i) => {
                let Some(ii) = self.view.get(i) else { return };
                let (ix, iy, iw, ih) = self.item_pos(i);
                let (_, cy, _, _) = self.content_rect();
                let y = cy + iy - self.scroll;
                if self.grid {
                    (self.items[*ii].name.clone(), ix + 4.0, y + ih - 34.0, iw - 8.0)
                } else {
                    (self.items[*ii].name.clone(), ix + 34.0, y + 3.0, (iw * 0.45).max(200.0))
                }
            }
            Edit::Path => (self.cwd.to_string_lossy().to_string(), 120.0, 13.0, self.size.0 - 120.0 - 300.0),
            Edit::None => return,
        };
        if matches!(mode, Edit::Rename(_)) && self.place != Place::Dir {
            return;
        }
        unsafe {
            if self.edit.is_invalid() {
                let inst = windows::Win32::System::LibraryLoader::GetModuleHandleW(None).unwrap_or_default();
                self.edit = CreateWindowExW(WINDOW_EX_STYLE(0), w!("EDIT"), PCWSTR::null(), WS_CHILD | WS_BORDER | WINDOW_STYLE(ES_AUTOHSCROLL as u32), 0, 0, 10, 10, Some(self.hwnd), None, Some(inst.into()), None).unwrap_or_default();
                let f = CreateFontW(-(13.0 * k) as i32, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Segoe UI"));
                SendMessageW(self.edit, WM_SETFONT, Some(WPARAM(f.0 as usize)), Some(LPARAM(1)));
                let _ = SetWindowSubclass(self.edit, Some(edit_sub), 3, 0);
                let _ = SetWindowTheme(self.edit, if crate::cfg::light() { w!("Explorer") } else { w!("DarkMode_Explorer") }, PCWSTR::null());
            }
            self.editing = mode;
            let _ = SetWindowTextW(self.edit, &HSTRING::from(text.as_str()));
            let _ = MoveWindow(self.edit, (x * k) as i32, (y * k) as i32 + appkit::top_px(self.hwnd), (w * k) as i32, (24.0 * k) as i32, true);
            let _ = ShowWindow(self.edit, SW_SHOW);
            let _ = SetFocus(Some(self.edit));
            // ganti nama: pilih nama tanpa ekstensi
            let end = match mode {
                Edit::Rename(i) if !self.items[self.view[i]].dir => text.rfind('.').filter(|p| *p > 0).map(|p| text[..p].encode_utf16().count()).unwrap_or(text.encode_utf16().count()),
                _ => text.encode_utf16().count(),
            };
            SendMessageW(self.edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(end as isize)));
        }
    }

    fn finish_edit(&mut self, commit: bool) {
        let mode = std::mem::replace(&mut self.editing, Edit::None);
        if mode == Edit::None {
            return;
        }
        let text = unsafe {
            let n = GetWindowTextLengthW(self.edit);
            let mut b = vec![0u16; n as usize + 1];
            let got = GetWindowTextW(self.edit, &mut b);
            let _ = ShowWindow(self.edit, SW_HIDE);
            let _ = SetFocus(Some(self.hwnd));
            String::from_utf16_lossy(&b[..got as usize]).trim().to_string()
        };
        if !commit || text.is_empty() {
            return;
        }
        match mode {
            Edit::Rename(i) => {
                let Some(ii) = self.view.get(i) else { return };
                let it = self.items[*ii].clone();
                if text == it.name {
                    return;
                }
                if text.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) {
                    appkit::warn(self.hwnd, "A file name cannot contain any of the following characters: \\ / : * ? \" < > |");
                    return;
                }
                let to = it.path.with_file_name(&text);
                if fileops::rename(self.hwnd, &it.path.to_string_lossy(), &to.to_string_lossy()) {
                    self.load(Some(vec![text]));
                }
            }
            Edit::Path => {
                let p = PathBuf::from(std::env::var("USERPROFILE").map(|h| text.replace('~', &h)).unwrap_or(text.clone()));
                if p.is_dir() {
                    self.navigate(p, true);
                } else if p.is_file() {
                    open_path(&p);
                } else {
                    appkit::warn(self.hwnd, &format!("Windows cannot find \u{201C}{text}\u{201D}."));
                }
            }
            Edit::None => {}
        }
    }

    fn new_folder(&mut self) {
        if self.place != Place::Dir {
            return;
        }
        let mut name = "New Folder".to_string();
        let mut n = 2;
        while self.cwd.join(&name).exists() {
            name = format!("New Folder ({n})");
            n += 1;
        }
        if std::fs::create_dir(self.cwd.join(&name)).is_ok() {
            self.filter.clear();
            self.load(Some(vec![name]));
            self.ensure_visible();
            let f = self.focus;
            self.start_edit(Edit::Rename(f));
        } else {
            appkit::warn(self.hwnd, "A new folder cannot be created in this location.");
        }
    }

    fn new_text(&mut self) {
        if self.place != Place::Dir {
            return;
        }
        let mut name = "New Text Document.txt".to_string();
        let mut n = 2;
        while self.cwd.join(&name).exists() {
            name = format!("New Text Document ({n}).txt");
            n += 1;
        }
        if std::fs::write(self.cwd.join(&name), b"").is_ok() {
            self.load(Some(vec![name]));
            self.ensure_visible();
            let f = self.focus;
            self.start_edit(Edit::Rename(f));
        }
    }

    fn paste(&mut self) {
        if self.place != Place::Dir {
            return;
        }
        let Some((files, cut)) = clip::get_files(self.hwnd) else { return };
        if files.is_empty() {
            return;
        }
        let dest = self.cwd.to_string_lossy().to_string();
        let names: Vec<String> = files.iter().filter_map(|f| Path::new(f).file_name().map(|n| n.to_string_lossy().to_string())).collect();
        let ok = if cut { fileops::moveto(self.hwnd, &files, &dest) } else { fileops::copy(self.hwnd, &files, &dest) };
        if ok && cut {
            clip::set_text(self.hwnd, "");
        }
        self.load(Some(names));
    }

    fn delete(&mut self) {
        let s = self.selected_str();
        if s.is_empty() || matches!(self.place, Place::Pc | Place::Zip(..)) {
            return;
        }
        if self.place == Place::Bin {
            let n = s.len();
            let q = if n == 1 { "Are you sure you want to permanently delete this item? You cannot undo this action.".to_string() } else { format!("Are you sure you want to permanently delete these {n} items? You cannot undo this action.") };
            if crate::popup::dialog(Some(self.hwnd), &q, &["Delete", "Cancel"], 1) == 0 {
                let err = s.iter().filter_map(|p| crate::trash::erase(Path::new(p)).err()).last();
                self.load(None);
                if let Some(e) = err {
                    appkit::warn(self.hwnd, &format!("An item could not be deleted. {e}"));
                }
            }
            return;
        }
        if crate::cfg::b("files_confirm_delete") {
            let n = s.len();
            let q = if n == 1 { "Are you sure you want to move this item to the Recycle Bin?".to_string() } else { format!("Are you sure you want to move these {n} items to the Recycle Bin?") };
            if !appkit::ask(self.hwnd, &q) {
                return;
            }
        }
        fileops::recycle(self.hwnd, &s);
        let f = self.focus;
        self.load(None);
        if !self.view.is_empty() {
            self.select_only(f.min(self.view.len() - 1));
        }
    }

    fn copy_selection(&mut self, cut: bool) {
        if let Place::Zip(z, inner) = self.place.clone() {
            // copied from a temporary folder
            let names: Vec<String> = self.view.iter().enumerate().filter(|(i, _)| self.sel[*i]).map(|(_, ii)| self.inner(&self.items[*ii])).collect();
            if names.is_empty() || cut {
                return;
            }
            let to = crate::archive::temp();
            match crate::archive::extract(&z, &names, &to) {
                Ok(()) => {
                    let _ = inner;
                    let f: Vec<String> = names.iter().map(|n| to.join(n.replace('/', "\\")).to_string_lossy().to_string()).collect();
                    clip::set_files(self.hwnd, &f, false);
                }
                Err(e) => appkit::warn(self.hwnd, &e),
            }
            return;
        }
        if self.place != Place::Dir {
            return;
        }
        let s = self.selected_str();
        if !s.is_empty() {
            clip::set_files(self.hwnd, &s, cut);
        }
    }

    /// Menu shell Windows asli untuk satu item (kirim ke, buka dengan, ekstensi app lain)
    fn shell_menu(&mut self, path: &Path, x: i32, y: i32) {
        unsafe {
            let Ok(item): windows::core::Result<IShellItem> = SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None) else { return };
            let Ok(cm): windows::core::Result<IContextMenu> = item.BindToHandler(None, &BHID_SFUIObject) else { return };
            let Ok(m) = CreatePopupMenu() else { return };
            let _ = cm.QueryContextMenu(m, 0, 1, 0x7fff, CMF_NORMAL);
            let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, x, y, None, self.hwnd, None).0;
            if cmd > 0 {
                let info = CMINVOKECOMMANDINFO {
                    cbSize: std::mem::size_of::<CMINVOKECOMMANDINFO>() as u32,
                    hwnd: self.hwnd,
                    lpVerb: PCSTR((cmd - 1) as usize as *const u8),
                    nShow: SW_SHOWNORMAL.0,
                    ..Default::default()
                };
                let _ = cm.InvokeCommand(&info);
            }
            let _ = DestroyMenu(m);
        }
        self.load(Some(self.selected().iter().filter_map(|p| p.file_name().map(|n| n.to_string_lossy().to_string())).collect()));
    }

    fn context(&mut self, idx: Option<usize>, sx: i32, sy: i32) {
        if self.place == Place::Bin {
            let n = self.items.len();
            let e = match idx {
                Some(i) => {
                    if !self.sel.get(i).copied().unwrap_or(false) {
                        self.select_only(i);
                        appkit::redraw(self.hwnd);
                    }
                    vec![M::Item(1, "Restore"), M::Item(2, "Delete Permanently\u{2026}")]
                }
                None if n > 0 => vec![M::Item(3, "Empty Recycle Bin\u{2026}"), M::Item(4, "Restore All Items"), M::Sep, M::Item(5, "Refresh")],
                None => vec![M::Item(5, "Refresh")],
            };
            match menu::show(&e, sx, sy, false) {
                1 => self.restore(),
                2 => self.delete(),
                3 => self.empty_bin(),
                4 => {
                    self.sel.iter_mut().for_each(|s| *s = true);
                    self.restore();
                }
                5 => self.load(None),
                _ => {}
            }
            return;
        }
        if let Place::Zip(z, _) = self.place.clone() {
            if let Some(i) = idx {
                if !self.sel.get(i).copied().unwrap_or(false) {
                    self.select_only(i);
                    appkit::redraw(self.hwnd);
                }
            }
            let mut e = Vec::new();
            if idx.is_some() {
                e.extend([M::Item(1, "Open"), M::Item(2, "Copy"), M::Item(3, "Extract Selection To\u{2026}"), M::Sep]);
            }
            e.push(M::Item(4, "Extract All"));
            match (menu::show(&e, sx, sy, false), idx) {
                (1, Some(i)) => self.open_index(i),
                (2, _) => self.copy_selection(false),
                (3, _) => {
                    let names: Vec<String> = self.view.iter().enumerate().filter(|(i, _)| self.sel[*i]).map(|(_, ii)| self.inner(&self.items[*ii])).collect();
                    if let Some(d) = appkit::pick_folder(self.hwnd) {
                        self.unpack(z, names, PathBuf::from(d), None);
                    }
                }
                (4, _) => self.extract_all(&z),
                _ => {}
            }
            return;
        }
        let drives_view = self.place == Place::Pc;
        let can_paste = !drives_view && clip::get_files(self.hwnd).map(|f| !f.0.is_empty()).unwrap_or(false);
        match idx {
            Some(i) => {
                if !self.sel.get(i).copied().unwrap_or(false) {
                    self.select_only(i);
                    appkit::redraw(self.hwnd);
                }
                let many = self.sel.iter().filter(|s| **s).count() > 1;
                let mut e = vec![M::Item(1, "Open")];
                if !many && !self.items[self.view[i]].dir {
                    e.push(M::Item(2, "Open With…"));
                }
                if !drives_view {
                    e.extend([M::Sep, M::Item(3, "Copy"), M::Item(4, "Cut")]);
                    if can_paste {
                        e.push(M::Item(5, "Paste"));
                    }
                    e.push(M::Sep);
                    if !many {
                        e.push(M::Item(6, "Rename"));
                    }
                    e.push(M::Item(7, "Move to Recycle Bin"));
                    e.push(M::Sep);
                    if !many && self.items[self.view[i]].ext == "zip" {
                        e.push(M::Item(11, "Extract All"));
                    }
                    e.push(M::Item(12, "Compress to ZIP File"));
                }
                e.extend([M::Sep, M::Item(8, "Copy as Path"), M::Item(9, "Properties")]);
                if !many {
                    e.extend([M::Sep, M::Item(10, "Show More Options…")]);
                }
                match menu::show(&e, sx, sy, false) {
                    1 => {
                        let sel: Vec<usize> = (0..self.sel.len()).filter(|i| self.sel[*i]).collect();
                        if sel.len() == 1 {
                            self.open_index(sel[0]);
                        } else {
                            for p in self.selected() {
                                if p.is_dir() {
                                    let _ = std::process::Command::new(std::env::current_exe().unwrap_or_default()).arg("files").arg(&p).spawn();
                                } else {
                                    open_path(&p);
                                }
                            }
                        }
                    }
                    2 => appkit::shell_open(&self.items[self.view[i]].path.to_string_lossy(), true),
                    3 => self.copy_selection(false),
                    4 => self.copy_selection(true),
                    5 => self.paste(),
                    6 => self.start_edit(Edit::Rename(i)),
                    7 => self.delete(),
                    8 => clip::set_text(self.hwnd, &self.selected_str().join("\r\n")),
                    9 => appkit::properties(&self.items[self.view[i]].path.to_string_lossy()),
                    10 => {
                        let p = self.items[self.view[i]].path.clone();
                        self.shell_menu(&p, sx, sy);
                    }
                    11 => {
                        let p = self.items[self.view[i]].path.clone();
                        self.extract_all(&p);
                    }
                    12 => self.compress(),
                    _ => {}
                }
            }
            None => {
                self.sel.iter_mut().for_each(|s| *s = false);
                appkit::redraw(self.hwnd);
                if drives_view {
                    return;
                }
                let mut e = vec![M::Item(1, "New Folder"), M::Item(2, "New Text Document")];
                if can_paste {
                    e.push(M::Item(3, "Paste"));
                }
                e.extend([
                    M::Sep,
                    M::Item(10, "Sort by Name"),
                    M::Item(11, "Sort by Date Modified"),
                    M::Item(12, "Sort by Size"),
                    M::Item(13, "Sort by Type"),
                    M::Sep,
                    M::Item(4, if self.grid { "View as List" } else { "View as Icons" }),
                    M::Item(5, if self.hidden { "Hide Hidden Items" } else { "Show Hidden Items" }),
                    M::Item(6, "Refresh"),
                    M::Sep,
                    M::Item(7, "Open in Terminal"),
                    M::Item(8, "Copy Folder Path"),
                    M::Item(9, "Folder Properties"),
                ]);
                match menu::show(&e, sx, sy, false) {
                    1 => self.new_folder(),
                    2 => self.new_text(),
                    3 => self.paste(),
                    4 => self.toggle_view(),
                    5 => {
                        self.hidden = !self.hidden;
                        self.load(None);
                    }
                    6 => self.load(None),
                    7 => {
                        let _ = std::process::Command::new(std::env::current_exe().unwrap_or_default()).arg("terminal").arg(&self.cwd).spawn();
                    }
                    8 => clip::set_text(self.hwnd, &self.cwd.to_string_lossy()),
                    9 => appkit::properties(&self.cwd.to_string_lossy()),
                    n @ 10..=13 => self.sort_by([Col::Name, Col::Date, Col::Size, Col::Type][n - 10]),
                    _ => {}
                }
            }
        }
    }

    fn sort_by(&mut self, c: Col) {
        self.sort = if self.sort.0 == c { (c, !self.sort.1) } else { (c, c == Col::Name || c == Col::Type) };
        let keep: Vec<String> = self.selected().iter().filter_map(|p| p.file_name().map(|n| n.to_string_lossy().to_string())).collect();
        self.resort();
        for (vi, ii) in self.view.iter().enumerate() {
            if keep.contains(&self.items[*ii].name) {
                self.sel[vi] = true;
            }
        }
        appkit::redraw(self.hwnd);
    }

    fn toggle_view(&mut self) {
        self.grid = !self.grid;
        self.target = 0.0;
        self.scroll = 0.0;
        appkit::redraw(self.hwnd);
    }

    fn icon_for(&self, it: &Item, big: bool) -> (String, String, u32) {
        let p = it.path.to_string_lossy().to_string();
        if self.cwd.as_os_str().is_empty() {
            return (format!("drive:{p}"), p, 64);
        }
        if it.dir {
            return ("dir".into(), std::env::var("WINDIR").map(|w| format!("{w}\\Web")).unwrap_or(p), 64);
        }
        if matches!(self.place, Place::Zip(..)) {
            return (format!("ext:{}", it.ext), format!("C:\\x.{}", it.ext), 64);
        }
        if big && crate::cfg::b("files_preview_images") && crate::foto::is_image(&it.path) {
            return (format!("t:{p}"), p, 128);
        }
        if OWN_ICON.contains(&it.ext.as_str()) {
            return (format!("f:{p}"), p, 64);
        }
        (format!("ext:{}", it.ext), p, 64)
    }

    fn draw_icon(&self, s: &mut Surface, it: &Item, x: f32, y: f32, size: f32, big: bool) {
        let (key, path, px) = self.icon_for(it, big);
        match ctx::icon(&key, &path, px) {
            Some(img) => {
                // thumbnail foto: pertahankan rasio
                let (w, h) = (img.w as f32, img.h as f32);
                let k = size / w.max(h);
                s.image(&key, &img, x + (size - w * k) / 2.0, y + (size - h * k) / 2.0, w * k, h * k);
            }
            None => gfx::placeholder(s, &it.name, x, y, size),
        }
    }

    fn sidebar(&mut self, s: &mut Surface, h: f32) {
        if side_w() <= 0.0 {
            return;
        }
        crate::ui::side(s, side_w(), h);
        let mut y = TOOL + 4.0;
        let mut section = None;
        for (i, (name, path, g, fav)) in self.side.clone().into_iter().enumerate() {
            let sec = if fav { "Favorites" } else { "Locations" };
            if section != Some(sec) {
                if section.is_some() {
                    y += 10.0;
                }
                s.text(sec, 18.0, y, side_w() - 30.0, 20.0, 11.5, 600, DIM, Align::L);
                y += 24.0;
                section = Some(sec);
            }
            let active = path == self.cwd;
            let hv = self.hover == Some(H_SIDE + i as u32);
            if active {
                s.rrect(10.0, y, side_w() - 20.0, 28.0, 8.0, alpha(FG, 0.11));
            } else if hv {
                s.rrect(10.0, y, side_w() - 20.0, 28.0, 8.0, alpha(FG, 0.05));
            }
            s.glyph(g, 15.0, y, 26.0, 28.0, 14.0, ACCENT);
            s.text(&name, 46.0, y, side_w() - 58.0, 28.0, 13.0, 400, FG, Align::L);
            self.hits.add(H_SIDE + i as u32, 10.0, y, side_w() - 20.0, 28.0);
            y += 29.0;
        }
    }

    fn toolbar(&mut self, s: &mut Surface, w: f32) {
        let left = side_w();
        s.rrect(left, 0.0, w - left, TOOL, 0.0, BG);
        let mut x = if left > 0.0 { left + 14.0 } else { 90.0 };
        s.rrect(x - 3.0, 9.0, 100.0, 34.0, 17.0, alpha(FG, 0.06));
        for (id, g, en) in [(H_BACK, '\u{E72B}', !self.back.is_empty()), (H_FWD, '\u{E72A}', !self.fwd.is_empty()), (H_UP, '\u{E74A}', !self.cwd.as_os_str().is_empty())] {
            appkit::icon_button(s, x, 11.0, 30.0, g, self.hover == Some(id), en);
            self.hits.add(id, x, 11.0, 30.0, 30.0);
            x += 32.0;
        }
        x += 8.0;
        // jalur: tiap bagian bisa diklik
        let right = w - if w - left < 520.0 { 210.0 } else { 270.0 };
        self.hits.add(H_PATHBAR, x, 10.0, right - x, 32.0);
        let mut parts: Vec<(String, PathBuf)> = vec![("This PC".into(), PathBuf::new())];
        let mut acc = PathBuf::new();
        if self.place == Place::Bin {
            parts = vec![("Recycle Bin".into(), PathBuf::from(BIN))];
        }
        for c in self.cwd.components().filter(|_| self.place != Place::Bin) {
            acc.push(c.as_os_str());
            if matches!(c, std::path::Component::RootDir) {
                continue;
            }
            let label = c.as_os_str().to_string_lossy().trim_end_matches('\\').to_string();
            let mut p = acc.clone();
            if label.ends_with(':') {
                p = PathBuf::from(format!("{label}\\"));
                acc = p.clone();
            }
            parts.push((label, p));
        }
        // kalau terlalu panjang, bagian depan dipotong
        let widths: Vec<f32> = parts.iter().enumerate().map(|(i, (l, _))| s.measure(l, 13.0, if i + 1 == parts.len() { 700 } else { 400 }) + 18.0).collect();
        let avail = right - x - 12.0;
        let mut start = 0;
        while widths[start..].iter().sum::<f32>() + (parts.len() - start) as f32 * 14.0 > avail && start + 1 < parts.len() {
            start += 1;
        }
        self.crumbs = parts.iter().map(|p| p.1.clone()).collect();
        let mut cx = x + 6.0;
        for (i, (label, _)) in parts.iter().enumerate().skip(start) {
            if i > start {
                s.glyph('\u{E76C}', cx - 2.0, 10.0, 14.0, 32.0, 9.0, DIM);
                cx += 12.0;
            }
            let bw = widths[i].min((right - 6.0 - cx).max(30.0));
            let id = H_CRUMB + i as u32;
            if self.hover == Some(id) {
                s.rrect(cx, 14.0, bw, 24.0, 6.0, alpha(FG, 0.12));
            }
            let last = i + 1 == parts.len();
            s.text(label, cx + 8.0, 10.0, bw - 16.0, 32.0, 13.0, if last { 700 } else { 400 }, if last { FG } else { DIM }, Align::L);
            self.hits.add(id, cx, 14.0, bw, 24.0);
            cx += bw;
        }
        let mut rx = right + 8.0;
        appkit::icon_button(s, rx, 11.0, 30.0, if self.grid { '\u{E8FD}' } else { '\u{F0E2}' }, self.hover == Some(H_VIEW), true);
        self.hits.add(H_VIEW, rx, 11.0, 30.0, 30.0);
        rx += 32.0;
        let (g, on) = match self.place {
            Place::Bin => ('\u{E74D}', !self.items.is_empty()),
            Place::Zip(..) => ('\u{E8B6}', self.busy.is_none()),
            Place::Dir => ('\u{E8F4}', true),
            Place::Pc => ('\u{E8F4}', false),
        };
        appkit::icon_button(s, rx, 11.0, 30.0, g, self.hover == Some(H_NEWDIR), on);
        self.hits.add(H_NEWDIR, rx, 11.0, 30.0, 30.0);
        rx += 40.0;
        let sw = w - rx - 12.0;
        s.rrect(rx, 11.0, sw, 30.0, 15.0, alpha(FG, if self.filter.is_empty() { 0.06 } else { 0.12 }));
        s.glyph('\u{E721}', rx + 7.0, 10.0, 26.0, 32.0, 12.0, DIM);
        if self.filter.is_empty() {
            s.text("Search", rx + 33.0, 10.0, sw - 42.0, 32.0, 13.0, 400, alpha(DIM, 0.8), Align::L);
        } else {
            s.text(&self.filter, rx + 33.0, 10.0, sw - 42.0, 32.0, 13.0, 400, FG, Align::L);
        }
        self.hits.add(H_SEARCH, rx, 10.0, sw, 32.0);
    }

    fn header(&mut self, s: &mut Surface, w: f32) -> [f32; 4] {
        let x0 = side_w() + 8.0;
        let cw = w - side_w() - 16.0;
        let (dw, sw, tw) = (170.0, 90.0, 170.0);
        let nw = (cw - dw - sw - tw).max(120.0);
        let cols = [x0, x0 + nw, x0 + nw + dw, x0 + nw + dw + sw];
        let y = TOOL;
        s.rrect(side_w(), y, w - side_w(), HEAD, 0.0, BG);
        s.line(side_w(), y + HEAD - 0.5, w, y + HEAD - 0.5, LINE, 1.0);
        for (i, (label, col)) in [("Name", Col::Name), (if self.place == Place::Bin { "Date Deleted" } else { "Date Modified" }, Col::Date), ("Size", Col::Size), (if self.place == Place::Bin { "Original Location" } else { "Type" }, Col::Type)].into_iter().enumerate() {
            let cx = cols[i];
            let ww = if i == 0 { nw } else { [0.0, dw, sw, tw][i] };
            let id = H_COL + i as u32;
            if self.hover == Some(id) {
                s.rrect(cx, y + 2.0, ww - 4.0, HEAD - 4.0, 5.0, alpha(FG, 0.07));
            }
            let lbl = if self.sort.0 == col { format!("{label} {}", if self.sort.1 { "↑" } else { "↓" }) } else { label.to_string() };
            s.text(&lbl, cx + 10.0, y, ww - 14.0, HEAD, 12.0, 600, if self.sort.0 == col { FG } else { DIM }, Align::L);
            self.hits.add(id, cx, y, ww, HEAD);
        }
        cols
    }
}

/// Urutan alami: "file2" sebelum "file10"
fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    let (mut ai, mut bi) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (ai.peek(), bi.peek()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, _) => return std::cmp::Ordering::Less,
            (_, None) => return std::cmp::Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let mut na = String::new();
                while let Some(c) = ai.peek().filter(|c| c.is_ascii_digit()) {
                    na.push(*c);
                    ai.next();
                }
                let mut nb = String::new();
                while let Some(c) = bi.peek().filter(|c| c.is_ascii_digit()) {
                    nb.push(*c);
                    bi.next();
                }
                let o = na.trim_start_matches('0').len().cmp(&nb.trim_start_matches('0').len()).then(na.trim_start_matches('0').cmp(nb.trim_start_matches('0')));
                if o != std::cmp::Ordering::Equal {
                    return o;
                }
            }
            (Some(x), Some(y)) => {
                let o = x.cmp(y);
                if o != std::cmp::Ordering::Equal {
                    return o;
                }
                ai.next();
                bi.next();
            }
        }
    }
}

impl App for Berkas {
    fn settings_changed(&mut self, hwnd: HWND) {
        self.resort();
        appkit::redraw(hwnd);
    }

    fn render(&mut self, s: &mut Surface, w: f32, h: f32) {
        self.size = (w, h);
        self.hits.clear();
        s.rrect(0.0, 0.0, w, h, 0.0, BG);
        let (cx, cy, cw, ch) = self.content_rect();
        let cols = if self.grid { [0.0; 4] } else { self.header(s, w) };
        self.hits.add(H_CONTENT, cx, cy, cw, ch);
        s.clip(cx, cy, cw, ch);
        if let Some(e) = &self.error {
            s.text(e, cx, cy + 40.0, cw, 30.0, 14.0, 400, DIM, Align::C);
        } else if self.view.is_empty() {
            let msg = if self.filter.is_empty() { if self.place == Place::Bin { "The Recycle Bin is empty." } else { "This folder is empty." } } else { "No items match your search." };
            s.text(msg, cx, cy + 40.0, cw, 30.0, 14.0, 400, DIM, Align::C);
        }
        let n = self.view.len();
        let (first, last) = if self.grid {
            let c = self.cols();
            ((((self.scroll - 8.0) / CELL_H).floor().max(0.0) as usize) * c, ((((self.scroll + ch) / CELL_H).ceil() as usize + 1) * c).min(n))
        } else {
            ((((self.scroll - 4.0) / row_h()).floor().max(0.0)) as usize, (((self.scroll + ch) / row_h()).ceil() as usize + 1).min(n))
        };
        for i in first.min(n)..last {
            let it = self.items[self.view[i]].clone();
            let (ix, iy, iw, ih) = self.item_pos(i);
            let y = cy + iy - self.scroll;
            let selected = self.sel[i];
            let hv = self.hover_item == Some(i);
            if self.grid {
                if selected {
                    s.rrect(ix + 18.0, y + 2.0, iw - 36.0, 76.0, 10.0, alpha(FG, 0.13));
                } else if hv {
                    s.rrect(ix + 18.0, y + 2.0, iw - 36.0, 76.0, 10.0, alpha(FG, 0.06));
                }
                self.draw_icon(s, &it, ix + (iw - 64.0) / 2.0, y + 8.0, 64.0, true);
                let tw = s.measure(&shown(&it), 12.5, 500).min(iw - 10.0) + 12.0;
                if selected {
                    s.rrect(ix + (iw - tw) / 2.0, y + 82.0, tw, 22.0, 6.0, ACCENT);
                }
                s.text(&shown(&it), ix + 5.0, y + 82.0, iw - 10.0, 22.0, 12.5, 500, if selected { crate::gfx::on_accent() } else { FG }, Align::C);
            } else {
                if selected {
                    s.rrect(ix, y, iw, ih - 1.0, 6.0, ACCENT);
                } else if hv {
                    s.rrect(ix, y, iw, ih - 1.0, 6.0, alpha(FG, 0.06));
                } else if i % 2 == 1 {
                    s.rrect(ix, y, iw, ih - 1.0, 6.0, alpha(FG, 0.025));
                }
                self.draw_icon(s, &it, ix + 8.0, y + 5.0, 20.0, false);
                let ink = if selected { crate::gfx::on_accent() } else { FG };
                let dim = if selected { alpha(ink, 0.85) } else { DIM };
                s.text(&shown(&it), ix + 36.0, y, cols[1] - ix - 44.0, ih, 13.0, 400, ink, Align::L);
                if !it.dir || it.time != 0 {
                    s.text(&fmt_time(it.time), cols[1] + 10.0, y, 160.0, ih, 12.5, 400, dim, Align::L);
                }
                if !it.dir {
                    s.text(&fmt_size(it.size), cols[2] + 10.0, y, 80.0, ih, 12.5, 400, dim, Align::L);
                } else if it.size > 0 {
                    s.text(&fmt_size(it.size), cols[2] + 10.0, y, 80.0, ih, 12.5, 400, dim, Align::L);
                }
                let t = self.type_name(&it);
                s.text(&t, cols[3] + 10.0, y, 160.0, ih, 12.5, 400, dim, Align::L);
            }
        }
        s.unclip();
        // batang gulir tipis
        let max = self.max_scroll();
        if max > 0.0 {
            let total = self.content_height();
            let bh = (ch * ch / total).max(30.0);
            let by = cy + (ch - bh) * (self.scroll / max);
            s.rrect(w - 7.0, by, 4.0, bh, 2.0, alpha(FG, 0.25));
        }
        self.sidebar(s, h);
        self.toolbar(s, w);
        if let Some(p) = &self.pick {
            let py = h - PICK_H;
            s.rrect(side_w(), py, w - side_w(), PICK_H, 0.0, SIDEBAR);
            s.line(side_w(), py + 0.5, w, py + 0.5, LINE, 1.0);
            let label = if p.save { "Save" } else if p.folder { "Choose" } else { "Open" };
            let ok = if p.save { !p.name.trim().is_empty() && self.place == Place::Dir } else { p.folder && self.place == Place::Dir || self.sel.iter().any(|s| *s) };
            appkit::button(s, w - 112.0, py + 14.0, 96.0, 32.0, label, self.hover == Some(H_PICK_OK), true, ok);
            appkit::button(s, w - 216.0, py + 14.0, 96.0, 32.0, "Cancel", self.hover == Some(H_PICK_NO), false, true);
            self.hits.add(H_PICK_OK, w - 112.0, py + 14.0, 96.0, 32.0);
            self.hits.add(H_PICK_NO, w - 216.0, py + 14.0, 96.0, 32.0);
            let fx = side_w() + 16.0;
            if p.save {
                let fw = (w - 236.0 - fx - 56.0).max(100.0);
                s.text("Name:", fx, py + 14.0, 50.0, 32.0, 13.0, 600, FG, Align::L);
                s.rrect(fx + 52.0, py + 14.0, fw, 32.0, 8.0, alpha(FG, 0.08));
                if p.typing {
                    s.rrect_line(fx + 52.5, py + 14.5, fw - 1.0, 31.0, 7.5, ACCENT, 1.5);
                }
                s.text(&p.name, fx + 62.0, py + 14.0, fw - 20.0, 32.0, 13.5, 400, FG, Align::L);
                if p.typing {
                    let tw = s.measure(&p.name, 13.5, 400).min(fw - 24.0);
                    s.rrect(fx + 63.0 + tw, py + 21.0, 1.5, 18.0, 0.5, ACCENT);
                }
                self.hits.add(H_PICK_NAME, fx + 52.0, py + 14.0, fw, 32.0);
            } else {
                let t = if p.folder { "Choose a folder".to_string() } else if p.exts.is_empty() { "All files".into() } else { p.exts.iter().take(8).map(|e| format!(".{e}")).collect::<Vec<_>>().join("  ") };
                s.text(&t, fx, py + 14.0, w - 236.0 - fx, 32.0, 12.5, 400, DIM, Align::L);
            }
        }
        let sy = h - STATUS - if self.pick.is_some() { PICK_H } else { 0.0 };
        s.rrect(side_w(), sy, w - side_w(), STATUS, 0.0, BG);
        s.line(side_w(), sy + 0.5, w, sy + 0.5, LINE, 1.0);
        let nsel = self.sel.iter().filter(|s| **s).count();
        let st = if nsel > 0 {
            let bytes: u64 = self.view.iter().enumerate().filter(|(i, _)| self.sel[*i]).map(|(_, ii)| self.items[*ii].size).sum();
            format!("{nsel} of {} selected   {}", self.view.len(), if bytes > 0 { fmt_size(bytes) } else { String::new() })
        } else {
            format!("{} items", self.view.len())
        };
        let st = self.busy.map(|b| b.to_string()).unwrap_or(st);
        s.text(&st, side_w() + 14.0, sy, 400.0, STATUS, 12.0, 400, DIM, Align::L);
        s.text(&self.free, w - 314.0, sy, 300.0, STATUS, 12.0, 400, DIM, Align::R);
    }

    fn tick(&mut self) -> bool {
        let d = self.target - self.scroll;
        if d.abs() > 0.5 {
            self.scroll += d * 0.3;
            true
        } else {
            self.scroll = self.target;
            false
        }
    }

    fn resized(&mut self, _w: f32, _h: f32) {
        self.target = self.target.min(self.max_scroll());
        self.scroll = self.scroll.min(self.max_scroll());
        if self.editing != Edit::None {
            self.finish_edit(false);
        }
    }

    fn handle(&mut self, hwnd: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match m {
            WM_CTLCOLOREDIT => unsafe {
                let dc = HDC(wp.0 as _);
                let bg = appkit::colorref(crate::gfx::rgb(0x383838));
                SetTextColor(dc, appkit::colorref(FG));
                SetBkColor(dc, bg);
                static mut BRUSH: (HBRUSH, u32) = (HBRUSH(std::ptr::null_mut()), 0);
                #[allow(static_mut_refs)]
                if BRUSH.0.is_invalid() || BRUSH.1 != bg.0 {
                    if !BRUSH.0.is_invalid() {
                        let _ = DeleteObject(BRUSH.0.into());
                    }
                    BRUSH = (CreateSolidBrush(bg), bg.0);
                }
                Some(LRESULT(BRUSH.0 .0 as isize))
            },
            WM_EDIT_KEY => {
                let commit = VIRTUAL_KEY(wp.0 as u16) == VK_RETURN;
                self.finish_edit(commit);
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_DONE => {
                let r = unsafe { Box::from_raw(lp.0 as *mut Result<Option<PathBuf>, String>) };
                self.busy = None;
                match *r {
                    Ok(Some(p)) if p.is_file() => open_path(&p),
                    Ok(Some(p)) if p.is_dir() && self.place != Place::Dir => self.navigate(p, true),
                    Ok(Some(p)) => self.load(p.file_name().map(|n| vec![n.to_string_lossy().to_string()])),
                    Ok(None) => self.load(None),
                    Err(e) => appkit::warn(hwnd, &e),
                }
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_WATCH => {
                unsafe { SetTimer(Some(hwnd), T_WATCH, 200, None) };
                Some(LRESULT(0))
            }
            WM_TIMER if wp.0 == T_WATCH => {
                unsafe {
                    let _ = KillTimer(Some(hwnd), T_WATCH);
                }
                if self.editing == Edit::None {
                    let keep: Vec<String> = self.selected().iter().filter_map(|p| p.file_name().map(|n| n.to_string_lossy().to_string())).collect();
                    let (sc, tg) = (self.scroll, self.target);
                    self.load(Some(keep));
                    self.scroll = sc.min(self.max_scroll());
                    self.target = tg.min(self.max_scroll());
                }
                Some(LRESULT(0))
            }
            WM_MOUSEWHEEL => {
                let d = ((wp.0 >> 16) & 0xffff) as i16 as f32 / 120.0;
                self.target = (self.target - d * row_h() * 3.0).clamp(0.0, self.max_scroll());
                ctx::animate();
                Some(LRESULT(0))
            }
            WM_MOUSEMOVE => {
                let (x, y) = appkit::mouse(lp);
                let h = self.hits.at(x, y);
                let hi = if h == Some(H_CONTENT) { self.index_at(x, y) } else { None };
                if h != self.hover || hi != self.hover_item {
                    self.hover = h;
                    self.hover_item = hi;
                    appkit::redraw(hwnd);
                }
                let mut t = windows::Win32::UI::Input::KeyboardAndMouse::TRACKMOUSEEVENT { cbSize: 16 + std::mem::size_of::<usize>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                unsafe {
                    let _ = TrackMouseEvent(&mut t);
                }
                Some(LRESULT(0))
            }
            gfx::WM_MOUSELEAVE => {
                self.hover = None;
                self.hover_item = None;
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                if self.editing != Edit::None {
                    self.finish_edit(true);
                }
                unsafe {
                    let _ = SetFocus(Some(hwnd));
                }
                let (x, y) = appkit::mouse(lp);
                let dbl = m == WM_LBUTTONDBLCLK;
                if let Some(p) = &mut self.pick {
                    p.typing = p.save && matches!(self.hits.at(x, y), Some(H_PICK_NAME | H_PICK_OK));
                }
                match self.hits.at(x, y) {
                    Some(H_CONTENT) => {
                        let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
                        let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
                        match self.index_at(x, y) {
                            Some(i) if dbl => self.open_index(i),
                            Some(i) if ctrl => {
                                self.sel[i] = !self.sel[i];
                                self.focus = i;
                                self.anchor = i;
                            }
                            Some(i) if shift => {
                                let (a, b) = (self.anchor.min(i), self.anchor.max(i));
                                self.sel.iter_mut().enumerate().for_each(|(j, s)| *s = j >= a && j <= b);
                                self.focus = i;
                            }
                            Some(i) => {
                                // klik lagi pada item yang sudah dipilih: ganti nama
                                let was = self.sel[i] && self.sel.iter().filter(|s| **s).count() == 1;
                                let slow = self.press.map(|p| p.2.elapsed().as_millis() > 500 && p.2.elapsed().as_millis() < 2000).unwrap_or(false);
                                self.select_only(i);
                                let it = &self.items[self.view[i]];
                                if let Some(p) = self.pick.as_mut().filter(|p| p.save && !it.dir) {
                                    p.name = it.name.clone();
                                }
                                if was && slow && self.place == Place::Dir && self.pick.is_none() {
                                    self.start_edit(Edit::Rename(i));
                                }
                            }
                            None => self.sel.iter_mut().for_each(|s| *s = false),
                        }
                        self.press = Some((x, y, Instant::now()));
                    }
                    Some(H_PATHBAR) => self.start_edit(Edit::Path),
                    Some(H_SEARCH) => {}
                    _ => {}
                }
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                let (x, y) = appkit::mouse(lp);
                match self.hits.at(x, y) {
                    Some(H_BACK) => self.go_back(),
                    Some(H_FWD) => self.go_fwd(),
                    Some(H_UP) => self.up(),
                    Some(H_VIEW) => self.toggle_view(),
                    Some(H_NEWDIR) => match self.place.clone() {
                        Place::Bin => self.empty_bin(),
                        Place::Zip(z, _) => self.extract_all(&z),
                        _ => self.new_folder(),
                    },
                    Some(H_PICK_OK) => self.pick_done(),
                    Some(H_PICK_NO) => unsafe {
                        let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                    },
                    Some(id) if (H_CRUMB..H_SIDE).contains(&id) => {
                        if let Some(p) = self.crumbs.get((id - H_CRUMB) as usize).cloned() {
                            self.navigate(p, true);
                        }
                    }
                    Some(id) if (H_SIDE..H_COL).contains(&id) => {
                        if let Some((_, p, _, _)) = self.side.get((id - H_SIDE) as usize).cloned() {
                            self.navigate(p, true);
                        }
                    }
                    Some(id) if (H_COL..H_CONTENT).contains(&id) => self.sort_by([Col::Name, Col::Date, Col::Size, Col::Type][(id - H_COL) as usize]),
                    _ => {}
                }
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_XBUTTONUP => {
                if (wp.0 >> 16) & 0xffff == 1 {
                    self.go_back();
                } else {
                    self.go_fwd();
                }
                Some(LRESULT(1))
            }
            WM_RBUTTONUP => {
                let (x, y) = appkit::mouse(lp);
                if self.hits.at(x, y) == Some(H_CONTENT) {
                    let mut p = POINT::default();
                    unsafe {
                        let _ = GetCursorPos(&mut p);
                    }
                    let idx = self.index_at(x, y);
                    self.context(idx, p.x, p.y);
                    appkit::redraw(hwnd);
                }
                Some(LRESULT(0))
            }
            WM_KEYDOWN => {
                let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
                let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
                let cols = if self.grid { self.cols() as i32 } else { 1 };
                let page = ((self.content_rect().3 / if self.grid { CELL_H } else { row_h() }) as i32).max(1) * cols;
                if self.pick.is_some() {
                    match VIRTUAL_KEY(wp.0 as u16) {
                        VK_ESCAPE if self.filter.is_empty() => {
                            unsafe {
                                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                            }
                            return Some(LRESULT(0));
                        }
                        VK_RETURN => {
                            let f = self.focus;
                            if self.pick.as_ref().map(|p| p.typing).unwrap_or(false) || !self.sel.get(f).copied().unwrap_or(false) {
                                self.pick_done();
                            } else {
                                self.open_index(f);
                            }
                            return Some(LRESULT(0));
                        }
                        VK_BACK | VK_DELETE if self.pick.as_ref().map(|p| p.typing).unwrap_or(false) => return Some(LRESULT(0)),
                        _ => {}
                    }
                }
                match VIRTUAL_KEY(wp.0 as u16) {
                    VK_DOWN => self.move_focus(cols, shift),
                    VK_UP => self.move_focus(-cols, shift),
                    VK_RIGHT if self.grid => self.move_focus(1, shift),
                    VK_LEFT if self.grid => self.move_focus(-1, shift),
                    VK_NEXT => self.move_focus(page, shift),
                    VK_PRIOR => self.move_focus(-page, shift),
                    VK_HOME => self.move_focus(-(self.view.len() as i32), shift),
                    VK_END => self.move_focus(self.view.len() as i32, shift),
                    VK_RETURN => {
                        let f = self.focus;
                        if self.sel.get(f).copied().unwrap_or(false) {
                            self.open_index(f);
                        }
                    }
                    VK_BACK => {
                        if self.filter.is_empty() {
                            self.up();
                        }
                    }
                    VK_DELETE => self.delete(),
                    VK_F2 => {
                        let f = self.focus;
                        if self.sel.get(f).copied().unwrap_or(false) {
                            self.start_edit(Edit::Rename(f));
                        }
                    }
                    VK_F5 => self.load(None),
                    VK_ESCAPE => {
                        if !self.filter.is_empty() {
                            self.filter.clear();
                            self.resort();
                        } else {
                            self.sel.iter_mut().for_each(|s| *s = false);
                        }
                        appkit::redraw(hwnd);
                    }
                    VK_A if ctrl => {
                        self.sel.iter_mut().for_each(|s| *s = true);
                        appkit::redraw(hwnd);
                    }
                    VK_C if ctrl && shift => clip::set_text(hwnd, &self.selected_str().join("\r\n")),
                    VK_C if ctrl => self.copy_selection(false),
                    VK_X if ctrl => self.copy_selection(true),
                    VK_V if ctrl => self.paste(),
                    VK_N if ctrl && shift => self.new_folder(),
                    VK_N if ctrl => {
                        let _ = std::process::Command::new(std::env::current_exe().unwrap_or_default()).arg("files").arg(&self.cwd).spawn();
                    }
                    VK_H if ctrl => {
                        self.hidden = !self.hidden;
                        self.load(None);
                    }
                    VK_L if ctrl => self.start_edit(Edit::Path),
                    VK_1 if ctrl => {
                        if self.grid {
                            self.toggle_view()
                        }
                    }
                    VK_2 if ctrl => {
                        if !self.grid {
                            self.toggle_view()
                        }
                    }
                    _ => return None,
                }
                Some(LRESULT(0))
            }
            WM_SYSKEYDOWN => {
                match VIRTUAL_KEY(wp.0 as u16) {
                    VK_LEFT => self.go_back(),
                    VK_RIGHT => self.go_fwd(),
                    VK_UP => self.up(),
                    _ => return None,
                }
                Some(LRESULT(0))
            }
            WM_CHAR => {
                let c = wp.0 as u32;
                if let Some(p) = self.pick.as_mut().filter(|p| p.typing) {
                    if c == 8 {
                        p.name.pop();
                    } else if c >= 32 && c != 127 {
                        p.name.extend(char::from_u32(c));
                    } else if c == 22 {
                        p.name.extend(clip::get_text(hwnd).unwrap_or_default().chars().filter(|c| !c.is_control()));
                    }
                    appkit::redraw(hwnd);
                    return Some(LRESULT(0));
                }
                if c == 8 {
                    if self.filter.pop().is_some() {
                        self.resort();
                    }
                } else if c >= 32 && c != 127 {
                    if unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0 {
                        return Some(LRESULT(0));
                    }
                    if let Some(ch) = char::from_u32(c) {
                        self.filter.push(ch);
                        self.resort();
                        if !self.view.is_empty() {
                            self.select_only(0);
                        }
                    }
                } else {
                    return Some(LRESULT(0));
                }
                self.target = 0.0;
                ctx::animate();
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_DROPFILES => {
                let drop = HDROP(wp.0 as _);
                let n = unsafe { DragQueryFileW(drop, u32::MAX, None) };
                let mut files = Vec::new();
                for i in 0..n {
                    let mut buf = [0u16; 1024];
                    let len = unsafe { DragQueryFileW(drop, i, Some(&mut buf)) };
                    files.push(String::from_utf16_lossy(&buf[..len as usize]));
                }
                unsafe { DragFinish(drop) };
                if self.place == Place::Dir && !files.is_empty() {
                    fileops::copy(hwnd, &files, &self.cwd.to_string_lossy());
                    self.load(Some(files.iter().filter_map(|f| Path::new(f).file_name().map(|n| n.to_string_lossy().to_string())).collect()));
                }
                Some(LRESULT(0))
            }
            _ => None,
        }
    }
}

/// Pantau perubahan folder di thread terpisah; kabari jendela kalau ada yang berubah
fn start_watch(hwnd: HWND, path: Arc<Mutex<PathBuf>>, gen: Arc<AtomicU64>) {
    let raw = hwnd.0 as isize;
    std::thread::spawn(move || loop {
        let my = gen.load(Ordering::Acquire);
        let p = path.lock().unwrap().clone();
        if p.as_os_str().is_empty() {
            std::thread::sleep(std::time::Duration::from_millis(300));
            continue;
        }
        let w = wide(&p.to_string_lossy());
        let Ok(h) = (unsafe { FindFirstChangeNotificationW(PCWSTR(w.as_ptr()), false, FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_SIZE | FILE_NOTIFY_CHANGE_LAST_WRITE) }) else {
            std::thread::sleep(std::time::Duration::from_millis(500));
            continue;
        };
        loop {
            let r = unsafe { WaitForSingleObject(h, 300) };
            if unsafe { !IsWindow(Some(HWND(raw as _))).as_bool() } {
                unsafe {
                    let _ = FindCloseChangeNotification(h);
                }
                return;
            }
            if gen.load(Ordering::Acquire) != my {
                break;
            }
            if r == WAIT_OBJECT_0 {
                unsafe {
                    let _ = PostMessageW(Some(HWND(raw as _)), WM_WATCH, WPARAM(0), LPARAM(0));
                    if FindNextChangeNotification(h).is_err() {
                        break;
                    }
                }
            }
        }
        unsafe {
            let _ = FindCloseChangeNotification(h);
        }
    });
}

/// `rusted.exe pick open|save|folder <answer file> <extensions> <name>`
pub fn pick(a: &[String]) {
    let get = |i: usize| a.get(i).cloned().unwrap_or_default();
    let (mode, name) = (get(0), get(3));
    let exts: Vec<String> = get(2).split(';').map(|e| e.trim().trim_start_matches("*.").trim_start_matches('*').to_lowercase()).filter(|e| !e.is_empty()).collect();
    let p = Pick { save: mode == "save", folder: mode == "folder", ext: exts.first().cloned().unwrap_or_default(), exts, typing: mode == "save", name, out: PathBuf::from(get(1)) };
    start(None, Some(p));
}

pub fn main(arg: Option<String>) {
    start(arg, None);
}

fn start(arg: Option<String>, pick: Option<Pick>) {
    let (title, w, h) = match &pick {
        None => ("Files", 1120.0, 700.0),
        Some(p) if p.save => ("Save As", 880.0, 580.0),
        Some(p) if p.folder => ("Choose a Folder", 880.0, 580.0),
        Some(_) => ("Open", 880.0, 580.0),
    };
    appkit::run(Spec { kind: Kind::Files, title: title.into(), w, h, min: (640.0, 380.0), resizable: true }, |hwnd| {
        PARENT.with(|p| p.set(hwnd.0 as isize));
        unsafe { DragAcceptFiles(hwnd, true) };
        let home = PathBuf::from(std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\".into()));
        let mut side = vec![("Home".to_string(), home.clone(), '\u{E80F}', true)];
        for (name, id, g) in [
            ("Desktop", FOLDERID_Desktop, '\u{E8FC}'),
            ("Downloads", FOLDERID_Downloads, '\u{E896}'),
            ("Documents", FOLDERID_Documents, '\u{E8A5}'),
            ("Pictures", FOLDERID_Pictures, '\u{EB9F}'),
            ("Music", FOLDERID_Music, '\u{EC4F}'),
            ("Videos", FOLDERID_Videos, '\u{E714}'),
        ] {
            if let Some(p) = known(&id) {
                side.push((name.into(), p, g, true));
            }
        }
        side.push(("This PC".into(), PathBuf::new(), '\u{E7F8}', false));
        for d in drives() {
            side.push((d.name.clone(), d.path.clone(), '\u{EDA2}', false));
        }
        side.push(("Recycle Bin".into(), PathBuf::from(BIN), '\u{E74D}', false));
        let gen = Arc::new(AtomicU64::new(0));
        let wpath = Arc::new(Mutex::new(PathBuf::new()));
        start_watch(hwnd, wpath.clone(), gen.clone());
        let mut b = Berkas {
            hwnd,
            cwd: PathBuf::new(),
            items: Vec::new(),
            view: Vec::new(),
            sel: Vec::new(),
            anchor: 0,
            focus: 0,
            back: Vec::new(),
            fwd: Vec::new(),
            sort: (Col::Name, true),
            grid: crate::cfg::s("files_view") == "grid",
            hidden: crate::cfg::b("files_hidden"),
            filter: String::new(),
            scroll: 0.0,
            target: 0.0,
            hits: Hits::default(),
            hover: None,
            hover_item: None,
            side,
            crumbs: Vec::new(),
            edit: HWND::default(),
            editing: Edit::None,
            size: (1120.0, 700.0),
            types: HashMap::new(),
            free: String::new(),
            watch_gen: gen,
            watch_path: wpath,
            error: None,
            press: None,
            place: Place::Pc,
            zip: None,
            busy: None,
            pick,
        };
        let start_dir = match crate::cfg::s("files_start").as_str() {
            "thispc" => PathBuf::new(),
            "desktop" => known(&FOLDERID_Desktop).unwrap_or(home.clone()),
            "downloads" => known(&FOLDERID_Downloads).unwrap_or(home.clone()),
            "documents" => known(&FOLDERID_Documents).unwrap_or(home.clone()),
            _ => home,
        };
        // Open and Save dialogs start in the folder used last
        let last = crate::cfg::dir().join("lastdir.txt");
        let start_dir = if b.pick.is_some() { std::fs::read_to_string(last).ok().map(PathBuf::from).filter(|p| p.is_dir()).or_else(|| known(&FOLDERID_Documents)).unwrap_or(start_dir) } else { start_dir };
        // a folder given by Windows may be quoted or end with a backslash
        let arg = arg.map(|a| a.trim().trim_matches('"').to_string()).filter(|a| !a.is_empty());
        let start = match arg {
            // virtual folders (Control Panel, Recycle Bin, ...) stay in File Explorer
            Some(a) if a.eq_ignore_ascii_case("recyclebin") || a.to_lowercase().contains("645ff040") || a.eq_ignore_ascii_case("shell:RecycleBinFolder") => PathBuf::from(BIN),
            Some(a) if a.starts_with("::") || a.to_lowercase().starts_with("shell:") => {
                let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
                let _ = std::process::Command::new(format!("{windir}\\explorer.exe")).arg(&a).spawn();
                std::process::exit(0);
            }
            Some(a) => PathBuf::from(a),
            None => start_dir,
        };
        if start.is_file() && !matches!(place_of(&start), Place::Zip(..)) {
            let name = start.file_name().map(|n| n.to_string_lossy().to_string());
            b.navigate(start.parent().map(|p| p.to_path_buf()).unwrap_or_default(), false);
            if let Some(n) = name {
                b.load(Some(vec![n]));
            }
        } else {
            b.navigate(start, false);
        }
        Box::new(b)
    });
}
