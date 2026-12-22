//! Disk Management: each disk with its partitions drawn to scale. Changing partitions is left to the
//! Windows tool, which runs with administrator rights.
use crate::appkit::{self, App, Spec, BG};
use crate::ctx;
use crate::gfx::{alpha, Align, Color, Surface, ACCENT, DIM, FG};
use crate::icons::{self, Kind};
use crate::ui::{self, Kit, T_BODY, T_SMALL};
use windows::Win32::Foundation::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Default, Debug, PartialEq)]
struct Part {
    letter: String,
    label: String,
    fs: String,
    kind: String,
    size: u64,
    free: Option<u64>,
    offset: u64,
}

#[derive(Clone, Default, Debug, PartialEq)]
struct Disk {
    num: u32,
    name: String,
    size: u64,
    style: String,
    health: String,
    bus: String,
    parts: Vec<Part>,
}

const H_RELOAD: u32 = 1;
const H_NATIVE: u32 = 2;
const H_OPT: u32 = 3;
const H_OPEN: u32 = 4;
const H_PROPS: u32 = 5;
const H_PART: u32 = 1000;
const WM_LOADED: u32 = WM_APP + 70;

struct Disks {
    hwnd: HWND,
    kit: Kit,
    list: Vec<Disk>,
    loading: bool,
    sel: Option<(usize, usize)>,
}

fn parse(t: &str) -> Vec<Disk> {
    let mut d: Vec<Disk> = Vec::new();
    for l in t.lines() {
        let f: Vec<&str> = l.trim().split('|').collect();
        let n = |i: usize| f.get(i).and_then(|x| x.parse::<u64>().ok()).unwrap_or(0);
        match f[0] {
            "D" if f.len() >= 7 => d.push(Disk { num: n(1) as u32, name: f[2].trim().into(), size: n(3), style: f[4].into(), health: f[5].into(), bus: f[6].into(), parts: Vec::new() }),
            "P" if f.len() >= 9 => {
                if let Some(d) = d.iter_mut().find(|d| d.num as u64 == n(1)) {
                    let letter = f[2].trim_matches(['\0', ' ']).to_string();
                    d.parts.push(Part { letter, size: n(3), offset: n(4), kind: f[5].into(), fs: f[6].into(), free: f[7].parse().ok(), label: f[8..].join("|") });
                }
            }
            _ => {}
        }
    }
    d.sort_by_key(|d| d.num);
    for d in &mut d {
        d.parts.sort_by_key(|p| p.offset);
        // space without a partition (small gaps are only alignment)
        let mut out = Vec::new();
        let mut at = 0u64;
        for p in std::mem::take(&mut d.parts) {
            if p.offset.saturating_sub(at) > 32 << 20 {
                out.push(Part { kind: "Unallocated".into(), size: p.offset - at, offset: at, ..Default::default() });
            }
            at = p.offset + p.size;
            out.push(p);
        }
        if d.size.saturating_sub(at) > 32 << 20 {
            out.push(Part { kind: "Unallocated".into(), size: d.size - at, offset: at, ..Default::default() });
        }
        d.parts = out;
    }
    d
}

const SCRIPT: &str = r#"[Console]::OutputEncoding=[Text.Encoding]::UTF8
Get-Disk | % { "D|$($_.Number)|$($_.FriendlyName)|$($_.Size)|$($_.PartitionStyle)|$($_.HealthStatus)|$($_.BusType)" }
Get-Partition | % { $v = $_ | Get-Volume -ErrorAction SilentlyContinue; "P|$($_.DiskNumber)|$($_.DriveLetter)|$($_.Size)|$($_.Offset)|$($_.Type)|$($v.FileSystemType)|$($v.SizeRemaining)|$($v.FileSystemLabel)" }"#;

fn color(p: &Part) -> Color {
    match p.kind.as_str() {
        "Unallocated" => alpha(DIM, 0.35),
        "Recovery" => ui::ORANGE,
        "System" => ui::PURPLE,
        "Reserved" => DIM,
        _ => ACCENT,
    }
}

fn title(p: &Part) -> String {
    match (p.label.is_empty(), p.letter.is_empty()) {
        (false, false) => format!("{} ({}:)", p.label, p.letter),
        (true, false) => format!("Local Disk ({}:)", p.letter),
        (false, true) => p.label.clone(),
        _ => match p.kind.as_str() {
            "Basic" => "Partition".into(),
            "System" => "EFI System".into(),
            k => k.into(),
        },
    }
}

impl Disks {
    fn load(&mut self) {
        self.loading = true;
        let h = self.hwnd.0 as isize;
        std::thread::spawn(move || {
            let l = Box::new(parse(&crate::system::ps(SCRIPT).unwrap_or_default()));
            unsafe {
                let _ = PostMessageW(Some(HWND(h as _)), WM_LOADED, WPARAM(0), LPARAM(Box::into_raw(l) as isize));
            }
        });
    }
}

