//! Dock: Launchpad, pinned apps, running apps and the Recycle Bin.
//! Size, magnification, edge (bottom, left, right), auto-hide, background style and contents come from settings.
//! Layout is computed along the Dock ("u", main axis) and away from the screen edge ("v").
use crate::cfg;
use crate::ctx;
use crate::genie::Side;
use crate::gfx::{self, accent, ease_out, rgb, Align, Surface, WM_MOUSELEAVE};
use crate::menu::{self, Entry};
use crate::wins::{self, Win};
use std::time::Instant;
use windows::Win32::Foundation::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::Shell::{SHAppBarMessage, SHEmptyRecycleBinW, ABE_BOTTOM, ABE_LEFT, ABE_RIGHT, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS, APPBARDATA};
use windows::Win32::UI::WindowsAndMessaging::*;

const SEP_W: f32 = 15.0;
const EXPLORER: &str = "microsoft.windows.explorer";
const TRASH: &str = "::{645FF040-5081-101B-9F08-00AA002F954E}";

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Launchpad,
    TaskView,
    App,
    Sep,
    Trash,
    Desktop,
}

const DESK_W: f32 = 12.0;

#[derive(Clone, Copy, PartialEq)]
enum Edge {
    Bottom,
    Left,
    Right,
}

/// Dock appearance from settings
#[derive(Clone)]
struct Look {
    base: f32,
    mag: f32,
    gap: f32,
    pad: f32,
    margin: f32,
    edge: Edge,
    opacity: f32,
    style: String,
    radius: f32,
    border: bool,
    labels: bool,
    running: bool,
    launchpad: bool,
    trash: bool,
    bounce: bool,
    autohide: bool,
    hide_max: bool,
    start_look: String,
    taskview: bool,
    desktop: bool,
    uniform: bool,
    outline: bool,
    indicator: String,
    endtask: bool,
    calendar: bool,
    hover_delay: f32,
    close_delay: f32,
}

impl Look {
    fn read() -> Look {
        let base = cfg::f("dock_size").clamp(24.0, 128.0);
        let mag = if cfg::b("dock_magnify") { cfg::f("dock_mag_size").clamp(base, 160.0) } else { base };
        Look {
            base,
            mag,
            gap: cfg::f("dock_spacing").clamp(0.0, 24.0),
            pad: (base * 0.18).round(),
            margin: cfg::f("dock_margin").clamp(0.0, 40.0),
            edge: match cfg::s("dock_position").as_str() {
                "left" => Edge::Left,
                "right" => Edge::Right,
                _ => Edge::Bottom,
            },
            opacity: cfg::f("dock_opacity").clamp(0.0, 1.0),
            style: cfg::s("dock_style"),
            radius: cfg::f("dock_radius").clamp(0.0, 40.0),
            border: cfg::b("dock_border"),
            labels: cfg::b("dock_labels"),
            running: cfg::b("dock_running"),
            launchpad: cfg::b("dock_launchpad"),
            trash: cfg::b("dock_trash"),
            bounce: cfg::b("dock_bounce"),
            autohide: cfg::b("dock_autohide"),
            hide_max: cfg::b("dock_hide_max"),
            start_look: cfg::s("dock_start_look"),
            taskview: cfg::b("dock_taskview") && !ctx::shell(),
            desktop: cfg::b("dock_desktop"),
            uniform: cfg::b("dock_uniform"),
            outline: cfg::b("dock_outline"),
            indicator: if cfg::b("dock_indicators") { cfg::s("dock_indicator") } else { "none".into() },
            endtask: cfg::b("dock_endtask"),
            calendar: cfg::b("dock_calendar"),
            hover_delay: cfg::f("dock_hover_delay").clamp(0.0, 2000.0) / 1000.0,
            close_delay: cfg::f("dock_close_delay").clamp(0.0, 3000.0) / 1000.0,
        }
    }
    fn body_t(&self) -> f32 {
        self.base + self.pad * 2.0
    }
    /// Can the Dock slide away (auto-hide or hide behind maximized windows)
    fn hides(&self) -> bool {
        self.autohide || self.hide_max
    }
    /// Window thickness (away from the edge)
    fn thick(&self) -> f32 {
        self.margin + self.body_t() + (self.mag - self.base) + 18.0 + if self.edge == Edge::Bottom { 40.0 } else { 0.0 }
    }
}

struct Item {
    key: String,
    kind: Kind,
    name: String,
    launch: String,
    icon: String,
    pinned: bool,
    /// AppsFolder id (for pinning)
    id: String,
    wins: Vec<HWND>,
    size: f32,
    vis: f32,
    vis_target: f32,
    bounce: Option<Instant>,
    /// hops until the app has a window, or this many times
    hops: u32,
}

pub struct Dock {
    hwnd: HWND,
    surf: Surface,
    k: f32,
    look: Look,
    /// look as configured, before it is shrunk to fit the screen
    want: Look,
    pins: Vec<(String, String)>,
    pins_loaded: bool,
    items: Vec<Item>,
    /// mouse position along the Dock
    mouse: Option<f32>,
    tracking: bool,
    press: Option<usize>,
    /// (index, x, y, size) in window coordinates
    rects: Vec<(usize, f32, f32, f32, f32)>,
    fg: HWND,
    sig: String,
    geom: (i32, i32, i32, i32),
    last: Instant,
    hidden: bool,
    off: bool,
    /// auto-hide: 0 = hidden off-screen, 1 = shown
    reveal: f32,
    reveal_target: f32,
    away_since: Option<Instant>,
    menu_open: bool,
    appbar: bool,
    edge_since: Option<Instant>,
    /// windows minimized by Show Desktop, restored by the next click
    desk_min: Vec<HWND>,
    /// small clouds where icons were removed: place (DIP), size, start
    poofs: Vec<(f32, f32, f32, Instant)>,
    /// the Dock comes up when Rusted starts
    intro: bool,
    /// has to be drawn on the next step
    awake: bool,
}

pub fn pins_path() -> std::path::PathBuf {
    cfg::dir().join("dock.txt")
}

/// Pinned apps (id, name) as saved; None when the Dock was never set up
pub fn load_pins() -> Option<Vec<(String, String)>> {
    let s = std::fs::read_to_string(pins_path()).ok().or_else(|| {
        // pins from the earlier "Rupa" build
        let base = std::env::var("APPDATA").ok()?;
        let old = std::fs::read_to_string(std::path::Path::new(&base).join("Rupa").join("dock.txt")).ok()?;
        Some(
            old.replace("Rupa.Berkas", "Rusted.Files")
                .replace("Rupa.Catatan", "Rusted.Notes")
                .replace("Rupa.Foto", "Rusted.Photos")
                .replace("Rupa.Kalkulator", "Rusted.Calculator")
                .replace("Rupa.Rapikan", "Rusted.Tweaks"),
        )
    })?;
    Some(
        s.lines()
            .filter(|l| !l.starts_with('#'))
            .filter_map(|l| {
                let mut p = l.splitn(2, '\t');
                let id = p.next()?.trim().to_string();
                let mut name = p.next().unwrap_or("").trim().to_string();
                // Rusted apps always show their current (English) name
                if let Some(k) = crate::icons::Kind::from_aumid(&id) {
                    name = k.name().to_string();
                }
                (!id.is_empty()).then_some((id, name))
            })
            .collect(),
    )
}

