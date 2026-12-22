//! Task Manager: apps and background processes grouped by program with live CPU and memory,
//! end task, and a performance view with smooth graphs for CPU, memory, disk and network.
use crate::appkit::{self, App, Spec, BG, LINE};
use crate::ctx;
use crate::gfx::{self, alpha, Align, Surface, DIM, FG};
use crate::icons::Kind;
use crate::menu::{self, Entry};
use crate::ui::{self, Input, Kit, SIDE_W, T_BODY, T_SMALL};
use std::collections::{HashMap, HashSet};
use windows::core::{w, BOOL, HSTRING, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::Performance::*;
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::SystemInformation::{GetSystemInfo, GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX, SYSTEM_INFO};
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const PAGES: [(&str, char); 3] = [("Processes", '\u{E9F5}'), ("Performance", '\u{E9D9}'), ("Startup Apps", '\u{E7E8}')];
const T_SAMPLE: usize = 7;
const HISTORY: usize = 60;
const ROW_H: f32 = 30.0;

const H_NAV: u32 = 10;
const H_SEARCH: u32 = 100;
const H_END: u32 = 101;
const H_COL: u32 = 200;
const H_TILE: u32 = 300;
const H_TWEAKS: u32 = 400;
const H_ROW: u32 = 10_000;

#[derive(Clone, Copy, PartialEq)]
enum Sort {
    Name,
    Cpu,
    Mem,
}

struct Group {
    name: String,
    exe: String,
    pids: Vec<u32>,
    cpu: f32,
    mem: u64,
    app: bool,
}

struct Pdh {
    query: PDH_HQUERY,
    disk: PDH_HCOUNTER,
    net: PDH_HCOUNTER,
}

struct TaskMgr {
    hwnd: HWND,
    kit: Kit,
    page: usize,
    search: Input,
    sort: Sort,
    sel: Option<String>,
    groups: Vec<Group>,
    /// previous CPU time per pid (100 ns units)
    prev: HashMap<u32, u64>,
    prev_at: std::time::Instant,
    prev_sys: (u64, u64),
    ncpu: u32,
    names: HashMap<String, String>,
    cpu_hist: Vec<f32>,
    mem_hist: Vec<f32>,
    disk_hist: Vec<f32>,
    net_hist: Vec<f32>,
    net_now: f64,
    mem: (u64, u64, u64, u64),
    tile: usize,
    pdh: Option<Pdh>,
    cpu_name: String,
    procs: usize,
    threads: u32,
    /// smoothed values for the big numbers
    shown: [f32; 4],
}

fn ft(f: FILETIME) -> u64 {
    ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64
}

/// "Product name" or "File description" of an exe, falling back to its file name
pub fn describe(exe: &str) -> String {
    let file = exe.rsplit('\\').next().unwrap_or(exe).to_string();
    unsafe {
        let p = HSTRING::from(exe);
        let n = windows::Win32::Storage::FileSystem::GetFileVersionInfoSizeW(&p, None);
        if n > 0 {
            let mut buf = vec![0u8; n as usize];
            if windows::Win32::Storage::FileSystem::GetFileVersionInfoW(&p, None, n, buf.as_mut_ptr() as _).is_ok() {
                // first language / code page pair
                let mut tr: *mut core::ffi::c_void = std::ptr::null_mut();
                let mut len = 0u32;
                let mut lang = "040904b0".to_string();
                if windows::Win32::Storage::FileSystem::VerQueryValueW(buf.as_ptr() as _, w!("\\VarFileInfo\\Translation"), &mut tr, &mut len).as_bool() && len >= 4 {
                    let pair = std::slice::from_raw_parts(tr as *const u16, 2);
                    lang = format!("{:04x}{:04x}", pair[0], pair[1]);
                }
                for key in ["FileDescription", "ProductName"] {
                    let sub = HSTRING::from(format!("\\StringFileInfo\\{lang}\\{key}"));
                    let mut v: *mut core::ffi::c_void = std::ptr::null_mut();
                    let mut vl = 0u32;
                    if windows::Win32::Storage::FileSystem::VerQueryValueW(buf.as_ptr() as _, &sub, &mut v, &mut vl).as_bool() && vl > 1 {
                        let s = String::from_utf16_lossy(std::slice::from_raw_parts(v as *const u16, vl as usize - 1)).trim().to_string();
                        if !s.is_empty() {
                            return s;
                        }
                    }
                }
            }
        }
    }
    file.trim_end_matches(".exe").trim_end_matches(".EXE").to_string()
}

fn window_pids() -> HashSet<u32> {
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        let set = &mut *(l.0 as *mut HashSet<u32>);
        if IsWindowVisible(h).as_bool() && GetWindowTextLengthW(h) > 0 && GetWindow(h, GW_OWNER).map(|o| o.is_invalid()).unwrap_or(true) {
            let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
            if ex & WS_EX_TOOLWINDOW.0 == 0 {
                let mut pid = 0;
                GetWindowThreadProcessId(h, Some(&mut pid));
                set.insert(pid);
            }
        }
        true.into()
    }
    let mut set: HashSet<u32> = HashSet::new();
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut set as *mut _ as isize));
    }
    set
}

