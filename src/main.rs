//! Rusted: a lightweight macOS-style desktop for Windows (menu bar, Dock, search, desktop) plus its own apps.
//!
//! Modes:
//! - Explorer running: overlay mode. The menu bar and Dock run on top of Explorer; the Windows taskbar is hidden.
//! - `rusted --shell`: Explorer is closed cleanly and Rusted is the shell until "Return to Explorer" is chosen.
//! - `rusted --install-shell` / `--remove-shell`: make Rusted this account's shell at sign-in, or go back to Explorer.
//!
//! Emergency: Ctrl+Alt+Shift+E closes Rusted and starts Explorer again.
#![windows_subsystem = "windows"]

mod alarms;
mod appkit;
mod archive;
mod apps;
mod bar;
mod berkas;
mod catatan;
mod cfg;
mod clip;
mod ctx;
mod desktop;
mod dock;
mod emoji;
mod fileops;
mod foto;
mod gfx;
mod icons;
mod integrate;
mod kalk;
mod launcher;
mod notify;
mod overview;
mod palette;
mod panel;
mod tray;
mod popup;
mod preview;
mod switcher;
mod shot;
mod clock;
mod paint;
mod stickies;
mod recorder;
mod camera;
mod services;
mod events;
mod registry;
mod disks;
mod terminal;
mod wlan;
mod menu;
mod rapikan;
mod reg;
mod saver;
mod settings;
mod control;
mod devices;
mod media;
mod system;
mod sysart;
mod taskmgr;
mod tools;
mod ui;
mod genie;
mod gpu;
mod guard;
mod keyboard;
mod magnify;
mod more;
mod pointer;
mod startup;
mod sys;
mod trash;
mod update;
mod wins;
mod winui;

use bar::Bar;
use desktop::Desktop;
use dock::Dock;
use launcher::Launcher;
use notify::Banner;
use overview::Overview;
use palette::Palette;
use panel::{Hud, Page, Panel};
use switcher::Switcher;
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread::LocalKey;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

thread_local! {
    static BAR: RefCell<Option<Bar>> = const { RefCell::new(None) };
    static DOCK: RefCell<Option<Dock>> = const { RefCell::new(None) };
    static LAUNCHER: RefCell<Option<Launcher>> = const { RefCell::new(None) };
    static DESKTOP: RefCell<Option<Desktop>> = const { RefCell::new(None) };
    static PANEL: RefCell<Option<Panel>> = const { RefCell::new(None) };
    static HUD: RefCell<Option<Hud>> = const { RefCell::new(None) };
    static SWITCHER: RefCell<Option<Switcher>> = const { RefCell::new(None) };
    static BANNER: RefCell<Option<Banner>> = const { RefCell::new(None) };
    static OVERVIEW: RefCell<Option<Overview>> = const { RefCell::new(None) };
    static PALETTE: RefCell<Option<Palette>> = const { RefCell::new(None) };
}

/// Pakai state jendela kalau sedang tidak dipakai (menu dan dialog modal bisa memanggil wndproc lagi)
fn with<T: 'static, R>(cell: &'static LocalKey<RefCell<Option<T>>>, f: impl FnOnce(&mut T) -> R) -> Option<R> {
    cell.with(|c| c.try_borrow_mut().ok().and_then(|mut o| o.as_mut().map(f)))
}

const HK_LAUNCHER: i32 = 1;
const HK_EMERGENCY: i32 = 2;
const T_CLOCK: usize = 1;
const T_STATUS: usize = 2;
const T_WINS: usize = 3;
const T_ICON: usize = 4;
const T_REFRESH: usize = 5;
const T_AUTOHIDE: usize = 6;
const T_SETTINGS: usize = 7;
const T_TRAY: usize = 8;
const T_PANEL: usize = 9;
const T_FOCUS: usize = 10;
static FOCUS_TRIES: AtomicU32 = AtomicU32::new(0);
/// Panel to open in place of a Windows one (winui::Ui + 1)
static PANEL_NEXT: AtomicU32 = AtomicU32::new(0);

/// Settings read by the keyboard hook (it must not take locks)
static WIN_LAUNCHER: AtomicBool = AtomicBool::new(true);
static REDIRECT_TASKMGR: AtomicBool = AtomicBool::new(true);
static REDIRECT_SETTINGS: AtomicBool = AtomicBool::new(true);
static WIN_E: AtomicBool = AtomicBool::new(true);
/// Win+Plus and Win+Ctrl+O open Rusted's tools
static ACCESS_KEYS: AtomicBool = AtomicBool::new(true);
static REDIRECT_APPS: AtomicBool = AtomicBool::new(true);
static SWITCH: AtomicBool = AtomicBool::new(true);
static VOLUME_KEYS: AtomicBool = AtomicBool::new(true);
static TASK_VIEW: AtomicBool = AtomicBool::new(true);
static CLIP_KEY: AtomicBool = AtomicBool::new(true);
static EMOJI_KEY: AtomicBool = AtomicBool::new(true);
static SHOT_KEY: AtomicBool = AtomicBool::new(true);
static PRINT_KEY: AtomicBool = AtomicBool::new(true);
/// Tick count of the last brightness change, to take the Windows display away
static BRIGHT_AT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// Alt+Tab is being held
static SWITCHING: AtomicBool = AtomicBool::new(false);
static TASKBAR_HIDDEN: AtomicBool = AtomicBool::new(false);
static HOTKEY: AtomicU32 = AtomicU32::new(0);

static REFRESH_PENDING: AtomicBool = AtomicBool::new(false);

macro_rules! proc_for {
    ($name:ident, $cell:ident) => {
        unsafe extern "system" fn $name(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            // jendela Rusted tidak ditutup satu per satu: permintaan tutup diteruskan ke jendela pesan
            if m == WM_CLOSE {
                ctx::post(ctx::msg_hwnd(), WM_CLOSE);
                return LRESULT(0);
            }
            if let Some(Some(r)) = with(&$cell, |s| s.handle(m, w, l)) {
                return r;
            }
            DefWindowProcW(h, m, w, l)
        }
    };
}
proc_for!(bar_proc, BAR);
proc_for!(dock_proc, DOCK);
proc_for!(launcher_proc, LAUNCHER);
proc_for!(desktop_proc, DESKTOP);
proc_for!(panel_proc, PANEL);
proc_for!(hud_proc, HUD);
proc_for!(switcher_proc, SWITCHER);
proc_for!(banner_proc, BANNER);
proc_for!(overview_proc, OVERVIEW);
proc_for!(palette_proc, PALETTE);

fn redraw_icons() {
    with(&BAR, |b| b.render());
    with(&DOCK, |d| d.render());
    with(&LAUNCHER, |l| l.apps_changed());
    with(&SWITCHER, |s| s.render());
    with(&BANNER, |s| s.render());
    with(&DESKTOP, |d| d.redraw());
    with(&OVERVIEW, |s| s.icons_changed());
}

