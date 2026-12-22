//! Event Viewer: the Windows logs, newest first, with a filter by level and the full message.
use crate::appkit::{self, App, Spec, BG};
use crate::clip;
use crate::ctx;
use crate::gfx::{alpha, Align, Color, Surface, ACCENT, DIM, FG};
use crate::icons::Kind;
use crate::ui::{self, Input, Kit, T_BODY, T_SMALL};
use std::collections::HashMap;
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::EventLog::*;
use windows::Win32::System::Time::SystemTimeToTzSpecificLocalTime;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Default, Debug, PartialEq)]
struct Event {
    source: String,
    id: String,
    level: u32,
    time: String,
    record: String,
    text: String,
}

const LOGS: [(&str, &str, char); 5] = [
    ("System", "System", '\u{E770}'),
    ("Application", "Application", '\u{E74C}'),
    ("Setup", "Setup", '\u{E896}'),
    ("Security", "Security", '\u{E72E}'),
    ("PowerShell", "Windows PowerShell", '\u{E756}'),
];
const LEVELS: [&str; 4] = ["All", "Errors", "Warnings", "Information"];

const H_NAV: u32 = 1;
const H_SEARCH: u32 = 10;
const H_RELOAD: u32 = 11;
const H_MORE: u32 = 12;
const H_COPY: u32 = 13;
const H_LEVEL: u32 = 20;
const H_ROW: u32 = 1000;
const WM_LOADED: u32 = WM_APP + 70;

struct Loaded {
    ticket: u32,
    list: Vec<Event>,
    error: Option<String>,
    full: bool,
}

struct Events {
    hwnd: HWND,
    kit: Kit,
    log: usize,
    level: usize,
    count: usize,
    list: Vec<Event>,
    error: Option<String>,
    /// there may be older events
    more: bool,
    ticket: u32,
    loading: bool,
    sel: Option<usize>,
    search: Input,
}

/// Text between two marks
fn between<'a>(t: &'a str, a: &str, b: &str) -> &'a str {
    t.find(a).and_then(|i| t[i + a.len()..].find(b).map(|j| &t[i + a.len()..i + a.len() + j])).unwrap_or("")
}

