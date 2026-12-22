//! Menu bar at the top of the screen: logo (system menu), the active app's name, and on the right
//! search, network, volume, battery and the clock. Height, opacity, style and items come from settings.
use crate::cfg;
use crate::ctx;
use crate::gfx::{accent, alpha, rgb, Align, Surface, DIM, FG, WM_MOUSELEAVE};
use crate::menu::{self, Entry};
use crate::panel::Page;
use crate::sys::{self, Power};
use crate::tray;
use crate::wins;
use windows::Win32::Foundation::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::Shell::{SHAppBarMessage, ABE_TOP, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS, APPBARDATA};
use windows::Win32::UI::WindowsAndMessaging::*;

/// Open a panel: wParam = page, lParam = screen x of the item's middle
pub const WM_OPEN_PANEL: u32 = WM_APP + 15;

pub fn height() -> f32 {
    cfg::f("bar_height").clamp(22.0, 44.0)
}

/// Gap around a floating bar
pub fn inset() -> f32 {
    if cfg::b("bar_floating") {
        6.0
    } else {
        0.0
    }
}

/// Logical space the menu bar takes at the top of the screen
pub fn space() -> f32 {
    if cfg::b("bar_show") {
        height() + inset() * 2.0
    } else {
        0.0
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Hit {
    Logo,
    App,
    Search,
    Net,
    Vol,
    Batt,
    Control,
    Clock,
    Bell,
    Tray(u16),
    TrayMore,
}

pub struct Bar {
    hwnd: HWND,
    surf: Surface,
    k: f32,
    geom: (i32, i32, i32, i32),
    app: String,
    /// where the icon of that app comes from (empty = the logo)
    app_icon: String,
    app_hwnd: HWND,
    clock: String,
    batt: Option<(u8, bool)>,
    vol: Option<(f32, bool)>,
    online: bool,
    hits: Vec<(Hit, f32, f32)>,
    hover: Option<Hit>,
    press: Option<Hit>,
    tracking: bool,
    hidden: bool,
    appbar: bool,
    off: bool,
    /// menu bar item whose panel is open
    open: Option<Hit>,
    tray: Vec<tray::Icon>,
    tray_keys: Vec<String>,
    last_click: Option<(Hit, std::time::Instant)>,
    /// the bar comes down when Rusted starts
    intro: Option<std::time::Instant>,
}

impl Bar {
    pub fn new(hwnd: HWND) -> Self {
        let k = ctx::scale();
        let mut b = Bar {
            hwnd,
            surf: Surface::new(k).expect("Direct2D"),
            k,
            geom: (0, 0, 0, 0),
            app: String::new(),
            app_icon: String::new(),
            app_hwnd: HWND::default(),
            clock: sys::clock(),
            batt: None,
            vol: None,
            online: true,
            hits: Vec::new(),
            hover: None,
            press: None,
            tracking: false,
            hidden: false,
            appbar: false,
            off: !cfg::b("bar_show"),
            open: None,
            tray: Vec::new(),
            tray_keys: Vec::new(),
            last_click: None,
            intro: cfg::anim("anim_start").then(std::time::Instant::now),
        };
        if b.intro.is_some() {
            ctx::animate();
        }
        b.place();
        b.reserve();
        b.status();
        b.foreground();
        b
    }

    fn place(&mut self) {
        let (mon, _) = ctx::screen();
        self.geom = (mon.left, mon.top, mon.right - mon.left, ((height() + inset() * 2.0) * self.k) as i32);
    }

    /// Mode pratinjau: daftarkan bar sebagai appbar ke Explorer supaya jendela yang dimaksimalkan mulai di bawahnya
    fn reserve(&mut self) {
        if ctx::shell() {
            return;
        }
        if self.off {
            self.release();
            return;
        }
        let (gx, gy, gw, gh) = self.geom;
        let mut d = APPBARDATA { cbSize: std::mem::size_of::<APPBARDATA>() as u32, hWnd: self.hwnd, uCallbackMessage: WM_APP + 50, uEdge: ABE_TOP, ..Default::default() };
        unsafe {
            if !self.appbar {
                if SHAppBarMessage(ABM_NEW, &mut d) == 0 {
                    return;
                }
                self.appbar = true;
            }
            d.rc = RECT { left: gx, top: gy, right: gx + gw, bottom: gy + gh };
            SHAppBarMessage(ABM_QUERYPOS, &mut d);
            d.rc.bottom = d.rc.top + gh;
            SHAppBarMessage(ABM_SETPOS, &mut d);
            self.geom = (d.rc.left, d.rc.top, d.rc.right - d.rc.left, gh);
        }
    }

    pub fn release(&mut self) {
        if self.appbar {
            let mut d = APPBARDATA { cbSize: std::mem::size_of::<APPBARDATA>() as u32, hWnd: self.hwnd, ..Default::default() };
            unsafe { SHAppBarMessage(ABM_REMOVE, &mut d) };
            self.appbar = false;
        }
    }

    pub fn height_px(&self) -> i32 {
        if self.off {
            0
        } else {
            self.geom.3
        }
    }

    /// Settings changed: size, items and visibility
    pub fn settings_changed(&mut self) {
        let off = !cfg::b("bar_show");
        if off != self.off {
            self.off = off;
            unsafe {
                let _ = ShowWindow(self.hwnd, if off { SW_HIDE } else { SW_SHOWNOACTIVATE });
            }
        }
        self.clock = sys::clock();
        self.place();
        self.reserve();
        self.render();
    }

    pub fn screen_changed(&mut self) {
        self.k = ctx::scale();
        self.surf = Surface::new(self.k).expect("Direct2D");
        self.place();
        self.reserve();
        self.render();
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

    /// Jam: gambar ulang kalau menitnya berganti
    pub fn clock_tick(&mut self) {
        let c = sys::clock();
        if c != self.clock {
            self.clock = c;
            self.render();
        }
    }

    pub fn status(&mut self) {
        let (b, v, o) = (sys::battery(), sys::volume(), sys::online());
        if b != self.batt || v != self.vol || o != self.online {
            self.batt = b;
            self.vol = v;
            self.online = o;
            self.render();
        }
    }

    /// App di depan berganti
    pub fn foreground(&mut self) {
        let mut fg = unsafe { GetForegroundWindow() };
        if fg.is_invalid() || (fg == self.app_hwnd && wins::is_app_window(fg)) {
            return;
        }
        if !wins::is_app_window(fg) {
            let mut pid = 0;
            unsafe { GetWindowThreadProcessId(fg, Some(&mut pid)) };
            // our own panels, and menus or dialogs of the Rusted apps, do not change the active app
            let mut c = [0u16; 32];
            let n = unsafe { GetClassNameW(fg, &mut c) }.max(0) as usize;
            if pid == std::process::id() || String::from_utf16_lossy(&c[..n]) == "RustedPopup" {
                return;
            }
            // a maximized app is still what fills the screen
            fg = wins::maximized().unwrap_or(fg);
            if fg == self.app_hwnd {
                return;
            }
        }
        let (name, icon) = if wins::is_app_window(fg) {
            let w = wins::Win { hwnd: fg, exe: wins::exe_of(fg), aumid: wins::aumid_of(fg), title: wins::title_of(fg) };
            (wins::app_name(&w), crate::dock::icon_of(&w))
        } else {
            (String::new(), String::new())
        };
        self.app_hwnd = fg;
        let name = if name.is_empty() { "Desktop".to_string() } else { name };
        if name != self.app || icon != self.app_icon {
            self.app = name;
            self.app_icon = icon;
            self.render();
        }
    }

    pub fn render(&mut self) {
        if self.hidden || self.geom.2 == 0 {
            return;
        }
        let (gx, gy, gw, gh) = self.geom;
        if self.surf.begin(gw, gh).is_err() {
            return;
        }
        let ins = inset();
        let w = gw as f32 / self.k - ins * 2.0;
        let h = height();
        self.hits.clear();
        let hover = self.hover;
        let press = self.press.or(self.open);
        let s = &mut self.surf;
        let op = cfg::f("bar_opacity").clamp(0.0, 1.0);
        let style = cfg::s("bar_style");
        // everything is drawn relative to the bar's own corner
        let (ox, oy) = (ins, ins);
        let radius = if ins > 0.0 { 10.0 } else { 0.0 };
        if ins > 0.0 {
            s.shadow(ox, oy, w, h, radius, 6.0, 0.3);
        }
        match style.as_str() {
            "accent" => {
                let a = accent();
                s.rrect(ox, oy, w, h, radius, (a.0 * 0.55, a.1 * 0.55, a.2 * 0.55, op));
            }
            "gradient" => {
                let a = accent();
                s.grad(ox, oy, w, h, radius, (a.0 * 0.4, a.1 * 0.4, a.2 * 0.4, op), (0.0, 0.0, 0.0, op));
            }
            _ => s.rrect(ox, oy, w, h, radius, (0.0, 0.0, 0.0, op)),
        }
        if ins > 0.0 {
            s.rrect_line(ox + 0.5, oy + 0.5, w - 1.0, h - 1.0, radius, (1.0, 1.0, 1.0, 0.10), 1.0);
        } else {
            s.line(0.0, h - 0.5, w, h - 0.5, (1.0, 1.0, 1.0, 0.07), 1.0);
        }
        // colored backgrounds keep light text in every theme
        s.raw = style == "accent" || style == "gradient";
        let fs = (h * 0.43).clamp(11.0, 16.0);
        let pad = (h * 0.1).max(2.0);

        let hl = |s: &mut Surface, hit: Hit, x: f32, bw: f32| {
            if hover == Some(hit) || press == Some(hit) {
                s.rrect(ox + x, oy + pad, bw, h - pad * 2.0, 6.0, alpha(FG, if press == Some(hit) { 0.22 } else { 0.13 }));
            }
        };

        // logo
        let mut x = 8.0;
        hl(s, Hit::Logo, x, 34.0);
        let size = (h * 0.5).round();
        let (ix, iy) = (ox + x + 17.0 - size / 2.0, oy + (h - size) / 2.0);
        if self.app_icon.is_empty() || !cfg::b("bar_app_icon") {
            logo(s, ox + x + 17.0, oy + h / 2.0, h / 30.0);
        } else if let Some(k) = crate::icons::Kind::from_launch(&self.app_icon) {
            crate::icons::draw(s, k, ix, iy, size);
        } else {
            match ctx::icon(&self.app_icon, &self.app_icon, 128) {
                Some(px) => s.image(&self.app_icon, &px, ix, iy, size, size),
                None => crate::gfx::placeholder(s, &self.app, ix, iy, size),
            }
        }
        self.hits.push((Hit::Logo, x, 34.0));
        x += 38.0;
        // app name
        let weight = if cfg::b("bar_app_bold") { 700 } else { 500 };
        let aw = s.measure(&self.app, fs, weight).min(360.0) + 18.0;
        hl(s, Hit::App, x, aw);
        s.text(&self.app, ox + x + 9.0, oy, aw - 18.0, h, fs, weight, FG, Align::L);
        self.hits.push((Hit::App, x, aw));

        // right side
        let mut r = w - 8.0;
        let cw = s.measure(&self.clock, fs, 500) + 18.0;
        r -= cw;
        hl(s, Hit::Clock, r, cw);
        s.text(&self.clock, ox + r + 8.0, oy, cw - 12.0, h, fs, 500, FG, Align::L);
        self.hits.push((Hit::Clock, r, cw));
        if cfg::b("bar_show_control") {
            r -= 34.0;
            hl(s, Hit::Control, r, 32.0);
            // two small switches, one on and one off
            let (cx, cy, u) = (ox + r + 16.0, oy + h / 2.0, h / 30.0);
            for (dy, on) in [(-4.0 * u, true), (4.0 * u, false)] {
                let (pw, ph) = (15.0 * u, 6.4 * u);
                let (x0, y0) = (cx - pw / 2.0, cy + dy - ph / 2.0);
                if on {
                    s.rrect(x0, y0, pw, ph, ph / 2.0, FG);
                    s.circle(x0 + pw - ph / 2.0, cy + dy, ph / 2.0 - 1.3 * u, rgb(0x000000));
                } else {
                    s.rrect_line(x0 + 0.5, y0 + 0.5, pw - 1.0, ph - 1.0, ph / 2.0, FG, 1.1);
                    s.circle(x0 + ph / 2.0, cy + dy, ph / 2.0 - 1.6 * u, FG);
                }
            }
            self.hits.push((Hit::Control, r, 32.0));
        }

        if let (Some((pct, charging)), true) = (self.batt, cfg::b("bar_show_battery")) {
            let label = if cfg::b("bar_battery_pct") { format!("{pct}%") } else { String::new() };
            let tw = if label.is_empty() { 0.0 } else { s.measure(&label, fs - 1.0, 500) };
            let bw = tw + 46.0;
            r -= bw + 2.0;
            hl(s, Hit::Batt, r, bw);
            s.text(&label, ox + r + 9.0, oy, tw, h, fs - 1.0, 500, FG, Align::L);
            battery(s, ox + r + 14.0 + tw, oy + h / 2.0, pct, charging);
            self.hits.push((Hit::Batt, r, bw));
        }

        let icon_btn = |s: &mut Surface, hits: &mut Vec<(Hit, f32, f32)>, r: &mut f32, hit: Hit, ch: char, c| {
            *r -= 32.0;
            hl(s, hit, *r, 30.0);
            s.glyph(ch, ox + *r, oy, 30.0, h, fs + 1.0, c);
            hits.push((hit, *r, 30.0));
            *r -= 2.0;
        };
        let vol_glyph = match self.vol {
            Some((_, true)) | None => '\u{E74F}',
            Some((v, _)) if v < 0.34 => '\u{E993}',
            Some((v, _)) if v < 0.67 => '\u{E994}',
            _ => '\u{E995}',
        };
        if cfg::b("bar_show_volume") {
            icon_btn(s, &mut self.hits, &mut r, Hit::Vol, vol_glyph, FG);
        }
        if cfg::b("bar_show_net") {
            icon_btn(s, &mut self.hits, &mut r, Hit::Net, if self.online { '\u{E701}' } else { '\u{EB5E}' }, if self.online { FG } else { DIM });
        }
        if cfg::b("bar_show_bell") {
            let unread = crate::notify::UNREAD.load(std::sync::atomic::Ordering::Relaxed) > 0;
            icon_btn(s, &mut self.hits, &mut r, Hit::Bell, '\u{EA8F}', FG);
            if unread {
                s.circle(ox + r + 23.0, oy + h / 2.0 - 5.0, 3.2, crate::gfx::ACCENT);
            }
        }
        if cfg::b("bar_show_search") {
            icon_btn(s, &mut self.hits, &mut r, Hit::Search, '\u{E721}', FG);
        }

        // icons of background programs
        let mut keys = Vec::new();
        if cfg::b("bar_show_tray") && !self.tray.is_empty() {
            r -= 6.0;
            let max = cfg::f("bar_tray_max").clamp(0.0, 20.0) as usize;
            let n = self.tray.len();
            let fit = if n <= max { n } else { max };
            if n > fit {
                icon_btn(s, &mut self.hits, &mut r, Hit::TrayMore, '\u{E712}', FG);
            }
            let size = (h * 0.56).round();
            for i in (0..fit).rev() {
                r -= size + 12.0;
                hl(s, Hit::Tray(i as u16), r, size + 10.0);
                let ic = &self.tray[i];
                let key = format!("tray{}", ic.gen);
                if let Some(px) = &ic.px {
                    let (ix, iy) = (ox + r + 5.0, oy + (h - size) / 2.0);
                    s.image(&key, px, ix, iy, size, size);
                    let k = self.k;
                    tray::placed(ic.hwnd, ic.uid, RECT { left: gx + (ix * k) as i32, top: gy, right: gx + ((ix + size) * k) as i32, bottom: gy + gh });
                }
                keys.push(key);
                self.hits.push((Hit::Tray(i as u16), r, size + 10.0));
            }
        }
        for k in &self.tray_keys {
            if !keys.contains(k) {
                s.forget(k);
            }
        }
        self.tray_keys = keys;

        self.surf.raw = false;
        let up = (self.away() * gh as f32) as i32;
        self.surf.present(self.hwnd, gx, gy - up, gw, gh);
    }

    /// Hidden part of the bar while it comes down (0..1)
    fn away(&self) -> f32 {
        let d = cfg::dur(0.6);
        self.intro.map(|t| 1.0 - crate::gfx::ease_out(t.elapsed().as_secs_f32() / d.max(0.001))).unwrap_or(0.0)
    }

    pub fn tick(&mut self) -> bool {
        if self.intro.is_none() {
            return false;
        }
        if self.away() <= 0.0 {
            self.intro = None;
        }
        self.render();
        self.intro.is_some()
    }

    fn hit(&self, x: f32) -> Option<Hit> {
        let x = x - inset();
        self.hits.iter().find(|(_, hx, hw)| x >= *hx && x < hx + hw).map(|h| h.0)
    }

    fn screen_pt(&self, hit: Hit) -> (i32, i32) {
        let x = self.hits.iter().find(|h| h.0 == hit).map(|h| h.1).unwrap_or(0.0);
        (self.geom.0 + ((x + inset()) * self.k) as i32, self.geom.1 + self.geom.3)
    }

    fn click(&mut self, hit: Hit) {
        match hit {
            Hit::Logo => self.system_menu(),
            Hit::App => self.app_menu(),
            Hit::Search => ctx::post(ctx::msg_hwnd(), ctx::WM_TOGGLE_LAUNCHER),
            Hit::Net => self.panel(Hit::Net, Page::Wifi),
            Hit::Vol => self.panel(Hit::Vol, Page::Sound),
            Hit::Batt => self.panel(Hit::Batt, Page::Battery),
            Hit::Control => self.panel(Hit::Control, Page::Control),
            Hit::Clock => self.panel(Hit::Clock, Page::Calendar),
            Hit::Bell => self.panel(Hit::Bell, Page::Notes),
            Hit::Tray(i) => {
                let twice = self.last_click.map(|(h, t)| h == hit && t.elapsed().as_millis() < unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() } as u128).unwrap_or(false);
                self.last_click = if twice { None } else { Some((hit, std::time::Instant::now())) };
                self.tray_click(i as usize, if twice { tray::Button::Double } else { tray::Button::Left });
            }
            Hit::TrayMore => self.tray_menu(),
        }
    }

    fn tray_click(&self, i: usize, b: tray::Button) {
        if let Some(ic) = self.tray.get(i) {
            let mut p = POINT::default();
            unsafe {
                let _ = GetCursorPos(&mut p);
            }
            tray::click(ic, b, p.x, p.y);
        }
    }

    /// Icons that do not fit on the bar, by name
    fn tray_menu(&mut self) {
        let max = cfg::f("bar_tray_max").clamp(0.0, 20.0) as usize;
        let rest: Vec<(usize, String)> = self.tray.iter().enumerate().skip(max).map(|(i, t)| {
            let name = t.tip.lines().next().unwrap_or("").trim().to_string();
            (i, if name.is_empty() { std::path::Path::new(&wins::exe_of(t.hwnd)).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Program".into()) } else { name })
        }).collect();
        let e: Vec<Entry> = rest.iter().map(|(i, n)| Entry::Item(i + 1, n)).collect();
        let (x, y) = self.screen_pt(Hit::TrayMore);
        let id = menu::show(&e, x, y, false);
        self.hover = None;
        self.render();
        if id > 0 {
            // most programs keep their commands in the menu of the right button
            self.tray_click(id - 1, tray::Button::Right);
        }
    }

    /// Programs that ended without removing their icon
    pub fn tray_changed_if_gone(&mut self) {
        if self.tray.iter().any(|t| !unsafe { IsWindow(Some(t.hwnd)) }.as_bool()) {
            self.tray_changed();
        }
    }

    pub fn tray_changed(&mut self) {
        self.tray = tray::icons();
        self.render();
    }

    /// Ask the shell to open a panel under an item (done by message: the bar is busy right now)
    fn panel(&self, hit: Hit, page: Page) {
        let (x, w) = self.hits.iter().find(|h| h.0 == hit).map(|h| (h.1, h.2)).unwrap_or((0.0, 0.0));
        let cx = self.geom.0 + ((x + inset() + w / 2.0) * self.k) as i32;
        unsafe {
            let _ = PostMessageW(Some(ctx::msg_hwnd()), WM_OPEN_PANEL, WPARAM(page as usize), LPARAM(cx as isize));
        }
    }

    /// Open a panel from the keyboard, under its item (or the right end of the bar when it is not shown)
    pub fn panel_key(&self, page: Page) {
        let hit = match page {
            Page::Wifi => Hit::Net,
            Page::Sound => Hit::Vol,
            Page::Battery => Hit::Batt,
            Page::Control => Hit::Control,
            Page::Calendar => Hit::Clock,
            Page::Notes => Hit::Bell,
            Page::Snap => Hit::App,
        };
        if self.hits.iter().any(|h| h.0 == hit) {
            self.panel(hit, page);
        } else {
            unsafe {
                let _ = PostMessageW(Some(ctx::msg_hwnd()), WM_OPEN_PANEL, WPARAM(page as usize), LPARAM((self.geom.0 + self.geom.2) as isize));
            }
        }
    }

    /// Bottom of the bar in screen pixels
    pub fn bottom(&self) -> i32 {
        self.geom.1 + self.height_px()
    }

    /// Keep the item highlighted while its panel is open
    pub fn mark(&mut self, page: Option<Page>) {
        let h = page.map(|p| match p {
            Page::Wifi => Hit::Net,
            Page::Sound => Hit::Vol,
            Page::Battery => Hit::Batt,
            Page::Control => Hit::Control,
            Page::Calendar => Hit::Clock,
            Page::Notes => Hit::Bell,
            Page::Snap => Hit::App,
        });
        if h != self.open {
            self.open = h;
            self.render();
        }
    }

    /// Explorer started again: it forgot the space reserved for the bar
    pub fn explorer_restarted(&mut self) {
        self.appbar = false;
        self.place();
        self.reserve();
        self.render();
    }

    pub fn system_menu(&mut self) {
        let (x, y) = self.screen_pt(Hit::Logo);
        let back = if ctx::installed() { "Remove Rusted and Return to Explorer" } else { "Return to Explorer" };
        let mut e = vec![
            Entry::Item(7, "About Rusted"),
            Entry::Sep,
            Entry::Item(1, "System Settings\u{2026}"),
            Entry::Item(6, "Rusted Settings\u{2026}"),
            Entry::Item(2, "Task Manager"),
            Entry::Item(3, "Terminal"),
            Entry::Item(4, "Files"),
            Entry::Item(5, "Windows Tweaks"),
            Entry::Sep,
            Entry::Item(10, "Sleep"),
            Entry::Item(11, "Restart\u{2026}"),
            Entry::Item(12, "Shut Down\u{2026}"),
            Entry::Sep,
            Entry::Item(13, "Lock Screen"),
            Entry::Item(14, "Sign Out\u{2026}"),
            Entry::Sep,
        ];
        if ctx::shell() {
            e.push(Entry::Item(20, back));
        } else {
            e.push(Entry::Item(21, "Quit Rusted"));
        }
        self.press = Some(Hit::Logo);
        self.render();
        let id = menu::show(&e, x, y, false);
        self.press = None;
        self.hover = None;
        self.render();
        match id {
            7 => ctx::open_args("rusted:settings", "about"),
            1 => ctx::open("rusted:system"),
            2 => ctx::open("rusted:taskmgr"),
            3 => ctx::open("wt.exe"),
            4 => ctx::post(ctx::msg_hwnd(), ctx::WM_WIN_E),
            5 => ctx::open("rusted:tweaks"),
            6 => ctx::open("rusted:settings"),
            10 => sys::power(Power::Sleep),
            11 => {
                if confirm("Are you sure you want to restart your computer now?") {
                    sys::power(Power::Restart)
                }
            }
            12 => {
                if confirm("Are you sure you want to shut down your computer now?") {
                    sys::power(Power::Shutdown)
                }
            }
            13 => sys::power(Power::Lock),
            14 => {
                if confirm("Are you sure you want to sign out? All open apps will be closed.") {
                    sys::power(Power::SignOut)
                }
            }
            20 => ctx::post(ctx::msg_hwnd(), ctx::WM_EMERGENCY),
            21 => unsafe { PostQuitMessage(0) },
            _ => {}
        }
    }

    fn app_menu(&mut self) {
        let fg = self.app_hwnd;
        if fg.is_invalid() || !wins::is_app_window(fg) {
            return;
        }
        let (x, y) = self.screen_pt(Hit::App);
        let e = [Entry::Item(1, "Minimize"), Entry::Item(2, "Maximize / Restore"), Entry::Item(5, "Window Layouts\u{2026}"), Entry::Sep, Entry::Item(3, "Close Window"), Entry::Item(4, "Force Quit")];
        self.press = Some(Hit::App);
        self.render();
        let id = menu::show(&e, x, y, false);
        self.press = None;
        self.hover = None;
        self.render();
        unsafe {
            match id {
                1 => wins::minimize(fg),
                2 => {
                    crate::genie::zoom(fg, !IsZoomed(fg).as_bool());
                }
                3 => wins::close(fg),
                5 => self.panel(Hit::App, Page::Snap),
                4 => {
                    if confirm(&format!("Force quit {}? Any unsaved work will be lost.", self.app)) {
                        wins::force_quit(fg)
                    }
                }
                _ => {}
            }
        }
    }

    pub fn handle(&mut self, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        let x = (l.0 & 0xffff) as i16 as f32 / self.k;
        match msg {
            WM_MOUSEMOVE => {
                if !self.tracking {
                    let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
                    unsafe {
                        let _ = TrackMouseEvent(&mut t);
                    }
                    self.tracking = true;
                }
                let h = self.hit(x);
                if h != self.hover {
                    self.hover = h;
                    self.render();
                }
                Some(LRESULT(0))
            }
            WM_MOUSELEAVE => {
                self.tracking = false;
                self.hover = None;
                self.press = None;
                self.render();
                Some(LRESULT(0))
            }
            WM_LBUTTONDOWN => {
                self.press = self.hit(x);
                self.render();
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                let p = self.press.take();
                self.render();
                if let Some(h) = p.filter(|p| Some(*p) == self.hit(x)) {
                    self.click(h);
                }
                Some(LRESULT(0))
            }
            WM_RBUTTONUP => {
                if let Some(Hit::Tray(i)) = self.hit(x) {
                    self.tray_click(i as usize, tray::Button::Right);
                }
                Some(LRESULT(0))
            }
            WM_MOUSEWHEEL => {
                // mouse wheel anywhere on the bar changes the volume
                let d = ((w.0 >> 16) & 0xffff) as i16 as f32 / 120.0;
                sys::change_volume(d * 0.04);
                self.status();
                Some(LRESULT(0))
            }
            WM_MOUSEACTIVATE => Some(LRESULT(MA_NOACTIVATE as isize)),
            _ => None,
        }
    }
}

pub fn confirm(text: &str) -> bool {
    crate::popup::dialog(None, text, &["Continue", "Cancel"], 1) == 0
}

/// Menu bar logo; style from settings
pub fn logo(s: &mut Surface, cx: f32, cy: f32, k: f32) {
    match cfg::s("bar_logo").as_str() {
        "dot" => s.circle(cx, cy, 5.5 * k, FG),
        "accent" => {
            s.circle(cx, cy, 7.0 * k, accent());
            s.circle(cx, cy, 2.5 * k, rgb(0xffffff));
        }
        "windows" => {
            let (q, g) = (6.5 * k, 1.2 * k);
            for (dx, dy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let x = if dx < 0.0 { cx - q - g / 2.0 } else { cx + g / 2.0 };
                let y = if dy < 0.0 { cy - q - g / 2.0 } else { cy + g / 2.0 };
                s.rrect(x, y, q, q, 1.0, FG);
            }
        }
        _ => {
            s.rrect(cx - 7.5 * k, cy - 7.5 * k, 15.0 * k, 15.0 * k, 4.5 * k, FG);
            s.rrect(cx - 4.5 * k, cy - 4.5 * k, 9.0 * k, 9.0 * k, 2.5 * k, rgb(0x000000));
            s.circle(cx, cy, 2.0 * k, FG);
        }
    }
}

/// Baterai gaya macOS: badan bulat, isi sesuai persen, kutub kecil di kanan
pub fn battery(s: &mut Surface, x: f32, cy: f32, pct: u8, charging: bool) {
    let (w, h) = (24.0, 12.0);
    let y = cy - h / 2.0;
    s.rrect_line(x + 0.5, y + 0.5, w - 1.0, h - 1.0, 3.5, alpha(FG, 0.55), 1.0);
    s.rrect(x + w + 1.0, cy - 2.5, 2.0, 5.0, 1.0, alpha(FG, 0.55));
    let fill = (w - 4.0) * (pct as f32 / 100.0).clamp(0.05, 1.0);
    let c = if charging {
        rgb(0x30d158)
    } else if pct <= 20 {
        rgb(0xff453a)
    } else {
        FG
    };
    s.rrect(x + 2.0, y + 2.0, fill, h - 4.0, 2.0, c);
}