pub fn save_pins(pins: &[(String, String)]) {
    let p = pins_path();
    let _ = std::fs::create_dir_all(p.parent().unwrap());
    let s: String = std::iter::once("#v3\n".to_string()).chain(pins.iter().map(|(id, n)| format!("{id}\t{n}\n"))).collect();
    let _ = std::fs::write(p, s);
}


/// Default pins for a new Dock
pub const DEFAULT_PINS: [&str; 7] = [
    "Rusted.Files",
    "MSEdge",
    "Chrome",
    "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App",
    "Rusted.Notes",
    "Rusted.Settings",
    "Rusted.Tweaks",
];

/// Where the icon of an open window comes from
pub fn icon_of(w: &wins::Win) -> String {
    if let Some(a) = &w.aumid {
        return launch_of(a);
    }
    let file = w.exe.to_lowercase().rsplit('\\').next().unwrap_or("").to_string();
    if file == "applicationframehost.exe" {
        return w.exe.clone();
    }
    ctx::apps().iter().find(|e| !file.is_empty() && e.id.to_lowercase().ends_with(&format!("\\{file}"))).map(|e| e.launch()).unwrap_or_else(|| w.exe.clone())
}

pub fn launch_of(id: &str) -> String {
    if let Some(k) = crate::icons::Kind::from_aumid(id) {
        return format!("rusted:{}", k.arg());
    }
    if id.contains(":\\") && !id.starts_with("shell:") {
        id.to_string()
    } else {
        format!("shell:AppsFolder\\{id}")
    }
}

fn matches(id_lower: &str, w: &Win) -> bool {
    if let Some(a) = &w.aumid {
        if a.to_lowercase() == id_lower {
            return true;
        }
    }
    let exe = w.exe.to_lowercase();
    if id_lower == EXPLORER {
        return exe.ends_with("\\explorer.exe");
    }
    let file = exe.rsplit('\\').next().unwrap_or("");
    !file.is_empty() && (id_lower == exe || id_lower.ends_with(&format!("\\{file}")))
}

