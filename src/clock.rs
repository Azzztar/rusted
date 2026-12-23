//! Clock: world clock, alarms, timers and a stopwatch. Alarms and timers are kept in a file that the
//! Rusted shell watches, so they ring with this window closed.
use crate::alarms::{self, Alarm, Store, Timer};
use crate::appkit::{self, App, Spec, BG};
use crate::cfg;
use crate::ctx;
use crate::gfx::{alpha, Align, Color, Surface, ACCENT, DIM, FG};
use crate::icons::Kind;
use crate::popup;
use crate::ui::{self, Input, Kit, T_BODY, T_SMALL};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime};
use windows::Win32::System::Time::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// City and the Windows name of its time zone
const CITIES: [(&str, &str); 48] = [
    ("Jakarta", "SE Asia Standard Time"),
    ("Makassar", "Singapore Standard Time"),
    ("Jayapura", "Tokyo Standard Time"),
    ("Singapore", "Singapore Standard Time"),
    ("Kuala Lumpur", "Singapore Standard Time"),
    ("Bangkok", "SE Asia Standard Time"),
    ("Hanoi", "SE Asia Standard Time"),
    ("Manila", "Singapore Standard Time"),
    ("Hong Kong", "China Standard Time"),
    ("Beijing", "China Standard Time"),
    ("Taipei", "Taipei Standard Time"),
    ("Seoul", "Korea Standard Time"),
    ("Tokyo", "Tokyo Standard Time"),
    ("Sydney", "AUS Eastern Standard Time"),
    ("Brisbane", "E. Australia Standard Time"),
    ("Perth", "W. Australia Standard Time"),
    ("Auckland", "New Zealand Standard Time"),
    ("Dhaka", "Bangladesh Standard Time"),
    ("Mumbai", "India Standard Time"),
    ("Karachi", "Pakistan Standard Time"),
    ("Dubai", "Arabian Standard Time"),
    ("Mecca", "Arab Standard Time"),
    ("Riyadh", "Arab Standard Time"),
    ("Tehran", "Iran Standard Time"),
    ("Istanbul", "Turkey Standard Time"),
    ("Moscow", "Russian Standard Time"),
    ("Cairo", "Egypt Standard Time"),
    ("Nairobi", "E. Africa Standard Time"),
    ("Johannesburg", "South Africa Standard Time"),
    ("Lagos", "W. Central Africa Standard Time"),
    ("Athens", "GTB Standard Time"),
    ("Berlin", "W. Europe Standard Time"),
    ("Amsterdam", "W. Europe Standard Time"),
    ("Paris", "Romance Standard Time"),
    ("Madrid", "Romance Standard Time"),
    ("Rome", "W. Europe Standard Time"),
    ("London", "GMT Standard Time"),
    ("Lisbon", "GMT Standard Time"),
    ("Reykjavik", "Greenwich Standard Time"),
    ("S\u{00E3}o Paulo", "E. South America Standard Time"),
    ("Buenos Aires", "Argentina Standard Time"),
    ("New York", "Eastern Standard Time"),
    ("Toronto", "Eastern Standard Time"),
    ("Chicago", "Central Standard Time"),
    ("Mexico City", "Central Standard Time (Mexico)"),
    ("Denver", "Mountain Standard Time"),
    ("Los Angeles", "Pacific Standard Time"),
    ("Honolulu", "Hawaiian Standard Time"),
];

const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

/// "Wednesday, 23 December"
pub fn date_line(t: &windows::Win32::Foundation::SYSTEMTIME) -> String {
    const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    format!("{}, {} {}", DAYS[t.wDayOfWeek as usize % 7], t.wDay, MONTHS[(t.wMonth as usize + 11) % 12])
}

const H_NAV: u32 = 1;
const H_ADD: u32 = 10;
const H_SEARCH: u32 = 11;
const H_START: u32 = 12;
const H_LAP: u32 = 13;
const H_CUSTOM: u32 = 14;
const H_PRESET: u32 = 20;
const H_DEL: u32 = 1000;
const H_CITY: u32 = 2000;
const H_TIME: u32 = 3000;
const H_LABEL: u32 = 4000;
const H_ON: u32 = 5000;
const H_PAUSE: u32 = 6000;
const H_DAY: u32 = 10_000;

const PRESETS: [u64; 8] = [1, 3, 5, 10, 15, 25, 45, 60];

