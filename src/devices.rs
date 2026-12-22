//! Device Manager: hardware grouped by class in collapsible sections, problem badges,
//! and a details panel with properties, enable or disable, and a hardware scan.
use crate::appkit::{self, App, Spec, BG, LINE};
use crate::ctx;
use crate::gfx::{alpha, rgb, Align, Color, Surface, ACCENT, DIM, FG};
use crate::icons::{self, Kind};
use crate::ui::{self, Input, Kit, T_BODY, T_SMALL};
use std::collections::{BTreeMap, HashSet};
use windows::core::{GUID, HSTRING, PCWSTR};
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Foundation::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone)]
struct Device {
    name: String,
    class: String,
    mfg: String,
    driver: String,
    location: String,
    id: String,
    started: bool,
    problem: u32,
}

impl Device {
    fn disabled(&self) -> bool {
        self.problem == CM_PROB_DISABLED.0
    }
    fn status(&self) -> (&'static str, Color) {
        if self.disabled() {
            ("Disabled", DIM)
        } else if self.problem != 0 {
            ("Needs attention", ui::ORANGE)
        } else if self.started {
            ("Working properly", ui::GREEN)
        } else {
            ("Not started", DIM)
        }
    }
}

const H_SEARCH: u32 = 1;
const H_FILTER: u32 = 10;
const H_SCAN: u32 = 20;
const H_PROPS: u32 = 21;
const H_TOGGLE: u32 = 22;
const H_UPDATE: u32 = 23;
const H_CLASS: u32 = 1000;
const H_DEV: u32 = 100_000;
const WM_LOADED: u32 = WM_APP + 70;

struct Devices {
    hwnd: HWND,
    kit: Kit,
    list: Vec<Device>,
    loading: bool,
    open: HashSet<String>,
    sel: Option<usize>,
    filter: usize,
    search: Input,
    /// animated height of each open class (0..1)
    grow: BTreeMap<String, f32>,
}

fn class_glyph(c: &str) -> (char, u32) {
    let c = c.to_lowercase();
    let map: [(&str, char, u32); 22] = [
        ("audio", '\u{E767}', 0xff375f),
        ("sound", '\u{E767}', 0xff375f),
        ("batter", '\u{EBA6}', 0x30d158),
        ("bluetooth", '\u{E702}', 0x0a84ff),
        ("camera", '\u{E722}', 0x8e8e93),
        ("imaging", '\u{E722}', 0x8e8e93),
        ("computer", '\u{E7F8}', 0x0a84ff),
        ("disk", '\u{EDA2}', 0x8e8e93),
        ("storage", '\u{EDA2}', 0x8e8e93),
        ("display", '\u{E7F4}', 0xff9f0a),
        ("monitor", '\u{E7F4}', 0xff9f0a),
        ("firmware", '\u{E9F5}', 0x5e5ce6),
        ("human interface", '\u{E961}', 0x64d2ff),
        ("keyboard", '\u{E765}', 0x8e8e93),
        ("mice", '\u{E962}', 0x8e8e93),
        ("network", '\u{E968}', 0x0a84ff),
        ("print", '\u{E749}', 0x5e5ce6),
        ("processor", '\u{E950}', 0x30d158),
        ("security", '\u{E72E}', 0x30d158),
        ("software", '\u{E74C}', 0xbf5af2),
        ("system", '\u{E770}', 0x8e8e93),
        ("universal serial", '\u{E88E}', 0x64d2ff),
    ];
    for (k, g, col) in map {
        if c.contains(k) {
            return (g, col);
        }
    }
    ('\u{E772}', 0x8e8e93)
}

fn prop(set: HDEVINFO, d: &SP_DEVINFO_DATA, p: SETUP_DI_REGISTRY_PROPERTY) -> String {
    let mut buf = [0u8; 1024];
    unsafe {
        if SetupDiGetDeviceRegistryPropertyW(set, d, p, None, Some(&mut buf), None).is_err() {
            return String::new();
        }
    }
    let w: Vec<u16> = buf.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    String::from_utf16_lossy(&w[..w.iter().position(|c| *c == 0).unwrap_or(w.len())]).trim().to_string()
}

