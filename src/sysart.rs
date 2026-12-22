//! The pictures and live numbers of System Settings: this PC with its wallpaper, load, sound level,
//! battery, storage by kind, the way to the internet, wallpapers, the clock and recent use of the
//! camera and microphone. Slow work runs on other threads and arrives with `WM_DATA`.
use crate::gfx::{self, alpha, rgb, Align, Color, Px, Surface, ACCENT, DIM, FG};
use crate::reg::{self, Root};
use crate::ui::{self, BLUE, GREEN, ORANGE, RED, WHITE};
use crate::{appkit, cfg, ctx, desktop, sys, wlan};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use windows::Win32::Foundation::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const WM_DATA: u32 = WM_APP + 62;

pub const PURPLE: Color = rgb(0xaf6bf2);
pub const TEAL: Color = rgb(0x40c4d8);
const PINK: Color = rgb(0xff5c8a);
const GRAY: Color = rgb(0x8e8e96);

/// Results of the other threads
#[derive(Default)]
pub struct Data {
    pub wifi: Option<wlan::Wifi>,
    pub busy: String,
    pub error: String,
    /// used space of the system drive by kind
    pub kinds: Vec<(&'static str, u64)>,
    pub counting: bool,
    /// virus protection, date of the last update
    pub safe: Option<(bool, String)>,
    /// None = not known yet, Some(None) = no adapter
    pub bluetooth: Option<Option<bool>>,
}

pub fn data<R>(f: impl FnOnce(&mut Data) -> R) -> R {
    static D: Mutex<Option<Data>> = Mutex::new(None);
    f(D.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(Data::default))
}

pub fn tell(h: isize) {
    unsafe {
        let _ = PostMessageW(Some(HWND(h as _)), WM_DATA, WPARAM(0), LPARAM(0));
    }
}

pub fn work(h: HWND, f: impl FnOnce() + Send + 'static) {
    let h = h.0 as isize;
    std::thread::spawn(move || {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        f();
        tell(h);
    });
}

// ---------- live numbers ----------

#[derive(Default)]
pub struct Live {
    pub cpu: Vec<f32>,
    pub mem: (u64, u64),
    pub down: Vec<f32>,
    pub up: Vec<f32>,
    /// highest sound level of the last moment
    pub level: f32,
    prev: (u64, u64),
    net: Option<(u64, u64, std::time::Instant)>,
}

fn push(v: &mut Vec<f32>, x: f32) {
    v.push(x);
    if v.len() > 60 {
        v.remove(0);
    }
}

impl Live {
    pub fn load(&mut self) {
        use windows::Win32::System::SystemInformation::*;
        use windows::Win32::System::Threading::GetSystemTimes;
        let ft = |f: FILETIME| (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64;
        unsafe {
            let (mut i, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
            if GetSystemTimes(Some(&mut i), Some(&mut k), Some(&mut u)).is_ok() {
                let (idle, all) = (ft(i), ft(k) + ft(u));
                if self.prev.1 > 0 && all > self.prev.1 {
                    push(&mut self.cpu, (1.0 - (idle - self.prev.0) as f32 / (all - self.prev.1) as f32).clamp(0.0, 1.0));
                }
                self.prev = (idle, all);
            }
            let mut ms = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
            if GlobalMemoryStatusEx(&mut ms).is_ok() {
                self.mem = (ms.ullTotalPhys - ms.ullAvailPhys, ms.ullTotalPhys);
            }
        }
    }

    /// Bytes per second through the real network adapters
    pub fn network(&mut self) {
        use windows::Win32::NetworkManagement::IpHelper::*;
        use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
        let (mut rx, mut tx) = (0u64, 0u64);
        unsafe {
            let mut t: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
            if GetIfTable2(&mut t).0 != 0 || t.is_null() {
                return;
            }
            for r in std::slice::from_raw_parts((*t).Table.as_ptr(), (*t).NumEntries as usize) {
                // bit 0: a real adapter, not a filter or a tunnel on top of it
                if r.OperStatus == IfOperStatusUp && r.InterfaceAndOperStatusFlags._bitfield & 1 != 0 {
                    rx += r.InOctets;
                    tx += r.OutOctets;
                }
            }
            FreeMibTable(t as _);
        }
        let now = std::time::Instant::now();
        if let Some((r, x, at)) = self.net {
            let s = now.duration_since(at).as_secs_f32().max(0.1);
            push(&mut self.down, rx.saturating_sub(r) as f32 / s);
            push(&mut self.up, tx.saturating_sub(x) as f32 / s);
        }
        self.net = Some((rx, tx, now));
    }
}

/// Address of this PC in the local network. Nothing is sent: connecting a UDP socket only picks the route.
pub fn address() -> String {
    std::net::UdpSocket::bind("0.0.0.0:0").and_then(|s| s.connect("192.0.2.1:9").and_then(|_| s.local_addr())).map(|a| a.ip().to_string()).unwrap_or_default()
}

pub fn graphics() -> String {
    let base = "SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}";
    let mut v: Vec<String> = (0..6).filter_map(|i| reg::sz(Root::Lm, &format!("{base}\\{i:04}"), "DriverDesc")).filter(|n| !n.contains("Basic") && !n.contains("Virtual")).collect();
    v.dedup();
    v.join(", ").replace("(TM)", "").replace("(R)", "")
}

/// (width, height, refresh rate) of the main screen
pub fn screen_mode() -> (u32, u32, u32) {
    use windows::Win32::Graphics::Gdi::*;
    let mut m = DEVMODEW { dmSize: std::mem::size_of::<DEVMODEW>() as u16, ..Default::default() };
    unsafe {
        let _ = EnumDisplaySettingsW(None, ENUM_CURRENT_SETTINGS, &mut m);
    }
    (m.dmPelsWidth, m.dmPelsHeight, m.dmDisplayFrequency)
}

/// Sizes of the usual folders on the system drive. Takes a while, so the result is kept for three days.
pub fn count(h: HWND) {
    let busy = data(|d| std::mem::replace(&mut d.counting, true) || !d.kinds.is_empty());
    if busy {
        return;
    }
    let to = h.0 as isize;
    std::thread::spawn(move || {
        let file = cfg::dir().join("storage.txt");
        const NAMES: [&str; 6] = ["Apps", "Windows", "Documents", "Photos & Videos", "Downloads", "App Data"];
        let fresh = std::fs::metadata(&file).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).map(|e| e.as_secs() < 3 * 86400).unwrap_or(false);
        if let Some(t) = fresh.then(|| std::fs::read_to_string(&file).ok()).flatten() {
            let v: Vec<u64> = t.lines().filter_map(|l| l.parse().ok()).collect();
            if v.len() == NAMES.len() {
                data(|d| {
                    d.kinds = NAMES.iter().copied().zip(v).collect();
                    d.counting = false;
                });
                return tell(to);
            }
        }
        unsafe {
            use windows::Win32::System::Threading::*;
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
        }
        let env = |k: &str| std::env::var(k).unwrap_or_default();
        let home = env("USERPROFILE");
        let sets: [Vec<String>; 6] = [
            vec![env("ProgramFiles"), env("ProgramFiles(x86)"), format!("{}\\Programs", env("LOCALAPPDATA"))],
            vec![env("SystemRoot")],
            vec![format!("{home}\\Documents"), format!("{home}\\Desktop")],
            vec![format!("{home}\\Pictures"), format!("{home}\\Videos"), format!("{home}\\Music")],
            vec![format!("{home}\\Downloads")],
            vec![format!("{home}\\AppData"), env("ProgramData")],
        ];
        let mut out = Vec::new();
        let mut programs = 0;
        for (n, dirs) in NAMES.iter().zip(&sets) {
            let sizes: Vec<u64> = dirs.iter().filter(|d| d.len() > 3 && d.to_lowercase().starts_with(&env("SystemDrive").to_lowercase())).map(|d| weigh(std::path::Path::new(d))).collect();
            let mut size: u64 = sizes.iter().sum();
            if *n == "Apps" {
                programs = sizes.last().copied().unwrap_or(0);
            }
            if *n == "App Data" {
                // its Programs folder is counted with the apps
                size = size.saturating_sub(programs);
            }
            out.push((*n, size));
            data(|d| d.kinds = out.clone());
            tell(to);
        }
        let _ = std::fs::write(file, out.iter().map(|k| k.1.to_string()).collect::<Vec<_>>().join("\n"));
        data(|d| d.counting = false);
        tell(to);
    });
}

fn weigh(dir: &std::path::Path) -> u64 {
    use windows::core::HSTRING;
    use windows::Win32::Storage::FileSystem::*;
    let mut sum = 0;
    let mut todo = vec![dir.as_os_str().to_owned()];
    while let Some(d) = todo.pop() {
        let mut all = d.clone();
        all.push("\\*");
        let mut f = WIN32_FIND_DATAW::default();
        let Ok(h) = (unsafe { FindFirstFileExW(&HSTRING::from(all.as_os_str()), FindExInfoBasic, &mut f as *mut _ as _, FindExSearchNameMatch, None, FIND_FIRST_EX_LARGE_FETCH) }) else { continue };
        loop {
            let n = &f.cFileName[..f.cFileName.iter().position(|c| *c == 0).unwrap_or(0)];
            // links are counted where they point to; files kept online take no space
            if f.dwFileAttributes & (0x400 | 0x1000 | 0x40_0000) == 0 {
                if f.dwFileAttributes & 0x10 == 0 {
                    sum += (f.nFileSizeHigh as u64) << 32 | f.nFileSizeLow as u64;
                } else if n != [46] && n != [46, 46] {
                    let name: std::ffi::OsString = std::os::windows::ffi::OsStringExt::from_wide(n);
                    // its files are the same ones as in System32 under a second name
                    if !name.eq_ignore_ascii_case("WinSxS") {
                        let mut p = d.clone();
                        p.push("\\");
                        p.push(name);
                        todo.push(p);
                    }
                }
            }
            if unsafe { FindNextFileW(h, &mut f) }.is_err() {
                break;
            }
        }
        unsafe {
            let _ = FindClose(h);
        }
    }
    sum
}

pub fn firewall() -> bool {
    ["StandardProfile", "PublicProfile"].iter().all(|p| reg::dword(Root::Lm, &format!("SYSTEM\\CurrentControlSet\\Services\\SharedAccess\\Parameters\\FirewallPolicy\\{p}"), "EnableFirewall") != Some(0))
}

/// Apps that used the camera, microphone or location, most recent first: (sign, app, what, when)
pub fn recent_use() -> Vec<(char, String, &'static str, String)> {
    let base = "Software\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore";
    let mut v: Vec<(u64, char, String, &'static str)> = Vec::new();
    for (key, g, what) in [("webcam", '\u{E722}', "Camera"), ("microphone", '\u{E720}', "Microphone"), ("location", '\u{E81D}', "Location")] {
        for (sub, plain) in [("", false), ("\\NonPackaged", true)] {
            let p = format!("{base}\\{key}{sub}");
            for app in reg::subkeys(Root::Cu, &p) {
                let Some((_, b)) = reg::raw(Root::Cu, &format!("{p}\\{app}"), "LastUsedTimeStart").filter(|r| r.1.len() == 8) else { continue };
                let t = u64::from_le_bytes(b.try_into().unwrap_or_default());
                if t == 0 {
                    continue;
                }
                let name = if plain {
                    let path = app.replace('#', "\\");
                    let f = path.rsplit('\\').next().unwrap_or(&path);
                    let d = if std::path::Path::new(&path).is_file() { crate::taskmgr::describe(&path) } else { String::new() };
                    if d.is_empty() { f.strip_suffix(".exe").unwrap_or(f).to_string() } else { d }
                } else {
                    let f = app.split('_').next().unwrap_or(&app);
                    f.rsplit('.').next().unwrap_or(f).trim_start_matches("Windows").to_string()
                };
                v.push((t, g, name, what));
            }
        }
    }
    v.sort_by_key(|x| std::cmp::Reverse(x.0));
    let now = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) + 11_644_473_600) * 10_000_000;
    v.into_iter().take(6).map(|(t, g, n, w)| (g, capital(&n), w, ago(now.saturating_sub(t) / 10_000_000))).collect()
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

pub fn ago(s: u64) -> String {
    let n = |v: u64, u: &str| format!("{v} {u}{} ago", if v == 1 { "" } else { "s" });
    match s {
        0..=59 => "Just now".into(),
        60..=3599 => n(s / 60, "minute"),
        3600..=86_399 => n(s / 3600, "hour"),
        86_400..=2_591_999 => n(s / 86_400, "day"),
        2_592_000..=31_535_999 => n(s / 2_592_000, "month"),
        _ => n(s / 31_536_000, "year"),
    }
}

/// Wallpapers used before, then the ones that come with Windows
pub fn wallpapers() -> Vec<String> {
    let k = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Wallpapers";
    let mut v: Vec<String> = (0..5).filter_map(|i| reg::sz(Root::Cu, k, &format!("BackgroundHistoryPath{i}"))).collect();
    let web = std::path::Path::new(&std::env::var("SystemRoot").unwrap_or_default()).join("Web\\Wallpaper");
    let mut own: Vec<String> = std::fs::read_dir(web)
        .into_iter()
        .flatten()
        .flatten()
        .flat_map(|d| std::fs::read_dir(d.path()).into_iter().flatten().flatten().map(|f| f.path()))
        .filter(|p| crate::foto::is_image(p))
        .map(|p| p.to_string_lossy().to_string())
        .collect();
    own.sort();
    v.extend(own);
    let mut seen = Vec::new();
    v.retain(|p| {
        let l = p.to_lowercase();
        let ok = !seen.contains(&l) && std::path::Path::new(p).is_file();
        seen.push(l);
        ok
    });
    v.truncate(8);
    v
}

/// Picture of the signed-in account
pub fn account_picture() -> Option<String> {
    let base = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\AccountPicture\\Users";
    let me = std::env::var("USERPROFILE").unwrap_or_default().to_lowercase();
    let list = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\ProfileList";
    reg::subkeys(Root::Lm, base)
        .into_iter()
        .filter(|sid| reg::sz(Root::Lm, &format!("{list}\\{sid}"), "ProfileImagePath").map(|p| p.to_lowercase() == me).unwrap_or(false))
        .find_map(|sid| ["Image448", "Image240", "Image192", "Image96"].iter().find_map(|n| reg::sz(Root::Lm, &format!("{base}\\{sid}"), n)))
        .filter(|p| std::path::Path::new(p).is_file())
}

// ---------- drawing ----------

/// A picture from a file that fills a box with round corners; prepared on another thread
pub fn photo(s: &mut Surface, path: &str, x: f32, y: f32, w: f32, h: f32, r: f32) -> bool {
    type Made = HashMap<String, Option<Arc<Px>>>;
    static MADE: Mutex<Option<Made>> = Mutex::new(None);
    if path.is_empty() {
        return false;
    }
    let k = appkit::k();
    let (pw, ph) = ((w * k).round().max(1.0) as u32, (h * k).round().max(1.0) as u32);
    let key = format!("photo|{path}|{pw}x{ph}|{r}");
    let mut m = MADE.lock().unwrap_or_else(|e| e.into_inner());
    let m = m.get_or_insert_with(HashMap::new);
    match m.get(&key) {
        Some(Some(px)) => {
            s.image(&key, px, x, y, w, h);
            true
        }
        Some(None) => false,
        None => {
            m.insert(key.clone(), None);
            let (path, r) = (path.to_string(), r * k);
            std::thread::spawn(move || {
                unsafe {
                    let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
                }
                let Some(mut buf) = desktop::cover(&path, pw, ph, "fill", [0, 0, 0]) else { return };
                for y in 0..ph {
                    for x in 0..pw {
                        let (dx, dy) = (r - x.min(pw - 1 - x) as f32 - 0.5, r - y.min(ph - 1 - y) as f32 - 0.5);
                        if dx > 0.0 && dy > 0.0 {
                            let a = (r - dx.hypot(dy) + 0.5).clamp(0.0, 1.0);
                            let i = ((y * pw + x) * 4) as usize;
                            buf[i..i + 4].iter_mut().for_each(|c| *c = (*c as f32 * a) as u8);
                        }
                    }
                }
                MADE.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(key, Some(Arc::new(Px { w: pw, h: ph, buf })));
                ctx::post(ctx::msg_hwnd(), ctx::WM_ICON);
            });
            false
        }
    }
}

/// The desktop as it is now, or its color
pub fn wallpaper(s: &mut Surface, x: f32, y: f32, w: f32, h: f32, r: f32) {
    let a = gfx::accent();
    let raw = s.raw;
    if !photo(s, &desktop::picture(), x, y, w, h, r) {
        s.raw = true;
        s.grad(x, y, w, h, r, (a.0 * 0.5 + 0.08, a.1 * 0.5 + 0.08, a.2 * 0.5 + 0.1, 1.0), rgb(0x0d1420));
        s.raw = raw;
    }
}

/// A laptop with the wallpaper on its screen; `w` = width of the lid
pub fn laptop(s: &mut Surface, x: f32, y: f32, w: f32) {
    let h = w * 0.64;
    s.raw = true;
    s.rrect(x, y, w, h, 10.0, rgb(0x2b2c30));
    s.rrect(x + 1.0, y + 1.0, w - 2.0, h - 2.0, 9.0, rgb(0x08080a));
    s.raw = false;
    let b = 6.0;
    wallpaper(s, x + b, y + b, w - b * 2.0, h - b * 2.0, 5.0);
    s.raw = true;
    // menu bar and Dock
    s.rrect(x + b, y + b, w - b * 2.0, 6.0, 0.0, (0.0, 0.0, 0.0, 0.55));
    let dw = w * 0.4;
    s.rrect(x + (w - dw) / 2.0, y + h - b - 16.0, dw, 12.0, 4.0, (0.06, 0.06, 0.08, 0.72));
    for (i, c) in [0x36a3f7, 0xffc021, 0xff5c8a, 0xc05af2, 0x30b866, 0x8e8e96].iter().enumerate() {
        s.rrect(x + (w - dw) / 2.0 + dw * (i as f32 + 0.5) / 6.0 - 4.0, y + h - b - 14.0, 8.0, 8.0, 2.4, rgb(*c));
    }
    // base
    let (bw, by) = (w * 1.2, y + h + 1.0);
    let bx = x - (bw - w) / 2.0;
    s.grad(bx, by, bw, 11.0, 5.0, rgb(0xd5d7dc), rgb(0x8d9098));
    s.rrect(bx, by, bw, 5.0, 1.5, rgb(0xd5d7dc));
    s.rrect(x + w / 2.0 - w * 0.09, by, w * 0.18, 4.0, 2.0, rgb(0xa9acb4));
    s.raw = false;
}

/// Name of this PC beside its picture
pub fn pc(s: &mut Surface, x: f32, y: f32, w: f32, name: &str, win: &str, specs: &[(&str, String)]) {
    let lw = (w * 0.36).clamp(180.0, 250.0);
    laptop(s, x + lw * 0.1, y + 8.0, lw);
    let tx = x + lw * 1.2 + 34.0;
    let tw = x + w - tx;
    s.text(name, tx, y + 2.0, tw, 38.0, 28.0, 700, FG, Align::L);
    s.text(win, tx, y + 40.0, tw, 20.0, 13.0, 400, DIM, Align::L);
    let mut ty = y + 78.0;
    for (a, b) in specs {
        s.text(a, tx, ty, 86.0, 24.0, 12.5, 400, DIM, Align::L);
        s.text(b, tx + 88.0, ty, tw - 88.0, 24.0, 12.5, 500, FG, Align::L);
        ty += 25.0;
    }
}

/// Large numbers side by side with thin lines between them: (label, number, small text, part, color)
pub fn numbers(s: &mut Surface, x: f32, y: f32, w: f32, list: &[(&str, String, String, f32, Color)], cpu: &[f32]) {
    let cw = w / list.len() as f32;
    for (i, (label, big, small, t, c)) in list.iter().enumerate() {
        let cx = x + cw * i as f32 + if i > 0 { 20.0 } else { 0.0 };
        let iw = cw - if i > 0 { 20.0 } else { 0.0 } - if i + 1 < list.len() { 20.0 } else { 0.0 };
        if i > 0 {
            s.line(cx - 20.0, y + 4.0, cx - 20.0, y + 84.0, alpha(FG, 0.1), 1.0);
        }
        s.text(label, cx, y, iw, 18.0, 12.0, 600, *c, Align::L);
        s.text(big, cx, y + 17.0, iw, 38.0, 28.0, 600, FG, Align::L);
        let bw = s.measure(big, 28.0, 600);
        s.text(small, cx + bw + 8.0, y + 26.0, (iw - bw - 8.0).max(1.0), 24.0, 12.0, 400, DIM, Align::L);
        if i == 0 && cpu.len() > 1 {
            // the last minute as thin columns
            let n = ((iw + 2.0) / 5.0) as usize;
            for j in 0..n {
                let v = (cpu.len() + j).checked_sub(n).and_then(|q| cpu.get(q)).copied().unwrap_or(0.0);
                let h = (v * 24.0).max(2.0);
                s.rrect(cx + j as f32 * 5.0, y + 86.0 - h, 3.0, h, 1.5, alpha(*c, if v > 0.0 { 1.0 } else { 0.25 }));
            }
        } else {
            ui::meter(s, cx, y + 70.0, iw, 8.0, *t, *c);
        }
    }
}

/// Volume as a row of bars that is also the slider; bars light up with the sound that plays
pub fn volume(s: &mut Surface, x: f32, y: f32, w: f32, vol: f32, level: f32, mute: bool, hover: f32) {
    let n = ((w + 4.0) / 9.0) as usize;
    let step = (w + 4.0) / n as f32;
    let loud = (level * vol).sqrt() * n as f32;
    for i in 0..n {
        let t = (i as f32 + 0.5) / n as f32;
        // the row rises like a loudness wedge
        let h = 14.0 + 40.0 * t.powf(1.3) + 3.0 * hover;
        let on = t <= vol;
        let c = if !on { alpha(FG, 0.1) } else if mute { alpha(FG, 0.3) } else if (i as f32) < loud { ACCENT } else { alpha(ACCENT, 0.42) };
        s.rrect(x + i as f32 * step, y + 58.0 - h, step - 4.0, h, 2.5, c);
    }
}

/// The screen with its wallpaper, darker with less brightness
pub fn monitor(s: &mut Surface, x: f32, y: f32, w: f32, bright: f32) {
    let h = w * 0.6;
    s.raw = true;
    s.rrect(x, y, w, h, 9.0, rgb(0x2b2c30));
    s.rrect(x + 1.0, y + 1.0, w - 2.0, h - 2.0, 8.0, rgb(0x08080a));
    s.raw = false;
    wallpaper(s, x + 6.0, y + 6.0, w - 12.0, h - 12.0, 4.0);
    s.raw = true;
    s.rrect(x + 6.0, y + 6.0, w - 12.0, h - 12.0, 4.0, (0.0, 0.0, 0.0, (1.0 - bright) * 0.72));
    s.grad(x + w / 2.0 - 13.0, y + h, 26.0, 18.0, 0.0, rgb(0x9a9da5), rgb(0xc9ccd2));
    s.rrect(x + w / 2.0 - 36.0, y + h + 17.0, 72.0, 5.0, 2.5, rgb(0xb4b7be));
    s.raw = false;
}

/// A large battery and what it does now
pub fn battery(s: &mut Surface, x: f32, y: f32, w: f32, state: Option<(u8, bool)>) {
    let (bw, bh) = ((w * 0.42).clamp(200.0, 290.0), 112.0);
    let (pct, plug) = state.unwrap_or((100, true));
    let c = if plug || pct > 20 { GREEN } else if pct > 10 { ORANGE } else { RED };
    s.rrect_line(x + 1.5, y + 11.5, bw, bh, 24.0, alpha(FG, 0.32), 3.0);
    s.rrect(x + bw + 7.0, y + 11.5 + bh / 2.0 - 17.0, 7.0, 34.0, 3.5, alpha(FG, 0.32));
    let full = bw - 14.0;
    let t = appkit::glide("battery-fill", pct as f32 / 100.0);
    s.raw = true;
    s.grad(x + 8.5, y + 18.5, (full * t).max(24.0), bh - 14.0, 17.0, (c.0 * 0.8 + 0.2, c.1 * 0.8 + 0.2, c.2 * 0.8 + 0.2, 1.0), c);
    if plug {
        s.glyph('\u{E945}', x + 1.5, y + 11.5, bw, bh, 40.0, WHITE);
    }
    s.raw = false;
    let tx = x + bw + 46.0;
    let tw = (x + w - tx).max(1.0);
    let (big, a, b) = match state {
        None => ("Plugged in".to_string(), "This PC has no battery".to_string(), String::new()),
        Some((p, true)) => (format!("{p}%"), if p >= 100 { "Fully charged".into() } else { "Charging".into() }, "Using the power adapter".into()),
        Some((p, false)) => (
            format!("{p}%"),
            match sys::battery_left() {
                Some(t) if t >= 3600 => format!("About {} h {} min left", t / 3600, t % 3600 / 60),
                Some(t) => format!("About {} min left", t / 60),
                None => "On battery".into(),
            },
            "Not plugged in".into(),
        ),
    };
    s.text(&big, tx, y + 12.0, tw, 62.0, if state.is_some() { 52.0 } else { 30.0 }, 600, FG, Align::L);
    s.text(&a, tx + 2.0, y + 76.0, tw, 22.0, 15.0, 500, FG, Align::L);
    s.text(&b, tx + 2.0, y + 98.0, tw, 20.0, 12.5, 400, DIM, Align::L);
}

/// One power mode as a dial
#[allow(clippy::too_many_arguments)]
pub fn dial(s: &mut Surface, x: f32, y: f32, w: f32, h: f32, name: &str, about: &str, t: f32, c: Color, on: bool, hover: f32) {
    s.rrect(x, y, w, h, 13.0, alpha(FG, 0.05 + 0.04 * hover));
    if on {
        s.rrect_line(x + 1.0, y + 1.0, w - 2.0, h - 2.0, 12.0, ACCENT, 2.0);
    }
    let (cx, cy, r) = (x + 48.0, y + h / 2.0 + 8.0, 27.0);
    let p = |t: f32, r: f32| {
        let a = std::f32::consts::PI * (1.0 + t);
        (cx + r * a.cos(), cy + r * a.sin())
    };
    let n = 22;
    for i in 0..n {
        let v = i as f32 / (n - 1) as f32;
        let (a, b) = (p(v, r - 6.0), p(v, r));
        s.line(a.0, a.1, b.0, b.1, if v <= t { c } else { alpha(FG, 0.18) }, 2.0);
    }
    let (a, b) = (p(t, r - 10.0), (cx, cy));
    s.line(a.0, a.1, b.0, b.1, FG, 2.5);
    s.circle(cx, cy, 3.5, FG);
    s.text(name, x + 88.0, y + h / 2.0 - 19.0, w - 94.0, 20.0, 13.5, 600, FG, Align::L);
    s.text(about, x + 88.0, y + h / 2.0 + 1.0, w - 94.0, 18.0, 11.5, 400, DIM, Align::L);
}

const KINDS: [Color; 7] = [BLUE, GRAY, ORANGE, PINK, GREEN, PURPLE, TEAL];

/// A drive as one thick bar; the system drive shows what fills it
#[allow(clippy::too_many_arguments)]
pub fn drive(s: &mut Surface, x: f32, y: f32, w: f32, label: &str, total: u64, free: u64, kinds: Option<(&[(&'static str, u64)], bool)>, hover: f32) {
    let used = total.saturating_sub(free);
    s.text(label, x, y, w * 0.6, 24.0, 17.0, 600, FG, Align::L);
    s.text(&format!("{} free of {}", ui::bytes(free), ui::bytes(total)), x + w * 0.4, y, w * 0.6, 24.0, 13.0, 400, if free * 10 < total { RED } else { DIM }, Align::R);
    let (by, bh) = (y + 32.0, 26.0);
    s.rrect(x, by, w, bh, 8.0, alpha(FG, 0.09 + 0.04 * hover));
    let part = |v: u64| w * v as f32 / total.max(1) as f32;
    let Some((list, counting)) = kinds else {
        let c = if used as f32 / total.max(1) as f32 > 0.9 { RED } else { BLUE };
        s.rrect(x, by, part(used).max(10.0), bh, 8.0, c);
        return;
    };
    s.clip(x, by, part(used).max(10.0), bh);
    s.rrect(x, by, w, bh, 8.0, KINDS[6]);
    let mut at = x;
    let mut left = used;
    for (i, (_, v)) in list.iter().enumerate() {
        let v = (*v).min(left);
        left -= v;
        let pw = part(v);
        if pw > 0.3 {
            s.rrect(if i == 0 { at } else { at - 0.3 }, by, pw + 0.3, bh, if i == 0 { 8.0 } else { 0.0 }, KINDS[i]);
            if i == 0 {
                s.rrect(at + pw / 2.0, by, pw / 2.0, bh, 0.0, KINDS[i]);
            }
            s.line(at + pw, by, at + pw, by + bh, appkit::BG, 1.5);
        }
        at += pw;
    }
    s.unclip();
    // what the colors mean
    let mut all: Vec<(&str, u64)> = list.to_vec();
    all.push((if counting { "Counting\u{2026}" } else { "System & Other" }, left));
    let per = if w > 560.0 { 4 } else { 3 };
    for (i, (n, v)) in all.iter().enumerate() {
        let c = if i + 1 == all.len() { KINDS[6] } else { KINDS[i] };
        let (lx, ly) = (x + (i % per) as f32 * w / per as f32, by + bh + 14.0 + (i / per) as f32 * 38.0);
        s.rrect(lx, ly + 4.0, 10.0, 10.0, 3.0, c);
        s.text(n, lx + 17.0, ly, w / per as f32 - 20.0, 18.0, 12.5, 500, FG, Align::L);
        s.text(&ui::bytes(*v), lx + 17.0, ly + 16.0, w / per as f32 - 20.0, 16.0, 11.5, 400, DIM, Align::L);
    }
}

/// This PC, the router and the internet, joined by lines that are broken where the connection is
pub fn route(s: &mut Surface, x: f32, y: f32, w: f32, pc: &str, via: &str, wifi: Option<u32>, online: bool) {
    let linked = online || wifi.is_some();
    let at = [x + 62.0, x + w / 2.0, x + w - 62.0];
    let cy = y + 38.0;
    for (i, on) in [(0, linked), (1, online)] {
        let (a, b) = (at[i] + 42.0, at[i + 1] - 42.0);
        let n = ((b - a) / 11.0) as usize;
        for j in 0..=n {
            let t = j as f32 / n.max(1) as f32;
            let gap = !on && (t - 0.5).abs() < 0.12;
            if !gap {
                s.circle(a + (b - a) * t, cy, 2.2, if on { GREEN } else { alpha(FG, 0.22) });
            }
        }
        if !on {
            s.glyph('\u{E711}', (a + b) / 2.0 - 12.0, cy - 12.0, 24.0, 24.0, 13.0, RED);
        }
    }
    let mid = match wifi {
        Some(_) => '\u{E701}',
        None => '\u{E839}',
    };
    let list = [(pc.to_string(), "This PC".to_string(), '\u{E7F8}', true), (via.to_string(), wifi.map(|v| format!("Wi-Fi, signal {v}%")).unwrap_or(if linked { "Cable".into() } else { "Not connected".into() }), mid, linked), ("Internet".to_string(), if online { "Connected".into() } else { "Offline".into() }, '\u{E774}', online)];
    for (i, (a, b, g, on)) in list.iter().enumerate() {
        let cx = at[i];
        s.circle(cx, cy, 32.0, if *on { alpha(BLUE, 0.17) } else { alpha(FG, 0.07) });
        s.glyph(*g, cx - 32.0, cy - 32.0, 64.0, 64.0, 26.0, if *on { BLUE } else { DIM });
        let tw = (w / 3.0 - 8.0).min(200.0);
        let tx = (cx - tw / 2.0).clamp(x - 8.0, x + w + 8.0 - tw);
        let tx = if i == 0 { cx - 90.0 } else if i == 2 { cx - 90.0 } else { tx };
        let tw = if i == 1 { tw } else { 180.0 };
        s.text(a, tx, y + 78.0, tw, 20.0, 13.5, 600, FG, Align::C);
        s.text(b, tx, y + 97.0, tw, 18.0, 12.0, 400, DIM, Align::C);
    }
}

pub fn rate(v: f32) -> String {
    // network speed is given in bits
    let b = v * 8.0;
    if b >= 1e6 {
        format!("{:.1} Mbps", b / 1e6)
    } else {
        format!("{:.0} kbps", b / 1e3)
    }
}

/// Two mirrored speed graphs over one line: download above, upload below
pub fn speed(s: &mut Surface, x: f32, y: f32, w: f32, down: &[f32], up: &[f32]) {
    let top = down.iter().chain(up).copied().fold(30_000.0f32, f32::max);
    let (mid, h) = (y + 58.0, 44.0);
    let gx = x + 130.0;
    let n = ((x + w - gx) / 6.0) as usize;
    for (v, dir, c) in [(down, -1.0f32, BLUE), (up, 1.0, PURPLE)] {
        for i in 0..n {
            let q = (v.len() + i).checked_sub(n).and_then(|q| v.get(q)).copied().unwrap_or(0.0);
            let bh = ((q / top).sqrt() * h).max(1.5);
            s.rrect(gx + i as f32 * 6.0, if dir < 0.0 { mid - 1.0 - bh } else { mid + 1.0 }, 4.0, bh, 2.0, if q > 0.0 { c } else { alpha(c, 0.25) });
        }
        let ty = if dir < 0.0 { y + 10.0 } else { y + 62.0 };
        s.circle(x + 5.0, ty + 9.0, 4.0, c);
        s.text(if dir < 0.0 { "Download" } else { "Upload" }, x + 16.0, ty, 110.0, 18.0, 12.0, 400, DIM, Align::L);
        s.text(&rate(v.last().copied().unwrap_or(0.0)), x + 16.0, ty + 17.0, 112.0, 22.0, 15.0, 600, FG, Align::L);
    }
}

/// The desktop in light or dark colors
pub fn mode(s: &mut Surface, x: f32, y: f32, w: f32, h: f32, name: &str, dark: bool, on: bool, hover: f32) {
    wallpaper(s, x, y, w, h, 12.0);
    s.raw = true;
    if dark {
        s.rrect(x, y, w, h, 12.0, (0.0, 0.0, 0.05, 0.42));
    }
    let (bg, side, ink) = if dark { (rgb(0x1e1e1f), rgb(0x2a2a2d), WHITE) } else { (WHITE, rgb(0xececf0), rgb(0x1c1c1e)) };
    let (wx, wy, ww, wh) = (x + w * 0.16, y + h * 0.2, w * 0.68, h * 0.56);
    s.shadow(wx, wy, ww, wh, 7.0, 9.0, 0.5);
    s.rrect(wx, wy, ww, wh, 7.0, bg);
    s.rrect(wx, wy, ww * 0.3, wh, 7.0, side);
    for (i, c) in [0xff5f57, 0xfebc2e, 0x28c840].iter().enumerate() {
        s.circle(wx + 10.0 + i as f32 * 8.0, wy + 10.0, 2.7, rgb(*c));
    }
    let a = gfx::accent();
    s.rrect(wx + 6.0, wy + 22.0, ww * 0.3 - 12.0, 9.0, 3.0, a);
    for i in 0..2 {
        s.rrect(wx + 9.0, wy + 38.0 + i as f32 * 11.0, ww * 0.18, 4.0, 2.0, alpha(ink, 0.3));
    }
    s.rrect(wx + ww * 0.36, wy + 12.0, ww * 0.3, 6.0, 3.0, alpha(ink, 0.85));
    for (i, l) in [0.54, 0.48, 0.3].iter().enumerate() {
        s.rrect(wx + ww * 0.36, wy + 28.0 + i as f32 * 11.0, ww * l, 4.0, 2.0, alpha(ink, 0.25));
    }
    if on {
        s.rrect_line(x - 3.0, y - 3.0, w + 6.0, h + 6.0, 15.0, a, 3.0);
    } else if hover > 0.0 {
        s.rrect_line(x - 3.0, y - 3.0, w + 6.0, h + 6.0, 15.0, gfx::themed(alpha(FG, 0.28 * hover)), 2.0);
    }
    s.raw = false;
    s.text(name, x, y + h + 9.0, w, 20.0, 13.0, if on { 600 } else { 400 }, if on { FG } else { DIM }, Align::C);
}

/// The largest apps as a row of blocks
pub fn largest(s: &mut Surface, x: f32, y: f32, w: f32, count: usize, list: &[(String, u64)], all: u64) {
    s.text(&format!("{count}"), x, y, 120.0, 46.0, 40.0, 600, FG, Align::L);
    let nw = s.measure(&format!("{count}"), 40.0, 600);
    s.text("apps installed", x + nw + 10.0, y + 15.0, 160.0, 24.0, 14.0, 400, DIM, Align::L);
    s.text(&format!("{} in total", ui::bytes(all)), x + w * 0.5, y + 15.0, w * 0.5, 24.0, 14.0, 400, DIM, Align::R);
    let sum: f32 = list.iter().map(|l| (l.1 as f32).sqrt()).sum::<f32>().max(1.0);
    let gap = 5.0;
    let room = w - gap * (list.len().max(1) as f32 - 1.0);
    let mut at = x;
    for (i, (n, v)) in list.iter().enumerate() {
        let bw = room * (*v as f32).sqrt() / sum;
        let c = [BLUE, PURPLE, PINK, ORANGE, GREEN, TEAL][i % 6];
        s.raw = true;
        s.grad(at, y + 58.0, bw, 62.0, 10.0, (c.0 * 0.86 + 0.1, c.1 * 0.86 + 0.1, c.2 * 0.86 + 0.1, 1.0), (c.0 * 0.8, c.1 * 0.8, c.2 * 0.8, 1.0));
        s.text(n, at + 11.0, y + 66.0, bw - 18.0, 20.0, 12.5, 600, WHITE, Align::L);
        s.text(&ui::bytes(*v), at + 11.0, y + 90.0, bw - 18.0, 20.0, 12.0, 400, (1.0, 1.0, 1.0, 0.88), Align::L);
        s.raw = false;
        at += bw + gap;
    }
}

/// Round picture of the account, or its first letter
pub fn portrait(s: &mut Surface, user: &str, x: f32, y: f32, d: f32) {
    static P: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    if let Some(p) = P.get_or_init(account_picture) {
        if photo(s, p, x, y, d, d, d / 2.0) {
            return;
        }
    }
    s.raw = true;
    s.grad(x, y, d, d, d / 2.0, rgb(0xa5abb8), rgb(0x7d828e));
    s.circle(x + d / 2.0, y + d / 2.0, d / 2.0 - 0.5, rgb(0x8f95a2));
    s.text(&user.chars().next().unwrap_or('?').to_uppercase().to_string(), x, y, d, d, d * 0.46, 600, WHITE, Align::C);
    s.raw = false;
}

/// Three facts about protection with a sign each
pub fn shields(s: &mut Surface, x: f32, y: f32, w: f32, virus: Option<bool>, fire: bool, date: Option<&str>) {
    let cw = w / 3.0;
    let list = [
        ("Virus protection", match virus { Some(true) => "On", Some(false) => "Off", None => "Checking\u{2026}" }.to_string(), virus.unwrap_or(true), '\u{EA18}'),
        ("Firewall", if fire { "On".into() } else { "Off".into() }, fire, '\u{E72E}'),
        ("Last update", date.unwrap_or("Checking\u{2026}").to_string(), true, '\u{E895}'),
    ];
    for (i, (a, b, ok, g)) in list.iter().enumerate() {
        let cx = x + cw * i as f32;
        if i > 0 {
            s.line(cx, y + 6.0, cx, y + 92.0, alpha(FG, 0.1), 1.0);
        }
        let cx = cx + if i > 0 { 22.0 } else { 0.0 };
        s.glyph(*g, cx - 3.0, y, 34.0, 34.0, 25.0, if *ok { GREEN } else { RED });
        s.text(b, cx, y + 40.0, cw - 28.0, 30.0, 20.0, 600, FG, Align::L);
        s.text(a, cx, y + 70.0, cw - 28.0, 20.0, 12.5, 400, DIM, Align::L);
    }
}
