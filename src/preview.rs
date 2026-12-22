//! Pictures for Rusted Settings: a small live desktop at the top of a page, drawn from the current
//! settings, and the little pictures used to pick a theme, a style or a position.
use crate::gfx::{self, accent, alpha, rgb, Align, Color, Px, Surface, ACCENT, DIM, FG};
use crate::icons::{self, Kind};
use crate::{appkit, bar, cfg, ctx, desktop, dock, sys};
use std::sync::{Arc, Mutex};

pub const HEIGHT: f32 = 196.0;

/// (what the picture on screen was made for, the picture)
static PAPER: Mutex<(String, Option<Arc<Px>>)> = Mutex::new((String::new(), None));
const KEY: &str = "preview-paper";

/// Does this page show a desktop?
pub fn has(page: &str) -> bool {
    matches!(page, "Appearance" | "Menu Bar" | "Dock" | "Search" | "Desktop" | "Pointer")
}

/// The desktop background in a box; it is prepared on another thread. `whole` keeps the shape of the screen.
fn paper(s: &mut Surface, x: f32, y: f32, w: f32, h: f32, whole: bool) {
    let k = appkit::k();
    let (pw, ph) = ((w * k).round().max(1.0) as u32, (h * k).round().max(1.0) as u32);
    let want = format!("{pw}x{ph}{whole}|{}|{}|{}|{}|{}", desktop::picture(), cfg::s("desktop_source"), cfg::s("desktop_fit"), cfg::s("desktop_color"), cfg::s("accent"));
    let mut p = PAPER.lock().unwrap_or_else(|e| e.into_inner());
    if p.0 != want {
        p.0 = want.clone();
        s.forget(KEY);
        std::thread::spawn(move || {
            unsafe {
                let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
            }
            let (mon, _) = ctx::screen();
            let (sw, sh) = if whole { ((mon.right - mon.left) as u32, (mon.bottom - mon.top) as u32) } else { (pw, ph) };
            let buf = shrink(&desktop::background(sw, sh), sw as usize, sh as usize, pw as usize, ph as usize);
            let mut p = PAPER.lock().unwrap_or_else(|e| e.into_inner());
            if p.0 == want {
                p.1 = Some(Arc::new(Px { w: pw, h: ph, buf }));
                drop(p);
                READY.store(true, std::sync::atomic::Ordering::Relaxed);
                ctx::post(ctx::msg_hwnd(), ctx::WM_ICON);
            }
        });
    }
    // the earlier picture stays until the new one is ready
    if READY.swap(false, std::sync::atomic::Ordering::Relaxed) {
        s.forget(KEY);
    }
    match &p.1 {
        Some(px) => s.image(KEY, px, x, y, w, h),
        None => {
            s.raw = true;
            s.rrect(x, y, w, h, 0.0, rgb(0x27303f));
            s.raw = false;
        }
    }
}
static READY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Average of the covered pixels
fn shrink(src: &[u8], sw: usize, sh: usize, w: usize, h: usize) -> Vec<u8> {
    if (sw, sh) == (w, h) {
        return src.to_vec();
    }
    let mut out = vec![255u8; w * h * 4];
    for y in 0..h {
        let (y0, y1) = (y * sh / h, ((y + 1) * sh / h).clamp(y * sh / h + 1, sh.max(1)));
        for x in 0..w {
            let (x0, x1) = (x * sw / w, ((x + 1) * sw / w).max(x * sw / w + 1));
            let mut sum = [0u32; 3];
            let mut n = 0;
            for yy in y0..y1 {
                for xx in x0..x1 {
                    let i = (yy * sw + xx) * 4;
                    if let Some(c) = src.get(i..i + 3) {
                        (0..3).for_each(|j| sum[j] += c[j] as u32);
                        n += 1;
                    }
                }
            }
            (0..3).for_each(|j| out[(y * w + x) * 4 + j] = (sum[j] / n.max(1)) as u8);
        }
    }
    out
}

