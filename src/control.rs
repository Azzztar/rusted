//! Control Panel: the classic Windows tools, sorted into categories as colored tiles with search.
//! Tiles open the matching Rusted app when there is one, otherwise the Windows tool itself.
use crate::appkit::{self, App, Spec, BG};
use crate::ctx;
use crate::gfx::{alpha, rgb, Align, Surface, DIM, FG};
use crate::icons::{self, Kind};
use crate::ui::{self, Input, Kit, T_BODY, T_SMALL};
use windows::Win32::Foundation::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy)]
enum Run {
    /// rusted app and argument
    Rusted(&'static str, &'static str),
    /// program and arguments
    Cmd(&'static str, &'static str),
    /// ms-settings: or shell link, opened by Windows itself
    Native(&'static str),
}

struct Tool {
    name: &'static str,
    desc: &'static str,
    glyph: char,
    color: u32,
    run: Run,
}

const fn t(name: &'static str, desc: &'static str, glyph: char, color: u32, run: Run) -> Tool {
    Tool { name, desc, glyph, color, run }
}

const CATS: &[(&str, &[Tool])] = &[
    (
        "System and Security",
        &[
            t("System", "About this PC, Windows version and tools", '\u{E770}', 0x0a84ff, Run::Rusted("system", "system")),
            t("Device Manager", "Hardware and drivers", '\u{E772}', 0xff9f0a, Run::Rusted("devices", "")),
            t("Task Manager", "Apps, processes and performance", '\u{E9D9}', 0x32ade6, Run::Rusted("taskmgr", "")),
            t("Power Options", "Power plans and lid and button actions", '\u{EBA6}', 0x30d158, Run::Cmd("control.exe", "powercfg.cpl")),
            t("Windows Security", "Virus protection and firewall", '\u{E83D}', 0x30d158, Run::Native("windowsdefender:")),
            t("Windows Defender Firewall", "Allow apps through the firewall", '\u{E785}', 0xff453a, Run::Cmd("control.exe", "firewall.cpl")),
            t("Advanced System Settings", "Performance, user profiles and startup", '\u{E90F}', 0x8e8e93, Run::Cmd("SystemPropertiesAdvanced.exe", "")),
            t("Environment Variables", "PATH and other variables", '\u{E943}', 0x5e5ce6, Run::Cmd("rundll32.exe", "sysdm.cpl,EditEnvironmentVariables")),
            t("Recovery", "Restore points and system restore", '\u{E777}', 0xff9f0a, Run::Cmd("rstrui.exe", "")),
        ],
    ),
    (
        "Network and Internet",
        &[
            t("Network Connections", "Ethernet, Wi-Fi and VPN adapters", '\u{E968}', 0x0a84ff, Run::Cmd("control.exe", "ncpa.cpl")),
            t("Network Status", "Connection and internet status", '\u{E701}', 0x64d2ff, Run::Rusted("system", "network")),
            t("Internet Options", "Proxy, security zones and certificates", '\u{E774}', 0x0a84ff, Run::Cmd("control.exe", "inetcpl.cpl")),
        ],
    ),
    (
        "Hardware and Sound",
        &[
            t("Sound", "Playback and recording devices", '\u{E767}', 0xff375f, Run::Cmd("control.exe", "mmsys.cpl")),
            t("Mouse", "Buttons, pointers and wheel", '\u{E962}', 0x8e8e93, Run::Cmd("control.exe", "main.cpl")),
            t("Devices and Printers", "Printers, scanners and paired devices", '\u{E749}', 0x5e5ce6, Run::Native("ms-settings:printers")),
            t("Bluetooth", "Pair and manage Bluetooth devices", '\u{E702}', 0x0a84ff, Run::Native("ms-settings:bluetooth")),
            t("Color Management", "Display color profiles", '\u{E790}', 0xbf5af2, Run::Cmd("colorcpl.exe", "")),
            t("Display", "Resolution, scale and night light", '\u{E7F4}', 0xff9f0a, Run::Native("ms-settings:display")),
        ],
    ),
    (
        "Programs",
        &[
            t("Programs and Features", "Uninstall or change apps", '\u{E71D}', 0xff375f, Run::Rusted("system", "apps")),
            t("Default Apps", "Which apps open files and links", '\u{E7AC}', 0x0a84ff, Run::Native("ms-settings:defaultapps")),
            t("Windows Features", "Turn optional features on or off", '\u{E74C}', 0x8e8e93, Run::Cmd("OptionalFeatures.exe", "")),
            t("Startup Apps", "Apps that start when you sign in", '\u{E7E8}', 0x30d158, Run::Rusted("tweaks", "startup")),
        ],
    ),
    (
        "Appearance and Personalization",
        &[
            t("Personalization", "Dark mode, colors and wallpaper", '\u{E790}', 0xbf5af2, Run::Rusted("system", "personalization")),
            t("Rusted Settings", "Menu bar, Dock, themes and fonts", '\u{E713}', 0x8e5cff, Run::Rusted("settings", "")),
            t("File Explorer Options", "Views, hidden files and search", '\u{E8B7}', 0xffb340, Run::Cmd("control.exe", "folders")),
            t("Fonts", "Installed fonts", '\u{E8D2}', 0x8e8e93, Run::Cmd("control.exe", "fonts")),
            t("Accessibility", "Text size, contrast and narrator", '\u{E776}', 0x0a84ff, Run::Native("ms-settings:easeofaccess")),
        ],
    ),
    (
        "User Accounts",
        &[
            t("Your Account", "Name, picture and sign-in", '\u{E77B}', 0x64d2ff, Run::Rusted("system", "accounts")),
            t("User Accounts (Advanced)", "Users, groups and passwords", '\u{E716}', 0x5e5ce6, Run::Cmd("netplwiz.exe", "")),
            t("Credential Manager", "Saved passwords for sites and networks", '\u{E8D7}', 0xff9f0a, Run::Cmd("control.exe", "/name Microsoft.CredentialManager")),
        ],
    ),
    (
        "Clock and Region",
        &[
            t("Date and Time", "Time zone and clock", '\u{E775}', 0x5e5ce6, Run::Cmd("control.exe", "timedate.cpl")),
            t("Region", "Formats for dates, times and numbers", '\u{E774}', 0x30d158, Run::Cmd("control.exe", "intl.cpl")),
            t("Language", "Display and typing languages", '\u{E8C1}', 0x0a84ff, Run::Native("ms-settings:regionlanguage")),
        ],
    ),
    (
        "Windows Tools",
        &[
            t("Services", "Start, stop and configure services", '\u{E912}', 0x8e8e93, Run::Cmd("mmc.exe", "services.msc")),
            t("Event Viewer", "System and app logs", '\u{E7BA}', 0xff9f0a, Run::Cmd("mmc.exe", "eventvwr.msc")),
            t("Disk Management", "Partitions and volumes", '\u{EDA2}', 0x0a84ff, Run::Cmd("mmc.exe", "diskmgmt.msc")),
            t("Task Scheduler", "Tasks that run automatically", '\u{E823}', 0x30d158, Run::Cmd("mmc.exe", "taskschd.msc")),
            t("Registry Editor", "Advanced Windows settings", '\u{E8F1}', 0x64d2ff, Run::Cmd("regedit.exe", "")),
            t("Disk Cleanup", "Free up space", '\u{E74D}', 0xff375f, Run::Cmd("cleanmgr.exe", "")),
            t("Windows Tweaks", "Privacy, services and built-in apps", '\u{E945}', 0x30d158, Run::Rusted("tweaks", "")),
            t("Command Prompt", "Text commands", '\u{E756}', 0x3a3a3c, Run::Cmd("cmd.exe", "")),
        ],
    ),
];

const H_SEARCH: u32 = 1;
const H_TILE: u32 = 1000;

struct Control {
    hwnd: HWND,
    kit: Kit,
    search: Input,
    cols: usize,
}

fn launch(r: Run) {
    match r {
        Run::Rusted(app, arg) => {
            if arg.is_empty() {
                ctx::open(&format!("rusted:{app}"));
            } else {
                ctx::open_args(&format!("rusted:{app}"), arg);
            }
        }
        Run::Native(link) => ui::open_native(link),
        Run::Cmd(exe, args) => {
            ui::allow_native();
            use std::os::windows::process::CommandExt;
            let mut c = std::process::Command::new(exe);
            if !args.is_empty() {
                c.raw_arg(args);
            }
            if c.spawn().is_err() {
                ctx::open(exe);
            }
        }
    }
}

impl App for Control {
    fn render(&mut self, s: &mut Surface, w: f32, h: f32) {
        self.kit.hits.clear();
        s.rrect(0.0, 0.0, w, h, 0.0, BG);
        let pad = 40.0;
        let cw = (w - pad * 2.0).min(1120.0);
        let x0 = (w - cw) / 2.0;
        self.kit.view_h = h;
        let mut y = 26.0 - self.kit.scroll;
        // header
        icons::draw(s, Kind::Control, x0, y + 2.0, 44.0);
        s.text("Control Panel", x0 + 58.0, y, 400.0, 30.0, ui::T_TITLE + 4.0, 700, FG, Align::L);
        s.text("Every Windows tool in one place", x0 + 58.0, y + 28.0, 400.0, 20.0, T_SMALL, 400, DIM, Align::L);
        let sw = 300.0f32.min(cw * 0.45);
        self.search.draw(s, x0 + cw - sw, y + 6.0, sw, 36.0, "Search Control Panel", self.kit.fade(H_SEARCH));
        self.kit.hits.add(H_SEARCH, x0 + cw - sw, y + 6.0, sw, 36.0);
        y += 76.0 + self.kit.rise();

        let gap = 12.0;
        let cols = ((cw + gap) / (250.0 + gap)).floor().max(1.0) as usize;
        self.cols = cols;
        let tw = (cw - gap * (cols - 1) as f32) / cols as f32;
        let th = 74.0;
        let q = self.search.text.to_lowercase();
        let mut any = false;
        self.kit.content_begin(s);
        let mut n = 0u32;
        for (cat, tools) in CATS {
            let list: Vec<(u32, &Tool)> = tools
                .iter()
                .enumerate()
                .map(|(i, t)| (n + i as u32, t))
                .filter(|(_, t)| q.is_empty() || t.name.to_lowercase().contains(&q) || t.desc.to_lowercase().contains(&q) || cat.to_lowercase().contains(&q))
                .collect();
            n += tools.len() as u32;
            if list.is_empty() {
                continue;
            }
            any = true;
            ui::section(s, cat, x0, y, cw);
            y += 28.0;
            for (k, (idx, tool)) in list.iter().enumerate() {
                let cx = x0 + (k % cols) as f32 * (tw + gap);
                let cy = y + (k / cols) as f32 * (th + gap);
                if cy > h + 20.0 || cy + th < -20.0 {
                    continue;
                }
                let id = H_TILE + idx;
                let f = self.kit.fade(id);
                // hover: tile lifts slightly and brightens
                let lift = f * 2.0;
                if f > 0.01 {
                    s.shadow(cx, cy - lift, tw, th, 14.0, 10.0, 0.25 * f);
                }
                s.rrect(cx, cy - lift, tw, th, 14.0, alpha(FG, 0.045 + 0.05 * f));
                s.rrect_line(cx + 0.5, cy - lift + 0.5, tw - 1.0, th - 1.0, 13.5, alpha(FG, 0.05 + 0.06 * f), 1.0);
                let c = rgb(tool.color);
                s.raw = true;
                s.grad(cx + 14.0, cy - lift + 15.0, 44.0, 44.0, 12.0, (c.0 * 0.9 + 0.1, c.1 * 0.9 + 0.1, c.2 * 0.9 + 0.1, 1.0), (c.0 * 0.6, c.1 * 0.6, c.2 * 0.6, 1.0));
                s.glyph(tool.glyph, cx + 14.0, cy - lift + 15.0, 44.0, 44.0, 19.0, rgb(0xffffff));
                s.raw = false;
                s.text(tool.name, cx + 70.0, cy - lift + 16.0, tw - 84.0, 20.0, T_BODY, 600, FG, Align::L);
                s.text(tool.desc, cx + 70.0, cy - lift + 38.0, tw - 84.0, 18.0, T_SMALL, 400, DIM, Align::L);
                if let Run::Native(_) | Run::Cmd(..) = tool.run {
                    s.glyph('\u{E8A7}', cx + tw - 26.0, cy - lift + 8.0, 18.0, 18.0, 9.0, alpha(DIM, 0.6 * f));
                }
                self.kit.hits.add(id, cx, cy, tw, th);
            }
            let rows = list.len().div_ceil(cols);
            y += rows as f32 * (th + gap) + 18.0;
        }
        if !any {
            s.text("No tools match your search.", x0, y + 30.0, cw, 30.0, T_BODY, 500, DIM, Align::C);
        }
        self.kit.content_end(s);
        self.kit.content_h = y + self.kit.scroll + 30.0;
        self.kit.scrollbar(s, w - 8.0, 0.0, h);
    }