fn enumerate() -> Vec<Device> {
    let mut out = Vec::new();
    unsafe {
        let Ok(set) = SetupDiGetClassDevsW(None, PCWSTR::null(), None, DIGCF_PRESENT | DIGCF_ALLCLASSES) else { return out };
        let mut classes: BTreeMap<u128, String> = BTreeMap::new();
        let mut i = 0;
        loop {
            let mut d = SP_DEVINFO_DATA { cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32, ..Default::default() };
            if SetupDiEnumDeviceInfo(set, i, &mut d).is_err() {
                break;
            }
            i += 1;
            let mut name = prop(set, &d, SPDRP_FRIENDLYNAME);
            if name.is_empty() {
                name = prop(set, &d, SPDRP_DEVICEDESC);
            }
            if name.is_empty() {
                continue;
            }
            let g = d.ClassGuid.to_u128();
            let class = classes
                .entry(g)
                .or_insert_with(|| {
                    let mut b = [0u16; 256];
                    if SetupDiGetClassDescriptionW(&d.ClassGuid, &mut b, None).is_ok() {
                        String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(0)])
                    } else {
                        "Other devices".into()
                    }
                })
                .clone();
            let mut idb = [0u16; 512];
            let id = if SetupDiGetDeviceInstanceIdW(set, &d, Some(&mut idb), None).is_ok() { String::from_utf16_lossy(&idb[..idb.iter().position(|c| *c == 0).unwrap_or(0)]) } else { String::new() };
            let mut st = CM_DEVNODE_STATUS_FLAGS(0);
            let mut pr = CM_PROB(0);
            let _ = CM_Get_DevNode_Status(&mut st, &mut pr, d.DevInst, 0);
            out.push(Device {
                name,
                class: if class.is_empty() { "Other devices".into() } else { class },
                mfg: prop(set, &d, SPDRP_MFG),
                driver: prop(set, &d, SPDRP_DRIVER),
                location: prop(set, &d, SPDRP_LOCATION_INFORMATION),
                id,
                started: st.0 & DN_STARTED.0 != 0,
                problem: if st.0 & DN_HAS_PROBLEM.0 != 0 { pr.0 } else { 0 },
            });
        }
        let _ = SetupDiDestroyDeviceInfoList(set);
    }
    out.sort_by(|a, b| a.class.to_lowercase().cmp(&b.class.to_lowercase()).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    out
}

fn elevated(exe: &str, args: &str) {
    use windows::Win32::UI::Shell::ShellExecuteW;
    unsafe {
        ShellExecuteW(None, &HSTRING::from("runas"), &HSTRING::from(exe), &HSTRING::from(args), PCWSTR::null(), SW_HIDE);
    }
}

impl Devices {
    fn load(&mut self) {
        self.loading = true;
        let h = self.hwnd.0 as isize;
        std::thread::spawn(move || {
            let l = Box::new(enumerate());
            unsafe {
                let _ = PostMessageW(Some(HWND(h as _)), WM_LOADED, WPARAM(0), LPARAM(Box::into_raw(l) as isize));
            }
        });
    }

    fn visible(&self, d: &Device) -> bool {
        let q = self.search.text.to_lowercase();
        let pass = match self.filter {
            1 => d.problem != 0 && !d.disabled(),
            2 => d.disabled(),
            _ => true,
        };
        pass && (q.is_empty() || d.name.to_lowercase().contains(&q) || d.class.to_lowercase().contains(&q) || d.mfg.to_lowercase().contains(&q))
    }

    fn groups(&self) -> Vec<(String, Vec<usize>)> {
        let mut g: Vec<(String, Vec<usize>)> = Vec::new();
        for (i, d) in self.list.iter().enumerate() {
            if !self.visible(d) {
                continue;
            }
            match g.last_mut() {
                Some((c, v)) if *c == d.class => v.push(i),
                _ => g.push((d.class.clone(), vec![i])),
            }
        }
        g
    }

