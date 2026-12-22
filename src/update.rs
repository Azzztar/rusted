//! Updates: looks for a newer release on GitHub, downloads its installer, checks it against the
//! SHA-256 GitHub lists for the file, and runs it silently. The shell does this in the background
//! (setting `update_mode`: auto, notify or off); Rusted Settings > Updates does it on request.
use crate::{cfg, ctx};
use std::sync::Mutex;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Data::Json::JsonObject;
use windows::Win32::Foundation::*;
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// The version that is running (a test build can pretend to be older)
pub const VERSION: &str = match option_env!("RUSTED_TEST_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};
/// Test builds read release.json and RustedSetup.exe from this folder instead of GitHub
const TEST_FEED: Option<&str> = option_env!("RUSTED_TEST_FEED");

const API: &str = "https://api.github.com/repos/Azzztar/rusted/releases/latest";
const FILES: &str = "https://github.com/Azzztar/rusted/releases/download/";
const PAGE: &str = "https://github.com/Azzztar/rusted/releases";

/// To the shell: install the downloaded version (wparam 1 = asked for in Settings)
pub const WM_UPDATE: u32 = WM_APP + 19;

#[derive(Clone, Default, Debug, PartialEq)]
pub struct State {
    /// Unix time (s) of the last successful check
    pub checked: u64,
    pub latest: String,
    url: String,
    sha: String,
    /// version whose installation was started
    tried: String,
    /// version the user was told about
    told: String,
    /// version that ran last time
    last: String,
}

fn folder() -> std::path::PathBuf {
    cfg::dir().join("update")
}
fn setup() -> std::path::PathBuf {
    folder().join("RustedSetup.exe")
}

pub fn state() -> State {
    let mut s = State::default();
    for l in std::fs::read_to_string(folder().join("state.txt")).unwrap_or_default().lines() {
        let Some((k, v)) = l.split_once('=') else { continue };
        let v = v.to_string();
        match k {
            "checked" => s.checked = v.parse().unwrap_or(0),
            "latest" => s.latest = v,
            "url" => s.url = v,
            "sha" => s.sha = v,
            "tried" => s.tried = v,
            "told" => s.told = v,
            "last" => s.last = v,
            _ => {}
        }
    }
    s
}

fn change(f: impl FnOnce(&mut State)) {
    static ONE: Mutex<()> = Mutex::new(());
    let _g = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = state();
    f(&mut s);
    let _ = std::fs::create_dir_all(folder());
    let t = format!("checked={}\nlatest={}\nurl={}\nsha={}\ntried={}\ntold={}\nlast={}\n", s.checked, s.latest, s.url, s.sha, s.tried, s.told, s.last);
    let _ = std::fs::write(folder().join("state.txt"), t);
}

fn parts(v: &str) -> Option<[u32; 3]> {
    let mut it = v.trim().trim_start_matches(['v', 'V']).split('.');
    let mut n = || it.next()?.parse::<u32>().ok();
    let r = [n()?, n()?, n()?];
    it.next().is_none().then_some(r)
}

pub fn newer(a: &str, b: &str) -> bool {
    matches!((parts(a), parts(b)), (Some(a), Some(b)) if a > b)
}

impl State {
    pub fn available(&self) -> bool {
        newer(&self.latest, VERSION)
    }
}

pub fn page() -> String {
    let s = state();
    let v = if s.available() { s.latest.as_str() } else { VERSION };
    format!("{PAGE}/tag/v{v}")
}

/// Only the copy put in place by the installer can be updated
pub fn installed_copy() -> bool {
    std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("uninstall.exe").is_file())).unwrap_or(false)
}

// ---------- network ----------