struct Clock {
    hwnd: HWND,
    kit: Kit,
    page: usize,
    store: Store,
    seen: Option<std::time::SystemTime>,
    zones: Vec<(String, Option<DYNAMIC_TIME_ZONE_INFORMATION>)>,
    adding: bool,
    search: Input,
    run: Option<Instant>,
    before: Duration,
    laps: Vec<Duration>,
}

fn all_zones() -> Vec<DYNAMIC_TIME_ZONE_INFORMATION> {
    let mut v = Vec::new();
    unsafe {
        for i in 0..400 {
            let mut z = DYNAMIC_TIME_ZONE_INFORMATION::default();
            if EnumDynamicTimeZoneInformation(i, &mut z) != 0 {
                break;
            }
            v.push(z);
        }
    }
    v
}

fn key_of(z: &DYNAMIC_TIME_ZONE_INFORMATION) -> String {
    let n = z.TimeZoneKeyName.iter().position(|c| *c == 0).unwrap_or(0);
    String::from_utf16_lossy(&z.TimeZoneKeyName[..n])
}

pub fn hm(h: u32, m: u32) -> String {
    if cfg::b("bar_24h") {
        format!("{h:02}:{m:02}")
    } else {
        format!("{}:{m:02} {}", if h % 12 == 0 { 12 } else { h % 12 }, if h < 12 { "AM" } else { "PM" })
    }
}

/// "7", "7:30", "19.30", "7:30 pm"
fn parse_time(t: &str) -> Option<(u32, u32)> {
    let t = t.trim().to_lowercase();
    let pm = t.ends_with("pm");
    let am = t.ends_with("am");
    let t = t.trim_end_matches("pm").trim_end_matches("am").trim();
    let (h, m) = t.split_once([':', '.', ' ']).unwrap_or((t, "0"));
    let (mut h, m): (u32, u32) = (h.trim().parse().ok()?, m.trim().parse().ok()?);
    if (pm || am) && (h > 12 || h == 0) {
        return None;
    }
    if pm && h < 12 {
        h += 12;
    } else if am && h == 12 {
        h = 0;
    }
    (h < 24 && m < 60).then_some((h, m))
}

/// "5" = minutes, "1:30" = minutes and seconds, "1:00:00"
fn parse_span(t: &str) -> Option<u64> {
    let p: Vec<u64> = t.trim().split([':', '.']).map(|x| x.trim().parse().ok()).collect::<Option<_>>()?;
    let s = match p.as_slice() {
        [m] => m * 60,
        [m, s] => m * 60 + s,
        [h, m, s] => h * 3600 + m * 60 + s,
        _ => return None,
    };
    (s > 0 && s <= 99 * 3600).then_some(s)
}

fn span(ms: u64) -> String {
    let s = ms.div_ceil(1000);
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}

fn watch(d: Duration) -> String {
    let ms = d.as_millis();
    let s = ms / 1000;
    let c = ms / 10 % 100;
    if s >= 3600 {
        format!("{}:{:02}:{:02}.{c:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{:02}:{:02}.{c:02}", s / 60, s % 60)
    }
}

/// Part of a circle, clockwise from the top
fn arc(s: &mut Surface, cx: f32, cy: f32, r: f32, t: f32, c: Color, w: f32) {
    let n = (t.clamp(0.0, 1.0) * 120.0).ceil().max(1.0) as usize;
    let p = |i: usize| {
        let a = t * std::f32::consts::TAU * i as f32 / n as f32 - std::f32::consts::FRAC_PI_2;
        (cx + r * a.cos(), cy + r * a.sin())
    };
    for i in 0..n {
        let (a, b) = (p(i), p(i + 1));
        s.line(a.0, a.1, b.0, b.1, c, w);
        if i > 0 {
            s.circle(a.0, a.1, w / 2.0, c);
        }
    }
}

