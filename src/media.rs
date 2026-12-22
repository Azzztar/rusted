//! Media Player: music and videos from your libraries, a Now Playing view with large artwork
//! and live level bars, a queue, and a transport bar with seek, shuffle, repeat and volume.
use crate::appkit::{self, App, Spec, BG, LINE};
use crate::ctx;
use crate::gfx::{alpha, rgb, Align, Color, Surface, ACCENT, DIM, FG};
use crate::icons::Kind;
use crate::ui::{self, Input, Kit, SIDE_W, T_BODY, T_SMALL};
use std::path::{Path, PathBuf};
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::*;

const AUDIO: [&str; 9] = ["mp3", "m4a", "aac", "wav", "wma", "flac", "ogg", "opus", "aiff"];
const VIDEO: [&str; 8] = ["mp4", "m4v", "mkv", "mov", "wmv", "avi", "webm", "3gp"];

const PAGES: [(&str, char); 4] = [("Now Playing", '\u{EC4F}'), ("Music", '\u{E8D6}'), ("Videos", '\u{E8B2}'), ("Queue", '\u{E90B}')];
const BAR_H: f32 = 92.0;
const ROW_H: f32 = 52.0;
const BARS: usize = 28;

const H_NAV: u32 = 10;
const H_PLAY: u32 = 30;
const H_PREV: u32 = 31;
const H_NEXT: u32 = 32;
const H_SHUFFLE: u32 = 33;
const H_REPEAT: u32 = 34;
const H_SEEK: u32 = 35;
const H_VOL: u32 = 36;
const H_MUTE: u32 = 37;
const H_OPEN: u32 = 38;
const H_SEARCH: u32 = 39;
const H_ADDFOLDER: u32 = 40;
const H_ROW: u32 = 10_000;

const WM_LIBRARY: u32 = WM_APP + 80;
const T_POLL: usize = 5;

#[derive(Clone)]
struct Track {
    path: String,
    title: String,
    folder: String,
    video: bool,
    size: u64,
}

fn track(p: &Path) -> Option<Track> {
    let ext = p.extension()?.to_string_lossy().to_lowercase();
    let video = VIDEO.contains(&ext.as_str());
    if !video && !AUDIO.contains(&ext.as_str()) {
        return None;
    }
    let title = p.file_stem()?.to_string_lossy().replace('_', " ");
    let folder = p.parent().and_then(|f| f.file_name()).map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
    let size = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    Some(Track { path: p.to_string_lossy().to_string(), title, folder, video, size })
}

fn scan(dir: &Path, depth: u32, out: &mut Vec<Track>) {
    if depth > 5 || out.len() > 4000 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            let n = e.file_name().to_string_lossy().to_string();
            if !n.starts_with('.') && !n.starts_with('$') {
                scan(&p, depth + 1, out);
            }
        } else if let Some(t) = track(&p) {
            out.push(t);
        }
    }
}

fn library_dirs() -> Vec<PathBuf> {
    let home = std::env::var("USERPROFILE").unwrap_or_default();
    let mut v: Vec<PathBuf> = ["Music", "Videos", "Downloads"].iter().map(|d| Path::new(&home).join(d)).collect();
    for extra in crate::cfg::s("media_folders").split('|').filter(|s| !s.is_empty()) {
        v.push(PathBuf::from(extra));
    }
    v
}

/// A stable color pair for a track, used when there is no artwork
fn tint(s: &str) -> (Color, Color) {
    let mut h: u32 = 2166136261;
    for b in s.bytes() {
        h = (h ^ b as u32).wrapping_mul(16777619);
    }
    const PAIRS: [(u32, u32); 6] = [(0xff6b8b, 0x6a11cb), (0x4facfe, 0x0050a0), (0xf6d365, 0xd4145a), (0x43e97b, 0x0b6f6a), (0xa18cd1, 0x3b38b8), (0xffa17f, 0x8a2387)];
    let (a, b) = PAIRS[(h % 6) as usize];
    (rgb(a), rgb(b))
}

