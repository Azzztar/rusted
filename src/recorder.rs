//! Sound Recorder: records the microphone to WAV files in Music\Recordings and plays them back.
use crate::appkit::{self, App, Spec, BG};
use crate::ctx;
use crate::gfx::{alpha, Align, Surface, ACCENT, DIM, FG};
use crate::icons::Kind;
use crate::popup;
use crate::ui::{self, Kit, T_BODY, T_SMALL};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Media::Audio::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const RATE: u32 = 44_100;
const WM_DONE: u32 = WM_APP + 70;

const H_REC: u32 = 1;
const H_PAUSE: u32 = 2;
const H_FOLDER: u32 = 3;
const H_PLAY: u32 = 1000;
const H_NAME: u32 = 2000;
const H_DEL: u32 = 3000;

#[derive(Default)]
struct Live {
    stop: AtomicBool,
    pause: AtomicBool,
    /// samples written
    len: AtomicU64,
    levels: Mutex<Vec<f32>>,
}

struct Rec {
    name: String,
    path: PathBuf,
    secs: f32,
}

struct Recorder {
    hwnd: HWND,
    kit: Kit,
    list: Vec<Rec>,
    live: Option<Arc<Live>>,
    playing: Option<(PathBuf, Instant, f32)>,
}

fn dir() -> PathBuf {
    use windows::Win32::UI::Shell::*;
    let base = unsafe {
        SHGetKnownFolderPath(&FOLDERID_Music, KF_FLAG_DEFAULT, None).ok().and_then(|p| {
            let s = p.to_string().ok();
            windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
            s
        })
    };
    base.map(PathBuf::from).unwrap_or_else(|| PathBuf::from(std::env::var("USERPROFILE").unwrap_or_default()).join("Music")).join("Recordings")
}

/// 44-byte header for 16-bit mono sound
pub fn header(bytes: u32) -> Vec<u8> {
    let mut h = Vec::with_capacity(44);
    h.extend(b"RIFF");
    h.extend((36 + bytes).to_le_bytes());
    h.extend(b"WAVEfmt ");
    h.extend(16u32.to_le_bytes());
    h.extend(1u16.to_le_bytes());
    h.extend(1u16.to_le_bytes());
    h.extend(RATE.to_le_bytes());
    h.extend((RATE * 2).to_le_bytes());
    h.extend(2u16.to_le_bytes());
    h.extend(16u16.to_le_bytes());
    h.extend(b"data");
    h.extend(bytes.to_le_bytes());
    h
}

fn why(code: u32) -> String {
    match code {
        2 | 6 => "No microphone was found.".into(),
        4 => "The microphone is used by another program.".into(),
        _ => {
            let mut b = [0u16; 256];
            unsafe { waveInGetErrorTextW(code, &mut b) };
            let t = String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(0)]);
            format!("The microphone could not be opened. {t} Check Settings > Privacy > Microphone.")
        }
    }
}

