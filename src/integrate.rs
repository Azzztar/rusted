//! Windows integration:
//! - Windows taskbar hidden while the Rusted Dock is shown (state saved so it is restored even after a crash)
//! - Vane compatibility: Vane closes its own Dock while a window of class `ShellMensagens` exists
//!   (the compatibility signal Vane already understands), and leaves the taskbar to us
//! - File Explorer redirect: folders, drives, Win+E and the File Explorer launcher open Rusted Files
//! - Built-in apps (Notepad, Calculator, Photos) opened anywhere are replaced by the Rusted apps
//!   while the Rusted shell runs; launches from the Dock or search go to Rusted directly
//! - Rusted registered in Settings > Default apps
use crate::cfg;
use crate::icons::Kind;
use crate::reg::{self, Root};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::{SHAppBarMessage, SHChangeNotify, ABM_GETSTATE, ABM_SETSTATE, APPBARDATA, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
use windows::Win32::UI::WindowsAndMessaging::*;

fn exe() -> String {
    std::env::current_exe().map(|p| p.to_string_lossy().to_string()).unwrap_or_default()
}

// ---------- taskbar ----------

const ABS_AUTOHIDE: u32 = 1;

fn state_file() -> std::path::PathBuf {
    cfg::dir().join("taskbar.txt")
}

fn tray_windows() -> Vec<HWND> {
    let mut out = Vec::new();
    unsafe {
        if let Some(h) = crate::tray::explorer() {
            out.push(h);
        }
        let mut after: Option<HWND> = None;
        while let Ok(h) = FindWindowExW(None, after, w!("Shell_SecondaryTrayWnd"), None) {
            out.push(h);
            after = Some(h);
        }
    }
    out
}

fn appbar_state() -> u32 {
    let mut d = APPBARDATA { cbSize: std::mem::size_of::<APPBARDATA>() as u32, ..Default::default() };
    unsafe { SHAppBarMessage(ABM_GETSTATE, &mut d) as u32 }
}

fn set_appbar_state(st: u32) {
    let Some(&tray) = tray_windows().first() else { return };
    let mut d = APPBARDATA { cbSize: std::mem::size_of::<APPBARDATA>() as u32, hWnd: tray, lParam: LPARAM(st as isize), ..Default::default() };
    unsafe { SHAppBarMessage(ABM_SETSTATE, &mut d) };
}

/// Hide the Windows taskbar (auto-hide so maximized windows use the space, then hide the window)
pub fn hide_taskbar() {
    let trays = tray_windows();
    if trays.is_empty() {
        return;
    }
    if !state_file().exists() {
        let was = appbar_state();
        let _ = std::fs::create_dir_all(cfg::dir());
        let _ = std::fs::write(state_file(), was.to_string());
        set_appbar_state(was | ABS_AUTOHIDE);
    } else if appbar_state() & ABS_AUTOHIDE == 0 {
        // another app (for example Vane giving the taskbar back) turned auto-hide off again
        set_appbar_state(appbar_state() | ABS_AUTOHIDE);
    }
    for t in trays {
        unsafe {
            if IsWindowVisible(t).as_bool() {
                let _ = ShowWindow(t, SW_HIDE);
            }
        }
    }
}

/// Give the taskbar back exactly as it was
pub fn restore_taskbar() {
    // no taskbar right now (Explorer is not running): keep the saved state for later
    if tray_windows().is_empty() {
        return;
    }
    let Ok(s) = std::fs::read_to_string(state_file()) else { return };
    let was: u32 = s.trim().parse().unwrap_or(0);
    set_appbar_state(was);
    for t in tray_windows() {
        unsafe {
            let _ = ShowWindow(t, SW_SHOWNA);
        }
    }
    let _ = std::fs::remove_file(state_file());
}

// ---------- Vane ----------

static mut VANE_MARK: HWND = HWND(std::ptr::null_mut());

unsafe extern "system" fn mark_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    DefWindowProcW(h, m, w, l)
}

/// Show or remove the signal that makes Vane close its Dock
#[allow(static_mut_refs)]
pub fn vane_signal(on: bool) {
    unsafe {
        if on && VANE_MARK.is_invalid() {
            let inst = GetModuleHandleW(None).unwrap_or_default();
            let wc = WNDCLASSW { lpfnWndProc: Some(mark_proc), hInstance: inst.into(), lpszClassName: w!("ShellMensagens"), ..Default::default() };
            RegisterClassW(&wc);
            // hidden top-level window (Vane looks it up with FindWindow, which skips message-only windows)
            VANE_MARK = CreateWindowExW(WS_EX_TOOLWINDOW, w!("ShellMensagens"), w!("Rusted"), WS_POPUP, 0, 0, 0, 0, None, None, Some(inst.into()), None).unwrap_or_default();
        } else if !on && !VANE_MARK.is_invalid() {
            let _ = DestroyWindow(VANE_MARK);
            VANE_MARK = HWND::default();
        }
    }
}

#[allow(dead_code)]
pub fn vane_running() -> bool {
    unsafe { FindWindowW(w!("VaneNotch"), None).is_ok() }
}

// ---------- File Explorer redirect ----------

const DIR_SHELL: &str = "Software\\Classes\\Directory\\shell";
const DRIVE_SHELL: &str = "Software\\Classes\\Drive\\shell";
const EXPLORER_CLSID: &str = "Software\\Classes\\CLSID\\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}";
const VERB: &str = "RustedFiles";