    fn details(&mut self, s: &mut Surface, x: f32, y: f32, w: f32, h: f32) {
        s.rrect(x, y, w, h, 16.0, alpha(FG, 0.04));
        s.rrect_line(x + 0.5, y + 0.5, w - 1.0, h - 1.0, 15.5, alpha(FG, 0.06), 1.0);
        let Some(d) = self.sel.and_then(|i| self.list.get(i)).cloned() else {
            s.glyph('\u{E772}', x, y + h / 2.0 - 70.0, w, 60.0, 40.0, alpha(DIM, 0.5));
            s.text("Select a device", x, y + h / 2.0 - 4.0, w, 22.0, T_BODY, 600, FG, Align::C);
            s.text("Its status and driver appear here.", x, y + h / 2.0 + 18.0, w, 20.0, T_SMALL, 400, DIM, Align::C);
            return;
        };
        let (g, c) = class_glyph(&d.class);
        let col = rgb(c);
        s.raw = true;
        s.grad(x + 22.0, y + 24.0, 56.0, 56.0, 15.0, (col.0 * 0.9 + 0.1, col.1 * 0.9 + 0.1, col.2 * 0.9 + 0.1, 1.0), (col.0 * 0.55, col.1 * 0.55, col.2 * 0.55, 1.0));
        s.glyph(g, x + 22.0, y + 24.0, 56.0, 56.0, 24.0, rgb(0xffffff));
        s.raw = false;
        let th = s.text_block(&d.name, x + 22.0, y + 96.0, w - 44.0, ui::T_TITLE - 2.0, 700, FG, true);
        let mut yy = y + 100.0 + th;
        s.text(&d.class, x + 22.0, yy, w - 44.0, 18.0, T_SMALL, 500, DIM, Align::L);
        yy += 30.0;
        let (st, sc) = d.status();
        s.rrect(x + 22.0, yy, w - 44.0, 40.0, 10.0, alpha(sc, 0.14));
        s.circle(x + 40.0, yy + 20.0, 5.0, sc);
        s.text(st, x + 54.0, yy, w - 80.0, 40.0, T_BODY, 600, FG, Align::L);
        if d.problem != 0 && !d.disabled() {
            s.text(&format!("Code {}", d.problem), x + 22.0, yy, w - 58.0, 40.0, T_SMALL, 500, DIM, Align::R);
        }
        yy += 58.0;
        for (l, v) in [("Manufacturer", d.mfg.as_str()), ("Location", d.location.as_str()), ("Driver key", d.driver.as_str()), ("Instance path", d.id.as_str())] {
            if v.is_empty() {
                continue;
            }
            s.text(l, x + 22.0, yy, w - 44.0, 18.0, T_SMALL, 600, DIM, Align::L);
            let bh = s.text_block(v, x + 22.0, yy + 18.0, w - 44.0, T_SMALL + 0.5, 400, FG, true);
            yy += 26.0 + bh;
        }
        // actions pinned to the bottom
        let bw = (w - 44.0 - 10.0) / 2.0;
        let by = y + h - 98.0;
        appkit::button(s, x + 22.0, by, bw, 32.0, "Properties", self.kit.hover == Some(H_PROPS), true, true);
        self.kit.hits.add(H_PROPS, x + 22.0, by, bw, 32.0);
        appkit::button(s, x + 32.0 + bw, by, bw, 32.0, if d.disabled() { "Enable" } else { "Disable" }, self.kit.hover == Some(H_TOGGLE), false, true);
        self.kit.hits.add(H_TOGGLE, x + 32.0 + bw, by, bw, 32.0);
        appkit::button(s, x + 22.0, by + 42.0, w - 44.0, 32.0, "Update Driver\u{2026}", self.kit.hover == Some(H_UPDATE), false, true);
        self.kit.hits.add(H_UPDATE, x + 22.0, by + 42.0, w - 44.0, 32.0);
    }
}

