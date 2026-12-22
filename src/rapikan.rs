//! Rapikan Windows: matikan iklan, telemetri, dan layanan yang tidak perlu, hapus app bawaan,
//! atur app startup, dan sambungkan app Rusted ke Windows. Semua lewat sakelar; perubahan baru
//! dijalankan setelah "Apply". Yang butuh admin dijalankan dalam satu proses yang ditinggikan.
use crate::appkit::{self, App, Hits, Spec, BG, LINE, SIDEBAR};
use crate::ctx;
use crate::gfx::{alpha, rgb, Align, Surface, ACCENT, DIM, FG};
use crate::icons::Kind;
use crate::reg::{self, Root};
use std::collections::HashMap;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::{WaitForSingleObject, INFINITE};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const SIDE: f32 = 230.0;
const BOTTOM: f32 = 60.0;
const WM_DONE: u32 = WM_APP + 40;
const WM_APPX: u32 = WM_APP + 41;

#[derive(Clone, Copy, PartialEq)]
enum Cat {
    Privasi,
    Tampilan,
    Layanan,
    AppBawaan,
    Startup,
}

const CATS: [(Cat, &str, char, &str); 5] = [
    (Cat::Privasi, "Privacy & Ads", '\u{E72E}', "Turn off advertising, suggestions and unnecessary data collection."),
    (Cat::Tampilan, "Appearance", '\u{E790}', "Adjust how Windows looks so it feels lighter and cleaner."),
    (Cat::Layanan, "Services", '\u{E912}', "Background services that can be turned off to make Windows lighter. Administrator permission is required."),
    (Cat::AppBawaan, "Built-in Apps", '\u{E74C}', "Remove built-in Windows apps you do not use. They can be reinstalled from the Microsoft Store."),
    (Cat::Startup, "Startup Apps", '\u{E7E8}', "Apps that start when you sign in. Turning them off makes sign-in faster."),
];

