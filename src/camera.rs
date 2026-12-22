//! Camera: live picture from the webcam, photos saved to Pictures\Camera Roll.
use crate::appkit::{self, App, Spec};
use crate::ctx;
use crate::gfx::{Align, Px, Surface};
use crate::icons::Kind;
use crate::ui::Kit;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use windows::core::Interface;
use windows::Win32::Foundation::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{VIRTUAL_KEY, VK_RETURN, VK_SPACE};
use windows::Win32::UI::WindowsAndMessaging::*;

const WM_FRAME: u32 = WM_APP + 70;
const H_SHOOT: u32 = 1;
const H_SWITCH: u32 = 2;
const H_FOLDER: u32 = 3;
const H_MIRROR: u32 = 4;

#[derive(Default)]
struct Feed {
    frame: Mutex<Option<Px>>,
    error: Mutex<Option<String>>,
    stop: AtomicBool,
    posted: AtomicBool,
    cameras: AtomicUsize,
}

struct Camera {
    hwnd: HWND,
    kit: Kit,
    feed: Arc<Feed>,
    worker: Option<std::thread::JoinHandle<()>>,
    index: usize,
    now: Option<Arc<Px>>,
    fresh: bool,
    mirror: bool,
    flash: Option<Instant>,
    note: String,
}

fn stream(feed: &Feed, index: usize, hwnd: isize) -> windows::core::Result<()> {
    const VIDEO: u32 = 0xFFFF_FFFC;
    unsafe {
        MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
        let mut a = None;
        MFCreateAttributes(&mut a, 1)?;
        let a = a.ok_or_else(windows::core::Error::empty)?;
        a.SetGUID(&MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID)?;
        let (mut list, mut n) = (std::ptr::null_mut(), 0u32);
        MFEnumDeviceSources(&a, &mut list, &mut n)?;
        feed.cameras.store(n as usize, Ordering::Relaxed);
        let mut all: Vec<Option<IMFActivate>> = (0..n as usize).map(|i| std::ptr::read(list.add(i))).collect();
        windows::Win32::System::Com::CoTaskMemFree(Some(list as _));
        if all.is_empty() {
            *feed.error.lock().unwrap_or_else(|e| e.into_inner()) = Some("No camera was found.".into());
            return Ok(());
        }
        let i = index % all.len();
        let act = all[i].take().ok_or_else(windows::core::Error::empty)?;
        let src: IMFMediaSource = act.ActivateObject()?;
        let mut ra = None;
        MFCreateAttributes(&mut ra, 1)?;
        let ra = ra.ok_or_else(windows::core::Error::empty)?;
        // let Media Foundation convert to plain RGB
        ra.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
        let rd = MFCreateSourceReaderFromMediaSource(&src, &ra)?;
        // the largest picture up to 1920 wide
        let mut best: Option<(u64, IMFMediaType)> = None;
        for i in 0.. {
            let Ok(t) = rd.GetNativeMediaType(VIDEO, i) else { break };
            let s = t.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(0);
            let (w, h) = (s >> 32, s & 0xffff_ffff);
            let fps = t.GetUINT64(&MF_MT_FRAME_RATE).map(|f| (f >> 32) as f32 / (f & 0xffff_ffff).max(1) as f32).unwrap_or(0.0);
            if w <= 1920 && fps >= 14.0 && best.as_ref().map(|b| w * h > b.0).unwrap_or(true) {
                best = Some((w * h, t));
            }
        }
        if let Some((_, t)) = best {
            let _ = rd.SetCurrentMediaType(VIDEO, None, &t);
        }
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
        rd.SetCurrentMediaType(VIDEO, None, &t)?;
        let cur = rd.GetCurrentMediaType(VIDEO)?;
        let s = cur.GetUINT64(&MF_MT_FRAME_SIZE)?;
        let (w, h) = ((s >> 32) as usize, (s & 0xffff_ffff) as usize);
        let stride = cur.GetUINT32(&MF_MT_DEFAULT_STRIDE).map(|s| s as i32).unwrap_or(w as i32 * 4);
        while !feed.stop.load(Ordering::Relaxed) {
            let (mut flags, mut sample) = (0u32, None);
            rd.ReadSample(VIDEO, 0, None, Some(&mut flags), None, Some(&mut sample))?;
            if flags & (MF_SOURCE_READERF_ERROR.0 | MF_SOURCE_READERF_ENDOFSTREAM.0) as u32 != 0 {
                *feed.error.lock().unwrap_or_else(|e| e.into_inner()) = Some("The camera stopped.".into());
                break;
            }
            let Some(sample) = sample else { continue };
            let b = sample.ConvertToContiguousBuffer()?;
            let (mut p, mut len) = (std::ptr::null_mut(), 0u32);
            b.Lock(&mut p, None, Some(&mut len))?;
            let row = stride.unsigned_abs() as usize;
            if len as usize >= row * h && row >= w * 4 {
                let d = std::slice::from_raw_parts(p, len as usize);
                let mut buf = Vec::with_capacity(w * h * 4);
                for y in 0..h {
                    let y = if stride < 0 { h - 1 - y } else { y };
                    buf.extend_from_slice(&d[y * row..y * row + w * 4]);
                }
                buf.chunks_exact_mut(4).for_each(|q| q[3] = 255);
                *feed.frame.lock().unwrap_or_else(|e| e.into_inner()) = Some(Px { w: w as u32, h: h as u32, buf });
                if !feed.posted.swap(true, Ordering::Relaxed) {
                    let _ = PostMessageW(Some(HWND(hwnd as _)), WM_FRAME, WPARAM(0), LPARAM(0));
                }
            }
            b.Unlock()?;
        }
        drop(rd);
        let _ = src.Shutdown();
        let _ = act.ShutdownObject();
        let _ = src.cast::<IMFMediaSource>();
        Ok(())
    }
}