struct Net(*mut core::ffi::c_void);
impl Drop for Net {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

const OFFLINE: &str = "GitHub could not be reached. Check the connection and try again.";

/// GET over https; certificates are checked by Windows and a redirect never leaves https
fn get(url: &str, max: usize) -> Result<Vec<u8>, String> {
    let (host, path) = url.strip_prefix("https://").and_then(|r| r.split_once('/')).ok_or(OFFLINE)?;
    let off = |_| OFFLINE.to_string();
    unsafe {
        let s = Net(WinHttpOpen(w!("Rusted"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0));
        if s.0.is_null() {
            return Err(OFFLINE.into());
        }
        let _ = WinHttpSetTimeouts(s.0, 10_000, 10_000, 15_000, 30_000);
        let c = Net(WinHttpConnect(s.0, &HSTRING::from(host), 443, 0));
        if c.0.is_null() {
            return Err(OFFLINE.into());
        }
        let r = Net(WinHttpOpenRequest(c.0, w!("GET"), &HSTRING::from(format!("/{path}")), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE));
        if r.0.is_null() {
            return Err(OFFLINE.into());
        }
        WinHttpSendRequest(r.0, None, None, 0, 0, 0).map_err(off)?;
        WinHttpReceiveResponse(r.0, std::ptr::null_mut()).map_err(off)?;
        let (mut code, mut len) = (0u32, 4u32);
        WinHttpQueryHeaders(r.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut code as *mut u32 as _), &mut len, std::ptr::null_mut()).map_err(off)?;
        if code != 200 {
            return Err(format!("GitHub did not answer as expected ({code}). Try again later."));
        }
        let mut out = Vec::new();
        let mut buf = vec![0u8; 65536];
        loop {
            let mut n = 0u32;
            WinHttpReadData(r.0, buf.as_mut_ptr() as _, buf.len() as u32, &mut n).map_err(off)?;
            if n == 0 {
                return Ok(out);
            }
            out.extend_from_slice(&buf[..n as usize]);
            if out.len() > max {
                return Err("The download is larger than expected.".into());
            }
        }
    }
}

fn sha256(data: &[u8]) -> String {
    use windows::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};
    let mut h = [0u8; 32];
    if unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut h) }.is_err() {
        return String::new();
    }
    h.iter().map(|b| format!("{b:02x}")).collect()
}

/// (version, address, sha-256) of the installer in a release
fn parse(json: &str) -> Option<(String, String, String)> {
    let o = JsonObject::Parse(&HSTRING::from(json)).ok()?;
    let v = o.GetNamedString(&HSTRING::from("tag_name")).ok()?.to_string();
    let v = v.trim_start_matches(['v', 'V']).to_string();
    parts(&v)?;
    let list = o.GetNamedArray(&HSTRING::from("assets")).ok()?;
    for i in 0..list.Size().ok()? {
        let a = list.GetObjectAt(i).ok()?;
        let s = |k: &str| a.GetNamedString(&HSTRING::from(k)).map(|s| s.to_string()).unwrap_or_default();
        if s("name") == "RustedSetup.exe" {
            let sha = s("digest").strip_prefix("sha256:").unwrap_or("").to_lowercase();
            let url = s("browser_download_url");
            return (sha.len() == 64 && url.starts_with(FILES)).then_some((v, url, sha));
        }
    }
    None
}

/// Look for a newer version
pub fn check() -> Result<State, String> {
    let raw = match TEST_FEED {
        Some(d) => std::fs::read(format!("{d}\\release.json")).map_err(|e| e.to_string())?,
        None => get(API, 2_000_000)?,
    };
    let (latest, url, sha) = parse(&String::from_utf8_lossy(&raw)).ok_or("The latest release has no installer that can be verified.")?;
    change(|s| {
        s.checked = crate::alarms::now_ms() / 1000;
        s.latest = latest;
        s.url = url;
        s.sha = sha;
    });
    Ok(state())
}

/// The installer on disk is exactly the published one
fn ready(s: &State) -> bool {
    s.sha.len() == 64 && std::fs::read(setup()).map(|d| sha256(&d) == s.sha).unwrap_or(false)
}

pub fn download() -> Result<(), String> {
    let s = state();
    if ready(&s) {
        return Ok(());
    }
    let data = match TEST_FEED {
        Some(d) => std::fs::read(format!("{d}\\RustedSetup.exe")).map_err(|e| e.to_string())?,
        None => get(&s.url, 100_000_000)?,
    };
    if sha256(&data) != s.sha {
        return Err("The download does not match the published file, so it was not installed.".into());
    }
    let _ = std::fs::create_dir_all(folder());
    std::fs::write(setup(), data).map_err(|_| "The update could not be saved. Check the free disk space.".to_string())
}

// ---------- installing ----------

/// Open Rusted windows: (number that must be closed first, what to open again after the update)
fn windows_open(settings_ok: bool) -> (usize, Vec<String>) {
    struct Found(bool, usize, Vec<String>);
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> windows::core::BOOL {
        let f = &mut *(l.0 as *mut Found);
        let c = crate::wins::class_of(h);
        if let Some(app) = c.strip_prefix("RustedApp") {
            if IsWindowVisible(h).as_bool() {
                let note = GetPropW(h, w!("RustedNote")).0 as usize;
                if app == "stickies" {
                    let mut r = RECT::default();
                    let _ = GetWindowRect(h, &mut r);
                    f.2.push(if note == 0 { "stickies".into() } else { format!("stickies {note} {},{},{},{}", r.left, r.top, r.right - r.left, r.bottom - r.top) });
                } else if app == "settings" && f.0 {
                    f.2.push("settings updates".into());
                } else {
                    f.1 += 1;
                }
            }
        }
        true.into()
    }
    let mut f = Found(settings_ok, 0, Vec::new());
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut f as *mut Found as isize));
    }
    (f.1, f.2)
}