#[derive(Clone)]
#[allow(dead_code)]
enum Act {
    Dword(Root, &'static str, &'static str, u32, Option<u32>),
    Sz(Root, &'static str, &'static str, &'static str, Option<&'static str>),
    /// buat kunci dengan nilai default kosong; mati = hapus kunci induk
    KeyDefault(Root, &'static str, &'static str),
    /// (nama layanan, tipe start bawaan Windows)
    Svc(&'static str, u32),
}

#[derive(Clone)]
enum RowKind {
    Static(Vec<Act>),
    Appx(String),
    Startup { root: Root, folder: bool, name: String },
}

#[derive(Clone)]
struct Row {
    id: String,
    cat: Cat,
    title: String,
    desc: String,
    admin: bool,
    on: bool,
    want: bool,
    kind: RowKind,
}

const ADV: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced";
const CDM: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\ContentDeliveryManager";
const PERS: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";

fn static_rows() -> Vec<Row> {
    let mut v = Vec::new();
    let mut add = |id: &str, cat: Cat, title: &str, desc: &str, admin: bool, acts: Vec<Act>| {
        v.push(Row { id: id.into(), cat, title: title.into(), desc: desc.into(), admin, on: false, want: false, kind: RowKind::Static(acts) });
    };
    use Act::*;
    use Root::*;
    add("iklan", Cat::Privasi, "Turn off suggestions and ads", "App suggestions in Start, tips in Settings, lock screen ads and automatically installed promotional apps.", false, vec![
        Dword(Cu, CDM, "SystemPaneSuggestionsEnabled", 0, Some(1)),
        Dword(Cu, CDM, "SubscribedContent-338388Enabled", 0, Some(1)),
        Dword(Cu, CDM, "SubscribedContent-338389Enabled", 0, Some(1)),
        Dword(Cu, CDM, "SubscribedContent-353694Enabled", 0, Some(1)),
        Dword(Cu, CDM, "SubscribedContent-353696Enabled", 0, Some(1)),
        Dword(Cu, CDM, "SilentInstalledAppsEnabled", 0, Some(1)),
        Dword(Cu, CDM, "SoftLandingEnabled", 0, Some(1)),
        Dword(Cu, CDM, "RotatingLockScreenOverlayEnabled", 0, Some(1)),
    ]);
    add("idiklan", Cat::Privasi, "Turn off advertising ID", "Apps cannot use the advertising ID to show personalized ads.", false, vec![Dword(Cu, "Software\\Microsoft\\Windows\\CurrentVersion\\AdvertisingInfo", "Enabled", 0, Some(1))]);
    add("websearch", Cat::Privasi, "Turn off web results in Start search", "Start search only looks on this PC, without Bing.", false, vec![
        Dword(Cu, "Software\\Policies\\Microsoft\\Windows\\Explorer", "DisableSearchBoxSuggestions", 1, None),
        Dword(Cu, "Software\\Microsoft\\Windows\\CurrentVersion\\Search", "BingSearchEnabled", 0, None),
    ]);
    add("copilot", Cat::Privasi, "Turn off Copilot", "Hide and turn off Windows Copilot.", false, vec![
        Dword(Cu, "Software\\Policies\\Microsoft\\Windows\\WindowsCopilot", "TurnOffWindowsCopilot", 1, None),
        Dword(Cu, ADV, "ShowCopilotButton", 0, Some(1)),
    ]);
    add("latar", Cat::Privasi, "Turn off background apps", "Store apps do not run in the background. Notifications from some apps may be delayed.", false, vec![Dword(Cu, "Software\\Microsoft\\Windows\\CurrentVersion\\BackgroundAccessApplications", "GlobalUserDisabled", 1, Some(0))]);
    add("tailored", Cat::Privasi, "Turn off tailored experiences", "Microsoft does not use diagnostic data for tips and ads.", false, vec![Dword(Cu, "Software\\Microsoft\\Windows\\CurrentVersion\\Privacy", "TailoredExperiencesWithDiagnosticDataEnabled", 0, Some(1))]);
    add("telemetri", Cat::Privasi, "Reduce telemetry to the minimum", "Diagnostic data sent to Microsoft is reduced to the lowest level this edition of Windows allows.", true, vec![Dword(Lm, "SOFTWARE\\Policies\\Microsoft\\Windows\\DataCollection", "AllowTelemetry", 0, None)]);
    add("widgets", Cat::Privasi, "Turn off Widgets", "The news and weather board (Widgets) does not run.", true, vec![Dword(Lm, "SOFTWARE\\Policies\\Microsoft\\Dsh", "AllowNewsAndInterests", 0, None)]);
    add("aktivitas", Cat::Privasi, "Turn off activity history", "Windows does not record the apps and files you open.", true, vec![Dword(Lm, "SOFTWARE\\Policies\\Microsoft\\Windows\\System", "PublishUserActivities", 0, None)]);

    add("gelap", Cat::Tampilan, "Dark mode", "Apps and Windows use the dark theme.", false, vec![Dword(Cu, PERS, "AppsUseLightTheme", 0, Some(1)), Dword(Cu, PERS, "SystemUsesLightTheme", 0, Some(1))]);
    add("transparan", Cat::Tampilan, "Turn off transparency effects", "Slightly lighter on the GPU and battery.", false, vec![Dword(Cu, PERS, "EnableTransparency", 0, Some(1))]);
    add("menucepat", Cat::Tampilan, "Open menus without delay", "Submenus open as soon as they are hovered (Windows waits 0.4 seconds by default).", false, vec![Sz(Cu, "Control Panel\\Desktop", "MenuShowDelay", "0", Some("400"))]);
    add("ekstensi", Cat::Tampilan, "Show file name extensions", "File names are shown in full, for example photo.jpg instead of photo.", false, vec![Dword(Cu, ADV, "HideFileExt", 0, Some(1))]);
    add("tersembunyi", Cat::Tampilan, "Show hidden files", "Hidden files and folders are shown in File Explorer.", false, vec![Dword(Cu, ADV, "Hidden", 1, Some(2))]);
    add("menuklasik", Cat::Tampilan, "Classic context menu", "Windows 11 shows the full context menu without \"Show more options\". Takes effect after Explorer restarts.", false, vec![KeyDefault(
        Cu,
        "Software\\Classes\\CLSID\\{86ca1aa0-34aa-4e8b-a509-50c905bae2a2}\\InprocServer32",
        "Software\\Classes\\CLSID\\{86ca1aa0-34aa-4e8b-a509-50c905bae2a2}",
    )]);
    add("taskview", Cat::Tampilan, "Hide Task View and the search box on the taskbar", "Leaves more room on the Windows taskbar (when Explorer is used).", false, vec![
        Dword(Cu, ADV, "ShowTaskViewButton", 0, Some(1)),
        Dword(Cu, "Software\\Microsoft\\Windows\\CurrentVersion\\Search", "SearchboxTaskbarMode", 0, Some(1)),
    ]);

    let svcs = |list: Vec<(&'static str, u32)>| list.into_iter().map(|(n, d)| Act::Svc(n, d)).collect::<Vec<_>>();
    add("svc-diagtrack", Cat::Layanan, "Telemetry (Connected User Experiences)", "Sends usage data to Microsoft. Safe to turn off.", true, svcs(vec![("DiagTrack", 2), ("dmwappushservice", 3)]));
    add("svc-sysmain", Cat::Layanan, "SysMain (Superfetch)", "Preloads apps into memory. On an SSD the benefit is small and it often keeps the disk busy.", true, svcs(vec![("SysMain", 2)]));
    add("svc-wsearch", Cat::Layanan, "Windows Search indexing", "Reduces disk and CPU work. File search in Start and File Explorer becomes slower; Rusted Files is not affected.", true, svcs(vec![("WSearch", 2)]));
    add("svc-xbox", Cat::Layanan, "Xbox services", "Keep these on if you play Xbox or Game Pass games or use Game Bar.", true, svcs(vec![("XblAuthManager", 3), ("XblGameSave", 3), ("XboxNetApiSvc", 3), ("XboxGipSvc", 3)]));
    add("svc-spooler", Cat::Layanan, "Print Spooler", "Turn off if you never use a printer.", true, svcs(vec![("Spooler", 2)]));
    add("svc-fax", Cat::Layanan, "Fax", "Rarely used.", true, svcs(vec![("Fax", 3)]));
    add("svc-maps", Cat::Layanan, "Offline maps manager", "Downloads maps for the Maps app.", true, svcs(vec![("MapsBroker", 2)]));
    add("svc-wer", Cat::Layanan, "Windows Error Reporting", "Sends crash reports to Microsoft.", true, svcs(vec![("WerSvc", 3)]));
    add("svc-demo", Cat::Layanan, "Retail demo mode", "Only used on display computers in stores.", true, svcs(vec![("RetailDemo", 3)]));

    v
}

const BLOAT: [(&str, &str); 28] = [
    ("Microsoft.BingNews", "News (Microsoft News)"),
    ("Microsoft.BingWeather", "Weather"),
    ("Microsoft.BingSearch", "Bing Search"),
    ("Microsoft.GetHelp", "Get Help"),
    ("Microsoft.Getstarted", "Tips"),
    ("Microsoft.MicrosoftSolitaireCollection", "Solitaire Collection"),
    ("Microsoft.People", "People"),
    ("Microsoft.WindowsFeedbackHub", "Feedback Hub"),
    ("Clipchamp.Clipchamp", "Clipchamp"),
    ("MicrosoftTeams", "Microsoft Teams (personal)"),
    ("MSTeams", "Microsoft Teams"),
    ("Microsoft.Todos", "Microsoft To Do"),
    ("Microsoft.PowerAutomateDesktop", "Power Automate"),
    ("Microsoft.549981C3F5F10", "Cortana"),
    ("Microsoft.YourPhone", "Phone Link"),
    ("Microsoft.WindowsMaps", "Maps"),
    ("Microsoft.MicrosoftOfficeHub", "Microsoft 365 (Office)"),
    ("Microsoft.OutlookForWindows", "Outlook (new)"),
    ("Microsoft.Copilot", "Copilot"),
    ("Microsoft.ZuneVideo", "Movies & TV"),
    ("Microsoft.ZuneMusic", "Media Player"),
    ("Microsoft.WindowsSoundRecorder", "Sound Recorder"),
    ("Microsoft.MicrosoftStickyNotes", "Sticky Notes"),
    ("Microsoft.Windows.DevHome", "Dev Home"),
    ("Microsoft.GamingApp", "Xbox"),
    ("Microsoft.XboxGamingOverlay", "Xbox Game Bar"),
    ("MicrosoftCorporationII.QuickAssist", "Quick Assist"),
    ("Microsoft.WindowsAlarms", "Clock"),
];

fn startup_rows() -> Vec<Row> {
    let mut v = Vec::new();
    let approved = |root: Root, sub: &str, name: &str| -> bool {
        reg::raw(root, &format!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\{sub}"), name).map(|(_, d)| d.first().map(|b| b & 1 == 0).unwrap_or(true)).unwrap_or(true)
    };
    for root in [Root::Cu, Root::Lm] {
        for (name, cmd) in run_values(root) {
            let on = approved(root, "Run", &name);
            v.push(Row { id: format!("startup|{}|run|{}", root.tag(), name), cat: Cat::Startup, title: name.clone(), desc: cmd, admin: root == Root::Lm, on, want: on, kind: RowKind::Startup { root, folder: false, name } });
        }
    }
    for (var, root) in [("APPDATA", Root::Cu), ("PROGRAMDATA", Root::Lm)] {
        let Ok(base) = std::env::var(var) else { continue };
        let dir = std::path::Path::new(&base).join("Microsoft\\Windows\\Start Menu\\Programs\\Startup");
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.eq_ignore_ascii_case("desktop.ini") {
                continue;
            }
            let on = approved(root, "StartupFolder", &name);
            v.push(Row { id: format!("startup|{}|folder|{}", root.tag(), name), cat: Cat::Startup, title: name.trim_end_matches(".lnk").to_string(), desc: e.path().to_string_lossy().to_string(), admin: root == Root::Lm, on, want: on, kind: RowKind::Startup { root, folder: true, name } });
        }
    }
    v
}

fn run_values(root: Root) -> Vec<(String, String)> {
    use windows::Win32::System::Registry::*;
    let mut out = Vec::new();
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(root.key(), w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run"), None, KEY_READ, &mut key).is_err() {
            return out;
        }
        let mut i = 0;
        loop {
            let mut name = [0u16; 512];
            let mut nlen = name.len() as u32;
            let mut data = vec![0u8; 8192];
            let mut dlen = data.len() as u32;
            let mut ty = 0u32;
            if RegEnumValueW(key, i, Some(windows::core::PWSTR(name.as_mut_ptr())), &mut nlen, None, Some(&mut ty), Some(data.as_mut_ptr()), Some(&mut dlen)).is_err() {
                break;
            }
            i += 1;
            if ty != REG_SZ.0 && ty != REG_EXPAND_SZ.0 {
                continue;
            }
            let u: Vec<u16> = data[..dlen as usize].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            out.push((String::from_utf16_lossy(&name[..nlen as usize]), String::from_utf16_lossy(&u).trim_end_matches('\0').to_string()));
        }
        let _ = RegCloseKey(key);
    }
    out
}

fn exe() -> String {
    std::env::current_exe().map(|p| p.to_string_lossy().to_string()).unwrap_or_default()
}

fn detect(r: &mut Row) -> bool {
    match &r.kind {
        RowKind::Static(acts) => {
            let mut any = false;
            let mut all = true;
            for a in acts {
                let st = match a {
                    Act::Dword(root, p, n, on, _) => Some(reg::dword(*root, p, n) == Some(*on)),
                    Act::Sz(root, p, n, on, _) => Some(reg::sz(*root, p, n).as_deref() == Some(*on)),
                    Act::KeyDefault(root, p, _) => Some(reg::exists(*root, p)),
                    Act::Svc(name, _) => reg::service_start(name).map(|s| s == 4),
                };
                if let Some(s) = st {
                    any = true;
                    all &= s;
                }
            }
            r.on = any && all;
            any
        }
        RowKind::Appx(_) => true,
        RowKind::Startup { .. } => true,
    }
}

/// Terapkan satu baris ke keadaan `on`. Dipakai juga oleh proses admin.
fn apply_row(r: &Row, on: bool) {
    match &r.kind {
        RowKind::Static(acts) => {
            for a in acts {
                match a {
                    Act::Dword(root, p, n, v, off) => {
                        if on {
                            reg::set_dword(*root, p, n, *v);
                        } else {
                            match off {
                                Some(o) => reg::set_dword(*root, p, n, *o),
                                None => reg::delete_value(*root, p, n),
                            };
                        }
                    }
                    Act::Sz(root, p, n, v, off) => {
                        if on {
                            reg::set_sz(*root, p, n, v);
                        } else {
                            match off {
                                Some(o) => reg::set_sz(*root, p, n, o),
                                None => reg::delete_value(*root, p, n),
                            };
                        }
                    }
                    Act::KeyDefault(root, p, parent) => {
                        if on {
                            reg::set_sz(*root, p, "", "");
                        } else {
                            reg::delete_tree(*root, parent);
                        }
                    }
                    Act::Svc(name, default) => {
                        if reg::service_start(name).is_some() {
                            reg::set_service(name, if on { 4 } else { *default });
                        }
                    }
                }
            }
        }
        RowKind::Startup { root, folder, name } => {
            let sub = if *folder { "StartupFolder" } else { "Run" };
            let mut data = vec![0u8; 12];
            data[0] = if on { 2 } else { 3 };
            reg::set_binary(*root, &format!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\{sub}"), name, &data);
        }
        RowKind::Appx(_) => {}
    }
    // pengaturan tampilan dan kebijakan diberitahukan ke app yang sedang jalan
    unsafe {
        let mut res = 0usize;
        let _ = SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(w!("ImmersiveColorSet").as_ptr() as isize), SMTO_ABORTIFHUNG, 200, Some(&mut res));
    }
}

fn all_rows() -> Vec<Row> {
    let mut rows: Vec<Row> = static_rows().into_iter().filter_map(|mut r| detect(&mut r).then(|| {
        r.want = r.on;
        r
    })).collect();
    rows.extend(startup_rows());
    rows
}

struct Rapikan {
    hwnd: HWND,
    rows: Vec<Row>,
    cat: Cat,
    anim: HashMap<String, f32>,
    scroll: f32,
    target: f32,
    content_h: f32,
    hits: Hits,
    hover: Option<u32>,
    busy: bool,
    appx_loaded: bool,
    note: String,
    size: (f32, f32),
    pill: f32,
    pill_to: f32,
    fade: f32,
}

const H_CAT: u32 = 100;
const H_ROW: u32 = 1000;
const H_APPLY: u32 = 1;
const H_RESET: u32 = 2;
const H_DEFAULTS: u32 = 3;

impl Rapikan {
    fn pending(&self) -> Vec<&Row> {
        self.rows.iter().filter(|r| r.want != r.on).collect()
    }