fn cpu_name() -> String {
    crate::reg::sz(crate::reg::Root::Lm, "HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0", "ProcessorNameString").map(|s| s.trim().to_string()).unwrap_or_else(|| "Processor".into())
}

impl TaskMgr {
    fn sample(&mut self) {
        let now = std::time::Instant::now();
        let wall = now.duration_since(self.prev_at).as_secs_f64().max(0.05);
        self.prev_at = now;
        let wins = window_pids();
        let mut cur: HashMap<u32, u64> = HashMap::new();
        let mut by: HashMap<String, Group> = HashMap::new();
        let mut threads = 0u32;
        let mut count = 0usize;
        unsafe {
            let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return };
            let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            let mut ok = Process32FirstW(snap, &mut e).is_ok();
            while ok {
                let pid = e.th32ProcessID;
                let file = String::from_utf16_lossy(&e.szExeFile[..e.szExeFile.iter().position(|c| *c == 0).unwrap_or(0)]);
                threads += e.cntThreads;
                count += 1;
                if pid != 0 {
                    let mut cpu_t = 0u64;
                    let mut mem = 0u64;
                    let mut exe = String::new();
                    if let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                        let (mut c, mut x, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
                        if GetProcessTimes(h, &mut c, &mut x, &mut k, &mut u).is_ok() {
                            cpu_t = ft(k) + ft(u);
                        }
                        let mut pm = PROCESS_MEMORY_COUNTERS { cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32, ..Default::default() };
                        if GetProcessMemoryInfo(h, &mut pm, pm.cb).is_ok() {
                            mem = pm.WorkingSetSize as u64;
                        }
                        let mut buf = [0u16; 520];
                        let mut n = buf.len() as u32;
                        if QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n).is_ok() {
                            exe = String::from_utf16_lossy(&buf[..n as usize]);
                        }
                        let _ = CloseHandle(h);
                    }
                    cur.insert(pid, cpu_t);
                    let d = self.prev.get(&pid).map(|p| cpu_t.saturating_sub(*p)).unwrap_or(0);
                    let pct = (d as f64 / 1e7 / wall / self.ncpu.max(1) as f64 * 100.0) as f32;
                    let key = if exe.is_empty() { file.to_lowercase() } else { exe.to_lowercase() };
                    let g = by.entry(key).or_insert_with(|| Group { name: String::new(), exe: exe.clone(), pids: Vec::new(), cpu: 0.0, mem: 0, app: false });
                    g.pids.push(pid);
                    g.cpu += pct;
                    g.mem += mem;
                    g.app |= wins.contains(&pid);
                    if g.name.is_empty() {
                        g.name = if exe.is_empty() {
                            file.trim_end_matches(".exe").to_string()
                        } else {
                            let names = &mut self.names;
                            names.entry(exe.to_lowercase()).or_insert_with(|| describe(&exe)).clone()
                        };
                    }
                }
                ok = Process32NextW(snap, &mut e).is_ok();
            }
            let _ = CloseHandle(snap);
        }
        self.prev = cur;
        self.threads = threads;
        self.procs = count;
        // Rusted itself appears once, as "Rusted"
        self.groups = by.into_values().filter(|g| !g.pids.is_empty()).collect();

        // whole system
        unsafe {
            let (mut i, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
            if GetSystemTimes(Some(&mut i), Some(&mut k), Some(&mut u)).is_ok() {
                let idle = ft(i);
                let busy = ft(k) + ft(u);
                let (pi, pb) = self.prev_sys;
                if pb > 0 {
                    let total = busy.saturating_sub(pb);
                    let id = idle.saturating_sub(pi);
                    let v = if total > 0 { 1.0 - id as f32 / total as f32 } else { 0.0 };
                    push(&mut self.cpu_hist, v.clamp(0.0, 1.0));
                }
                self.prev_sys = (idle, busy);
            }
            let mut ms = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
            if GlobalMemoryStatusEx(&mut ms).is_ok() {
                self.mem = (ms.ullTotalPhys, ms.ullAvailPhys, ms.ullTotalPageFile - ms.ullAvailPageFile, ms.ullTotalPageFile);
                push(&mut self.mem_hist, 1.0 - ms.ullAvailPhys as f32 / ms.ullTotalPhys.max(1) as f32);
            }
            if let Some(p) = &self.pdh {
                if PdhCollectQueryData(p.query) == 0 {
                    let mut v = PDH_FMT_COUNTERVALUE::default();
                    if PdhGetFormattedCounterValue(p.disk, PDH_FMT_DOUBLE, None, &mut v) == 0 {
                        push(&mut self.disk_hist, (v.Anonymous.doubleValue / 100.0).clamp(0.0, 1.0) as f32);
                    }
                    self.net_now = counter_sum(p.net);
                    // scale against 10 MB/s so ordinary traffic is visible
                    push(&mut self.net_hist, ((self.net_now / (10.0 * 1024.0 * 1024.0)) as f32).clamp(0.0, 1.0));
                }
            }
        }
        self.sort_groups();
    }

    fn sort_groups(&mut self) {
        match self.sort {
            Sort::Name => self.groups.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase())),
            Sort::Cpu => self.groups.sort_by(|a, b| b.cpu.partial_cmp(&a.cpu).unwrap_or(std::cmp::Ordering::Equal).then(b.mem.cmp(&a.mem))),
            Sort::Mem => self.groups.sort_by(|a, b| b.mem.cmp(&a.mem)),
        }
    }

    /// Rows in display order: apps first, then background processes; None = section header
    fn rows(&self) -> Vec<Option<usize>> {
        let q = self.search.text.to_lowercase();
        let keep = |g: &Group| q.is_empty() || g.name.to_lowercase().contains(&q) || g.exe.to_lowercase().contains(&q);
        let apps: Vec<usize> = (0..self.groups.len()).filter(|i| self.groups[*i].app && keep(&self.groups[*i])).collect();
        let bg: Vec<usize> = (0..self.groups.len()).filter(|i| !self.groups[*i].app && keep(&self.groups[*i])).collect();
        let mut out = Vec::new();
        if !apps.is_empty() {
            out.push(None);
            out.extend(apps.into_iter().map(Some));
        }
        if !bg.is_empty() {
            out.push(None);
            out.extend(bg.into_iter().map(Some));
        }
        out
    }

    fn selected(&self) -> Option<&Group> {
        let s = self.sel.as_ref()?;
        self.groups.iter().find(|g| &g.name == s)
    }

    fn end_task(&mut self) {
        let Some(g) = self.selected() else { return };
        let (name, pids) = (g.name.clone(), g.pids.clone());
        let q = if pids.len() > 1 {
            format!("End {name}? {} processes will be closed. Anything unsaved in this app is lost.", pids.len())
        } else {
            format!("End {name}? Anything unsaved in this app is lost.")
        };
        if !appkit::ask(self.hwnd, &q) {
            return;
        }
        let mut failed = 0;
        for pid in pids {
            unsafe {
                match OpenProcess(PROCESS_TERMINATE, false, pid) {
                    Ok(h) => {
                        if TerminateProcess(h, 1).is_err() {
                            failed += 1;
                        }
                        let _ = CloseHandle(h);
                    }
                    Err(_) => failed += 1,
                }
            }
        }
        if failed > 0 {
            appkit::warn(self.hwnd, &format!("{name} could not be ended completely. It may be a system process or need administrator permission."));
        }
        self.sel = None;
        self.sample();
        appkit::redraw(self.hwnd);
    }

    fn context(&mut self) {
        let Some(g) = self.selected() else { return };
        let exe = g.exe.clone();
        let e = vec![Entry::Item(1, "End Task"), Entry::Sep, Entry::Item(2, "Open File Location"), Entry::Item(3, "Properties")];
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
        }
        match menu::show(&e, p.x, p.y, false) {
            1 => self.end_task(),
            2 if !exe.is_empty() => {
                let _ = std::process::Command::new(std::env::current_exe().unwrap_or_default()).arg("files").arg(std::path::Path::new(&exe).parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default()).spawn();
            }
            3 if !exe.is_empty() => appkit::properties(&exe),
            _ => {}
        }
    }

    fn render_processes(&mut self, s: &mut Surface, x0: f32, w: f32, h: f32) {
        let rows = self.rows();
        let k = &mut self.kit;
        let top = 22.0;
        let total_cpu = self.cpu_hist.last().copied().unwrap_or(0.0);
        let sub = format!("{} processes  \u{00B7}  CPU {:.0}%  \u{00B7}  Memory {:.0}%", self.procs, total_cpu * 100.0, self.mem_hist.last().copied().unwrap_or(0.0) * 100.0);
        let end = x0 + w + 20.0;
        ui::bar(s, SIDE_W, end, "Processes", &sub);
        // search and end task
        let sw = 200.0f32.min(w * 0.3);
        let ex = end - 104.0;
        self.search.draw(s, ex - sw - 10.0, 12.0, sw, 28.0, "Search processes", k.fade(H_SEARCH));
        k.hits.add(H_SEARCH, ex - sw - 10.0, 12.0, sw, 28.0);
        let can_end = self.sel.is_some();
        appkit::button(s, ex, 11.0, 90.0, 30.0, "End Task", k.hover == Some(H_END), true, can_end);
        if can_end {
            k.hits.add(H_END, ex, 11.0, 90.0, 30.0);
        }

        // columns
        let hy = top + 32.0;
        let cpu_x = x0 + w - 250.0;
        let mem_x = x0 + w - 130.0;
        let cols = [(H_COL, "Name", x0 + 14.0, Sort::Name, Align::L, 200.0), (H_COL + 1, "CPU", cpu_x, Sort::Cpu, Align::R, 100.0), (H_COL + 2, "Memory", mem_x, Sort::Mem, Align::R, 116.0)];
        for (id, label, cx, srt, al, cw) in cols {
            let on = self.sort == srt;
            let lbl = if on { format!("{label} {}", if srt == Sort::Name { "\u{2191}" } else { "\u{2193}" }) } else { label.to_string() };
            s.text(&lbl, cx, hy, cw, 24.0, T_SMALL, if on { 700 } else { 600 }, if on { FG } else { DIM }, al);
            k.hits.add(id, cx, hy, cw, 24.0);
        }
        s.line(x0, hy + 28.0, x0 + w, hy + 28.0, LINE, 1.0);

        // rows (only the visible ones are drawn)
        let ly = hy + 32.0;
        let lh = h - ly - 12.0;
        k.view_h = lh;
        let mut y = ly - k.scroll + k.rise();
        k.content_h = rows.len() as f32 * ROW_H + 30.0;
        s.clip(x0 - 6.0, ly, w + 12.0, lh);
        k.content_begin(s);
        let mut header_n = 0;
        for r in rows.iter() {
            if y > ly + lh {
                break;
            }
            if y + ROW_H < ly {
                if r.is_none() {
                    header_n += 1;
                }
                y += ROW_H;
                continue;
            }
            match r {
                None => {
                    let apps_first = self.groups.iter().any(|g| g.app);
                    let label = if header_n == 0 && apps_first { "Apps" } else { "Background Processes" };
                    let n = self.groups.iter().filter(|g| g.app == (label == "Apps")).count();
                    ui::section(s, &format!("{label}  ({n})"), x0, y + 6.0, 300.0);
                    header_n += 1;
                }
                Some(i) => {
                    let g = &self.groups[*i];
                    let id = H_ROW + *i as u32;
                    let sel = self.sel.as_deref() == Some(g.name.as_str());
                    let (mut ink, mut dim) = (FG, DIM);
                    if sel {
                        ink = ui::selected(s, x0, y + 1.0, w, ROW_H - 2.0);
                        dim = ink;
                    } else {
                        if i % 2 == 1 {
                            s.rrect(x0, y + 1.0, w, ROW_H - 2.0, 7.0, alpha(FG, 0.03));
                        }
                        ui::hover_row(s, x0, y + 1.0, w, ROW_H - 2.0, k.fade(id));
                    }
                    // CPU heat behind the value
                    let heat = (g.cpu / 25.0).clamp(0.0, 1.0);
                    if heat > 0.02 && !sel {
                        s.rrect(cpu_x + 20.0, y + 5.0, 84.0, ROW_H - 10.0, 6.0, alpha(ui::ORANGE, 0.08 + 0.32 * heat));
                    }
                    let mheat = (g.mem as f32 / (1024.0 * 1024.0 * 1024.0)).clamp(0.0, 1.0);
                    if mheat > 0.2 && !sel {
                        s.rrect(mem_x + 10.0, y + 5.0, 110.0, ROW_H - 10.0, 6.0, alpha(ui::TEAL, 0.06 + 0.22 * mheat));
                    }
                    let isz = 18.0;
                    if !g.exe.is_empty() {
                        let key = format!("tm|{}", g.exe);
                        match ctx::icon(&key, &g.exe, 48) {
                            Some(px) => s.image(&key, &px, x0 + 14.0, y + (ROW_H - isz) / 2.0, isz, isz),
                            None => gfx::placeholder(s, &g.name, x0 + 14.0, y + (ROW_H - isz) / 2.0, isz),
                        }
                    } else {
                        s.glyph('\u{E7B8}', x0 + 14.0, y, isz, ROW_H, 15.0, DIM);
                    }
                    let label = if g.pids.len() > 1 { format!("{}  ({})", g.name, g.pids.len()) } else { g.name.clone() };
                    s.text(&label, x0 + 48.0, y, cpu_x - x0 - 60.0, ROW_H, T_BODY, 400, ink, Align::L);
                    s.text(&format!("{:.1}%", g.cpu), cpu_x, y, 100.0, ROW_H, T_BODY, 400, if g.cpu >= 0.05 { ink } else { dim }, Align::R);
                    s.text(&ui::bytes(g.mem), mem_x, y, 116.0, ROW_H, T_BODY, 400, ink, Align::R);
                    k.hits.add(id, x0, y + 2.0, w, ROW_H - 4.0);
                }
            }
            y += ROW_H;
        }
        k.content_end(s);
        s.unclip();
        k.scrollbar(s, x0 + w + 4.0, ly, lh);
    }

    fn render_performance(&mut self, s: &mut Surface, x0: f32, w: f32, h: f32) {
        let top = 22.0;
        let up = unsafe { GetTickCount64() } / 1000;
        ui::bar(s, SIDE_W, x0 + w + 20.0, "Performance", &format!("Up for {}d {}h {}m  \u{00B7}  {} processes  \u{00B7}  {} threads", up / 86400, up / 3600 % 24, up / 60 % 60, self.procs, self.threads));
        let rise = self.kit.rise();
        self.kit.content_begin(s);
        // tiles
        let tiles: [(&str, &Vec<f32>, gfx::Color, String); 4] = [
            ("CPU", &self.cpu_hist, ui::BLUE, format!("{:.0}%", self.shown[0] * 100.0)),
            ("Memory", &self.mem_hist, ui::PURPLE, format!("{} / {}", ui::bytes(self.mem.0 - self.mem.1), ui::bytes(self.mem.0))),
            ("Disk", &self.disk_hist, ui::GREEN, format!("{:.0}% active", self.shown[2] * 100.0)),
            ("Network", &self.net_hist, ui::ORANGE, format!("{}/s", ui::bytes(self.net_now as u64))),
        ];
        let tw = 220.0;
        let mut ty = top + 40.0 + rise;
        for (i, (name, hist, c, val)) in tiles.iter().enumerate() {
            let id = H_TILE + i as u32;
            let sel = self.tile == i;
            let th = 84.0;
            s.rrect(x0, ty, tw, th, 12.0, alpha(FG, if sel { 0.10 } else { 0.04 + 0.04 * self.kit.fade(id) }));
            if sel {
                s.rrect_line(x0 + 0.5, ty + 0.5, tw - 1.0, th - 1.0, 11.5, alpha(*c, 0.7), 1.5);
            }
            s.text(name, x0 + 14.0, ty + 10.0, tw - 28.0, 20.0, T_BODY, 600, FG, Align::L);
            s.text(val, x0 + 14.0, ty + 30.0, tw - 28.0, 18.0, T_SMALL, 500, DIM, Align::L);
            ui::graph(s, hist, x0 + 10.0, ty + 52.0, tw - 20.0, 24.0, *c, 30);
            self.kit.hits.add(id, x0, ty, tw, th);
            ty += th + 10.0;
        }
        // detail
        let dx = x0 + tw + 24.0;
        let dw = w - tw - 24.0;
        let (name, hist, c, _) = &tiles[self.tile];
        let gy = top + 40.0 + rise;
        let gh = (h - gy - 200.0).clamp(160.0, 360.0);
        s.text(name, dx, gy, dw, 30.0, ui::T_TITLE, 700, FG, Align::L);
        let right = match self.tile {
            0 => self.cpu_name.clone(),
            1 => format!("{} installed", ui::bytes(self.mem.0)),
            2 => "All disks".into(),
            _ => "All adapters".into(),
        };
        s.text(&right, dx, gy, dw, 30.0, T_SMALL, 500, DIM, Align::R);
        ui::graph(s, hist, dx, gy + 38.0, dw, gh, *c, HISTORY);
        s.text("60 seconds", dx, gy + 42.0 + gh, dw, 18.0, 11.0, 400, DIM, Align::L);
        s.text("100%", dx, gy + 42.0 + gh, dw, 18.0, 11.0, 400, DIM, Align::R);
        // facts
        let facts: Vec<(&str, String)> = match self.tile {
            0 => vec![
                ("Utilization", format!("{:.0}%", self.shown[0] * 100.0)),
                ("Logical processors", self.ncpu.to_string()),
                ("Processes", self.procs.to_string()),
                ("Threads", self.threads.to_string()),
            ],
            1 => vec![
                ("In use", ui::bytes(self.mem.0 - self.mem.1)),
                ("Available", ui::bytes(self.mem.1)),
                ("Committed", format!("{} / {}", ui::bytes(self.mem.2), ui::bytes(self.mem.3))),
                ("Used", format!("{:.0}%", self.shown[1] * 100.0)),
            ],
            2 => vec![("Active time", format!("{:.0}%", self.shown[2] * 100.0)), ("Busy", if self.shown[2] > 0.5 { "Yes".into() } else { "No".into() })],
            _ => vec![("Throughput", format!("{}/s", ui::bytes(self.net_now as u64))), ("Scale", "10 MB/s".into())],
        };
        let fy = gy + 70.0 + gh;
        let fw = (dw / facts.len().max(1) as f32).min(200.0);
        for (i, (l, v)) in facts.iter().enumerate() {
            let fx = dx + fw * i as f32;
            s.text(l, fx, fy, fw - 10.0, 18.0, T_SMALL, 500, DIM, Align::L);
            s.text(v, fx, fy + 18.0, fw - 10.0, 30.0, ui::T_TITLE, 600, FG, Align::L);
        }
        self.kit.content_end(s);
        let _ = c;
    }

    fn render_startup(&mut self, s: &mut Surface, x0: f32, w: f32) {
        let top = 22.0;
        ui::bar(s, SIDE_W, x0 + w + 20.0, "Startup Apps", "");
        let hh = 40.0 + s.text_block("Apps that start when you sign in. Turning them off makes signing in faster and frees memory.", x0 + 4.0, top + 40.0, w.min(680.0), T_SMALL, 400, DIM, true) + 12.0;
        let y = top + hh + self.kit.rise();
        self.kit.content_begin(s);
        ui::card(s, x0, y, w.min(680.0), 86.0);
        s.text("Manage startup apps", x0 + 18.0, y + 16.0, 400.0, 22.0, T_BODY, 600, FG, Align::L);
        s.text("Startup apps are listed with switches in Windows Tweaks.", x0 + 18.0, y + 40.0, 420.0, 20.0, T_SMALL, 400, DIM, Align::L);
        let bx = x0 + w.min(680.0) - 168.0;
        appkit::button(s, bx, y + 28.0, 150.0, 30.0, "Open Windows Tweaks", self.kit.hover == Some(H_TWEAKS), true, true);
        self.kit.hits.add(H_TWEAKS, bx, y + 28.0, 150.0, 30.0);
        self.kit.content_end(s);
    }
}