/// Worker: fills the file until told to stop
fn record(path: &Path, live: &Live) -> Result<(), String> {
    const N: usize = 6;
    const SAMPLES: usize = RATE as usize / 20;
    unsafe {
        let fmt = WAVEFORMATEX { wFormatTag: 1, nChannels: 1, nSamplesPerSec: RATE, nAvgBytesPerSec: RATE * 2, nBlockAlign: 2, wBitsPerSample: 16, cbSize: 0 };
        let mut h = HWAVEIN::default();
        let r = waveInOpen(Some(&mut h), u32::MAX, &fmt, None, None, CALLBACK_NULL);
        if r != 0 {
            return Err(why(r));
        }
        let size = std::mem::size_of::<WAVEHDR>() as u32;
        let mut data: Vec<Vec<i16>> = vec![vec![0; SAMPLES]; N];
        let mut hd: Vec<WAVEHDR> = data.iter_mut().map(|d| WAVEHDR { lpData: windows::core::PSTR(d.as_mut_ptr() as _), dwBufferLength: (SAMPLES * 2) as u32, ..Default::default() }).collect();
        let mut go = || -> Result<(), String> {
            let _ = std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")));
            let mut f = std::io::BufWriter::new(std::fs::File::create(path).map_err(|e| e.to_string())?);
            f.write_all(&header(0)).map_err(|e| e.to_string())?;
            for b in hd.iter_mut() {
                waveInPrepareHeader(h, b, size);
                waveInAddBuffer(h, b, size);
            }
            waveInStart(h);
            let mut i = 0;
            let mut err = None;
            while !live.stop.load(Ordering::Relaxed) && err.is_none() {
                // the buffers come back in order
                if std::ptr::read_volatile(std::ptr::addr_of!(hd[i]) as *const WAVEHDR).dwFlags & 1 == 0 {
                    std::thread::sleep(Duration::from_millis(8));
                    continue;
                }
                let n = hd[i].dwBytesRecorded as usize / 2;
                let s = std::slice::from_raw_parts(hd[i].lpData.0 as *const i16, n.min(SAMPLES));
                if !live.pause.load(Ordering::Relaxed) {
                    let bytes = std::slice::from_raw_parts(s.as_ptr() as *const u8, s.len() * 2);
                    // a WAV file cannot be larger than 4 GB
                    if live.len.load(Ordering::Relaxed) > 2_000_000_000 {
                        break;
                    }
                    if let Err(e) = f.write_all(bytes) {
                        err = Some(e.to_string());
                    }
                    live.len.fetch_add(s.len() as u64, Ordering::Relaxed);
                    let peak = s.iter().map(|v| (*v as i32).abs()).max().unwrap_or(0) as f32 / 32768.0;
                    let mut l = live.levels.lock().unwrap_or_else(|e| e.into_inner());
                    l.push(peak.sqrt());
                    if l.len() > 400 {
                        l.remove(0);
                    }
                }
                waveInAddBuffer(h, &mut hd[i], size);
                i = (i + 1) % N;
            }
            let bytes = (live.len.load(Ordering::Relaxed) * 2) as u32;
            f.seek(SeekFrom::Start(0)).and_then(|_| f.write_all(&header(bytes))).and_then(|_| f.flush()).map_err(|e| e.to_string())?;
            err.map_or(Ok(()), Err)
        };
        let r = go();
        waveInReset(h);
        for b in hd.iter_mut() {
            waveInUnprepareHeader(h, b, size);
        }
        waveInClose(h);
        r
    }
}

fn clock(s: f32) -> String {
    let t = s.max(0.0) as u64;
    if t >= 3600 {
        format!("{}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60)
    } else {
        format!("{:02}:{:02}", t / 60, t % 60)
    }
}

impl Recorder {
    fn load(&mut self) {
        let mut v: Vec<(std::time::SystemTime, Rec)> = std::fs::read_dir(dir())
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().extension().map(|x| x.eq_ignore_ascii_case("wav")).unwrap_or(false))
            .filter_map(|e| {
                let p = e.path();
                let mut h = [0u8; 44];
                std::io::Read::read_exact(&mut std::fs::File::open(&p).ok()?, &mut h).ok()?;
                let rate = u32::from_le_bytes([h[28], h[29], h[30], h[31]]).max(1);
                let m = e.metadata().ok()?;
                Some((m.modified().ok()?, Rec { name: p.file_stem()?.to_string_lossy().to_string(), path: p, secs: m.len().saturating_sub(44) as f32 / rate as f32 }))
            })
            .collect();
        v.sort_by(|a, b| b.0.cmp(&a.0));
        self.list = v.into_iter().map(|x| x.1).collect();
        appkit::redraw(self.hwnd);
    }

    fn halt(&mut self) {
        if self.playing.take().is_some() {
            unsafe {
                let _ = PlaySoundW(PCWSTR::null(), None, SND_FLAGS(0));
            }
        }
    }

    fn toggle(&mut self) {
        if let Some(l) = &self.live {
            l.stop.store(true, Ordering::Relaxed);
            return;
        }
        self.halt();
        let live = Arc::new(Live::default());
        self.live = Some(live.clone());
        let h = self.hwnd.0 as isize;
        let path = dir().join(format!("Recording {}.wav", crate::shot::stamp()));
        std::thread::spawn(move || {
            let r = record(&path, &live).map_err(|e| {
                if live.len.load(Ordering::Relaxed) == 0 {
                    let _ = std::fs::remove_file(&path);
                }
                e
            });
            unsafe {
                let _ = PostMessageW(Some(HWND(h as _)), WM_DONE, WPARAM(0), LPARAM(Box::into_raw(Box::new(r.err())) as isize));
            }
        });
        ctx::animate();
    }

    fn click(&mut self, id: u32) {
        match id {
            H_REC => self.toggle(),
            H_PAUSE => {
                if let Some(l) = &self.live {
                    l.pause.fetch_xor(true, Ordering::Relaxed);
                }
            }
            H_FOLDER => {
                let _ = std::fs::create_dir_all(dir());
                ctx::open_args("rusted:files", &dir().to_string_lossy());
            }
            n if n >= H_DEL => {
                let Some(p) = self.list.get((n - H_DEL) as usize).map(|r| r.path.clone()) else { return };
                if appkit::ask(self.hwnd, "Move this recording to the Recycle Bin?") {
                    self.halt();
                    crate::fileops::recycle_quiet(&p.to_string_lossy());
                    self.load();
                }
            }
            n if n >= H_NAME => {
                let Some((p, name)) = self.list.get((n - H_NAME) as usize).map(|r| (r.path.clone(), r.name.clone())) else { return };
                if let Some(t) = popup::prompt(Some(self.hwnd), "Rename the recording", &name, "Rename").map(|t| t.trim().to_string()).filter(|t| !t.is_empty() && *t != name) {
                    self.halt();
                    let to = p.with_file_name(format!("{t}.wav"));
                    if to.exists() || t.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) || std::fs::rename(&p, &to).is_err() {
                        appkit::warn(self.hwnd, "The recording could not be renamed to that name.");
                    }
                    self.load();
                }
            }
            n if n >= H_PLAY => {
                let Some((p, secs)) = self.list.get((n - H_PLAY) as usize).map(|r| (r.path.clone(), r.secs)) else { return };
                let same = self.playing.as_ref().map(|x| x.0 == p).unwrap_or(false);
                self.halt();
                if !same && self.live.is_none() && unsafe { PlaySoundW(&HSTRING::from(p.as_os_str()), None, SND_FILENAME | SND_ASYNC | SND_NODEFAULT) }.as_bool() {
                    self.playing = Some((p, Instant::now(), secs));
                    ctx::animate();
                }
            }
            _ => {}
        }
    }
}