/// The live desktop. `bump`: show the Dock with one icon magnified.
pub fn draw(s: &mut Surface, page: &str, x: f32, y: f32, w: f32, h: f32, bump: bool) {
    match page {
        "Pointer" => pointers(s, x, y, w, h),
        "Search" | "Desktop" => {
            let (mon, _) = ctx::screen();
            let (sw, sh) = ((mon.right - mon.left) as f32 / ctx::scale(), (mon.bottom - mon.top) as f32 / ctx::scale());
            // a screen with a thin dark frame
            let mh = h - 14.0;
            let mw = (mh * sw / sh).min(w - 14.0);
            let (mx, my) = ((x + (w - mw) / 2.0).round(), y + 7.0);
            let z = mw / sw;
            s.clip(mx, my, mw, mh);
            paper(s, mx, my, mw, mh, true);
            draw_bar(s, mx, my, mw, z);
            draw_dock(s, mx, my, mw, mh, z, false, true);
            if page == "Search" {
                search(s, mx, my, mw, mh, z);
            }
            s.unclip();
            s.raw = true;
            s.rrect_line(mx - 2.0, my - 2.0, mw + 4.0, mh + 4.0, 10.0, rgb(0x08080a), 6.0);
            s.rrect_line(mx - 5.5, my - 5.5, mw + 11.0, mh + 11.0, 13.0, (0.5, 0.5, 0.52, 0.45), 1.0);
            s.raw = false;
        }
        _ => {
            s.clip(x, y, w, h);
            paper(s, x, y, w, h, false);
            match page {
                "Menu Bar" => draw_bar(s, x, y, w, 1.0),
                "Dock" => draw_dock(s, x, y, w, h, 0.85, bump, false),
                _ => {
                    draw_bar(s, x, y, w, 0.72);
                    draw_dock(s, x, y, w, h, 0.5, false, true);
                    window(s, x + w / 2.0 - 150.0, y + 34.0, 300.0, 108.0);
                }
            }
            s.unclip();
            // round corners: the page color around the picture
            let bg = gfx::themed(appkit::BG);
            s.raw = true;
            let o = s.opacity;
            s.opacity = 1.0;
            s.rrect_line(x - 3.0, y - 3.0, w + 6.0, h + 6.0, 17.0, bg, 6.0);
            s.opacity = o;
            s.raw = false;
        }
    }
}

/// A small Rusted window in the current theme, font, accent and corner style
fn window(s: &mut Surface, x: f32, y: f32, w: f32, h: f32) {
    s.shadow(x, y, w, h, 11.0, 14.0, 0.5);
    s.rrect(x, y, w, h, 11.0, appkit::BG);
    s.rrect(x, y, 84.0, h, 11.0, appkit::SIDEBAR);
    s.rrect_line(x + 0.5, y + 0.5, w - 1.0, h - 1.0, 11.0, alpha(FG, 0.12), 1.0);
    s.raw = true;
    for (i, c) in [0xff5f57, 0xfebc2e, 0x28c840].iter().enumerate() {
        s.circle(x + 14.0 + i as f32 * 12.0, y + 14.0, 3.8, rgb(*c));
    }
    s.raw = false;
    s.rrect(x + 8.0, y + 30.0, 68.0, 20.0, 6.0, alpha(FG, 0.13));
    s.text("Home", x + 16.0, y + 30.0, 56.0, 20.0, 11.0, 600, FG, Align::L);
    s.text("Desktop", x + 16.0, y + 54.0, 56.0, 20.0, 11.0, 400, DIM, Align::L);
    s.text("Downloads", x + 16.0, y + 76.0, 64.0, 20.0, 11.0, 400, DIM, Align::L);
    s.text("Documents", x + 98.0, y + 10.0, 130.0, 24.0, 15.0, 700, FG, Align::L);
    s.text("12 items", x + 98.0, y + 34.0, 130.0, 18.0, 11.5, 400, DIM, Align::L);
    appkit::toggle(s, x + w - 54.0, y + 16.0, 1.0, true);
    s.rrect(x + 98.0, y + 68.0, 82.0, 26.0, 7.0, ACCENT);
    s.text("Open", x + 98.0, y + 68.0, 82.0, 26.0, 12.0, 600, gfx::on_accent(), Align::C);
    s.rrect(x + 188.0, y + 68.0, 98.0, 26.0, 7.0, alpha(FG, 0.10));
    s.text("Cancel", x + 188.0, y + 68.0, 98.0, 26.0, 12.0, 500, FG, Align::C);
}

