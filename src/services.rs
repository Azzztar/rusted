//! Services: what runs in the background, with start, stop, restart and start type.
//! Changes go through the Windows `sc` command with administrator rights (Windows asks each time).
use crate::appkit::{self, App, Spec, BG, LINE};
use crate::ctx;
use crate::gfx::{alpha, Align, Color, Surface, DIM, FG};
use crate::icons::Kind;
use crate::menu::{self, Entry};
use crate::ui::{self, Input, Kit, T_BODY, T_SMALL};
use windows::core::{w, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::Services::*;
use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Default)]
struct Service {
    name: String,
    title: String,
    about: String,
    path: String,
    account: String,
    state: u32,
    stoppable: bool,
    start: u32,
    delayed: bool,
    pid: u32,
}

impl Service {
    fn status(&self) -> (&'static str, Color) {
        match self.state {
            1 => ("Stopped", DIM),
            2 => ("Starting", ui::ORANGE),
            3 => ("Stopping", ui::ORANGE),
            4 => ("Running", ui::GREEN),
            7 => ("Paused", ui::ORANGE),
            _ => ("Changing", ui::ORANGE),
        }
    }
    fn start_text(&self) -> &'static str {
        match (self.start, self.delayed) {
            (2, true) => "Automatic (delayed)",
            (2, _) => "Automatic",
            (3, _) => "Manual",
            (4, _) => "Disabled",
            _ => "System",
        }
    }
}

const H_SEARCH: u32 = 1;
const H_FILTER: u32 = 10;
const H_RELOAD: u32 = 20;
const H_RUN: u32 = 21;
const H_RESTART: u32 = 22;
const H_TYPE: u32 = 23;
const H_ROW: u32 = 1000;
const WM_LOADED: u32 = WM_APP + 70;

struct Services {
    hwnd: HWND,
    kit: Kit,
    list: Vec<Service>,
    sel: Option<String>,
    filter: usize,
    search: Input,
    busy: bool,
}

unsafe fn wide(p: PWSTR) -> String {
    if p.is_null() {
        String::new()
    } else {
        p.to_string().unwrap_or_default()
    }
}

fn enumerate() -> Vec<Service> {
    let mut out = Vec::new();
    unsafe {
        let Ok(scm) = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT | SC_MANAGER_ENUMERATE_SERVICE) else { return out };
        let (mut need, mut n) = (0u32, 0u32);
        let _ = EnumServicesStatusExW(scm, SC_ENUM_PROCESS_INFO, SERVICE_WIN32, SERVICE_STATE_ALL, None, &mut need, &mut n, None, PCWSTR::null());
        // u64 keeps the structures aligned
        let mut b = vec![0u64; need as usize / 8 + 2048];
        let bytes = std::slice::from_raw_parts_mut(b.as_mut_ptr() as *mut u8, b.len() * 8);
        if EnumServicesStatusExW(scm, SC_ENUM_PROCESS_INFO, SERVICE_WIN32, SERVICE_STATE_ALL, Some(bytes), &mut need, &mut n, None, PCWSTR::null()).is_ok() {
            for s in std::slice::from_raw_parts(b.as_ptr() as *const ENUM_SERVICE_STATUS_PROCESSW, n as usize) {
                let st = &s.ServiceStatusProcess;
                let mut v = Service { name: wide(s.lpServiceName), title: wide(s.lpDisplayName), state: st.dwCurrentState.0, stoppable: st.dwControlsAccepted & 1 != 0, pid: st.dwProcessId, start: 99, ..Default::default() };
                if let Ok(h) = OpenServiceW(scm, PCWSTR(s.lpServiceName.0), SERVICE_QUERY_CONFIG) {
                    let mut c = vec![0u64; 1024];
                    let q = c.as_mut_ptr() as *mut QUERY_SERVICE_CONFIGW;
                    if QueryServiceConfigW(h, Some(q), 8192, &mut need).is_ok() {
                        v.start = (*q).dwStartType.0;
                        v.path = wide((*q).lpBinaryPathName);
                        v.account = wide((*q).lpServiceStartName);
                    }
                    let mut c = vec![0u64; 1024];
                    let cb = std::slice::from_raw_parts_mut(c.as_mut_ptr() as *mut u8, 8192);
                    if QueryServiceConfig2W(h, SERVICE_CONFIG_DESCRIPTION, Some(cb), &mut need).is_ok() {
                        v.about = wide((*(c.as_ptr() as *const SERVICE_DESCRIPTIONW)).lpDescription);
                    }
                    let mut c = [0u8; 8];
                    if QueryServiceConfig2W(h, SERVICE_CONFIG_DELAYED_AUTO_START_INFO, Some(&mut c), &mut need).is_ok() {
                        v.delayed = c[0] != 0;
                    }
                    let _ = CloseServiceHandle(h);
                }
                out.push(v);
            }
        }
        let _ = CloseServiceHandle(scm);
    }
    out.sort_by_key(|s| s.title.to_lowercase());
    out
}

