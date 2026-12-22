//! Mouse pointers drawn by Rusted: every shape is a small distance field, so it is sharp at any size.
//! They replace the Windows pointers only while Rusted runs; nothing is written to the registry and
//! the pointers chosen in Windows come back when Rusted closes. Also: shake the mouse to find the pointer.
use crate::cfg;
use crate::ctx;
use crate::gfx::{rgb, Color, Px};
use std::cell::RefCell;
use std::time::Instant;
use windows::core::HSTRING;
use windows::Win32::Foundation::*;
use windows::Win32::UI::Input::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Setting value, name
pub const STYLES: &[(&str, &str)] = &[
    ("windows", "Windows"),
    ("mac", "macOS"),
    ("mac_light", "macOS White"),
    ("accent", "Accent"),
    ("round", "Rounded"),
    ("graphite", "Graphite"),
    ("glass", "Glass"),
    ("candy", "Candy"),
    ("sunset", "Sunset"),
    ("neon", "Neon"),
    ("gold", "Gold"),
    ("pixel", "Pixel"),
    ("dot", "Dot"),
    ("custom", "Custom"),
];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Shape {
    Arrow,
    Hand,
    Beam,
    Wait,
    Busy,
    Cross,
    Ns,
    We,
    Nwse,
    Nesw,
    All,
    No,
    Help,
    Up,
}

/// Every shape with its Windows number
const ALL: [(Shape, u32); 14] = [
    (Shape::Arrow, 32512),
    (Shape::Beam, 32513),
    (Shape::Wait, 32514),
    (Shape::Cross, 32515),
    (Shape::Up, 32516),
    (Shape::Nwse, 32642),
    (Shape::Nesw, 32643),
    (Shape::We, 32644),
    (Shape::Ns, 32645),
    (Shape::All, 32646),
    (Shape::No, 32648),
    (Shape::Hand, 32649),
    (Shape::Busy, 32650),
    (Shape::Help, 32651),
];

type P = (f32, f32);

enum Prim {
    Poly(Vec<P>),
    Cap(P, P, f32),
    Ring(P, f32, f32),
}

fn seg(p: P, a: P, b: P) -> f32 {
    let (px, py, bx, by) = (p.0 - a.0, p.1 - a.1, b.0 - a.0, b.1 - a.1);
    let t = ((px * bx + py * by) / (bx * bx + by * by).max(1e-6)).clamp(0.0, 1.0);
    (px - bx * t).hypot(py - by * t)
}

