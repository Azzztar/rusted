//! Notification area: programs put their icons on a window of class Shell_TrayWnd. Rusted keeps such a
//! window in front of Explorer's, so it sees every icon and shows it in the menu bar, and passes each
//! message on to Explorer so the Windows taskbar stays complete for when Rusted closes.
use crate::gfx::Px;
use std::cell::RefCell;
use std::sync::atomic::{AtomicIsize, AtomicU64, Ordering};
use std::sync::Arc;
use windows::core::{s, w, BOOL, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::UI::WindowsAndMessaging::*;

/// An icon was added, changed or removed
pub const WM_TRAY: u32 = WM_APP + 17;

#[derive(Clone)]
pub struct Icon {
    pub hwnd: HWND,
    pub uid: u32,
    guid: u128,
    msg: u32,
    version: u32,
    pub tip: String,
    pub px: Option<Arc<Px>>,
    /// changes with every new picture, so the drawing cache notices
    pub gen: u64,
    hidden: bool,
    /// where it is drawn (screen pixels), for programs that ask
    pub rect: RECT,
}

thread_local! {
    static ICONS: RefCell<Vec<Icon>> = const { RefCell::new(Vec::new()) };
}
static HOST: AtomicIsize = AtomicIsize::new(0);
static GEN: AtomicU64 = AtomicU64::new(1);

/// The icons Windows shows for power, volume and network: the menu bar has its own
const SYSTEM: [u128; 3] = [0x7820ae73_23e3_4229_82c1_e41cb67d5b9c, 0x7820ae74_23e3_4229_82c1_e41cb67d5b9c, 0x7820ae75_23e3_4229_82c1_e41cb67d5b9c];

/// Explorer's own taskbar window, never Rusted's
pub fn explorer() -> Option<HWND> {
    let mut after = None;
    while let Ok(h) = unsafe { FindWindowExW(None, after, w!("Shell_TrayWnd"), PCWSTR::null()) } {
        if h.is_invalid() {
            break;
        }
        // Rusted's tray window has no children; Explorer's always does
        if crate::wins::exe_of(h).to_lowercase().ends_with("\\explorer.exe") {
            return Some(h);
        }
        after = Some(h);
    }
    None
}

pub fn icons() -> Vec<Icon> {
    ICONS.with(|i| {
        let mut i = i.borrow_mut();
        i.retain(|x| unsafe { IsWindow(Some(x.hwnd)) }.as_bool());
        i.iter().filter(|x| !x.hidden && x.px.is_some()).cloned().collect()
    })
}

pub fn placed(hwnd: HWND, uid: u32, r: RECT) {
    ICONS.with(|i| {
        if let Some(x) = i.borrow_mut().iter_mut().find(|x| x.hwnd == hwnd && x.uid == uid) {
            x.rect = r;
        }
    });
}

/// Pixels of an icon handle
pub fn pixels(icon: HICON, size: i32) -> Option<Px> {
    if icon.is_invalid() {
        return None;
    }
    unsafe {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: size, biHeight: -size, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() },
            ..Default::default()
        };
        let dc = CreateCompatibleDC(None);
        let mut bits = std::ptr::null_mut();
        let bmp = match CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
            Ok(b) => b,
            Err(_) => {
                let _ = DeleteDC(dc);
                return None;
            }
        };
        let old = SelectObject(dc, bmp.into());
        let ok = DrawIconEx(dc, 0, 0, icon, size, size, 0, None, DI_NORMAL).is_ok();
        let _ = GdiFlush();
        let n = (size * size * 4) as usize;
        let mut buf = std::slice::from_raw_parts(bits as *const u8, n).to_vec();
        if ok && !buf.chunks_exact(4).any(|p| p[3] != 0) {
            // an old icon without alpha: draw it on white too and compare
            let all = std::slice::from_raw_parts_mut(bits as *mut u8, n);
            all.fill(255);
            let _ = DrawIconEx(dc, 0, 0, icon, size, size, 0, None, DI_NORMAL);
            let _ = GdiFlush();
            for (a, b) in buf.chunks_exact_mut(4).zip(all.chunks_exact(4)) {
                a[3] = if a[0] == b[0] && a[1] == b[1] && a[2] == b[2] { 255 } else { 0 };
            }
        }
        for p in buf.chunks_exact_mut(4) {
            let a = p[3];
            // Direct2D wants premultiplied colors
            for c in &mut p[..3] {
                *c = (*c).min(a);
            }
        }
        SelectObject(dc, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(dc);
        ok.then_some(Px { w: size as u32, h: size as u32, buf })
    }
}