fn push(v: &mut Vec<f32>, x: f32) {
    v.push(x);
    if v.len() > HISTORY {
        v.remove(0);
    }
}

/// Sum of a wildcard counter (all instances)
unsafe fn counter_sum(c: PDH_HCOUNTER) -> f64 {
    let mut size = 0u32;
    let mut count = 0u32;
    let _ = PdhGetFormattedCounterArrayW(c, PDH_FMT_DOUBLE, &mut size, &mut count, None);
    if size == 0 {
        return 0.0;
    }
    let mut buf = vec![0u8; size as usize];
    if PdhGetFormattedCounterArrayW(c, PDH_FMT_DOUBLE, &mut size, &mut count, Some(buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W)) != 0 {
        return 0.0;
    }
    let items = std::slice::from_raw_parts(buf.as_ptr() as *const PDH_FMT_COUNTERVALUE_ITEM_W, count as usize);
    items.iter().map(|i| i.FmtValue.Anonymous.doubleValue).filter(|v| v.is_finite()).sum()
}

fn open_pdh() -> Option<Pdh> {
    unsafe {
        let mut q = PDH_HQUERY::default();
        if PdhOpenQueryW(None, 0, &mut q) != 0 {
            return None;
        }
        let mut disk = PDH_HCOUNTER::default();
        let mut net = PDH_HCOUNTER::default();
        let _ = PdhAddEnglishCounterW(q, w!("\\PhysicalDisk(_Total)\\% Disk Time"), 0, &mut disk);
        let _ = PdhAddEnglishCounterW(q, w!("\\Network Interface(*)\\Bytes Total/sec"), 0, &mut net);
        let _ = PdhCollectQueryData(q);
        Some(Pdh { query: q, disk, net })
    }
}