/// Small analog clock face
pub fn face(s: &mut Surface, cx: f32, cy: f32, r: f32, h: f32, m: f32, sec: Option<f32>, day: bool) {
    s.raw = true;
    let (bg, ink): (Color, Color) = if day { ((0.96, 0.96, 0.97, 1.0), (0.1, 0.1, 0.12, 1.0)) } else { ((0.16, 0.16, 0.2, 1.0), (0.95, 0.95, 0.97, 1.0)) };
    s.circle(cx, cy, r, bg);
    for i in 0..12 {
        let a = i as f32 * std::f32::consts::TAU / 12.0;
        let (sn, cs) = a.sin_cos();
        let l = if i % 3 == 0 { 0.78 } else { 0.86 };
        s.line(cx + sn * r * l, cy - cs * r * l, cx + sn * r * 0.93, cy - cs * r * 0.93, alpha(ink, 0.55), r * 0.035);
    }
    let hand = |t: f32, l: f32, w: f32, c: Color| {
        let (sn, cs) = (t * std::f32::consts::TAU).sin_cos();
        s.line(cx - sn * r * 0.1, cy + cs * r * 0.1, cx + sn * r * l, cy - cs * r * l, c, w);
    };
    hand((h + m / 60.0) / 12.0, 0.5, r * 0.085, ink);
    hand(m / 60.0, 0.74, r * 0.06, ink);
    if let Some(sec) = sec {
        hand(sec / 60.0, 0.8, r * 0.025, (1.0, 0.58, 0.0, 1.0));
    }
    s.circle(cx, cy, r * 0.06, (1.0, 0.58, 0.0, 1.0));
    s.raw = false;
}

impl Clock {
    fn reload(&mut self) {
        self.store = alarms::load();
        self.seen = std::fs::metadata(cfg::dir().join("clock.txt")).and_then(|m| m.modified()).ok();
        let all = all_zones();
        self.zones = self
            .store
            .zones
            .iter()
            .map(|c| {
                let key = CITIES.iter().find(|x| x.0 == c).map(|x| x.1).unwrap_or("");
                (c.clone(), all.iter().find(|z| key_of(z) == key).copied())
            })
            .collect();
    }

    fn save(&mut self) {
        alarms::save(&self.store);
        self.reload();
        appkit::redraw(self.hwnd);
    }

    fn elapsed(&self) -> Duration {
        self.before + self.run.map(|r| r.elapsed()).unwrap_or_default()
    }

    fn head(&mut self, s: &mut Surface, title: &str, add: Option<&str>, x: f32, w: f32) {
        let end = x + w + 28.0;
        ui::bar(s, ui::SIDE_W, end, title, "");
        if let Some(a) = add {
            let bw = 104.0;
            appkit::button(s, end - 14.0 - bw, 11.0, bw, 30.0, a, self.kit.hover == Some(H_ADD), true, true);
            self.kit.hits.add(H_ADD, end - 14.0 - bw, 11.0, bw, 30.0);
        }
    }