impl App for Recorder {
    fn render(&mut self, s: &mut Surface, w: f32, h: f32) {
        self.kit.hits.clear();
        s.rrect(0.0, 0.0, w, h, 0.0, BG);
        let x = 26.0;
        let cw = w - 52.0;
        self.kit.heading(s, "Sound Recorder", "", x, 20.0, cw - 150.0);
        appkit::button(s, w - 26.0 - 130.0, 26.0, 130.0, 32.0, "Show in Files", self.kit.hover == Some(H_FOLDER), false, true);
        self.kit.hits.add(H_FOLDER, w - 156.0, 26.0, 130.0, 32.0);
        // recording card
        ui::card(s, x, 78.0, cw, 190.0);
        let mid = 78.0 + 62.0;
        let live = self.live.clone();
        let levels = live.as_ref().map(|l| l.levels.lock().unwrap_or_else(|e| e.into_inner()).clone()).unwrap_or_default();
        let n = ((cw - 40.0) / 6.0) as usize;
        for i in 0..n {
            let v = (levels.len() + i).checked_sub(n).and_then(|j| levels.get(j)).copied().unwrap_or(0.0);
            let bh = 3.0 + v * 84.0;
            s.rrect(x + 20.0 + i as f32 * 6.0, mid - bh / 2.0, 3.0, bh, 1.5, if v > 0.0 { ui::RED } else { alpha(FG, 0.12) });
        }
        let secs = live.as_ref().map(|l| l.len.load(Ordering::Relaxed) as f32 / RATE as f32).unwrap_or(0.0);
        let paused = live.as_ref().map(|l| l.pause.load(Ordering::Relaxed)).unwrap_or(false);
        s.text(&clock(secs), x + 20.0, 206.0, 120.0, 44.0, 28.0, 300, FG, Align::L);
        s.text(if live.is_none() { "Ready to record" } else if paused { "Paused" } else { "Recording" }, x + 130.0, 206.0, 160.0, 44.0, T_BODY, 400, DIM, Align::L);
        let bx = x + cw - 70.0;
        if live.is_some() {
            appkit::button(s, bx - 104.0, 212.0, 90.0, 32.0, if paused { "Resume" } else { "Pause" }, self.kit.hover == Some(H_PAUSE), false, true);
            self.kit.hits.add(H_PAUSE, bx - 104.0, 212.0, 90.0, 32.0);
        }
        s.circle(bx + 26.0, 228.0, 26.0, alpha(FG, 0.12));
        let r = 21.0 + self.kit.fade(H_REC);
        if live.is_some() {
            s.rrect(bx + 16.0, 218.0, 20.0, 20.0, 5.0, ui::RED);
        } else {
            s.circle(bx + 26.0, 228.0, r, ui::RED);
        }
        self.kit.hits.add(H_REC, bx, 202.0, 52.0, 52.0);
        // recordings
        let ly = 286.0;
        self.kit.view_h = h - ly - 12.0;
        s.clip(x, ly, cw, self.kit.view_h);
        self.kit.content_begin(s);
        if self.list.is_empty() {
            s.text("Your recordings appear here.", x, ly + 50.0, cw, 24.0, T_BODY, 400, DIM, Align::C);
        }
        for (i, r) in self.list.iter().enumerate() {
            let y = ly - self.kit.scroll + self.kit.rise() + i as f32 * 54.0;
            if y > h || y < ly - 54.0 {
                continue;
            }
            let i = i as u32;
            let f = [H_PLAY, H_NAME, H_DEL].iter().map(|b| self.kit.fade(b + i)).fold(0.0, f32::max);
            ui::hover_row(s, x, y, cw, 50.0, f);
            let play = self.playing.as_ref().filter(|p| p.0 == r.path);
            s.circle(x + 26.0, y + 25.0, 16.0, if play.is_some() { ACCENT } else { alpha(FG, 0.1) });
            s.glyph(if play.is_some() { '\u{E71A}' } else { '\u{E768}' }, x + 10.0, y + 9.0, 32.0, 32.0, 12.0, if play.is_some() { crate::gfx::on_accent() } else { FG });
            s.text(&r.name, x + 54.0, y + 6.0, cw - 170.0, 22.0, T_BODY, 600, FG, Align::L);
            if let Some(p) = play {
                let t = p.1.elapsed().as_secs_f32();
                ui::meter(s, x + 54.0, y + 35.0, cw - 180.0, 4.0, t / p.2.max(0.1), ACCENT);
                s.text(&clock(t), x + cw - 118.0, y, 60.0, 50.0, T_SMALL, 400, DIM, Align::R);
            } else {
                s.text(&clock(r.secs), x + 54.0, y + 27.0, 100.0, 18.0, T_SMALL, 400, DIM, Align::L);
            }
            self.kit.hits.add(H_PLAY + i, x, y, 50.0, 50.0);
            self.kit.hits.add(H_NAME + i, x + 50.0, y, cw - 100.0, 50.0);
            s.glyph('\u{E74D}', x + cw - 44.0, y + 10.0, 30.0, 30.0, 13.0, if self.kit.hover == Some(H_DEL + i) { ui::RED } else { DIM });
            self.kit.hits.add(H_DEL + i, x + cw - 44.0, y + 10.0, 30.0, 30.0);
        }
        self.kit.content_h = self.list.len() as f32 * 54.0;
        self.kit.content_end(s);
        s.unclip();
        self.kit.scrollbar(s, w - 14.0, ly, self.kit.view_h);
    }

