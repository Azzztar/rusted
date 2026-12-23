//! Rusted Settings: every customization in one window. Changes are saved at once and broadcast,
//! so the menu bar, Dock, search, desktop and open Rusted apps update immediately.
use crate::appkit::{self, App, Hits, Spec, BG, LINE, SIDEBAR};
use crate::cfg;
use crate::ctx;
use crate::gfx::{self, alpha, rgb, Align, Surface, DIM, FG, WM_MOUSELEAVE};
use crate::icons::{self, Kind};
use crate::integrate;
use crate::menu::{self, Entry};
use windows::core::HSTRING;
use windows::Win32::Foundation::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::WindowsAndMessaging::*;

const SIDE_W: f32 = 236.0;
const PAD: f32 = 32.0;

/// Name, sign, the two colors of its icon, and what the page is for
const PAGES: [(&str, char, u32, u32, &str); 15] = [
    ("General", '\u{E713}', 0x8e8e96, 0x5a5a62, "Startup, the Windows taskbar and shortcuts."),
    ("Appearance", '\u{E790}', 0xc57bff, 0x7a35d9, "Colors, text and style across Rusted."),
    ("Animation", '\u{E768}', 0xff9d6b, 0xe0413f, "What moves in Rusted, and how fast."),
    ("Pointer", '\u{E962}', 0x8aa0b8, 0x3f5268, "The look and size of the mouse pointer."),
    ("Menu Bar", '\u{E8A0}', 0x4db5ff, 0x0a6cf0, "The bar at the top of the screen."),
    ("Dock", '\u{E8FC}', 0xffa14a, 0xe8590c, "Size, style and contents of the Dock."),
    ("Search", '\u{E721}', 0x4fd6b0, 0x0f8f6e, "How Search looks and where it opens."),
    ("Desktop", '\u{E7F4}', 0x7f8cff, 0x3a45c9, "The background and icons of the desktop."),
    ("Default Apps", '\u{E71D}', 0xff7aa2, 0xd02a63, "Windows apps that Rusted opens instead."),
    ("Files", '\u{E8B7}', 0x5ac8fa, 0x0a6cff, "Options for the file manager."),
    ("Notes", '\u{E70F}', 0xffd257, 0xe09a00, "Options for the text editor."),
    ("Photos", '\u{EB9F}', 0xff8ad8, 0x8e5cff, "Options for the picture viewer."),
    ("Calculator", '\u{E8EF}', 0x77777d, 0x3a3a3e, "Options for the calculator."),
    ("Updates", '\u{E895}', 0x62dd84, 0x1f9a47, "New versions of Rusted."),
    ("About", '\u{E946}', 0x6fb1d8, 0x2f6d97, "Version, files and help."),
];

const ACCENTS: &[(u32, &str)] = &[
    (0x0a84ff, "Blue"),
    (0x5e5ce6, "Indigo"),
    (0xbf5af2, "Purple"),
    (0xff375f, "Pink"),
    (0xff453a, "Red"),
    (0xff9f0a, "Orange"),
    (0xffd60a, "Yellow"),
    (0x30d158, "Green"),
    (0x64d2ff, "Teal"),
    (0x8e8e93, "Graphite"),
];

const DESKTOP_COLORS: &[(u32, &str)] = &[
    (0x1c2333, "Navy"),
    (0x101012, "Black"),
    (0x2c2c2e, "Charcoal"),
    (0x1e3a2f, "Forest"),
    (0x3a1e2f, "Plum"),
    (0x3b2a1a, "Coffee"),
    (0x0b3954, "Ocean"),
    (0x5a5a5e, "Slate"),
];

const POINTER_COLORS: &[(u32, &str)] = &[
    (0x000000, "Black"),
    (0xffffff, "White"),
    (0x0a84ff, "Blue"),
    (0xbf5af2, "Purple"),
    (0xff375f, "Pink"),
    (0xff453a, "Red"),
    (0xff9f0a, "Orange"),
    (0xffd60a, "Yellow"),
    (0x30d158, "Green"),
    (0x64d2ff, "Teal"),
];

#[derive(Clone, Copy, PartialEq)]
enum Unit {
    Px,
    Pct,
    Times,
    Rows,
    Ms,
}