    fn world(&mut self, s: &mut Surface, x: f32, w: f32, h: f32) {
        self.head(s, if self.adding { "Add a City" } else { "World Clock" }, Some(if self.adding { "Done" } else { "Add City" }), x, w);
        let ly = if self.adding { 100.0 } else { 62.0 };
        if self.adding {
            self.search.draw(s, x, 60.0, w, 30.0, "Search cities", self.kit.fade(H_SEARCH));
            self.kit.hits.add(H_SEARCH, x, 60.0, w, 30.0);
        }
        self.kit.view_h = h - ly - 16.0;
        s.clip(x - 6.0, ly, w + 12.0, self.kit.view_h);
        self.kit.content_begin(s);
        let top = ly - self.kit.scroll + self.kit.rise();
        let mut y = top;
        if self.adding {
            let q = self.search.text.to_lowercase();
            for (i, (c, _)) in CITIES.iter().enumerate().filter(|(_, c)| c.0.to_lowercase().contains(&q)) {
                let id = H_CITY + i as u32;
                let has = self.store.zones.iter().any(|z| z == c);
                ui::hover_row(s, x, y, w, 38.0, self.kit.fade(id));
                s.text(c, x + 14.0, y, w - 60.0, 38.0, T_BODY, 400, FG, Align::L);
                if has {
                    s.glyph('\u{E73E}', x + w - 40.0, y, 26.0, 38.0, 12.0, ACCENT);
                }
                self.kit.hits.add(id, x, y.max(ly), w, 38.0);
                y += 40.0;
            }
        } else {
            let lt = unsafe { GetLocalTime() };
            let ut = unsafe { GetSystemTime() };
            let sec = lt.wSecond as f32;
            // here
            ui::card(s, x, y, w, 128.0);
            face(s, x + 66.0, y + 64.0, 46.0, lt.wHour as f32, lt.wMinute as f32, Some(sec), (6..18).contains(&lt.wHour));
            s.text(&hm(lt.wHour as u32, lt.wMinute as u32), x + 136.0, y + 22.0, w - 150.0, 48.0, 38.0, 300, FG, Align::L);
            s.text(&format!("Local time  \u{00B7}  {}, {}-{:02}-{:02}", DAYS[lt.wDayOfWeek as usize % 7], lt.wYear, lt.wMonth, lt.wDay), x + 138.0, y + 74.0, w - 150.0, 22.0, T_BODY, 400, DIM, Align::L);
            y += 142.0;
            let cols = ((w / 290.0).floor() as usize).max(1);
            let cw = (w - 12.0 * (cols - 1) as f32) / cols as f32;
            let list = self.zones.clone();
            for (i, (c, z)) in list.iter().enumerate() {
                let (cx, cy) = (x + (i % cols) as f32 * (cw + 12.0), y + (i / cols) as f32 * 104.0);
                ui::card(s, cx, cy, cw, 92.0);
                let Some(z) = z else {
                    s.text(c, cx + 16.0, cy, cw - 60.0, 92.0, T_BODY, 600, FG, Align::L);
                    continue;
                };
                let mut t = SYSTEMTIME::default();
                unsafe {
                    let _ = SystemTimeToTzSpecificLocalTimeEx(Some(z), &ut, &mut t);
                }
                face(s, cx + 48.0, cy + 46.0, 32.0, t.wHour as f32, t.wMinute as f32, None, (6..18).contains(&t.wHour));
                s.text(c, cx + 96.0, cy + 12.0, cw - 130.0, 20.0, T_BODY, 600, FG, Align::L);
                s.text(&hm(t.wHour as u32, t.wMinute as u32), cx + 96.0, cy + 32.0, cw - 110.0, 28.0, 21.0, 400, FG, Align::L);
                let mins = |a: &SYSTEMTIME| a.wHour as i32 * 60 + a.wMinute as i32;
                let day = (t.wDay as i32 - lt.wDay as i32).clamp(-2, 2);
                let day = if day.abs() == 2 { -day.signum() } else { day };
                let off = mins(&t) - mins(&lt) + day * 1440;
                let d = if day == 0 { "Today" } else if day > 0 { "Tomorrow" } else { "Yesterday" };
                let o = if off == 0 { "same time".to_string() } else { format!("{}{}h{}", if off > 0 { "+" } else { "\u{2212}" }, off.abs() / 60, if off % 60 != 0 { format!(" {}m", off.abs() % 60) } else { String::new() }) };
                s.text(&format!("{d}, {o}"), cx + 96.0, cy + 60.0, cw - 110.0, 18.0, T_SMALL, 400, DIM, Align::L);
                let id = H_DEL + i as u32;
                self.kit.hits.add(id, cx + cw - 34.0, cy + 8.0, 26.0, 26.0);
                s.glyph('\u{E8BB}', cx + cw - 34.0, cy + 8.0, 26.0, 26.0, 9.0, if self.kit.hover == Some(id) { FG } else { alpha(DIM, 0.6) });
            }
            y += list.len().div_ceil(cols) as f32 * 104.0;
        }
        self.kit.content_h = y - top + 8.0;
        self.kit.content_end(s);
        s.unclip();
        self.kit.scrollbar(s, x + w + 10.0, ly, self.kit.view_h);
    }