    fn tick(&mut self) -> bool {
        self.kit.tick() || self.search.focused
    }

    fn handle(&mut self, hwnd: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        if let Some(r) = self.kit.common(hwnd, m, wp, lp) {
            return Some(r);
        }
        match m {
            WM_LBUTTONDOWN => {
                self.search.focused = self.kit.clicked(lp) == Some(H_SEARCH);
                ctx::animate();
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                if let Some(id) = self.kit.clicked(lp) {
                    if id >= H_TILE {
                        let idx = (id - H_TILE) as usize;
                        if let Some(tool) = CATS.iter().flat_map(|c| c.1.iter()).nth(idx) {
                            launch(tool.run);
                        }
                    }
                }
                Some(LRESULT(0))
            }
            WM_CHAR => {
                if !self.search.focused && wp.0 >= 32 {
                    self.search.focused = true;
                }
                if self.search.key(m, wp) {
                    self.kit.scroll_to = 0.0;
                    ctx::animate();
                }
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_KEYDOWN if wp.0 == 0x0D => {
                // Enter opens the first match
                let q = self.search.text.to_lowercase();
                if !q.is_empty() {
                    if let Some(t) = CATS.iter().flat_map(|c| c.1.iter()).find(|t| t.name.to_lowercase().contains(&q) || t.desc.to_lowercase().contains(&q)) {
                        launch(t.run);
                    }
                }
                Some(LRESULT(0))
            }
            _ => None,
        }
    }

    fn settings_changed(&mut self, hwnd: HWND) {
        appkit::redraw(hwnd);
    }
}

pub fn main() {
    appkit::run(Spec { kind: Kind::Control, title: "Control Panel".into(), w: 1120.0, h: 760.0, min: (640.0, 460.0), resizable: true }, |hwnd| {
        let mut c = Control { hwnd, kit: Kit::default(), search: Input::default(), cols: 3 };
        c.kit.new_page();
        let _ = c.cols;
        Box::new(c)
    });
}