/// Open a panel of the menu bar (toggles when it is already open)
fn open_panel(page: Page, x: i32) {
    let y = with(&BAR, |b| b.bottom()).unwrap_or(0);
    with(&PANEL, |p| p.toggle(page, x, y));
    mark_panel();
}

fn mark_panel() {
    let p = with(&PANEL, |p| p.page()).flatten();
    with(&BAR, |b| b.mark(p));
}

fn refresh_all() {
    let fg = unsafe { GetForegroundWindow() };
    let fs = wins::fullscreen(fg);
    with(&BAR, |b| {
        b.set_hidden(fs);
        b.foreground();
    });
    with(&DOCK, |d| {
        d.set_hidden(fs);
        d.refresh(false);
    });
}

unsafe extern "system" fn msg_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match m {
        ctx::WM_TICK => {
            ctx::timed_frame();
            let a = ctx::timed("dock", || with(&DOCK, |d| d.tick()).unwrap_or(false));
            let b = ctx::timed("search", || with(&LAUNCHER, |l| l.tick()).unwrap_or(false));
            let c = ctx::timed("panel", || with(&PANEL, |p| p.tick()).unwrap_or(false));
            let d = ctx::timed("hud", || with(&HUD, |h| h.tick()).unwrap_or(false));
            let e = ctx::timed("banner", || with(&BANNER, |h| h.tick()).unwrap_or(false));
            let f = ctx::timed("overview", || with(&OVERVIEW, |h| h.tick()).unwrap_or(false));
            let g = ctx::timed("palette", || with(&PALETTE, |h| h.tick()).unwrap_or(false));
            let i = ctx::timed("switcher", || with(&SWITCHER, |h| h.tick()).unwrap_or(false));
            let j = ctx::timed("bar", || with(&BAR, |h| h.tick()).unwrap_or(false));
            let k = ctx::timed("desktop", || with(&DESKTOP, |h| h.tick()).unwrap_or(false));
            mark_panel();
            let l = ctx::timed("genie", genie::tick);
            let n = ctx::timed("pointer", pointer::tick);
            ctx::tick_done(a || b || c || d || e || f || g || i || j || k || l || n);
            LRESULT(0)
        }
        WM_INPUT => {
            pointer::input(lp);
            DefWindowProcW(h, m, wp, lp)
        }
        genie::WM_MINIMIZE => {
            wins::minimize(HWND(wp.0 as _));
            LRESULT(0)
        }
        m if m == shell_hook() => {
            // HSHELL_FLASH: a program asks for attention
            if wp.0 == 0x8006 {
                with(&DOCK, |d| d.attention(HWND(lp.0 as _)));
            }
            LRESULT(0)
        }
        panel::WM_PANEL => {
            with(&PANEL, |p| p.data_ready());
            LRESULT(0)
        }
        panel::WM_VOLKEY => {
            match wp.0 {
                0 => sys::toggle_mute(),
                1 => sys::change_volume(0.02),
                _ => sys::change_volume(-0.02),
            }
            with(&BAR, |b| b.status());
            // an open panel already shows the volume
            if with(&PANEL, |p| p.page()).flatten().map(|p| matches!(p, Page::Sound | Page::Control)).unwrap_or(false) {
                with(&PANEL, |p| p.refresh_volume());
            } else {
                with(&HUD, |h| h.show());
            }
            LRESULT(0)
        }
        bar::WM_OPEN_PANEL => {
            let page = match wp.0 {
                x if x == Page::Wifi as usize => Page::Wifi,
                x if x == Page::Sound as usize => Page::Sound,
                x if x == Page::Battery as usize => Page::Battery,
                x if x == Page::Calendar as usize => Page::Calendar,
                x if x == Page::Notes as usize => Page::Notes,
                x if x == Page::Snap as usize => Page::Snap,
                _ => Page::Control,
            };
            open_panel(page, lp.0 as i32);
            LRESULT(0)
        }
        switcher::WM_SWITCH => {
            with(&SWITCHER, |s| match wp.0 {
                1 => s.step(false),
                2 => s.step(true),
                3 => s.finish(true),
                _ => s.finish(false),
            });
            LRESULT(0)
        }
        tray::WM_TRAY => {
            // several icons are often added together
            SetTimer(Some(h), T_TRAY, 60, None);
            LRESULT(0)
        }
        notify::WM_NOTE => {
            if wp.0 == 1 {
                with(&BANNER, |b| b.fresh());
            }
            with(&PANEL, |p| p.data_ready());
            with(&BAR, |b| b.render());
            LRESULT(0)
        }
        WM_CLIPBOARDUPDATE => {
            with(&PALETTE, |p| p.copied());
            LRESULT(0)
        }
        WM_POWERBROADCAST => {
            if wp.0 as u32 == PBT_POWERSETTINGCHANGE && lp.0 != 0 {
                let s = &*(lp.0 as *const windows::Win32::System::Power::POWERBROADCAST_SETTING);
                if s.PowerSetting == BRIGHTNESS {
                    brightness(s.Data[0]);
                }
            } else if wp.0 as u32 == PBT_APMPOWERSTATUSCHANGE {
                POWER_AT.store(ticks(), Ordering::Relaxed);
                with(&BAR, |b| b.status());
            }
            LRESULT(1)
        }
        WM_SHORTCUT => {
            match wp.0 {
                6 => {
                    with(&BAR, |b| b.panel_key(Page::Notes));
                }
                7 => {
                    let mid = ctx::screen().0;
                    open_panel(Page::Snap, (mid.left + mid.right) / 2);
                }
                10 => {
                    std::thread::spawn(|| sys::power(sys::Power::Sleep));
                }
                11 => {
                    if bar::confirm("Are you sure you want to restart your computer now?") {
                        sys::power(sys::Power::Restart);
                    }
                }
                12 => {
                    if bar::confirm("Are you sure you want to shut down your computer now?") {
                        sys::power(sys::Power::Shutdown);
                    }
                }
                20 => {
                    with(&OVERVIEW, |o| o.toggle());
                }
                21 => {
                    with(&PALETTE, |o| o.toggle(0));
                }
                22 => {
                    with(&PALETTE, |o| o.toggle(1));
                }
                23 => ctx::open("rusted:screenshot"),
                24 => {
                    with(&DOCK, |d| d.show_desktop());
                }
                25 => {
                    with(&LAUNCHER, |l| l.toggle_run());
                }
                26..=28 => {
                    // Magnifier: larger, smaller, close
                    let by = [1isize, -1, 0][wp.0 - 26];
                    match FindWindowW(w!("RustedAppmagnifier"), None) {
                        Ok(m) => {
                            let _ = PostMessageW(Some(m), magnify::WM_ZOOM, WPARAM(by as usize), LPARAM(0));
                        }
                        _ if by == 1 => ctx::open("rusted:magnifier"),
                        _ => {}
                    }
                }
                29 => ctx::open("rusted:keyboard"),
                1 => ctx::open("rusted:system"),
                2 => {
                    with(&BAR, |b| b.panel_key(Page::Control));
                }
                3 => {
                    with(&BAR, |b| b.panel_key(Page::Calendar));
                }
                4 => {
                    with(&BAR, |b| b.system_menu());
                }
                _ => ctx::open("rusted:taskmgr"),
            }
            LRESULT(0)
        }
        ctx::WM_REFRESH => {
            REFRESH_PENDING.store(false, Ordering::Release);
            SetTimer(Some(h), T_REFRESH, 40, None);
            LRESULT(0)
        }
        ctx::WM_ICON => {
            SetTimer(Some(h), T_ICON, 50, None);
            LRESULT(0)
        }
        ctx::WM_APPS => {
            with(&DOCK, |d| d.apps_ready());
            with(&LAUNCHER, |l| l.apps_changed());
            LRESULT(0)
        }
        ctx::WM_TOGGLE_LAUNCHER => {
            with(&LAUNCHER, |l| l.toggle());
            LRESULT(0)
        }
        m if m == bridge() => {
            // from a Rusted app: 1 = show its banner, otherwise the alarms changed
            if wp.0 == 1 {
                alarms::show_banner();
            } else {
                alarms::poll();
            }
            LRESULT(0)
        }
        update::WM_UPDATE => {
            // the installer starts the new version, so Explorer is not brought back in shell mode
            if update::begin(wp.0 == 1) {
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        ctx::WM_EMERGENCY => {
            back_to_explorer();
            LRESULT(0)
        }
        integrate::WM_RECHECK_PHOTO => {
            integrate::photos_try(HWND(wp.0 as _), lp.0 as u32);
            LRESULT(0)
        }
        integrate::WM_RECHECK => {
            integrate::check_window_try(HWND(wp.0 as _), lp.0 as u32);
            LRESULT(0)
        }
        ctx::WM_WIN_E => {
            ctx::open("rusted:files");
            LRESULT(0)
        }
        m if m == cfg::changed_msg() => {
            // several changes in a row (a slider being dragged): apply once
            SetTimer(Some(h), T_SETTINGS, 30, None);
            LRESULT(0)
        }
        WM_HOTKEY => {
            match wp.0 as i32 {
                HK_LAUNCHER => {
                    with(&LAUNCHER, |l| l.toggle());
                }
                HK_EMERGENCY => back_to_explorer(),
                _ => {}
            }
            LRESULT(0)
        }
        WM_TIMER => {
            match wp.0 {
                T_CLOCK => {
                    with(&BAR, |b| b.clock_tick());
                    alarms::poll();
                }
                T_STATUS => {
                    with(&BAR, |b| b.status());
                    saver::check();
                }
                T_WINS => {
                    refresh_all();
                    genie::note(GetForegroundWindow());
                    tray::front();
                    winui::sweep();
                    let ours = with(&LAUNCHER, |l| l.is_open()).unwrap_or(false) || with(&PANEL, |p| p.page()).flatten().is_some();
                    if !ours && PANEL_NEXT.load(Ordering::Relaxed) == 0 && winui::stuck() {
                        if let Some(w) = wins::maximized() {
                            wins::activate(w);
                        }
                    }
                    with(&BAR, |b| b.tray_changed_if_gone());
                    with(&DESKTOP, |d| d.poll());
                    if TASKBAR_HIDDEN.load(Ordering::Relaxed) {
                        integrate::hide_taskbar();
                    }
                }
                T_ICON => {
                    let _ = KillTimer(Some(h), T_ICON);
                    redraw_icons();
                }
                T_TRAY => {
                    let _ = KillTimer(Some(h), T_TRAY);
                    with(&BAR, |b| b.tray_changed());
                }
                T_PANEL => {
                    let _ = KillTimer(Some(h), T_PANEL);
                    use winui::Ui::*;
                    if let Some(u) = [Banner, Search, Control, Notes, Widgets].get((PANEL_NEXT.swap(0, Ordering::Relaxed) as usize).wrapping_sub(1)) {
                        replace_panel(*u);
                        FOCUS_TRIES.store(14, Ordering::Relaxed);
                        SetTimer(Some(h), T_FOCUS, 90, None);
                    }
                }
                T_FOCUS => {
                    // the closing Windows panel can take the keyboard back
                    let to = if with(&LAUNCHER, |l| l.is_open()).unwrap_or(false) { Some(ctx::hwnd(&ctx::LAUNCHER)) } else { with(&PANEL, |p| p.page().map(|_| p.hwnd())).flatten() };
                    let n = FOCUS_TRIES.load(Ordering::Relaxed);
                    match to {
                        Some(to) if n > 0 => {
                            FOCUS_TRIES.store(n - 1, Ordering::Relaxed);
                            if GetForegroundWindow() == to {
                                let _ = KillTimer(Some(h), T_FOCUS);
                            } else if !winui::stuck() {
                                wins::activate(to);
                            }
                        }
                        _ => {
                            let _ = KillTimer(Some(h), T_FOCUS);
                        }
                    }
                }
                T_REFRESH => {
                    let _ = KillTimer(Some(h), T_REFRESH);
                    refresh_all();
                }
                T_AUTOHIDE => {
                    with(&DOCK, |d| d.autohide_poll());
                }
                T_SETTINGS => {
                    let _ = KillTimer(Some(h), T_SETTINGS);
                    settings_changed();
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_DISPLAYCHANGE | WM_DPICHANGED => {
            with(&BAR, |b| b.screen_changed());
            with(&DOCK, |d| d.screen_changed());
            with(&DESKTOP, |d| {
                d.load();
                d.place();
            });
            apply_work_area();
            LRESULT(0)
        }
        m if m == taskbar_created() && tray::own_announcement() => LRESULT(0),
        m if m == taskbar_created() => {
            // Explorer restarted: reserve the space for the bar again and hide its new taskbar
            with(&BAR, |b| b.explorer_restarted());
            if TASKBAR_HIDDEN.load(Ordering::Relaxed) {
                integrate::hide_taskbar();
            }
            LRESULT(0)
        }
        // taskkill tanpa /f: keluar dengan rapi (appbar dilepas)
        WM_SETTINGCHANGE => {
            // new pointers were chosen in Windows: put the ones from Rusted back on top
            if wp.0 as u32 == SPI_SETCURSORS.0 {
                pointer::apply(true);
            }
            // Windows switched light/dark: follow it when the theme is "Match Windows"
            if cfg::s("theme") == "system" {
                cfg::apply();
                SetTimer(Some(h), T_SETTINGS, 30, None);
            }
            DefWindowProcW(h, m, wp, lp)
        }
        WM_CLOSE => {
            if ctx::shell() {
                back_to_explorer();
            } else {
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(h, m, wp, lp),
    }
}

/// Keyboard shortcuts that open Rusted's own version of a Windows panel or app
const WM_SHORTCUT: u32 = WM_APP + 16;

/// GUID_VIDEO_CURRENT_MONITOR_BRIGHTNESS
const BRIGHTNESS: windows::core::GUID = windows::core::GUID::from_u128(0x8ffee2c6_2d01_46be_adb9_398addc5b4ff);
static POWER_AT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn ticks() -> u64 {
    unsafe { windows::Win32::System::SystemInformation::GetTickCount64() }
}

/// The screen brightness changed (keys, or anything else)
fn brightness(v: u8) {
    static FIRST: AtomicBool = AtomicBool::new(true);
    // the first report is only the current value; plugging the charger in or out also changes it
    static LAST: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(255);
    let same = LAST.swap(v, Ordering::Relaxed) == v;
    if FIRST.swap(false, Ordering::Relaxed) || same || !cfg::b("brightness_hud") || ticks() - POWER_AT.load(Ordering::Relaxed) < 3000 {
        return;
    }
    if with(&PANEL, |p| p.page()).flatten() == Some(Page::Control) {
        return;
    }
    BRIGHT_AT.store(ticks(), Ordering::Relaxed);
    let mut after = None;
    while let Ok(h) = unsafe { FindWindowExW(None, after, w!("XamlExplorerHostIslandWindow"), PCWSTR::null()) } {
        windows_flyout(h);
        after = Some(h);
    }
    with(&HUD, |h| h.show_bright(v as f32 / 100.0));
}

/// The Windows brightness display is an untitled window of Explorer
fn windows_flyout(h: HWND) {
    if ticks() - BRIGHT_AT.load(Ordering::Relaxed) < 900 && unsafe { IsWindowVisible(h) }.as_bool() && wins::title_of(h).is_empty() {
        unsafe {
            let _ = ShowWindow(h, SW_HIDE);
        }
    }
}

/// Message from a Rusted app: look at the alarms file again
pub fn bridge() -> u32 {
    static M: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *M.get_or_init(|| unsafe { RegisterWindowMessageW(w!("Rusted.Alarms")) })
}

fn shell_hook() -> u32 {
    static M: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *M.get_or_init(|| unsafe { RegisterWindowMessageW(w!("SHELLHOOK")) })
}

fn taskbar_created() -> u32 {
    static M: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *M.get_or_init(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) })
}

/// Read the settings again and update every part of the shell
fn settings_changed() {
    cfg::reload();
    menu::dark();
    apply_options();
    with(&BAR, |b| b.settings_changed());
    with(&DOCK, |d| d.settings_changed());
    with(&LAUNCHER, |l| l.settings_changed());
    with(&DESKTOP, |d| {
        d.load();
        d.place();
        d.settings_changed();
    });
    apply_work_area();
}

/// Options that live in main: hotkeys, keyboard hook, taskbar, Vane, redirects
fn apply_options() {
    genie::apply();
    pointer::apply(false);
    let msg = ctx::msg_hwnd();
    WIN_LAUNCHER.store(cfg::b("win_key_launcher"), Ordering::Relaxed);
    WIN_E.store(cfg::b("redirect_explorer") || ctx::shell(), Ordering::Relaxed);
    REDIRECT_APPS.store(["notepad", "calculator", "photos", "explorer", "settings", "media", "control", "taskmgr", "devices", "screenshot", "paint", "clock", "stickies", "recorder", "camera", "tools", "security"].iter().any(|k| cfg::b(&format!("redirect_{k}"))), Ordering::Relaxed);
    ACCESS_KEYS.store(cfg::b("redirect_access"), Ordering::Relaxed);
    SWITCH.store(cfg::b("app_switcher"), Ordering::Relaxed);
    VOLUME_KEYS.store(cfg::b("volume_hud"), Ordering::Relaxed);
    TASK_VIEW.store(cfg::b("task_view"), Ordering::Relaxed);
    CLIP_KEY.store(cfg::b("clipboard_history"), Ordering::Relaxed);
    EMOJI_KEY.store(cfg::b("emoji_panel"), Ordering::Relaxed);
    SHOT_KEY.store(cfg::b("redirect_screenshot"), Ordering::Relaxed);
    notify::enable(cfg::b("notify_banner"));
    winui::apply(ctx::shell());
    // the Print Screen key, unless its Windows shortcut was turned off
    PRINT_KEY.store(cfg::b("redirect_screenshot") && reg::dword(reg::Root::Cu, "Control Panel\\Keyboard", "PrintScreenKeyForSnippingEnabled") != Some(0), Ordering::Relaxed);
    if cfg::b("bar_show_tray") && cfg::b("bar_show") {
        tray::start();
    } else {
        tray::stop();
    }
    apply_desktop();
    REDIRECT_TASKMGR.store(cfg::b("redirect_taskmgr"), Ordering::Relaxed);
    REDIRECT_SETTINGS.store(cfg::b("redirect_settings"), Ordering::Relaxed);
    let hk = match cfg::s("launcher_hotkey").as_str() {
        "ctrl_space" => 2,
        "alt_s" => 3,
        "none" => 0,
        _ => 1,
    };
    if HOTKEY.swap(hk, Ordering::Relaxed) != hk || hk == 0 {
        unsafe {
            let _ = UnregisterHotKey(Some(msg), HK_LAUNCHER);
            let _ = match hk {
                1 => RegisterHotKey(Some(msg), HK_LAUNCHER, MOD_ALT | MOD_NOREPEAT, VK_SPACE.0 as u32),
                2 => RegisterHotKey(Some(msg), HK_LAUNCHER, MOD_CONTROL | MOD_NOREPEAT, VK_SPACE.0 as u32),
                3 => RegisterHotKey(Some(msg), HK_LAUNCHER, MOD_ALT | MOD_NOREPEAT, VK_S.0 as u32),
                _ => Ok(()),
            };
        }
    }
    // keyboard hook: Win key and Win+E
    let want_hook = ctx::shell() || TASK_VIEW.load(Ordering::Relaxed) || CLIP_KEY.load(Ordering::Relaxed) || EMOJI_KEY.load(Ordering::Relaxed) || SHOT_KEY.load(Ordering::Relaxed) || SWITCH.load(Ordering::Relaxed) || VOLUME_KEYS.load(Ordering::Relaxed) || REDIRECT_TASKMGR.load(Ordering::Relaxed) || WIN_LAUNCHER.load(Ordering::Relaxed) || WIN_E.load(Ordering::Relaxed);
    unsafe {
        #[allow(static_mut_refs)]
        if want_hook && KEY_HOOK.is_invalid() {
            let inst = GetModuleHandleW(None).unwrap_or_default();
            if let Ok(hk) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(key_hook), Some(inst.into()), 0) {
                KEY_HOOK = hk;
            }
        } else if !want_hook && !KEY_HOOK.is_invalid() {
            let _ = UnhookWindowsHookEx(KEY_HOOK);
            KEY_HOOK = HHOOK::default();
        }
    }
    // Windows taskbar
    let hide = !ctx::shell() && cfg::b("hide_taskbar") && cfg::b("dock_show");
    if hide {
        integrate::hide_taskbar();
    } else if TASKBAR_HIDDEN.load(Ordering::Relaxed) {
        integrate::restore_taskbar();
    }
    TASKBAR_HIDDEN.store(hide, Ordering::Relaxed);
    integrate::sync(true);
    unsafe {
        if (cfg::b("dock_autohide") || cfg::b("dock_hide_max")) && cfg::b("dock_show") {
            SetTimer(Some(msg), T_AUTOHIDE, 60, None);
        } else {
            let _ = KillTimer(Some(msg), T_AUTOHIDE);
        }
    }
}

/// The desktop window: always in shell mode, otherwise when it replaces Explorer's icons
fn apply_desktop() {
    let want = ctx::shell() || cfg::b("desktop_replace");
    let have = DESKTOP.with(|c| c.try_borrow().map(|c| c.is_some()).unwrap_or(true));
    if want && !have {
        let d = make(w!("RustedDesktop"), WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE);
        ctx::set_hwnd(&ctx::DESKTOP, d);
        let new = Desktop::new(d);
        DESKTOP.with(|c| *c.borrow_mut() = Some(new));
        with(&DESKTOP, |d| d.place());
    } else if !want && have {
        let d = ctx::hwnd(&ctx::DESKTOP);
        drop(DESKTOP.with(|c| c.borrow_mut().take()));
        unsafe {
            let _ = DestroyWindow(d);
        }
    }
}

/// Saat Rusted jadi shell, sisihkan tempat untuk menu bar dan Dock supaya jendela yang dimaksimalkan tidak tertutup
fn apply_work_area() {
    if !ctx::shell() {
        return;
    }
    let top = with(&BAR, |b| b.height_px()).unwrap_or(0);
    let (l, r, b) = with(&DOCK, |d| d.reserve()).unwrap_or((0, 0, 0));
    set_work_area(top, l, r, b);
}

fn set_work_area(top: i32, left: i32, right: i32, bottom: i32) {
    let (mon, _) = ctx::screen();
    let r = RECT { left: mon.left + left, top: mon.top + top, right: mon.right - right, bottom: mon.bottom - bottom };
    unsafe {
        let _ = SystemParametersInfoW(SPI_SETWORKAREA, 0, Some(&r as *const RECT as _), SPIF_SENDCHANGE);
    }
}

static mut KEY_HOOK: HHOOK = HHOOK(std::ptr::null_mut());
static WIN_DOWN: AtomicBool = AtomicBool::new(false);
static WIN_COMBO: AtomicBool = AtomicBool::new(false);

/// Tombol Windows sendirian membuka pencarian, Win+E membuka Berkas (hanya saat Rusted jadi shell)
unsafe extern "system" fn key_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let k = &*(lp.0 as *const KBDLLHOOKSTRUCT);
        if k.dwExtraInfo == winui::OWN_KEY {
            return CallNextHookEx(None, code, wp, lp);
        }
        let vk = VIRTUAL_KEY(k.vkCode as u16);
        let down = wp.0 as u32 == WM_KEYDOWN || wp.0 as u32 == WM_SYSKEYDOWN;
        let post = |m: u32, w: usize| {
            let _ = PostMessageW(Some(ctx::msg_hwnd()), m, WPARAM(w), LPARAM(0));
        };
        let held = |v: VIRTUAL_KEY| (GetAsyncKeyState(v.0 as i32) as u16) & 0x8000 != 0;
        // Alt+Tab
        if SWITCHING.load(Ordering::Acquire) {
            let step = match vk {
                VK_TAB => Some(if held(VK_SHIFT) { 2 } else { 1 }),
                VK_RIGHT | VK_DOWN => Some(1),
                VK_LEFT | VK_UP => Some(2),
                VK_ESCAPE => Some(4),
                _ => None,
            };
            if let Some(s) = step {
                if down {
                    if s == 4 {
                        SWITCHING.store(false, Ordering::Release);
                    }
                    post(switcher::WM_SWITCH, s);
                }
                return LRESULT(1);
            }
            if !down && matches!(vk, VK_LMENU | VK_RMENU | VK_MENU) {
                SWITCHING.store(false, Ordering::Release);
                post(switcher::WM_SWITCH, 3);
            }
        } else if vk == VK_TAB && down && k.flags.0 & LLKHF_ALTDOWN.0 != 0 && !held(VK_CONTROL) && SWITCH.load(Ordering::Relaxed) {
            SWITCHING.store(true, Ordering::Release);
            // without another key the app in front would open its menu when Alt is released
            integrate::swallow_start();
            post(switcher::WM_SWITCH, if held(VK_SHIFT) { 2 } else { 1 });
            return LRESULT(1);
        }
        if VOLUME_KEYS.load(Ordering::Relaxed) && matches!(vk, VK_VOLUME_MUTE | VK_VOLUME_UP | VK_VOLUME_DOWN) {
            if down {
                post(panel::WM_VOLKEY, if vk == VK_VOLUME_MUTE { 0 } else if vk == VK_VOLUME_UP { 1 } else { 2 });
            }
            return LRESULT(1);
        }
        if vk == VK_ESCAPE && down && held(VK_CONTROL) && held(VK_SHIFT) && REDIRECT_TASKMGR.load(Ordering::Relaxed) {
            post(WM_SHORTCUT, 5);
            return LRESULT(1);
        }
        if vk == VK_SNAPSHOT && PRINT_KEY.load(Ordering::Relaxed) && !held(VK_MENU) && !held(VK_CONTROL) && !held(VK_SHIFT) && !WIN_DOWN.load(Ordering::Acquire) {
            if down {
                post(WM_SHORTCUT, 23);
            }
            return LRESULT(1);
        }
        let is_win = vk == VK_LWIN || vk == VK_RWIN;
        if is_win {
            if down {
                if !WIN_DOWN.swap(true, Ordering::AcqRel) {
                    WIN_COMBO.store(false, Ordering::Release);
                }
            } else {
                WIN_DOWN.store(false, Ordering::Release);
                if !WIN_COMBO.load(Ordering::Acquire) && (ctx::shell() || WIN_LAUNCHER.load(Ordering::Relaxed)) {
                    if !ctx::shell() {
                        // keep the Windows Start menu closed
                        integrate::swallow_start();
                    }
                    ctx::post(ctx::msg_hwnd(), ctx::WM_TOGGLE_LAUNCHER);
                }
            }
        } else if down && WIN_DOWN.load(Ordering::Acquire) {
            if vk.0 != 0xE8 {
                WIN_COMBO.store(true, Ordering::Release);
            }
            if matches!(vk, VK_P | VK_K) {
                winui::allow_quick_settings();
            }
            let plain = !held(VK_SHIFT) && !held(VK_CONTROL) && !held(VK_MENU);
            let own = ctx::shell() || WIN_LAUNCHER.load(Ordering::Relaxed);
            if vk == VK_S && held(VK_SHIFT) && !held(VK_CONTROL) && !held(VK_MENU) && SHOT_KEY.load(Ordering::Relaxed) {
                integrate::swallow_start();
                post(WM_SHORTCUT, 23);
                return LRESULT(1);
            }
            if vk == VK_O && held(VK_CONTROL) && !held(VK_SHIFT) && !held(VK_MENU) && ACCESS_KEYS.load(Ordering::Relaxed) {
                integrate::swallow_start();
                post(WM_SHORTCUT, 29);
                return LRESULT(1);
            }
            let hit = match vk {
                VK_OEM_PLUS | VK_ADD if ACCESS_KEYS.load(Ordering::Relaxed) => Some((WM_SHORTCUT, 26)),
                VK_OEM_MINUS | VK_SUBTRACT if FindWindowW(w!("RustedAppmagnifier"), None).is_ok() => Some((WM_SHORTCUT, 27)),
                VK_ESCAPE if FindWindowW(w!("RustedAppmagnifier"), None).is_ok() => Some((WM_SHORTCUT, 28)),
                VK_TAB if TASK_VIEW.load(Ordering::Relaxed) => Some((WM_SHORTCUT, 20)),
                VK_V if CLIP_KEY.load(Ordering::Relaxed) => Some((WM_SHORTCUT, 21)),
                VK_OEM_PERIOD | VK_OEM_1 if EMOJI_KEY.load(Ordering::Relaxed) => Some((WM_SHORTCUT, 22)),
                VK_D if own => Some((WM_SHORTCUT, 24)),
                VK_Z if own => Some((WM_SHORTCUT, 7)),
                VK_E if WIN_E.load(Ordering::Relaxed) => Some((ctx::WM_WIN_E, 0)),
                VK_I if REDIRECT_SETTINGS.load(Ordering::Relaxed) => Some((WM_SHORTCUT, 1)),
                VK_A if own => Some((WM_SHORTCUT, 2)),
                VK_N if own => Some((WM_SHORTCUT, 6)),
                VK_S | VK_Q if own => Some((ctx::WM_TOGGLE_LAUNCHER, 0)),
                VK_W if own => Some((WM_SHORTCUT, 3)),
                VK_X if own => Some((WM_SHORTCUT, 4)),
                VK_R if own => Some((WM_SHORTCUT, 25)),
                _ => None,
            };
            if let Some((m, w)) = hit.filter(|_| plain) {
                // Windows does not see the letter, so tell it the Win key was used
                integrate::swallow_start();
                post(m, w);
                return LRESULT(1);
            }
        }
    }
    CallNextHookEx(None, code, wp, lp)
}

/// A panel of Windows opened some other way than its shortcut (touchpad, another app): show Rusted's instead
fn replace_panel(u: winui::Ui) {
    let open = with(&PANEL, |p| p.page()).flatten();
    let page = match u {
        winui::Ui::Search => {
            with(&LAUNCHER, |l| {
                if !l.is_open() {
                    l.show()
                }
            });
            return;
        }
        winui::Ui::Control => Page::Control,
        winui::Ui::Notes => Page::Notes,
        winui::Ui::Widgets => Page::Calendar,
        winui::Ui::Banner => return,
    };
    if open != Some(page) {
        with(&BAR, |b| b.panel_key(page));
    }
}

unsafe extern "system" fn win_event(_h: HWINEVENTHOOK, ev: u32, hwnd: HWND, idobj: i32, idchild: i32, _t: u32, _ms: u32) {
    if ev == EVENT_SYSTEM_MOVESIZEEND {
        genie::note(hwnd);
        return;
    }
    if ev == EVENT_SYSTEM_MINIMIZESTART && idobj == OBJID_WINDOW.0 && wins::is_app_window(hwnd) {
        genie::minimized(hwnd, dock::target(hwnd));
    }
    if ev == EVENT_SYSTEM_FOREGROUND {
        genie::note(hwnd);
        if let Some(u) = winui::front(hwnd) {
            // after the Windows one has closed
            PANEL_NEXT.store(u as u32 + 1, Ordering::Relaxed);
            SetTimer(Some(ctx::msg_hwnd()), T_PANEL, 120, None);
            return;
        }
    }
    if ev == EVENT_OBJECT_UNCLOAKED && idobj == OBJID_WINDOW.0 {
        winui::shown(hwnd);
    }
    if ev != EVENT_SYSTEM_FOREGROUND {
        if idobj != OBJID_WINDOW.0 || idchild != 0 || hwnd.is_invalid() {
            return;
        }
        if ev == EVENT_OBJECT_CREATE {
            if REDIRECT_APPS.load(Ordering::Relaxed) {
                integrate::window_created(hwnd);
            }
            return;
        }
        // hanya jendela tingkat atas
        if GetAncestor(hwnd, GA_PARENT) != GetDesktopWindow() {
            return;
        }
        if ev == EVENT_OBJECT_SHOW {
            winui::shown(hwnd);
            if TASKBAR_HIDDEN.load(Ordering::Relaxed) && wins::class_of(hwnd) == "Shell_TrayWnd" {
                integrate::hide_taskbar();
            }
            if ticks() - BRIGHT_AT.load(Ordering::Relaxed) < 900 {
                windows_flyout(hwnd);
            }
        }
        if ev == EVENT_OBJECT_SHOW && REDIRECT_APPS.load(Ordering::Relaxed) {
            integrate::check_window(hwnd);
        }
    }
    if !REFRESH_PENDING.swap(true, Ordering::AcqRel) {
        ctx::post(ctx::msg_hwnd(), ctx::WM_REFRESH);
    }
}

/// Tutup Explorer dengan rapi (seperti Ctrl+Shift+klik kanan taskbar > Exit Explorer) supaya tidak dinyalakan ulang otomatis
fn stop_explorer() {
    unsafe {
        let Some(tray) = tray::explorer() else { return };
        let mut pid = 0u32;
        GetWindowThreadProcessId(tray, Some(&mut pid));
        let _ = PostMessageW(Some(tray), 0x5B4, WPARAM(0), LPARAM(0));
        for _ in 0..60 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            if tray::explorer().is_none() {
                break;
            }
        }
        // the old shell process must really end: if it lingers (for example hosting a folder
        // window), the Explorer started later by "Return to Explorer" hangs instead of becoming the shell
        use windows::Win32::System::Threading::*;
        if pid != 0 {
            if let Ok(p) = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, false, pid) {
                if WaitForSingleObject(p, 3000) != windows::Win32::Foundation::WAIT_OBJECT_0 {
                    let _ = TerminateProcess(p, 0);
                    let _ = WaitForSingleObject(p, 2000);
                }
                let _ = CloseHandle(p);
            }
        }
    }
}