impl Dock {
    pub fn new(hwnd: HWND) -> Self {
        let k = ctx::scale();
        let look = Look::read();
        let mut d = Dock {
            hwnd,
            surf: Surface::new(k).expect("Direct2D"),
            k,
            reveal: if look.autohide { 0.0 } else { 1.0 },
            reveal_target: if look.autohide { 0.0 } else { 1.0 },
            want: look.clone(),
            look,
            pins: Vec::new(),
            pins_loaded: false,
            items: Vec::new(),
            mouse: None,
            tracking: false,
            press: None,
            rects: Vec::new(),
            fg: HWND::default(),
            sig: String::new(),
            geom: (0, 0, 0, 0),
            last: Instant::now(),
            hidden: false,
            off: !cfg::b("dock_show"),
            away_since: None,
            menu_open: false,
            appbar: false,
            edge_since: None,
            desk_min: Vec::new(),
            poofs: Vec::new(),
            intro: false,
            awake: true,
        };
        if let Some(p) = load_pins() {
            d.pins = p;
            d.pins_loaded = true;
            if !pins_path().exists() {
                d.save();
            }
        }
        if d.off {
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
        if cfg::anim("anim_start") && !d.look.autohide {
            d.intro = true;
            d.reveal = 0.0;
        }
        d.refresh(true);
        d.reserve_edge();
        d
    }

    /// Overlay mode: keep maximized windows clear of the Dock (an appbar like the taskbar)
    fn reserve_edge(&mut self) {
        if ctx::shell() {
            return;
        }
        let want = !self.off && !self.look.hides();
        let mut d = APPBARDATA { cbSize: std::mem::size_of::<APPBARDATA>() as u32, hWnd: self.hwnd, uCallbackMessage: WM_APP + 51, ..Default::default() };
        unsafe {
            if !want {
                if self.appbar {
                    SHAppBarMessage(ABM_REMOVE, &mut d);
                    self.appbar = false;
                }
                return;
            }
            if !self.appbar {
                if SHAppBarMessage(ABM_NEW, &mut d) == 0 {
                    return;
                }
                self.appbar = true;
            }
            let (mon, _) = ctx::screen();
            let t = ((self.look.margin + self.look.body_t() + 4.0) * self.k) as i32;
            d.uEdge = match self.look.edge {
                Edge::Bottom => ABE_BOTTOM,
                Edge::Left => ABE_LEFT,
                Edge::Right => ABE_RIGHT,
            };
            d.rc = mon;
            SHAppBarMessage(ABM_QUERYPOS, &mut d);
            match self.look.edge {
                Edge::Bottom => d.rc.top = d.rc.bottom - t,
                Edge::Left => d.rc.right = d.rc.left + t,
                Edge::Right => d.rc.left = d.rc.right - t,
            }
            SHAppBarMessage(ABM_SETPOS, &mut d);
        }
    }

    fn save(&self) {
        save_pins(&self.pins);
    }

    /// The app list finished loading: fill the default pins the first time, refresh names
    pub fn apps_ready(&mut self) {
        if !self.pins_loaded {
            let apps = ctx::apps();
            for id in DEFAULT_PINS {
                if let Some(a) = apps.iter().find(|a| a.id.eq_ignore_ascii_case(id)) {
                    self.pins.push((a.id.clone(), a.name.clone()));
                }
            }
            self.pins_loaded = true;
            self.save();
        }
        self.refresh(true);
    }

    /// Settings changed: appearance, contents and pins
    pub fn settings_changed(&mut self) {
        self.look = Look::read();
        self.want = self.look.clone();
        if let Some(p) = load_pins() {
            self.pins = p;
        }
        let off = !cfg::b("dock_show");
        if off != self.off {
            self.off = off;
            unsafe {
                let _ = ShowWindow(self.hwnd, if off { SW_HIDE } else { SW_SHOWNOACTIVATE });
            }
        }
        if !self.look.hides() {
            self.reveal = 1.0;
            self.reveal_target = 1.0;
        }
        for it in &mut self.items {
            it.size = self.look.base;
        }
        self.geom = (0, 0, 0, 0);
        self.reserve_edge();
        self.refresh(true);
    }

    pub fn release(&mut self) {
        if self.appbar {
            let mut d = APPBARDATA { cbSize: std::mem::size_of::<APPBARDATA>() as u32, hWnd: self.hwnd, ..Default::default() };
            unsafe { SHAppBarMessage(ABM_REMOVE, &mut d) };
            self.appbar = false;
        }
    }

    pub fn refresh(&mut self, force: bool) {
        let list = wins::list();
        let fg = unsafe { GetForegroundWindow() };
        struct Spec {
            key: String,
            kind: Kind,
            name: String,
            launch: String,
            icon: String,
            pinned: bool,
            id: String,
            wins: Vec<HWND>,
        }
        let spec = |key: &str, kind: Kind| Spec { key: key.into(), kind, name: String::new(), launch: String::new(), icon: String::new(), pinned: false, id: String::new(), wins: vec![] };
        let mut specs: Vec<Spec> = Vec::new();
        if self.look.launchpad {
            let name = if self.look.start_look == "grid" { "Launchpad" } else { "Start" };
            specs.push(Spec { name: name.into(), ..spec("launchpad", Kind::Launchpad) });
        }
        if self.look.taskview {
            specs.push(Spec { name: "Task View".into(), ..spec("taskview", Kind::TaskView) });
        }
        if specs.len() > 0 {
            specs.push(spec("sep0", Kind::Sep));
        }
        let first_pin = specs.len();
        for (id, name) in &self.pins {
            let name = ctx::app_name(id).unwrap_or_else(|| name.clone());
            let l = launch_of(id);
            specs.push(Spec { name, launch: l.clone(), icon: l, pinned: true, id: id.clone(), ..spec(&id.to_lowercase(), Kind::App) });
        }
        let pinned_n = specs.len();
        let apps = ctx::apps();
        for w in &list {
            if let Some(s) = specs.iter_mut().take(pinned_n).skip(first_pin).find(|s| matches(&s.key, w)) {
                s.wins.push(w.hwnd);
                continue;
            }
            if !self.look.running {
                continue;
            }
            let key = w.aumid.clone().unwrap_or_else(|| w.exe.clone()).to_lowercase();
            if let Some(s) = specs.iter_mut().skip(pinned_n).find(|s| s.key == key) {
                s.wins.push(w.hwnd);
                continue;
            }
            let file = w.exe.to_lowercase().rsplit('\\').next().unwrap_or("").to_string();
            let entry = match &w.aumid {
                Some(a) => apps.iter().find(|e| e.id.eq_ignore_ascii_case(a)),
                None => apps.iter().find(|e| !file.is_empty() && e.id.to_lowercase().ends_with(&format!("\\{file}"))),
            };
            let (launch, id) = match (&w.aumid, entry) {
                (_, Some(e)) => (e.launch(), e.id.clone()),
                (Some(a), None) => (format!("shell:AppsFolder\\{a}"), a.clone()),
                (None, None) => (w.exe.clone(), w.exe.clone()),
            };
            let icon = if w.exe.to_lowercase().ends_with("applicationframehost.exe") && w.aumid.is_none() { w.exe.clone() } else { launch.clone() };
            specs.push(Spec { name: wins::app_name(w), launch, icon, id, wins: vec![w.hwnd], ..spec(&key, Kind::App) });
        }
        if specs.len() > pinned_n {
            specs.insert(pinned_n, spec("sep", Kind::Sep));
        }
        if self.look.trash {
            specs.push(spec("sep2", Kind::Sep));
            specs.push(Spec { name: "Recycle Bin".into(), launch: TRASH.into(), icon: TRASH.into(), ..spec("trash", Kind::Trash) });
        }
        if self.look.desktop {
            specs.push(Spec { name: "Show Desktop".into(), ..spec("desktop", Kind::Desktop) });
        }

        let sig: String = specs.iter().map(|s| format!("{}:{}:{};", s.key, s.wins.len(), s.name)).collect::<String>() + &format!("{}", fg.0 as isize);
        if !force && sig == self.sig {
            return;
        }
        self.sig = sig;
        self.fg = fg;

        // merge with the previous items so animations continue
        let first = self.items.is_empty();
        let mut old: Vec<Item> = std::mem::take(&mut self.items);
        let mut out: Vec<Item> = Vec::new();
        let base = self.look.base;
        for s in specs {
            let item = match old.iter().position(|o| o.key == s.key) {
                Some(i) => {
                    let mut it = old.remove(i);
                    it.kind = s.kind;
                    it.name = s.name;
                    it.launch = s.launch;
                    it.icon = s.icon;
                    it.pinned = s.pinned;
                    it.id = s.id;
                    it.wins = s.wins;
                    it.vis_target = 1.0;
                    it
                }
                None => Item {
                    key: s.key,
                    kind: s.kind,
                    name: s.name,
                    launch: s.launch,
                    icon: s.icon,
                    pinned: s.pinned,
                    id: s.id,
                    wins: s.wins,
                    size: base,
                    vis: if first || cfg::anim_speed() <= 0.01 { 1.0 } else { 0.0 },
                    vis_target: 1.0,
                    bounce: None,
                    hops: 0,
                },
            };
            out.push(item);
        }
        // removed items shrink away before they are dropped
        for mut o in old {
            if o.vis > 0.01 && cfg::anim_speed() > 0.01 {
                o.vis_target = 0.0;
                o.wins.clear();
                let tail = out.iter().rev().take_while(|i| matches!(i.kind, Kind::Sep | Kind::Trash | Kind::Desktop)).count();
                let at = out.len().saturating_sub(tail);
                out.insert(at, o);
            }
        }
        self.items = out;
        self.place();
        self.wake();
        self.render();
    }

    /// Size and position of the Dock window
    fn place(&mut self) {
        let k = self.k;
        let (mon, work) = ctx::screen();
        // room along the edge; a side Dock stays below the menu bar
        let top_px = if self.want.edge == Edge::Bottom { 0 } else { (crate::bar::space() * k) as i32 };
        let span_max = if self.want.edge == Edge::Bottom { mon.right - mon.left } else { mon.bottom - mon.top - top_px };
        {
            // shrink the icons when they do not fit, like macOS does
            let mut l = self.want.clone();
            let icons = self.items.iter().filter(|i| matches!(i.kind, Kind::App | Kind::Launchpad | Kind::TaskView | Kind::Trash)).count() as f32;
            let seps = self.items.iter().filter(|i| i.kind == Kind::Sep).count() as f32 * SEP_W
                + self.items.iter().filter(|i| i.kind == Kind::Desktop).count() as f32 * DESK_W;
            let avail = span_max as f32 / k - 24.0;
            let need = icons * (l.base + l.gap) + seps + l.pad * 2.0;
            if icons > 0.0 && need > avail {
                let f = ((avail - seps) / (icons * (l.base + l.gap) + l.pad * 2.0)).clamp(0.3, 1.0);
                let extra = l.mag - l.base;
                l.base = (l.base * f).floor();
                l.gap = (l.gap * f).floor();
                l.pad = (l.base * 0.18).round();
                l.mag = l.base + extra * f;
            }
            if l.base != self.look.base || l.mag != self.look.mag || l.edge != self.look.edge || l.gap != self.look.gap {
                for it in self.items.iter_mut() {
                    it.size = l.base;
                }
            }
            self.look = l;
        }
        let l = &self.look;
        let content: f32 = self.items.iter().map(|i| fixed_w(i.kind).unwrap_or(l.base + l.gap)).sum();
        let span = (((content + (l.mag - l.base) * 3.0 + l.pad * 2.0 + 240.0) * k) as i32).min(span_max);
        let thick = (l.thick() * k) as i32;
        let full = ctx::shell() || cfg::b("hide_taskbar") || self.appbar;
        let g = match l.edge {
            Edge::Bottom => {
                let bottom = if full { mon.bottom } else { work.bottom };
                (mon.left + (mon.right - mon.left - span) / 2, bottom - thick, span, thick)
            }
            Edge::Left => (if full { mon.left } else { work.left }, mon.top + top_px + (mon.bottom - mon.top - top_px - span) / 2, thick, span),
            Edge::Right => {
                let right = if full { mon.right } else { work.right };
                (right - thick, mon.top + top_px + (mon.bottom - mon.top - top_px - span) / 2, thick, span)
            }
        };
        if g != self.geom {
            self.geom = g;
        }
    }

    /// Space to keep free at the screen edges in shell mode: (left, right, bottom) in pixels
    pub fn reserve(&self) -> (i32, i32, i32) {
        if self.off || self.look.hides() {
            return (0, 0, 0);
        }
        let t = ((self.look.margin + self.look.body_t() + 4.0) * self.k) as i32;
        match self.look.edge {
            Edge::Bottom => (0, 0, t),
            Edge::Left => (t, 0, 0),
            Edge::Right => (0, t, 0),
        }
    }

    pub fn set_hidden(&mut self, hide: bool) {
        let hide = hide || self.off;
        if hide != self.hidden {
            self.hidden = hide;
            unsafe {
                let _ = ShowWindow(self.hwnd, if hide { SW_HIDE } else { SW_SHOWNOACTIVATE });
            }
            if !hide {
                self.render();
            }
        }
    }

    pub fn screen_changed(&mut self) {
        self.k = ctx::scale();
        self.surf = Surface::new(self.k).expect("Direct2D");
        self.geom = (0, 0, 0, 0);
        self.reserve_edge();
        self.place();
        self.render();
    }

    /// Auto-hide: show when the pointer reaches the screen edge, hide when it leaves
    pub fn autohide_poll(&mut self) {
        if !self.look.hides() || self.off || self.hidden {
            return;
        }
        let maxed = unsafe {
            let fg = GetForegroundWindow();
            !fg.is_invalid() && IsZoomed(fg).as_bool() && wins::is_app_window(fg)
        };
        if !self.look.autohide && !maxed {
            // only hides behind maximized windows, and none is in front
            self.edge_since = None;
            self.away_since = None;
            if self.reveal_target < 1.0 {
                self.reveal_target = 1.0;
                self.wake();
            }
            return;
        }
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
        }
        let (mon, _) = ctx::screen();
        let (gx, gy, gw, gh) = self.geom;
        let at_edge = match self.look.edge {
            Edge::Bottom => p.y >= mon.bottom - 2 && p.x >= gx && p.x < gx + gw,
            Edge::Left => p.x <= mon.left + 1 && p.y >= gy && p.y < gy + gh,
            Edge::Right => p.x >= mon.right - 2 && p.y >= gy && p.y < gy + gh,
        };
        // the visible part of the Dock (body plus magnified icons)
        let near = ((self.look.margin + self.look.body_t() + (self.look.mag - self.look.base) + 10.0) * self.k) as i32;
        let inside = match self.look.edge {
            Edge::Bottom => p.y >= gy + gh - near && p.x >= gx && p.x < gx + gw,
            Edge::Left => p.x < gx + near && p.y >= gy && p.y < gy + gh,
            Edge::Right => p.x >= gx + gw - near && p.y >= gy && p.y < gy + gh,
        };
        let edge_ok = at_edge && {
            let since = *self.edge_since.get_or_insert_with(Instant::now);
            since.elapsed().as_secs_f32() >= self.look.hover_delay
        };
        if !at_edge {
            self.edge_since = None;
        }
        if edge_ok || (self.reveal_target > 0.5 && inside) || self.menu_open {
            self.away_since = None;
            if self.reveal_target < 1.0 {
                self.reveal_target = 1.0;
                self.wake();
            }
        } else if self.reveal_target > 0.0 {
            let since = *self.away_since.get_or_insert_with(Instant::now);
            if since.elapsed().as_secs_f32() > self.look.close_delay {
                self.reveal_target = 0.0;
                self.mouse = None;
                self.wake();
            }
        }
    }

