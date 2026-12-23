//! Rusted settings: one key=value file at %APPDATA%\Rusted\settings.ini shared by the shell and every app.
//! The Settings app writes it and broadcasts `changed_msg()`; every window reloads and redraws.
//! Hot values (theme, accent, font, corner style) are cached in statics so drawing stays cheap.
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{OnceLock, RwLock};
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, RegisterWindowMessageW, HWND_BROADCAST};

/// Every setting with its default value. The Settings app and all readers use this table.
pub const DEFAULTS: &[(&str, &str)] = &[
    // appearance
    ("theme", "dark"),
    ("accent", "0a84ff"),
    ("font", "Segoe UI Variable Text"),
    ("font_scale", "1.0"),
    ("corners", "1.0"),
    ("anim_speed", "1.0"),
    ("toggle_color", "30d158"),
    // animation
    ("anim_on", "1"),
    ("anim_minimize", "genie"),
    ("anim_desktop", "1"),
    ("anim_zoom", "1"),
    ("anim_start", "1"),
    ("anim_attention", "1"),
    ("anim_poof", "1"),
    ("anim_search", "1"),
    ("anim_panels", "1"),
    ("anim_menus", "1"),
    ("anim_banner", "1"),
    ("anim_overview", "1"),
    ("anim_switcher", "1"),
    ("anim_wallpaper", "1"),
    ("anim_pages", "1"),
    ("anim_controls", "1"),
    ("anim_scroll", "1"),
    // pointer
    ("pointer_style", "windows"),
    ("pointer_size", "1.0"),
    ("pointer_shadow", "1"),
    ("pointer_fill", "0a84ff"),
    ("pointer_line", "ffffff"),
    ("pointer_shake", "1"),
    // menu bar
    ("bar_show", "1"),
    ("bar_height", "30"),
    ("bar_opacity", "0.88"),
    ("bar_style", "solid"),
    ("bar_app_bold", "1"),
    ("bar_show_search", "1"),
    ("bar_show_net", "1"),
    ("bar_show_volume", "1"),
    ("bar_show_battery", "1"),
    ("bar_show_control", "1"),
    ("bar_show_bell", "1"),
    ("bar_show_tray", "1"),
    ("bar_tray_max", "8"),
    ("bar_battery_pct", "1"),
    ("bar_show_date", "1"),
    ("bar_show_weekday", "1"),
    ("bar_24h", "0"),
    ("bar_seconds", "0"),
    ("bar_logo", "rusted"),
    ("bar_app_icon", "1"),
    ("bar_floating", "0"),
    // dock
    ("dock_show", "1"),
    ("dock_size", "50"),
    ("dock_magnify", "1"),
    ("dock_mag_size", "80"),
    ("dock_position", "bottom"),
    ("dock_autohide", "0"),
    ("dock_opacity", "0.80"),
    ("dock_style", "glass"),
    ("dock_radius", "22"),
    ("dock_margin", "7"),
    ("dock_spacing", "7"),
    ("dock_indicators", "1"),
    ("dock_labels", "1"),
    ("dock_running", "1"),
    ("dock_launchpad", "1"),
    ("dock_trash", "1"),
    ("dock_bounce", "1"),
    ("dock_border", "1"),
    ("dock_start_look", "grid"),
    ("dock_taskview", "1"),
    ("dock_desktop", "1"),
    ("dock_uniform", "1"),
    ("dock_outline", "1"),
    ("dock_indicator", "dot"),
    ("dock_endtask", "1"),
    ("dock_calendar", "1"),
    ("dock_hide_max", "0"),
    ("dock_hover_delay", "0"),
    ("dock_close_delay", "450"),
    // launcher
    ("launcher_hotkey", "alt_space"),
    ("launcher_width", "660"),
    ("launcher_rows", "8"),
    ("launcher_position", "0.18"),
    ("launcher_run_row", "1"),
    ("launcher_dim", "0"),
    // desktop
    ("desktop_source", "windows"),
    ("desktop_image", ""),
    ("desktop_color", "1c2333"),
    ("desktop_fit", "fill"),
    // integration
    ("hide_taskbar", "1"),
    ("vane_compat", "1"),
    ("win_key_launcher", "1"),
    ("autostart", "1"),
    ("app_switcher", "1"),
    ("volume_hud", "1"),
    ("brightness_hud", "1"),
    ("notify_banner", "1"),
    ("windows_panels", "1"),
    ("update_mode", "auto"),
    ("update_every", "day"),
    ("update_banner", "1"),
    ("task_view", "1"),
    ("clipboard_history", "1"),
    ("emoji_panel", "1"),
    ("desktop_replace", "1"),
    ("desktop_icons", "1"),
    ("redirect_screenshot", "1"),
    ("redirect_paint", "1"),
    ("redirect_clock", "1"),
    ("redirect_stickies", "1"),
    ("redirect_recorder", "1"),
    ("redirect_camera", "1"),
    ("redirect_tools", "1"),
    ("redirect_terminal", "1"),
    ("redirect_explorer", "1"),
    ("redirect_notepad", "1"),
    ("redirect_calculator", "1"),
    ("redirect_photos", "1"),
    ("redirect_settings", "1"),
    ("redirect_media", "1"),
    ("redirect_control", "1"),
    ("redirect_taskmgr", "1"),
    ("redirect_devices", "1"),
    ("redirect_security", "1"),
    ("redirect_access", "1"),
    // screen clock: minutes without use, 0 = never
    ("saver_after", "0"),
    ("saver_style", "wallpaper"),
    ("saver_lock", "1"),
    ("magnifier_zoom", "2.0"),
    // files
    ("files_view", "list"),
    ("files_hidden", "0"),
    ("files_extensions", "1"),
    ("files_folders_first", "1"),
    ("files_start", "home"),
    ("files_sidebar", "1"),
    ("files_row", "32"),
    ("files_preview_images", "1"),
    ("files_confirm_delete", "0"),
    // notes
    ("notes_font", "Cascadia Mono"),
    ("notes_size", "11"),
    ("notes_wrap", "1"),
    ("notes_status", "1"),
    // photos
    ("photos_bg", "black"),
    ("photos_loop", "1"),
    ("photos_smooth", "1"),
    // calculator
    ("calc_format", "en"),
    ("calc_ontop", "0"),
];