/// Apps that have to be closed before an update asked for in Settings
pub fn blocking() -> usize {
    windows_open(true).0
}

/// Nobody is using the computer and no Rusted app would lose anything
fn quiet() -> bool {
    use windows::Win32::System::SystemInformation::GetTickCount;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    unsafe {
        let mut l = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
        let idle = GetLastInputInfo(&mut l).as_bool() && GetTickCount().wrapping_sub(l.dwTime) >= 120_000;
        idle && !crate::wins::fullscreen(GetForegroundWindow()) && windows_open(false).0 == 0
    }
}

/// Start the installer; true = this Rusted must quit now, the installer starts the new one
pub fn begin(asked: bool) -> bool {
    let s = state();
    if !installed_copy() || !s.available() || !ready(&s) || (!asked && !quiet()) {
        return false;
    }
    let (busy, again) = windows_open(asked);
    if busy > 0 {
        return false;
    }
    let _ = std::fs::write(folder().join("reopen.txt"), again.join("\n"));
    change(|x| x.tried = s.latest.clone());
    let mut c = std::process::Command::new(setup());
    c.args(["/S", "/UPDATE"]);
    if crate::startup::installed() {
        c.arg("/KEEPSHELL");
    }
    c.spawn().is_ok()
}

/// Ask the running shell to update; without a shell this process starts the installer
pub fn request() -> bool {
    unsafe {
        match FindWindowW(w!("RustedMsg"), None) {
            Ok(h) if !h.is_invalid() => PostMessageW(Some(h), WM_UPDATE, WPARAM(1), LPARAM(0)).is_ok(),
            _ => begin(true),
        }
    }
}

/// After an update: open what was open before, and say what happened
fn welcome() {
    let f = folder().join("reopen.txt");
    let list = std::fs::read_to_string(&f).unwrap_or_default();
    let _ = std::fs::remove_file(&f);
    let exe = std::env::current_exe().unwrap_or_default();
    for l in list.lines().filter(|l| l.starts_with("stickies") || l.starts_with("settings")) {
        let p: Vec<&str> = l.split(' ').collect();
        let mut c = std::process::Command::new(&exe);
        c.args(&p[..p.len().min(2)]);
        if let Some(r) = p.get(2) {
            c.env("RUSTED_RECT", r);
        }
        let _ = c.spawn();
    }
    let s = state();
    if !s.available() {
        let _ = std::fs::remove_file(setup());
    }
    if s.last != VERSION {
        change(|x| x.last = VERSION.into());
        if newer(VERSION, &s.last) && cfg::b("update_banner") {
            crate::notify::own("Rusted", "Rusted was updated", &format!("Version {VERSION} is installed. Select to see what is new."), &format!("{PAGE}/tag/v{VERSION}"));
        }
    }
}

fn interval() -> u64 {
    match cfg::s("update_every").as_str() {
        "6h" => 6 * 3600,
        "week" => 7 * 86400,
        _ => 86400,
    }
}

/// Background work of the shell
pub fn start() {
    if !installed_copy() {
        return;
    }
    std::thread::spawn(|| {
        let wait = |s: u64| std::thread::sleep(std::time::Duration::from_secs(s));
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        wait(4);
        welcome();
        wait(if TEST_FEED.is_some() { 5 } else { 40 });
        // after a failure (no connection) try again in half an hour
        let mut hold = 0u64;
        loop {
            let mode = cfg::s("update_mode");
            let now = crate::alarms::now_ms() / 1000;
            if mode != "off" && now >= hold {
                let mut s = state();
                if now.saturating_sub(s.checked) >= interval() || s.checked > now {
                    match check() {
                        Ok(n) => s = n,
                        Err(_) => hold = now + 1800,
                    }
                }
                if s.available() {
                    // an update that did not work once is not repeated on its own
                    let auto = mode == "auto" && s.tried != s.latest;
                    if auto {
                        match download() {
                            Ok(()) if quiet() => ctx::post(ctx::msg_hwnd(), WM_UPDATE),
                            Ok(()) => {}
                            Err(_) => hold = now + 1800,
                        }
                    } else if s.told != s.latest {
                        change(|x| x.told = s.latest.clone());
                        crate::notify::own("Rusted", "An update is available", &format!("Rusted {} can be installed. Select to open Updates.", s.latest), "rusted:settings updates");
                    }
                }
            }
            wait(30);
        }
    });
}