fn u32_at(b: &[u8], o: usize) -> u32 {
    b.get(o..o + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]])).unwrap_or(0)
}

fn guid_at(b: &[u8], o: usize) -> u128 {
    let Some(x) = b.get(o..o + 16) else { return 0 };
    let mut d = [0u8; 8];
    d.copy_from_slice(&x[8..16]);
    windows::core::GUID { data1: u32_at(b, o), data2: u16::from_le_bytes([x[4], x[5]]), data3: u16::from_le_bytes([x[6], x[7]]), data4: d }.to_u128()
}

/// Shell_NotifyIcon data: 8 bytes of header (signature, NIM_ message), then NOTIFYICONDATA with 32-bit handles
fn notify(b: &[u8]) -> bool {
    if b.len() < 8 + 24 + 256 {
        return false;
    }
    let act = u32_at(b, 4);
    let d = &b[8..];
    let (hwnd, uid, flags) = (HWND(u32_at(d, 4) as i32 as isize as _), u32_at(d, 8), u32_at(d, 12));
    // tip at 24 (128 characters), state 280, mask 284, info 288 (256), version 800, title 804 (64), info flags 932, guid 936
    let guid = if flags & 0x20 != 0 { guid_at(d, 936) } else { 0 };
    if SYSTEM.contains(&guid) {
        return true;
    }
    ICONS.with(|i| {
        let mut list = i.borrow_mut();
        let at = list.iter().position(|x| (guid != 0 && x.guid == guid) || (x.hwnd == hwnd && x.uid == uid));
        match act {
            // add, modify
            0 | 1 => {
                let n = match at {
                    Some(n) => n,
                    None => {
                        if act == 1 && flags & 2 == 0 {
                            return true;
                        }
                        list.push(Icon { hwnd, uid, guid, msg: 0, version: 0, tip: String::new(), px: None, gen: 0, hidden: false, rect: RECT::default() });
                        list.len() - 1
                    }
                };
                let x = &mut list[n];
                x.hwnd = hwnd;
                x.uid = uid;
                if flags & 1 != 0 {
                    x.msg = u32_at(d, 16);
                }
                if flags & 2 != 0 {
                    let h = HICON(u32_at(d, 20) as i32 as isize as _);
                    if let Some(p) = pixels(h, 32) {
                        x.px = Some(Arc::new(p));
                        x.gen = GEN.fetch_add(1, Ordering::Relaxed);
                    }
                }
                if flags & 4 != 0 {
                    let t: Vec<u16> = d[24..280].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
                    x.tip = String::from_utf16_lossy(&t);
                }
                if flags & 8 != 0 && u32_at(d, 284) & 1 != 0 {
                    x.hidden = u32_at(d, 280) & 1 != 0;
                }
                true
            }
            // delete
            2 => {
                if let Some(n) = at {
                    list.remove(n);
                }
                true
            }
            // set version
            4 => {
                if let Some(n) = at {
                    list[n].version = u32_at(d, 800);
                }
                true
            }
            _ => true,
        }
    })
}

