//! Alarms and timers. The Clock app writes them to a small file; the shell rings them, so they work
//! with the Clock window closed. When the shell is not running, the Clock window rings them itself.
use crate::cfg;
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Debug, PartialEq)]
pub struct Alarm {
    pub hour: u32,
    pub min: u32,
    pub label: String,
    pub on: bool,
    /// bit 0 = Sunday; 0 = once
    pub days: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Timer {
    /// Unix time (ms) when it ends; when paused, the time left
    pub end: u64,
    pub total: u64,
    pub paused: bool,
}

#[derive(Clone, Default, Debug)]
pub struct Store {
    pub alarms: Vec<Alarm>,
    pub timers: Vec<Timer>,
    pub zones: Vec<String>,
}

fn file() -> std::path::PathBuf {
    cfg::dir().join("clock.txt")
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

pub fn load() -> Store {
    let mut s = Store::default();
    for l in std::fs::read_to_string(file()).unwrap_or_default().lines() {
        let f: Vec<&str> = l.splitn(6, '|').collect();
        let n = |i: usize| f.get(i).and_then(|x| x.parse::<u64>().ok()).unwrap_or(0);
        match f[0] {
            "alarm" if f.len() == 6 => s.alarms.push(Alarm { hour: (n(1) as u32).min(23), min: (n(2) as u32).min(59), on: n(3) == 1, days: n(4) as u32, label: f[5].into() }),
            "timer" if f.len() >= 4 => s.timers.push(Timer { end: n(1), total: n(2).max(1), paused: n(3) == 1 }),
            "zone" if f.len() >= 2 => s.zones.push(f[1].into()),
            _ => {}
        }
    }
    s
}

pub fn save(s: &Store) {
    let mut t = String::new();
    for a in &s.alarms {
        t.push_str(&format!("alarm|{}|{}|{}|{}|{}\n", a.hour, a.min, a.on as u8, a.days, a.label.replace(['\n', '\r'], " ")));
    }
    for x in &s.timers {
        t.push_str(&format!("timer|{}|{}|{}\n", x.end, x.total, x.paused as u8));
    }
    for z in &s.zones {
        t.push_str(&format!("zone|{z}\n"));
    }
    let _ = std::fs::create_dir_all(cfg::dir());
    let _ = std::fs::write(file(), t);
    unsafe {
        let _ = PostMessageW(Some(HWND_BROADCAST), crate::bridge(), WPARAM(0), LPARAM(0));
    }
}

/// The shell is running and rings the alarms
pub fn shell_runs() -> bool {
    unsafe { FindWindowW(w!("RustedMsg"), None).is_ok() }
}

pub fn ring() {
    use windows::Win32::Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC, SND_FILENAME, SND_NODEFAULT};
    std::thread::spawn(|| unsafe {
        let f = windows::core::HSTRING::from(format!("{}\\Media\\Alarm01.wav", std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into())));
        if !PlaySoundW(&f, None, SND_FILENAME | SND_ASYNC | SND_NODEFAULT).as_bool() {
            let _ = PlaySoundW(w!("SystemAsterisk"), None, SND_ALIAS | SND_ASYNC);
        }
    });
}

/// Alarms and timers that are due; they are marked as done in the file
pub fn due() -> Vec<(String, String)> {
    thread_local! {
        static LAST: std::cell::Cell<(Option<std::time::SystemTime>, u32)> = const { std::cell::Cell::new((None, u32::MAX)) };
        static STORE: std::cell::RefCell<Store> = std::cell::RefCell::new(Store::default());
    }
    let stamp = std::fs::metadata(file()).and_then(|m| m.modified()).ok();
    let (old, last_min) = LAST.with(|l| l.get());
    if stamp.is_none() {
        return Vec::new();
    }
    if stamp != old {
        STORE.with(|s| *s.borrow_mut() = load());
    }
    let t = unsafe { GetLocalTime() };
    let minute = t.wHour as u32 * 60 + t.wMinute as u32;
    LAST.with(|l| l.set((stamp, minute)));
    let mut out = Vec::new();
    let mut s = STORE.with(|s| s.borrow().clone());
    // the first look after starting only notes the minute
    if minute != last_min && last_min != u32::MAX {
        for a in s.alarms.iter_mut().filter(|a| a.on && a.hour * 60 + a.min == minute) {
            if a.days != 0 && a.days & (1 << t.wDayOfWeek) == 0 {
                continue;
            }
            a.on = a.days != 0;
            out.push((if a.label.is_empty() { "Alarm".to_string() } else { a.label.clone() }, format!("{:02}:{:02}", a.hour, a.min)));
        }
    }
    let now = now_ms();
    s.timers.retain(|x| {
        let done = !x.paused && x.end <= now;
        if done {
            // a timer that ended long ago (the computer was off) is only removed
            if now - x.end < 600_000 {
                let m = x.total / 1000;
                out.push(("Timer finished".into(), format!("{:02}:{:02}:{:02}", m / 3600, m / 60 % 60, m % 60)));
            }
        }
        !done
    });
    if !out.is_empty() || s.timers.len() != STORE.with(|x| x.borrow().timers.len()) {
        STORE.with(|x| *x.borrow_mut() = s.clone());
        save(&s);
    }
    out
}

/// Called by the shell every second
pub fn poll() {
    for (a, b) in due() {
        ring();
        crate::notify::own("Clock", &a, &b, "rusted:clock");
    }
}

/// A Rusted app asks the shell to show a banner
pub fn banner(app: &str, title: &str, body: &str, target: &str) {
    let clean = |s: &str| s.replace(['\n', '\r'], " ");
    let _ = std::fs::create_dir_all(cfg::dir());
    let _ = std::fs::write(cfg::dir().join("banner.txt"), format!("{}\n{}\n{}\n{}", clean(app), clean(title), clean(body), clean(target)));
    unsafe {
        let _ = PostMessageW(Some(HWND_BROADCAST), crate::bridge(), WPARAM(1), LPARAM(0));
    }
}

/// Shell side of `banner`
pub fn show_banner() {
    let f = cfg::dir().join("banner.txt");
    let t = std::fs::read_to_string(&f).unwrap_or_default();
    let _ = std::fs::remove_file(&f);
    let l: Vec<&str> = t.split('\n').collect();
    if l.len() == 4 {
        crate::notify::own(l[0], l[1], l[2], l[3]);
    }
}