// ---------- Settings page ----------

#[derive(Clone, PartialEq)]
enum Busy {
    No,
    Checking,
    Downloading,
    Installing,
    Failed(String),
}
static BUSY: Mutex<Busy> = Mutex::new(Busy::No);

fn busy(b: Busy) {
    *BUSY.lock().unwrap_or_else(|e| e.into_inner()) = b;
}

fn ago(secs: u64) -> String {
    let n = |v: u64, u: &str| format!("{v} {u}{} ago", if v == 1 { "" } else { "s" });
    match secs {
        0..=59 => "just now".into(),
        60..=3599 => n(secs / 60, "minute"),
        3600..=86399 => n(secs / 3600, "hour"),
        _ => n(secs / 86400, "day"),
    }
}

/// Text and button of the first row
pub fn status() -> (String, &'static str) {
    let s = state();
    let label = if s.available() && installed_copy() { "Update Now" } else { "Check Now" };
    let t = match BUSY.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        Busy::Checking => "Checking for updates\u{2026}".into(),
        Busy::Downloading => format!("Downloading version {}\u{2026}", s.latest),
        Busy::Installing => format!("Installing version {}. Rusted restarts by itself.", s.latest),
        Busy::Failed(e) => e,
        Busy::No if s.available() => format!("Version {} is available.", s.latest),
        Busy::No if s.checked == 0 => "Not checked yet.".into(),
        Busy::No => format!("Rusted is up to date. Last checked {}.", ago((crate::alarms::now_ms() / 1000).saturating_sub(s.checked))),
    };
    (t, label)
}

/// The button of the first row: check, or download and install
pub fn press(hwnd: HWND) {
    {
        let mut b = BUSY.lock().unwrap_or_else(|e| e.into_inner());
        if !matches!(*b, Busy::No | Busy::Failed(_)) {
            return;
        }
        *b = Busy::Checking;
    }
    let install = state().available() && installed_copy();
    if install && blocking() > 0 {
        busy(Busy::No);
        crate::appkit::warn(hwnd, "Close the other Rusted apps first, so that nothing unsaved is lost. Then select Update Now again.");
        return;
    }
    let h = hwnd.0 as isize;
    std::thread::spawn(move || {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let show = |b: Busy| {
            busy(b);
            ctx::post(HWND(h as _), ctx::WM_APPS);
        };
        // the check also runs before installing: the newest version may have changed since
        if let Err(e) = check() {
            return show(Busy::Failed(e));
        }
        if !install || !state().available() {
            return show(Busy::No);
        }
        show(Busy::Downloading);
        if let Err(e) = download() {
            return show(Busy::Failed(e));
        }
        show(Busy::Installing);
        let ok = request();
        // the installer closes this window; still here = it did not start
        std::thread::sleep(std::time::Duration::from_secs(if ok { 25 } else { 0 }));
        show(Busy::Failed("The update could not be started. Close the other Rusted apps and try again.".into()));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(newer("1.10.0", "1.9.9"));
        assert!(newer("v2.0.0", "1.9.9"));
        assert!(!newer("1.4.0", "1.4.0"));
        assert!(!newer("1.3.9", "1.4.0"));
        assert!(!newer("", "1.4.0") && !newer("1.5", "1.4.0") && !newer("1.5.0-beta", "1.4.0"));
    }

    #[test]
    fn release() {
        let sha = "ab".repeat(32);
        let j = |name: &str, url: &str, d: &str| format!(r#"{{"tag_name":"v1.5.0","assets":[{{"name":"other.zip"}},{{"name":"{name}","digest":"{d}","browser_download_url":"{url}"}}]}}"#);
        let url = format!("{FILES}v1.5.0/RustedSetup.exe");
        assert_eq!(parse(&j("RustedSetup.exe", &url, &format!("sha256:{sha}"))), Some(("1.5.0".into(), url.clone(), sha.clone())));
        // no checksum, or a file from somewhere else: refused
        assert_eq!(parse(&j("RustedSetup.exe", &url, "")), None);
        assert_eq!(parse(&j("RustedSetup.exe", "https://example.com/RustedSetup.exe", &format!("sha256:{sha}"))), None);
        assert_eq!(parse("not json"), None);
    }

    #[test]
    fn hash() {
        assert_eq!(sha256(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
}