#[derive(Clone)]
enum Ctl {
    Heading,
    Info,
    Toggle(&'static str),
    Custom(u32),
    Seg(&'static str, &'static [(&'static str, &'static str)]),
    Slider(&'static str, f32, f32, f32, Unit),
    /// choices shown as pictures
    Pics(&'static str, &'static [(&'static str, &'static str)]),
    Swatch(&'static str, &'static [(u32, &'static str)]),
    Font(&'static str),
    Button(u32, &'static str),
    Pins,
}

struct Row {
    title: String,
    desc: String,
    ctl: Ctl,
}

fn row(title: &str, desc: &str, ctl: Ctl) -> Row {
    Row { title: title.into(), desc: desc.into(), ctl }
}
fn head(title: &str) -> Row {
    row(title, "", Ctl::Heading)
}

// custom switches (not plain settings)
const C_STARTUP: u32 = 1;
const C_SHELL: u32 = 2;
const C_ASSOC: u32 = 3;

// buttons
const B_RESET: u32 = 10;
const B_DEFAULTS: u32 = 11;
const B_PICTURE: u32 = 12;
const B_WALLPAPER: u32 = 13;
const B_ADD_PIN: u32 = 14;
const B_RESET_PINS: u32 = 15;
const B_FOLDER: u32 = 16;
const B_TWEAKS: u32 = 17;
const B_PERSONALIZE: u32 = 18;
const B_COPY_TASKBAR: u32 = 19;
const B_UPDATE: u32 = 20;
const B_NEWS: u32 = 21;

// hit ids
const H_PAGE: u32 = 50;
const H_ROW: u32 = 1000;
const H_OPT: u32 = 100_000;
const H_PIN: u32 = 500_000;

fn page(i: usize) -> Vec<Row> {
    use Ctl::*;
    match PAGES[i].0 {
        "General" => vec![
            head("Startup"),
            row("Start Rusted when you sign in", "The menu bar and Dock appear on top of Explorer every time you sign in.", Custom(C_STARTUP)),
            row("Use Rusted as the Windows shell", "Explorer is not started at sign-in; Rusted provides the desktop, Dock and menu bar. Press Ctrl+Alt+Shift+E at any time to start Explorer again.", Custom(C_SHELL)),
            head("Windows"),
            row("Hide the Windows taskbar", "The taskbar is hidden while the Rusted Dock is shown and restored when Rusted closes.", Toggle("hide_taskbar")),
            row("Vane compatibility", "Turns off the Vane Dock and taskbar handling while Rusted runs, so the two Docks never overlap. The Vane notch keeps working.", Toggle("vane_compat")),
            row("Windows key opens Search", "Pressing the Windows key on its own opens Rusted Search instead of the Start menu.", Toggle("win_key_launcher")),
            row("Search shortcut", "Keyboard shortcut that opens Rusted Search.", Seg("launcher_hotkey", &[("alt_space", "Alt+Space"), ("ctrl_space", "Ctrl+Space"), ("alt_s", "Alt+S"), ("none", "None")])),
            head("Settings"),
            row("Windows Tweaks", "Privacy, services, built-in apps and startup apps.", Button(B_TWEAKS, "Open")),
            row("Reset all settings", "Every Rusted setting returns to its default value. Dock contents are kept.", Button(B_RESET, "Reset\u{2026}")),
        ],
        "Appearance" => vec![
            head("Theme"),
            row("Color mode", "Applies to the menu bar, Dock, Search and every Rusted app.", Pics("theme", &[("dark", "Dark"), ("light", "Light"), ("midnight", "Midnight"), ("graphite", "Graphite"), ("system", "Auto")])),
            row("Accent color", "Used for selections, buttons, sliders and highlights.", Swatch("accent", ACCENTS)),
            row("Switch color", "Color of switches that are turned on.", Swatch("toggle_color", ACCENTS)),
            head("Text"),
            row("Font", "Typeface used across Rusted.", Font("font")),
            row("Text size", "Scales all text in Rusted.", Slider("font_scale", 0.85, 1.25, 0.05, Unit::Pct)),
            head("Style"),
            row("Corner roundness", "From square corners to very round ones.", Slider("corners", 0.0, 2.0, 0.1, Unit::Times)),
            row("Windows personalization", "Wallpaper, colors and themes for Windows itself.", Button(B_PERSONALIZE, "Open")),
        ],
        "Animation" => vec![
            head("Animation"),
            row("Animations", "Turns every animation in Rusted on or off at once.", Toggle("anim_on")),
            row("Speed", "Higher is faster.", Slider("anim_speed", 0.25, 3.0, 0.25, Unit::Times)),
            head("Windows"),
            row("Minimize windows using", "Applies to every program while Rusted runs. Point at a picture to play it. None also rests the animations that Windows plays when windows open and close.", Pics("anim_minimize", &[("genie", "Genie"), ("scale", "Scale"), ("windows", "Windows"), ("none", "None")])),
            row("Show Desktop", "Windows glide past the sides of the screen and come back.", Toggle("anim_desktop")),
            row("Full-size windows", "Rusted windows grow and shrink smoothly with the green button.", Toggle("anim_zoom")),
            row("Task View", "Windows fly to their place in the overview.", Toggle("anim_overview")),
            row("App switcher", "The panel fades in and the highlight slides.", Toggle("anim_switcher")),
            head("Dock and Menu Bar"),
            row("Magnification", "Icons grow as the pointer moves over them.", Toggle("dock_magnify")),
            row("Bounce when opening apps", "The icon hops until the app shows its window.", Toggle("dock_bounce")),
            row("Bounce for attention", "The icon hops three times when an app needs you.", Toggle("anim_attention")),
            row("Puff of smoke", "Shown where an icon is removed from the Dock.", Toggle("anim_poof")),
            row("Slide in at startup", "The menu bar comes down and the Dock comes up.", Toggle("anim_start")),
            head("Panels and Menus"),
            row("Search", "", Toggle("anim_search")),
            row("Menus and dialogs", "", Toggle("anim_menus")),
            row("Control Center and panels", "", Toggle("anim_panels")),
            row("Notifications", "", Toggle("anim_banner")),
            head("Inside Apps"),
            row("Page changes", "", Toggle("anim_pages")),
            row("Smooth scrolling", "", Toggle("anim_scroll")),
            row("Switches and tabs", "", Toggle("anim_controls")),
            row("Background changes", "", Toggle("anim_wallpaper")),
        ],
        "Pointer" => vec![
            head("Pointer"),
            row("Style", "Used by every program while Rusted runs. Your Windows pointers return when Rusted closes.", Pics("pointer_style", crate::pointer::STYLES)),
            row("Size", "", Slider("pointer_size", 1.0, 4.0, 0.1, Unit::Times)),
            row("Shadow", "", Toggle("pointer_shadow")),
            row("Shake to find", "", Toggle("pointer_shake")),
            head("Custom Colors"),
            row("Fill", "Choosing a color selects the Custom style.", Swatch("pointer_fill", POINTER_COLORS)),
            row("Outline", "", Swatch("pointer_line", POINTER_COLORS)),
        ],
        "Menu Bar" => vec![
            head("Menu Bar"),
            row("Show the menu bar", "", Toggle("bar_show")),
            row("Height", "", Slider("bar_height", 22.0, 44.0, 1.0, Unit::Px)),
            row("Background opacity", "", Slider("bar_opacity", 0.0, 1.0, 0.02, Unit::Pct)),
            row("Background style", "", Pics("bar_style", &[("solid", "Solid"), ("accent", "Accent"), ("gradient", "Gradient")])),
            row("Floating", "The menu bar floats with rounded corners and a small gap around it.", Toggle("bar_floating")),
            row("Logo", "Symbol that opens the system menu.", Seg("bar_logo", &[("rusted", "Rusted"), ("dot", "Dot"), ("accent", "Accent"), ("windows", "Windows")])),
            row("Icon of the active app", "Shown in place of the logo. The desktop keeps the logo.", Toggle("bar_app_icon")),
            row("Bold app name", "", Toggle("bar_app_bold")),
            head("Status Items"),
            row("Search", "", Toggle("bar_show_search")),
            row("Network", "", Toggle("bar_show_net")),
            row("Volume", "Scroll anywhere on the menu bar to change the volume.", Toggle("bar_show_volume")),
            row("Battery", "", Toggle("bar_show_battery")),
            row("Control Center", "Quick switches, brightness and sound in one panel.", Toggle("bar_show_control")),
            row("Notifications", "A bell with the number of new notifications.", Toggle("bar_show_bell")),
            row("Tray icons", "Icons of apps that run in the background.", Toggle("bar_show_tray")),
            row("Tray icons shown", "The others appear behind an arrow.", Slider("bar_tray_max", 0.0, 20.0, 1.0, Unit::Rows)),
            row("Battery percentage", "", Toggle("bar_battery_pct")),
            head("Clock"),
            row("Show the day of the week", "", Toggle("bar_show_weekday")),
            row("Show the date", "", Toggle("bar_show_date")),
            row("Use 24-hour time", "", Toggle("bar_24h")),
            row("Show seconds", "", Toggle("bar_seconds")),
        ],
        "Dock" => vec![
            head("Look"),
            row("Style", "", Pics("dock_style", &[("glass", "Frosted"), ("solid", "Black"), ("light", "White"), ("clear", "Clear"), ("accent", "Accent")])),
            row("Same shape for every icon", "Each app sits on an even rounded plate, like Rusted's own apps.", Toggle("dock_uniform")),
            row("Icon outline", "", Toggle("dock_outline")),
            row("Date on calendar icons", "", Toggle("dock_calendar")),
            row("Icon size", "", Slider("dock_size", 16.0, 80.0, 2.0, Unit::Px)),
            row("Spacing", "", Slider("dock_spacing", 0.0, 20.0, 1.0, Unit::Px)),
            row("Magnification", "Icons grow as the pointer moves over them.", Toggle("dock_magnify")),
            row("Magnified size", "", Slider("dock_mag_size", 40.0, 140.0, 2.0, Unit::Px)),
            row("Background opacity", "", Slider("dock_opacity", 0.0, 1.0, 0.02, Unit::Pct)),
            row("Corner radius", "", Slider("dock_radius", 0.0, 40.0, 1.0, Unit::Px)),
            row("Gap from the screen edge", "", Slider("dock_margin", 0.0, 40.0, 1.0, Unit::Px)),
            row("Border", "", Toggle("dock_border")),
            row("Position on screen", "", Pics("dock_position", &[("bottom", "Bottom"), ("left", "Left"), ("right", "Right")])),
            head("Contents"),
            row("Show the Dock", "", Toggle("dock_show")),
            row("Start button", "Opens Search. The Windows tile looks like Start; the grid looks like Launchpad.", Seg("dock_start_look", &[("windows", "Windows"), ("grid", "Grid")])),
            row("Show the Start button", "", Toggle("dock_launchpad")),
            row("Task View button", "Shows all windows and desktops.", Toggle("dock_taskview")),
            row("Show open apps that are not pinned", "", Toggle("dock_running")),
            row("Show the Recycle Bin", "", Toggle("dock_trash")),
            row("End Task in the right-click menu", "Ends every process of the app, even when it does not respond.", Toggle("dock_endtask")),
            row("Open-app marker", "", Seg("dock_indicator", &[("dot", "Dot"), ("line", "Line"), ("corner", "Corner"), ("none", "None")])),
            row("Pinned apps", "Copy the apps pinned to the Windows taskbar.", Button(B_COPY_TASKBAR, "Copy from the Taskbar")),
            row("", "", Pins),
            head("Hiding"),
            row("Automatically hide and show the Dock", "The Dock slides away and returns when the pointer reaches the screen edge.", Toggle("dock_autohide")),
            row("Hide while a window is maximized", "Maximized windows get the whole screen; point at the edge to bring the Dock back.", Toggle("dock_hide_max")),
            row("Hover delay", "How long the pointer rests at the edge before the Dock comes up.", Slider("dock_hover_delay", 0.0, 1000.0, 50.0, Unit::Ms)),
            row("Close delay", "How long the Dock waits after the pointer leaves.", Slider("dock_close_delay", 0.0, 2000.0, 50.0, Unit::Ms)),
            head("Windows Taskbar"),
            row("Hide the Windows taskbar", "The Dock takes its place.", Toggle("hide_taskbar")),
            row("Show Desktop button", "A slim handle at the end of the Dock.", Toggle("dock_desktop")),
            head("Pointing"),
            row("Show app names on hover", "", Toggle("dock_labels")),
        ],
        "Search" => vec![
            head("Search"),
            row("Width", "", Slider("launcher_width", 480.0, 1000.0, 10.0, Unit::Px)),
            row("Number of results", "", Slider("launcher_rows", 3.0, 14.0, 1.0, Unit::Rows)),
            row("Vertical position", "Distance from the top of the screen.", Slider("launcher_position", 0.05, 0.5, 0.01, Unit::Pct)),
            row("Dim the screen", "Darkens everything behind Search while it is open.", Toggle("launcher_dim")),
            row("Show the Run row", "The last result runs the typed text as a command, path or web address.", Toggle("launcher_run_row")),
        ],
        "Desktop" => vec![
            head("Desktop"),
            row("Use the Rusted desktop", "Rusted draws the desktop and its right-click menu instead of Windows.", Toggle("desktop_replace")),
            row("Show icons on the desktop", "", Toggle("desktop_icons")),
            head("Desktop Background"),
            row("Background", "Shown on the Rusted desktop.", Pics("desktop_source", &[("windows", "Windows"), ("image", "Picture"), ("color", "Color"), ("gradient", "Gradient")])),
            row("Picture", &picture_label(), Button(B_PICTURE, "Choose\u{2026}")),
            row("Fit", "How the picture fills the screen.", Seg("desktop_fit", &[("fill", "Fill"), ("fit", "Fit"), ("stretch", "Stretch"), ("center", "Center")])),
            row("Color", "Used for the Color background and around pictures that do not fill the screen.", Swatch("desktop_color", DESKTOP_COLORS)),
            row("Use the picture as the Windows wallpaper", "Applies the chosen picture and fit to Windows as well.", Button(B_WALLPAPER, "Apply")),
        ],
        "Default Apps" => vec![
            head("Replace Windows Apps"),
            row("Open folders with Files", "Folders, drives, Win+E and the File Explorer shortcut open Rusted Files. The Recycle Bin opens in Files too.", Toggle("redirect_explorer")),
            row("Replace Notepad with Notes", "When Notepad starts, Rusted Notes opens the same file instead. Works while Rusted is running.", Toggle("redirect_notepad")),
            row("Replace Calculator", "When Windows Calculator starts, Rusted Calculator opens instead. Works while Rusted is running.", Toggle("redirect_calculator")),
            row("Replace Photos", "When Windows Photos starts, Rusted Photos opens instead. Works while Rusted is running.", Toggle("redirect_photos")),
            row("Replace Settings", "Windows Settings opens Rusted System Settings. Its \u{201C}Windows Settings\u{201D} links still open the full Windows page.", Toggle("redirect_settings")),
            row("Replace Media Player", "Windows Media Player and Movies & TV open Rusted Media Player with the same file.", Toggle("redirect_media")),
            row("Replace Control Panel", "The Control Panel window opens Rusted Control Panel.", Toggle("redirect_control")),
            row("Replace Task Manager", "Task Manager opened from Rusted, or without administrator rights, opens Rusted Task Manager.", Toggle("redirect_taskmgr")),
            row("Replace Device Manager", "Device Manager opened from Rusted, or without administrator rights, opens Rusted Device Manager.", Toggle("redirect_devices")),
            row("Replace Snipping Tool", "Win+Shift+S and Snipping Tool open Rusted Screenshot.", Toggle("redirect_screenshot")),
            row("Replace Paint", "Paint opens Rusted Paint with the same picture.", Toggle("redirect_paint")),
            row("Replace Clock", "Alarms, timers, the stopwatch and world clock open in Rusted Clock.", Toggle("redirect_clock")),
            row("Replace Sticky Notes", "", Toggle("redirect_stickies")),
            row("Replace Sound Recorder", "", Toggle("redirect_recorder")),
            row("Replace Camera", "", Toggle("redirect_camera")),
            row("Replace Terminal", "Terminal, PowerShell and Command Prompt opened from Rusted. Windows that programs open themselves are left alone.", Toggle("redirect_terminal")),
            row("Replace system tools", "Services, Event Viewer, Registry Editor, Disk Management, Task Scheduler, System Information and System Configuration, opened from Rusted or without administrator rights.", Toggle("redirect_tools")),
            row("Replace Windows Security", "Scans, threats and the firewall. Microsoft Defender keeps protecting this PC.", Toggle("redirect_security")),
            row("Replace Magnifier and On-Screen Keyboard", "Also for Win+Plus and Win+Ctrl+O.", Toggle("redirect_access")),
            head("Replace Windows Controls"),
            row("Task View", "Win+Tab shows windows and desktops in Rusted.", Toggle("task_view")),
            row("Clipboard history", "Win+V shows Rusted's clipboard panel.", Toggle("clipboard_history")),
            row("Emoji panel", "Win+. shows Rusted's emoji panel.", Toggle("emoji_panel")),
            row("Notification banners", "New notifications appear in Rusted's own banners.", Toggle("notify_banner")),
            row("Block Windows panels", "Start, Search, Quick Settings, Notification Center, Widgets and the snap suggestions of Windows stay closed; Rusted's own open instead.", Toggle("windows_panels")),
            row("Brightness display", "The brightness keys show Rusted's own display.", Toggle("brightness_hud")),
            row("App switcher", "Alt+Tab shows Rusted's switcher instead of the Windows one.", Toggle("app_switcher")),
            row("Volume display", "The volume keys show Rusted's own display.", Toggle("volume_hud")),
            head("File Types"),
            row("Show Rusted in \u{201C}Open with\u{201D}", "Text files open in Notes and pictures in Photos when you choose Rusted.", Custom(C_ASSOC)),
            row("Make Rusted the default app", "Pick a file type, select Rusted in the window of Windows and then Always.", Button(B_DEFAULTS, "Default Apps")),
        ],
        "Files" => vec![
            head("Files"),
            row("Default view", "", Seg("files_view", &[("list", "List"), ("grid", "Icons")])),
            row("Open new windows in", "", Seg("files_start", &[("home", "Home"), ("thispc", "This PC"), ("desktop", "Desktop"), ("downloads", "Downloads"), ("documents", "Documents")])),
            row("Show hidden items", "Applies to new windows.", Toggle("files_hidden")),
            row("Show file name extensions", "", Toggle("files_extensions")),
            row("Keep folders on top", "", Toggle("files_folders_first")),
            row("Show the sidebar", "", Toggle("files_sidebar")),
            row("Row height", "", Slider("files_row", 24.0, 44.0, 1.0, Unit::Px)),
            row("Show picture previews", "Pictures show a thumbnail in icon view.", Toggle("files_preview_images")),
            row("Ask before moving items to the Recycle Bin", "", Toggle("files_confirm_delete")),
        ],
        "Notes" => vec![
            head("Notes"),
            row("Font", "", Font("notes_font")),
            row("Font size", "", Slider("notes_size", 8.0, 28.0, 1.0, Unit::Px)),
            row("Word wrap", "Applies to new windows.", Toggle("notes_wrap")),
            row("Show the status bar", "", Toggle("notes_status")),
        ],
        "Photos" => vec![
            head("Photos"),
            row("Background", "", Seg("photos_bg", &[("black", "Black"), ("gray", "Gray"), ("white", "White"), ("theme", "Theme")])),
            row("Loop through photos", "After the last photo in a folder, continue with the first.", Toggle("photos_loop")),
            row("High-quality scaling", "Smoother pictures while zooming; uses slightly more power.", Toggle("photos_smooth")),
        ],
        "Calculator" => vec![
            head("Calculator"),
            row("Number format", "", Seg("calc_format", &[("en", "1,234.5"), ("id", "1.234,5"), ("space", "1 234.5"), ("plain", "1234.5")])),
            row("Keep on top", "The Calculator window stays above other windows.", Toggle("calc_ontop")),
        ],
        "Updates" => {
            let (text, label) = crate::update::status();
            vec![
                head("Version"),
                row(&format!("Rusted {}", crate::update::VERSION), &text, Button(B_UPDATE, label)),
                row("What is new", "Opens the release notes on GitHub.", Button(B_NEWS, "Open")),
                head("Automatic updates"),
                row("When an update is available", "Install: Rusted updates itself while the computer is not in use and no Rusted app is open, then restarts. Notify: you are told and choose when.", Seg("update_mode", &[("auto", "Install"), ("notify", "Notify"), ("off", "Off")])),
                row("Check for updates", "How often Rusted looks for a new version on GitHub. No personal data is sent.", Seg("update_every", &[("6h", "6 Hours"), ("day", "Daily"), ("week", "Weekly")])),
                row("Tell me after an update", "Shows a notification when a new version was installed.", Toggle("update_banner")),
            ]
        }
        _ => vec![
            head(&format!("Rusted {}", crate::update::VERSION)),
            row("A lightweight desktop for Windows", "Menu bar, Dock, Search, desktop, System Settings, Files, Notes, Photos, Media Player, Task Manager and more in one small program written in Rust.", Info),
            row("Emergency key", "Ctrl+Alt+Shift+E closes Rusted and starts Explorer again.", Info),
            row("Settings file", "All settings are stored in %APPDATA%\\Rusted.", Button(B_FOLDER, "Show")),
            row("Uninstall", "Use Settings > Apps > Installed apps in Windows. Everything Rusted changed is restored.", Info),
        ],
    }
}

fn picture_label() -> String {
    let p = cfg::s("desktop_image");
    if p.is_empty() {
        "No picture chosen.".into()
    } else {
        p
    }
}

fn custom_on(id: u32) -> bool {
    match id {
        C_STARTUP => crate::reg::sz(crate::reg::Root::Cu, RUN, "Rusted").is_some(),
        C_SHELL => crate::startup::installed(),
        C_ASSOC => integrate::associations_on(),
        _ => false,
    }
}

const RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";

fn fmt_value(v: f32, u: Unit) -> String {
    match u {
        Unit::Px => format!("{} px", v.round()),
        Unit::Pct => format!("{}%", (v * 100.0).round()),
        Unit::Times => format!("{v:.2}\u{00D7}").replace(".00", ".0"),
        Unit::Rows => format!("{}", v.round()),
        Unit::Ms => format!("{} ms", v.round()),
    }
}

/// Changing a value: save, then tell every Rusted window
fn set(key: &str, v: &str) {
    cfg::set(key, v);
    cfg::notify();
}

struct Settings {
    hwnd: HWND,
    page: usize,
    scroll: f32,
    scroll_to: f32,
    pull: f32,
    last: std::time::Instant,
    /// picture under the pointer, and since when
    play: Option<(u32, std::time::Instant)>,
    content_h: f32,
    hits: Hits,
    hover: Option<u32>,
    drag: Option<(usize, f32, f32)>,
    rows: Vec<Row>,
    /// slider geometry by row: (x, width)
    sliders: Vec<(usize, f32, f32)>,
    fonts: Vec<String>,
    tracking: bool,
    /// sidebar selection glides from item to item; pages fade in
    pill: f32,
    pill_to: f32,
    fade: f32,
}

impl Settings {
    fn go(&mut self, p: usize) {
        if p != self.page {
            self.fade = 0.0;
        }
        self.page = p;
        self.scroll = 0.0;
        self.scroll_to = 0.0;
        self.pull = 0.0;
        self.rows = page(p);
        crate::ctx::animate();
        appkit::redraw(self.hwnd);
    }

    fn slider_value(&self, r: usize, mx: f32) {
        let Some(&(_, sx, sw)) = self.sliders.iter().find(|s| s.0 == r) else { return };
        let Some(Row { ctl: Ctl::Slider(key, min, max, step, _), .. }) = self.rows.get(r) else { return };
        let t = ((mx - sx) / sw).clamp(0.0, 1.0);
        let v = min + (max - min) * t;
        let v = ((v / step).round() * step).clamp(*min, *max);
        let txt = if *step >= 1.0 { format!("{}", v.round()) } else { format!("{:.2}", v) };
        if cfg::s(key) != txt {
            set(key, &txt);
        }
    }

    fn custom(&mut self, id: u32) {
        let on = !custom_on(id);
        match id {
            C_STARTUP => {
                cfg::set("autostart", if on { "1" } else { "0" });
                crate::startup::autostart(on);
            }
            C_SHELL => {
                let q = if on {
                    "Rusted will replace Explorer the next time you sign in.\n\nIf anything goes wrong, press Ctrl+Alt+Shift+E to start Explorer again. Do you want to continue?"
                } else {
                    "Explorer will be the shell again the next time you sign in. Do you want to continue?"
                };
                if appkit::ask(self.hwnd, q) {
                    crate::startup::install(on);
                    if on {
                        // Rusted starts as the shell, so the separate startup entry is not needed
                        crate::reg::delete_value(crate::reg::Root::Cu, RUN, "Rusted");
                    }
                }
            }
            C_ASSOC => integrate::associations(on),
            _ => {}
        }
        appkit::redraw(self.hwnd);
    }

    fn button(&mut self, id: u32) {
        match id {
            B_RESET => {
                if appkit::ask(self.hwnd, "Are you sure you want to reset all Rusted settings to their default values?") {
                    cfg::reset_all();
                    cfg::notify();
                }
            }
            B_DEFAULTS => ctx::open_args("rusted:system", "ms-settings:defaultapps"),
            B_PERSONALIZE => ctx::open_args("rusted:system", "personalization"),
            B_UPDATE => {
                crate::update::press(self.hwnd);
                self.rows = page(self.page);
            }
            B_NEWS => ctx::open(&crate::update::page()),
            B_TWEAKS => ctx::open("rusted:tweaks"),
            B_FOLDER => ctx::open(&cfg::dir().to_string_lossy()),
            B_PICTURE => {
                let f = [("Pictures", "*.jpg;*.jpeg;*.png;*.bmp;*.gif;*.webp;*.tif;*.tiff;*.jfif"), ("All Files", "*.*")];
                if let Some(p) = appkit::open_file(self.hwnd, &f) {
                    cfg::set("desktop_image", &p);
                    set("desktop_source", "image");
                    self.rows = page(self.page);
                }
            }
            B_WALLPAPER => {
                let p = cfg::s("desktop_image");
                if p.is_empty() {
                    appkit::warn(self.hwnd, "Choose a picture first.");
                } else {
                    set_windows_wallpaper(&p, &cfg::s("desktop_fit"));
                }
            }
            B_ADD_PIN => self.add_pin(),
            B_COPY_TASKBAR => {
                let found = crate::dock::taskbar_pins();
                if found.is_empty() {
                    appkit::warn(self.hwnd, "No apps are pinned to the Windows taskbar.");
                } else if appkit::ask(self.hwnd, &format!("Replace the Dock's pinned apps with the {} apps pinned to the Windows taskbar?", found.len())) {
                    crate::dock::save_pins(&found);
                    cfg::notify();
                }
            }
            B_RESET_PINS => {
                if appkit::ask(self.hwnd, "Restore the default apps in the Dock?") {
                    let apps = ctx::apps();
                    let pins: Vec<(String, String)> = crate::dock::DEFAULT_PINS
                        .iter()
                        .filter_map(|id| apps.iter().find(|a| a.id.eq_ignore_ascii_case(id)).map(|a| (a.id.clone(), a.name.clone())))
                        .collect();
                    crate::dock::save_pins(&pins);
                    cfg::notify();
                }
            }
            _ => {}
        }
        appkit::redraw(self.hwnd);
    }

    fn add_pin(&mut self) {
        let apps = ctx::apps();
        let pins = crate::dock::load_pins().unwrap_or_default();
        let list: Vec<&crate::apps::AppEntry> = apps.iter().filter(|a| !pins.iter().any(|p| p.0.eq_ignore_ascii_case(&a.id))).collect();
        if list.is_empty() {
            return;
        }
        let names: Vec<String> = list.iter().map(|a| a.name.clone()).collect();
        let e: Vec<Entry> = names.iter().enumerate().map(|(i, n)| Entry::Item(i + 1, n.as_str())).collect();
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
        }
        let id = menu::show(&e, p.x, p.y, false);
        if id > 0 {
            let a = list[id - 1];
            let mut pins = pins;
            pins.push((a.id.clone(), a.name.clone()));
            crate::dock::save_pins(&pins);
            cfg::notify();
        }
    }

    fn pin_action(&mut self, idx: usize, action: u32) {
        let mut pins = crate::dock::load_pins().unwrap_or_default();
        if idx >= pins.len() {
            return;
        }
        match action {
            0 if idx > 0 => pins.swap(idx, idx - 1),
            1 if idx + 1 < pins.len() => pins.swap(idx, idx + 1),
            2 => {
                pins.remove(idx);
            }
            _ => return,
        }
        crate::dock::save_pins(&pins);
        cfg::notify();
        appkit::redraw(self.hwnd);
    }

    fn choose_font(&mut self, key: &'static str) {
        if self.fonts.is_empty() {
            self.fonts = gfx::font_families();
        }
        let popular = if key == "notes_font" {
            vec!["Cascadia Mono", "Cascadia Code", "Consolas", "Lucida Console", "Courier New", "Segoe UI Variable Text", "Segoe UI"]
        } else {
            vec!["Segoe UI Variable Text", "Segoe UI", "Inter", "Bahnschrift", "Arial", "Verdana", "Tahoma", "Calibri", "Georgia", "Cascadia Code"]
        };
        let popular: Vec<String> = popular.into_iter().filter(|p| self.fonts.iter().any(|f| f.eq_ignore_ascii_case(p))).map(String::from).collect();
        let all: Vec<String> = popular.iter().cloned().chain(self.fonts.iter().cloned()).collect();
        let mut e: Vec<Entry> = Vec::new();
        for (i, n) in all.iter().enumerate() {
            if i == popular.len() && !popular.is_empty() {
                e.push(Entry::Sep);
            }
            e.push(Entry::Item(i + 1, n.as_str()));
        }
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
        }
        let id = menu::show(&e, p.x, p.y, false);
        if id > 0 {
            set(key, &all[id - 1]);
        }
    }

    fn click(&mut self, id: u32) {
        crate::integrate::log(&format!("settings click {id}"));
        if (H_PAGE..H_PAGE + PAGES.len() as u32).contains(&id) {
            self.go((id - H_PAGE) as usize);
            return;
        }
        if id == H_ROW + 9000 {
            self.button(B_ADD_PIN);
            return;
        }
        if id == H_ROW + 9001 {
            self.button(B_RESET_PINS);
            return;
        }
        if id >= H_PIN {
            let n = id - H_PIN;
            self.pin_action((n / 10) as usize, n % 10);
            return;
        }
        if id >= H_OPT {
            let n = id - H_OPT;
            let (r, o) = ((n / 100) as usize, (n % 100) as usize);
            match self.rows.get(r).map(|r| r.ctl.clone()) {
                Some(Ctl::Seg(key, opts) | Ctl::Pics(key, opts)) => set(key, opts[o].0),
                Some(Ctl::Swatch(key, list)) => {
                    if key.starts_with("pointer_") {
                        cfg::set("pointer_style", "custom");
                    }
                    set(key, &format!("{:06x}", list[o].0))
                }
                _ => {}
            }
            return;
        }
        if id >= H_ROW {
            let r = (id - H_ROW) as usize;
            match self.rows.get(r).map(|r| r.ctl.clone()) {
                Some(Ctl::Toggle(key)) => set(key, if cfg::b(key) { "0" } else { "1" }),
                Some(Ctl::Custom(c)) => self.custom(c),
                Some(Ctl::Button(b, _)) => self.button(b),
                Some(Ctl::Font(key)) => self.choose_font(key),
                _ => {}
            }
        }
    }

    fn max_scroll(&self, h: f32) -> f32 {
        (self.content_h - h + 40.0).max(0.0)
    }
}

/// Set the Windows desktop wallpaper and how it is fitted
fn set_windows_wallpaper(path: &str, fit: &str) {
    let style = match fit {
        "fit" => "6",
        "stretch" => "2",
        "center" => "0",
        _ => "10",
    };
    crate::reg::set_sz(crate::reg::Root::Cu, "Control Panel\\Desktop", "WallpaperStyle", style);
    crate::reg::set_sz(crate::reg::Root::Cu, "Control Panel\\Desktop", "TileWallpaper", "0");
    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let _ = SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, Some(wide.as_ptr() as _), SPIF_UPDATEINIFILE | SPIF_SENDCHANGE);
    }
}

impl Settings {
    fn glide(&mut self) -> bool {
        let dt = self.last.elapsed().as_secs_f32().min(0.05);
        self.last = std::time::Instant::now();
        let mut more = crate::ui::approach(&mut self.pill, self.pill_to, 16.0, dt);
        more |= crate::ui::approach(&mut self.fade, 1.0, 7.0, dt);
        more |= crate::ui::approach(&mut self.pull, 0.0, 9.0, dt);
        if cfg::anim("anim_scroll") {
            more |= crate::ui::approach(&mut self.scroll, self.scroll_to + self.pull, 16.0, dt);
        } else {
            self.scroll = self.scroll_to;
        }
        if !cfg::anim("anim_pages") {
            self.fade = 1.0;
        }
        more |= self.play.is_some();
        more
    }
}

impl App for Settings {
    fn tick(&mut self) -> bool {
        self.glide()
    }

    fn render(&mut self, s: &mut Surface, w: f32, h: f32) {
        self.hits.clear();
        self.sliders.clear();
        s.rrect(0.0, 0.0, w, h, 0.0, BG);
        // sidebar
        appkit::note_side(SIDE_W);
        s.rrect(0.0, 0.0, SIDE_W, h, 0.0, SIDEBAR);
        s.line(SIDE_W - 0.5, 0.0, SIDE_W - 0.5, h, LINE, 1.0);
        icons::draw(s, Kind::Settings, 20.0, 18.0, 34.0);
        s.text("Rusted Settings", 62.0, 18.0, SIDE_W - 70.0, 34.0, 16.0, 700, FG, Align::L);
        let mut y = 72.0;
        for (i, (name, g, c0, c1, _)) in PAGES.iter().enumerate() {
            if matches!(*name, "Files" | "Updates") {
                y += 10.0;
            }
            let sel = i == self.page;
            let hv = self.hover == Some(H_PAGE + i as u32);
            if sel {
                self.pill_to = y;
                if self.pill < 1.0 {
                    self.pill = y;
                }
                let py = self.pill;
                s.rrect(10.0, py, SIDE_W - 20.0, 32.0, 8.0, alpha(FG, 0.13));
            } else if hv {
                s.rrect(10.0, y, SIDE_W - 20.0, 32.0, 8.0, alpha(FG, 0.06));
            }
            tile(s, *g, *c0, *c1, 18.0, y + 4.5, 23.0);
            s.text(name, 54.0, y, SIDE_W - 64.0, 32.0, 13.5, if sel { 600 } else { 400 }, FG, Align::L);
            self.hits.add(H_PAGE + i as u32, 10.0, y, SIDE_W - 20.0, 32.0);
            y += 33.0;
        }

        // content
        let x0 = SIDE_W + PAD;
        let cw = (w - x0 - PAD).min(820.0);
        let x0 = x0 + ((w - SIDE_W - PAD * 2.0) - cw).max(0.0) / 2.0;
        s.clip(SIDE_W, 0.0, w - SIDE_W, h);
        let e = 1.0 - (1.0 - self.fade).powi(3);
        s.opacity = 0.25 + 0.75 * e;
        let (name, g, c0, c1, about) = PAGES[self.page];
        let mut y = 24.0 - self.scroll + (1.0 - e) * 14.0;
        // soft light in the color of the page
        s.raw = true;
        let glow = alpha(rgb(c0), if cfg::light() { 0.20 } else { 0.13 });
        s.grad(SIDE_W, -self.scroll, w - SIDE_W, 92.0, 0.0, glow, alpha(glow, 0.0));
        s.raw = false;
        tile(s, g, c0, c1, x0, y, 50.0);
        s.text(name, x0 + 64.0, y - 1.0, cw - 64.0, 32.0, 25.0, 700, FG, Align::L);
        s.text(about, x0 + 64.0, y + 29.0, cw - 64.0, 20.0, 13.0, 400, DIM, Align::L);
        y += 72.0;
        // the live desktop stays in view while the options scroll below it
        let live = crate::preview::has(name);
        let top = y;
        let stay = h > 560.0;
        if live {
            y += crate::preview::HEIGHT + 22.0;
        }
        let boxes = self.arrange(s, x0, &mut y, cw);
        for (r, bx, by, bw, rh) in boxes {
            let (x0, y, cw) = (bx, by, bw);
            if by > h || by + rh < 0.0 {
                continue;
            }
            let (title, desc, ctl) = {
                let row = &self.rows[r];
                (row.title.clone(), row.desc.clone(), row.ctl.clone())
            };
            match ctl {
                Ctl::Heading => {
                    s.text(&title, x0 + 4.0, y, cw, 24.0, 13.5, 600, FG, Align::L);
                    continue;
                }
                Ctl::Pins => {
                    self.render_pins(s, x0, y, cw);
                    continue;
                }
                Ctl::Pics(key, opts) => {
                    s.text(&title, x0 + 18.0, y + 12.0, cw - 36.0, 22.0, 14.0, 500, FG, Align::L);
                    if !desc.is_empty() {
                        s.text_block(&desc, x0 + 18.0, y + 34.0, cw - 36.0, 12.5, 400, DIM, true);
                    }
                    let cur = cfg::s(key);
                    let (pw, gap) = pic_size(cw, opts.len());
                    let per = pics_per_row(cw, opts.len());
                    let first = y + rh - pics_h(cw, opts.len());
                    for (o, (val, label)) in opts.iter().enumerate() {
                        let px = x0 + 18.0 + (o % per) as f32 * (pw + gap);
                        let py = first + (o / per) as f32 * (PIC_H + 38.0);
                        let id = H_OPT + r as u32 * 100 + o as u32;
                        let on = *val == cur;
                        crate::preview::choice(s, key, val, px, py, pw, PIC_H, self.play.filter(|p| p.0 == id).map(|p| p.1.elapsed().as_secs_f32()));
                        s.raw = true;
                        if on {
                            s.rrect_line(px - 3.0, py - 3.0, pw + 6.0, PIC_H + 6.0, 11.0, gfx::accent(), 2.5);
                        } else if self.hover == Some(id) {
                            s.rrect_line(px - 3.0, py - 3.0, pw + 6.0, PIC_H + 6.0, 11.0, gfx::themed(alpha(FG, 0.28)), 2.0);
                        }
                        s.raw = false;
                        s.text(label, px, py + PIC_H + 6.0, pw, 20.0, 12.5, if on { 600 } else { 400 }, if on { FG } else { DIM }, Align::C);
                        self.hits.add(id, px, py, pw, PIC_H + 26.0);
                    }
                    continue;
                }
                _ => {}
            }
            let ctl_w = ctl_width(s, &ctl, cw);
            let tw = text_width(cw, ctl_w);
            let ty = if desc.is_empty() { y } else { y + 12.0 };
            s.text(&title, x0 + 18.0, ty, tw, if desc.is_empty() { rh } else { 22.0 }, 14.0, 500, FG, Align::L);
            if !desc.is_empty() {
                s.text_block(&desc, x0 + 18.0, y + 34.0, tw, 12.5, 400, DIM, true);
            }
            let cx = x0 + cw - 18.0 - ctl_w;
            let cy = y + rh / 2.0;
            let id = H_ROW + r as u32;
            let hv = self.hover == Some(id);
            match ctl {
                Ctl::Toggle(key) => {
                    let on = key == "anim_on" || PAGES[self.page].0 != "Animation" || cfg::b("anim_on");
                    let op = s.opacity;
                    appkit::switch(s, key, cx + 4.0, cy - 12.0, cfg::b(key), on);
                    s.opacity = op;
                    self.hits.add(id, x0, y, cw, rh);
                }
                Ctl::Custom(c) => {
                    let op = s.opacity;
                    appkit::switch(s, &title, cx + 4.0, cy - 12.0, custom_on(c), true);
                    s.opacity = op;
                    self.hits.add(id, x0, y, cw, rh);
                }
                Ctl::Seg(key, opts) => {
                    let cur = cfg::s(key);
                    let sel = opts.iter().position(|o| o.0 == cur).unwrap_or(usize::MAX);
                    let labels: Vec<&str> = opts.iter().map(|o| o.1).collect();
                    let hover = self.hover.filter(|h| *h >= H_OPT + r as u32 * 100 && *h < H_OPT + r as u32 * 100 + 100).map(|h| (h - H_OPT - r as u32 * 100) as usize);
                    appkit::segmented(s, cx, cy - 14.0, ctl_w, &labels, sel, hover);
                    let sw = ctl_w / opts.len() as f32;
                    for o in 0..opts.len() {
                        self.hits.add(H_OPT + r as u32 * 100 + o as u32, cx + sw * o as f32, cy - 14.0, sw, 28.0);
                    }
                }
                Ctl::Slider(key, min, max, _, unit) => {
                    let v = cfg::f(key).clamp(min, max);
                    let sw = ctl_w - 70.0;
                    appkit::slider(s, cx, cy - 12.0, sw, (v - min) / (max - min), hv || self.drag.map(|d| d.0) == Some(r));
                    s.text(&fmt_value(v, unit), cx + sw + 10.0, cy - 12.0, 60.0, 24.0, 12.5, 500, DIM, Align::R);
                    self.sliders.push((r, cx, sw));
                    self.hits.add(id, cx - 10.0, cy - 16.0, sw + 20.0, 32.0);
                }
                Ctl::Swatch(key, list) => {
                    let cur = cfg::hex(key);
                    for (o, (c, _)) in list.iter().enumerate() {
                        let sx = cx + o as f32 * 30.0 + 13.0;
                        if *c == cur {
                            s.circle(sx, cy, 13.0, alpha(FG, 0.9));
                            s.circle(sx, cy, 11.5, BG);
                        }
                        s.raw = true;
                        s.circle(sx, cy, if *c == cur { 9.0 } else { 10.0 }, rgb(*c));
                        s.raw = false;
                        self.hits.add(H_OPT + r as u32 * 100 + o as u32, sx - 13.0, cy - 13.0, 26.0, 26.0);
                    }
                }
                Ctl::Font(key) => {
                    let name = cfg::s(key);
                    s.rrect(cx, cy - 15.0, ctl_w, 30.0, 7.0, alpha(FG, if hv { 0.14 } else { 0.09 }));
                    s.text(&name, cx + 12.0, cy - 15.0, ctl_w - 40.0, 30.0, 13.0, 400, FG, Align::L);
                    s.glyph('\u{E70D}', cx + ctl_w - 30.0, cy - 15.0, 24.0, 30.0, 10.0, DIM);
                    self.hits.add(id, cx, cy - 15.0, ctl_w, 30.0);
                }
                Ctl::Button(_, label) => {
                    appkit::button(s, cx, cy - 15.0, ctl_w, 30.0, label, hv, false, true);
                    self.hits.add(id, cx, cy - 15.0, ctl_w, 30.0);
                }
                _ => {}
            }
        }
        self.content_h = y + self.scroll;
        if live {
            let ph = crate::preview::HEIGHT;
            let py = if stay { top.max(14.0) } else { top };
            if py > top {
                s.rrect(SIDE_W, 0.0, w - SIDE_W, py + ph + 14.0, 0.0, BG);
                s.line(SIDE_W, py + ph + 13.5, w, py + ph + 13.5, LINE, 1.0);
            }
            if py + ph > 0.0 {
                // options behind the picture cannot be clicked
                self.hits.add(0, SIDE_W, py - 14.0, w - SIDE_W, ph + 28.0);
                let row = self.drag.map(|d| d.0).or(self.hover.filter(|i| (H_ROW..H_ROW + 1000).contains(i)).map(|i| (i - H_ROW) as usize));
                let bump = cfg::b("dock_magnify") && matches!(row.and_then(|r| self.rows.get(r)).map(|r| &r.ctl), Some(Ctl::Slider("dock_mag_size", ..) | Ctl::Toggle("dock_magnify")));
                crate::preview::draw(s, name, x0, py, cw, ph, bump);
            }
        }
        s.opacity = 1.0;
        s.unclip();
    }

    fn handle(&mut self, hwnd: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match m {
            WM_MOUSEMOVE => {
                let (x, y) = appkit::mouse(lp);
                if !self.tracking {
                    let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                    unsafe {
                        let _ = TrackMouseEvent(&mut t);
                    }
                    self.tracking = true;
                }
                if let Some((r, _, _)) = self.drag {
                    self.slider_value(r, x);
                    appkit::redraw(hwnd);
                    return Some(LRESULT(0));
                }
                let h = self.hits.at(x, y);
                if h != self.hover {
                    self.hover = h;
                    // the pictures of the minimize effects play under the pointer
                    let film = h.filter(|h| (H_OPT..H_PIN).contains(h)).filter(|h| matches!(self.rows.get(((h - H_OPT) / 100) as usize).map(|r| &r.ctl), Some(Ctl::Pics("anim_minimize", _))));
                    self.play = film.map(|f| (f, std::time::Instant::now()));
                    if film.is_some() {
                        ctx::animate();
                    }
                    appkit::redraw(hwnd);
                }
                Some(LRESULT(0))
            }
            WM_MOUSELEAVE => {
                self.tracking = false;
                self.play = None;
                if self.hover.take().is_some() {
                    appkit::redraw(hwnd);
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONDOWN => {
                let (x, y) = appkit::mouse(lp);
                if let Some(id) = self.hits.at(x, y) {
                    if id >= H_ROW && id < H_OPT {
                        let r = (id - H_ROW) as usize;
                        if let Some(Row { ctl: Ctl::Slider(..), .. }) = self.rows.get(r) {
                            self.drag = Some((r, x, y));
                            unsafe {
                                SetCapture(hwnd);
                            }
                            self.slider_value(r, x);
                            appkit::redraw(hwnd);
                        }
                    }
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                let (x, y) = appkit::mouse(lp);
                crate::integrate::log(&format!("settings up {x},{y} hit={:?} drag={:?}", self.hits.at(x, y), self.drag));
                if self.drag.take().is_some() {
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    appkit::redraw(hwnd);
                    return Some(LRESULT(0));
                }
                if let Some(id) = self.hits.at(x, y) {
                    self.click(id);
                    appkit::redraw(hwnd);
                }
                Some(LRESULT(0))
            }
            WM_MOUSEWHEEL => {
                let d = ((wp.0 >> 16) & 0xffff) as i16 as f32 / 120.0;
                let h = appkit::content_size(hwnd).1;
                let (to, max) = (self.scroll_to - d * 84.0, self.max_scroll(h));
                self.scroll_to = to.clamp(0.0, max);
                self.pull = crate::ui::rubber(self.pull, to - self.scroll_to, max);
                self.last = std::time::Instant::now();
                ctx::animate();
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            ctx::WM_APPS => {
                if PAGES[self.page].0 == "Updates" {
                    self.rows = page(self.page);
                }
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_KEYDOWN => {
                use windows::Win32::UI::Input::KeyboardAndMouse::*;
                let vk = VIRTUAL_KEY(wp.0 as u16);
                match vk {
                    VK_DOWN if self.page + 1 < PAGES.len() => self.go(self.page + 1),
                    VK_UP if self.page > 0 => self.go(self.page - 1),
                    VK_ESCAPE => unsafe {
                        let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                    },
                    _ => {}
                }
                Some(LRESULT(0))
            }
            _ => None,
        }
    }

    fn settings_changed(&mut self, hwnd: HWND) {
        self.rows = page(self.page);
        appkit::redraw(hwnd);
    }
}

/// Rounded icon of a page
fn tile(s: &mut Surface, g: char, c0: u32, c1: u32, x: f32, y: f32, size: f32) {
    let raw = s.raw;
    s.raw = true;
    s.grad(x, y, size, size, size * 0.27, rgb(c0), rgb(c1));
    s.rrect_line(x + 0.5, y + 0.5, size - 1.0, size - 1.0, size * 0.27, (1.0, 1.0, 1.0, 0.16), 1.0);
    s.glyph(g, x, y, size, size, (size * 0.5).round(), rgb(0xffffff));
    s.raw = raw;
}

const PIC_H: f32 = 68.0;

/// Width of one picture and the space between two
fn pic_size(cw: f32, n: usize) -> (f32, f32) {
    let gap = 14.0;
    let n = pics_per_row(cw, n) as f32;
    (((cw - 36.0 - gap * (n - 1.0)) / n).min(136.0), gap)
}

fn pics_per_row(cw: f32, n: usize) -> usize {
    if n <= 6 { n } else { ((cw - 22.0) / 110.0).floor().clamp(3.0, 7.0) as usize }
}

fn pics_h(cw: f32, n: usize) -> f32 {
    n.div_ceil(pics_per_row(cw, n)) as f32 * (PIC_H + 38.0)
}

/// The control's width decides how much room the text gets
fn ctl_width(s: &mut Surface, ctl: &Ctl, cw: f32) -> f32 {
    match ctl {
        Ctl::Toggle(_) | Ctl::Custom(_) => 44.0,
        Ctl::Seg(_, o) => (o.len() as f32 * 84.0).min(cw * 0.55),
        Ctl::Slider(..) => 300.0_f32.min(cw * 0.55),
        Ctl::Swatch(_, l) => l.len() as f32 * 30.0,
        Ctl::Font(_) => 230.0,
        Ctl::Button(_, label) => s.measure(label, 13.0, 500) + 36.0,
        _ => 0.0,
    }
}

fn text_width(cw: f32, ctl_w: f32) -> f32 {
    (cw - ctl_w - 56.0).max(130.0)
}

impl Settings {
    /// Place the rows: every section is one card with thin lines between its rows; short switches
    /// share a line when there is room. Draws the cards; returns (row, x, y, width, height).
    fn arrange(&self, s: &mut Surface, x0: f32, y: &mut f32, cw: f32) -> Vec<(usize, f32, f32, f32, f32)> {
        let mut out = Vec::new();
        let mut card: Option<f32> = None;
        let close = |s: &mut Surface, card: &mut Option<f32>, y: f32| {
            if let Some(t) = card.take() {
                s.rrect(x0, t, cw, y - t, 12.0, alpha(FG, 0.045));
                s.rrect_line(x0 + 0.5, t + 0.5, cw - 1.0, y - t - 1.0, 12.0, alpha(FG, 0.06), 1.0);
            }
        };
        let short = |r: usize| matches!(self.rows.get(r), Some(Row { desc, ctl: Ctl::Toggle(_), .. }) if desc.is_empty());
        let mut lines: Vec<(f32, f32, f32, f32)> = Vec::new();
        let mut r = 0;
        while r < self.rows.len() {
            let row = &self.rows[r];
            match &row.ctl {
                // the page title says it already
                Ctl::Heading if r == 0 && row.title == PAGES[self.page].0 => {
                    r += 1;
                    continue;
                }
                Ctl::Heading => {
                    close(s, &mut card, *y);
                    *y += if r == 0 { 0.0 } else { 20.0 };
                    out.push((r, x0, *y, cw, 24.0));
                    *y += 32.0;
                    r += 1;
                    continue;
                }
                Ctl::Pins => {
                    close(s, &mut card, *y);
                    *y += 10.0;
                    let h = crate::dock::load_pins().unwrap_or_default().len() as f32 * 44.0 + 64.0;
                    out.push((r, x0, *y, cw, h));
                    *y += h;
                    r += 1;
                    continue;
                }
                _ => {}
            }
            if card.is_none() {
                card = Some(*y);
            } else {
                lines.push((x0 + 18.0, *y, x0 + cw - 18.0, *y));
            }
            if cw >= 560.0 && short(r) && short(r + 1) {
                let half = cw / 2.0;
                out.push((r, x0, *y, half, 48.0));
                out.push((r + 1, x0 + half, *y, half, 48.0));
                lines.push((x0 + half, *y + 12.0, x0 + half, *y + 36.0));
                *y += 48.0;
                r += 2;
                continue;
            }
            let h = if let Ctl::Pics(_, o) = row.ctl {
                let dh = if row.desc.is_empty() { 0.0 } else { s.text_block(&row.desc, 0.0, 0.0, cw - 36.0, 12.5, 400, DIM, false) + 4.0 };
                42.0 + dh + pics_h(cw, o.len())
            } else {
                let c = ctl_width(s, &row.ctl, cw);
                let dh = if row.desc.is_empty() { 0.0 } else { s.text_block(&row.desc, 0.0, 0.0, text_width(cw, c), 12.5, 400, DIM, false) };
                if row.desc.is_empty() { 50.0 } else { (34.0 + dh + 13.0).max(52.0) }
            };
            out.push((r, x0, *y, cw, h));
            *y += h;
            r += 1;
        }
        close(s, &mut card, *y);
        for (a, b, c, d) in lines {
            s.line(a, b, c, d, LINE, 1.0);
        }
        out
    }

    /// Dock contents: pinned apps with move and remove buttons
    fn render_pins(&mut self, s: &mut Surface, x0: f32, mut y: f32, cw: f32) -> f32 {
        let pins = crate::dock::load_pins().unwrap_or_default();
        let rh = 44.0;
        let h = pins.len() as f32 * rh + 64.0;
        s.rrect(x0, y, cw, h, 10.0, alpha(FG, 0.045));
        let top = y;
        y += 6.0;
        for (i, (id, name)) in pins.iter().enumerate() {
            let name = ctx::app_name(id).unwrap_or_else(|| name.clone());
            let launch = if let Some(k) = Kind::from_aumid(id) {
                format!("rusted:{}", k.arg())
            } else if id.contains(":\\") {
                id.clone()
            } else {
                format!("shell:AppsFolder\\{id}")
            };
            let isz = 28.0;
            let ix = x0 + 18.0;
            let iy = y + (rh - isz) / 2.0;
            if let Some(k) = Kind::from_launch(&launch) {
                icons::draw(s, k, ix, iy, isz);
            } else {
                let key = format!("p|{launch}");
                match ctx::icon(&key, &launch, 64) {
                    Some(px) => s.image(&key, &px, ix, iy, isz, isz),
                    None => gfx::placeholder(s, &name, ix, iy, isz),
                }
            }
            s.text(&name, x0 + 58.0, y, cw - 200.0, rh, 13.5, 400, FG, Align::L);
            let mut bx = x0 + cw - 18.0 - 34.0 * 3.0;
            for (a, g) in [(0u32, '\u{E70E}'), (1, '\u{E70D}'), (2, '\u{E711}')] {
                let hid = H_PIN + i as u32 * 10 + a;
                let enabled = match a {
                    0 => i > 0,
                    1 => i + 1 < pins.len(),
                    _ => true,
                };
                appkit::icon_button(s, bx, y + 7.0, 30.0, g, self.hover == Some(hid), enabled);
                if enabled {
                    self.hits.add(hid, bx, y + 7.0, 30.0, 30.0);
                }
                bx += 34.0;
            }
            y += rh;
            if i + 1 < pins.len() {
                s.line(x0 + 58.0, y, x0 + cw - 18.0, y, LINE, 1.0);
            }
        }
        // add / reset
        let by = top + h - 48.0;
        let add_w = 130.0;
        let hv_add = self.hover == Some(H_ROW + 9000);
        appkit::button(s, x0 + 18.0, by + 6.0, add_w, 30.0, "Add App\u{2026}", hv_add, true, true);
        self.hits.add(H_ROW + 9000, x0 + 18.0, by + 6.0, add_w, 30.0);
        let hv_reset = self.hover == Some(H_ROW + 9001);
        appkit::button(s, x0 + 26.0 + add_w, by + 6.0, 150.0, 30.0, "Restore Defaults", hv_reset, false, true);
        self.hits.add(H_ROW + 9001, x0 + 26.0 + add_w, by + 6.0, 150.0, 30.0);
        top + h + 4.0
    }
}

pub fn main(arg: Option<String>) {
    appkit::run(Spec { kind: Kind::Settings, title: "Rusted Settings".into(), w: 1080.0, h: 780.0, min: (760.0, 480.0), resizable: true }, |hwnd| {
        // app names and icons for the Dock contents list
        ctx::reload_apps();
        let start = arg
            .as_deref()
            .map(|a| if a == "notifications" { "menubar" } else { a })
            .and_then(|a| PAGES.iter().position(|p| p.0.to_lowercase().replace(' ', "") == a.to_lowercase().replace(' ', "")))
            .unwrap_or(0);
        let _ = HSTRING::new();
        // the page fades in
        ctx::animate();
        Box::new(Settings {
            hwnd,
            page: start,
            scroll: 0.0,
            scroll_to: 0.0,
            pull: 0.0,
            last: std::time::Instant::now(),
            play: None,
            content_h: 0.0,
            hits: Hits::default(),
            hover: None,
            drag: None,
            rows: page(start),
            sliders: Vec::new(),
            fonts: Vec::new(),
            tracking: false,
            pill: 0.0,
            pill_to: 0.0,
            fade: 0.0,
        })
    });
}