impl App for TaskMgr {
    fn render(&mut self, s: &mut Surface, w: f32, h: f32) {
        self.kit.hits.clear();
        s.rrect(0.0, 0.0, w, h, 0.0, BG);
        self.kit.sidebar(s, &PAGES, &[], self.page, h, H_NAV);
        // live summary at the bottom of the sidebar
        let by = h - 120.0;
        for (i, (l, v, c)) in [("CPU", self.shown[0], ui::BLUE), ("Memory", self.shown[1], ui::PURPLE)].iter().enumerate() {
            let y = by + i as f32 * 48.0;
            s.text(l, 22.0, y, 100.0, 18.0, T_SMALL, 600, DIM, Align::L);
            s.text(&format!("{:.0}%", v * 100.0), 22.0, y, SIDE_W - 44.0, 18.0, T_SMALL, 600, FG, Align::R);
            ui::meter(s, 22.0, y + 22.0, SIDE_W - 44.0, 6.0, *v, *c);
        }
        let x0 = SIDE_W + 20.0;
        let cw = w - x0 - 20.0;
        match self.page {
            0 => self.render_processes(s, x0, cw, h),
            1 => self.render_performance(s, x0, cw, h),
            _ => self.render_startup(s, x0, cw),
        }
    }

    fn tick(&mut self) -> bool {
        let mut more = self.kit.tick();
        let targets = [self.cpu_hist.last().copied().unwrap_or(0.0), self.mem_hist.last().copied().unwrap_or(0.0), self.disk_hist.last().copied().unwrap_or(0.0), self.net_hist.last().copied().unwrap_or(0.0)];
        for (i, t) in targets.iter().enumerate() {
            more |= ui::approach(&mut self.shown[i], *t, 6.0, 1.0 / 60.0);
        }
        more || self.search.focused
    }

