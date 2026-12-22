//! The genie drawn by the graphics card on a thread of its own. One draw call per window and frame,
//! so neither the shell nor Windows' compositor has to move hundreds of small pictures.
use crate::ctx;
use crate::genie::{Side, R4};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::core::{Interface, HRESULT, PCSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::UI::WindowsAndMessaging::*;

/// The picture of a window, premultiplied BGRA. It is packed while nothing moves.
pub struct Pic {
    pub w: u32,
    pub h: u32,
    px: Vec<u32>,
    packed: bool,
}

const RUN: u32 = 0x8000_0000;

impl Pic {
    pub fn new(w: u32, h: u32, px: Vec<u32>) -> Pic {
        Pic { w, h, px, packed: false }
    }

    /// Runs of one color become two numbers; windows are mostly plain areas
    fn pack(&mut self) {
        if self.packed {
            return;
        }
        let p = &self.px;
        let mut out: Vec<u32> = Vec::with_capacity(p.len() / 6);
        let (mut i, mut plain) = (0, 0);
        while i < p.len() {
            let mut n = 1;
            while i + n < p.len() && p[i + n] == p[i] {
                n += 1;
            }
            if n >= 4 {
                if i > plain {
                    out.push((i - plain) as u32);
                    out.extend_from_slice(&p[plain..i]);
                }
                out.extend([n as u32 | RUN, p[i]]);
                plain = i + n;
            }
            i += n;
        }
        if p.len() > plain {
            out.push((p.len() - plain) as u32);
            out.extend_from_slice(&p[plain..]);
        }
        // photos do not get smaller
        if out.len() < p.len() {
            out.shrink_to_fit();
            self.px = out;
            self.packed = true;
        }
    }

    fn unpack(&mut self) {
        if !self.packed {
            return;
        }
        let mut out = Vec::with_capacity((self.w * self.h) as usize);
        let mut i = 0;
        while i < self.px.len() {
            let n = self.px[i];
            if n & RUN != 0 {
                out.resize(out.len() + (n & !RUN) as usize, self.px[i + 1]);
                i += 2;
            } else {
                out.extend_from_slice(&self.px[i + 1..i + 1 + n as usize]);
                i += 1 + n as usize;
            }
        }
        self.px = out;
        self.packed = false;
    }
}

pub type Shared = Arc<Mutex<Pic>>;

pub struct Start {
    pub id: isize,
    pub side: Side,
    pub from: R4,
    pub to: R4,
    pub back: bool,
    pub secs: f32,
    pub pic: Shared,
    ready: Sender<()>,
}

enum Msg {
    Start(Start),
    Stop(isize),
    /// a picture was taken and may be packed later
    Keep(Shared),
    /// a window is probably about to move
    Warm,
    Quit(Sender<()>),
}

static TO: OnceLock<Mutex<Sender<Msg>>> = OnceLock::new();

fn send(m: Msg) -> bool {
    TO.get().map(|t| t.lock().unwrap_or_else(|e| e.into_inner()).send(m).is_ok()).unwrap_or(false)
}

/// `hwnd` = the overlay over all screens
pub fn start(hwnd: HWND) {
    let (tx, rx) = channel();
    if TO.set(Mutex::new(tx)).is_ok() {
        let h = hwnd.0 as isize;
        std::thread::spawn(move || run(HWND(h as _), rx));
    }
}

/// True as soon as the first picture is on its way to the screen
#[allow(clippy::too_many_arguments)]
pub fn play(id: isize, side: Side, from: R4, to: R4, back: bool, secs: f32, pic: Shared) -> bool {
    let (ready, seen) = channel();
    send(Msg::Start(Start { id, side, from, to, back, secs, pic, ready })) && seen.recv_timeout(Duration::from_millis(400)).is_ok()
}

pub fn stop(id: isize) {
    send(Msg::Stop(id));
}

pub fn keep(p: &Shared) {
    send(Msg::Keep(p.clone()));
}

/// Get the graphics card ready while the button is still going down
pub fn warm() {
    send(Msg::Warm);
}

pub fn quit() {
    let (tx, rx) = channel();
    if send(Msg::Quit(tx)) {
        let _ = rx.recv_timeout(Duration::from_millis(300));
    }
}

#[repr(C)]
struct Consts {
    from: [f32; 4],
    to: [f32; 4],
    far: f32,
    slide: f32,
    bend: f32,
    fade: f32,
    org: [f32; 2],
    side: f32,
    pad: f32,
}

/// Where everything is at `p` (0 = the window, 1 = in the Dock); the same curve as `genie::strip`
fn consts(side: Side, f: R4, t: R4, p: f32, org: (i32, i32)) -> Consts {
    let turn = |r: R4| match side {
        Side::Bottom => [r.0, r.1, r.2, r.3],
        Side::Right => [r.1, r.0, r.3, r.2],
        Side::Left => [r.1, -(r.0 + r.2), r.3, r.2],
    };
    let smooth = |t: f32| {
        let t = t.clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    let (f, t) = (turn(f), turn(t));
    let far = (t[1] + t[3] * 0.5).max(f[1] + 60.0);
    Consts {
        from: f,
        to: t,
        far,
        slide: smooth((p - 0.18) / 0.82) * (far - f[1]),
        bend: smooth(p / 0.45),
        fade: 1.0 - ((p - 0.86) / 0.14).clamp(0.0, 1.0),
        org: [org.0 as f32, org.1 as f32],
        side: match side {
            Side::Bottom => 0.0,
            Side::Right => 1.0,
            Side::Left => 2.0,
        },
        pad: 0.0,
    }
}

/// Swap chain on the overlay
struct Screen {
    chain: IDXGISwapChain1,
    view: ID3D11RenderTargetView,
    size: (i32, i32),
}

struct Gpu {
    dev: ID3D11Device,
    im: ID3D11DeviceContext,
    comp: IDCompositionDevice,
    visual: IDCompositionVisual,
    _target: IDCompositionTarget,
    buf: ID3D11Buffer,
    screen: Option<Screen>,
}

struct Job {
    s: Start,
    view: ID3D11ShaderResourceView,
    t0: Option<Instant>,
}

fn out<T>(f: impl FnOnce(*mut Option<T>) -> windows::core::Result<()>) -> windows::core::Result<T> {
    let mut v = None;
    f(&mut v)?;
    v.ok_or_else(|| E_FAIL.into())
}

impl Gpu {
    fn new(hwnd: HWND) -> windows::core::Result<Gpu> {
        unsafe {
            // loaded only here, so the apps start without them
            type Create = unsafe extern "system" fn(*mut core::ffi::c_void, D3D_DRIVER_TYPE, HMODULE, u32, *const D3D_FEATURE_LEVEL, u32, u32, *mut *mut core::ffi::c_void, *mut D3D_FEATURE_LEVEL, *mut *mut core::ffi::c_void) -> HRESULT;
            type Compose = unsafe extern "system" fn(*mut core::ffi::c_void, *const windows::core::GUID, *mut *mut core::ffi::c_void) -> HRESULT;
            let find = |dll, name: PCSTR| LoadLibraryW(dll).ok().and_then(|l| GetProcAddress(l, name)).ok_or(windows::core::Error::from(E_FAIL));
            let create: Create = std::mem::transmute(find(windows::core::w!("d3d11.dll"), windows::core::s!("D3D11CreateDevice"))?);
            let compose: Compose = std::mem::transmute(find(windows::core::w!("dcomp.dll"), windows::core::s!("DCompositionCreateDevice"))?);
            let (mut d, mut c) = (std::ptr::null_mut(), std::ptr::null_mut());
            let levels = [D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_10_0];
            create(std::ptr::null_mut(), D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), (D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_SINGLETHREADED).0, levels.as_ptr(), 3, D3D11_SDK_VERSION, &mut d, std::ptr::null_mut(), &mut c).ok()?;
            let (dev, im) = (ID3D11Device::from_raw(d), ID3D11DeviceContext::from_raw(c));
            let dxgi: IDXGIDevice1 = dev.cast()?;
            // the newest place is shown, nothing waits in a queue
            let _ = dxgi.SetMaximumFrameLatency(1);
            let mut p = std::ptr::null_mut();
            compose(dxgi.as_raw(), &IDCompositionDevice::IID, &mut p).ok()?;
            let comp = IDCompositionDevice::from_raw(p);
            let target = comp.CreateTargetForHwnd(hwnd, true)?;
            let visual = comp.CreateVisual()?;
            target.SetRoot(&visual)?;
            let vs = out(|o| dev.CreateVertexShader(include_bytes!("../assets/shaders/genie_vs.cso"), None, Some(o)))?;
            let ps = out(|o| dev.CreatePixelShader(include_bytes!("../assets/shaders/genie_ps.cso"), None, Some(o)))?;
            let buf = out(|o| dev.CreateBuffer(&D3D11_BUFFER_DESC { ByteWidth: std::mem::size_of::<Consts>() as u32, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, ..Default::default() }, None, Some(o)))?;
            let smp = out(|o| {
                dev.CreateSamplerState(
                    &D3D11_SAMPLER_DESC { Filter: D3D11_FILTER_ANISOTROPIC, AddressU: D3D11_TEXTURE_ADDRESS_CLAMP, AddressV: D3D11_TEXTURE_ADDRESS_CLAMP, AddressW: D3D11_TEXTURE_ADDRESS_CLAMP, MaxAnisotropy: 8, ComparisonFunc: D3D11_COMPARISON_NEVER, MaxLOD: f32::MAX, ..Default::default() },
                    Some(o),
                )
            })?;
            let raster = out(|o| dev.CreateRasterizerState(&D3D11_RASTERIZER_DESC { FillMode: D3D11_FILL_SOLID, CullMode: D3D11_CULL_NONE, ScissorEnable: true.into(), DepthClipEnable: true.into(), ..Default::default() }, Some(o)))?;
            let mut b = D3D11_BLEND_DESC::default();
            b.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC { BlendEnable: true.into(), SrcBlend: D3D11_BLEND_ONE, DestBlend: D3D11_BLEND_INV_SRC_ALPHA, BlendOp: D3D11_BLEND_OP_ADD, SrcBlendAlpha: D3D11_BLEND_ONE, DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA, BlendOpAlpha: D3D11_BLEND_OP_ADD, RenderTargetWriteMask: 15 };
            let blend = out(|o| dev.CreateBlendState(&b, Some(o)))?;
            im.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            im.VSSetShader(&vs, None);
            im.PSSetShader(&ps, None);
            im.PSSetConstantBuffers(0, Some(&[Some(buf.clone())]));
            im.PSSetSamplers(0, Some(&[Some(smp)]));
            im.RSSetState(&raster);
            im.OMSetBlendState(&blend, None, u32::MAX);
            Ok(Gpu { dev, im, comp, visual, _target: target, buf, screen: None })
        }
    }

    fn screen(&mut self, w: i32, h: i32) -> windows::core::Result<()> {
        if self.screen.as_ref().map(|s| s.size == (w, h)).unwrap_or(false) {
            return Ok(());
        }
        self.drop_screen();
        unsafe {
            let fac: IDXGIFactory2 = self.dev.cast::<IDXGIDevice>()?.GetAdapter()?.GetParent()?;
            let chain = fac.CreateSwapChainForComposition(
                &self.dev,
                &DXGI_SWAP_CHAIN_DESC1 {
                    Width: w as u32,
                    Height: h as u32,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                    BufferCount: 2,
                    Scaling: DXGI_SCALING_STRETCH,
                    SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                    AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                    ..Default::default()
                },
                None,
            )?;
            let back: ID3D11Texture2D = chain.GetBuffer(0)?;
            let view = out(|o| self.dev.CreateRenderTargetView(&back, None, Some(o)))?;
            self.im.RSSetViewports(Some(&[D3D11_VIEWPORT { Width: w as f32, Height: h as f32, MaxDepth: 1.0, ..Default::default() }]));
            self.visual.SetContent(&chain)?;
            self.comp.Commit()?;
            self.screen = Some(Screen { chain, view, size: (w, h) });
        }
        Ok(())
    }

    fn drop_screen(&mut self) {
        if self.screen.take().is_some() {
            unsafe {
                let _ = self.visual.SetContent(None);
                let _ = self.comp.Commit();
                self.im.OMSetRenderTargets(None, None);
                // buffers are really freed only after a flush
                self.im.Flush();
            }
        }
    }

    fn picture(&self, p: &Shared) -> windows::core::Result<ID3D11ShaderResourceView> {
        let mut p = p.lock().unwrap_or_else(|e| e.into_inner());
        p.unpack();
        unsafe {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: p.w,
                Height: p.h,
                MipLevels: 0,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET).0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32,
            };
            let t: ID3D11Texture2D = out(|o| self.dev.CreateTexture2D(&desc, None, Some(o)))?;
            self.im.UpdateSubresource(&t, 0, None, p.px.as_ptr() as _, p.w * 4, 0);
            let v = out(|o| self.dev.CreateShaderResourceView(&t, None, Some(o)))?;
            // smaller copies keep the narrow end of the curve calm
            self.im.GenerateMips(&v);
            Ok(v)
        }
    }

    /// One picture of all windows on their way; waits for the screen
    fn frame(&self, jobs: &mut [Job], org: (i32, i32)) -> HRESULT {
        let Some(s) = &self.screen else { return E_FAIL };
        unsafe {
            self.im.OMSetRenderTargets(Some(&[Some(s.view.clone())]), None);
            self.im.ClearRenderTargetView(&s.view, &[0.0; 4]);
            for j in jobs.iter_mut() {
                let t = j.t0.get_or_insert_with(Instant::now).elapsed().as_secs_f32();
                let t = if j.s.secs > 0.0 { (t / j.s.secs).min(1.0) } else { 1.0 };
                let c = consts(j.s.side, j.s.from, j.s.to, if j.s.back { 1.0 - t } else { t }, org);
                self.im.UpdateSubresource(&self.buf, 0, None, &c as *const _ as _, 0, 0);
                let (a, b) = (j.s.from, j.s.to);
                let r = RECT { left: a.0.min(b.0) as i32 - org.0 - 1, top: a.1.min(b.1) as i32 - org.1 - 1, right: (a.0 + a.2).max(b.0 + b.2) as i32 - org.0 + 2, bottom: (a.1 + a.3).max(b.1 + b.3) as i32 - org.1 + 2 };
                self.im.RSSetScissorRects(Some(&[r]));
                self.im.PSSetShaderResources(0, Some(&[Some(j.view.clone())]));
                self.im.Draw(3, 0);
            }
            self.im.PSSetShaderResources(0, Some(&[None]));
            ctx::timed("present", || s.chain.Present(1, DXGI_PRESENT(0)))
        }
    }
}