pub fn explorer_redirected() -> bool {
    reg::sz(Root::Cu, DIR_SHELL, "").as_deref() == Some(VERB)
}

pub fn redirect_explorer(on: bool) {
    let cmd = format!("\"{}\" files \"%1\"", exe());
    for base in [DIR_SHELL, DRIVE_SHELL] {
        let key = format!("{base}\\{VERB}");
        if on {
            reg::set_sz(Root::Cu, &key, "", "Open in Files");
            reg::set_sz(Root::Cu, &format!("{key}\\command"), "", &cmd);
            reg::set_sz(Root::Cu, base, "", VERB);
        } else {
            if reg::sz(Root::Cu, base, "").as_deref() == Some(VERB) {
                reg::delete_value(Root::Cu, base, "");
            }
            reg::delete_tree(Root::Cu, &key);
        }
    }
    let open = format!("{EXPLORER_CLSID}\\shell\\opennewwindow\\command");
    if on {
        reg::set_sz(Root::Cu, &open, "", &format!("\"{}\" files", exe()));
        reg::set_sz(Root::Cu, &open, "DelegateExecute", "");
    } else if reg::sz(Root::Cu, &open, "").map(|v| v.to_lowercase().contains("rusted")).unwrap_or(false) {
        reg::delete_tree(Root::Cu, EXPLORER_CLSID);
    }
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
}

// ---------- Default apps ----------

pub const TEXT_EXTS: [&str; 16] = [".txt", ".log", ".md", ".ini", ".cfg", ".conf", ".json", ".xml", ".csv", ".yaml", ".yml", ".toml", ".bat", ".ps1", ".reg", ".nfo"];
pub const IMG_EXTS: [&str; 10] = [".jpg", ".jpeg", ".png", ".gif", ".bmp", ".webp", ".tif", ".tiff", ".ico", ".heic"];

fn progid(name: &str, label: &str, kind: Kind, exts: &[&str], on: bool) {
    let base = format!("Software\\Classes\\{name}");
    if on {
        reg::set_sz(Root::Cu, &base, "", label);
        reg::set_sz(Root::Cu, &format!("{base}\\DefaultIcon"), "", &crate::icons::ico_path(kind));
        reg::set_sz(Root::Cu, &format!("{base}\\shell\\open\\command"), "", &format!("\"{}\" {} \"%1\"", exe(), kind.arg()));
    } else {
        reg::delete_tree(Root::Cu, &base);
    }
    // entries from earlier builds: an app in OpenWithProgids makes Windows ask "Select an app"
    // every time such a file is opened, so Rusted is offered through SupportedTypes instead
    for e in exts {
        reg::delete_value(Root::Cu, &format!("Software\\Classes\\{e}\\OpenWithProgids"), name);
    }
}

pub fn associations_on() -> bool {
    reg::exists(Root::Cu, "Software\\Classes\\Rusted.Text")
}

/// Rusted offered in "Open with" for text files and pictures
pub fn associations(on: bool) {
    progid("Rusted.Text", "Text Document (Rusted Notes)", Kind::Notes, &TEXT_EXTS, on);
    progid("Rusted.Image", "Image (Rusted Photos)", Kind::Photos, &IMG_EXTS, on);
    if on {
        // Registering under RegisteredApplications makes Windows show "Select an app" for every
        // listed type until the user picks one, so it is removed instead
        reg::delete_value(Root::Cu, "Software\\RegisteredApplications", "Rusted");
        reg::delete_tree(Root::Cu, "Software\\Rusted");
        let app = "Software\\Classes\\Applications\\rusted.exe";
        // one command for every type: Rusted picks Photos or Notes by the file
        reg::set_sz(Root::Cu, &format!("{app}\\shell\\open\\command"), "", &format!("\"{}\" open \"%1\"", exe()));
        reg::set_sz(Root::Cu, app, "FriendlyAppName", "Rusted");
        for e in TEXT_EXTS.iter().chain(IMG_EXTS.iter()) {
            reg::set_sz(Root::Cu, &format!("{app}\\SupportedTypes"), e, "");
        }
    } else {
        reg::delete_value(Root::Cu, "Software\\RegisteredApplications", "Rusted");
        reg::delete_tree(Root::Cu, "Software\\Rusted");
        reg::delete_tree(Root::Cu, "Software\\Classes\\Applications\\rusted.exe");
    }
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
}

/// Remove everything the older "Rupa" build registered
pub fn remove_legacy() {
    for p in ["Software\\Classes\\Rupa.Teks", "Software\\Classes\\Rupa.Gambar", "Software\\Classes\\Applications\\rupa.exe"] {
        reg::delete_tree(Root::Cu, p);
    }
    for e in TEXT_EXTS.iter().chain(IMG_EXTS.iter()) {
        for n in ["Rupa.Teks", "Rupa.Gambar"] {
            reg::delete_value(Root::Cu, &format!("Software\\Classes\\{e}\\OpenWithProgids"), n);
        }
    }
    let run = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
    reg::delete_value(Root::Cu, run, "Rupa");
}

/// Undo all integration (used by the uninstaller)
pub fn remove_all() {
    redirect_explorer(false);
    associations(false);
    restore_taskbar();
    crate::winui::restore();
}

// ---------- built-in app replacement ----------