    fn reload(&mut self) {
        let appx: Vec<Row> = self.rows.iter().filter(|r| matches!(r.kind, RowKind::Appx(_))).cloned().collect();
        self.rows = all_rows();
        self.rows.extend(appx.into_iter().map(|mut r| {
            r.want = r.on;
            r
        }));
        appkit::redraw(self.hwnd);
    }

    fn load_appx(&self) {
        let raw = self.hwnd.0 as isize;
        std::thread::spawn(move || {
            use std::os::windows::process::CommandExt;
            let out = std::process::Command::new("powershell.exe")
                .args(["-NoProfile", "-NonInteractive", "-Command", "Get-AppxPackage | Select-Object -ExpandProperty Name"])
                .creation_flags(0x08000000)
                .output();
            let names: Vec<String> = out.map(|o| String::from_utf8_lossy(&o.stdout).lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()).unwrap_or_default();
            let b = Box::new(names);
            unsafe {
                let _ = PostMessageW(Some(HWND(raw as _)), WM_APPX, WPARAM(0), LPARAM(Box::into_raw(b) as isize));
            }
        });
    }

    fn apply(&mut self) {
        let changes: Vec<Row> = self.pending().into_iter().cloned().collect();
        if changes.is_empty() || self.busy {
            return;
        }
        let removals: Vec<&Row> = changes.iter().filter(|r| matches!(r.kind, RowKind::Appx(_))).collect();
        let mut msg = format!("Apply {} changes?", changes.len());
        if !removals.is_empty() {
            msg += &format!(
                "\n\nApps to be removed: {}.\nRemoval cannot be undone from Rusted; reinstall from the Microsoft Store if needed.",
                removals.iter().map(|r| r.title.as_str()).collect::<Vec<_>>().join(", ")
            );
        }
        if changes.iter().any(|r| r.admin) {
            msg += "\n\nSome changes require administrator permission; Windows will ask for it.";
        }
        if !appkit::ask(self.hwnd, &msg) {
            return;
        }
        for r in changes.iter().filter(|r| !r.admin && !matches!(r.kind, RowKind::Appx(_))) {
            apply_row(r, r.want);
        }
        let admin: Vec<&Row> = changes.iter().filter(|r| r.admin).collect();
        let pkgs: Vec<String> = removals.iter().filter_map(|r| if let RowKind::Appx(p) = &r.kind { Some(p.clone()) } else { None }).collect();
        if admin.is_empty() && pkgs.is_empty() {
            self.done();
            return;
        }
        self.busy = true;
        self.note = "Applying changes…".into();
        appkit::redraw(self.hwnd);
        let params: String = std::iter::once("tweaks --apply".to_string()).chain(admin.iter().map(|r| format!("\"{}={}\"", r.id, if r.want { 1 } else { 0 }))).collect::<Vec<_>>().join(" ");
        let has_admin = !admin.is_empty();
        let raw = self.hwnd.0 as isize;
        let exe = exe();
        std::thread::spawn(move || {
            if has_admin {
                unsafe {
                    let f = HSTRING::from(exe.as_str());
                    let p = HSTRING::from(params.as_str());
                    let mut info = SHELLEXECUTEINFOW {
                        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
                        fMask: SEE_MASK_NOCLOSEPROCESS,
                        lpVerb: w!("runas"),
                        lpFile: PCWSTR(f.as_ptr()),
                        lpParameters: PCWSTR(p.as_ptr()),
                        nShow: SW_HIDE.0,
                        ..Default::default()
                    };
                    if ShellExecuteExW(&mut info).is_ok() && !info.hProcess.is_invalid() {
                        WaitForSingleObject(info.hProcess, INFINITE);
                        let _ = CloseHandle(info.hProcess);
                    }
                }
            }
            for p in pkgs {
                use std::os::windows::process::CommandExt;
                let _ = std::process::Command::new("powershell.exe")
                    .args(["-NoProfile", "-NonInteractive", "-Command", &format!("Get-AppxPackage -Name '{}' | Remove-AppxPackage", p.replace('\'', ""))])
                    .creation_flags(0x08000000)
                    .status();
            }
            unsafe {
                let _ = PostMessageW(Some(HWND(raw as _)), WM_DONE, WPARAM(0), LPARAM(0));
            }
        });
    }