fn run(hwnd: HWND, rx: Receiver<Msg>) {
    let mut gpu: Option<Gpu> = None;
    let mut jobs: Vec<Job> = Vec::new();
    let mut kept: Vec<Shared> = Vec::new();
    let mut quiet = Instant::now();
    loop {
        let m = if !jobs.is_empty() {
            match rx.try_recv() {
                Ok(m) => Some(m),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
                Err(_) => return,
            }
        } else if gpu.is_some() || !kept.is_empty() {
            match rx.recv_timeout(Duration::from_secs(2)) {
                Ok(m) => Some(m),
                Err(RecvTimeoutError::Timeout) => None,
                Err(_) => return,
            }
        } else {
            match rx.recv() {
                Ok(m) => Some(m),
                Err(_) => return,
            }
        };
        match m {
            Some(Msg::Start(s)) => {
                kept.push(s.pic.clone());
                if gpu.is_none() {
                    gpu = Gpu::new(hwnd).ok();
                }
                let made = gpu.as_mut().and_then(|g| {
                    let (w, h) = unsafe { (GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN)) };
                    g.screen(w, h).ok()?;
                    g.picture(&s.pic).ok()
                });
                match made {
                    Some(view) => {
                        jobs.retain(|j| j.s.id != s.id);
                        jobs.push(Job { s, view, t0: None });
                    }
                    // dropping `ready` tells the shell to do it another way
                    None => gpu = None,
                }
                continue;
            }
            Some(Msg::Stop(id)) => {
                jobs.retain(|j| j.s.id != id);
                quiet = Instant::now();
                if jobs.is_empty() {
                    if let Some(g) = &gpu {
                        // leave nothing behind for the next time the overlay is shown
                        let _ = g.frame(&mut [], (0, 0));
                    }
                }
                continue;
            }
            Some(Msg::Keep(p)) => {
                kept.push(p);
                continue;
            }
            Some(Msg::Warm) => {
                quiet = Instant::now();
                if gpu.is_none() {
                    gpu = Gpu::new(hwnd).ok();
                }
                if let Some(g) = &mut gpu {
                    let (w, h) = unsafe { (GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN)) };
                    let _ = g.screen(w, h);
                }
                continue;
            }
            Some(Msg::Quit(done)) => {
                drop(jobs);
                drop(gpu);
                let _ = done.send(());
                return;
            }
            None => {}
        }
        if jobs.is_empty() {
            if quiet.elapsed().as_secs() >= 2 {
                for p in kept.drain(..) {
                    p.lock().unwrap_or_else(|e| e.into_inner()).pack();
                }
                if let Some(g) = &mut gpu {
                    g.drop_screen();
                }
            }
            // the driver keeps a lot of memory
            if quiet.elapsed().as_secs() >= 60 {
                gpu = None;
            }
            continue;
        }
        let org = unsafe { (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN)) };
        let first: Vec<bool> = jobs.iter().map(|j| j.t0.is_none()).collect();
        let ok = gpu.as_ref().map(|g| g.frame(&mut jobs, org).is_ok()).unwrap_or(false);
        if !ok {
            // the graphics card was reset
            jobs.clear();
            gpu = None;
            continue;
        }
        for (j, f) in jobs.iter().zip(first) {
            if f {
                let _ = j.s.ready.send(());
            }
        }
        if ok {
            // Present returns at once while the overlay is not on screen
            static LAST: Mutex<Option<Instant>> = Mutex::new(None);
            let mut l = LAST.lock().unwrap_or_else(|e| e.into_inner());
            if l.map(|t| t.elapsed().as_millis() < 2).unwrap_or(false) {
                std::thread::sleep(Duration::from_millis(4));
            }
            *l = Some(Instant::now());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_survive_packing() {
        let px: Vec<u32> = (0..6000u32).map(|i| if i % 700 < 400 { 0xff20_2020 } else { i * 7919 }).collect();
        let mut p = Pic::new(100, 60, px.clone());
        p.pack();
        assert!(p.packed && p.px.len() < px.len());
        p.unpack();
        assert_eq!(p.px, px);
    }
}