    fn sizes(&self) -> Vec<f32> {
        let l = &self.look;
        let span = self.span();
        let base_total: f32 = self.items.iter().map(|i| fixed_w(i.kind).unwrap_or(l.base + l.gap) * i.vis).sum();
        let mut u = span / 2.0 - base_total / 2.0;
        let range = l.base * 2.7;
        self.items
            .iter()
            .map(|i| {
                let iw = fixed_w(i.kind).unwrap_or(l.base + l.gap) * i.vis;
                let c = u + iw / 2.0;
                u += iw;
                match self.mouse {
                    Some(mu) if fixed_w(i.kind).is_none() && l.mag > l.base => {
                        let d = (mu - c).abs();
                        let g = if d < range { ((std::f32::consts::PI * d / range).cos() + 1.0) / 2.0 } else { 0.0 };
                        l.base + (l.mag - l.base) * g
                    }
                    _ => l.base,
                }
            })
            .collect()
    }

    /// Length of the window along the Dock (DIP)
    fn span(&self) -> f32 {
        (if self.look.edge == Edge::Bottom { self.geom.2 } else { self.geom.3 }) as f32 / self.k
    }

    /// Window thickness (DIP)
    fn thick(&self) -> f32 {
        (if self.look.edge == Edge::Bottom { self.geom.3 } else { self.geom.2 }) as f32 / self.k
    }

    /// One animation step; true while something still moves
    /// Something in the Dock starts to move
    fn wake(&mut self) {
        self.awake = true;
        ctx::animate();
    }

    pub fn tick(&mut self) -> bool {
        // another part of Rusted is moving
        if !self.awake {
            self.last = Instant::now();
            return false;
        }
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f32().min(0.05);
        self.last = now;
        let speed = cfg::anim_speed();
        let t = self.sizes();
        let (ks, kv, kr) = if self.intro { (1.0 - (-dt * 22.0 * speed).exp(), 1.0 - (-dt * 14.0 * speed).exp(), 1.0 - (-dt * 5.5 * speed).exp()) } else if speed <= 0.01 { (1.0, 1.0, 1.0) } else { (1.0 - (-dt * 22.0 * speed).exp(), 1.0 - (-dt * 14.0 * speed).exp(), 1.0 - (-dt * 16.0 * speed).exp()) };
        let mut moving = false;
        for (i, it) in self.items.iter_mut().enumerate() {
            let d = t[i] - it.size;
            if d.abs() > 0.05 {
                it.size += d * ks;
                moving = true;
            } else {
                it.size = t[i];
            }
            let dv = it.vis_target - it.vis;
            if dv.abs() > 0.004 {
                it.vis += dv * kv;
                moving = true;
            } else {
                it.vis = it.vis_target;
            }
            if let Some(b) = it.bounce {
                // a hop is always finished before it stops
                let n = b.elapsed().as_secs_f32() / HOP;
                let opened = it.hops == u32::MAX && !it.wins.is_empty();
                if n >= it.hops.min(16) as f32 || (opened && n.fract() < 0.12 && n > 0.9) {
                    it.bounce = None;
                } else {
                    moving = true;
                }
            }
        }
        let dr = self.reveal_target - self.reveal;
        if dr.abs() > 0.004 {
            self.reveal += dr * kr;
            moving = true;
        } else {
            self.reveal = self.reveal_target;
            self.intro = false;
        }
        self.poofs.retain(|p| p.3.elapsed().as_secs_f32() < cfg::dur(0.42));
        moving |= !self.poofs.is_empty();
        let before = self.items.len();
        self.items.retain(|i| !(i.vis_target == 0.0 && i.vis < 0.01));
        if self.items.len() != before {
            self.place();
        }
        if !self.hidden {
            self.render();
        }
        self.awake = moving;
        moving
    }