/// The menu bar as configured, at zoom `z`
fn draw_bar(s: &mut Surface, x: f32, y: f32, w: f32, z: f32) {
    if !cfg::b("bar_show") {
        return;
    }
    let h = bar::height() * z;
    let floating = cfg::b("bar_floating");
    let m = if floating { 6.0 * z } else { 0.0 };
    let (x, y, w) = (x + m, y + m, w - m * 2.0);
    let r = if floating { 10.0 * z } else { 0.0 };
    let op = cfg::f("bar_opacity").clamp(0.0, 1.0);
    let style = cfg::s("bar_style");
    let a = accent();
    match style.as_str() {
        "accent" => s.rrect(x, y, w, h, r, (a.0 * 0.55, a.1 * 0.55, a.2 * 0.55, op)),
        "gradient" => s.grad(x, y, w, h, r, (a.0 * 0.4, a.1 * 0.4, a.2 * 0.4, op), (0.0, 0.0, 0.0, op)),
        _ => s.rrect(x, y, w, h, r, (0.0, 0.0, 0.0, op)),
    }
    // too small for text: only the bar itself
    if z < 0.5 {
        return;
    }
    s.raw = style == "accent" || style == "gradient";
    let raw = s.raw;
    let u = h / 30.0;
    let fs = (h * 0.43).clamp(9.0, 16.0);
    if cfg::b("bar_app_icon") {
        let size = (h * 0.5).round();
        icons::draw(s, Kind::Files, x + 25.0 * z - size / 2.0, y + (h - size) / 2.0, size);
    } else {
        bar::logo(s, x + 25.0 * z, y + h / 2.0, u);
    }
    s.raw = raw;
    s.text("Files", x + 48.0 * z, y, 120.0, h, fs, if cfg::b("bar_app_bold") { 700 } else { 500 }, FG, Align::L);
    let clock = sys::clock();
    let cw = s.measure(&clock, fs, 500);
    let mut r = x + w - 14.0 * z - cw;
    s.text(&clock, r, y, cw + 4.0, h, fs, 500, FG, Align::L);
    r -= 10.0 * z;
    if cfg::b("bar_show_control") {
        r -= 30.0 * z;
        let (cx, cy) = (r + 15.0 * z, y + h / 2.0);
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
    }
    if cfg::b("bar_show_battery") {
        let label = if cfg::b("bar_battery_pct") { "80%" } else { "" };
        let tw = if label.is_empty() { 0.0 } else { s.measure(label, fs - 1.0, 500) + 6.0 };
        r -= tw + 34.0;
        s.text(label, r, y, tw + 4.0, h, fs - 1.0, 500, FG, Align::L);
        bar::battery(s, r + tw, y + h / 2.0, 80, false);
    }
    for (key, g) in [("bar_show_volume", '\u{E995}'), ("bar_show_net", '\u{E701}'), ("bar_show_bell", '\u{EA8F}'), ("bar_show_search", '\u{E721}')] {
        if cfg::b(key) {
            r -= 32.0 * z;
            s.glyph(g, r, y, 30.0 * z, h, fs + 1.0, FG);
        }
    }
    s.raw = false;
}