impl Camera {
    fn start(&mut self) {
        self.stop();
        if std::env::var("RUSTED_DRY").is_ok() {
            *self.feed.error.lock().unwrap_or_else(|e| e.into_inner()) = Some("Test mode: the camera stays off.".into());
            return;
        }
        let feed = Arc::new(Feed::default());
        self.feed = feed.clone();
        let (i, h) = (self.index, self.hwnd.0 as isize);
        self.worker = Some(std::thread::spawn(move || unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
            if let Err(e) = stream(&feed, i, h) {
                let t = if e.code() == E_ACCESSDENIED { "Windows does not allow access to the camera. Check Settings > Privacy > Camera.".to_string() } else { format!("The camera could not be opened. {}", e.message()) };
                *feed.error.lock().unwrap_or_else(|e| e.into_inner()) = Some(t);
            }
            let _ = PostMessageW(Some(HWND(h as _)), WM_FRAME, WPARAM(0), LPARAM(0));
        }));
    }

    fn stop(&mut self) {
        self.feed.stop.store(true, Ordering::Relaxed);
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
        self.now = None;
    }

    fn shoot(&mut self) {
        let Some(p) = &self.now else { return };
        let mut buf = p.buf.clone();
        if self.mirror {
            for row in buf.chunks_exact_mut(p.w as usize * 4) {
                let n = p.w as usize;
                for x in 0..n / 2 {
                    for c in 0..4 {
                        row.swap(x * 4 + c, (n - 1 - x) * 4 + c);
                    }
                }
            }
        }
        let f = crate::shot::pictures("Camera Roll").join(format!("Photo {}.jpg", crate::shot::stamp()));
        self.note = match crate::foto::save(&f, p.w, p.h, &buf) {
            Ok(()) => format!("Saved as {}", f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()),
            Err(e) => format!("The photo could not be saved. {e}"),
        };
        self.flash = Some(Instant::now());
        ctx::animate();
    }
}