/// Appbar requests carry a block of memory shared with the taskbar's process: give Explorer its own copy
unsafe fn appbar(tray: HWND, w: WPARAM, c: &COPYDATASTRUCT) -> LRESULT {
    type Alloc = unsafe extern "system" fn(*const core::ffi::c_void, u32, u32) -> HANDLE;
    type Lock = unsafe extern "system" fn(HANDLE, u32) -> *mut core::ffi::c_void;
    type Unlock = unsafe extern "system" fn(*mut core::ffi::c_void) -> BOOL;
    type Free = unsafe extern "system" fn(HANDLE, u32) -> BOOL;
    let n = c.cbData as usize;
    let mut buf = std::slice::from_raw_parts(c.lpData as *const u8, n).to_vec();
    // APPBARDATA with 32-bit handles and 64-bit lParam (40 bytes), message, padding, shared handle, process id
    let shared = (n >= 64).then(|| u64::from_le_bytes(buf[48..56].try_into().unwrap_or([0; 8]))).unwrap_or(0);
    let send = |b: &[u8]| {
        let cd = COPYDATASTRUCT { dwData: c.dwData, cbData: b.len() as u32, lpData: b.as_ptr() as _ };
        let mut out = 0usize;
        let _ = SendMessageTimeoutW(tray, WM_COPYDATA, w, LPARAM(&cd as *const _ as isize), SMTO_ABORTIFHUNG, 2000, Some(&mut out));
        LRESULT(out as isize)
    };
    let api = || -> Option<(Alloc, Lock, Unlock, Free)> {
        let m = GetModuleHandleW(w!("shlwapi.dll")).or_else(|_| windows::Win32::System::LibraryLoader::LoadLibraryW(w!("shlwapi.dll"))).ok()?;
        Some((std::mem::transmute(GetProcAddress(m, s!("SHAllocShared"))?), std::mem::transmute(GetProcAddress(m, s!("SHLockShared"))?), std::mem::transmute(GetProcAddress(m, s!("SHUnlockShared"))?), std::mem::transmute(GetProcAddress(m, s!("SHFreeShared"))?)))
    };
    if shared == 0 {
        return send(&buf);
    }
    let Some((alloc, lock, unlock, free)) = api() else { return send(&buf) };
    let me = std::process::id();
    let mut pid = 0;
    GetWindowThreadProcessId(tray, Some(&mut pid));
    let mine = lock(HANDLE(shared as _), me);
    if mine.is_null() {
        return send(&buf);
    }
    let size = 40;
    let theirs = alloc(mine, size, pid);
    buf[48..56].copy_from_slice(&(theirs.0 as u64).to_le_bytes());
    let r = send(&buf);
    let back = lock(theirs, pid);
    if !back.is_null() {
        std::ptr::copy_nonoverlapping(back as *const u8, mine as *mut u8, size as usize);
        let _ = unlock(back);
    }
    let _ = free(theirs, pid);
    let _ = unlock(mine);
    r
}

unsafe extern "system" fn host_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match m {
        WM_COPYDATA => {
            let c = &*(lp.0 as *const COPYDATASTRUCT);
            if c.lpData.is_null() {
                return LRESULT(0);
            }
            let b = std::slice::from_raw_parts(c.lpData as *const u8, c.cbData as usize);
            let tray = explorer();
            match c.dwData {
                0 => return tray.map(|t| appbar(t, wp, c)).unwrap_or(LRESULT(0)),
                1 => {
                    let known = notify(b);
                    let _ = PostMessageW(Some(crate::ctx::msg_hwnd()), WM_TRAY, WPARAM(0), LPARAM(0));
                    if let Some(t) = tray {
                        let mut out = 0usize;
                        let _ = SendMessageTimeoutW(t, m, wp, lp, SMTO_ABORTIFHUNG, 2000, Some(&mut out));
                        // an icon Explorer already had is refused there, but it is on screen here
                        return LRESULT((out != 0 || known) as isize);
                    }
                    return LRESULT(known as isize);
                }
                3 if b.len() >= 40 => {
                    // where is my icon? 8 bytes header, then size, padding, window, id, guid
                    let (hwnd, uid) = (HWND(u32_at(b, 16) as i32 as isize as _), u32_at(b, 20));
                    let guid = guid_at(b, 24);
                    let r = ICONS.with(|i| i.borrow().iter().find(|x| (guid != 0 && x.guid == guid) || (x.hwnd == hwnd && x.uid == uid)).map(|x| x.rect));
                    if let Some(r) = r.filter(|r| r.right > r.left) {
                        let (a, b2) = if u32_at(b, 4) == 1 { (r.left, r.top) } else { (r.right - r.left, r.bottom - r.top) };
                        return LRESULT(((b2 as u32 & 0xffff) << 16 | (a as u32 & 0xffff)) as i32 as isize);
                    }
                }
                _ => {}
            }
            if let Some(t) = tray {
                let mut out = 0usize;
                let _ = SendMessageTimeoutW(t, m, wp, lp, SMTO_ABORTIFHUNG, 2000, Some(&mut out));
                return LRESULT(out as isize);
            }
            LRESULT(0)
        }
        WM_CLOSE => LRESULT(0),
        // anything else meant for the taskbar
        m if m >= WM_USER && m < 0xC000 => {
            if let Some(t) = explorer() {
                let _ = PostMessageW(Some(t), m, wp, lp);
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(h, m, wp, lp),
    }
}

/// Start listening and ask every program to add its icon again
pub fn start() {
    if HOST.load(Ordering::Relaxed) != 0 {
        return;
    }
    unsafe {
        let inst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSW { lpfnWndProc: Some(host_proc), hInstance: inst.into(), lpszClassName: w!("Shell_TrayWnd"), ..Default::default() };
        RegisterClassW(&wc);
        let Ok(h) = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW, w!("Shell_TrayWnd"), PCWSTR::null(), WS_POPUP, 0, 0, 0, 0, None, None, Some(inst.into()), None) else { return };
        // programs without administrator rights are the norm; let the others in too
        let _ = ChangeWindowMessageFilterEx(h, WM_COPYDATA, MSGFLT_ALLOW, None);
        HOST.store(h.0 as isize, Ordering::Relaxed);
        front();
        announce();
    }
}