    fn done(&mut self) {
        self.busy = false;
        let before: Vec<(String, bool)> = self.pending().iter().map(|r| (r.id.clone(), r.want)).collect();
        let removed: Vec<String> = self.rows.iter().filter(|r| matches!(r.kind, RowKind::Appx(_)) && r.want).map(|r| r.id.clone()).collect();
        self.rows.retain(|r| !removed.contains(&r.id));
        self.reload();
        let failed = before.iter().filter(|(id, want)| !removed.contains(id) && self.rows.iter().any(|r| &r.id == id && r.on != *want)).count();
        self.note = if failed > 0 { format!("{failed} changes could not be applied (permission denied or not supported).") } else { "Done. Some changes take effect after you sign out and sign in again.".into() };
        if !removed.is_empty() {
            self.load_appx();
        }
        appkit::redraw(self.hwnd);
    }

    fn visible(&self) -> Vec<usize> {
        (0..self.rows.len()).filter(|i| self.rows[*i].cat == self.cat).collect()
    }
}

impl App for Rapikan {
    fn render(&mut self, s: &mut Surface, w: f32, h: f32) {
        self.size = (w, h);
        self.hits.clear();
        s.rrect(0.0, 0.0, w, h, 0.0, BG);
        // sidebar
        appkit::note_side(SIDE);
        s.rrect(0.0, 0.0, SIDE, h, 0.0, SIDEBAR);
        s.line(SIDE - 0.5, 0.0, SIDE - 0.5, h, LINE, 1.0);
        crate::icons::draw(s, Kind::Tweaks, 20.0, 18.0, 34.0);
        s.text("Windows Tweaks", 62.0, 18.0, SIDE - 70.0, 34.0, 16.0, 700, FG, Align::L);
        let mut y = 72.0;
        for (i, (c, name, g, _)) in CATS.iter().enumerate() {
            let n = self.rows.iter().filter(|r| r.cat == *c && r.want != r.on).count();
            let active = *c == self.cat;
            if active {
                self.pill_to = y;
                if self.pill < 1.0 {
                    self.pill = y;
                }
                let py = self.pill;
                s.rrect(10.0, py, SIDE - 20.0, 34.0, 8.0, alpha(FG, 0.14));
                s.rrect(10.0, py + 9.0, 3.0, 16.0, 1.5, ACCENT);
            } else if self.hover == Some(H_CAT + i as u32) {
                s.rrect(10.0, y, SIDE - 20.0, 34.0, 8.0, alpha(FG, 0.07));
            }
            s.glyph(*g, 16.0, y, 30.0, 34.0, 15.0, if active { ACCENT } else { DIM });
            s.text(name, 50.0, y, SIDE - 90.0, 34.0, 13.5, if active { 600 } else { 400 }, FG, Align::L);
            if n > 0 {
                s.circle(SIDE - 32.0, y + 17.0, 9.0, ACCENT);
                s.text(&n.to_string(), SIDE - 41.0, y, 18.0, 34.0, 11.0, 700, crate::gfx::on_accent(), Align::C);
            }
            self.hits.add(H_CAT + i as u32, 10.0, y, SIDE - 20.0, 34.0);
            y += 38.0;
        }

        // isi
        let x0 = SIDE + 32.0;
        let cw = (w - x0 - 32.0).max(200.0);
        let (title, desc) = CATS.iter().find(|c| c.0 == self.cat).map(|c| (c.1, c.3)).unwrap_or(("", ""));
        let view_h = h - BOTTOM;
        s.clip(SIDE, 0.0, w - SIDE, view_h);
        let e = 1.0 - (1.0 - self.fade).powi(3);
        s.opacity = 0.25 + 0.75 * e;
        let mut y = 26.0 - self.scroll + (1.0 - e) * 14.0;
        s.text(title, x0, y, cw, 34.0, 26.0, 700, FG, Align::L);
        y += 38.0;
        y += s.text_block(desc, x0, y, cw, 13.0, 400, DIM, true) + 18.0;
        let vis = self.visible();
        if self.cat == Cat::AppBawaan && !self.appx_loaded {
            s.text("Loading apps…", x0, y, cw, 30.0, 13.0, 400, DIM, Align::L);
            y += 30.0;
        } else if vis.is_empty() {
            let t = if self.cat == Cat::AppBawaan { "No removable built-in apps were found." } else { "There is nothing to adjust here." };
            s.text(t, x0, y, cw, 30.0, 13.0, 400, DIM, Align::L);
            y += 30.0;
        }
        if !vis.is_empty() {
            // kartu berisi baris-baris
            let heights: Vec<f32> = vis.iter().map(|i| 46.0 + s.text_block(&self.rows[*i].desc, 0.0, 0.0, cw - 110.0, 12.0, 400, DIM, false).min(54.0)).collect();
            let total: f32 = heights.iter().sum();
            s.rrect(x0, y, cw, total, 12.0, alpha(FG, 0.045));
            s.rrect_line(x0 + 0.5, y + 0.5, cw - 1.0, total - 1.0, 11.5, LINE, 1.0);
            for (n, i) in vis.iter().enumerate() {
                let r = &self.rows[*i];
                let rh = heights[n];
                if n > 0 {
                    s.line(x0 + 16.0, y, x0 + cw - 16.0, y, LINE, 1.0);
                }
                let changed = r.want != r.on;
                let mut tx = x0 + 18.0;
                if changed {
                    s.circle(x0 + 10.0, y + 22.0, 3.0, ACCENT);
                }
                let tw = s.measure(&r.title, 14.0, 600).min(cw - 200.0);
                s.text(&r.title, tx, y + 10.0, tw + 2.0, 22.0, 14.0, 600, FG, Align::L);
                tx += tw + 8.0;
                if r.admin {
                    s.rrect(tx, y + 13.0, 44.0, 17.0, 5.0, alpha(rgb(0xff9f0a), 0.2));
                    s.text("Admin", tx, y + 13.0, 44.0, 17.0, 10.5, 600, rgb(0xffb340), Align::C);
                }
                s.clip(x0, y, cw, rh);
                s.text_block(&r.desc, x0 + 18.0, y + 32.0, cw - 110.0, 12.0, 400, DIM, true);
                s.unclip();
                let t = *self.anim.get(&r.id).unwrap_or(&if r.want { 1.0 } else { 0.0 });
                appkit::toggle(s, x0 + cw - 58.0, y + (rh - 24.0) / 2.0, t, !self.busy);
                self.hits.add(H_ROW + *i as u32, x0, y, cw, rh);
                y += rh;
            }
            y += 20.0;
        }
        s.opacity = 1.0;
        s.unclip();
        self.content_h = y + self.scroll + 20.0;
        let max = (self.content_h - view_h).max(0.0);
        if max > 0.0 {
            let bh = (view_h * view_h / self.content_h).max(30.0);
            s.rrect(w - 7.0, (view_h - bh) * (self.scroll / max), 4.0, bh, 2.0, alpha(FG, 0.25));
        }

        // bilah bawah
        let by = h - BOTTOM;
        s.rrect(SIDE, by, w - SIDE, BOTTOM, 0.0, BG);
        s.line(SIDE, by + 0.5, w, by + 0.5, LINE, 1.0);
        let n = self.pending().len();
        let info = if self.busy {
            "Applying changes…".to_string()
        } else if n > 0 {
            format!("{n} changes not yet applied")
        } else {
            self.note.clone()
        };
        s.text(&info, x0, by, w - x0 - 280.0, BOTTOM, 12.5, 400, DIM, Align::L);
        let bx = w - 24.0 - 120.0;
        appkit::button(s, bx, by + 14.0, 120.0, 32.0, &format!("Apply{}", if n > 0 { format!(" ({n})") } else { String::new() }), self.hover == Some(H_APPLY), true, n > 0 && !self.busy);
        self.hits.add(H_APPLY, bx, by + 14.0, 120.0, 32.0);
        appkit::button(s, bx - 108.0, by + 14.0, 100.0, 32.0, "Revert", self.hover == Some(H_RESET), false, n > 0 && !self.busy);
        self.hits.add(H_RESET, bx - 108.0, by + 14.0, 100.0, 32.0);
    }