impl App for Camera {
    fn render(&mut self, s: &mut Surface, w: f32, h: f32) {
        self.kit.hits.clear();
        s.raw = true;
        s.rrect(0.0, 0.0, w, h, 0.0, (0.0, 0.0, 0.0, 1.0));
        let white = (1.0, 1.0, 1.0, 1.0);
        if let Some(p) = &self.now {
            if std::mem::take(&mut self.fresh) {
                s.forget("frame");
            }
            let z = (w / p.w as f32).min(h / p.h as f32);
            let (iw, ih) = (p.w as f32 * z, p.h as f32 * z);
            s.fast = true;
            if self.mirror {
                s.flip(w, appkit::top_px(self.hwnd) as f32 / appkit::k());
            }
            s.image("frame", p, (w - iw) / 2.0, (h - ih) / 2.0, iw, ih);
            if self.mirror {
                s.shift(0.0, appkit::top_px(self.hwnd) as f32 / appkit::k());
            }
            s.fast = false;
        } else {
            let e = self.feed.error.lock().unwrap_or_else(|e| e.into_inner()).clone();
            s.glyph('\u{E722}', 0.0, h / 2.0 - 90.0, w, 70.0, 48.0, (1.0, 1.0, 1.0, 0.35));
            s.text(e.as_deref().unwrap_or("Starting the camera\u{2026}"), 20.0, h / 2.0 - 10.0, w - 40.0, 26.0, 14.0, 500, (1.0, 1.0, 1.0, 0.8), Align::C);
        }
        // controls
        let (cx, cy) = (w / 2.0, h - 58.0);
        let r = 30.0 + 2.0 * self.kit.fade(H_SHOOT);
        s.circle(cx, cy, r + 4.0, (0.0, 0.0, 0.0, 0.35));
        s.rrect_line(cx - r, cy - r, r * 2.0, r * 2.0, r, white, 3.0);
        s.circle(cx, cy, r - 6.0, if self.now.is_some() { white } else { (1.0, 1.0, 1.0, 0.3) });
        self.kit.hits.add(H_SHOOT, cx - r, cy - r, r * 2.0, r * 2.0);
        for (id, x, g, on) in [(H_FOLDER, cx - 130.0, '\u{E8B9}', true), (H_MIRROR, cx + 90.0, '\u{E7AD}', true), (H_SWITCH, cx + 140.0, '\u{E89E}', self.feed.cameras.load(Ordering::Relaxed) > 1)] {
            if !on {
                continue;
            }
            s.circle(x + 20.0, cy, 20.0, (0.0, 0.0, 0.0, 0.45));
            if self.kit.hover == Some(id) || (id == H_MIRROR && self.mirror) {
                s.circle(x + 20.0, cy, 20.0, (1.0, 1.0, 1.0, 0.2));
            }
            s.glyph(g, x, cy - 20.0, 40.0, 40.0, 15.0, white);
            self.kit.hits.add(id, x, cy - 20.0, 40.0, 40.0);
        }
        if let Some(t) = self.flash.map(|f| f.elapsed().as_secs_f32()) {
            if t < 0.25 {
                s.rrect(0.0, 0.0, w, h, 0.0, (1.0, 1.0, 1.0, 0.8 * (1.0 - t / 0.25)));
            }
            let a = (3.0 - t).clamp(0.0, 1.0);
            let tw = s.measure(&self.note, 13.0, 600) + 28.0;
            s.rrect((w - tw) / 2.0, 16.0, tw, 32.0, 16.0, (0.0, 0.0, 0.0, 0.6 * a));
            s.text(&self.note, (w - tw) / 2.0, 16.0, tw, 32.0, 13.0, 600, (1.0, 1.0, 1.0, a), Align::C);
        }
        s.raw = false;
    }

    fn tick(&mut self) -> bool {
        if self.flash.map(|f| f.elapsed().as_secs_f32() > 3.0).unwrap_or(false) {
            self.flash = None;
        }
        self.kit.tick() || self.flash.is_some()
    }

    fn close(&mut self) -> bool {
        self.stop();
        true
    }

    fn handle(&mut self, hwnd: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        if let Some(r) = self.kit.common(hwnd, m, wp, lp) {
            return Some(r);
        }
        match m {
            WM_FRAME => {
                self.feed.posted.store(false, Ordering::Relaxed);
                if let Some(f) = self.feed.frame.lock().unwrap_or_else(|e| e.into_inner()).take() {
                    self.now = Some(Arc::new(f));
                    self.fresh = true;
                }
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                match self.kit.clicked(lp) {
                    Some(H_SHOOT) => self.shoot(),
                    Some(H_MIRROR) => self.mirror = !self.mirror,
                    Some(H_SWITCH) => {
                        self.index += 1;
                        self.start();
                    }
                    Some(H_FOLDER) => ctx::open_args("rusted:files", &crate::shot::pictures("Camera Roll").to_string_lossy()),
                    _ => {}
                }
                appkit::redraw(hwnd);
                Some(LRESULT(0))
            }
            WM_KEYDOWN if matches!(VIRTUAL_KEY(wp.0 as u16), VK_SPACE | VK_RETURN) => {
                self.shoot();
                Some(LRESULT(0))
            }
            _ => None,
        }
    }
}

pub fn main() {
    appkit::run(Spec { kind: Kind::Camera, title: "Camera".into(), w: 900.0, h: 600.0, min: (480.0, 360.0), resizable: true }, |hwnd| {
        let mut c = Camera { hwnd, kit: Kit::default(), feed: Arc::new(Feed::default()), worker: None, index: 0, now: None, fresh: false, mirror: true, flash: None, note: String::new() };
        c.start();
        Box::new(c)
    });
}