const NOTEPAD: &str = "microsoft.windowsnotepad_8wekyb3d8bbwe!app";
const CALC: &str = "microsoft.windowscalculator_8wekyb3d8bbwe!app";
const PHOTOS: &str = "microsoft.windows.photos_8wekyb3d8bbwe!app";
const EXPLORER: &str = "microsoft.windows.explorer";
const SETTINGS: &str = "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel";
const ZUNE_MUSIC: &str = "microsoft.zunemusic_8wekyb3d8bbwe!microsoft.zunemusic";
const ZUNE_VIDEO: &str = "microsoft.zunevideo_8wekyb3d8bbwe!microsoft.zunevideo";

/// Rusted opened a Windows app on purpose a moment ago: leave it alone
fn native_allowed() -> bool {
    std::fs::metadata(cfg::dir().join("native.txt")).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).map(|e| e.as_secs() < 20).unwrap_or(false)
}

fn kind_for_aumid(id: &str) -> Option<Kind> {
    let id = id.to_lowercase();
    if id == NOTEPAD && cfg::b("redirect_notepad") {
        Some(Kind::Notes)
    } else if id == CALC && cfg::b("redirect_calculator") {
        Some(Kind::Calculator)
    } else if id == PHOTOS && cfg::b("redirect_photos") {
        Some(Kind::Photos)
    } else if id == EXPLORER && cfg::b("redirect_explorer") {
        Some(Kind::Files)
    } else if id == "microsoft.windows.controlpanel" && cfg::b("redirect_control") {
        Some(Kind::Control)
    } else if id == SETTINGS && cfg::b("redirect_settings") {
        Some(Kind::System)
    } else if id.starts_with("microsoft.windowsterminal_8wekyb3d8bbwe!") && cfg::b("redirect_terminal") {
        Some(Kind::Terminal)
    } else if (id == ZUNE_MUSIC || id == ZUNE_VIDEO) && cfg::b("redirect_media") {
        Some(Kind::Media)
    } else {
        STORE.iter().find(|s| id.starts_with(s.0) && cfg::b(s.1)).map(|s| s.2)
    }
}

/// Store apps by the start of their app id: (id, setting, Rusted app)
const STORE: [(&str, &str, Kind); 11] = [
    ("microsoft.sechealthui_8wekyb3d8bbwe!", "redirect_security", Kind::Security),
    ("microsoft.paint_8wekyb3d8bbwe!", "redirect_paint", Kind::Paint),
    ("microsoft.screensketch_8wekyb3d8bbwe!", "redirect_screenshot", Kind::Screenshot),
    ("microsoft.windowscamera_8wekyb3d8bbwe!", "redirect_camera", Kind::Camera),
    ("microsoft.windowssoundrecorder_8wekyb3d8bbwe!", "redirect_recorder", Kind::Recorder),
    ("microsoft.windowsalarms_8wekyb3d8bbwe!", "redirect_clock", Kind::Clock),
    ("microsoft.microsoftstickynotes_8wekyb3d8bbwe!", "redirect_stickies", Kind::Stickies),
    // these have no file name in the Start menu list
    ("microsoft.autogenerated.{bb044bfd-25b7-2faa-22a8-6371a93e0456}", "redirect_tools", Kind::Events),
    ("microsoft.autogenerated.{c1c6f8ac-40a3-0f5c-146f-65a9dc70bbb4}", "redirect_tools", Kind::Tasks),
    ("microsoft.autogenerated.{923dd477-5846-686b-a659-0fccd73851a8}", "redirect_taskmgr", Kind::TaskManager),
    ("microsoft.windows.mediaplayer32", "redirect_media", Kind::Media),
];

/// Administration tools: (program, window title, Rusted app)
const TOOLS: [(&str, &str, Kind); 7] = [
    ("taskschd.msc", "Task Scheduler", Kind::Tasks),
    ("msinfo32.exe", "System Information", Kind::Info),
    ("msconfig.exe", "System Configuration", Kind::Recovery),
    ("services.msc", "Services", Kind::Services),
    ("eventvwr.msc", "Event Viewer", Kind::Events),
    ("diskmgmt.msc", "Disk Management", Kind::Disks),
    ("regedit.exe", "Registry Editor", Kind::Registry),
];

/// Windows programs that run with more rights than Rusted cannot be closed by it
fn can_end(h: HWND) -> bool {
    unsafe {
        match OpenProcess(PROCESS_TERMINATE, false, pid_of(h)) {
            Ok(p) => {
                let _ = CloseHandle(p);
                true
            }
            Err(_) => false,
        }
    }
}