fn fmt_time(t: f64) -> String {
    let s = t.max(0.0) as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

struct Media {
    hwnd: HWND,
    kit: Kit,
    page: usize,
    lib: Vec<Track>,
    loading: bool,
    queue: Vec<Track>,
    cur: Option<usize>,
    player: Option<IMFPMediaPlayer>,
    video_wnd: HWND,
    playing: bool,
    started_at: std::time::Instant,
    pos: f64,
    dur: f64,
    volume: f32,
    muted: bool,
    shuffle: bool,
    repeat: u8,
    drag: Option<u32>,
    seek_x: (f32, f32),
    vol_x: (f32, f32),
    search: Input,
    meter: Option<IAudioMeterInformation>,
    bars: [f32; BARS],
    glow: f32,
    art_in: f32,
    rng: u32,
    polled: std::time::Instant,
}

impl Media {
    fn load_library(&mut self) {
        self.loading = true;
        let h = self.hwnd.0 as isize;
        std::thread::spawn(move || {
            let mut v = Vec::new();
            for d in library_dirs() {
                scan(&d, 0, &mut v);
            }
            v.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()));
            v.dedup_by(|a, b| a.path == b.path);
            let b = Box::new(v);
            unsafe {
                let _ = PostMessageW(Some(HWND(h as _)), WM_LIBRARY, WPARAM(0), LPARAM(Box::into_raw(b) as isize));
            }
        });
    }

    fn list(&self) -> Vec<usize> {
        let video = self.page == 2;
        let q = self.search.text.to_lowercase();
        (0..self.lib.len()).filter(|i| self.lib[*i].video == video && (q.is_empty() || self.lib[*i].title.to_lowercase().contains(&q) || self.lib[*i].folder.to_lowercase().contains(&q))).collect()
    }

    fn stop_player(&mut self) {
        if let Some(p) = self.player.take() {
            unsafe {
                let _ = p.Stop();
                let _ = p.Shutdown();
            }
        }
    }

    fn play_index(&mut self, i: usize) {
        let Some(t) = self.queue.get(i).cloned() else { return };
        self.stop_player();
        self.cur = Some(i);
        self.pos = 0.0;
        self.dur = 0.0;
        let mut p: Option<IMFPMediaPlayer> = None;
        unsafe {
            let _ = MFPCreateMediaPlayer(&HSTRING::from(t.path.as_str()), true, MFP_OPTION_NONE, None::<&IMFPMediaPlayerCallback>, Some(self.video_wnd), Some(&mut p));
        }
        match p {
            Some(p) => {
                unsafe {
                    let _ = p.SetVolume(self.volume);
                    let _ = p.SetMute(self.muted);
                }
                self.player = Some(p);
                self.playing = true;
                self.started_at = std::time::Instant::now();
                self.art_in = 0.0;
                appkit::set_title(self.hwnd, &t.title);
                if t.video && self.page != 0 {
                    self.page = 0;
                    self.kit.new_page();
                }
                self.layout_video();
                ctx::animate();
            }
            None => {
                appkit::warn(self.hwnd, &format!("{} cannot be played. The format may not be supported on this PC.", t.title));
                self.playing = false;
            }
        }
    }

    fn play_from(&mut self, items: &[usize], at: usize) {
        self.queue = items.iter().map(|i| self.lib[*i].clone()).collect();
        let mut start = at;
        if self.shuffle {
            let first = self.queue.remove(at);
            self.shuffle_queue();
            self.queue.insert(0, first);
            start = 0;
        }
        self.play_index(start);
    }

    fn shuffle_queue(&mut self) {
        for i in (1..self.queue.len()).rev() {
            self.rng ^= self.rng << 13;
            self.rng ^= self.rng >> 17;
            self.rng ^= self.rng << 5;
            let j = (self.rng as usize) % (i + 1);
            self.queue.swap(i, j);
        }
    }

    fn toggle_play(&mut self) {
        match &self.player {
            Some(p) => unsafe {
                if self.playing {
                    let _ = p.Pause();
                    self.playing = false;
                } else {
                    let _ = p.Play();
                    self.playing = true;
                }
            },
            None => {
                if self.cur.is_some() {
                    self.play_index(self.cur.unwrap());
                } else {
                    let l = self.list();
                    if !l.is_empty() {
                        self.play_from(&l, 0);
                    }
                }
            }
        }
        ctx::animate();
    }

    fn next(&mut self, auto: bool) {
        let Some(c) = self.cur else { return };
        if auto && self.repeat == 2 {
            self.play_index(c);
        } else if c + 1 < self.queue.len() {
            self.play_index(c + 1);
        } else if self.repeat == 1 || !auto {
            if !self.queue.is_empty() {
                self.play_index(0);
            }
        } else {
            self.stop_player();
            self.playing = false;
            self.pos = 0.0;
        }
    }

    fn prev(&mut self) {
        let Some(c) = self.cur else { return };
        if self.pos > 3.0 {
            self.seek(0.0);
        } else {
            self.play_index(if c == 0 { self.queue.len().saturating_sub(1) } else { c - 1 });
        }
    }

    fn seek(&mut self, t: f64) {
        if let Some(p) = &self.player {
            let v = PROPVARIANT::from((t.max(0.0) * 1e7) as i64);
            unsafe {
                let _ = p.SetPosition(&MFP_POSITIONTYPE_100NS, &v);
            }
            self.pos = t;
        }
    }

    fn set_volume(&mut self, v: f32) {
        self.volume = v.clamp(0.0, 1.0);
        if let Some(p) = &self.player {
            unsafe {
                let _ = p.SetVolume(self.volume);
            }
        }
    }

    fn poll(&mut self) {
        self.polled = std::time::Instant::now();
        let Some(p) = self.player.clone() else { return };
        unsafe {
            if let Ok(v) = p.GetPosition(&MFP_POSITIONTYPE_100NS) {
                if let Ok(n) = u64::try_from(&v).or_else(|_| i64::try_from(&v).map(|x| x as u64)) {
                    if self.drag != Some(H_SEEK) {
                        self.pos = n as f64 / 1e7;
                    }
                }
            }
            if self.dur <= 0.0 {
                if let Ok(v) = p.GetDuration(&MFP_POSITIONTYPE_100NS) {
                    if let Ok(n) = u64::try_from(&v).or_else(|_| i64::try_from(&v).map(|x| x as u64)) {
                        self.dur = n as f64 / 1e7;
                    }
                }
            }
            let state = p.GetState().unwrap_or(MFP_MEDIAPLAYER_STATE_EMPTY);
            let ended = self.playing && state == MFP_MEDIAPLAYER_STATE_STOPPED && self.started_at.elapsed().as_secs_f32() > 1.5;
            let near_end = self.playing && self.dur > 0.0 && self.pos >= self.dur - 0.05 && self.started_at.elapsed().as_secs_f32() > 1.5;
            if ended || near_end {
                self.next(true);
            }
        }
    }

    fn current(&self) -> Option<&Track> {
        self.cur.and_then(|c| self.queue.get(c))
    }

    fn video_rect(&self) -> Option<(f32, f32, f32, f32)> {
        let t = self.current()?;
        if !t.video || self.page != 0 || self.player.is_none() {
            return None;
        }
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut rc);
        }
        let k = appkit::k();
        let w = rc.right as f32 / k;
        let h = appkit::content_size(self.hwnd).1;
        Some((SIDE_W + 20.0, 20.0, w - SIDE_W - 40.0, h - BAR_H - 40.0))
    }

    fn layout_video(&self) {
        let k = appkit::k();
        unsafe {
            match self.video_rect() {
                Some((x, y, w, h)) => {
                    let _ = SetWindowPos(self.video_wnd, None, (x * k) as i32, (y * k) as i32 + appkit::top_px(self.hwnd), (w * k) as i32, (h * k) as i32, SWP_NOZORDER | SWP_SHOWWINDOW | SWP_NOACTIVATE);
                    if let Some(p) = &self.player {
                        let _ = p.UpdateVideo();
                    }
                }
                None => {
                    let _ = ShowWindow(self.video_wnd, SW_HIDE);
                }
            }
        }
    }

    fn art(&self, s: &mut Surface, t: &Track, x: f32, y: f32, size: f32, r: f32) {
        let key = format!("t:{}", t.path);
        let (a, b) = tint(&t.path);
        s.raw = true;
        s.grad(x, y, size, size, r, (a.0, a.1, a.2, 1.0), (b.0, b.1, b.2, 1.0));
        s.raw = false;
        match ctx::icon(&key, &t.path, 512) {
            Some(px) if px.w >= 64 && !t.video || px.w >= 64 && t.video => {
                s.clip(x, y, size, size);
                let (iw, ih) = (px.w as f32, px.h as f32);
                let sc = (size / iw).max(size / ih);
                s.image(&key, &px, x + (size - iw * sc) / 2.0, y + (size - ih * sc) / 2.0, iw * sc, ih * sc);
                s.unclip();
            }
            _ => {
                s.raw = true;
                s.glyph(if t.video { '\u{E714}' } else { '\u{E8D6}' }, x, y, size, size, size * 0.34, (1.0, 1.0, 1.0, 0.9));
                s.raw = false;
            }
        }
    }

    fn render_now(&mut self, s: &mut Surface, x0: f32, w: f32, h: f32) {
        let Some(t) = self.current().cloned() else {
            let cy = h / 2.0 - 60.0;
            s.glyph('\u{EC4F}', x0, cy - 40.0, w, 70.0, 48.0, alpha(DIM, 0.5));
            s.text("Nothing is playing", x0, cy + 40.0, w, 30.0, ui::T_TITLE, 700, FG, Align::C);
            s.text("Choose something from Music or Videos, or open a file.", x0, cy + 72.0, w, 20.0, T_BODY, 400, DIM, Align::C);
            let bw = 140.0;
            appkit::button(s, x0 + (w - bw) / 2.0, cy + 110.0, bw, 34.0, "Open File\u{2026}", self.kit.hover == Some(H_OPEN), true, true);
            self.kit.hits.add(H_OPEN, x0 + (w - bw) / 2.0, cy + 110.0, bw, 34.0);
            return;
        };
        if t.video {
            // the video window covers this area; draw a soft frame around it
            if let Some((x, y, vw, vh)) = self.video_rect() {
                s.rrect(x - 1.0, y - 1.0, vw + 2.0, vh + 2.0, 6.0, rgb(0x000000));
            }
            return;
        }
        // ambient backdrop in the track's colors, breathing with the music
        let (a, b) = tint(&t.path);
        let g = 0.10 + 0.10 * self.glow;
        s.raw = true;
        s.circle(x0 + w * 0.3, h * 0.3, w * 0.35, (a.0, a.1, a.2, g * 0.6));
        s.circle(x0 + w * 0.75, h * 0.6, w * 0.3, (b.0, b.1, b.2, g * 0.6));
        s.raw = false;
        let size = (h - BAR_H - 230.0).min(w * 0.5).clamp(140.0, 380.0);
        let pop = 0.94 + 0.06 * self.art_in;
        let sz = size * pop;
        let ax = x0 + (w - sz) / 2.0;
        let ay = 40.0 + (size - sz) / 2.0;
        s.shadow(ax, ay, sz, sz, 22.0, 26.0, 0.5);
        s.opacity *= self.art_in.max(0.2);
        self.art(s, &t, ax, ay, sz, 22.0);
        s.opacity = self.kit.page_t();
        let ty = 40.0 + size + 26.0;
        s.text(&t.title, x0 + 20.0, ty, w - 40.0, 32.0, ui::T_TITLE + 4.0, 700, FG, Align::C);
        s.text(&t.folder, x0 + 20.0, ty + 34.0, w - 40.0, 22.0, T_BODY, 500, DIM, Align::C);
        // level bars
        let bw = 6.0;
        let gap = 5.0;
        let total = BARS as f32 * (bw + gap) - gap;
        let bx = x0 + (w - total) / 2.0;
        let by = ty + 104.0;
        for (i, v) in self.bars.iter().enumerate() {
            let bh = 4.0 + v * 46.0;
            let c = if i % 2 == 0 { a } else { b };
            s.raw = true;
            s.rrect(bx + i as f32 * (bw + gap), by - bh / 2.0, bw, bh, 3.0, (c.0, c.1, c.2, 0.55 + 0.45 * v));
            s.raw = false;
        }
    }

    fn render_list(&mut self, s: &mut Surface, x0: f32, w: f32, h: f32) {
        let title = if self.page == 1 { "Music" } else { "Videos" };
        let items = self.list();
        let sub = if self.loading && self.lib.is_empty() {
            "Looking through your folders\u{2026}".to_string()
        } else {
            format!("{} {}  \u{00B7}  Music, Videos and Downloads folders", items.len(), if self.page == 1 { "songs" } else { "videos" })
        };
        s.text(title, x0, 22.0, 400.0, 40.0, ui::T_LARGE, 700, FG, Align::L);
        s.text(&sub, x0, 62.0, w - 340.0, 20.0, T_SMALL, 500, DIM, Align::L);
        let sw = 240.0;
        self.search.draw(s, x0 + w - sw - 130.0, 28.0, sw, 34.0, "Search", self.kit.fade(H_SEARCH));
        self.kit.hits.add(H_SEARCH, x0 + w - sw - 130.0, 28.0, sw, 34.0);
        appkit::button(s, x0 + w - 118.0, 30.0, 118.0, 30.0, "Add Folder\u{2026}", self.kit.hover == Some(H_ADDFOLDER), false, true);
        self.kit.hits.add(H_ADDFOLDER, x0 + w - 118.0, 30.0, 118.0, 30.0);
        let ly = 100.0;
        let lh = h - BAR_H - ly - 8.0;
        self.kit.view_h = lh;
        self.kit.content_h = items.len() as f32 * ROW_H + 20.0;
        s.clip(x0 - 6.0, ly, w + 12.0, lh);
        self.kit.content_begin(s);
        let mut y = ly - self.kit.scroll + self.kit.rise();
        let cur_path = self.current().map(|t| t.path.clone());
        if items.is_empty() && !self.loading {
            s.text(if self.page == 1 { "No music found. Add a folder that has songs." } else { "No videos found. Add a folder that has videos." }, x0, ly + 40.0, w, 24.0, T_BODY, 500, DIM, Align::C);
        }
        for (n, i) in items.iter().enumerate() {
            if y + ROW_H < ly {
                y += ROW_H;
                continue;
            }
            if y > ly + lh {
                break;
            }
            let t = self.lib[*i].clone();
            let id = H_ROW + n as u32;
            let now = cur_path.as_deref() == Some(t.path.as_str());
            if now {
                s.rrect(x0, y + 2.0, w, ROW_H - 4.0, 10.0, alpha(ACCENT, 0.18));
            } else {
                ui::hover_row(s, x0, y + 2.0, w, ROW_H - 4.0, self.kit.fade(id));
            }
            s.text(&(n + 1).to_string(), x0 + 4.0, y, 34.0, ROW_H, T_SMALL, 500, DIM, Align::R);
            let asz = 38.0;
            self.art(s, &t, x0 + 48.0, y + (ROW_H - asz) / 2.0, asz, 7.0);
            if now && self.playing {
                // tiny live bars on the artwork
                s.rrect(x0 + 48.0, y + (ROW_H - asz) / 2.0, asz, asz, 7.0, (0.0, 0.0, 0.0, 0.45));
                for k in 0..3 {
                    let v = self.bars[k * 7];
                    let bh = 6.0 + v * 16.0;
                    s.raw = true;
                    s.rrect(x0 + 57.0 + k as f32 * 7.0, y + ROW_H / 2.0 - bh / 2.0, 4.0, bh, 2.0, (1.0, 1.0, 1.0, 1.0));
                    s.raw = false;
                }
            }
            s.text(&t.title, x0 + 100.0, y + 8.0, w - 260.0, 20.0, T_BODY, if now { 700 } else { 500 }, if now { ACCENT } else { FG }, Align::L);
            s.text(&t.folder, x0 + 100.0, y + 28.0, w - 260.0, 18.0, T_SMALL, 400, DIM, Align::L);
            s.text(&ui::bytes(t.size), x0 + w - 120.0, y, 110.0, ROW_H, T_SMALL, 500, DIM, Align::R);
            self.kit.hits.add(id, x0, y + 2.0, w, ROW_H - 4.0);
            y += ROW_H;
        }
        self.kit.content_end(s);
        s.unclip();
        self.kit.scrollbar(s, x0 + w + 6.0, ly, lh);
    }

    fn render_queue(&mut self, s: &mut Surface, x0: f32, w: f32, h: f32) {
        s.text("Queue", x0, 22.0, 400.0, 40.0, ui::T_LARGE, 700, FG, Align::L);
        let left: f64 = 0.0;
        let _ = left;
        s.text(&format!("{} items", self.queue.len()), x0, 62.0, 400.0, 20.0, T_SMALL, 500, DIM, Align::L);
        let ly = 100.0;
        let lh = h - BAR_H - ly - 8.0;
        self.kit.view_h = lh;
        self.kit.content_h = self.queue.len() as f32 * ROW_H + 20.0;
        s.clip(x0 - 6.0, ly, w + 12.0, lh);
        self.kit.content_begin(s);
        let mut y = ly - self.kit.scroll + self.kit.rise();
        for i in 0..self.queue.len() {
            if y + ROW_H < ly {
                y += ROW_H;
                continue;
            }
            if y > ly + lh {
                break;
            }
            let t = self.queue[i].clone();
            let id = H_ROW + i as u32;
            let now = self.cur == Some(i);
            let past = self.cur.map(|c| i < c).unwrap_or(false);
            if now {
                s.rrect(x0, y + 2.0, w, ROW_H - 4.0, 10.0, alpha(ACCENT, 0.18));
            } else {
                ui::hover_row(s, x0, y + 2.0, w, ROW_H - 4.0, self.kit.fade(id));
            }
            let asz = 38.0;
            s.opacity *= if past { 0.5 } else { 1.0 };
            self.art(s, &t, x0 + 12.0, y + (ROW_H - asz) / 2.0, asz, 7.0);
            s.text(&t.title, x0 + 64.0, y + 8.0, w - 100.0, 20.0, T_BODY, if now { 700 } else { 500 }, if now { ACCENT } else { FG }, Align::L);
            s.text(if now { "Now playing" } else { &t.folder }, x0 + 64.0, y + 28.0, w - 100.0, 18.0, T_SMALL, 400, DIM, Align::L);
            s.opacity = self.kit.page_t();
            self.kit.hits.add(id, x0, y + 2.0, w, ROW_H - 4.0);
            y += ROW_H;
        }
        self.kit.content_end(s);
        s.unclip();
    }

    fn render_bar(&mut self, s: &mut Surface, w: f32, h: f32) {
        let y = h - BAR_H;
        let x0 = SIDE_W;
        let bw = w - x0;
        s.rrect(x0, y, bw, BAR_H, 0.0, BG);
        s.line(x0, y, w, y, LINE, 1.0);
        // left: artwork and title
        if let Some(t) = self.current().cloned() {
            self.art(s, &t, x0 + 20.0, y + 16.0, 60.0, 10.0);
            let tw = (bw / 2.0 - 150.0 - 92.0).clamp(60.0, 300.0);
            s.text(&t.title, x0 + 92.0, y + 24.0, tw, 20.0, T_BODY, 600, FG, Align::L);
            s.text(&t.folder, x0 + 92.0, y + 46.0, tw, 18.0, T_SMALL, 400, DIM, Align::L);
        }
        // center: controls and seek
        let cx = x0 + bw / 2.0;
        let btn = |s: &mut Surface, kit: &mut Kit, id: u32, g: char, x: f32, size: f32, on: bool| {
            let f = kit.fade(id);
            s.circle(x, y + 30.0, size / 2.0 + 6.0, alpha(FG, 0.08 * f));
            s.glyph(g, x - size, y + 30.0 - size, size * 2.0, size * 2.0, size * 0.62, if on { ACCENT } else { FG });
            kit.hits.add(id, x - size / 2.0 - 6.0, y + 30.0 - size / 2.0 - 6.0, size + 12.0, size + 12.0);
        };
        btn(s, &mut self.kit, H_SHUFFLE, '\u{E8B1}', cx - 112.0, 22.0, self.shuffle);
        btn(s, &mut self.kit, H_PREV, '\u{E892}', cx - 56.0, 24.0, false);
        // big play button
        let pf = self.kit.fade(H_PLAY);
        s.circle(cx, y + 30.0, 20.0 + 1.5 * pf, FG);
        s.raw = true;
        let ink = if crate::cfg::light() { rgb(0xffffff) } else { rgb(0x111114) };
        s.raw = false;
        s.glyph(if self.playing { '\u{E769}' } else { '\u{E768}' }, cx - 20.0, y + 10.0, 40.0, 40.0, 16.0, ink);
        self.kit.hits.add(H_PLAY, cx - 22.0, y + 8.0, 44.0, 44.0);
        btn(s, &mut self.kit, H_NEXT, '\u{E893}', cx + 56.0, 24.0, false);
        btn(s, &mut self.kit, H_REPEAT, if self.repeat == 2 { '\u{E8ED}' } else { '\u{E8EE}' }, cx + 112.0, 22.0, self.repeat > 0);
        let sw = (bw * 0.42).min(520.0);
        let sx = cx - sw / 2.0;
        let sy = y + 62.0;
        let t = if self.dur > 0.0 { (self.pos / self.dur).clamp(0.0, 1.0) as f32 } else { 0.0 };
        let sh = self.kit.fade(H_SEEK) > 0.3 || self.drag == Some(H_SEEK);
        s.rrect(sx, sy + 8.0, sw, 4.0, 2.0, alpha(FG, 0.15));
        s.rrect(sx, sy + 8.0, sw * t, 4.0, 2.0, if sh { ACCENT } else { FG });
        if sh {
            s.circle(sx + sw * t, sy + 10.0, 6.0, FG);
        }
        s.text(&fmt_time(self.pos), sx - 64.0, sy, 56.0, 20.0, 11.0, 500, DIM, Align::R);
        s.text(&fmt_time(self.dur), sx + sw + 8.0, sy, 56.0, 20.0, 11.0, 500, DIM, Align::L);
        self.seek_x = (sx, sw);
        self.kit.hits.add(H_SEEK, sx - 6.0, sy, sw + 12.0, 20.0);
        // right: volume
        let vw = 110.0;
        let vx = w - 24.0 - vw;
        let vg = if self.muted || self.volume == 0.0 { '\u{E74F}' } else if self.volume < 0.5 { '\u{E993}' } else { '\u{E767}' };
        s.glyph(vg, vx - 34.0, y + 20.0, 28.0, 28.0, 14.0, FG);
        self.kit.hits.add(H_MUTE, vx - 34.0, y + 20.0, 28.0, 28.0);
        appkit::slider(s, vx, y + 22.0, vw, if self.muted { 0.0 } else { self.volume }, self.kit.fade(H_VOL) > 0.3 || self.drag == Some(H_VOL));
        self.vol_x = (vx, vw);
        self.kit.hits.add(H_VOL, vx - 6.0, y + 18.0, vw + 12.0, 32.0);
    }

    fn drag_to(&mut self, id: u32, mx: f32) {
        match id {
            H_SEEK => {
                let t = ((mx - self.seek_x.0) / self.seek_x.1).clamp(0.0, 1.0) as f64;
                self.pos = t * self.dur;
            }
            H_VOL => {
                self.muted = false;
                let v = (mx - self.vol_x.0) / self.vol_x.1;
                self.set_volume(v);
            }
            _ => {}
        }
    }

    fn add_folder(&mut self) {
        if let Some(d) = appkit::pick_folder(self.hwnd) {
            let mut cur = crate::cfg::s("media_folders");
            if !cur.split('|').any(|x| x == d) {
                if !cur.is_empty() {
                    cur.push('|');
                }
                cur.push_str(&d);
                crate::cfg::set("media_folders", &cur);
            }
            self.load_library();
        }
    }
}