/// Signed distance: negative inside
fn dist(prim: &Prim, p: P) -> f32 {
    match prim {
        Prim::Cap(a, b, r) => seg(p, *a, *b) - r,
        Prim::Ring(c, r, w) => ((p.0 - c.0).hypot(p.1 - c.1) - r).abs() - w,
        Prim::Poly(v) => {
            let (mut d, mut inside) = (f32::MAX, false);
            for i in 0..v.len() {
                let (a, b) = (v[i], v[(i + 1) % v.len()]);
                d = d.min(seg(p, a, b));
                if (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0 {
                    inside = !inside;
                }
            }
            if inside { -d } else { d }
        }
    }
}

struct Look {
    top: Color,
    bottom: Color,
    line: Color,
    /// outline width and corner rounding, on the 32 x 32 grid
    lw: f32,
    round: f32,
    glow: Option<Color>,
    /// size of one square of the pixel style (0 = smooth)
    grid: f32,
    dot: bool,
}

fn look(style: &str) -> Look {
    let white = rgb(0xffffff);
    let base = Look { top: rgb(0x000000), bottom: rgb(0x000000), line: white, lw: 1.3, round: 0.35, glow: None, grid: 0.0, dot: false };
    let two = |a: u32, b: u32| Look { top: rgb(a), bottom: rgb(b), line: white, lw: 1.5, round: 0.8, glow: None, grid: 0.0, dot: false };
    match style {
        "mac_light" => Look { top: white, bottom: white, line: rgb(0x000000), ..base },
        "accent" => {
            let a = crate::gfx::accent();
            Look { top: (a.0 * 0.8 + 0.2, a.1 * 0.8 + 0.2, a.2 * 0.8 + 0.2, 1.0), bottom: a, lw: 1.5, round: 0.8, ..base }
        }
        "round" => Look { top: rgb(0x1b1b1f), bottom: rgb(0x1b1b1f), lw: 1.8, round: 2.0, ..base },
        "graphite" => two(0x8c8c94, 0x3d3d44),
        "glass" => Look { top: (1.0, 1.0, 1.0, 0.62), bottom: (0.82, 0.9, 1.0, 0.34), line: (1.0, 1.0, 1.0, 0.95), lw: 1.1, round: 1.4, glow: Some((0.0, 0.05, 0.15, 0.55)), ..base },
        "candy" => Look { round: 1.8, lw: 1.7, ..two(0xff8fc7, 0xff3d8b) },
        "sunset" => two(0xffc24b, 0xf0386b),
        "neon" => Look { top: rgb(0x0b1020), bottom: rgb(0x0b1020), line: rgb(0x2bf5e2), lw: 1.3, glow: Some((0.17, 0.96, 0.89, 0.75)), ..base },
        "gold" => Look { line: rgb(0x4a3204), ..two(0xffe9a3, 0xc98a12) },
        "pixel" => Look { top: white, bottom: white, line: rgb(0x000000), lw: 1.6, round: 0.0, grid: 1.6, ..base },
        "dot" => Look { top: rgb(0x111114), bottom: rgb(0x111114), lw: 1.7, dot: true, ..base },
        "custom" => {
            let (f, l) = (rgb(cfg::hex("pointer_fill")), rgb(cfg::hex("pointer_line")));
            Look { top: f, bottom: f, line: l, lw: 1.5, round: 0.8, ..base }
        }
        "windows" => Look { top: white, bottom: white, line: rgb(0x000000), lw: 1.0, round: 0.0, ..base },
        _ => base,
    }
}

const ARROW: [P; 7] = [(5.0, 3.0), (5.0, 22.2), (9.5, 18.2), (12.6, 25.4), (16.0, 24.0), (12.9, 16.9), (18.9, 16.6)];

/// A double arrow through the middle at an angle (0 = left-right)
fn double(deg: f32, v: &mut Vec<Prim>) {
    let (sn, cs) = deg.to_radians().sin_cos();
    let r = |x: f32, y: f32| (16.0 + x * cs - y * sn, 16.0 + x * sn + y * cs);
    v.push(Prim::Cap(r(-6.0, 0.0), r(6.0, 0.0), 1.1));
    for k in [-1.0, 1.0] {
        v.push(Prim::Poly(vec![r(11.0 * k, 0.0), r(5.6 * k, 4.6), r(5.6 * k, -4.6)]));
    }
}

/// Filled parts, thin lines on top in the outline color, and the hot spot
fn parts(shape: Shape, l: &Look) -> (Vec<Prim>, Vec<Prim>, P) {
    let (mut v, mut ink) = (Vec::new(), Vec::new());
    let mid = (16.0, 16.0);
    if l.dot && matches!(shape, Shape::Arrow | Shape::Busy) {
        return (vec![Prim::Cap(mid, mid, 5.0)], ink, mid);
    }
    let hot = match shape {
        Shape::Arrow | Shape::Busy => {
            v.push(Prim::Poly(ARROW.to_vec()));
            (5.0, 3.0)
        }
        Shape::Help => {
            v.push(Prim::Poly(ARROW.to_vec()));
            let q: Vec<P> = (0..9).map(|i| {
                let a = (180.0 + i as f32 * 33.0f32).to_radians();
                (24.0 + a.cos() * 3.1, 8.6 + a.sin() * 3.1)
            }).collect();
            v.extend(q.windows(2).map(|w| Prim::Cap(w[0], w[1], 0.95)));
            v.push(Prim::Cap(q[8], (24.0, 14.2), 0.95));
            v.push(Prim::Cap((24.0, 17.6), (24.0, 17.6), 1.25));
            (5.0, 3.0)
        }
        Shape::Hand => {
            for (x, top) in [(12.4, 5.6), (16.2, 12.0), (19.8, 12.8), (23.2, 14.6)] {
                v.push(Prim::Cap((x, top), (x, 20.0), 1.95));
            }
            v.push(Prim::Cap((7.6, 15.6), (12.4, 21.6), 2.0));
            v.push(Prim::Poly(vec![(10.4, 18.0), (25.1, 16.0), (25.1, 21.0), (22.4, 27.4), (13.6, 27.4), (10.2, 22.0)]));
            for x in [14.3, 18.0, 21.5] {
                ink.push(Prim::Cap((x, 15.2), (x, 19.4), 0.38));
            }
            (12.4, 4.0)
        }
        Shape::Beam => {
            v.push(Prim::Cap((16.0, 7.0), (16.0, 25.0), 0.75));
            for (y, e) in [(7.0, 5.0), (25.0, 27.0)] {
                v.push(Prim::Cap((16.0, y), (12.8, e), 0.75));
                v.push(Prim::Cap((16.0, y), (19.2, e), 0.75));
            }
            v.push(Prim::Cap((14.2, 16.0), (17.8, 16.0), 0.6));
            mid
        }
        Shape::Cross => {
            v.push(Prim::Cap((16.0, 6.0), (16.0, 26.0), 0.8));
            v.push(Prim::Cap((6.0, 16.0), (26.0, 16.0), 0.8));
            mid
        }
        Shape::We => {
            double(0.0, &mut v);
            mid
        }
        Shape::Ns => {
            double(90.0, &mut v);
            mid
        }
        Shape::Nwse => {
            double(45.0, &mut v);
            mid
        }
        Shape::Nesw => {
            double(-45.0, &mut v);
            mid
        }
        Shape::All => {
            double(0.0, &mut v);
            double(90.0, &mut v);
            mid
        }
        Shape::No => {
            v.push(Prim::Ring(mid, 8.6, 1.5));
            v.push(Prim::Cap((10.4, 10.4), (21.6, 21.6), 1.5));
            mid
        }
        Shape::Up => {
            v.push(Prim::Poly(vec![(16.0, 4.0), (22.6, 12.2), (9.4, 12.2)]));
            v.push(Prim::Cap((16.0, 11.0), (16.0, 25.0), 1.5));
            (16.0, 4.0)
        }
        Shape::Wait => mid,
    };
    (v, ink, hot)
}

/// `src` over `dst`, both with straight alpha
fn over(dst: &mut Color, src: Color, k: f32) {
    let a = src.3 * k;
    let o = a + dst.3 * (1.0 - a);
    if o > 0.0 {
        let m = |s: f32, d: f32| (s * a + d * dst.3 * (1.0 - a)) / o;
        *dst = (m(src.0, dst.0), m(src.1, dst.1), m(src.2, dst.2), o);
    }
}

/// The spinning colored ball
fn ball(p: P, c: P, r: f32, turn: f32, px: f32, out: &mut Color) {
    let (dx, dy) = (p.0 - c.0, p.1 - c.1);
    let d = dx.hypot(dy);
    let cover = ((r - d) / px + 0.5).clamp(0.0, 1.0);
    over(out, (0.0, 0.0, 0.0, 0.3), (1.0 - (d - r).max(0.0) / 1.6).clamp(0.0, 1.0) * (d > r - 1.0) as u8 as f32);
    if cover <= 0.0 {
        return;
    }
    const HUES: [u32; 6] = [0xff4b3e, 0xff9d1c, 0xffdf2b, 0x3ccf4e, 0x2f8dff, 0xb04df0];
    // the sectors curl a little toward the edge
    let a = (dy.atan2(dx) / std::f32::consts::TAU + turn + d / r * 0.13).rem_euclid(1.0) * 6.0;
    let (i, f) = (a as usize % 6, a.fract());
    let (h0, h1) = (rgb(HUES[i]), rgb(HUES[(i + 1) % 6]));
    let t = ((f - 0.82) / 0.18).clamp(0.0, 1.0);
    let light = 1.12 - 0.34 * (d / r).powi(2) - 0.1 * dy / r;
    let mix = |a: f32, b: f32| ((a + (b - a) * t) * light).min(1.0);
    over(out, (mix(h0.0, h1.0), mix(h0.1, h1.1), mix(h0.2, h1.2), 1.0), cover);
    let hd = ((dx / (r * 0.62)).powi(2) + ((dy + r * 0.48) / (r * 0.36)).powi(2)).sqrt();
    over(out, (1.0, 1.0, 1.0, 0.42), (1.0 - hd).clamp(0.0, 1.0));
}

/// Longer side of the visible part of the Windows pointer at its normal size, on the 32 x 32 grid.
/// Measured from the pointers in C:\\Windows\\Cursors and user32.dll.
fn windows_size(shape: Shape, dot: bool) -> f32 {
    match shape {
        // as wide as the Windows arrow
        Shape::Arrow | Shape::Busy if dot => 12.0,
        Shape::Arrow | Shape::Busy => 18.0,
        Shape::Hand => 21.3,
        Shape::Beam | Shape::Nwse | Shape::Nesw => 16.7,
        Shape::Cross => 19.3,
        Shape::We | Shape::Ns | Shape::All => 23.3,
        Shape::No => 16.0,
        Shape::Up => 18.7,
        Shape::Help => 22.0,
        Shape::Wait => 20.0,
    }
}

/// Smallest distance to a group of parts
fn field(v: &[Prim], p: P) -> f32 {
    v.iter().map(|q| dist(q, p)).fold(f32::MAX, f32::min)
}

/// How much smaller than drawn a shape has to be, with its outline, to match the Windows one
fn fit(fill: &[Prim], out: f32, want: f32) -> f32 {
    const STEP: f32 = 0.4;
    let (mut lo, mut hi) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
    for y in 0..100 {
        for x in 0..100 {
            let p = (x as f32 * STEP - 4.0, y as f32 * STEP - 4.0);
            if field(fill, p) <= out {
                lo = (lo.0.min(p.0), lo.1.min(p.1));
                hi = (hi.0.max(p.0), hi.1.max(p.1));
            }
        }
    }
    ((hi.0 - lo.0).max(hi.1 - lo.1) + STEP) / want
}

/// Pixels (straight alpha, RGBA floats) and the hot spot in pixels
fn raster(shape: Shape, style: &str, n: u32, turn: f32) -> (Vec<Color>, (u32, u32)) {
    let mut l = look(style);
    let (fill, ink, hot) = parts(shape, &l);
    let px = 32.0 / n as f32;
    let want = windows_size(shape, l.dot);
    let mut z = if shape == Shape::Wait { 1.0 } else { fit(&fill, l.round + l.lw, want) };
    if l.grid > 0.0 && shape != Shape::Wait {
        // squares of whole pixels, with an outline one square wide
        l.grid = (l.grid / z / px).round().max(1.0) * px * z;
        l.lw = l.grid;
        let was = z;
        z = fit(&fill, l.round + l.lw, want);
        l.grid *= z / was;
    }
    let shadow = cfg::b("pointer_shadow") && l.glow.is_none();
    let mut out = vec![(0.0, 0.0, 0.0, 0.0); (n * n) as usize];
    for y in 0..n {
        for x in 0..n {
            let mut p = (((x as f32 + 0.5) * px - 16.0) * z + 16.0, ((y as f32 + 0.5) * px - 16.0) * z + 16.0);
            let c = &mut out[(y * n + x) as usize];
            if shape == Shape::Wait {
                ball(p, (16.0, 16.0), want / 2.0, turn, px, c);
                continue;
            }
            let mut aa = px * z;
            if l.grid > 0.0 {
                p = (((p.0 / l.grid).floor() + 0.5) * l.grid, ((p.1 / l.grid).floor() + 0.5) * l.grid);
                aa = 0.01;
            }
            let d = field(&fill, p) - l.round;
            if let Some(g) = l.glow {
                over(c, g, (1.0 - (d - l.lw * 0.5).max(0.0) / 3.4).clamp(0.0, 1.0).powi(2));
            } else if shadow {
                let sd = field(&fill, (p.0 - 0.5, p.1 - 1.3)) - l.round - l.lw;
                over(c, (0.0, 0.0, 0.0, 0.34), (1.0 - (sd + 0.6).max(0.0) / 2.4).clamp(0.0, 1.0).powi(2));
            }
            let inside = |d: f32| (0.5 - d / aa).clamp(0.0, 1.0);
            let line = inside(d - l.lw);
            let body = inside(d);
            // a see-through fill must not show the outline color behind it
            if l.top.3 < 1.0 {
                if body > 0.0 {
                    c.3 *= 1.0 - body;
                }
                over(c, l.line, (line - body).max(0.0));
            } else {
                over(c, l.line, line);
            }
            let t = ((p.1 - 3.0) / 24.0).clamp(0.0, 1.0);
            let mix = |a: f32, b: f32| a + (b - a) * t;
            over(c, (mix(l.top.0, l.bottom.0), mix(l.top.1, l.bottom.1), mix(l.top.2, l.bottom.2), mix(l.top.3, l.bottom.3)), body);
            if !ink.is_empty() {
                over(c, l.line, inside(field(&ink, p)) * 0.9);
            }
            if shape == Shape::Busy {
                ball(((x as f32 + 0.5) * px, (y as f32 + 0.5) * px), (23.4, 21.6), 4.6, turn, px, c);
            }
        }
    }
    let h = |v: f32| ((((v - 16.0) / z + 16.0) / px) as u32).min(n - 1);
    (out, (h(hot.0), h(hot.1)))
}

/// Picture of a pointer for the settings page
pub fn picture(shape: Shape, style: &str, n: u32) -> Px {
    let (px, _) = raster(shape, style, n, 0.0);
    let mut buf = Vec::with_capacity(px.len() * 4);
    for c in px {
        let b = |v: f32| (v * c.3 * 255.0).round().clamp(0.0, 255.0) as u8;
        buf.extend([b(c.2), b(c.1), b(c.0), (c.3 * 255.0).round() as u8]);
    }
    Px { w: n, h: n, buf }
}

/// One .cur file in memory
fn cur(shape: Shape, style: &str, n: u32, turn: f32) -> Vec<u8> {
    let (px, hot) = raster(shape, style, n, turn);
    let mask = (n.div_ceil(32) * 4 * n) as usize;
    let size = 40 + (n * n * 4) as usize + mask;
    let mut o = Vec::with_capacity(22 + size);
    o.extend([0u8, 0, 2, 0, 1, 0, n as u8, n as u8, 0, 0]);
    o.extend((hot.0 as u16).to_le_bytes());
    o.extend((hot.1 as u16).to_le_bytes());
    o.extend((size as u32).to_le_bytes());
    o.extend(22u32.to_le_bytes());
    for v in [40, n, n * 2, 1 | 32 << 16, 0, n * n * 4, 0, 0, 0, 0] {
        o.extend(v.to_le_bytes());
    }
    for y in (0..n).rev() {
        for c in &px[(y * n) as usize..((y + 1) * n) as usize] {
            let b = |v: f32| (v * 255.0).round().clamp(0.0, 255.0) as u8;
            o.extend([b(c.2), b(c.1), b(c.0), b(c.3)]);
        }
    }
    o.resize(22 + size, 0);
    o
}

/// Animated pointer file: one turn of the ball
fn ani(shape: Shape, style: &str, n: u32) -> Vec<u8> {
    const FRAMES: u32 = 30;
    let mut list = b"fram".to_vec();
    for f in 0..FRAMES {
        let c = cur(shape, style, n, -(f as f32) / FRAMES as f32);
        list.extend(b"icon");
        list.extend((c.len() as u32).to_le_bytes());
        list.extend(&c);
        if c.len() % 2 == 1 {
            list.push(0);
        }
    }
    let mut body = b"ACONanih".to_vec();
    for v in [36u32, 36, FRAMES, FRAMES, 0, 0, 0, 0, 2, 1] {
        body.extend(v.to_le_bytes());
    }
    body.extend(b"LIST");
    body.extend((list.len() as u32).to_le_bytes());
    body.extend(list);
    let mut o = b"RIFF".to_vec();
    o.extend((body.len() as u32).to_le_bytes());
    o.extend(body);
    o
}

fn load(name: &str, data: &[u8], n: u32) -> Option<HCURSOR> {
    let dir = cfg::dir().join("pointers");
    let _ = std::fs::create_dir_all(&dir);
    let p = dir.join(name);
    std::fs::write(&p, data).ok()?;
    unsafe { LoadImageW(None, &HSTRING::from(p.as_os_str()), IMAGE_CURSOR, n as i32, n as i32, LR_LOADFROMFILE) }.ok().map(|h| HCURSOR(h.0))
}

fn px_size(z: f32) -> u32 {
    // 32 unless a larger pointer is chosen in Windows
    let base = crate::reg::dword(crate::reg::Root::Cu, "Control Panel\\Cursors", "CursorBaseSize").unwrap_or(32).clamp(32, 256) as f32;
    ((base * ctx::scale() * z).round() as u32).clamp(24, 240)
}

struct State {
    sig: String,
    /// recent mouse travel: direction changes and distance
    dir: i32,
    turns: Vec<Instant>,
    run: i32,
    big: f32,
    until: Option<Instant>,
    last: Instant,
    raw: bool,
}

thread_local! {
    static ST: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    ST.with(|s| f(s.borrow_mut().get_or_insert_with(|| State { sig: String::new(), dir: 0, turns: Vec::new(), run: 0, big: 1.0, until: None, last: Instant::now(), raw: false })))
}

static CHANGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// After a crash: the Windows pointers must not stay replaced
pub fn rescue() {
    if CHANGED.load(std::sync::atomic::Ordering::Relaxed) {
        give_back();
    }
}

/// The pointers chosen in Windows
fn give_back() {
    CHANGED.store(false, std::sync::atomic::Ordering::Relaxed);
    unsafe {
        let _ = SystemParametersInfoW(SPI_SETCURSORS, 0, None, Default::default());
    }
}

/// Use the chosen pointers (called when settings change). `force`: Windows loaded its own again.
pub fn apply(force: bool) {
    let style = cfg::s("pointer_style");
    let z = cfg::f("pointer_size").clamp(1.0, 4.0);
    let ours = style != "windows";
    let sig = if ours { format!("{style}|{}|{}|{}|{}|{}|{}", px_size(z), cfg::s("pointer_fill"), cfg::s("pointer_line"), cfg::s("accent"), cfg::b("pointer_shadow"), ctx::scale()) } else { String::new() };
    let old = state(|s| std::mem::replace(&mut s.sig, sig.clone()));
    if old != sig || (force && ours) {
        if ours {
            CHANGED.store(true, std::sync::atomic::Ordering::Relaxed);
            let n = px_size(z);
            for (shape, id) in ALL {
                let moving = matches!(shape, Shape::Wait | Shape::Busy);
                let (name, data) = if moving { (format!("{id}.ani"), ani(shape, &style, n)) } else { (format!("{id}.cur"), cur(shape, &style, n, 0.0)) };
                if let Some(c) = load(&name, &data, n) {
                    unsafe {
                        let _ = SetSystemCursor(c, SYSTEM_CURSOR_ID(id));
                    }
                }
            }
        } else {
            give_back();
        }
    }
    listen(cfg::anim("pointer_shake") || crate::genie::on());
}

pub fn release() {
    let used = state(|s| !std::mem::take(&mut s.sig).is_empty() || s.until.is_some());
    if used {
        give_back();
    }
    listen(false);
}

/// Mouse movement in the background, for the shake
fn listen(on: bool) {
    state(|s| {
        if s.raw == on {
            return;
        }
        s.raw = on;
        let d = RAWINPUTDEVICE { usUsagePage: 1, usUsage: 2, dwFlags: if on { RIDEV_INPUTSINK } else { RIDEV_REMOVE }, hwndTarget: if on { ctx::msg_hwnd() } else { HWND::default() } };
        unsafe {
            let _ = RegisterRawInputDevices(&[d], std::mem::size_of::<RAWINPUTDEVICE>() as u32);
        }
    });
}

/// WM_INPUT: quick left-right movement makes the pointer large
pub fn input(l: LPARAM) {
    let mut r = RAWINPUT::default();
    let mut n = std::mem::size_of::<RAWINPUT>() as u32;
    unsafe {
        if GetRawInputData(HRAWINPUT(l.0 as _), RID_INPUT, Some(&mut r as *mut _ as _), &mut n, std::mem::size_of::<RAWINPUTHEADER>() as u32) == u32::MAX || r.header.dwType != RIM_TYPEMOUSE.0 {
            return;
        }
        let m = r.data.mouse;
        // RI_MOUSE_LEFT_BUTTON_DOWN
        if m.Anonymous.Anonymous.usButtonFlags as u32 & 1 != 0 {
            crate::genie::pressed();
        }
        if m.usFlags.0 & 1 == 0 && cfg::anim("pointer_shake") && moved(m.lLastX) {
            ctx::animate();
        }
    }
}

fn moved(dx: i32) -> bool {
    state(|s| {
        if dx == 0 {
            return false;
        }
        if dx.signum() != s.dir {
            let now = Instant::now();
            s.turns.retain(|t| now.duration_since(*t).as_secs_f32() < 0.7);
            // only wide strokes count
            if s.run > 110 {
                s.turns.push(now);
            }
            s.dir = dx.signum();
            s.run = 0;
        }
        s.run += dx.abs();
        if s.turns.len() >= 4 {
            let start = s.until.is_none();
            s.until = Some(Instant::now() + std::time::Duration::from_millis(550));
            if start {
                s.big = 1.0;
                s.last = Instant::now();
            }
            return start;
        }
        false
    })
}

/// Grow or shrink the pointer; true while it is not back to its size
pub fn tick() -> bool {
    let Some((big, done)) = state(|s| {
        let until = s.until?;
        let dt = s.last.elapsed().as_secs_f32().min(0.05);
        s.last = Instant::now();
        let hold = Instant::now() < until;
        crate::ui::approach(&mut s.big, if hold { 4.0 } else { 1.0 }, if hold { 14.0 } else { 11.0 }, dt);
        let done = !hold && s.big < 1.06;
        if done {
            s.until = None;
            s.turns.clear();
        }
        Some((s.big, done))
    }) else {
        return false;
    };
    if done {
        let ours = state(|s| !s.sig.is_empty());
        if ours {
            apply(true);
        } else {
            give_back();
        }
        return false;
    }
    CHANGED.store(true, std::sync::atomic::Ordering::Relaxed);
    let style = cfg::s("pointer_style");
    // the size setting is only for the pointers of Rusted
    let own = if style == "windows" { 1.0 } else { cfg::f("pointer_size").clamp(1.0, 4.0) };
    let n = px_size(own * big);
    let data = cur(Shape::Arrow, &style, n, 0.0);
    for id in [32512, 32513, 32649] {
        // the picture part of the file starts with the hot spot
        let mut res = data[10..14].to_vec();
        res.extend(&data[22..]);
        unsafe {
            if let Ok(c) = CreateIconFromResourceEx(&res, false, 0x30000, n as i32, n as i32, LR_DEFAULTCOLOR) {
                let _ = SetSystemCursor(HCURSOR(c.0), SYSTEM_CURSOR_ID(id));
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pointer_has_a_picture_and_loads() {
        for (style, _) in STYLES {
            for (shape, _) in ALL {
                let (px, hot) = raster(shape, style, 48, 0.0);
                let ink = px.iter().filter(|c| c.3 > 0.5).count();
                assert!(ink > 40, "{style} {shape:?} is empty ({ink})");
                assert!(hot.0 < 48 && hot.1 < 48);
                // nothing solid is cut off at the border
                assert!((0..48).all(|i| px[i].3 < 0.6 && px[47 * 48 + i].3 < 0.6 && px[i * 48].3 < 0.6 && px[i * 48 + 47].3 < 0.6), "{style} {shape:?} touches the border");
            }
        }
    }

    #[test]
    fn normal_size_is_the_windows_size() {
        for (style, _) in STYLES {
            for (shape, _) in ALL.iter().filter(|a| a.0 != Shape::Busy) {
                for n in [32u32, 48, 64] {
                    let l = look(style);
                    let (px, _) = raster(*shape, style, n, 0.0);
                    // the shadow and the glow do not count
                    let on = |x: u32, y: u32| px[(y * n + x) as usize].3 > if l.glow.is_some() { 0.8 } else { 0.5 };
                    let xs: Vec<u32> = (0..n).filter(|x| (0..n).any(|y| on(*x, y))).collect();
                    let ys: Vec<u32> = (0..n).filter(|y| (0..n).any(|x| on(x, *y))).collect();
                    let side = (xs[xs.len() - 1] - xs[0] + 1).max(ys[ys.len() - 1] - ys[0] + 1) as f32;
                    let want = windows_size(*shape, l.dot) * n as f32 / 32.0;
                    let slack = if l.grid > 0.0 || l.glow.is_some() { 4.5 } else { 2.0 };
                    assert!((side - want).abs() <= slack * n as f32 / 48.0 + 0.5, "{style} {shape:?} {n}: {side} instead of {want}");
                }
            }
        }
    }

    #[test]
    fn shaking_is_told_apart_from_moving() {
        assert!(!(0..400).any(|_| moved(9)));
        assert!((0..12).any(|i| (0..20).any(|_| moved(if i % 2 == 0 { 12 } else { -12 }))));
    }
}