/// A launch target from the Dock or search that should open a Rusted app instead
pub fn map_launch(target: &str) -> Option<Kind> {
    let t = target.to_lowercase();
    if let Some(id) = t.strip_prefix("shell:appsfolder\\") {
        // classic programs are listed by folder and file name
        return kind_for_aumid(id).or_else(|| id.contains('\\').then(|| map_launch(id.rsplit('\\').next().unwrap_or(""))).flatten());
    }
    if (t.starts_with("ms-screenclip:") || t.starts_with("ms-screensketch:")) && cfg::b("redirect_screenshot") {
        return Some(Kind::Screenshot);
    }
    if t.starts_with("ms-clock:") && cfg::b("redirect_clock") {
        return Some(Kind::Clock);
    }
    if t.starts_with("microsoft.windows.camera:") && cfg::b("redirect_camera") {
        return Some(Kind::Camera);
    }
    if (t.starts_with("windowsdefender:") || t == "ms-settings:windowsdefender") && cfg::b("redirect_security") {
        return Some(Kind::Security);
    }
    if t.starts_with("ms-settings:") && cfg::b("redirect_settings") {
        return Some(Kind::System);
    }
    let file = t.rsplit('\\').next().unwrap_or(&t);
    // "calc" is typed as often as "calc.exe"
    let bare = format!("{file}.exe");
    let file = if file.contains('.') { file } else { &bare };
    if let Some(x) = TOOLS.iter().find(|x| x.0 == file) {
        return cfg::b("redirect_tools").then_some(x.2);
    }
    match file {
        "mspaint.exe" if cfg::b("redirect_paint") => Some(Kind::Paint),
        "snippingtool.exe" if cfg::b("redirect_screenshot") => Some(Kind::Screenshot),
        "magnify.exe" if cfg::b("redirect_access") => Some(Kind::Magnifier),
        "osk.exe" if cfg::b("redirect_access") => Some(Kind::Keyboard),
        "eventvwr.exe" if cfg::b("redirect_tools") => Some(Kind::Events),
        "wt.exe" | "cmd.exe" | "powershell.exe" | "pwsh.exe" if cfg::b("redirect_terminal") => Some(Kind::Terminal),
        "explorer.exe" if cfg::b("redirect_explorer") => Some(Kind::Files),
        "notepad.exe" if cfg::b("redirect_notepad") => Some(Kind::Notes),
        "calc.exe" if cfg::b("redirect_calculator") => Some(Kind::Calculator),
        "taskmgr.exe" if cfg::b("redirect_taskmgr") => Some(Kind::TaskManager),
        "control.exe" if cfg::b("redirect_control") => Some(Kind::Control),
        "devmgmt.msc" if cfg::b("redirect_devices") => Some(Kind::Devices),
        "wmplayer.exe" if cfg::b("redirect_media") => Some(Kind::Media),
        _ => None,
    }
}

fn pid_of(h: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    pid
}

/// Seconds since the process started
fn process_age(pid: u32) -> Option<f64> {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let (mut c, mut e, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        let ok = GetProcessTimes(p, &mut c, &mut e, &mut k, &mut u).is_ok();
        let _ = CloseHandle(p);
        if !ok {
            return None;
        }
        let now = windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime();
        let t = |f: FILETIME| ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) as f64 / 1e7;
        Some(t(now) - t(c))
    }
}

/// Command line of another process (NtQueryInformationProcess, class 60)
fn command_line(pid: u32) -> Option<String> {
    type Query = unsafe extern "system" fn(HANDLE, u32, *mut core::ffi::c_void, u32, *mut u32) -> i32;
    unsafe {
        let nt = GetModuleHandleW(w!("ntdll.dll")).ok()?;
        let f = windows::Win32::System::LibraryLoader::GetProcAddress(nt, windows::core::s!("NtQueryInformationProcess"))?;
        let f: Query = std::mem::transmute(f);
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = vec![0u8; 8192];
        let mut len = 0u32;
        let st = f(p, 60, buf.as_mut_ptr() as _, buf.len() as u32, &mut len);
        let _ = CloseHandle(p);
        if st < 0 {
            return None;
        }
        // UNICODE_STRING { Length: u16, MaximumLength: u16, Buffer: *u16 }
        let n = u16::from_le_bytes([buf[0], buf[1]]) as usize / 2;
        let ptr = *(buf.as_ptr().add(8) as *const *const u16);
        if ptr.is_null() {
            return None;
        }
        Some(String::from_utf16_lossy(std::slice::from_raw_parts(ptr, n)))
    }
}

fn base64(s: &str) -> Vec<u8> {
    let val = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        } as u32)
    };
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u32, 0);
    for c in s.bytes() {
        let Some(v) = val(c) else { continue };
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    out
}

/// Notepad hands files to its window process inside "/SESSION:<base64>"; the path is UTF-16 in there
fn session_file(blob: &str) -> Option<String> {
    let bytes = base64(blob);
    let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    for i in 0..units.len().saturating_sub(3) {
        let c = units[i];
        let is_drive = (c >= b'A' as u16 && c <= b'Z' as u16) || (c >= b'a' as u16 && c <= b'z' as u16);
        if is_drive && units[i + 1] == b':' as u16 && units[i + 2] == b'\\' as u16 {
            let end = units[i..].iter().position(|u| *u == 0).map(|e| i + e).unwrap_or(units.len());
            let p = String::from_utf16_lossy(&units[i..end]);
            if std::path::Path::new(&p).is_file() {
                return Some(p);
            }
        }
    }
    None
}