    fn tick(&mut self) -> bool {
        if self.playing.as_ref().map(|p| p.1.elapsed().as_secs_f32() > p.2).unwrap_or(false) {
            self.playing = None;
        }
        self.kit.tick() || self.live.is_some() || self.playing.is_some()
    }

    fn close(&mut self) -> bool {
        if let Some(l) = &self.live {
            if !appkit::ask(self.hwnd, "A recording is in progress. Stop, save it and close?") {
                return false;
            }
            l.stop.store(true, Ordering::Relaxed);
            // let the worker finish the file
            std::thread::sleep(Duration::from_millis(250));
        }
        self.halt();
        true
    }

    fn handle(&mut self, hwnd: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        if let Some(r) = self.kit.common(hwnd, m, wp, lp) {
            return Some(r);
        }
        match m {
            WM_DONE => {
                let e = unsafe { Box::from_raw(lp.0 as *mut Option<String>) };
                self.live = None;
                self.load();
                if let Some(e) = *e {
                    appkit::warn(hwnd, &e);
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                if let Some(id) = self.kit.clicked(lp) {
                    self.click(id);
                }
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            _ => None,
        }
    }
}

pub fn main() {
    appkit::run(Spec { kind: Kind::Recorder, title: "Sound Recorder".into(), w: 640.0, h: 620.0, min: (500.0, 440.0), resizable: true }, |hwnd| {
        let mut r = Recorder { hwnd, kit: Kit::default(), list: Vec::new(), live: None, playing: None };
        r.load();
        r.kit.new_page();
        Box::new(r)
    });
}