    pub fn render(&mut self) {
        if self.hidden || self.off || self.geom.2 == 0 {
            return;
        }
        let (gx, gy, gw, gh) = self.geom;
        if self.surf.begin(gw, gh).is_err() {
            return;
        }
        let l = self.look.clone();
        let span = self.span();
        let widths: Vec<f32> = self.items.iter().map(|i| fixed_w(i.kind).unwrap_or(i.size + l.gap) * i.vis).collect();
        let total: f32 = widths.iter().sum();
        let start = span / 2.0 - total / 2.0;
        let body_t = l.body_t();
        // auto-hide slides the whole Dock past the screen edge
        let hide_off = (1.0 - self.reveal) * (l.margin + body_t + 6.0);
        let v0 = l.margin - hide_off;
        let body_u = start - l.pad + l.gap / 2.0;
        let body_len = total - l.gap + l.pad * 2.0;
        let (edge, thick) = (l.edge, self.thick());
        let to_xy = move |u: f32, v: f32, len: f32, depth: f32| match edge {
            Edge::Bottom => (u, thick - v - depth, len, depth),
            Edge::Left => (v, u, depth, len),
            Edge::Right => (thick - v - depth, u, depth, len),
        };
        let (bx, by, bw, bh) = to_xy(body_u, v0, body_len, body_t);
        let fg = self.fg;
        let press = self.press;
        let mouse = self.mouse;
        let (plate, plate_line) = plate(self.look.style == "light");
        let light = self.look.style == "light";
        let ink = move |a: f32| if light { (0.08, 0.08, 0.09, a) } else { (1.0, 1.0, 1.0, a) };
        let mut rects = Vec::new();
        let mut label: Option<(String, f32, f32, f32)> = None;
        {
            let s = &mut self.surf;
            if self.reveal < 0.01 {
                // fully hidden: nothing to draw
                s.present(self.hwnd, gx, gy, gw, gh);
                return;
            }
            let r = l.radius;
            body(s, &l.style, bx, by, bw, bh, r, l.opacity, l.border);

            let mut u = start;
            for (i, it) in self.items.iter().enumerate() {
                let iw = widths[i];
                if it.vis < 0.02 {
                    u += iw;
                    continue;
                }
                match it.kind {
                    Kind::Sep => {
                        let c = u + iw / 2.0;
                        let (x0, y0, _, _) = to_xy(c, v0 + l.pad + 4.0, 0.0, 0.0);
                        let (x1, y1, _, _) = to_xy(c, v0 + body_t - l.pad - 4.0, 0.0, 0.0);
                        s.raw = true;
                        s.line(x0, y0, x1, y1, ink(0.20 * it.vis), 1.0);
                        s.raw = false;
                        u += iw;
                        continue;
                    }
                    Kind::Desktop => {
                        // a slim handle at the end of the Dock
                        let hover = matches!(mouse, Some(mu) if mu >= u && mu < u + iw);
                        let (dx, dy, dw, dh) = to_xy(u + iw / 2.0 - 1.5, v0 + l.pad + 2.0, 3.0, body_t - l.pad * 2.0 - 4.0);
                        s.raw = true;
                        s.rrect(dx, dy, dw, dh, 1.5, ink(if hover { 0.55 } else { 0.22 }));
                        s.raw = false;
                        let (hx, hy, hw, hh) = to_xy(u, v0, iw, body_t);
                        rects.push((i, hx, hy, hw, hh));
                        if hover {
                            label = Some((it.name.clone(), hx, hy, hw.max(hh)));
                        }
                        u += iw;
                        continue;
                    }
                    _ => {}
                }
                let size = it.size * it.vis;
                let iu = u + l.gap / 2.0 * it.vis;
                let mut iv = v0 + l.pad;
                if let Some(b) = it.bounce {
                    let t = b.elapsed().as_secs_f32();
                    let f = (t / HOP).fract();
                    // up and down like a thrown ball; the last hop is lower
                    let low = if it.hops != u32::MAX && t / HOP > it.hops as f32 - 1.0 && it.hops > 1 { 0.45 } else { 1.0 };
                    iv += 4.0 * f * (1.0 - f) * (l.base * 0.62).min(thick - v0 - l.pad - size - 2.0).max(6.0) * low;
                }
                let (ix, iy, _, _) = to_xy(iu, iv, size, size);
                s.opacity = it.vis * if press == Some(i) { 0.65 } else { 1.0 };
                let rusted = crate::icons::Kind::from_launch(&it.icon);
                let plated = l.uniform && rusted.is_none() && matches!(it.kind, Kind::App | Kind::Trash | Kind::TaskView);
                if plated || it.kind == Kind::TaskView {
                    s.raw = true;
                    let m = size * 0.04;
                    s.rrect(ix + m, iy + m, size - m * 2.0, size - m * 2.0, size * 0.24, plate);
                    if l.outline {
                        s.rrect_line(ix + m + 0.5, iy + m + 0.5, size - m * 2.0 - 1.0, size - m * 2.0 - 1.0, size * 0.24, plate_line, 1.0);
                    }
                    s.raw = false;
                }
                let inner = if plated { size * 0.64 } else { size };
                let (jx, jy) = (ix + (size - inner) / 2.0, iy + (size - inner) / 2.0);
                match it.kind {
                    Kind::Launchpad if l.start_look == "grid" => launchpad_icon(s, ix, iy, size),
                    Kind::Launchpad => start_icon(s, ix, iy, size),
                    Kind::TaskView => {
                        s.raw = true;
                        let c = ink(0.92);
                        let (a, b) = (size * 0.30, size * 0.22);
                        s.rrect_line(ix + a, iy + b + size * 0.06, size - a * 2.0, size - b * 2.0 - size * 0.06, size * 0.06, c, (size * 0.045).max(1.4));
                        s.rrect_line(ix + a - size * 0.08, iy + b - size * 0.02, size - a * 2.0, size - b * 2.0 - size * 0.06, size * 0.06, (c.0, c.1, c.2, 0.45), (size * 0.045).max(1.2));
                        s.raw = false;
                    }
                    _ if rusted.is_some() => crate::icons::draw(s, rusted.unwrap(), ix, iy, size),
                    _ => match ctx::icon(&it.icon, &it.icon, 128) {
                        Some(px) => s.image(&it.icon, &px, jx, jy, inner, inner),
                        None => gfx::placeholder(s, &it.name, jx, jy, inner),
                    },
                }
                if l.calendar && it.kind == Kind::App && it.name.to_lowercase().contains("calendar") {
                    calendar_badge(s, ix, iy, size);
                }
                s.opacity = 1.0;
                if !it.wins.is_empty() && l.indicator != "none" {
                    let active = it.wins.contains(&fg);
                    let c = if l.style == "light" { (0.1, 0.1, 0.1, if active { 1.0 } else { 0.55 }) } else { (1.0, 1.0, 1.0, if active { 1.0 } else { 0.55 }) };
                    s.raw = true;
                    match l.indicator.as_str() {
                        "line" => {
                            let len = if active { size * 0.42 } else { size * 0.20 };
                            let (lx, ly, lw, lh) = to_xy(iu + size / 2.0 - len / 2.0, v0 + 3.0, len, 3.0);
                            s.rrect(lx, ly, lw, lh, 1.5, if active { accent() } else { c });
                        }
                        "corner" => {
                            let (cx, cy) = match l.edge {
                                Edge::Bottom => (ix + size - size * 0.12, iy + size - size * 0.12),
                                Edge::Left => (ix + size - size * 0.12, iy + size - size * 0.12),
                                Edge::Right => (ix + size * 0.12, iy + size - size * 0.12),
                            };
                            s.circle(cx, cy, (size * 0.09).max(3.5), (0.0, 0.0, 0.0, 0.5));
                            s.circle(cx, cy, (size * 0.065).max(2.6), if active { accent() } else { (0.85, 0.85, 0.88, 1.0) });
                        }
                        _ => {
                            let (dx, dy, _, _) = to_xy(iu + size / 2.0, v0 + 4.0, 0.0, 0.0);
                            s.circle(dx, dy, 2.2, c);
                        }
                    }
                    s.raw = false;
                }
                rects.push((i, ix, iy, size, size));
                if let Some(mu) = mouse {
                    if mu >= u && mu < u + iw && it.vis > 0.9 {
                        label = Some((it.name.clone(), ix, iy, size));
                    }
                }
                u += iw;
            }
        }
        TARGETS.with(|t| {
            let mut t = t.borrow_mut();
            t.clear();
            let side = match l.edge {
                Edge::Bottom => Side::Bottom,
                Edge::Left => Side::Left,
                Edge::Right => Side::Right,
            };
            let px = |x: f32, y: f32, w: f32, h: f32| (gx as f32 + x * self.k, gy as f32 + y * self.k, w * self.k, h * self.k);
            for (i, x, y, w, h) in &rects {
                for win in &self.items[*i].wins {
                    t.insert(win.0 as isize, (px(*x, *y, *w, *h), side));
                }
            }
            // windows without an icon go to the end of the Dock
            let (x, y, w, h) = match l.edge {
                Edge::Bottom => (bx + bw - l.base, by, l.base, l.base),
                _ => (bx, by + bh - l.base, l.base, l.base),
            };
            t.insert(0, (px(x, y, w, h), side));
        });
        self.rects = rects;
        let (life, light) = (cfg::dur(0.42), l.style == "light");
        for (x, y, z, at) in &self.poofs {
            // five puffs that drift apart
            let t = at.elapsed().as_secs_f32() / life.max(0.001);
            let s = &self.surf;
            for i in 0..7 {
                let a = i as f32 * 0.9 + 0.4;
                let d = z * (0.12 + 0.34 * ease_out(t)) * if i == 6 { 0.0 } else { 1.0 };
                let r = z * (0.24 - 0.13 * t) * (1.0 - 0.1 * (i % 3) as f32);
                let c = if light { 0.45 } else { 0.96 };
                s.circle(x + a.cos() * d, y + a.sin() * d, r.max(0.5), (c, c, c, 0.62 * (1.0 - t).max(0.0)));
            }
        }
        if let (Some((name, ix, iy, size)), None, true) = (label, self.press, l.labels) {
            if !name.is_empty() {
                let s = &mut self.surf;
                let tw = s.measure(&name, 12.5, 500).min(320.0);
                let (pw, ph) = (tw + 22.0, 26.0);
                let (w, h) = (gw as f32 / self.k, gh as f32 / self.k);
                let (px, py) = match l.edge {
                    Edge::Bottom => (((ix + size / 2.0) - pw / 2.0).clamp(4.0, w - pw - 4.0), iy - ph - 10.0),
                    Edge::Left => (ix + size + 12.0, (iy + size / 2.0 - ph / 2.0).clamp(4.0, h - ph - 4.0)),
                    Edge::Right => (ix - pw - 12.0, (iy + size / 2.0 - ph / 2.0).clamp(4.0, h - ph - 4.0)),
                };
                s.shadow(px, py, pw, ph, 8.0, 5.0, 0.3);
                s.raw = true;
                s.rrect(px, py, pw, ph, 8.0, (0.11, 0.11, 0.12, 0.95));
                s.rrect_line(px + 0.5, py + 0.5, pw - 1.0, ph - 1.0, 7.5, (1.0, 1.0, 1.0, 0.12), 1.0);
                s.text(&name, px + 11.0, py, tw, ph, 12.5, 500, (1.0, 1.0, 1.0, 1.0), Align::C);
                s.raw = false;
            }
        }
        self.surf.present(self.hwnd, gx, gy, gw, gh);
    }