/// Selesai jadi shell: kembalikan area kerja, lepas Rusted dari registry kalau terpasang, nyalakan Explorer
fn back_to_explorer() {
    if ctx::shell() {
        if ctx::installed() {
            startup::install(false);
        }
        let (mon, _) = ctx::screen();
        let r = RECT { left: mon.left, top: mon.top, right: mon.right, bottom: mon.bottom };
        unsafe {
            let _ = SystemParametersInfoW(SPI_SETWORKAREA, 0, Some(&r as *const RECT as _), SPIF_SENDCHANGE);
        }
        wins::taskman(HWND::default());
        // jendela desktop ditutup dulu supaya Explorer mau jadi shell lagi
        let d = ctx::hwnd(&ctx::DESKTOP);
        DESKTOP.with(|c| *c.borrow_mut() = None);
        unsafe {
            let _ = DestroyWindow(d);
        }
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
        let _ = std::process::Command::new(format!("{windir}\\explorer.exe")).spawn();
    }
    unsafe { PostQuitMessage(0) };
}

unsafe extern "system" fn plain_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    DefWindowProcW(h, m, wp, lp)
}

fn register(name: PCWSTR, proc_: WNDPROC) {
    unsafe {
        let inst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSW { lpfnWndProc: proc_, hInstance: inst.into(), lpszClassName: name, hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() };
        RegisterClassW(&wc);
    }
}

