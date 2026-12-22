//! Menu entries. The menus themselves are drawn by `popup`; `dark` themes the few Windows menus that remain.

pub enum Entry<'a> {
    Item(usize, &'a str),
    Off(&'a str),
    Sep,
}

/// Show a menu at a screen point (pixels) and return the chosen id (0 = dismissed)
pub fn show(entries: &[Entry], x: i32, y: i32, above: bool) -> usize {
    crate::popup::menu(entries, x, y, above)
}

/// Menu Windows ikut tema gelap (uxtheme ordinal 135 SetPreferredAppMode, 136 FlushMenuThemes)
pub fn dark() {
    use windows::core::{s, w};
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    unsafe {
        let Ok(ux) = LoadLibraryW(w!("uxtheme.dll")) else { return };
        if let Some(f) = GetProcAddress(ux, windows::core::PCSTR(135 as *const u8)) {
            let f: extern "system" fn(i32) -> i32 = std::mem::transmute(f);
            f(if crate::cfg::light() { 3 } else { 2 });
        }
        if let Some(f) = GetProcAddress(ux, windows::core::PCSTR(136 as *const u8)) {
            let f: extern "system" fn() = std::mem::transmute(f);
            f();
        }
        let _ = s!("");
    }
}