    fn alarm_page(&mut self, s: &mut Surface, x: f32, w: f32, h: f32) {
        self.head(s, "Alarms", Some("Add Alarm"), x, w);
        let ly = 62.0;
        self.kit.view_h = h - ly - 44.0;
        s.clip(x - 6.0, ly, w + 12.0, self.kit.view_h);
        self.kit.content_begin(s);
        let top = ly - self.kit.scroll + self.kit.rise();
        let mut y = top;
        let list = self.store.alarms.clone();
        if list.is_empty() {
            s.glyph('\u{EA8F}', x, y + 70.0, w, 60.0, 40.0, alpha(DIM, 0.5));
            s.text("No alarms", x, y + 136.0, w, 24.0, T_BODY, 600, FG, Align::C);
        }
        for (i, a) in list.iter().enumerate() {
            let n = i as u32;
            ui::card(s, x, y, w, 100.0);
            let ink = if a.on { FG } else { DIM };
            if self.kit.hover == Some(H_TIME + n) {
                s.rrect(x + 10.0, y + 8.0, 170.0, 44.0, 9.0, alpha(FG, 0.07));
            }
            s.text(&hm(a.hour, a.min), x + 18.0, y + 8.0, 170.0, 44.0, 32.0, 300, ink, Align::L);
            self.kit.hits.add(H_TIME + n, x + 10.0, y + 8.0, 170.0, 44.0);
            s.text(if a.label.is_empty() { "Add a label" } else { &a.label }, x + 196.0, y + 8.0, w - 330.0, 44.0, T_BODY, if a.label.is_empty() { 400 } else { 600 }, if self.kit.hover == Some(H_LABEL + n) { ACCENT } else if a.label.is_empty() { DIM } else { ink }, Align::L);
            self.kit.hits.add(H_LABEL + n, x + 190.0, y + 8.0, w - 330.0, 44.0);
            appkit::switch(s, &format!("alarm{i}"), x + w - 100.0, y + 18.0, a.on, true);
            self.kit.hits.add(H_ON + n, x + w - 104.0, y + 14.0, 48.0, 32.0);
            s.glyph('\u{E74D}', x + w - 44.0, y + 16.0, 30.0, 28.0, 13.0, if self.kit.hover == Some(H_DEL + n) { ui::RED } else { DIM });
            self.kit.hits.add(H_DEL + n, x + w - 44.0, y + 16.0, 30.0, 28.0);
            for d in 0..7u32 {
                let (cx, on) = (x + 18.0 + d as f32 * 38.0, a.days & (1 << d) != 0);
                let id = H_DAY + n * 7 + d;
                s.rrect(cx, y + 60.0, 32.0, 26.0, 13.0, if on { ACCENT } else { alpha(FG, if self.kit.hover == Some(id) { 0.14 } else { 0.07 }) });
                s.text(&DAYS[d as usize][..2], cx, y + 60.0, 32.0, 26.0, 11.5, 600, if on { crate::gfx::on_accent() } else { DIM }, Align::C);
                self.kit.hits.add(id, cx, y + 60.0, 32.0, 26.0);
            }
            let when = match a.days {
                0 => "Rings once",
                0x7f => "Every day",
                0x3e => "Weekdays",
                0x41 => "Weekends",
                _ => "Every week on the chosen days",
            };
            s.text(when, x + 296.0, y + 60.0, w - 320.0, 26.0, T_SMALL, 400, DIM, Align::L);
            y += 112.0;
        }
        self.kit.content_h = y - top + 8.0;
        self.kit.content_end(s);
        s.unclip();
        self.kit.scrollbar(s, x + w + 10.0, ly, self.kit.view_h);
        s.text("Alarms ring while the computer is on and you are signed in, even with this window closed.", x, h - 36.0, w, 20.0, T_SMALL, 400, DIM, Align::L);
    }