impl App for Media {
    fn render(&mut self, s: &mut Surface, w: f32, h: f32) {
        self.kit.hits.clear();
        s.rrect(0.0, 0.0, w, h, 0.0, BG);
        self.kit.sidebar(s, Kind::Media, "Media Player", &PAGES, &[3], self.page, h, H_NAV);
        let x0 = SIDE_W + 28.0;
        let cw = w - x0 - 28.0;
        match self.page {
            0 => self.render_now(s, SIDE_W, w - SIDE_W, h),
            1 | 2 => self.render_list(s, x0, cw, h),
            _ => self.render_queue(s, x0, cw, h),
        }
        s.opacity = 1.0;
        self.render_bar(s, w, h);
    }

    fn tick(&mut self) -> bool {
        let mut more = self.kit.tick();
        // timers starve while frames are queued back to back, so poll from here too
        if self.player.is_some() && self.polled.elapsed().as_millis() >= 200 {
            self.poll();
        }
        more |= ui::approach(&mut self.art_in, 1.0, 7.0, 1.0 / 60.0);
        // live level bars from the output peak meter
        let peak = if self.playing { self.meter.as_ref().and_then(|m| unsafe { m.GetPeakValue().ok() }).unwrap_or(0.0) } else { 0.0 };
        let tsec = self.started_at.elapsed().as_secs_f32();
        for i in 0..BARS {
            let phase = (tsec * (2.1 + i as f32 * 0.37)).sin() * 0.5 + 0.5;
            let shape = 1.0 - ((i as f32 - BARS as f32 / 2.0).abs() / (BARS as f32 / 2.0)) * 0.55;
            let target = (peak * 1.6 * shape * (0.45 + 0.55 * phase)).min(1.0);
            let rate = if target > self.bars[i] { 22.0 } else { 7.0 };
            more |= ui::approach(&mut self.bars[i], target, rate, 1.0 / 60.0);
        }
        more |= ui::approach(&mut self.glow, peak.min(1.0), 5.0, 1.0 / 60.0);
        more || self.playing || self.search.focused
    }

