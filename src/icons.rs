//! Ikon app bawaan Rusted: digambar vektor (kotak bulat bergradasi + glyph), tanpa file gambar.
//! Dipakai di Dock, launcher, dan sebagai ikon jendela.
use crate::gfx::{rgb, Align, Color, Surface};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, HICON, ICONINFO};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Files,
    Notes,
    Photos,
    Calculator,
    Tweaks,
    Settings,
    System,
    TaskManager,
    Media,
    Control,
    Devices,
    Screenshot,
    Clock,
    Paint,
    Stickies,
    Recorder,
    Camera,
    Services,
    Events,
    Registry,
    Disks,
    Terminal,
    Security,
    Magnifier,
    Keyboard,
    Tasks,
    Info,
    Recovery,
}

pub const ALL: [Kind; 28] = [
    Kind::Files,
    Kind::Notes,
    Kind::Photos,
    Kind::Calculator,
    Kind::Media,
    Kind::System,
    Kind::Control,
    Kind::Devices,
    Kind::Screenshot,
    Kind::Clock,
    Kind::Paint,
    Kind::Stickies,
    Kind::Recorder,
    Kind::Camera,
    Kind::Services,
    Kind::Events,
    Kind::Registry,
    Kind::Disks,
    Kind::Terminal,
    Kind::Security,
    Kind::Magnifier,
    Kind::Keyboard,
    Kind::Tasks,
    Kind::Info,
    Kind::Recovery,
    Kind::TaskManager,
    Kind::Tweaks,
    Kind::Settings,
];