    fn tick(&mut self) -> bool {
        let mut more = false;
        for r in &self.rows {
            let t = if r.want { 1.0 } else { 0.0 };
            let a = self.anim.entry(r.id.clone()).or_insert(t);
            if (*a - t).abs() > 0.01 {
                *a += (t - *a) * 0.3;
                more = true;
            } else {
                *a = t;
            }
        }
        more |= crate::ui::approach(&mut self.pill, self.pill_to, 16.0, 1.0 / 60.0);
        more |= crate::ui::approach(&mut self.fade, 1.0, 7.0, 1.0 / 60.0);
        let d = self.target - self.scroll;
        if d.abs() > 0.5 {
            self.scroll += d * 0.3;
            more = true;
        } else {
            self.scroll = self.target;
        }
        more
    }

    fn handle(&mut self, hwnd: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match m {
            WM_APPX => {
                let names = unsafe { Box::from_raw(lp.0 as *mut Vec<String>) };
                self.rows.retain(|r| !matches!(r.kind, RowKind::Appx(_)));
                for (pkg, label) in BLOAT {
                    if names.iter().any(|n| n.eq_ignore_ascii_case(pkg)) {
                        self.rows.push(Row { id: format!("appx|{pkg}"), cat: Cat::AppBawaan, title: format!("Remove {label}"), desc: pkg.to_string(), admin: false, on: false, want: false, kind: RowKind::Appx(pkg.to_string()) });
                    }
                }
                self.appx_loaded = true;
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_DONE => {
                self.done();
                Some(LRESULT(0))
            }
            WM_MOUSEMOVE => {
                let (x, y) = appkit::mouse(lp);
                let h = self.hits.at(x, y);
                if h != self.hover {
                    self.hover = h;
                    appkit::redraw(hwnd);
                }
                Some(LRESULT(0))
            }
            WM_MOUSEWHEEL => {
                let d = ((wp.0 >> 16) & 0xffff) as i16 as f32 / 120.0;
                let max = (self.content_h - (self.size.1 - BOTTOM)).max(0.0);
                self.target = (self.target - d * 80.0).clamp(0.0, max);
                ctx::animate();
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                let (x, y) = appkit::mouse(lp);
                match self.hits.at(x, y) {
                    Some(H_APPLY) => self.apply(),
                    Some(H_RESET) => {
                        for r in &mut self.rows {
                            r.want = r.on;
                        }
                        ctx::animate();
                    }
                    Some(H_DEFAULTS) => ctx::open("ms-settings:defaultapps"),
                    Some(id) if (H_CAT..H_ROW).contains(&id) => {
                        if self.cat != CATS[(id - H_CAT) as usize].0 {
                            self.fade = 0.0;
                            crate::ctx::animate();
                        }
                        self.cat = CATS[(id - H_CAT) as usize].0;
                        self.scroll = 0.0;
                        self.target = 0.0;
                    }
                    Some(id) if id >= H_ROW && !self.busy => {
                        if let Some(r) = self.rows.get_mut((id - H_ROW) as usize) {
                            r.want = !r.want;
                            ctx::animate();
                        }
                    }
                    _ => {}
                }
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            _ => None,
        }
    }

    fn close(&mut self) -> bool {
        let n = self.pending().len();
        n == 0 || self.busy || appkit::ask(self.hwnd, &format!("{n} changes have not been applied. Close without applying them?"))
    }
}

/// Dipanggil sebagai proses admin: `rusted rapikan --terapkan id=1 id=0 ...`
fn apply_elevated(args: &[String]) {
    let rows = {
        let mut r = static_rows();
        r.extend(startup_rows());
        r
    };
    for a in args {
        let Some((id, v)) = a.rsplit_once('=') else { continue };
        if let Some(r) = rows.iter().find(|r| r.id == id) {
            apply_row(r, v == "1");
        }
    }
}

pub fn main(args: Vec<String>) {
    if args.first().map(|a| a == "--terapkan" || a == "--apply").unwrap_or(false) {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        }
        apply_elevated(&args[1..]);
        return;
    }
    appkit::run(Spec { kind: Kind::Tweaks, title: "Windows Tweaks".into(), w: 1000.0, h: 700.0, min: (720.0, 440.0), resizable: true }, |hwnd| {
        let r = Rapikan {
            hwnd,
            rows: all_rows(),
            cat: Cat::Privasi,
            anim: HashMap::new(),
            scroll: 0.0,
            target: 0.0,
            content_h: 0.0,
            hits: Hits::default(),
            hover: None,
            busy: false,
            appx_loaded: false,
            note: "Choose what to change, then select Apply.".into(),
            size: (1000.0, 700.0),
            pill: 0.0,
            pill_to: 0.0,
            fade: 0.0,
        };
        r.load_appx();
        Box::new(r)
    });
}