/// The Dock as configured, with the real pinned apps, at zoom `z`
fn draw_dock(s: &mut Surface, x: f32, y: f32, w: f32, h: f32, z: f32, bump: bool, page_bar: bool) {
    if !cfg::b("dock_show") {
        return;
    }
    let size = cfg::f("dock_size").clamp(24.0, 128.0) * z;
    // a Dock at the side starts below the menu bar
    let cut = if page_bar && cfg::b("bar_show") && cfg::s("dock_position") != "bottom" { bar::height() * z * 1.44 + bar::inset() } else { 0.0 };
    let (y, h) = (y + cut, h - cut);
    let gap = cfg::f("dock_spacing").clamp(0.0, 24.0) * z;
    let margin = cfg::f("dock_margin").clamp(0.0, 40.0) * z;
    let pad = (cfg::f("dock_size").clamp(24.0, 128.0) * 0.18).round() * z;
    let side = cfg::s("dock_position");
    let vertical = side != "bottom";
    let style = cfg::s("dock_style");
    let light = style == "light";
    let mut list: Vec<(String, String)> = Vec::new();
    if cfg::b("dock_launchpad") {
        list.push(("start".into(), String::new()));
    }
    list.extend(dock::load_pins().unwrap_or_default().into_iter().map(|(id, n)| (dock::launch_of(&id), n)));
    // as many as fit
    let room = (if vertical { h } else { w }) - pad * 2.0 - 16.0 * z - if bump { 60.0 * z } else { 0.0 };
    list.truncate(((room / (size + gap)) as usize).max(1));
    let big = (cfg::f("dock_mag_size").clamp(cfg::f("dock_size"), 160.0) * z).max(size);
    let mid = list.len() / 2;
    let sizes: Vec<f32> = (0..list.len())
        .map(|i| {
            let d = i.abs_diff(mid) as f32;
            if bump { size + (big - size) * (1.0 - d / 3.0).max(0.0).powf(1.4) } else { size }
        })
        .collect();
    let len = sizes.iter().sum::<f32>() + gap * (list.len() as f32 - 1.0) + pad * 2.0;
    let t = size + pad * 2.0;
    let (bx, by, bw, bh) = match side.as_str() {
        "left" => (x + margin, y + (h - len) / 2.0, t, len),
        "right" => (x + w - margin - t, y + (h - len) / 2.0, t, len),
        _ => (x + (w - len) / 2.0, y + h - margin - t, len, t),
    };
    let r = (cfg::f("dock_radius").clamp(0.0, 40.0) * z).min(t / 2.0);
    dock::body(s, &style, bx, by, bw, bh, r, cfg::f("dock_opacity").clamp(0.0, 1.0), cfg::b("dock_border"));
    let mark = if cfg::b("dock_indicators") { cfg::s("dock_indicator") } else { "none".into() };
    let mut u = pad;
    for (i, (launch, name)) in list.iter().enumerate() {
        let sz = sizes[i];
        let (ix, iy) = match side.as_str() {
            "left" => (bx + pad, by + u),
            "right" => (bx + bw - pad - sz, by + u),
            _ => (bx + u, by + bh - pad - sz),
        };
        icon(s, launch, name, ix, iy, sz, light);
        // the first two apps count as open
        let first = cfg::b("dock_launchpad") as usize;
        if (i == first || i == first + 1) && mark != "none" && z >= 0.5 {
            let on = i == first;
            let c: Color = if light { (0.1, 0.1, 0.1, if on { 1.0 } else { 0.55 }) } else { (1.0, 1.0, 1.0, if on { 1.0 } else { 0.55 }) };
            let (cx, cy) = match side.as_str() {
                "left" => (bx + 4.0 * z, iy + sz / 2.0),
                "right" => (bx + bw - 4.0 * z, iy + sz / 2.0),
                _ => (ix + sz / 2.0, by + bh - 4.0 * z),
            };
            s.raw = true;
            match mark.as_str() {
                "line" => {
                    let l = sz * if on { 0.42 } else { 0.2 };
                    let (lw, lh) = if vertical { (3.0 * z, l) } else { (l, 3.0 * z) };
                    s.rrect(cx - lw / 2.0, cy - lh / 2.0, lw, lh, 1.5 * z, if on { accent() } else { c });
                }
                "corner" => {
                    let px = if side == "right" { ix + sz * 0.12 } else { ix + sz * 0.88 };
                    s.circle(px, iy + sz * 0.88, sz * 0.09, (0.0, 0.0, 0.0, 0.5));
                    s.circle(px, iy + sz * 0.88, sz * 0.065, if on { accent() } else { (0.85, 0.85, 0.88, 1.0) });
                }
                _ => s.circle(cx, cy, 2.2 * z, c),
            }
            s.raw = false;
        }
        u += sz + gap;
    }
}