/// The first existing file named on a command line after the program itself
fn file_arg(cmd: &str) -> Option<String> {
    let cmd = cmd.trim();
    if let Some(i) = cmd.find("/SESSION:") {
        let blob: String = cmd[i + 9..].chars().take_while(|c| !c.is_whitespace()).collect();
        if let Some(f) = session_file(&blob) {
            return Some(f);
        }
    }
    let rest = if let Some(r) = cmd.strip_prefix('"') {
        r.split_once('"').map(|(_, r)| r).unwrap_or("")
    } else {
        cmd.split_once(' ').map(|(_, r)| r).unwrap_or("")
    };
    let rest = rest.trim();
    if rest.is_empty() {
        return None;
    }
    let whole = rest.trim_matches('"');
    if std::path::Path::new(whole).is_file() {
        return Some(whole.to_string());
    }
    // several arguments: try each token, quoted or not
    let mut toks = Vec::new();
    let mut cur = String::new();
    let mut q = false;
    for ch in rest.chars() {
        match ch {
            '"' => q = !q,
            ' ' if !q => {
                if !cur.is_empty() {
                    toks.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(ch),
        }
    }
    if !cur.is_empty() {
        toks.push(cur);
    }
    toks.into_iter().rev().find(|t| std::path::Path::new(t).is_file())
}

/// Called when a top-level window appears: a freshly started Notepad, Calculator or Photos
/// window is closed and the Rusted app opens instead (with the same file).
pub fn check_window(h: HWND) {
    check_window_try(h, 0);
}

/// Windows apps that can be stopped before their window is on screen: (program, setting, Rusted app)
const EARLY: [(&str, &str, Kind); 12] = [
    ("systemsettings.exe", "redirect_settings", Kind::System),
    ("calculatorapp.exe", "redirect_calculator", Kind::Calculator),
    ("notepad.exe", "redirect_notepad", Kind::Notes),
    ("wmplayer.exe", "redirect_media", Kind::Media),
    ("microsoft.media.player.exe", "redirect_media", Kind::Media),
    ("mspaint.exe", "redirect_paint", Kind::Paint),
    ("snippingtool.exe", "redirect_screenshot", Kind::Screenshot),
    ("windowscamera.exe", "redirect_camera", Kind::Camera),
    ("soundrec.exe", "redirect_recorder", Kind::Recorder),
    ("voicerecorder.exe", "redirect_recorder", Kind::Recorder),
    ("time.exe", "redirect_clock", Kind::Clock),
    ("microsoft.notes.exe", "redirect_stickies", Kind::Stickies),
];

/// Apps that never get a file from the Windows app they replace
fn no_file(k: Kind) -> bool {
    !matches!(k, Kind::Notes | Kind::Media | Kind::Paint | Kind::Photos | Kind::Files)
}

/// Store apps that must be allowed to start before they are ended (see `store_app`)
fn slow_start(k: Kind) -> bool {
    matches!(k, Kind::System | Kind::Calculator | Kind::Camera | Kind::Recorder | Kind::Clock | Kind::Stickies)
}

thread_local! {
    /// program name per process id, so each process is looked up once
    static PIDS: std::cell::RefCell<std::collections::HashMap<u32, Option<usize>>> = std::cell::RefCell::new(Default::default());
}

/// Frame windows of Store apps
fn frames() -> Vec<HWND> {
    let mut out = Vec::new();
    let mut f = None;
    while let Ok(h) = unsafe { FindWindowExW(None, f, w!("ApplicationFrameWindow"), PCWSTR::null()) } {
        out.push(h);
        f = Some(h);
        if out.len() > 200 {
            break;
        }
    }
    out
}

/// Process of the Store app inside a frame
fn core_pid(h: HWND) -> Option<u32> {
    unsafe { FindWindowExW(Some(h), None, w!("Windows.UI.Core.CoreWindow"), PCWSTR::null()) }.ok().map(pid_of)
}

/// Store apps: whoever opened the app waits until it has started, and Windows shows an error when it
/// ends too early. So the Rusted app opens right away, the Store app's window is kept hidden, and its
/// process is ended a moment later.
fn store_app(pid: u32, kind: Kind, file: Option<String>) {
    static BUSY: std::sync::Mutex<Vec<u32>> = std::sync::Mutex::new(Vec::new());
    {
        let mut b = BUSY.lock().unwrap_or_else(|e| e.into_inner());
        if b.contains(&pid) {
            return;
        }
        b.push(pid);
    }
    let mut c = std::process::Command::new(exe());
    c.arg(kind.arg());
    if let Some(f) = file {
        c.arg(f);
    }
    let _ = c.spawn();
    std::thread::spawn(move || {
        let start = std::time::Instant::now();
        // frames on screen before this app started belong to other apps
        let before: Vec<isize> = frames().into_iter().filter(|h| unsafe { IsWindowVisible(*h) }.as_bool() && core_pid(*h) != Some(pid)).map(|h| h.0 as isize).collect();
        let mut hidden: Vec<isize> = Vec::new();
        while start.elapsed().as_millis() < 1800 {
            for h in frames() {
                let core = core_pid(h);
                // the app's own window joins its frame late: until then a new, empty frame is taken to be it
                let ours = core == Some(pid) || (core.is_none() && !before.contains(&(h.0 as isize)));
                if ours && unsafe { IsWindowVisible(h) }.as_bool() {
                    unsafe {
                        let _ = ShowWindow(h, SW_HIDE);
                    }
                    if !hidden.contains(&(h.0 as isize)) {
                        hidden.push(h.0 as isize);
                    }
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(3));
        }
        // give back a frame that turned out to belong to another app
        for h in hidden {
            let h = HWND(h as _);
            if core_pid(h).map(|c| c != pid).unwrap_or(false) {
                unsafe {
                    let _ = ShowWindow(h, SW_SHOW);
                }
            }
        }
        unsafe {
            if let Ok(p) = OpenProcess(PROCESS_TERMINATE, false, pid) {
                let _ = TerminateProcess(p, 0);
                let _ = CloseHandle(p);
            }
        }
        BUSY.lock().unwrap_or_else(|e| e.into_inner()).retain(|x| *x != pid);
    });
}

/// Called when any window is created, before it is shown. A replaced app that has just started is ended
/// here, so its window never appears, and the Rusted app opens instead.
pub fn window_created(h: HWND) {
    let pid = pid_of(h);
    if pid == 0 || pid == std::process::id() {
        return;
    }
    let known = PIDS.with(|p| {
        let mut p = p.borrow_mut();
        if p.len() > 400 {
            p.clear();
        }
        *p.entry(pid).or_insert_with(|| {
            let exe = crate::wins::exe_of(h).to_lowercase();
            let file = exe.rsplit('\\').next().unwrap_or("").to_string();
            EARLY.iter().position(|e| e.0 == file)
        })
    });
    let Some(i) = known else { return };
    let (_, key, kind) = EARLY[i];
    // process ids are reused: check the age every time and look again later when it does not match
    if !cfg::b(key) || native_allowed() || process_age(pid).map(|a| a > 6.0).unwrap_or(true) {
        return;
    }
    let file = if no_file(kind) { None } else { command_line(pid).and_then(|c| file_arg(&c)) };
    if slow_start(kind) || EARLY[i].0 == "microsoft.media.player.exe" {
        store_app(pid, kind, file);
        return;
    }
    let ended = unsafe {
        match OpenProcess(PROCESS_TERMINATE, false, pid) {
            Ok(p) => {
                let ok = TerminateProcess(p, 0).is_ok();
                let _ = CloseHandle(p);
                ok
            }
            Err(_) => false,
        }
    };
    if !ended {
        // the window is hidden as soon as it shows instead (check_window)
        return;
    }
    PIDS.with(|p| p.borrow_mut().remove(&pid));
    let mut c = std::process::Command::new(exe());
    c.arg(kind.arg());
    if let Some(f) = file {
        c.arg(f);
    }
    let _ = c.spawn();
}

/// Message posted to the shell to look at a window again a moment later
pub const WM_RECHECK: u32 = WM_APP + 8;

pub fn log(msg: &str) {
    if std::env::var("RUSTED_LOG").is_err() {
        return;
    }
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(cfg::dir().join("debug.log")) {
        let _ = writeln!(f, "{msg}");
    }
}

pub fn check_window_try(h: HWND, attempt: u32) {
    log(&format!("check {:?} cls={} attempt={attempt} aumid={:?}", h.0, class_of(h), crate::wins::aumid_of(h)));
    let frame = class_of(h) == "ApplicationFrameWindow";
    if !frame && !crate::wins::is_app_window(h) {
        return;
    }
    if native_allowed() {
        return;
    }
    let aumid = if frame {
        // the app id belongs to the UWP window inside the frame
        unsafe { FindWindowExW(Some(h), None, w!("Windows.UI.Core.CoreWindow"), PCWSTR::null()).ok() }.and_then(crate::wins::aumid_of)
    } else {
        crate::wins::aumid_of(h)
    };
    if aumid.is_none() && attempt < 6 && frame {
        // UWP frames get their app (and app id) a moment after they appear
        later(h, WM_RECHECK, attempt + 1, 250);
        return;
    }
    let Some(aumid) = aumid else {
        // classic notepad.exe without an app id
        let exe = crate::wins::exe_of(h).to_lowercase();
        if exe.ends_with("\\notepad.exe") && cfg::b("redirect_notepad") {
            replace(h, Kind::Notes);
        }
        // File Explorer windows carry no app id of their own
        if exe.ends_with("\\explorer.exe") {
            if is_control_panel(h) {
                replace_any(h, Kind::Control);
            } else if cfg::b("redirect_explorer") {
                explorer_window(h);
            }
        }
        // control.exe reports its own failure in a small window titled with the Control Panel id
        if exe.ends_with("\\control.exe") && cfg::b("redirect_control") && crate::wins::title_of(h).contains("26EE0668") {
            replace_any(h, Kind::Control);
        }
        if exe.ends_with("\\taskmgr.exe") && cfg::b("redirect_taskmgr") {
            replace(h, Kind::TaskManager);
        }
        if exe.ends_with("\\mmc.exe") && cfg::b("redirect_devices") && crate::wins::title_of(h) == "Device Manager" {
            replace(h, Kind::Devices);
        }
        if cfg::b("redirect_tools") && (["\\mmc.exe", "\\regedit.exe", "\\msinfo32.exe"].iter().any(|e| exe.ends_with(e))) {
            let t = crate::wins::title_of(h);
            if let Some(x) = TOOLS.iter().find(|x| x.1 == t).filter(|_| can_end(h)) {
                replace(h, x.2);
            }
        }
        if exe.ends_with("\\wmplayer.exe") && cfg::b("redirect_media") {
            replace(h, Kind::Media);
        }
        return;
    };
    // consoles belong to whatever opened them (scripts, installers): only launches from Rusted are replaced
    if let Some(k) = kind_for_aumid(&aumid).filter(|k| *k != Kind::Terminal) {
        if frame && (slow_start(k) || k == Kind::Media) && process_age(unsafe { FindWindowExW(Some(h), None, w!("Windows.UI.Core.CoreWindow"), PCWSTR::null()) }.map(pid_of).unwrap_or(0)).map(|a| a <= 6.0).unwrap_or(false) {
            // handled by store_app as soon as the process appeared
            unsafe {
                let _ = ShowWindow(h, SW_HIDE);
            }
            return;
        }
        match k {
            // a File Explorer window opened by another app (explorer.exe <folder>)
            Kind::Files if is_control_panel(h) => replace_any(h, Kind::Control),
            // Control Panel lives inside the long-running explorer.exe
            Kind::Control => replace_any(h, Kind::Control),
            Kind::Files => explorer_window(h),
            // Photos sets its title (the file name) a moment after the window appears
            Kind::Photos => {
                unsafe {
                    let _ = ShowWindow(h, SW_HIDE);
                }
                photos_try(h, 0);
            }
            _ => replace(h, k),
        }
    }
}

pub const WM_RECHECK_PHOTO: u32 = WM_APP + 9;

/// Folder shown in a File Explorer window, once it has navigated (None for virtual folders)
fn explorer_folder(h: HWND) -> Option<String> {
    use windows::core::Interface;
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::{IShellWindows, IWebBrowser2, PathCreateFromUrlW, ShellWindows};
    unsafe {
        let sw: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER).ok()?;
        let n = sw.Count().ok()?;
        for i in 0..n {
            let Ok(d) = sw.Item(&windows::Win32::System::Variant::VARIANT::from(i)) else { continue };
            let Ok(b) = d.cast::<IWebBrowser2>() else { continue };
            let Ok(wh) = b.HWND() else { continue };
            if wh.0 as isize != h.0 as isize {
                continue;
            }
            let url = b.LocationURL().ok()?.to_string();
            if !url.to_lowercase().starts_with("file:") {
                return None;
            }
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            PathCreateFromUrlW(&windows::core::HSTRING::from(url.as_str()), windows::core::PWSTR(buf.as_mut_ptr()), &mut len, 0).ok()?;
            let p = String::from_utf16_lossy(&buf[..len as usize]);
            return std::path::Path::new(&p).is_dir().then_some(p);
        }
        None
    }
}

/// Swap a freshly opened File Explorer window showing an ordinary folder for Rusted Files
fn explorer_window(h: HWND) {
    if class_of(h) != "CabinetWClass" {
        return;
    }
    let hv = h.0 as isize;
    // a window that was checked before and stays with File Explorer: showing it again must not start over
    static KEPT: std::sync::Mutex<Vec<isize>> = std::sync::Mutex::new(Vec::new());
    {
        let mut k = KEPT.lock().unwrap_or_else(|e| e.into_inner());
        k.retain(|x| unsafe { IsWindow(Some(HWND(*x as _))) }.as_bool());
        if k.contains(&hv) {
            return;
        }
        k.push(hv);
    }
    // hidden until it is known which folder it shows; shown again when it has to stay
    unsafe {
        let _ = ShowWindow(h, SW_HIDE);
    }
    std::thread::spawn(move || {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let h = HWND(hv as _);
        // the window navigates a moment after it appears
        for i in 0..24 {
            std::thread::sleep(std::time::Duration::from_millis(50));
            if !unsafe { IsWindow(Some(h)) }.as_bool() {
                return;
            }
            if is_control_panel(h) {
                replace_any(h, Kind::Control);
                return;
            }
            if let Some(dir) = explorer_folder(h) {
                unsafe {
                    let _ = ShowWindow(h, SW_HIDE);
                    let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
                let _ = std::process::Command::new(exe()).arg(Kind::Files.arg()).arg(dir).spawn();
                return;
            }
            // Home and This PC have no folder path
            let t = crate::wins::title_of(h);
            let t = t.trim_end_matches(" - File Explorer");
            if t == "Recycle Bin" {
                unsafe {
                    let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
                let _ = std::process::Command::new(exe()).args([Kind::Files.arg(), "recyclebin"]).spawn();
                return;
            }
            if i >= 6 && ["Home", "This PC", "File Explorer"].contains(&t) {
                replace_any(h, Kind::Files);
                return;
            }
        }
        // a special folder (network, libraries): File Explorer keeps it
        unsafe {
            let _ = ShowWindow(h, SW_SHOW);
            let _ = SetForegroundWindow(h);
        }
    });
}

fn later(h: HWND, msg: u32, attempt: u32, ms: u64) {
    let hv = h.0 as isize;
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(ms));
        unsafe {
            let _ = PostMessageW(Some(crate::ctx::msg_hwnd()), msg, WPARAM(hv as usize), LPARAM(attempt as isize));
        }
    });
}

/// File name from a window title such as "photo.jpg \u{200E}- Photos"
fn title_file(h: HWND) -> Option<String> {
    let t = crate::wins::title_of(h);
    let t: String = t.chars().filter(|c| !matches!(c, '\u{200E}' | '\u{200F}' | '\u{202A}' | '\u{202C}')).collect();
    let name = t.rsplit_once(" - ").map(|(a, _)| a.trim().to_string()).unwrap_or_else(|| t.trim().to_string());
    let ext = name.rsplit('.').next().unwrap_or("").to_lowercase();
    (!name.is_empty() && IMG_EXTS.iter().any(|e| e[1..] == ext) || ["jfif", "avif"].contains(&ext.as_str())).then_some(name)
}

/// A file opened through the shell is added to Recent items: find its shortcut and read the target
fn recent_target(name: &str) -> Option<String> {
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    let base = std::env::var("APPDATA").ok()?;
    let lnk = std::path::Path::new(&base).join("Microsoft\\Windows\\Recent").join(format!("{name}.lnk"));
    let age = std::fs::metadata(&lnk).ok()?.modified().ok()?.elapsed().ok()?.as_secs();
    if age > 120 {
        return None;
    }
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let pf: IPersistFile = windows::core::Interface::cast(&link).ok()?;
        pf.Load(&windows::core::HSTRING::from(lnk.to_string_lossy().as_ref()), STGM(0)).ok()?;
        let mut buf = [0u16; 1024];
        link.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
        let n = buf.iter().position(|c| *c == 0).unwrap_or(0);
        let p = String::from_utf16_lossy(&buf[..n]);
        std::path::Path::new(&p).is_file().then_some(p)
    }
}