impl App for Devices {
    fn render(&mut self, s: &mut Surface, w: f32, h: f32) {
        self.kit.hits.clear();
        s.rrect(0.0, 0.0, w, h, 0.0, BG);
        let pad = 28.0;
        let dw = 320.0f32.min(w * 0.36);
        let lw = w - pad * 3.0 - dw;
        let x0 = pad;
        // header
        icons::draw(s, Kind::Devices, x0, 24.0, 44.0);
        s.text("Device Manager", x0 + 58.0, 22.0, 400.0, 30.0, ui::T_TITLE + 4.0, 700, FG, Align::L);
        let problems = self.list.iter().filter(|d| d.problem != 0 && !d.disabled()).count();
        let sub = if self.loading && self.list.is_empty() {
            "Looking for devices\u{2026}".to_string()
        } else if problems > 0 {
            format!("{} devices  \u{00B7}  {problems} need attention", self.list.len())
        } else {
            format!("{} devices  \u{00B7}  all working", self.list.len())
        };
        s.text(&sub, x0 + 58.0, 50.0, 400.0, 20.0, T_SMALL, 500, if problems > 0 { ui::ORANGE } else { DIM }, Align::L);
        let bw = 170.0;
        appkit::button(s, w - pad - bw, 30.0, bw, 32.0, "Scan for Changes", self.kit.hover == Some(H_SCAN), false, true);
        self.kit.hits.add(H_SCAN, w - pad - bw, 30.0, bw, 32.0);

        // toolbar
        let ty = 90.0;
        let fw = 330.0f32.min(lw * 0.55);
        let opts = ["All", "Needs Attention", "Disabled"];
        let hover = self.kit.hover.filter(|h| (H_FILTER..H_FILTER + 3).contains(h)).map(|h| (h - H_FILTER) as usize);
        appkit::segmented(s, x0, ty + 3.0, fw, &opts, self.filter, hover);
        for i in 0..3 {
            self.kit.hits.add(H_FILTER + i as u32, x0 + fw / 3.0 * i as f32, ty + 3.0, fw / 3.0, 30.0);
        }
        let sw = (lw - fw - 12.0).min(280.0);
        self.search.draw(s, x0 + lw - sw, ty, sw, 36.0, "Search devices", self.kit.fade(H_SEARCH));
        self.kit.hits.add(H_SEARCH, x0 + lw - sw, ty, sw, 36.0);

        // list
        let ly = ty + 50.0;
        let lh = h - ly - pad;
        self.kit.view_h = lh;
        s.clip(x0 - 4.0, ly, lw + 8.0, lh);
        let mut y = ly - self.kit.scroll + self.kit.rise();
        self.kit.content_begin(s);
        let groups = self.groups();
        let searching = !self.search.text.is_empty() || self.filter != 0;
        for (gi, (class, items)) in groups.iter().enumerate() {
            let hid = H_CLASS + gi as u32;
            let f = self.kit.fade(hid);
            let rh = 46.0;
            if y + rh > ly - 10.0 && y < ly + lh {
                ui::hover_row(s, x0, y, lw, rh, f);
                let (g, c) = class_glyph(class);
                s.rrect(x0 + 10.0, y + 9.0, 28.0, 28.0, 8.0, alpha(rgb(c), 0.22));
                s.glyph(g, x0 + 10.0, y + 9.0, 28.0, 28.0, 14.0, rgb(c));
                s.text(class, x0 + 50.0, y, lw - 160.0, rh, T_BODY, 600, FG, Align::L);
                let bad = items.iter().filter(|i| self.list[**i].problem != 0 && !self.list[**i].disabled()).count();
                if bad > 0 {
                    s.rrect(x0 + lw - 92.0, y + 14.0, 22.0, 18.0, 9.0, ui::ORANGE);
                    s.raw = true;
                    s.text(&bad.to_string(), x0 + lw - 92.0, y + 14.0, 22.0, 18.0, 11.0, 700, rgb(0x1c1c1e), Align::C);
                    s.raw = false;
                }
                s.text(&items.len().to_string(), x0 + lw - 64.0, y, 30.0, rh, T_SMALL, 500, DIM, Align::R);
                let t = *self.grow.get(class).unwrap_or(&0.0);
                let open = searching || t > 0.0;
                let _ = open;
                // chevron turns as the section opens
                let ch = if t > 0.5 || searching { '\u{E70D}' } else { '\u{E76C}' };
                s.glyph(ch, x0 + lw - 30.0, y, 24.0, rh, 10.0, DIM);
            }
            self.kit.hits.add(hid, x0, y, lw, rh);
            y += rh;
            let t = if searching { 1.0 } else { *self.grow.get(class).unwrap_or(&0.0) };
            if t > 0.001 {
                let row = 36.0;
                let full = items.len() as f32 * row + 6.0;
                let shown = full * t;
                let top = y;
                s.clip(x0 - 4.0, top.max(ly), lw + 8.0, shown.min(ly + lh - top.max(ly)).max(0.0));
                let mut ry = y;
                for i in items {
                    if ry + row > ly && ry < ly + lh && ry < top + shown {
                        let d = &self.list[*i];
                        let id = H_DEV + *i as u32;
                        let sel = self.sel == Some(*i);
                        if sel {
                            s.rrect(x0 + 30.0, ry + 2.0, lw - 30.0, row - 4.0, 8.0, alpha(ACCENT, 0.28));
                        } else {
                            ui::hover_row(s, x0 + 30.0, ry + 2.0, lw - 30.0, row - 4.0, self.kit.fade(id));
                        }
                        s.line(x0 + 23.0, ry, x0 + 23.0, ry + row, alpha(FG, 0.08), 1.0);
                        let (_, sc) = d.status();
                        s.circle(x0 + 48.0, ry + row / 2.0, 3.5, sc);
                        s.text(&d.name, x0 + 62.0, ry, lw - 100.0, row, T_BODY - 0.5, 400, if d.disabled() { DIM } else { FG }, Align::L);
                        if d.problem != 0 && !d.disabled() {
                            s.glyph('\u{E7BA}', x0 + lw - 34.0, ry, 24.0, row, 12.0, ui::ORANGE);
                        }
                        if ry + row <= top + shown {
                            self.kit.hits.add(id, x0 + 30.0, ry + 2.0, lw - 30.0, row - 4.0);
                        }
                    }
                    ry += row;
                }
                s.unclip();
                y += shown;
            }
        }
        if groups.is_empty() && !self.loading {
            s.text(if self.filter == 1 { "Every device is working properly." } else { "No devices match." }, x0, ly + 40.0, lw, 24.0, T_BODY, 500, DIM, Align::C);
        }
        self.kit.content_end(s);
        self.kit.content_h = y + self.kit.scroll - ly + 20.0;
        s.unclip();
        self.kit.scrollbar(s, x0 + lw + 6.0, ly, lh);
        s.line(x0 + lw + 14.0, ly, x0 + lw + 14.0, h - pad, LINE, 1.0);
        self.details(s, w - pad - dw, ly, dw, lh);
    }