fn make(class: PCWSTR, ex: WINDOW_EX_STYLE) -> HWND {
    unsafe {
        let inst = GetModuleHandleW(None).unwrap_or_default();
        CreateWindowExW(ex, class, class, WS_POPUP, 0, 0, 1, 1, None, None, Some(inst.into()), None).unwrap_or_default()
    }
}

fn info(text: &str) {
    popup::dialog(None, text, &["OK"], 0);
}

fn main() {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<String> = raw.iter().map(|a| a.to_lowercase()).collect();
    let has = |a: &str| args.iter().any(|x| x == a);
    let first = args.first().map(|s| s.as_str()).unwrap_or("");
    cfg::init();
    // keep a record of crashes for troubleshooting
    std::panic::set_hook(Box::new(|info| {
        let _ = std::fs::create_dir_all(cfg::dir());
        let line = format!("{:?} {}\n", std::time::SystemTime::now(), info);
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(cfg::dir().join("crash.log")) {
            let _ = f.write_all(line.as_bytes());
        }
    }));
    match first {
        // used by the build: rusted.exe --icon <file.ico>
        "--icon" => {
            if let Some(p) = raw.get(1) {
                icons::write_ico(None, std::path::Path::new(p));
            }
            return;
        }
        // used by the installer: one icon per app for Start menu shortcuts
        "--icons" => {
            if let Some(dir) = raw.get(1) {
                let dir = std::path::Path::new(dir);
                let _ = std::fs::create_dir_all(dir);
                icons::write_ico(None, &dir.join("rusted.ico"));
                for k in icons::ALL {
                    icons::write_ico(Some(k), &dir.join(format!("{}.ico", k.arg())));
                }
            }
            return;
        }
        // used by the installer: "Open with" entries, Default apps registration and the File Explorer redirect
        "--integration" => {
            integrate::remove_legacy();
            let on = raw.get(1).map(|v| v == "1").unwrap_or(true);
            integrate::associations(on);
            cfg::set("redirect_explorer", if on && raw.get(2).map(|v| v == "1").unwrap_or(true) { "1" } else { "0" });
            integrate::redirect_explorer(cfg::b("redirect_explorer"));
            return;
        }
        // used by the installer: start at sign-in or not (kept in the settings)
        "--autostart" => {
            let on = raw.get(1).map(|v| v == "1").unwrap_or(true);
            cfg::set("autostart", if on { "1" } else { "0" });
            startup::autostart(on);
            return;
        }
        // used by the uninstaller
        "--cleanup" => {
            integrate::remove_all();
            if startup::installed() {
                startup::install(false);
            }
            return;
        }
        _ => {}
    }
    // Rusted apps: rusted.exe <app> [file]
    let file = raw.get(1).cloned();
    match first {
        "notes" | "catatan" => return catatan::main(file),
        "calculator" | "kalkulator" => return kalk::main(),
        "photos" | "foto" => return foto::main(file),
        "files" | "berkas" => return berkas::main(file),
        "tweaks" | "rapikan" => return rapikan::main(raw[1..].to_vec()),
        "settings" => return settings::main(file),
        "taskmgr" | "taskmanager" => return taskmgr::main(file),
        "system" | "systemsettings" => return system::main(file),
        "control" | "controlpanel" => return control::main(),
        "media" | "player" => return media::main(file),
        "devices" | "devmgmt" => return devices::main(),
        "screenshot" => return shot::main(file),
        "clock" => return clock::main(file),
        "paint" => return paint::main(file),
        "stickies" => return stickies::main(file),
        "recorder" => return recorder::main(),
        "camera" => return camera::main(),
        "services" => return services::main(),
        "security" => return system::tool(icons::Kind::Security, more::SECURITY),
        "tasks" => return system::tool(icons::Kind::Tasks, more::TASKS),
        "sysinfo" => return system::tool(icons::Kind::Info, more::INFO),
        "recovery" => return system::tool(icons::Kind::Recovery, more::RECOVERY),
        "magnifier" => return magnify::main(),
        "keyboard" => return keyboard::main(),
        "saver" => return saver::main(file.is_some()),
        "events" => return events::main(),
        "registry" => return registry::main(file),
        "disks" => return disks::main(),
        "terminal" => return terminal::main(file),
        // "Open with > Rusted": pictures go to Photos, everything else to Notes
        "pick" => {
            return berkas::pick(&raw[1..]);
        }
        "open" => {
            return match &file {
                Some(f) if foto::is_image(std::path::Path::new(f)) => foto::main(file),
                Some(f) if std::path::Path::new(f).is_dir() => berkas::main(file),
                _ => catatan::main(file),
            }
        }
        _ => {}
    }
    if has("--install-shell") || has("--pasang") {
        if startup::install(true) {
            info("Rusted will replace Explorer as this account's shell the next time you sign in.\n\nTo go back: Rusted menu > \"Remove Rusted and Return to Explorer\", press Ctrl+Alt+Shift+E, or run rusted.exe --remove-shell.");
        } else {
            info("The shell setting could not be changed.");
        }
        return;
    }
    if has("--remove-shell") || has("--lepas") {
        if startup::install(false) {
            info("Explorer will be the shell again the next time you sign in.");
        }
        return;
    }

    unsafe {
        // satu Rusted saja; menjalankan lagi = buka pencarian
        let _mutex = CreateMutexW(None, true, w!("Local\\Rusted.Shell"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(h) = FindWindowW(w!("RustedMsg"), None) {
                let _ = PostMessageW(Some(h), ctx::WM_TOGGLE_LAUNCHER, WPARAM(0), LPARAM(0));
            }
            return;
        }
        std::mem::forget(_mutex);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    menu::dark();

    let explorer = tray::explorer().is_some();
    if has("--shell") && explorer {
        stop_explorer();
    }
    let shell = tray::explorer().is_none();
    ctx::set_shell(shell, startup::installed());
    // if the shell crashes, give the taskbar (and in shell mode, Explorer) back
    {
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            prev(info);
            integrate::restore_taskbar();
            winui::restore();
            genie::restore_effect();
            pointer::rescue();
            if shell {
                let _ = std::process::Command::new("explorer.exe").spawn();
            }
        }));
    }

    register(w!("RustedMsg"), Some(msg_proc));
    register(w!("RustedBar"), Some(bar_proc));
    register(w!("RustedDock"), Some(dock_proc));
    register(w!("RustedLauncher"), Some(launcher_proc));
    register(w!("RustedDesktop"), Some(desktop_proc));
    register(w!("RustedPanel"), Some(panel_proc));
    register(w!("RustedHud"), Some(hud_proc));
    register(w!("RustedSwitcher"), Some(switcher_proc));
    register(w!("RustedBanner"), Some(banner_proc));
    register(w!("RustedOverview"), Some(overview_proc));
    register(w!("RustedPalette"), Some(palette_proc));
    register(w!("RustedGenie"), Some(plain_proc));
    if !shell {
        startup::ensure_autostart();
    }

    let msg = make(w!("RustedMsg"), WS_EX_TOOLWINDOW);
    ctx::set_msg_hwnd(msg);
    integrate::remove_legacy();
    ctx::start_anim_thread();
    ctx::reload_apps();

    apply_desktop();

    let overlay = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE;
    let bar = make(w!("RustedBar"), overlay);
    let dock = make(w!("RustedDock"), overlay);
    let launcher = make(w!("RustedLauncher"), WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST);
    let panel = make(w!("RustedPanel"), WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST);
    let hud = make(w!("RustedHud"), overlay | WS_EX_TRANSPARENT);
    let switch = make(w!("RustedSwitcher"), overlay);
    let banner = make(w!("RustedBanner"), overlay);
    let over = make(w!("RustedOverview"), WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST);
    let pal = make(w!("RustedPalette"), WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST);
    genie::start(make(w!("RustedGenie"), overlay | WS_EX_TRANSPARENT | WS_EX_NOREDIRECTIONBITMAP));
    BANNER.with(|c| *c.borrow_mut() = Some(Banner::new(banner)));
    OVERVIEW.with(|c| *c.borrow_mut() = Some(Overview::new(over)));
    PALETTE.with(|c| *c.borrow_mut() = Some(Palette::new(pal)));
    PANEL.with(|c| *c.borrow_mut() = Some(Panel::new(panel)));
    HUD.with(|c| *c.borrow_mut() = Some(Hud::new(hud)));
    SWITCHER.with(|c| *c.borrow_mut() = Some(Switcher::new(switch)));
    ctx::set_hwnd(&ctx::BAR, bar);
    ctx::set_hwnd(&ctx::DOCK, dock);
    ctx::set_hwnd(&ctx::LAUNCHER, launcher);
    BAR.with(|c| *c.borrow_mut() = Some(Bar::new(bar)));
    DOCK.with(|c| *c.borrow_mut() = Some(Dock::new(dock)));
    LAUNCHER.with(|c| *c.borrow_mut() = Some(Launcher::new(launcher)));
    unsafe {
        let _ = SetWindowPos(bar, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        let _ = SetWindowPos(dock, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
    with(&BAR, |b| b.render());
    with(&DOCK, |d| d.render());

    apply_options();
    let mut hooks = Vec::new();
    unsafe {
        if shell {
            wins::hide_minimized(msg);
            apply_work_area();
            if has("--login") {
                std::thread::spawn(startup::run_startup_apps);
            }
        }
        for (a, b) in [(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND), (EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZEEND), (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND), (EVENT_OBJECT_CREATE, EVENT_OBJECT_HIDE), (EVENT_OBJECT_UNCLOAKED, EVENT_OBJECT_UNCLOAKED)] {
            hooks.push(SetWinEventHook(a, b, None, Some(win_event), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS));
        }
        let _ = RegisterHotKey(Some(msg), HK_EMERGENCY, MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT, VK_E.0 as u32);
        let _ = RegisterShellHookWindow(msg);
        let _ = windows::Win32::System::DataExchange::AddClipboardFormatListener(msg);
        let _ = windows::Win32::System::Power::RegisterPowerSettingNotification(HANDLE(msg.0), &BRIGHTNESS, DEVICE_NOTIFY_WINDOW_HANDLE);
        SetTimer(Some(msg), T_CLOCK, 1000, None);
        SetTimer(Some(msg), T_STATUS, 4000, None);
        SetTimer(Some(msg), T_WINS, 1500, None);
        update::start();

        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }

        tray::stop();
        genie::release();
        pointer::release();
        winui::restore();
        with(&BAR, |b| b.release());
        with(&DOCK, |d| d.release());
        if TASKBAR_HIDDEN.load(Ordering::Relaxed) {
            integrate::restore_taskbar();
        }
        integrate::vane_signal(false);
        for h in hooks {
            let _ = UnhookWinEvent(h);
        }
        #[allow(static_mut_refs)]
        if !KEY_HOOK.is_invalid() {
            let _ = UnhookWindowsHookEx(KEY_HOOK);
        }
    }
    // release Direct2D before the process ends (see appkit::run)
    with(&PANEL, |p| p.release());
    with(&HUD, |h| h.release());
    with(&SWITCHER, |s| s.release());
    with(&BANNER, |s| s.release());
    with(&OVERVIEW, |s| s.release());
    with(&PALETTE, |s| s.release());
    drop(BAR.with(|c| c.borrow_mut().take()));
    drop(DOCK.with(|c| c.borrow_mut().take()));
    drop(LAUNCHER.with(|c| c.borrow_mut().take()));
    drop(DESKTOP.with(|c| c.borrow_mut().take()));
}