/// Look for a file name in the usual picture places (two levels deep), newest first
fn find_near(name: &str) -> Option<String> {
    let home = std::env::var("USERPROFILE").ok()?;
    let mut roots: Vec<std::path::PathBuf> = ["Pictures", "Downloads", "Desktop", "Documents", "OneDrive\\Pictures", "OneDrive\\Desktop"].iter().map(|d| std::path::Path::new(&home).join(d)).collect();
    let mut found: Vec<(std::time::SystemTime, std::path::PathBuf)> = Vec::new();
    let mut seen = 0;
    while let Some(dir) = roots.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            seen += 1;
            if seen > 20000 {
                break;
            }
            let p = e.path();
            if p.is_dir() {
                if p.components().count() <= std::path::Path::new(&home).components().count() + 3 {
                    roots.push(p);
                }
            } else if p.file_name().map(|n| n.to_string_lossy().eq_ignore_ascii_case(name)).unwrap_or(false) {
                let t = e.metadata().and_then(|m| m.accessed()).unwrap_or(std::time::UNIX_EPOCH);
                found.push((t, p));
            }
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0));
    found.into_iter().next().map(|f| f.1.to_string_lossy().to_string())
}

pub fn photos_try(h: HWND, attempt: u32) {
    let name = title_file(h);
    log(&format!("photos {:?} attempt={attempt} title={:?} name={name:?}", h.0, crate::wins::title_of(h)));
    if name.is_none() && attempt < 8 {
        later(h, WM_RECHECK_PHOTO, attempt + 1, 200);
        return;
    }
    let pid = pid_of(h);
    let file = command_line(pid).and_then(|c| file_arg(&c)).or_else(|| name.as_deref().and_then(recent_target)).or_else(|| name.as_deref().and_then(find_near));
    unsafe {
        let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
    let mut c = std::process::Command::new(exe());
    c.arg(Kind::Photos.arg());
    if let Some(f) = file {
        c.arg(f);
    }
    let _ = c.spawn();
}

fn class_of(h: HWND) -> String {
    let mut b = [0u16; 128];
    let n = unsafe { GetClassNameW(h, &mut b) };
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}

fn is_control_panel(h: HWND) -> bool {
    if !cfg::b("redirect_control") || class_of(h) != "CabinetWClass" {
        return false;
    }
    let t = crate::wins::title_of(h);
    t == "Control Panel" || t == "All Control Panel Items" || t.starts_with("Control Panel\\")
}

/// Close a window of a long-running process (such as explorer.exe) and open a Rusted app instead
fn replace_any(h: HWND, k: Kind) {
    unsafe {
        let _ = ShowWindow(h, SW_HIDE);
        let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
    let _ = std::process::Command::new(exe()).arg(k.arg()).spawn();
}

fn replace(h: HWND, k: Kind) {
    let pid = pid_of(h);
    // UWP apps live in a frame window owned by ApplicationFrameHost: use the app's own process
    let app_pid = unsafe {
        FindWindowExW(Some(h), None, w!("Windows.UI.Core.CoreWindow"), PCWSTR::null()).map(pid_of).unwrap_or(pid)
    };
    if process_age(app_pid).map(|a| a > 6.0).unwrap_or(true) {
        // an app the user already had open: leave it alone
        return;
    }
    let file = if no_file(k) { None } else { command_line(app_pid).and_then(|c| file_arg(&c)) };
    unsafe {
        let _ = ShowWindow(h, SW_HIDE);
        let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
    let mut c = std::process::Command::new(exe());
    c.arg(k.arg());
    if let Some(f) = file {
        c.arg(f);
    }
    let _ = c.spawn();
}

/// Lone Win key: stop the Start menu from opening by sending an unassigned key first
pub fn swallow_start() {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    let mk = |flags| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(0xE8), wScan: 0, dwFlags: flags, time: 0, dwExtraInfo: 0 } } };
    let inputs = [mk(KEYBD_EVENT_FLAGS(0)), mk(KEYEVENTF_KEYUP)];
    unsafe {
        SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

/// Bring integration in line with the settings (called at start and after a settings change)
pub fn sync(shell_running: bool) {
    if cfg::b("redirect_explorer") != explorer_redirected() {
        redirect_explorer(cfg::b("redirect_explorer"));
    }
    if shell_running {
        vane_signal(cfg::b("vane_compat") && cfg::b("dock_show"));
    }
}