fn icon(s: &mut Surface, launch: &str, name: &str, x: f32, y: f32, size: f32, light: bool) {
    if launch == "start" {
        if cfg::s("dock_start_look") == "grid" {
            dock::launchpad_icon(s, x, y, size);
        } else {
            dock::start_icon(s, x, y, size);
        }
        s.raw = false;
        return;
    }
    if let Some(k) = Kind::from_launch(launch) {
        icons::draw(s, k, x, y, size);
        return;
    }
    let plated = cfg::b("dock_uniform");
    if plated {
        let (plate, line) = dock::plate(light);
        let m = size * 0.04;
        s.raw = true;
        s.rrect(x + m, y + m, size - m * 2.0, size - m * 2.0, size * 0.24, plate);
        if cfg::b("dock_outline") {
            s.rrect_line(x + m + 0.5, y + m + 0.5, size - m * 2.0 - 1.0, size - m * 2.0 - 1.0, size * 0.24, line, 1.0);
        }
        s.raw = false;
    }
    let inner = if plated { size * 0.64 } else { size };
    let (jx, jy) = (x + (size - inner) / 2.0, y + (size - inner) / 2.0);
    let key = format!("p|{launch}");
    match ctx::icon(&key, launch, 64) {
        Some(px) => s.image(&key, &px, jx, jy, inner, inner),
        None => gfx::placeholder(s, name, jx, jy, inner),
    }
}

/// Search: width, position, number of results and dimming at their real proportions
fn search(s: &mut Surface, x: f32, y: f32, w: f32, h: f32, z: f32) {
    if cfg::b("launcher_dim") {
        s.raw = true;
        s.rrect(x, y, w, h, 0.0, (0.0, 0.0, 0.0, 0.45));
        s.raw = false;
    }
    let bw = (cfg::f("launcher_width") * z).min(w - 12.0);
    let rows = cfg::f("launcher_rows").round().max(1.0);
    let (field, row, foot) = (56.0 * z, 44.0 * z, 48.0 * z);
    let bh = field + rows * row + 16.0 * z + foot;
    let (bx, by) = (x + (w - bw) / 2.0, y + h * cfg::f("launcher_position"));
    s.shadow(bx, by, bw, bh, 18.0 * z, 10.0, 0.5);
    s.rrect(bx, by, bw, bh, 18.0 * z, (0.09, 0.09, 0.10, 1.0));
    s.rrect_line(bx + 0.5, by + 0.5, bw - 1.0, bh - 1.0, 18.0 * z, alpha(FG, 0.16), 1.0);
    s.circle(bx + 28.0 * z, by + field / 2.0, 7.0 * z, DIM);
    s.rrect(bx + 52.0 * z, by + field / 2.0 - 5.0 * z, bw * 0.34, 10.0 * z, 5.0 * z, alpha(FG, 0.75));
    for i in 0..rows as usize {
        let ry = by + field + 8.0 * z + i as f32 * row;
        if i == 0 {
            s.rrect(bx + 8.0 * z, ry, bw - 16.0 * z, row, 8.0 * z, ACCENT);
        }
        let run = i > 0 && i + 1 == rows as usize && cfg::b("launcher_run_row");
        let ink = if i == 0 { gfx::on_accent() } else { alpha(FG, 0.55) };
        s.rrect(bx + 20.0 * z, ry + row / 2.0 - 11.0 * z, 22.0 * z, 22.0 * z, 6.0 * z, if run { alpha(FG, 0.25) } else { ink });
        s.rrect(bx + 56.0 * z, ry + row / 2.0 - 4.5 * z, bw * [0.26, 0.34, 0.22, 0.3][i % 4], 9.0 * z, 4.5 * z, ink);
    }
}

/// A pointer as a picture, drawn once per look and size
fn pointer_px(shape: crate::pointer::Shape, style: &str, n: u32) -> (String, Arc<Px>) {
    static MADE: Mutex<Vec<(String, Arc<Px>)>> = Mutex::new(Vec::new());
    let key = format!("ptr{shape:?}|{style}|{n}|{}|{}|{}|{}", cfg::s("pointer_fill"), cfg::s("pointer_line"), cfg::s("accent"), cfg::b("pointer_shadow"));
    let mut m = MADE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(p) = m.iter().find(|p| p.0 == key) {
        return p.clone();
    }
    if m.len() > 160 {
        m.clear();
    }
    let p = (key, Arc::new(crate::pointer::picture(shape, style, n)));
    m.push(p.clone());
    p
}