    fn resized(&mut self, _w: f32, _h: f32) {
        self.layout_video();
    }

    fn handle(&mut self, hwnd: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        if m == WM_MOUSEMOVE {
            if let Some(id) = self.drag {
                let (x, _) = appkit::mouse(lp);
                self.drag_to(id, x);
                appkit::redraw(hwnd);
                return Some(LRESULT(0));
            }
        }
        if let Some(r) = self.kit.common(hwnd, m, wp, lp) {
            return Some(r);
        }
        match m {
            WM_LIBRARY => {
                let b = unsafe { Box::from_raw(lp.0 as *mut Vec<Track>) };
                self.lib = *b;
                self.loading = false;
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_TIMER if wp.0 == T_POLL => {
                self.poll();
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_LBUTTONDOWN => {
                let id = self.kit.clicked(lp);
                self.search.focused = id == Some(H_SEARCH);
                if let Some(id @ (H_SEEK | H_VOL)) = id {
                    if id == H_SEEK && self.player.is_none() {
                        return Some(LRESULT(0));
                    }
                    self.drag = Some(id);
                    unsafe {
                        SetCapture(hwnd);
                    }
                    let (x, _) = appkit::mouse(lp);
                    self.drag_to(id, x);
                }
                ctx::animate();
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                if let Some(id) = self.drag.take() {
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    let (x, _) = appkit::mouse(lp);
                    self.drag_to(id, x);
                    if id == H_SEEK {
                        self.seek(self.pos);
                    }
                    appkit::redraw(hwnd);
                    return Some(LRESULT(0));
                }
                match self.kit.clicked(lp) {
                    Some(id) if (H_NAV..H_NAV + PAGES.len() as u32).contains(&id) => {
                        let p = (id - H_NAV) as usize;
                        if p != self.page {
                            self.page = p;
                            self.search.text.clear();
                            self.kit.new_page();
                            self.layout_video();
                        }
                    }
                    Some(H_PLAY) => self.toggle_play(),
                    Some(H_NEXT) => self.next(false),
                    Some(H_PREV) => self.prev(),
                    Some(H_SHUFFLE) => self.shuffle = !self.shuffle,
                    Some(H_REPEAT) => self.repeat = (self.repeat + 1) % 3,
                    Some(H_MUTE) => {
                        self.muted = !self.muted;
                        if let Some(p) = &self.player {
                            unsafe {
                                let _ = p.SetMute(self.muted);
                            }
                        }
                    }
                    Some(H_OPEN) => {
                        let f = [("Media", "*.mp3;*.m4a;*.aac;*.wav;*.wma;*.flac;*.ogg;*.opus;*.mp4;*.m4v;*.mkv;*.mov;*.wmv;*.avi;*.webm"), ("All Files", "*.*")];
                        if let Some(p) = appkit::open_file(hwnd, &f) {
                            self.open_path(&p);
                        }
                    }
                    Some(H_ADDFOLDER) => self.add_folder(),
                    Some(id) if id >= H_ROW => {
                        let n = (id - H_ROW) as usize;
                        if self.page == 3 {
                            self.play_index(n);
                        } else {
                            let l = self.list();
                            if n < l.len() {
                                self.play_from(&l, n);
                            }
                        }
                    }
                    _ => {}
                }
                ctx::animate();
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_CHAR => {
                if self.search.focused {
                    if self.search.key(m, wp) {
                        self.kit.scroll_to = 0.0;
                    }
                } else if wp.0 == 0x20 {
                    self.toggle_play();
                }
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_KEYDOWN => {
                use windows::Win32::UI::Input::KeyboardAndMouse::*;
                let vk = VIRTUAL_KEY(wp.0 as u16);
                if !self.search.focused {
                    match vk {
                        VK_RIGHT => self.seek((self.pos + 5.0).min(self.dur)),
                        VK_LEFT => self.seek(self.pos - 5.0),
                        VK_UP => self.set_volume(self.volume + 0.05),
                        VK_DOWN => self.set_volume(self.volume - 0.05),
                        VK_MEDIA_PLAY_PAUSE => self.toggle_play(),
                        VK_MEDIA_NEXT_TRACK => self.next(false),
                        VK_MEDIA_PREV_TRACK => self.prev(),
                        _ => {}
                    }
                }
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            _ => None,
        }
    }

    fn close(&mut self) -> bool {
        self.stop_player();
        crate::cfg::set("media_volume", &format!("{:.2}", self.volume));
        true
    }

    fn settings_changed(&mut self, hwnd: HWND) {
        appkit::redraw(hwnd);
    }
}

impl Media {
    fn open_path(&mut self, p: &str) {
        if let Some(t) = track(Path::new(p)) {
            // queue the file and its neighbours in the same folder
            let mut q = Vec::new();
            if let Some(dir) = Path::new(p).parent() {
                if let Ok(rd) = std::fs::read_dir(dir) {
                    for e in rd.flatten() {
                        if let Some(x) = track(&e.path()) {
                            if x.video == t.video {
                                q.push(x);
                            }
                        }
                    }
                }
            }
            q.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()));
            let at = q.iter().position(|x| x.path.eq_ignore_ascii_case(&t.path)).unwrap_or_else(|| {
                q.insert(0, t.clone());
                0
            });
            self.queue = q;
            self.page = 0;
            self.kit.new_page();
            self.play_index(at);
        }
    }
}

pub fn is_media(path: &str) -> bool {
    Path::new(path).extension().map(|e| {
        let e = e.to_string_lossy().to_lowercase();
        AUDIO.contains(&e.as_str()) || VIDEO.contains(&e.as_str())
    }).unwrap_or(false)
}

pub fn main(arg: Option<String>) {
    unsafe {
        let _ = MFStartup(MF_VERSION, 0);
    }
    appkit::run(Spec { kind: Kind::Media, title: "Media Player".into(), w: 1100.0, h: 740.0, min: (820.0, 520.0), resizable: true }, |hwnd| {
        let video_wnd = unsafe {
            CreateWindowExW(WINDOW_EX_STYLE(0), windows::core::w!("STATIC"), PCWSTR::null(), WS_CHILD | WS_CLIPSIBLINGS | WINDOW_STYLE(0x0E /* SS_BLACKRECT-ish */), 0, 0, 10, 10, Some(hwnd), None, None, None).unwrap_or_default()
        };
        let volume = crate::cfg::s("media_volume").parse::<f32>().unwrap_or(0.8);
        let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(7) | 1;
        let mut m = Media {
            hwnd,
            kit: Kit::default(),
            page: 1,
            lib: Vec::new(),
            loading: true,
            queue: Vec::new(),
            cur: None,
            player: None,
            video_wnd,
            playing: false,
            started_at: std::time::Instant::now(),
            pos: 0.0,
            dur: 0.0,
            volume,
            muted: false,
            shuffle: false,
            repeat: 0,
            drag: None,
            seek_x: (0.0, 1.0),
            vol_x: (0.0, 1.0),
            search: Input::default(),
            meter: crate::sys::meter(),
            bars: [0.0; BARS],
            glow: 0.0,
            art_in: 1.0,
            rng: seed,
            polled: std::time::Instant::now(),
        };
        m.load_library();
        if let Some(p) = arg.filter(|p| !p.is_empty()) {
            m.open_path(&p);
        }
        m.kit.new_page();
        unsafe {
            SetTimer(Some(hwnd), T_POLL, 250, None);
        }
        let _ = HSTRING::new();
        Box::new(m)
    });
}