impl App for Disks {
    fn render(&mut self, s: &mut Surface, w: f32, h: f32) {
        self.kit.hits.clear();
        s.rrect(0.0, 0.0, w, h, 0.0, BG);
        let pad = 26.0;
        let cw = w - pad * 2.0;
        let hov = self.kit.hover;
        icons::draw(s, Kind::Disks, pad, 20.0, 44.0);
        s.text("Disk Management", pad + 58.0, 18.0, 300.0, 30.0, 24.0, 700, FG, Align::L);
        s.text(&if self.loading { "Reading the disks\u{2026}".into() } else { format!("{} {}", self.list.len(), if self.list.len() == 1 { "disk" } else { "disks" }) }, pad + 58.0, 46.0, 300.0, 20.0, T_SMALL, 500, DIM, Align::L);
        let mut x = w - pad;
        for (id, l, bw) in [(H_NATIVE, "Change Partitions\u{2026}", 164.0), (H_OPT, "Optimize\u{2026}", 100.0), (H_RELOAD, "Refresh", 86.0)] {
            x -= bw;
            appkit::button(s, x, 26.0, bw, 32.0, l, hov == Some(id), false, id != H_RELOAD || !self.loading);
            self.kit.hits.add(id, x, 26.0, bw, 32.0);
            x -= 8.0;
        }
        let ly = 86.0;
        let dh = if self.sel.is_some() { 116.0 } else { 0.0 };
        self.kit.view_h = h - ly - dh - 10.0;
        s.clip(0.0, ly, w, self.kit.view_h);
        self.kit.content_begin(s);
        let top = ly - self.kit.scroll + self.kit.rise();
        let mut y = top;
        for (di, d) in self.list.iter().enumerate() {
            let ch = 196.0;
            ui::card(s, pad, y, cw, ch);
            s.text(&format!("Disk {}  \u{00B7}  {}", d.num, d.name), pad + 18.0, y + 12.0, cw - 240.0, 24.0, 15.0, 600, FG, Align::L);
            s.text(&format!("{}  \u{00B7}  {}  \u{00B7}  {}", ui::bytes(d.size), d.bus, d.style), pad + 18.0, y + 34.0, cw - 240.0, 20.0, T_SMALL, 400, DIM, Align::L);
            let ok = d.health == "Healthy";
            s.circle(pad + cw - 24.0, y + 24.0, 4.0, if ok { ui::GREEN } else { ui::ORANGE });
            s.text(&d.health, pad + cw - 190.0, y + 12.0, 156.0, 24.0, T_SMALL, 500, FG, Align::R);
            // small partitions still get a readable width
            let n = d.parts.len().max(1) as f32;
            let gap = 4.0;
            let room = cw - 36.0 - gap * (n - 1.0);
            let min = 74.0f32.min(room / n);
            let total: f64 = d.parts.iter().map(|p| p.size as f64).sum::<f64>().max(1.0);
            let small: f32 = d.parts.iter().filter(|p| (p.size as f64 / total) as f32 * room < min).count() as f32;
            let big: f64 = d.parts.iter().filter(|p| (p.size as f64 / total) as f32 * room >= min).map(|p| p.size as f64).sum::<f64>().max(1.0);
            let mut px = pad + 18.0;
            for (pi, p) in d.parts.iter().enumerate() {
                let pw = if (p.size as f64 / total) as f32 * room < min { min } else { (p.size as f64 / big) as f32 * (room - small * min) };
                let id = H_PART + (di * 100 + pi) as u32;
                let on = self.sel == Some((di, pi));
                let c = color(p);
                s.rrect(px, y + 66.0, pw, 112.0, 10.0, alpha(FG, 0.05 + 0.05 * self.kit.fade(id)));
                if let Some(f) = p.free.filter(|_| p.size > 0) {
                    let used = (1.0 - f as f32 / p.size as f32).clamp(0.0, 1.0);
                    s.clip(px, y + 66.0, pw * used, 112.0);
                    s.rrect(px, y + 66.0, pw, 112.0, 10.0, alpha(c, 0.24));
                    s.unclip();
                }
                s.rrect(px, y + 66.0, pw, 5.0, 2.5, c);
                if on {
                    s.rrect_line(px + 1.0, y + 67.0, pw - 2.0, 110.0, 9.0, ACCENT, 2.0);
                }
                let (tx, tw) = (px + 9.0, pw - 14.0);
                s.text(&title(p), tx, y + 80.0, tw, 20.0, 12.5, 600, FG, Align::L);
                s.text(&ui::bytes(p.size), tx, y + 101.0, tw, 18.0, 11.5, 400, DIM, Align::L);
                if !p.fs.is_empty() && p.fs != "Unknown" {
                    s.text(&p.fs, tx, y + 118.0, tw, 18.0, 11.5, 400, DIM, Align::L);
                }
                if let (Some(f), false) = (p.free, p.letter.is_empty()) {
                    s.text(&format!("{} free", ui::bytes(f)), tx, y + 148.0, tw, 18.0, 11.5, 500, FG, Align::L);
                }
                self.kit.hits.add(id, px, y + 66.0, pw, 112.0);
                px += pw + gap;
            }
            y += ch + 14.0;
        }
        if self.list.is_empty() && !self.loading {
            s.text("Windows did not report any disks.", pad, ly + 80.0, cw, 24.0, T_BODY, 500, DIM, Align::C);
        }
        self.kit.content_h = y - top;
        self.kit.content_end(s);
        s.unclip();
        self.kit.scrollbar(s, w - 12.0, ly, self.kit.view_h);
        if let Some(p) = self.sel.and_then(|(d, p)| self.list.get(d).and_then(|d| d.parts.get(p))) {
            let y = h - dh;
            ui::card(s, pad, y, cw, dh - 16.0);
            s.text(&title(p), pad + 18.0, y + 12.0, cw - 300.0, 26.0, 16.0, 700, FG, Align::L);
            let mut t = format!("{} partition  \u{00B7}  {}", p.kind, ui::bytes(p.size));
            if let Some(f) = p.free {
                t.push_str(&format!("  \u{00B7}  {} used  \u{00B7}  {} free", ui::bytes(p.size.saturating_sub(f)), ui::bytes(f)));
                ui::meter(s, pad + 18.0, y + 70.0, cw - 300.0, 7.0, 1.0 - f as f32 / p.size.max(1) as f32, color(p));
            }
            s.text(&t, pad + 18.0, y + 38.0, cw - 300.0, 20.0, T_SMALL, 400, DIM, Align::L);
            if !p.letter.is_empty() {
                for (id, l, bx) in [(H_OPEN, "Show in Files", w - pad - 130.0), (H_PROPS, "Properties", w - pad - 252.0)] {
                    let bw = if id == H_OPEN { 116.0 } else { 112.0 };
                    appkit::button(s, bx, y + 34.0, bw, 32.0, l, hov == Some(id), id == H_OPEN, true);
                    self.kit.hits.add(id, bx, y + 34.0, bw, 32.0);
                }
            }
        }
    }