pub fn stop() {
    let h = HOST.swap(0, Ordering::Relaxed);
    if h != 0 {
        unsafe {
            let _ = DestroyWindow(HWND(h as _));
        }
        ICONS.with(|i| i.borrow_mut().clear());
    }
}

/// When the last "taskbar created" came from Rusted itself
static OWN: AtomicU64 = AtomicU64::new(0);

fn now() -> u64 {
    unsafe { windows::Win32::System::SystemInformation::GetTickCount64() }
}

pub fn own_announcement() -> bool {
    now().saturating_sub(OWN.load(Ordering::Relaxed)) < 3000
}

fn announce() {
    OWN.store(now(), Ordering::Relaxed);
    unsafe {
        let m = RegisterWindowMessageW(w!("TaskbarCreated"));
        let _ = SendNotifyMessageW(HWND_BROADCAST, m, WPARAM(0), LPARAM(0));
    }
}

/// Programs talk to the first Shell_TrayWnd they find: stay in front of Explorer's
pub fn front() {
    let h = HOST.load(Ordering::Relaxed);
    if h == 0 {
        return;
    }
    unsafe {
        if FindWindowW(w!("Shell_TrayWnd"), None).map(|x| x.0 as isize != h).unwrap_or(true) {
            let _ = SetWindowPos(HWND(h as _), Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Button {
    Left,
    Double,
    Right,
}

/// Pass a click on to the program that owns the icon
pub fn click(i: &Icon, b: Button, x: i32, y: i32) {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(i.hwnd, Some(&mut pid));
        let _ = AllowSetForegroundWindow(pid);
        let send = |m: u32| {
            let (w, l) = if i.version >= 4 {
                (((y as u32 & 0xffff) << 16 | (x as u32 & 0xffff)) as usize, ((i.uid & 0xffff) << 16 | (m & 0xffff)) as i32 as isize)
            } else {
                (i.uid as usize, m as isize)
            };
            let _ = SendNotifyMessageW(i.hwnd, i.msg, WPARAM(w), LPARAM(l));
        };
        match b {
            Button::Left => {
                send(WM_LBUTTONDOWN);
                send(WM_LBUTTONUP);
                if i.version >= 3 {
                    // NIN_SELECT
                    send(WM_USER);
                }
            }
            Button::Double => {
                send(WM_LBUTTONDBLCLK);
                send(WM_LBUTTONUP);
            }
            Button::Right => {
                send(WM_RBUTTONDOWN);
                send(WM_RBUTTONUP);
                if i.version >= 3 {
                    send(WM_CONTEXTMENU);
                }
            }
        }
    }
}