fn pointer(s: &mut Surface, shape: crate::pointer::Shape, style: &str, cx: f32, cy: f32, size: f32) {
    let k = appkit::k();
    let (key, px) = pointer_px(shape, style, (size * k).round() as u32);
    let at = |v: f32| ((v - size / 2.0) * k).round() / k;
    s.image(&key, &px, at(cx), at(cy), size, size);
}

/// Every shape of the chosen pointer, half on a light and half on a dark ground
fn pointers(s: &mut Surface, x: f32, y: f32, w: f32, h: f32) {
    use crate::pointer::Shape::*;
    let style = cfg::s("pointer_style");
    s.raw = true;
    s.rrect(x, y, w, h, 14.0, rgb(0xe9ebef));
    s.clip(x + w * 4.0 / 7.0, y, w * 3.0 / 7.0, h);
    s.rrect(x, y, w, h, 14.0, rgb(0x23262d));
    s.unclip();
    let size = (32.0 * cfg::f("pointer_size").clamp(1.0, 4.0)).min(100.0);
    let cw = w / 7.0;
    for (i, sh) in [Arrow, Hand, Beam, Busy, Wait, Cross, Help, Ns, We, Nwse, Nesw, All, No, Up].iter().enumerate() {
        pointer(s, *sh, &style, x + cw * ((i % 7) as f32 + 0.5), y + h * if i < 7 { 0.28 } else { 0.72 }, size);
    }
    s.raw = false;
}

// ---------- pictures to choose from ----------