    fn tick(&mut self) -> bool {
        self.kit.tick()
    }

    fn handle(&mut self, hwnd: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        if let Some(r) = self.kit.common(hwnd, m, wp, lp) {
            return Some(r);
        }
        match m {
            WM_LOADED => {
                self.list = *unsafe { Box::from_raw(lp.0 as *mut Vec<Disk>) };
                self.loading = false;
                self.sel = None;
                ctx::animate();
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                let root = self.sel.and_then(|(d, p)| self.list.get(d).and_then(|d| d.parts.get(p))).filter(|p| !p.letter.is_empty()).map(|p| format!("{}:\\", p.letter));
                match self.kit.clicked(lp) {
                    Some(H_RELOAD) if !self.loading => self.load(),
                    Some(H_NATIVE) => ui::open_native("diskmgmt.msc"),
                    Some(H_OPT) => ui::open_native("dfrgui.exe"),
                    Some(H_OPEN) => {
                        if let Some(r) = root {
                            ctx::open_args("rusted:files", &r);
                        }
                    }
                    Some(H_PROPS) => {
                        if let Some(r) = root {
                            appkit::properties(&r);
                        }
                    }
                    Some(n) if n >= H_PART => {
                        let n = (n - H_PART) as usize;
                        self.sel = Some((n / 100, n % 100));
                        if m == WM_LBUTTONDBLCLK {
                            if let Some(r) = root {
                                ctx::open_args("rusted:files", &r);
                            }
                        }
                    }
                    _ => {}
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
    appkit::run(Spec { kind: Kind::Disks, title: "Disk Management".into(), w: 940.0, h: 560.0, min: (760.0, 420.0), resizable: true }, |hwnd| {
        let mut d = Disks { hwnd, kit: Kit::default(), list: Vec::new(), loading: true, sel: None };
        d.kit.new_page();
        d.load();
        Box::new(d)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn disks() {
        let g = 1u64 << 30;
        let d = parse(&format!("D|0|X|{}|GPT|Healthy|NVMe\nP|0||{}|{}|Recovery|||\nP|0|C|{}|1048576|Basic|NTFS|5|Win|x", 100 * g, g, 50 * g, 40 * g));
        assert_eq!(d[0].parts.iter().map(|p| p.kind.as_str()).collect::<Vec<_>>(), ["Basic", "Unallocated", "Recovery", "Unallocated"]);
        assert_eq!((d[0].parts[0].label.as_str(), d[0].parts[0].free, d[0].parts[2].free), ("Win|x", Some(5), None));
    }
}