fn plain(t: &str) -> String {
    t.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

/// "2026-12-22T12:06:12.12Z" in local time
fn local(t: &str) -> String {
    let n: Vec<u16> = t.split(|c: char| !c.is_ascii_digit()).filter_map(|x| x.parse().ok()).take(6).collect();
    if n.len() < 6 {
        return t.into();
    }
    let u = SYSTEMTIME { wYear: n[0], wMonth: n[1], wDay: n[2], wHour: n[3], wMinute: n[4], wSecond: n[5], ..Default::default() };
    let mut l = SYSTEMTIME::default();
    unsafe {
        let _ = SystemTimeToTzSpecificLocalTime(None, &u, &mut l);
    }
    format!("{}-{:02}-{:02}  {:02}:{:02}:{:02}", l.wYear, l.wMonth, l.wDay, l.wHour, l.wMinute, l.wSecond)
}

fn parse(x: &str) -> Event {
    let q = |a: &str| {
        let s = between(x, &format!("{a}='"), "'");
        if s.is_empty() { between(x, &format!("{a}=\""), "\"") } else { s }.to_string()
    };
    let id = between(x, "<EventID", "</EventID>");
    // values of the event, for events without a message
    let data: Vec<String> = x.split("<Data").skip(1).filter_map(|p| p.split_once('>').and_then(|p| p.1.split_once("</Data>")).map(|p| plain(p.0))).filter(|t| !t.trim().is_empty()).collect();
    Event { source: plain(&q("Provider Name")), id: id.rsplit('>').next().unwrap_or("").into(), level: between(x, "<Level>", "</Level>").parse().unwrap_or(0), time: local(&q("SystemTime")), record: between(x, "<EventRecordID>", "</EventRecordID>").into(), text: data.join("\n") }
}

fn read(log: &str, level: usize, count: usize) -> Result<(Vec<Event>, bool), String> {
    let query = ["*", "*[System[(Level=1 or Level=2)]]", "*[System[(Level=3)]]", "*[System[(Level=0 or Level=4)]]"][level];
    let mut out = Vec::new();
    let mut full = false;
    unsafe {
        let q = EvtQuery(None, &HSTRING::from(log), &HSTRING::from(query), EvtQueryChannelPath.0 | EvtQueryReverseDirection.0).map_err(|e| {
            if e.code() == E_ACCESSDENIED { "Windows only shows this log to administrators.".to_string() } else { e.message() }
        })?;
        let mut names: HashMap<String, Option<EVT_HANDLE>> = HashMap::new();
        let mut buf = vec![0u16; 40_000];
        while out.len() < count {
            let mut h = [0isize; 32];
            let mut n = 0u32;
            if EvtNext(q, &mut h, 2000, 0, &mut n).is_err() || n == 0 {
                full = true;
                break;
            }
            for e in &h[..n as usize] {
                let e = EVT_HANDLE(*e);
                let (mut used, mut props) = (0u32, 0u32);
                if EvtRender(None, e, EvtRenderEventXml.0, buf.len() as u32 * 2, Some(buf.as_mut_ptr() as _), &mut used, &mut props).is_ok() {
                    let mut v = parse(&String::from_utf16_lossy(&buf[..(used as usize / 2).saturating_sub(1)]));
                    let meta = *names.entry(v.source.clone()).or_insert_with(|| EvtOpenPublisherMetadata(None, &HSTRING::from(v.source.as_str()), PCWSTR::null(), 0, 0).ok());
                    if let Some(meta) = meta {
                        if EvtFormatMessage(Some(meta), Some(e), 0, None, EvtFormatMessageEvent.0, Some(&mut buf), &mut used).is_ok() {
                            let t = String::from_utf16_lossy(&buf[..(used as usize).saturating_sub(1).min(buf.len())]);
                            v.text = t.replace("\r\n", "\n").replace(['\u{200E}', '\u{200F}'], "").trim().to_string();
                        }
                    }
                    out.push(v);
                }
                let _ = EvtClose(e);
            }
        }
        for m in names.into_values().flatten() {
            let _ = EvtClose(m);
        }
        let _ = EvtClose(q);
    }
    Ok((out, full))
}

fn look(level: u32) -> (&'static str, char, Color) {
    match level {
        1 => ("Critical", '\u{EA39}', ui::RED),
        2 => ("Error", '\u{EA39}', ui::RED),
        3 => ("Warning", '\u{E7BA}', ui::ORANGE),
        5 => ("Verbose", '\u{E946}', DIM),
        _ => ("Information", '\u{E946}', ui::BLUE),
    }
}

impl Events {
    fn load(&mut self) {
        self.ticket += 1;
        self.loading = true;
        let (h, t, log, level, count) = (self.hwnd.0 as isize, self.ticket, LOGS[self.log].1, self.level, self.count);
        std::thread::spawn(move || {
            let r = match read(log, level, count) {
                Ok((list, full)) => Loaded { ticket: t, list, error: None, full },
                Err(e) => Loaded { ticket: t, list: Vec::new(), error: Some(e), full: true },
            };
            unsafe {
                let _ = PostMessageW(Some(HWND(h as _)), WM_LOADED, WPARAM(0), LPARAM(Box::into_raw(Box::new(r)) as isize));
            }
        });
        ctx::animate();
    }

    fn fresh(&mut self) {
        self.count = 200;
        self.sel = None;
        self.list.clear();
        self.error = None;
        self.kit.new_page();
        self.load();
    }

    fn rows(&self) -> Vec<usize> {
        let q = self.search.text.to_lowercase();
        (0..self.list.len()).filter(|i| q.is_empty() || { let e = &self.list[*i]; e.source.to_lowercase().contains(&q) || e.id == q || e.text.to_lowercase().contains(&q) }).collect()
    }
}

impl App for Events {
    fn render(&mut self, s: &mut Surface, w: f32, h: f32) {
        self.kit.hits.clear();
        s.rrect(0.0, 0.0, w, h, 0.0, BG);
        let nav: Vec<(&str, char)> = LOGS.iter().map(|l| (l.0, l.2)).collect();
        self.kit.sidebar(s, Kind::Events, "Event Viewer", &nav, &[], self.log, h, H_NAV);
        let x = ui::SIDE_W + 24.0;
        let cw = w - x - 24.0;
        let sub = if self.loading { "Reading\u{2026}".to_string() } else { format!("{} newest events", self.list.len()) };
        s.text(LOGS[self.log].0, x, 20.0, cw - 120.0, 32.0, 24.0, 700, FG, Align::L);
        s.text(&sub, x, 50.0, cw - 120.0, 20.0, T_SMALL, 500, DIM, Align::L);
        appkit::button(s, x + cw - 90.0, 26.0, 90.0, 32.0, "Refresh", self.kit.hover == Some(H_RELOAD), false, !self.loading);
        self.kit.hits.add(H_RELOAD, x + cw - 90.0, 26.0, 90.0, 32.0);
        let fw = (cw * 0.58).min(380.0);
        let hov = self.kit.hover.filter(|h| (H_LEVEL..H_LEVEL + 4).contains(h)).map(|h| (h - H_LEVEL) as usize);
        appkit::segmented(s, x, 85.0, fw, &LEVELS, self.level, hov);
        for i in 0..4 {
            self.kit.hits.add(H_LEVEL + i, x + fw / 4.0 * i as f32, 85.0, fw / 4.0, 30.0);
        }
        let sw = (cw - fw - 12.0).min(260.0);
        self.search.draw(s, x + cw - sw, 82.0, sw, 36.0, "Search", self.kit.fade(H_SEARCH));
        self.kit.hits.add(H_SEARCH, x + cw - sw, 82.0, sw, 36.0);
        let ly = 130.0;
        let dh = if self.sel.is_some() { ((h - ly) * 0.42).max(170.0) } else { 0.0 };
        let lh = h - ly - dh - 12.0;
        self.kit.view_h = lh;
        s.clip(x, ly, cw, lh);
        self.kit.content_begin(s);
        let rows = self.rows();
        let row = 46.0;
        if rows.is_empty() && !self.loading {
            let t = self.error.clone().unwrap_or_else(|| "No events match.".into());
            s.glyph(if self.error.is_some() { '\u{E72E}' } else { '\u{E73E}' }, x, ly + 60.0, cw, 50.0, 34.0, alpha(DIM, 0.6));
            s.text(&t, x, ly + 120.0, cw, 24.0, T_BODY, 500, DIM, Align::C);
        }
        for (n, i) in rows.iter().enumerate() {
            let y = ly - self.kit.scroll + n as f32 * row;
            if y + row < ly || y > ly + lh {
                continue;
            }
            let e = &self.list[*i];
            let id = H_ROW + *i as u32;
            if self.sel == Some(*i) {
                s.rrect(x, y + 1.0, cw, row - 2.0, 9.0, alpha(ACCENT, 0.28));
            } else {
                ui::hover_row(s, x, y + 1.0, cw, row - 2.0, self.kit.fade(id));
            }
            let (_, g, c) = look(e.level);
            s.glyph(g, x + 6.0, y, 28.0, row, 15.0, c);
            let first = e.text.lines().find(|l| !l.trim().is_empty()).unwrap_or("No description");
            s.text(first, x + 42.0, y + 4.0, cw - 200.0, 20.0, T_BODY - 0.5, 500, FG, Align::L);
            s.text(&format!("{}  \u{00B7}  {}", e.source, e.id), x + 42.0, y + 23.0, cw - 200.0, 17.0, 11.5, 400, DIM, Align::L);
            s.text(&e.time, x + cw - 156.0, y, 144.0, row, 11.5, 400, DIM, Align::R);
            self.kit.hits.add(id, x, y.max(ly), cw, row.min(ly + lh - y));
        }
        let mut full = rows.len() as f32 * row;
        if self.more && !rows.is_empty() {
            let y = ly - self.kit.scroll + full + 6.0;
            appkit::button(s, x + cw / 2.0 - 80.0, y, 160.0, 32.0, if self.loading { "Reading\u{2026}" } else { "Show Older Events" }, self.kit.hover == Some(H_MORE), false, !self.loading);
            if y < ly + lh - 20.0 {
                self.kit.hits.add(H_MORE, x + cw / 2.0 - 80.0, y, 160.0, 32.0);
            }
            full += 48.0;
        }
        self.kit.content_h = full;
        self.kit.content_end(s);
        s.unclip();
        self.kit.scrollbar(s, x + cw + 8.0, ly, lh);
        if let Some(e) = self.sel.and_then(|i| self.list.get(i)).cloned() {
            let y = h - dh;
            ui::card(s, x, y, cw, dh - 14.0);
            let (l, g, c) = look(e.level);
            s.glyph(g, x + 12.0, y + 10.0, 28.0, 28.0, 17.0, c);
            s.text(&format!("{l} {}", e.id), x + 46.0, y + 10.0, 200.0, 28.0, 15.0, 700, FG, Align::L);
            s.text(&format!("{}  \u{00B7}  {}  \u{00B7}  Record {}", e.source, e.time, e.record), x + 170.0, y + 10.0, cw - 270.0, 28.0, T_SMALL, 400, DIM, Align::L);
            appkit::button(s, x + cw - 84.0, y + 10.0, 72.0, 28.0, "Copy", self.kit.hover == Some(H_COPY), false, true);
            self.kit.hits.add(H_COPY, x + cw - 84.0, y + 10.0, 72.0, 28.0);
            s.clip(x + 16.0, y + 46.0, cw - 32.0, dh - 70.0);
            s.text_block(if e.text.is_empty() { "This event has no description." } else { &e.text }, x + 16.0, y + 46.0, cw - 32.0, 12.5, 400, FG, true);
            s.unclip();
        }
    }

    fn tick(&mut self) -> bool {
        self.kit.tick() || self.search.focused
    }

    fn handle(&mut self, hwnd: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        if let Some(r) = self.kit.common(hwnd, m, wp, lp) {
            return Some(r);
        }
        match m {
            WM_LOADED => {
                let l = *unsafe { Box::from_raw(lp.0 as *mut Loaded) };
                if l.ticket == self.ticket {
                    self.loading = false;
                    self.more = !l.full;
                    self.error = l.error;
                    let old = self.sel.and_then(|i| self.list.get(i)).map(|e| e.record.clone());
                    self.sel = old.and_then(|r| l.list.iter().position(|e| e.record == r));
                    self.list = l.list;
                    ctx::animate();
                    appkit::redraw(hwnd);
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                let id = self.kit.clicked(lp);
                self.search.focused = id == Some(H_SEARCH);
                match id {
                    Some(n) if (H_NAV..H_NAV + 5).contains(&n) => {
                        self.log = (n - H_NAV) as usize;
                        self.fresh();
                    }
                    Some(n) if (H_LEVEL..H_LEVEL + 4).contains(&n) => {
                        self.level = (n - H_LEVEL) as usize;
                        self.fresh();
                    }
                    Some(H_RELOAD) if !self.loading => self.load(),
                    Some(H_MORE) if !self.loading => {
                        self.count += 400;
                        self.load();
                    }
                    Some(H_COPY) => {
                        if let Some(e) = self.sel.and_then(|i| self.list.get(i)) {
                            clip::set_text(hwnd, &format!("{} {}\r\n{}\r\n{}\r\n\r\n{}", look(e.level).0, e.id, e.source, e.time, e.text.replace('\n', "\r\n")));
                        }
                    }
                    Some(n) if n >= H_ROW => {
                        let i = (n - H_ROW) as usize;
                        self.sel = if self.sel == Some(i) { None } else { Some(i) };
                    }
                    _ => {}
                }
                ctx::animate();
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_CHAR => {
                self.search.focused = true;
                if self.search.key(m, wp) {
                    self.kit.scroll_to = 0.0;
                }
                ctx::animate();
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            _ => None,
        }
    }
}

pub fn main() {
    appkit::run(Spec { kind: Kind::Events, title: "Event Viewer".into(), w: 1000.0, h: 700.0, min: (780.0, 480.0), resizable: true }, |hwnd| {
        let mut a = Events { hwnd, kit: Kit::default(), log: 0, level: 0, count: 200, list: Vec::new(), error: None, more: false, ticket: 0, loading: false, sel: None, search: Input::default() };
        a.fresh();
        Box::new(a)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn xml() {
        let e = parse("<Event><System><Provider Name='A &amp; B' Guid='{1}'/><EventID Qualifiers='0'>7036</EventID><Level>2</Level><TimeCreated SystemTime='2026-01-02T03:04:05.123Z'/><EventRecordID>9</EventRecordID></System><EventData><Data Name='x'>one</Data><Data>two</Data></EventData></Event>");
        assert_eq!((e.source.as_str(), e.id.as_str(), e.level, e.record.as_str(), e.text.as_str()), ("A & B", "7036", 2, "9", "one\ntwo"));
    }
}