fn store() -> &'static RwLock<BTreeMap<String, String>> {
    static S: OnceLock<RwLock<BTreeMap<String, String>>> = OnceLock::new();
    S.get_or_init(|| {
        let m = read_file();
        RwLock::new(m)
    })
}

pub fn dir() -> std::path::PathBuf {
    let base = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
    std::path::Path::new(&base).join("Rusted")
}

fn path() -> std::path::PathBuf {
    dir().join("settings.ini")
}

fn parse(s: &str) -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    for line in s.lines() {
        if let Some((k, v)) = line.split_once('=') {
            if !k.trim_start().starts_with('#') {
                m.insert(k.trim().to_string(), v.trim().to_string());
            }
        }
    }
    m
}

fn backup() -> std::path::PathBuf {
    dir().join("settings.bak")
}

/// Read the settings. `None` = the file exists but cannot be read right now (busy, not ready at sign-in):
/// callers must keep what they have instead of treating it as "all defaults".
fn try_read() -> Option<BTreeMap<String, String>> {
    for i in 0..12 {
        match std::fs::read_to_string(path()) {
            // the file is written with a comment on the first line: an empty file is a damaged one
            Ok(s) if s.trim().is_empty() => break,
            Ok(s) => return Some(parse(&s)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(20 + i * 15)),
        }
    }
    match std::fs::read_to_string(backup()) {
        Ok(s) if !s.trim().is_empty() => Some(parse(&s)),
        _ if path().metadata().map(|m| m.len() > 0).unwrap_or(false) => None,
        _ => Some(BTreeMap::new()),
    }
}

fn read_file() -> BTreeMap<String, String> {
    try_read().unwrap_or_default()
}

/// Several Rusted programs share the file: one change at a time
struct Lock(windows::Win32::Foundation::HANDLE);

impl Lock {
    fn take() -> Lock {
        use windows::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};
        unsafe {
            let h = CreateMutexW(None, false, w!("Local\\Rusted.SettingsFile")).unwrap_or_default();
            WaitForSingleObject(h, 1500);
            Lock(h)
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::System::Threading::ReleaseMutex(self.0);
            let _ = windows::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

pub fn default(key: &str) -> &'static str {
    DEFAULTS.iter().find(|(k, _)| *k == key).map(|d| d.1).unwrap_or("")
}

pub fn s(key: &str) -> String {
    store().read().unwrap().get(key).cloned().unwrap_or_else(|| default(key).to_string())
}

pub fn b(key: &str) -> bool {
    matches!(s(key).as_str(), "1" | "true" | "yes" | "on")
}

pub fn f(key: &str) -> f32 {
    s(key).parse().unwrap_or_else(|_| default(key).parse().unwrap_or(0.0))
}

pub fn hex(key: &str) -> u32 {
    u32::from_str_radix(s(key).trim_start_matches('#'), 16).unwrap_or_else(|_| u32::from_str_radix(default(key), 16).unwrap_or(0))
}

/// Change one value and save the file (does not notify; call `notify` after a batch)
pub fn set(key: &str, val: &str) {
    {
        let _lock = Lock::take();
        // start from the file, not from memory: another Rusted app may have changed other settings
        let fresh = try_read();
        let can_save = fresh.is_some();
        let mut m = store().write().unwrap();
        if let Some(f) = fresh {
            *m = f;
        }
        if val == default(key) {
            m.remove(key);
        } else {
            m.insert(key.to_string(), val.to_string());
        }
        if can_save {
            save(&m);
        }
    }
    apply();
}

pub fn reset_all() {
    {
        let _lock = Lock::take();
        let mut m = store().write().unwrap();
        m.clear();
        save(&m);
    }
    apply();
}

fn save(m: &BTreeMap<String, String>) {
    let mut out = String::from("# Rusted settings. Edit with Rusted Settings.\n");
    for (k, v) in m.iter() {
        out.push_str(&format!("{k}={v}\n"));
    }
    let _ = std::fs::create_dir_all(dir());
    let tmp = path().with_extension("tmp");
    if !(std::fs::write(&tmp, &out).is_ok() && std::fs::rename(&tmp, path()).is_ok()) {
        let _ = std::fs::remove_file(&tmp);
        let _ = std::fs::write(path(), &out);
    }
    let _ = std::fs::write(backup(), &out);
}

/// Read the file again (after another process changed it)
pub fn reload() {
    if let Some(m) = try_read() {
        *store().write().unwrap() = m;
    }
    apply();
}

/// Window message broadcast after settings change
pub fn changed_msg() -> u32 {
    static M: OnceLock<u32> = OnceLock::new();
    *M.get_or_init(|| unsafe { RegisterWindowMessageW(w!("Rusted.SettingsChanged")) })
}

/// Tell every Rusted window to reload settings
pub fn notify() {
    unsafe {
        let _ = PostMessageW(Some(HWND_BROADCAST), changed_msg(), WPARAM(0), LPARAM(0));
    }
    let _ = HWND::default();
}

// ---------- cached values for drawing ----------

pub static THEME: AtomicU32 = AtomicU32::new(0);
pub static ACCENT: AtomicU32 = AtomicU32::new(0x0a84ff);
pub static TOGGLE: AtomicU32 = AtomicU32::new(0x30d158);
static CORNERS: AtomicU32 = AtomicU32::new(0x3f800000);
static FONT_SCALE: AtomicU32 = AtomicU32::new(0x3f800000);
static ANIM: AtomicU32 = AtomicU32::new(0x3f800000);
/// Bumped on every change so text formats are rebuilt
pub static GEN: AtomicU32 = AtomicU32::new(1);

fn font_store() -> &'static RwLock<String> {
    static F: OnceLock<RwLock<String>> = OnceLock::new();
    F.get_or_init(|| RwLock::new(default("font").to_string()))
}

