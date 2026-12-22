//! Operasi file lewat shell Windows (dengan dialog progres, konfirmasi, dan undo bawaan).
use windows::core::PCWSTR;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Shell::*;

fn multi(paths: &[String]) -> Vec<u16> {
    let mut v = Vec::new();
    for p in paths {
        v.extend(p.encode_utf16());
        v.push(0);
    }
    v.push(0);
    v
}

fn run(owner: HWND, func: u32, from: &[String], to: Option<&str>, flags: u32) -> bool {
    let f = multi(from);
    let t = to.map(|t| multi(&[t.to_string()]));
    let mut op = SHFILEOPSTRUCTW {
        hwnd: owner,
        wFunc: func,
        pFrom: PCWSTR(f.as_ptr()),
        pTo: t.as_ref().map(|t| PCWSTR(t.as_ptr())).unwrap_or(PCWSTR::null()),
        fFlags: flags as u16,
        ..Default::default()
    };
    unsafe { SHFileOperationW(&mut op) == 0 && !op.fAnyOperationsAborted.as_bool() }
}

/// Pindahkan ke Tempat Sampah (Windows menanyakan konfirmasi sendiri)
pub fn recycle(owner: HWND, paths: &[String]) -> bool {
    run(owner, FO_DELETE, paths, None, FOF_ALLOWUNDO.0 as u32)
}

pub fn copy(owner: HWND, paths: &[String], dest: &str) -> bool {
    run(owner, FO_COPY, paths, Some(dest), (FOF_ALLOWUNDO | FOF_RENAMEONCOLLISION).0 as u32)
}

pub fn moveto(owner: HWND, paths: &[String], dest: &str) -> bool {
    run(owner, FO_MOVE, paths, Some(dest), FOF_ALLOWUNDO.0 as u32)
}

pub fn rename(owner: HWND, from: &str, to: &str) -> bool {
    run(owner, FO_RENAME, &[from.to_string()], Some(to), FOF_ALLOWUNDO.0 as u32)
}

/// To the Recycle Bin without any question or progress window
pub fn recycle_quiet(path: &str) -> bool {
    run(HWND::default(), FO_DELETE, &[path.to_string()], None, (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI).0 as u32)
}