    fn timer_page(&mut self, s: &mut Surface, x: f32, w: f32, h: f32) {
        self.head(s, "Timers", None, x, w);
        self.kit.content_begin(s);
        let y = 62.0 + self.kit.rise();
        let n = PRESETS.len() + 1;
        let cols = if w > 640.0 { n } else { n.div_ceil(2) };
        let bw = (w - 8.0 * (cols - 1) as f32) / cols as f32;
        for i in 0..n {
            let (bx, by) = (x + (i % cols) as f32 * (bw + 8.0), y + (i / cols) as f32 * 46.0);
            let id = if i < PRESETS.len() { H_PRESET + i as u32 } else { H_CUSTOM };
            let l = PRESETS.get(i).map(|p| format!("{p} min")).unwrap_or_else(|| "Custom".into());
            appkit::button(s, bx, by, bw, 38.0, &l, self.kit.hover == Some(id), i == PRESETS.len(), true);
            self.kit.hits.add(id, bx, by, bw, 38.0);
        }
        let ly = y + n.div_ceil(cols) as f32 * 46.0 + 18.0;
        self.kit.view_h = h - ly - 12.0;
        s.clip(x - 6.0, ly, w + 12.0, self.kit.view_h);
        let list = self.store.timers.clone();
        if list.is_empty() {
            s.glyph('\u{E916}', x, ly + 60.0, w, 60.0, 40.0, alpha(DIM, 0.5));
            s.text("No timers running", x, ly + 126.0, w, 24.0, T_BODY, 600, FG, Align::C);
        }
        let now = alarms::now_ms();
        let cols = ((w / 230.0).floor() as usize).max(1);
        let cw = (w - 12.0 * (cols - 1) as f32) / cols as f32;
        for (i, t) in list.iter().enumerate() {
            let (cx, cy) = (x + (i % cols) as f32 * (cw + 12.0), ly - self.kit.scroll + (i / cols) as f32 * 262.0);
            ui::card(s, cx, cy, cw, 250.0);
            let left = if t.paused { t.end } else { t.end.saturating_sub(now) };
            let (mx, my) = (cx + cw / 2.0, cy + 100.0);
            arc(s, mx, my, 74.0, 1.0, alpha(FG, 0.08), 7.0);
            arc(s, mx, my, 74.0, left as f32 / t.total as f32, if t.paused { DIM } else { ACCENT }, 7.0);
            s.text(&span(left), cx, my - 22.0, cw, 40.0, 30.0, 300, FG, Align::C);
            s.text(&span(t.total), cx, my + 18.0, cw, 18.0, T_SMALL, 400, DIM, Align::C);
            let b = (cw - 40.0) / 2.0;
            appkit::button(s, cx + 14.0, cy + 202.0, b, 32.0, if t.paused { "Resume" } else { "Pause" }, self.kit.hover == Some(H_PAUSE + i as u32), t.paused, true);
            appkit::button(s, cx + 26.0 + b, cy + 202.0, b, 32.0, "Cancel", self.kit.hover == Some(H_DEL + i as u32), false, true);
            self.kit.hits.add(H_PAUSE + i as u32, cx + 14.0, cy + 202.0, b, 32.0);
            self.kit.hits.add(H_DEL + i as u32, cx + 26.0 + b, cy + 202.0, b, 32.0);
        }
        self.kit.content_h = list.len().div_ceil(cols) as f32 * 262.0;
        s.unclip();
        self.kit.content_end(s);
    }

    fn watch_page(&mut self, s: &mut Surface, x: f32, w: f32, h: f32) {
        self.head(s, "Stopwatch", None, x, w);
        self.kit.content_begin(s);
        let e = self.elapsed();
        s.text(&watch(e), x, 100.0 + self.kit.rise(), w, 90.0, 68.0, 200, FG, Align::C);
        let on = self.run.is_some();
        let mid = x + w / 2.0;
        appkit::button(s, mid - 136.0, 206.0, 130.0, 38.0, if on { "Lap" } else { "Reset" }, self.kit.hover == Some(H_LAP), false, on || !e.is_zero());
        appkit::button(s, mid + 6.0, 206.0, 130.0, 38.0, if on { "Stop" } else if e.is_zero() { "Start" } else { "Continue" }, self.kit.hover == Some(H_START), true, true);
        self.kit.hits.add(H_LAP, mid - 136.0, 206.0, 130.0, 38.0);
        self.kit.hits.add(H_START, mid + 6.0, 206.0, 130.0, 38.0);
        let ly = 270.0;
        self.kit.view_h = h - ly - 12.0;
        s.clip(x, ly, w, self.kit.view_h);
        let lw = w.min(460.0);
        let lx = mid - lw / 2.0;
        let mut y = ly - self.kit.scroll;
        let parts: Vec<Duration> = self.laps.iter().enumerate().map(|(i, l)| *l - if i > 0 { self.laps[i - 1] } else { Duration::ZERO }).collect();
        let (best, worst) = (parts.iter().min().copied(), parts.iter().max().copied());
        for (i, (l, p)) in self.laps.iter().zip(&parts).enumerate().rev() {
            let c = if parts.len() > 2 && Some(*p) == best { ui::GREEN } else if parts.len() > 2 && Some(*p) == worst { ui::RED } else { FG };
            s.text(&format!("Lap {}", i + 1), lx, y, 100.0, 34.0, T_BODY, 400, DIM, Align::L);
            s.text(&watch(*p), lx + 110.0, y, 130.0, 34.0, T_BODY, 600, c, Align::R);
            s.text(&watch(*l), lx + lw - 140.0, y, 140.0, 34.0, T_BODY, 400, DIM, Align::R);
            s.line(lx, y + 34.0, lx + lw, y + 34.0, appkit::LINE, 1.0);
            y += 35.0;
        }
        self.kit.content_h = self.laps.len() as f32 * 35.0;
        s.unclip();
        self.kit.content_end(s);
    }