    fn tick(&mut self) -> bool {
        let mut more = self.kit.tick();
        for (c, t) in self.grow.iter_mut() {
            let target = if self.open.contains(c) { 1.0 } else { 0.0 };
            more |= ui::approach(t, target, 14.0, 1.0 / 60.0);
        }
        more || self.search.focused
    }

    fn handle(&mut self, hwnd: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        if let Some(r) = self.kit.common(hwnd, m, wp, lp) {
            return Some(r);
        }
        match m {
            WM_LOADED => {
                let l = unsafe { Box::from_raw(lp.0 as *mut Vec<Device>) };
                let sel_id = self.sel.and_then(|i| self.list.get(i)).map(|d| d.id.clone());
                self.list = *l;
                self.loading = false;
                self.sel = sel_id.and_then(|id| self.list.iter().position(|d| d.id == id));
                for d in &self.list {
                    self.grow.entry(d.class.clone()).or_insert(0.0);
                }
                // open the sections that have a problem
                for d in &self.list {
                    if d.problem != 0 && !d.disabled() {
                        self.open.insert(d.class.clone());
                    }
                }
                ctx::animate();
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_LBUTTONDOWN => {
                let id = self.kit.clicked(lp);
                self.search.focused = id == Some(H_SEARCH);
                ctx::animate();
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                match self.kit.clicked(lp) {
                    Some(id) if (H_FILTER..H_FILTER + 3).contains(&id) => {
                        self.filter = (id - H_FILTER) as usize;
                        self.kit.scroll_to = 0.0;
                        self.kit.new_page();
                    }
                    Some(H_SCAN) => {
                        elevated("pnputil.exe", "/scan-devices");
                        unsafe {
                            SetTimer(Some(hwnd), 2, 4000, None);
                        }
                    }
                    Some(H_PROPS) => {
                        if let Some(d) = self.sel.and_then(|i| self.list.get(i)) {
                            let _ = std::process::Command::new("rundll32.exe").args(["devmgr.dll,DeviceProperties_RunDLL", "/DeviceID", &d.id]).spawn();
                        }
                    }
                    Some(H_UPDATE) => {
                        if let Some(d) = self.sel.and_then(|i| self.list.get(i)) {
                            let _ = std::process::Command::new("rundll32.exe").args(["devmgr.dll,DeviceProperties_RunDLL", "/DeviceID", &d.id]).spawn();
                        }
                    }
                    Some(H_TOGGLE) => {
                        if let Some(d) = self.sel.and_then(|i| self.list.get(i)).cloned() {
                            let verb = if d.disabled() { "enable" } else { "disable" };
                            let ok = d.disabled() || appkit::ask(hwnd, &format!("Disable {}? It stops working until you enable it again.", d.name));
                            if ok {
                                elevated("pnputil.exe", &format!("/{verb}-device \"{}\"", d.id));
                                unsafe {
                                    SetTimer(Some(hwnd), 2, 2500, None);
                                }
                            }
                        }
                    }
                    Some(id) if (H_CLASS..H_DEV).contains(&id) => {
                        let groups = self.groups();
                        if let Some((c, _)) = groups.get((id - H_CLASS) as usize) {
                            if !self.open.remove(c) {
                                self.open.insert(c.clone());
                            }
                            ctx::animate();
                        }
                    }
                    Some(id) if id >= H_DEV => {
                        self.sel = Some((id - H_DEV) as usize);
                    }
                    _ => {}
                }
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_LBUTTONDBLCLK => {
                if let Some(id) = self.kit.clicked(lp) {
                    if id >= H_DEV {
                        if let Some(d) = self.list.get((id - H_DEV) as usize) {
                            let _ = std::process::Command::new("rundll32.exe").args(["devmgr.dll,DeviceProperties_RunDLL", "/DeviceID", &d.id]).spawn();
                        }
                    }
                }
                Some(LRESULT(0))
            }
            WM_TIMER if wp.0 == 2 => {
                unsafe {
                    let _ = KillTimer(Some(hwnd), 2);
                }
                self.load();
                Some(LRESULT(0))
            }
            WM_CHAR => {
                if !self.search.focused && wp.0 >= 32 {
                    self.search.focused = true;
                }
                if self.search.key(m, wp) {
                    self.kit.scroll_to = 0.0;
                    ctx::animate();
                }
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_KEYDOWN if wp.0 == 0x74 => {
                // F5
                self.load();
                Some(LRESULT(0))
            }
            _ => None,
        }
    }

    fn settings_changed(&mut self, hwnd: HWND) {
        appkit::redraw(hwnd);
    }
}

pub fn main() {
    appkit::run(Spec { kind: Kind::Devices, title: "Device Manager".into(), w: 1060.0, h: 720.0, min: (780.0, 480.0), resizable: true }, |hwnd| {
        let mut d = Devices { hwnd, kit: Kit::default(), list: Vec::new(), loading: true, open: HashSet::new(), sel: None, filter: 0, search: Input::default(), grow: BTreeMap::new() };
        d.load();
        d.kit.new_page();
        let _ = GUID::zeroed();
        Box::new(d)
    });
}