/// Run a program with administrator rights and wait for it. None = the user said no.
pub fn elevated_wait(exe: &str, args: &str) -> Option<u32> {
    elevated_for(exe, args, 60_000)
}

/// Waits at most `ms`; 259 = still running
pub fn elevated_for(exe: &str, args: &str, ms: u32) -> Option<u32> {
    unsafe {
        let (e, a) = (HSTRING::from(exe), HSTRING::from(args));
        let mut i = SHELLEXECUTEINFOW { cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32, fMask: SEE_MASK_NOCLOSEPROCESS, lpVerb: w!("runas"), lpFile: PCWSTR(e.as_ptr()), lpParameters: PCWSTR(a.as_ptr()), nShow: SW_HIDE.0, ..Default::default() };
        ShellExecuteExW(&mut i).ok()?;
        windows::Win32::System::Threading::WaitForSingleObject(i.hProcess, ms);
        let mut code = 0;
        let _ = windows::Win32::System::Threading::GetExitCodeProcess(i.hProcess, &mut code);
        let _ = CloseHandle(i.hProcess);
        Some(code)
    }
}

impl Services {
    /// Read the list again, after an optional change
    fn load(&mut self, change: Option<(&'static str, String)>) {
        self.busy = true;
        let h = self.hwnd.0 as isize;
        std::thread::spawn(move || {
            let mut code = 0;
            if let Some((e, a)) = change {
                code = elevated_wait(e, &a).unwrap_or(0);
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
            let l = Box::new(enumerate());
            unsafe {
                let _ = PostMessageW(Some(HWND(h as _)), WM_LOADED, WPARAM(code as usize), LPARAM(Box::into_raw(l) as isize));
            }
        });
        ctx::animate();
    }

    fn current(&self) -> Option<Service> {
        self.list.iter().find(|s| Some(&s.name) == self.sel.as_ref()).cloned()
    }

    fn rows(&self) -> Vec<usize> {
        let q = self.search.text.to_lowercase();
        (0..self.list.len())
            .filter(|i| {
                let s = &self.list[*i];
                (match self.filter {
                    1 => s.state != 1,
                    2 => s.state == 1,
                    _ => true,
                }) && (q.is_empty() || s.title.to_lowercase().contains(&q) || s.name.to_lowercase().contains(&q))
            })
            .collect()
    }

    fn details(&mut self, s: &mut Surface, x: f32, y: f32, w: f32, h: f32) {
        ui::card(s, x, y, w, h);
        let Some(v) = self.current() else {
            s.glyph('\u{E912}', x, y + h / 2.0 - 70.0, w, 60.0, 40.0, alpha(DIM, 0.5));
            s.text("Select a service", x, y + h / 2.0, w, 22.0, T_BODY, 600, FG, Align::C);
            return;
        };
        let (ix, iw) = (x + 20.0, w - 40.0);
        s.clip(x, y, w, h - 104.0);
        let mut yy = y + 20.0 + s.text_block(&v.title, ix, y + 18.0, iw, 17.0, 700, FG, true) + 6.0;
        s.text(&v.name, ix, yy, iw, 18.0, T_SMALL, 500, DIM, Align::L);
        yy += 28.0;
        let (st, sc) = v.status();
        s.rrect(ix, yy, iw, 38.0, 10.0, alpha(sc, 0.14));
        s.circle(ix + 18.0, yy + 19.0, 5.0, sc);
        s.text(st, ix + 32.0, yy, iw - 40.0, 38.0, T_BODY, 600, FG, Align::L);
        if v.pid != 0 {
            s.text(&format!("Process {}", v.pid), ix, yy, iw - 14.0, 38.0, T_SMALL, 400, DIM, Align::R);
        }
        yy += 52.0;
        for (l, t) in [("Start type", v.start_text()), ("Runs as", &v.account), ("Program", &v.path), ("Description", &v.about)] {
            if t.is_empty() {
                continue;
            }
            s.text(l, ix, yy, iw, 18.0, T_SMALL, 600, DIM, Align::L);
            yy += 26.0 + s.text_block(t, ix, yy + 18.0, iw, T_SMALL + 0.5, 400, FG, true);
        }
        s.unclip();
        let by = y + h - 92.0;
        let bw = (iw - 10.0) / 2.0;
        let run = v.state == 4;
        let hov = self.kit.hover;
        appkit::button(s, ix, by, bw, 32.0, if run { "Stop" } else { "Start" }, hov == Some(H_RUN), true, !self.busy && if run { v.stoppable } else { v.start != 4 && v.state == 1 });
        appkit::button(s, ix + bw + 10.0, by, bw, 32.0, "Restart", hov == Some(H_RESTART), false, !self.busy && run && v.stoppable);
        appkit::button(s, ix, by + 42.0, iw, 32.0, "Start Type\u{2026}", hov == Some(H_TYPE), false, !self.busy);
        if !self.busy {
            if if run { v.stoppable } else { v.start != 4 && v.state == 1 } {
                self.kit.hits.add(H_RUN, ix, by, bw, 32.0);
            }
            if run && v.stoppable {
                self.kit.hits.add(H_RESTART, ix + bw + 10.0, by, bw, 32.0);
            }
            self.kit.hits.add(H_TYPE, ix, by + 42.0, iw, 32.0);
        }
    }
}

impl App for Services {
    fn render(&mut self, s: &mut Surface, w: f32, h: f32) {
        self.kit.hits.clear();
        s.rrect(0.0, 0.0, w, h, 0.0, BG);
        let pad = 20.0;
        let dw = 300.0f32.min(w * 0.36);
        let lw = w - pad * 3.0 - dw;
        let run = self.list.iter().filter(|s| s.state == 4).count();
        ui::bar(s, 0.0, w, "Services", &if self.list.is_empty() { "Reading\u{2026}".into() } else { format!("{} services  \u{00B7}  {run} running", self.list.len()) });
        appkit::button(s, w - 114.0, 11.0, 100.0, 30.0, if self.busy { "Working\u{2026}" } else { "Refresh" }, self.kit.hover == Some(H_RELOAD), false, !self.busy);
        self.kit.hits.add(H_RELOAD, w - 114.0, 11.0, 100.0, 30.0);
        let ty = 58.0;
        let fw = 250.0;
        let hov = self.kit.hover.filter(|h| (H_FILTER..H_FILTER + 3).contains(h)).map(|h| (h - H_FILTER) as usize);
        appkit::segmented(s, pad, ty + 3.0, fw, &["All", "Running", "Stopped"], self.filter, hov);
        for i in 0..3 {
            self.kit.hits.add(H_FILTER + i, pad + fw / 3.0 * i as f32, ty + 3.0, fw / 3.0, 30.0);
        }
        let sw = 220.0f32.min(w * 0.3);
        let sx = w - 124.0 - sw;
        self.search.draw(s, sx, 12.0, sw, 28.0, "Search", self.kit.fade(H_SEARCH));
        self.kit.hits.add(H_SEARCH, sx, 12.0, sw, 28.0);
        let ly = 100.0;
        let lh = h - ly - 16.0;
        self.kit.view_h = lh;
        let rows = self.rows();
        s.clip(pad, ly, lw, lh);
        self.kit.content_begin(s);
        let row = 42.0;
        for (n, i) in rows.iter().enumerate() {
            let y = ly - self.kit.scroll + n as f32 * row;
            if y + row < ly || y > ly + lh {
                continue;
            }
            let v = &self.list[*i];
            let id = H_ROW + *i as u32;
            let (mut ink, mut dim) = (FG, DIM);
            if self.sel.as_ref() == Some(&v.name) {
                ink = ui::selected(s, pad, y + 1.0, lw, row - 2.0);
                dim = alpha(ink, 0.8);
            } else {
                ui::hover_row(s, pad, y + 1.0, lw, row - 2.0, self.kit.fade(id));
            }
            let (st, sc) = v.status();
            s.circle(pad + 16.0, y + row / 2.0, 4.0, sc);
            s.text(&v.title, pad + 32.0, y + 3.0, lw - 190.0, 20.0, T_BODY, 500, ink, Align::L);
            s.text(&v.name, pad + 32.0, y + 21.0, lw - 190.0, 17.0, 11.5, 400, dim, Align::L);
            s.text(st, pad + lw - 150.0, y + 3.0, 138.0, 20.0, T_SMALL, 500, ink, Align::R);
            s.text(v.start_text(), pad + lw - 150.0, y + 21.0, 138.0, 17.0, 11.5, 400, dim, Align::R);
            self.kit.hits.add(id, pad, y.max(ly), lw, row);
        }
        self.kit.content_end(s);
        s.unclip();
        self.kit.content_h = rows.len() as f32 * row;
        self.kit.scrollbar(s, pad + lw + 6.0, ly, lh);
        s.line(pad + lw + 13.0, ly, pad + lw + 13.0, h - 16.0, LINE, 1.0);
        self.details(s, w - pad - dw, ly, dw, lh);
    }

    fn tick(&mut self) -> bool {
        self.kit.tick() || self.search.focused
    }

    fn handle(&mut self, hwnd: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        if let Some(r) = self.kit.common(hwnd, m, wp, lp) {
            return Some(r);
        }
        match m {
            WM_LOADED => {
                self.list = *unsafe { Box::from_raw(lp.0 as *mut Vec<Service>) };
                self.busy = false;
                appkit::redraw(hwnd);
                if wp.0 != 0 {
                    let why = std::io::Error::from_raw_os_error(wp.0 as i32).to_string();
                    appkit::warn(hwnd, &format!("Windows could not change this service. {}", why.split(" (os").next().unwrap_or("")));
                }
                ctx::animate();
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                let id = self.kit.clicked(lp);
                self.search.focused = id == Some(H_SEARCH);
                match id {
                    Some(H_RELOAD) if !self.busy => self.load(None),
                    Some(n) if (H_FILTER..H_FILTER + 3).contains(&n) => {
                        self.filter = (n - H_FILTER) as usize;
                        self.kit.new_page();
                    }
                    Some(n) if n >= H_ROW => self.sel = self.list.get((n - H_ROW) as usize).map(|s| s.name.clone()),
                    Some(H_RUN) => {
                        if let Some(v) = self.current() {
                            if v.state != 4 {
                                self.load(Some(("sc.exe", format!("start \"{}\"", v.name))));
                            } else if appkit::ask(hwnd, &format!("Stop {}? Programs or Windows features that use it may stop working.", v.title)) {
                                self.load(Some(("sc.exe", format!("stop \"{}\"", v.name))));
                            }
                        }
                    }
                    Some(H_RESTART) => {
                        if let Some(v) = self.current() {
                            if appkit::ask(hwnd, &format!("Restart {}? Programs that use it are interrupted for a moment.", v.title)) {
                                self.load(Some(("cmd.exe", format!("/c net stop \"{0}\" /y & net start \"{0}\"", v.name))));
                            }
                        }
                    }
                    Some(H_TYPE) => {
                        if let Some(v) = self.current() {
                            let mut p = POINT::default();
                            unsafe {
                                let _ = GetCursorPos(&mut p);
                            }
                            let t = match menu::show(&[Entry::Item(1, "Automatic"), Entry::Item(2, "Automatic (delayed)"), Entry::Item(3, "Manual"), Entry::Sep, Entry::Item(4, "Disabled")], p.x, p.y, true) {
                                1 => "auto",
                                2 => "delayed-auto",
                                3 => "demand",
                                4 if appkit::ask(hwnd, &format!("Disable {}? It will not start again until you change this back. Some services are needed by Windows itself.", v.title)) => "disabled",
                                _ => "",
                            };
                            if !t.is_empty() {
                                self.load(Some(("sc.exe", format!("config \"{}\" start= {t}", v.name))));
                            }
                        }
                    }
                    _ => {}
                }
                ctx::animate();
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_CHAR => {
                self.search.focused = true;
                if self.search.key(m, wp) {
                    self.kit.scroll_to = 0.0;
                }
                ctx::animate();
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            _ => None,
        }
    }
}

pub fn main() {
    appkit::run(Spec { kind: Kind::Services, title: "Services".into(), w: 980.0, h: 680.0, min: (760.0, 480.0), resizable: true }, |hwnd| {
        let mut a = Services { hwnd, kit: Kit::default(), list: Vec::new(), sel: None, filter: 0, search: Input::default(), busy: false };
        a.kit.new_page();
        a.load(None);
        Box::new(a)
    });
}