    fn ask_time(&self, a: &Alarm) -> Option<(u32, u32)> {
        let t = popup::prompt(Some(self.hwnd), "Alarm time (for example 6:30 or 18:45)", &hm(a.hour, a.min), "Set")?;
        let r = parse_time(&t);
        if r.is_none() {
            appkit::warn(self.hwnd, "This is not a valid time. Use the form 18:45.");
        }
        r
    }

    fn start_timer(&mut self, secs: u64) {
        self.store.timers.push(Timer { end: alarms::now_ms() + secs * 1000, total: secs * 1000, paused: false });
        self.save();
        ctx::animate();
    }

    fn click(&mut self, id: u32) {
        let i = |b: u32| (id - b) as usize;
        match id {
            n if (H_NAV..H_NAV + 4).contains(&n) => {
                self.page = (n - H_NAV) as usize;
                self.adding = false;
                self.kit.new_page();
            }
            H_ADD if self.page == 0 => {
                self.adding = !self.adding;
                self.search = Input { text: String::new(), focused: self.adding };
                self.kit.new_page();
            }
            H_ADD => {
                let t = unsafe { GetLocalTime() };
                let mut a = Alarm { hour: (t.wHour as u32 + 1) % 24, min: 0, label: String::new(), on: true, days: 0 };
                if let Some((h, m)) = self.ask_time(&a) {
                    (a.hour, a.min) = (h, m);
                    self.store.alarms.push(a);
                    self.store.alarms.sort_by_key(|a| (a.hour, a.min));
                    self.save();
                }
            }
            H_CUSTOM => {
                if let Some(t) = popup::prompt(Some(self.hwnd), "Length: minutes, or minutes:seconds", "10:00", "Start") {
                    match parse_span(&t) {
                        Some(s) => self.start_timer(s),
                        None => appkit::warn(self.hwnd, "This is not a valid length. Use the form 10:00."),
                    }
                }
            }
            H_START => {
                if self.run.is_some() {
                    self.before = self.elapsed();
                    self.run = None;
                } else {
                    self.run = Some(Instant::now());
                    ctx::animate();
                }
            }
            H_LAP => {
                if self.run.is_some() {
                    self.laps.push(self.elapsed());
                } else {
                    self.laps.clear();
                    self.before = Duration::ZERO;
                }
            }
            n if (H_PRESET..H_PRESET + 8).contains(&n) => self.start_timer(PRESETS[i(H_PRESET)] * 60),
            n if (H_DEL..H_CITY).contains(&n) => {
                let i = i(H_DEL);
                match self.page {
                    0 if i < self.store.zones.len() => drop(self.store.zones.remove(i)),
                    1 if i < self.store.alarms.len() => drop(self.store.alarms.remove(i)),
                    2 if i < self.store.timers.len() => drop(self.store.timers.remove(i)),
                    _ => {}
                }
                self.save();
            }
            n if (H_CITY..H_TIME).contains(&n) => {
                let c = CITIES[i(H_CITY)].0;
                if self.store.zones.iter().any(|z| z == c) {
                    self.store.zones.retain(|z| z != c);
                } else {
                    self.store.zones.push(c.into());
                }
                self.save();
            }
            n if (H_TIME..H_LABEL).contains(&n) => {
                let Some(a) = self.store.alarms.get(i(H_TIME)).cloned() else { return };
                if let (Some((h, m)), Some(x)) = (self.ask_time(&a), self.store.alarms.get_mut(i(H_TIME))) {
                    (x.hour, x.min, x.on) = (h, m, true);
                    self.store.alarms.sort_by_key(|a| (a.hour, a.min));
                    self.save();
                }
            }
            n if (H_LABEL..H_ON).contains(&n) => {
                let Some(a) = self.store.alarms.get_mut(i(H_LABEL)) else { return };
                if let Some(t) = popup::prompt(Some(self.hwnd), "Alarm label", &a.label, "Save") {
                    a.label = t.trim().to_string();
                    self.save();
                }
            }
            n if (H_ON..H_PAUSE).contains(&n) => {
                if let Some(a) = self.store.alarms.get_mut(i(H_ON)) {
                    a.on = !a.on;
                    self.save();
                }
            }
            n if (H_PAUSE..H_DAY).contains(&n) => {
                let now = alarms::now_ms();
                if let Some(t) = self.store.timers.get_mut(i(H_PAUSE)) {
                    t.end = if t.paused { now + t.end } else { t.end.saturating_sub(now) };
                    t.paused = !t.paused;
                    self.save();
                    ctx::animate();
                }
            }
            n if n >= H_DAY => {
                let j = i(H_DAY);
                if let Some(a) = self.store.alarms.get_mut(j / 7) {
                    a.days ^= 1 << (j % 7);
                    self.save();
                }
            }
            _ => {}
        }
    }
}