/// One choice of the setting `key`, drawn in a box with round corners
/// `play` = seconds since the pointer came over it.
#[allow(clippy::too_many_arguments)]
pub fn choice(s: &mut Surface, key: &str, val: &str, x: f32, y: f32, w: f32, h: f32, play: Option<f32>) {
    let raw = s.raw;
    s.raw = true;
    let sky = |s: &mut Surface| s.grad(x, y, w, h, 8.0, rgb(0x5b86c4), rgb(0x2b4676));
    let a = accent();
    let dots = [0x36a3f7, 0xffc021, 0xc05af2, 0x30b866];
    match key {
        "theme" => {
            sky(s);
            let look = |t: &str| match t {
                "light" => (rgb(0xf2f2f4), rgb(0xffffff), rgb(0x1c1c1e)),
                "midnight" => (rgb(0x0d0d0e), rgb(0x050506), rgb(0xf5f5f7)),
                "graphite" => (rgb(0x3f3f42), rgb(0x343436), rgb(0xf5f5f7)),
                _ => (rgb(0x252527), rgb(0x1e1e1f), rgb(0xf5f5f7)),
            };
            let (wx, wy, ww, wh) = (x + w * 0.14, y + h * 0.2, w * 0.72, h * 0.6);
            let win = |t: &str| {
                let (side, bg, ink) = look(t);
                s.rrect(wx, wy, ww, wh, 5.0, bg);
                s.rrect(wx, wy, ww * 0.3, wh, 5.0, side);
                for (i, c) in [0xff5f57, 0xfebc2e, 0x28c840].iter().enumerate() {
                    s.circle(wx + 6.0 + i as f32 * 5.0, wy + 6.0, 1.7, rgb(*c));
                }
                s.rrect(wx + ww * 0.38, wy + wh * 0.26, ww * 0.42, 4.0, 2.0, alpha(ink, 0.85));
                s.rrect(wx + ww * 0.38, wy + wh * 0.46, ww * 0.52, 3.0, 1.5, alpha(ink, 0.35));
                s.rrect(wx + ww * 0.38, wy + wh * 0.68, ww * 0.26, 6.0, 3.0, a);
            };
            if val == "system" {
                win("light");
                s.clip(wx + ww / 2.0, wy - 1.0, ww / 2.0 + 2.0, wh + 2.0);
                win2(s, wx, wy - 0.3, ww + 0.6, wh + 0.6, look("dark"), a);
                s.unclip();
            } else {
                win(val);
            }
        }
        "pointer_style" => {
            use crate::pointer::Shape;
            let (a, b) = if val == "mac_light" || val == "glass" || val == "pixel" { (0x7a8699, 0x4d5768) } else { (0xf4f5f8, 0xcdd2db) };
            s.grad(x, y, w, h, 8.0, rgb(a), rgb(b));
            if val == "windows" {
                let (q, g) = (9.0, 2.0);
                for (dx, dy) in [(-q - g, -q - g), (0.0, -q - g), (-q - g, 0.0), (0.0, 0.0)] {
                    s.rrect(x + w * 0.5 + dx + g / 2.0, y + h / 2.0 + dy + g / 2.0, q, q, 1.0, rgb(0x0a6cd6));
                }
            } else {
                pointer(s, Shape::Arrow, val, x + w * 0.33, y + h / 2.0, 62.0);
                pointer(s, Shape::Hand, val, x + w * 0.67, y + h / 2.0, 62.0);
            }
        }
        "anim_minimize" => {
            sky(s);
            s.clip(x, y, w, h);
            // the Dock with an empty place for the window
            let (dw, dh) = (w * 0.56, 12.0);
            let (dx, dy) = (x + (w - dw) / 2.0, y + h - dh - 4.0);
            s.rrect(dx, dy, dw, dh, 4.0, (0.09, 0.09, 0.11, 0.8));
            for (i, d) in dots.iter().enumerate() {
                s.circle(dx + dw * (i as f32 + 0.5) / 5.0, dy + dh / 2.0, 3.2, rgb(*d));
            }
            // forth, a rest, and back
            let p = match play {
                Some(t) => {
                    let t = (t / 0.9).rem_euclid(3.0);
                    if t < 1.0 { t } else if t < 1.4 { 1.0 } else if t < 2.4 { 2.4 - t } else { 0.0 }
                }
                None => match val {
                    "genie" => 0.6,
                    "scale" => 0.45,
                    _ => 0.0,
                },
            };
            let from = (x + w * 0.16, y + 7.0, w * 0.5, h * 0.52);
            let to = (dx + dw * 0.8 + 1.0, dy + 2.0, dw * 0.2 - 4.0, dh - 4.0);
            let ease = p * p * (3.0 - 2.0 * p);
            let part = |r: (f32, f32, f32, f32), v: f32, op: f32| {
                let c = if v < 0.18 { rgb(0xd9dce3) } else { rgb(0xffffff) };
                s.rrect(r.0, r.1, r.2, r.3, 0.0, alpha(c, op));
                if (0.34..0.42).contains(&v) || (0.56..0.62).contains(&v) {
                    s.rrect(r.0 + r.2 * 0.12, r.1, r.2 * if v < 0.5 { 0.44 } else { 0.7 }, r.3, 0.0, alpha(if v < 0.5 { a } else { rgb(0xb9bec9) }, op));
                }
            };
            const N: usize = 44;
            for i in 0..N {
                let (v0, v1) = (i as f32 / N as f32, (i + 1) as f32 / N as f32);
                let m = |a: f32, b: f32| a + (b - a) * ease;
                match val {
                    "genie" => {
                        if let Some(mut r) = crate::genie::strip(crate::genie::Side::Bottom, from, to, v0, v1, p) {
                            r.3 += 0.35;
                            part(r, v0, 1.0);
                        }
                    }
                    "scale" => {
                        let r = (m(from.0, to.0), m(from.1, to.1), m(from.2, to.2), m(from.3, to.3));
                        part((r.0, r.1 + r.3 * v0, r.2, r.3 / N as f32 + 0.3), v0, 1.0);
                    }
                    "windows" => {
                        let r = (from.0 + from.2 * 0.1 * ease, from.1 + from.3 * 0.4 * ease, from.2 * (1.0 - 0.2 * ease), from.3 * (1.0 - 0.2 * ease));
                        part((r.0, r.1 + r.3 * v0, r.2, r.3 / N as f32 + 0.3), v0, 1.0 - ease);
                    }
                    _ => {
                        if p < 0.5 {
                            part((from.0, from.1 + from.3 * v0, from.2, from.3 / N as f32 + 0.3), v0, 1.0);
                        }
                    }
                }
            }
            s.unclip();
        }
        "dock_style" => {
            sky(s);
            let (n, c, g) = (4.0, (h * 0.24).min(w * 0.14), 4.0);
            let (dw, dh) = (n * c + (n + 1.0) * g, c + g * 2.0);
            let (dx, dy) = (x + (w - dw) / 2.0, y + (h - dh) / 2.0);
            dock::body(s, val, dx, dy, dw, dh, 7.0, 0.85, true);
            s.raw = true;
            for (i, d) in dots.iter().enumerate() {
                s.rrect(dx + g + i as f32 * (c + g), dy + g, c, c, c * 0.26, rgb(*d));
            }
        }
        "dock_position" => {
            sky(s);
            let (len, t) = (if val == "bottom" { w * 0.5 } else { h * 0.66 }, 11.0);
            let (dx, dy, dw, dh) = match val {
                "left" => (x + 6.0, y + (h - len) / 2.0, t, len),
                "right" => (x + w - 6.0 - t, y + (h - len) / 2.0, t, len),
                _ => (x + (w - len) / 2.0, y + h - 6.0 - t, len, t),
            };
            s.rrect(dx, dy, dw, dh, 4.0, (0.09, 0.09, 0.11, 0.85));
            for (i, d) in dots.iter().enumerate() {
                let p = len * (i as f32 + 0.5) / 4.0;
                let (cx, cy) = if val == "bottom" { (dx + p, dy + t / 2.0) } else { (dx + t / 2.0, dy + p) };
                s.circle(cx, cy, 2.8, rgb(*d));
            }
        }
        "bar_style" => {
            sky(s);
            let (bx, by, bw, bh) = (x + 7.0, y + 8.0, w - 14.0, 14.0);
            match val {
                "accent" => s.rrect(bx, by, bw, bh, 4.0, (a.0 * 0.55, a.1 * 0.55, a.2 * 0.55, 1.0)),
                "gradient" => s.grad(bx, by, bw, bh, 4.0, (a.0 * 0.7, a.1 * 0.7, a.2 * 0.7, 1.0), rgb(0x000000)),
                _ => s.rrect(bx, by, bw, bh, 4.0, rgb(0x0a0a0c)),
            }
            s.circle(bx + 8.0, by + 7.0, 2.6, rgb(0xffffff));
            s.rrect(bx + 15.0, by + 5.0, 20.0, 4.0, 2.0, rgb(0xffffff));
            s.rrect(bx + bw - 24.0, by + 5.0, 17.0, 4.0, 2.0, (1.0, 1.0, 1.0, 0.7));
        }
        "desktop_source" => match val {
            "color" => s.rrect(x, y, w, h, 8.0, rgb(cfg::hex("desktop_color"))),
            "gradient" => s.grad(x, y, w, h, 8.0, (a.0 * 0.55, a.1 * 0.55, a.2 * 0.55, 1.0), rgb(0x0c0e16)),
            "image" => {
                s.rrect(x, y, w, h, 8.0, rgb(0x34506e));
                s.glyph('\u{EB9F}', x, y, w, h, 24.0, rgb(0xffffff));
            }
            _ => {
                sky(s);
                let (q, g) = (11.0, 2.5);
                for (dx, dy) in [(-q - g / 2.0, -q - g / 2.0), (g / 2.0, -q - g / 2.0), (-q - g / 2.0, g / 2.0), (g / 2.0, g / 2.0)] {
                    s.rrect(x + w / 2.0 + dx, y + h / 2.0 + dy, q, q, 1.5, rgb(0xffffff));
                }
            }
        },
        _ => {}
    }
    s.raw = raw;
}

/// The dark half of the Auto theme picture
fn win2(s: &mut Surface, x: f32, y: f32, w: f32, h: f32, (_, bg, ink): (Color, Color, Color), a: Color) {
    s.rrect(x, y, w, h, 5.0, bg);
    s.rrect(x + w * 0.38, y + h * 0.26, w * 0.42, 4.0, 2.0, alpha(ink, 0.85));
    s.rrect(x + w * 0.38, y + h * 0.46, w * 0.52, 3.0, 1.5, alpha(ink, 0.35));
    s.rrect(x + w * 0.38, y + h * 0.68, w * 0.26, 6.0, 3.0, a);
}