    fn hit(&self, x: f32, y: f32) -> Option<usize> {
        let g = self.look.gap / 2.0;
        self.rects
            .iter()
            .find(|(i, ix, iy, w, h)| {
                if matches!(self.items.get(*i).map(|it| it.kind), Some(Kind::Desktop)) {
                    return x >= *ix && x < ix + w && y >= *iy - 4.0 && y < iy + h + 4.0;
                }
                match self.look.edge {
                    Edge::Bottom => x >= *ix - g && x < ix + w + g && y >= *iy - 4.0,
                    Edge::Left => y >= *iy - g && y < iy + h + g && x <= ix + w + 4.0,
                    Edge::Right => y >= *iy - g && y < iy + h + g && x >= *ix - 4.0,
                }
            })
            .map(|r| r.0)
    }

    fn pt(&self, l: LPARAM) -> (f32, f32) {
        let x = (l.0 & 0xffff) as i16 as f32 / self.k;
        let y = ((l.0 >> 16) & 0xffff) as i16 as f32 / self.k;
        (x, y)
    }

    fn along(&self, x: f32, y: f32) -> f32 {
        if self.look.edge == Edge::Bottom {
            x
        } else {
            y
        }
    }

    /// Show Desktop: minimize every app window; the next click brings them back
    pub fn show_desktop(&mut self) {
        let visible: Vec<HWND> = wins::list().into_iter().map(|w| w.hwnd).filter(|h| unsafe { !IsIconic(*h).as_bool() }).collect();
        if visible.is_empty() && !self.desk_min.is_empty() {
            let list: Vec<HWND> = std::mem::take(&mut self.desk_min).into_iter().rev().filter(|h| unsafe { IsWindow(Some(*h)).as_bool() && IsIconic(*h).as_bool() }).collect();
            if crate::genie::aside(&list, true) {
                return;
            }
            for h in list {
                unsafe {
                    if IsWindow(Some(h)).as_bool() {
                        let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
                    }
                }
            }
        } else {
            let back: Vec<HWND> = visible.iter().rev().copied().collect();
            if !crate::genie::aside(&back, false) {
                for h in &visible {
                    wins::minimize(*h);
                }
            }
            self.desk_min = visible;
        }
    }

    /// Another program asks for attention: its icon hops
    pub fn attention(&mut self, h: HWND) {
        if !cfg::anim("anim_attention") || unsafe { GetForegroundWindow() } == h {
            return;
        }
        if let Some(i) = self.items.iter().position(|i| i.wins.contains(&h)) {
            if self.items[i].bounce.is_none() {
                self.items[i].bounce = Some(Instant::now());
                self.items[i].hops = 3;
                self.last = Instant::now();
                self.wake();
            }
        }
    }

    fn bounce(&mut self, i: usize) {
        if self.look.bounce && cfg::anim_speed() > 0.01 {
            self.items[i].hops = if self.items[i].wins.is_empty() { u32::MAX } else { 1 };
            self.items[i].bounce = Some(Instant::now());
            self.wake();
        }
    }

    fn click(&mut self, i: usize) {
        let it = &self.items[i];
        match it.kind {
            Kind::Launchpad => ctx::post(ctx::msg_hwnd(), ctx::WM_TOGGLE_LAUNCHER),
            Kind::Trash => ctx::open_args("rusted:files", "recyclebin"),
            Kind::TaskView => unsafe {
                let _ = PostMessageW(Some(ctx::msg_hwnd()), crate::WM_SHORTCUT, WPARAM(20), LPARAM(0));
            },
            Kind::Desktop => self.show_desktop(),
            Kind::Sep => {}
            Kind::App => {
                if it.wins.is_empty() {
                    ctx::open(&it.launch);
                    self.bounce(i);
                    return;
                }
                let fg = unsafe { GetForegroundWindow() };
                if let Some(p) = it.wins.iter().position(|w| *w == fg) {
                    if it.wins.len() > 1 {
                        wins::activate(it.wins[(p + 1) % it.wins.len()]);
                    } else {
                        wins::minimize(fg);
                    }
                } else {
                    wins::activate(topmost(&it.wins));
                }
            }
        }
    }