impl App for Clock {
    fn render(&mut self, s: &mut Surface, w: f32, h: f32) {
        self.kit.hits.clear();
        s.rrect(0.0, 0.0, w, h, 0.0, BG);
        self.kit.sidebar(s, &[("World Clock", '\u{E774}'), ("Alarms", '\u{EA8F}'), ("Timers", '\u{E916}'), ("Stopwatch", '\u{E823}')], &[], self.page, h, H_NAV);
        let x = ui::SIDE_W + 28.0;
        let cw = w - x - 28.0;
        match self.page {
            0 => self.world(s, x, cw, h),
            1 => self.alarm_page(s, x, cw, h),
            2 => self.timer_page(s, x, cw, h),
            _ => self.watch_page(s, x, cw, h),
        }
    }

    fn tick(&mut self) -> bool {
        let moving = self.kit.tick();
        moving || (self.page == 3 && self.run.is_some()) || (self.page == 2 && self.store.timers.iter().any(|t| !t.paused)) || self.search.focused
    }

    fn close(&mut self) -> bool {
        if !self.store.timers.is_empty() && !alarms::shell_runs() {
            return appkit::ask(self.hwnd, "Rusted is not running, so timers and alarms only ring while Clock is open. Close it anyway?");
        }
        true
    }

    fn handle(&mut self, hwnd: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        if let Some(r) = self.kit.common(hwnd, m, wp, lp) {
            return Some(r);
        }
        match m {
            WM_TIMER if wp.0 == 1 => {
                if !alarms::shell_runs() {
                    for (a, b) in alarms::due() {
                        alarms::ring();
                        appkit::warn(hwnd, &format!("{a}\n{b}"));
                    }
                }
                let t = std::fs::metadata(cfg::dir().join("clock.txt")).and_then(|m| m.modified()).ok();
                if t != self.seen {
                    self.reload();
                }
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                let id = self.kit.clicked(lp);
                self.search.focused = self.adding;
                if let Some(id) = id {
                    self.click(id);
                }
                ctx::animate();
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_CHAR => {
                if self.search.key(m, wp) {
                    self.kit.scroll_to = 0.0;
                } else if self.page == 3 && wp.0 == 32 {
                    self.click(H_START);
                }
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            _ => None,
        }
    }

    fn settings_changed(&mut self, hwnd: HWND) {
        appkit::redraw(hwnd);
    }
}

pub fn main(arg: Option<String>) {
    appkit::run(Spec { kind: Kind::Clock, title: "Clock".into(), w: 940.0, h: 640.0, min: (680.0, 460.0), resizable: true }, |hwnd| {
        let page = match arg.as_deref().unwrap_or("") {
            "alarms" => 1,
            "timers" => 2,
            "stopwatch" => 3,
            _ => 0,
        };
        let mut c = Clock { hwnd, kit: Kit::default(), page, store: Store::default(), seen: None, zones: Vec::new(), adding: false, search: Input::default(), run: None, before: Duration::ZERO, laps: Vec::new() };
        c.reload();
        if !cfg::dir().join("clock.txt").exists() {
            c.store.zones = vec!["Jakarta".into(), "Tokyo".into(), "London".into(), "New York".into()];
            c.save();
        }
        c.kit.new_page();
        unsafe { SetTimer(Some(hwnd), 1, 1000, None) };
        Box::new(c)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn times() {
        assert_eq!(parse_time("7:30 pm"), Some((19, 30)));
        assert_eq!(parse_time("12:05 AM"), Some((0, 5)));
        assert_eq!(parse_time("18.45"), Some((18, 45)));
        assert_eq!(parse_time("7"), Some((7, 0)));
        assert_eq!(parse_time("25:00"), None);
        assert_eq!(parse_time("13 pm"), None);
        assert_eq!(parse_span("10"), Some(600));
        assert_eq!(parse_span("1:30"), Some(90));
        assert_eq!(parse_span("1:00:00"), Some(3600));
        assert_eq!(parse_span("0"), None);
        assert_eq!(span(59_001), "01:00");
    }
}
