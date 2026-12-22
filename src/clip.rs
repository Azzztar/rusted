//! Clipboard: teks dan daftar file (CF_HDROP).
use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Ole::{CF_HDROP, CF_UNICODETEXT};
use windows::Win32::UI::Shell::{DragQueryFileW, DROPFILES, HDROP};

pub fn set_text(owner: HWND, text: &str) {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        if OpenClipboard(Some(owner)).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(h) = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2) {
            let p = GlobalLock(h) as *mut u16;
            std::ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
            let _ = GlobalUnlock(h);
            let _ = SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(h.0)));
        }
        let _ = CloseClipboard();
    }
}

pub fn get_text(owner: HWND) -> Option<String> {
    unsafe {
        OpenClipboard(Some(owner)).ok()?;
        let out = (|| {
            let h = GetClipboardData(CF_UNICODETEXT.0 as u32).ok()?;
            let g = HGLOBAL(h.0);
            let p = GlobalLock(g) as *const u16;
            if p.is_null() {
                return None;
            }
            let mut n = 0;
            while *p.add(n) != 0 {
                n += 1;
            }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
            let _ = GlobalUnlock(g);
            Some(s)
        })();
        let _ = CloseClipboard();
        out
    }
}

/// Taruh daftar file di clipboard; `cut` = dipindah saat ditempel
pub fn set_files(owner: HWND, paths: &[String], cut: bool) {
    let mut list: Vec<u16> = Vec::new();
    for p in paths {
        list.extend(p.encode_utf16());
        list.push(0);
    }
    list.push(0);
    let head = std::mem::size_of::<DROPFILES>();
    unsafe {
        if OpenClipboard(Some(owner)).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(h) = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, head + list.len() * 2) {
            let p = GlobalLock(h) as *mut u8;
            let df = p as *mut DROPFILES;
            (*df).pFiles = head as u32;
            (*df).fWide = true.into();
            std::ptr::copy_nonoverlapping(list.as_ptr() as *const u8, p.add(head), list.len() * 2);
            let _ = GlobalUnlock(h);
            let _ = SetClipboardData(CF_HDROP.0 as u32, Some(HANDLE(h.0)));
        }
        // "Preferred DropEffect": 2 = pindah, 1 = salin (dibaca Explorer dan Berkas)
        let fmt = RegisterClipboardFormatW(windows::core::w!("Preferred DropEffect"));
        if let Ok(h) = GlobalAlloc(GMEM_MOVEABLE, 4) {
            let p = GlobalLock(h) as *mut u32;
            *p = if cut { 2 } else { 1 };
            let _ = GlobalUnlock(h);
            let _ = SetClipboardData(fmt, Some(HANDLE(h.0)));
        }
        let _ = CloseClipboard();
    }
}

/// File di clipboard dan apakah harus dipindah
pub fn get_files(owner: HWND) -> Option<(Vec<String>, bool)> {
    unsafe {
        OpenClipboard(Some(owner)).ok()?;
        let out = (|| {
            let h = GetClipboardData(CF_HDROP.0 as u32).ok()?;
            let drop = HDROP(h.0);
            let n = DragQueryFileW(drop, u32::MAX, None);
            let mut v = Vec::new();
            for i in 0..n {
                let mut buf = [0u16; 1024];
                let len = DragQueryFileW(drop, i, Some(&mut buf));
                v.push(String::from_utf16_lossy(&buf[..len as usize]));
            }
            let fmt = RegisterClipboardFormatW(windows::core::w!("Preferred DropEffect"));
            let mut cut = false;
            if let Ok(e) = GetClipboardData(fmt) {
                let g = HGLOBAL(e.0);
                let p = GlobalLock(g) as *const u32;
                if !p.is_null() {
                    cut = *p & 2 != 0;
                    let _ = GlobalUnlock(g);
                }
            }
            Some((v, cut))
        })();
        let _ = CloseClipboard();
        out
    }
}

/// Files dropped on a window
pub fn dropped(drop: HDROP) -> Vec<String> {
    use windows::Win32::UI::Shell::DragFinish;
    unsafe {
        let n = DragQueryFileW(drop, u32::MAX, None);
        let v = (0..n)
            .map(|i| {
                let mut buf = [0u16; 1024];
                let len = DragQueryFileW(drop, i, Some(&mut buf));
                String::from_utf16_lossy(&buf[..len as usize])
            })
            .collect();
        DragFinish(drop);
        v
    }
}

fn put(fmt: u32, data: &[u8]) {
    unsafe {
        if let Ok(h) = GlobalAlloc(GMEM_MOVEABLE, data.len()) {
            let p = GlobalLock(h) as *mut u8;
            std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
            let _ = GlobalUnlock(h);
            let _ = SetClipboardData(fmt, Some(HANDLE(h.0)));
        }
    }
}

/// Put a CF_DIB block (header and pixels) on the clipboard
pub fn set_dib(owner: HWND, dib: &[u8]) {
    unsafe {
        if OpenClipboard(Some(owner)).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        put(8, dib);
        let _ = CloseClipboard();
    }
}

/// Put a picture (BGRA, top row first) on the clipboard
pub fn set_image(owner: HWND, w: u32, h: u32, bgra: &[u8]) {
    let mut d = Vec::with_capacity(40 + bgra.len());
    d.extend(40u32.to_le_bytes());
    d.extend((w as i32).to_le_bytes());
    d.extend((h as i32).to_le_bytes());
    d.extend(1u16.to_le_bytes());
    d.extend(32u16.to_le_bytes());
    d.extend([0u8; 24]);
    for row in bgra.chunks_exact(w as usize * 4).rev() {
        d.extend_from_slice(row);
    }
    set_dib(owner, &d);
}

/// Picture on the clipboard as (width, height, BGRA)
pub fn get_image(owner: HWND) -> Option<(u32, u32, Vec<u8>)> {
    let b = unsafe {
        OpenClipboard(Some(owner)).ok()?;
        let r = (|| {
            let g = HGLOBAL(GetClipboardData(8).ok()?.0);
            let n = GlobalSize(g);
            let p = GlobalLock(g) as *const u8;
            if p.is_null() {
                return None;
            }
            let v = std::slice::from_raw_parts(p, n).to_vec();
            let _ = GlobalUnlock(g);
            Some(v)
        })();
        let _ = CloseClipboard();
        r?
    };
    let r = |o: usize| b.get(o..o + 4).map(|x| i32::from_le_bytes([x[0], x[1], x[2], x[3]]));
    let (head, w, h, comp) = (r(0)? as usize, r(4)?, r(8)?, r(16)?);
    let bits = u16::from_le_bytes([*b.get(14)?, *b.get(15)?]) as usize;
    if !(bits == 24 || bits == 32) || w <= 0 || h == 0 || !(comp == 0 || comp == 3) {
        return None;
    }
    let (w, hh) = (w as usize, h.unsigned_abs() as usize);
    let off = head + if comp == 3 && head == 40 { 12 } else { 0 };
    let stride = (w * bits / 8).div_ceil(4) * 4;
    if b.len() < off + stride * hh {
        return None;
    }
    let mut out = vec![255u8; w * hh * 4];
    for y in 0..hh {
        let row = if h > 0 { hh - 1 - y } else { y };
        for x in 0..w {
            let i = off + row * stride + x * bits / 8;
            out[(y * w + x) * 4..(y * w + x) * 4 + 3].copy_from_slice(&b[i..i + 3]);
        }
    }
    Some((w as u32, hh as u32, out))
}