    fn handle(&mut self, hwnd: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        if let Some(r) = self.kit.common(hwnd, m, wp, lp) {
            return Some(r);
        }
        match m {
            WM_TIMER if wp.0 == T_SAMPLE => {
                if self.page < 2 {
                    self.sample();
                    ctx::animate();
                }
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_LBUTTONDOWN => {
                let id = self.kit.clicked(lp);
                let was = self.search.focused;
                self.search.focused = id == Some(H_SEARCH);
                if self.search.focused != was {
                    ctx::animate();
                }
                if let Some(id) = id {
                    if id >= H_ROW {
                        if let Some(g) = self.groups.get((id - H_ROW) as usize) {
                            self.sel = Some(g.name.clone());
                        }
                    }
                }
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                match self.kit.clicked(lp) {
                    Some(id) if (H_NAV..H_NAV + PAGES.len() as u32).contains(&id) => {
                        let p = (id - H_NAV) as usize;
                        if p != self.page {
                            self.page = p;
                            self.kit.new_page();
                        }
                    }
                    Some(H_END) => self.end_task(),
                    Some(H_TWEAKS) => ctx::open_args("rusted:tweaks", "startup"),
                    Some(id) if (H_COL..H_COL + 3).contains(&id) => {
                        self.sort = [Sort::Name, Sort::Cpu, Sort::Mem][(id - H_COL) as usize];
                        self.sort_groups();
                    }
                    Some(id) if (H_TILE..H_TILE + 4).contains(&id) => self.tile = (id - H_TILE) as usize,
                    _ => {}
                }
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_RBUTTONUP => {
                if let Some(id) = self.kit.clicked(lp) {
                    if id >= H_ROW {
                        if let Some(g) = self.groups.get((id - H_ROW) as usize) {
                            self.sel = Some(g.name.clone());
                            appkit::redraw(hwnd);
                            self.context();
                        }
                    }
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONDBLCLK => {
                if let Some(id) = self.kit.clicked(lp) {
                    if id >= H_ROW {
                        // bring the app's window forward
                        if let Some(g) = self.groups.get((id - H_ROW) as usize) {
                            let pids = g.pids.clone();
                            if let Some(w) = crate::wins::list().into_iter().find(|w| {
                                let mut pid = 0;
                                unsafe { GetWindowThreadProcessId(w.hwnd, Some(&mut pid)) };
                                pids.contains(&pid)
                            }) {
                                crate::wins::activate(w.hwnd);
                            }
                        }
                    }
                }
                Some(LRESULT(0))
            }
            WM_CHAR => {
                if self.search.key(m, wp) {
                    self.kit.scroll_to = 0.0;
                    ctx::animate();
                }
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_KEYDOWN => {
                use windows::Win32::UI::Input::KeyboardAndMouse::*;
                let vk = VIRTUAL_KEY(wp.0 as u16);
                if vk == VK_DELETE && !self.search.focused {
                    self.end_task();
                } else if (vk == VK_DOWN || vk == VK_UP) && self.page == 0 {
                    let rows: Vec<usize> = self.rows().into_iter().flatten().collect();
                    let cur = self.sel.as_ref().and_then(|s| rows.iter().position(|i| &self.groups[*i].name == s));
                    let next = match (cur, vk == VK_DOWN) {
                        (None, _) => 0,
                        (Some(c), true) => (c + 1).min(rows.len().saturating_sub(1)),
                        (Some(c), false) => c.saturating_sub(1),
                    };
                    if let Some(i) = rows.get(next) {
                        self.sel = Some(self.groups[*i].name.clone());
                    }
                } else if vk == VK_F && unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0 {
                    self.search.focused = true;
                    ctx::animate();
                }
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            _ => None,
        }
    }

    fn settings_changed(&mut self, hwnd: HWND) {
        appkit::redraw(hwnd);
    }
}

pub fn main(arg: Option<String>) {
    appkit::run(Spec { kind: Kind::TaskManager, title: "Task Manager".into(), w: 1040.0, h: 700.0, min: (820.0, 520.0), resizable: true }, |hwnd| {
        let mut si = SYSTEM_INFO::default();
        unsafe { GetSystemInfo(&mut si) };
        let page = match arg.as_deref() {
            Some("performance") | Some("perf") => 1,
            Some("startup") => 2,
            _ => 0,
        };
        let mut t = TaskMgr {
            hwnd,
            kit: Kit::default(),
            page,
            search: Input::default(),
            sort: Sort::Cpu,
            sel: None,
            groups: Vec::new(),
            prev: HashMap::new(),
            prev_at: std::time::Instant::now(),
            prev_sys: (0, 0),
            ncpu: si.dwNumberOfProcessors,
            names: HashMap::new(),
            cpu_hist: Vec::new(),
            mem_hist: Vec::new(),
            disk_hist: Vec::new(),
            net_hist: Vec::new(),
            net_now: 0.0,
            mem: (0, 0, 0, 0),
            tile: 0,
            pdh: open_pdh(),
            cpu_name: cpu_name(),
            procs: 0,
            threads: 0,
            shown: [0.0; 4],
        };
        t.sample();
        unsafe {
            SetTimer(Some(hwnd), T_SAMPLE, 1000, None);
        }
        t.kit.new_page();
        Box::new(t)
    });
}