impl Kind {
    pub fn arg(self) -> &'static str {
        match self {
            Kind::Files => "files",
            Kind::Notes => "notes",
            Kind::Photos => "photos",
            Kind::Calculator => "calculator",
            Kind::Tweaks => "tweaks",
            Kind::Settings => "settings",
            Kind::System => "system",
            Kind::TaskManager => "taskmgr",
            Kind::Media => "media",
            Kind::Control => "control",
            Kind::Devices => "devices",
            Kind::Screenshot => "screenshot",
            Kind::Clock => "clock",
            Kind::Paint => "paint",
            Kind::Stickies => "stickies",
            Kind::Recorder => "recorder",
            Kind::Camera => "camera",
            Kind::Services => "services",
            Kind::Events => "events",
            Kind::Registry => "registry",
            Kind::Disks => "disks",
            Kind::Terminal => "terminal",
            Kind::Security => "security",
            Kind::Magnifier => "magnifier",
            Kind::Keyboard => "keyboard",
            Kind::Tasks => "tasks",
            Kind::Info => "sysinfo",
            Kind::Recovery => "recovery",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Kind::Files => "Files",
            Kind::Notes => "Notes",
            Kind::Photos => "Photos",
            Kind::Calculator => "Calculator",
            Kind::Tweaks => "Windows Tweaks",
            Kind::Settings => "Rusted Settings",
            Kind::System => "System Settings",
            Kind::TaskManager => "Task Manager",
            Kind::Media => "Media Player",
            Kind::Control => "Control Panel",
            Kind::Devices => "Device Manager",
            Kind::Screenshot => "Screenshot",
            Kind::Clock => "Clock",
            Kind::Paint => "Paint",
            Kind::Stickies => "Sticky Notes",
            Kind::Recorder => "Sound Recorder",
            Kind::Camera => "Camera",
            Kind::Services => "Services",
            Kind::Events => "Event Viewer",
            Kind::Registry => "Registry Editor",
            Kind::Disks => "Disk Management",
            Kind::Terminal => "Terminal",
            Kind::Security => "Security",
            Kind::Magnifier => "Magnifier",
            Kind::Keyboard => "Keyboard",
            Kind::Tasks => "Task Scheduler",
            Kind::Info => "System Information",
            Kind::Recovery => "System Configuration",
        }
    }
    /// AUMID of this app's windows (so the Dock groups by app instead of by rusted.exe)
    pub fn aumid(self) -> String {
        format!("Rusted.{}", match self {
            Kind::Files => "Files",
            Kind::Notes => "Notes",
            Kind::Photos => "Photos",
            Kind::Calculator => "Calculator",
            Kind::Tweaks => "Tweaks",
            Kind::Settings => "Settings",
            Kind::System => "System",
            Kind::TaskManager => "TaskManager",
            Kind::Media => "Media",
            Kind::Control => "Control",
            Kind::Devices => "Devices",
            Kind::Screenshot => "Screenshot",
            Kind::Clock => "Clock",
            Kind::Paint => "Paint",
            Kind::Stickies => "Stickies",
            Kind::Recorder => "Recorder",
            Kind::Camera => "Camera",
            Kind::Services => "Services",
            Kind::Events => "Events",
            Kind::Registry => "Registry",
            Kind::Disks => "Disks",
            Kind::Terminal => "Terminal",
            Kind::Security => "Security",
            Kind::Magnifier => "Magnifier",
            Kind::Keyboard => "Keyboard",
            Kind::Tasks => "Tasks",
            Kind::Info => "Info",
            Kind::Recovery => "Recovery",
        })
    }
    pub fn from_aumid(id: &str) -> Option<Kind> {
        ALL.into_iter().find(|k| k.aumid().eq_ignore_ascii_case(id))
    }
    pub fn from_arg(a: &str) -> Option<Kind> {
        ALL.into_iter().find(|k| k.arg() == a)
    }
    pub fn from_launch(l: &str) -> Option<Kind> {
        let a = l.strip_prefix("rusted:")?;
        Self::from_arg(a)
    }
    fn colors(self) -> (Color, Color, char) {
        match self {
            Kind::Files => (rgb(0x5ac8fa), rgb(0x0a6cff), '\u{E8B7}'),
            Kind::Notes => (rgb(0xffe27a), rgb(0xffb800), '\u{E70F}'),
            Kind::Photos => (rgb(0xff8ad8), rgb(0x8e5cff), '\u{EB9F}'),
            Kind::Calculator => (rgb(0x5a5a5e), rgb(0x2c2c2e), '\u{E8EF}'),
            Kind::Tweaks => (rgb(0x6ee7a8), rgb(0x16a34a), '\u{E945}'),
            Kind::Settings => (rgb(0xc58bff), rgb(0x6e3bd8), '\u{E790}'),
            Kind::System => (rgb(0xa1a1aa), rgb(0x48484e), '\u{E713}'),
            Kind::TaskManager => (rgb(0x4fd6ec), rgb(0x0b6f9a), '\u{E9D9}'),
            Kind::Media => (rgb(0xff6b8b), rgb(0xd4145a), '\u{EC4F}'),
            Kind::Control => (rgb(0x8f8cff), rgb(0x3b38b8), '\u{E9E9}'),
            Kind::Devices => (rgb(0xffbe5c), rgb(0xe8590c), '\u{E772}'),
            Kind::Screenshot => (rgb(0x8e9bff), rgb(0x4a3fd6), '\u{E7A8}'),
            Kind::Clock => (rgb(0x4a4a4e), rgb(0x17171a), '\u{E823}'),
            Kind::Paint => (rgb(0xff9a5c), rgb(0xe0306b), '\u{E790}'),
            Kind::Stickies => (rgb(0xfff08a), rgb(0xf2c200), '\u{E70B}'),
            Kind::Recorder => (rgb(0xff7b72), rgb(0xc81e2c), '\u{E720}'),
            Kind::Camera => (rgb(0xb4b4bb), rgb(0x5b5b63), '\u{E722}'),
            Kind::Services => (rgb(0x7dd3c7), rgb(0x0f766e), '\u{E912}'),
            Kind::Events => (rgb(0x9ad0ff), rgb(0x2563a8), '\u{E7BC}'),
            Kind::Registry => (rgb(0x7fb0ff), rgb(0x3344c4), '\u{E74C}'),
            Kind::Disks => (rgb(0xa8b3c2), rgb(0x475569), '\u{EDA2}'),
            Kind::Terminal => (rgb(0x4b4b50), rgb(0x0c0c0e), '\u{E756}'),
            Kind::Security => (rgb(0x6ee7a8), rgb(0x0f9d58), '\u{EA18}'),
            Kind::Magnifier => (rgb(0x7cc4ff), rgb(0x1d5fd1), '\u{E8A3}'),
            Kind::Keyboard => (rgb(0xb4b4bb), rgb(0x4a4a52), '\u{E765}'),
            Kind::Tasks => (rgb(0xffc46b), rgb(0xd9730d), '\u{E9D5}'),
            Kind::Info => (rgb(0x7fd0ff), rgb(0x1f6fb8), '\u{E946}'),
            Kind::Recovery => (rgb(0xa8b3c2), rgb(0x3f4b5e), '\u{E90F}'),
        }
    }
}

/// Gambar ikon app di kotak `size`
pub fn draw(s: &mut Surface, k: Kind, x: f32, y: f32, size: f32) {
    let raw = s.raw;
    s.raw = true;
    draw_inner(s, k, x, y, size);
    s.raw = raw;
}

fn draw_inner(s: &mut Surface, k: Kind, x: f32, y: f32, size: f32) {
    let m = size * 0.06;
    let (top, bottom, glyph) = k.colors();
    let (bx, by, bs) = (x + m, y + m, size - m * 2.0);
    s.grad(bx, by, bs, bs, bs * 0.24, top, bottom);
    s.rrect_line(bx + 0.5, by + 0.5, bs - 1.0, bs - 1.0, bs * 0.24, (1.0, 1.0, 1.0, 0.18), 1.0);
    let ink = if matches!(k, Kind::Notes | Kind::Stickies) { rgb(0x3d2c00) } else { rgb(0xffffff) };
    if k == Kind::Calculator {
        // tombol oranye kecil seperti kalkulator macOS
        s.circle(bx + bs * 0.72, by + bs * 0.72, bs * 0.13, rgb(0xff9f0a));
        s.glyph(glyph, bx, by - bs * 0.04, bs * 0.78, bs * 0.8, bs * 0.42, ink);
        return;
    }
    s.glyph(glyph, bx, by, bs, bs, bs * 0.5, ink);
    let _ = Align::C;
}