    fn context(&mut self, i: usize, sx: i32, sy: i32) {
        let it = &self.items[i];
        let mut e: Vec<Entry> = Vec::new();
        let titles: Vec<String> = it.wins.iter().take(12).map(|h| wins::label(&wins::Win { hwnd: *h, exe: wins::exe_of(*h), aumid: None, title: wins::title_of(*h) }).to_string()).collect();
        match it.kind {
            Kind::Sep => return,
            Kind::Desktop | Kind::TaskView => {
                e.push(Entry::Item(7, "Dock Settings\u{2026}"));
            }
            Kind::Launchpad => {
                e.push(Entry::Item(1, "Open"));
                e.push(Entry::Sep);
                e.push(Entry::Item(7, "Dock Settings\u{2026}"));
            }
            Kind::Trash => {
                e.push(Entry::Item(1, "Open"));
                e.push(Entry::Item(6, "Empty Recycle Bin"));
                e.push(Entry::Sep);
                e.push(Entry::Item(7, "Dock Settings\u{2026}"));
            }
            Kind::App => {
                for (n, t) in titles.iter().enumerate() {
                    e.push(Entry::Item(100 + n, t));
                }
                if !titles.is_empty() {
                    e.push(Entry::Sep);
                }
                e.push(Entry::Item(1, if it.wins.is_empty() { "Open" } else { "New Window" }));
                e.push(if it.pinned { Entry::Item(2, "Remove from Dock") } else { Entry::Item(3, "Keep in Dock") });
                if it.pinned {
                    e.push(Entry::Item(8, "Move Left / Up"));
                    e.push(Entry::Item(9, "Move Right / Down"));
                }
                if !it.wins.is_empty() {
                    e.push(Entry::Sep);
                    e.push(Entry::Item(4, if it.wins.len() > 1 { "Close All Windows" } else { "Close Window" }));
                    if self.look.endtask {
                        e.push(Entry::Item(5, "End Task"));
                    }
                }
                e.push(Entry::Sep);
                e.push(Entry::Item(7, "Dock Settings\u{2026}"));
            }
        }
        let wins_list = it.wins.clone();
        let (launch, id, name, key, kind) = (it.launch.clone(), it.id.clone(), it.name.clone(), it.key.clone(), it.kind);
        let above = self.look.edge == Edge::Bottom;
        self.menu_open = true;
        let chosen = menu::show(&e, sx, sy, above);
        self.menu_open = false;
        match chosen {
            1 => match kind {
                Kind::Launchpad => ctx::post(ctx::msg_hwnd(), ctx::WM_TOGGLE_LAUNCHER),
                _ => {
                    ctx::open(&launch);
                    if let Some(i) = self.items.iter().position(|x| x.key == key) {
                        self.bounce(i);
                    }
                }
            },
            2 => {
                if cfg::anim("anim_poof") && wins_list.is_empty() {
                    if let Some(r) = self.rects.iter().find(|r| self.items.get(r.0).map(|x| x.key == key).unwrap_or(false)) {
                        self.poofs.push((r.1 + r.3 / 2.0, r.2 + r.4 / 2.0, self.look.base, Instant::now()));
                    }
                }
                self.pins.retain(|(p, _)| p.to_lowercase() != key);
                self.save();
                self.refresh(true);
            }
            3 => {
                if !id.is_empty() {
                    self.pins.push((id, name));
                    self.save();
                    self.refresh(true);
                }
            }
            4 => wins_list.iter().for_each(|h| wins::close(*h)),
            5 => {
                // end every process behind the app's windows
                let mut done: Vec<u32> = Vec::new();
                for h in &wins_list {
                    let mut pid = 0u32;
                    unsafe { GetWindowThreadProcessId(*h, Some(&mut pid)) };
                    if pid != 0 && !done.contains(&pid) {
                        done.push(pid);
                        wins::force_quit(*h);
                    }
                }
            }
            6 => unsafe {
                let _ = SHEmptyRecycleBinW(None, None, 0);
            },
            7 => ctx::open_args("rusted:settings", "dock"),
            8 | 9 => {
                if let Some(p) = self.pins.iter().position(|(p, _)| p.to_lowercase() == key) {
                    let q = if chosen == 8 { p.checked_sub(1) } else { (p + 1 < self.pins.len()).then_some(p + 1) };
                    if let Some(q) = q {
                        self.pins.swap(p, q);
                        self.save();
                        self.refresh(true);
                    }
                }
            }
            n if n >= 100 => {
                if let Some(h) = wins_list.get(n - 100) {
                    wins::activate(*h);
                }
            }
            _ => {}
        }
    }

    pub fn handle(&mut self, msg: u32, _w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_MOUSEMOVE => {
                let (x, y) = self.pt(l);
                if self.reveal < 0.5 {
                    return Some(LRESULT(0));
                }
                self.mouse = Some(self.along(x, y));
                if !self.tracking {
                    let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
                    unsafe {
                        let _ = TrackMouseEvent(&mut t);
                    }
                    self.tracking = true;
                    crate::genie::near();
                }
                self.wake();
                Some(LRESULT(0))
            }
            WM_MOUSELEAVE => {
                self.tracking = false;
                self.mouse = None;
                self.press = None;
                self.wake();
                Some(LRESULT(0))
            }
            WM_LBUTTONDOWN => {
                let (x, y) = self.pt(l);
                self.press = self.hit(x, y);
                self.awake = true;
                self.render();
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                let (x, y) = self.pt(l);
                let p = self.press.take();
                if let (Some(a), Some(b)) = (p, self.hit(x, y)) {
                    if a == b {
                        self.click(a);
                    }
                }
                self.render();
                Some(LRESULT(0))
            }
            WM_RBUTTONUP => {
                let (x, y) = self.pt(l);
                if let Some(i) = self.hit(x, y) {
                    let r = self.rects.iter().find(|r| r.0 == i).copied();
                    if let Some((_, ix, iy, w, h)) = r {
                        let (sx, sy) = match self.look.edge {
                            Edge::Bottom => (self.geom.0 + ((ix + w / 2.0) * self.k) as i32, self.geom.1 + ((iy - 8.0) * self.k) as i32),
                            Edge::Left => (self.geom.0 + ((ix + w + 8.0) * self.k) as i32, self.geom.1 + ((iy + h / 2.0) * self.k) as i32),
                            Edge::Right => (self.geom.0 + ((ix - 8.0) * self.k) as i32, self.geom.1 + ((iy + h / 2.0) * self.k) as i32),
                        };
                        self.mouse = None;
                        self.context(i, sx, sy);
                        self.wake();
                    }
                }
                Some(LRESULT(0))
            }
            WM_MOUSEACTIVATE => Some(LRESULT(MA_NOACTIVATE as isize)),
            _ => None,
        }
    }
}

/// Time of one hop of an icon in seconds
const HOP: f32 = 0.62;

type Target = (crate::genie::R4, Side);
thread_local! {
    /// where each window's icon is on screen (0 = the end of the Dock)
    static TARGETS: std::cell::RefCell<std::collections::HashMap<isize, Target>> = std::cell::RefCell::new(std::collections::HashMap::new());
}

/// Place in the Dock that a window minimizes to; None without a Dock
pub fn target(h: HWND) -> Option<Target> {
    TARGETS.with(|t| {
        let t = t.borrow();
        t.get(&(h.0 as isize)).or_else(|| t.get(&0)).copied()
    })
}