pub const DARK: u32 = 0;
pub const LIGHT: u32 = 1;
pub const MIDNIGHT: u32 = 2;
pub const GRAPHITE: u32 = 3;

/// Copy the settings used while drawing into fast statics
pub fn apply() {
    let t = match s("theme").as_str() {
        "light" => LIGHT,
        "midnight" => MIDNIGHT,
        "graphite" => GRAPHITE,
        "system" => {
            if system_light() {
                LIGHT
            } else {
                DARK
            }
        }
        _ => DARK,
    };
    THEME.store(t, Ordering::Relaxed);
    ACCENT.store(hex("accent"), Ordering::Relaxed);
    TOGGLE.store(hex("toggle_color"), Ordering::Relaxed);
    CORNERS.store(f("corners").clamp(0.0, 2.0).to_bits(), Ordering::Relaxed);
    FONT_SCALE.store(f("font_scale").clamp(0.8, 1.3).to_bits(), Ordering::Relaxed);
    ANIM.store(if b("anim_on") { f("anim_speed").clamp(0.0, 3.0) } else { 0.0 }.to_bits(), Ordering::Relaxed);
    *font_store().write().unwrap() = s("font");
    GEN.fetch_add(1, Ordering::Relaxed);
}

pub fn init() {
    let _ = store();
    apply();
}

pub fn theme() -> u32 {
    THEME.load(Ordering::Relaxed)
}
pub fn light() -> bool {
    theme() == LIGHT
}
pub fn corners() -> f32 {
    f32::from_bits(CORNERS.load(Ordering::Relaxed))
}
pub fn font_scale() -> f32 {
    f32::from_bits(FONT_SCALE.load(Ordering::Relaxed))
}
/// Animation speed factor: 0 = no animation, 1 = normal, 2 = twice as fast
pub fn anim_speed() -> f32 {
    f32::from_bits(ANIM.load(Ordering::Relaxed))
}
/// One animation is switched on (and animations are on at all)
pub fn anim(key: &str) -> bool {
    anim_speed() > 0.01 && b(key)
}
/// `dur` for an animation with its own switch
pub fn dur_of(key: &str, secs: f32) -> f32 {
    if b(key) { dur(secs) } else { 0.0 }
}
/// Scale an animation duration in seconds (0 when animations are off)
pub fn dur(secs: f32) -> f32 {
    let k = anim_speed();
    if k <= 0.01 {
        0.0
    } else {
        secs / k
    }
}
pub fn font() -> String {
    font_store().read().unwrap().clone()
}

/// Windows "app mode" is light
pub fn system_light() -> bool {
    crate::reg::dword(crate::reg::Root::Cu, "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize", "AppsUseLightTheme") == Some(1)
}

/// Window caption color for app windows (COLORREF 0x00BBGGRR)
pub fn caption_color() -> u32 {
    let c = crate::gfx::themed(crate::gfx::rgb(0x1e1e1f));
    let (r, g, b) = ((c.0 * 255.0) as u32, (c.1 * 255.0) as u32, (c.2 * 255.0) as u32);
    (b << 16) | (g << 8) | r
}