/// Ikon jendela (HICON) dari gambar vektor
pub fn hicon(k: Kind, px: i32) -> Option<HICON> {
    let mut s = Surface::new(1.0).ok()?;
    s.begin(px, px).ok()?;
    draw(&mut s, k, 0.0, 0.0, px as f32);
    s.finish();
    let mut buf = s.pixels(px, px);
    // ikon Windows memakai alpha biasa, bukan premultiplied
    for p in buf.chunks_exact_mut(4) {
        let a = p[3] as u32;
        if a > 0 && a < 255 {
            for c in &mut p[..3] {
                *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    unsafe {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: px, biHeight: -px, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let color = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        std::ptr::copy_nonoverlapping(buf.as_ptr(), bits as *mut u8, buf.len());
        let mask = CreateBitmap(px, px, 1, 1, None);
        let ii = ICONINFO { fIcon: true.into(), xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
        let icon = CreateIconIndirect(&ii).ok();
        let _ = DeleteObject(color.into());
        let _ = DeleteObject(mask.into());
        icon
    }
}

/// Logo Rusted (ikon exe): kotak gelap dengan bingkai putih seperti di menu bar
pub fn draw_logo(s: &mut Surface, x: f32, y: f32, size: f32) {
    s.raw = true;
    let m = size * 0.06;
    let (bx, by, bs) = (x + m, y + m, size - m * 2.0);
    s.grad(bx, by, bs, bs, bs * 0.24, rgb(0x3a3a3e), rgb(0x0b0b0d));
    s.rrect_line(bx + 0.5, by + 0.5, bs - 1.0, bs - 1.0, bs * 0.24, (1.0, 1.0, 1.0, 0.2), 1.0);
    let c = (bx + bs / 2.0, by + bs / 2.0);
    let f = bs * 0.46;
    s.rrect(c.0 - f / 2.0, c.1 - f / 2.0, f, f, f * 0.3, rgb(0xf5f5f7));
    let g = f * 0.6;
    s.rrect(c.0 - g / 2.0, c.1 - g / 2.0, g, g, g * 0.28, rgb(0x111113));
    s.circle(c.0, c.1, f * 0.14, rgb(0xf5f5f7));
    s.raw = false;
}

/// Simpan ikon .ico (16 sampai 256 px, 32-bit). `kind` None = logo Rusted
pub fn write_ico(kind: Option<Kind>, path: &std::path::Path) -> bool {
    let sizes = [16u32, 24, 32, 48, 64, 256];
    let mut images: Vec<Vec<u8>> = Vec::new();
    for &px in &sizes {
        let Ok(mut s) = Surface::new(1.0) else { return false };
        if s.begin(px as i32, px as i32).is_err() {
            return false;
        }
        match kind {
            Some(k) => draw(&mut s, k, 0.0, 0.0, px as f32),
            None => draw_logo(&mut s, 0.0, 0.0, px as f32),
        }
        s.finish();
        let mut buf = s.pixels(px as i32, px as i32);
        for p in buf.chunks_exact_mut(4) {
            let a = p[3] as u32;
            if a > 0 && a < 255 {
                for c in &mut p[..3] {
                    *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
        // BMP di dalam ICO: header, piksel dari bawah ke atas, lalu mask AND
        let mut img = Vec::new();
        img.extend(40u32.to_le_bytes());
        img.extend((px as i32).to_le_bytes());
        img.extend((px as i32 * 2).to_le_bytes());
        img.extend(1u16.to_le_bytes());
        img.extend(32u16.to_le_bytes());
        img.extend([0u8; 24]);
        for row in (0..px as usize).rev() {
            img.extend_from_slice(&buf[row * px as usize * 4..(row + 1) * px as usize * 4]);
        }
        let mask_row = (px as usize).div_ceil(32) * 4;
        img.extend(vec![0u8; mask_row * px as usize]);
        images.push(img);
    }
    let mut out = Vec::new();
    out.extend(0u16.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend((sizes.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * sizes.len() as u32;
    for (i, &px) in sizes.iter().enumerate() {
        let d = if px >= 256 { 0u8 } else { px as u8 };
        out.extend([d, d, 0, 0]);
        out.extend(1u16.to_le_bytes());
        out.extend(32u16.to_le_bytes());
        out.extend((images[i].len() as u32).to_le_bytes());
        out.extend(offset.to_le_bytes());
        offset += images[i].len() as u32;
    }
    for img in images {
        out.extend(img);
    }
    std::fs::write(path, out).is_ok()
}

/// File ikon app Rusted di %APPDATA%\Rusted\ikon (dibuat kalau belum ada), untuk asosiasi file
pub fn ico_path(kind: Kind) -> String {
    let base = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
    let dir = std::path::Path::new(&base).join("Rusted").join("icons");
    let _ = std::fs::create_dir_all(&dir);
    let p = dir.join(format!("{}.ico", kind.arg()));
    if !p.exists() {
        write_ico(Some(kind), &p);
    }
    p.to_string_lossy().to_string()
}