/// Top-most window (z-order) from the list
fn topmost(list: &[HWND]) -> HWND {
    unsafe {
        let mut h = GetTopWindow(None).unwrap_or_default();
        while !h.is_invalid() {
            if list.contains(&h) {
                return h;
            }
            h = GetWindow(h, GW_HWNDNEXT).unwrap_or_default();
        }
    }
    list[0]
}

/// Launchpad icon: dark tile with a colored 3 x 3 grid
/// Plate behind an icon, and its outline
pub fn plate(light: bool) -> ((f32, f32, f32, f32), (f32, f32, f32, f32)) {
    if light {
        ((1.0, 1.0, 1.0, 0.96), (0.0, 0.0, 0.0, 0.10))
    } else {
        ((0.19, 0.19, 0.21, 0.92), (1.0, 1.0, 1.0, 0.11))
    }
}

/// Background of the Dock in one of its styles
pub fn body(s: &mut Surface, style: &str, bx: f32, by: f32, bw: f32, bh: f32, r: f32, opacity: f32, border: bool) {
    s.raw = true;
    match style {
        "none" => {}
        "clear" => {
            s.shadow(bx, by, bw, bh, r, 8.0, 0.12);
            s.rrect(bx, by, bw, bh, r, (1.0, 1.0, 1.0, 0.06 * opacity.max(0.3) + 0.02));
        }
        "solid" => {
            s.shadow(bx, by, bw, bh, r, 10.0, 0.40);
            s.rrect(bx, by, bw, bh, r, (0.035, 0.035, 0.04, opacity.max(0.05)));
        }
        "accent" => {
            let a = accent();
            s.shadow(bx, by, bw, bh, r, 10.0, 0.3);
            s.rrect(bx, by, bw, bh, r, (a.0 * 0.5, a.1 * 0.5, a.2 * 0.5, opacity));
        }
        "light" => {
            s.shadow(bx, by, bw, bh, r, 10.0, 0.25);
            s.rrect(bx, by, bw, bh, r, (0.96, 0.96, 0.97, opacity));
        }
        _ => {
            // frosted: tinted body with a soft sheen along the top
            s.shadow(bx, by, bw, bh, r, 12.0, 0.38);
            s.rrect(bx, by, bw, bh, r, (0.09, 0.09, 0.11, opacity));
            s.grad(bx, by, bw, bh * 0.55, r, (1.0, 1.0, 1.0, 0.07 * opacity), (1.0, 1.0, 1.0, 0.0));
        }
    }
    if border && style != "none" {
        let c = if style == "light" { (0.0, 0.0, 0.0, 0.10) } else { (1.0, 1.0, 1.0, 0.14) };
        s.rrect_line(bx + 0.5, by + 0.5, bw - 1.0, bh - 1.0, (r - 0.5).max(0.0), c, 1.0);
    }
    s.raw = false;
}

pub fn launchpad_icon(s: &mut Surface, x: f32, y: f32, size: f32) {
    s.raw = true;
    let m = size * 0.06;
    s.rrect(x + m, y + m, size - m * 2.0, size - m * 2.0, size * 0.23, rgb(0x2c2c2e));
    s.rrect_line(x + m + 0.5, y + m + 0.5, size - m * 2.0 - 1.0, size - m * 2.0 - 1.0, size * 0.23, (1.0, 1.0, 1.0, 0.10), 1.0);
    let colors = [0xff6b6b, 0xffb84d, 0xffe066, 0x63e6be, 0x4dabf7, 0x9775fa, 0xf783ac, 0x74c0fc, 0xa9e34b];
    let cell = size * 0.16;
    let gap = size * 0.07;
    let total = cell * 3.0 + gap * 2.0;
    let ox = x + (size - total) / 2.0;
    let oy = y + (size - total) / 2.0;
    for r in 0..3 {
        for c in 0..3 {
            s.rrect(ox + c as f32 * (cell + gap), oy + r as f32 * (cell + gap), cell, cell, cell * 0.3, rgb(colors[r * 3 + c]));
        }
    }
    s.raw = false;
}

/// Width along the Dock for items that are not magnified
fn fixed_w(k: Kind) -> Option<f32> {
    match k {
        Kind::Sep => Some(SEP_W),
        Kind::Desktop => Some(DESK_W),
        _ => None,
    }
}

/// Start tile: blue rounded square with the four-pane Windows logo
pub fn start_icon(s: &mut Surface, x: f32, y: f32, size: f32) {
    s.raw = true;
    let m = size * 0.04;
    s.grad(x + m, y + m, size - m * 2.0, size - m * 2.0, size * 0.24, (0.16, 0.56, 1.0, 1.0), (0.0, 0.33, 0.80, 1.0));
    s.rrect_line(x + m + 0.5, y + m + 0.5, size - m * 2.0 - 1.0, size - m * 2.0 - 1.0, size * 0.24, (1.0, 1.0, 1.0, 0.18), 1.0);
    let cell = size * 0.19;
    let gap = size * 0.035;
    let ox = x + (size - cell * 2.0 - gap) / 2.0;
    let oy = y + (size - cell * 2.0 - gap) / 2.0;
    for r in 0..2 {
        for c in 0..2 {
            s.rrect(ox + c as f32 * (cell + gap), oy + r as f32 * (cell + gap), cell, cell, cell * 0.12, (1.0, 1.0, 1.0, 0.96));
        }
    }
    s.raw = false;
}

/// Today's date on top of a calendar app's icon
fn calendar_badge(s: &mut Surface, x: f32, y: f32, size: f32) {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    let w = size * 0.5;
    let bx = x + size - w - size * 0.04;
    let by = y + size * 0.04;
    s.raw = true;
    s.rrect(bx, by, w, w * 0.9, w * 0.18, (1.0, 1.0, 1.0, 1.0));
    s.rrect(bx, by, w, w * 0.26, w * 0.18, (1.0, 0.27, 0.23, 1.0));
    s.text(&t.wDay.to_string(), bx, by + w * 0.22, w, w * 0.66, w * 0.46, 700, (0.1, 0.1, 0.1, 1.0), Align::C);
    s.raw = false;
}

/// Pins copied from the Windows taskbar (its pinned shortcuts)
pub fn taskbar_pins() -> Vec<(String, String)> {
    let mut out = Vec::new();
    let Ok(base) = std::env::var("APPDATA") else { return out };
    let dir = std::path::Path::new(&base).join("Microsoft\\Internet Explorer\\Quick Launch\\User Pinned\\TaskBar");
    let apps = ctx::apps();
    let Ok(rd) = std::fs::read_dir(&dir) else { return out };
    let mut files: Vec<_> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().map(|e| e.eq_ignore_ascii_case("lnk")).unwrap_or(false)).collect();
    files.sort();
    for f in files {
        let name = f.file_stem().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        // prefer the Start menu entry with the same name, so the icon and launch match
        if let Some(a) = apps.iter().find(|a| a.name.eq_ignore_ascii_case(&name)) {
            out.push((a.id.clone(), a.name.clone()));
        } else if let Some(t) = crate::apps::lnk_target(&f.to_string_lossy()) {
            if t.to_lowercase().ends_with("explorer.exe") {
                out.push(("Rusted.Files".into(), "Files".into()));
            } else if !t.is_empty() {
                out.push((t, name));
            }
        }
    }
    out
}
