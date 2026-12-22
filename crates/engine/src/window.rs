//! Windows that show wallpapers: on the desktop, in a frame, or over the whole screen.
use crate::gfx::{Gpu, Target, dx};
use formats::Result;
use std::rc::Rc;
use std::sync::Once;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::{BLACK_BRUSH, GetStockObject, HBRUSH, MapWindowPoints};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, Interface, PCWSTR, w};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    /// Behind the icons.
    Desktop,
    /// An ordinary window with a frame.
    Framed,
    /// Above everything, for the screensaver.
    Cover,
    /// Inside another program's window.
    Inside(HWND),
}

/// A picture that is drawn with Direct3D and put together with others by Windows.
pub struct Surface {
    gpu: Rc<Gpu>,
    pub visual: IDCompositionVisual,
    chain: IDXGISwapChain1,
    back: Option<Target>,
}

impl Surface {
    fn new(gpu: &Rc<Gpu>, comp: &IDCompositionDevice, w: u32, h: u32, see_through: bool) -> Result<Self> {
        unsafe {
            let adapter = dx!("graphics card", gpu.dev.cast::<IDXGIDevice1>().and_then(|d| d.GetAdapter()))?;
            let factory: IDXGIFactory2 = dx!("graphics card", adapter.GetParent())?;
            let d = DXGI_SWAP_CHAIN_DESC1 {
                Width: w.max(1),
                Height: h.max(1),
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT | DXGI_USAGE_SHADER_INPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: if see_through { DXGI_ALPHA_MODE_PREMULTIPLIED } else { DXGI_ALPHA_MODE_IGNORE },
                ..Default::default()
            };
            let chain = dx!("create screen", factory.CreateSwapChainForComposition(&gpu.dev, &d, None))?;
            if let Ok(d) = gpu.dev.cast::<IDXGIDevice1>() {
                let _ = d.SetMaximumFrameLatency(1);
            }
            let visual = dx!("create screen", comp.CreateVisual())?;
            dx!("create screen", visual.SetContent(&chain))?;
            Ok(Self { gpu: gpu.clone(), visual, chain, back: None })
        }
    }

    /// Where the next picture has to be drawn.
    pub fn back(&mut self) -> Result<&Target> {
        if self.back.is_none() {
            let t: ID3D11Texture2D = dx!("screen buffer", unsafe { self.chain.GetBuffer(0) })?;
            self.back = Some(self.gpu.wrap_target(t, false)?);
        }
        Ok(self.back.as_ref().unwrap())
    }

    /// Shows what was drawn. `wait` holds back until the screen is ready for it.
    pub fn present(&self, wait: bool) -> Result<()> {
        let r = unsafe { self.chain.Present(wait as u32, DXGI_PRESENT(0)) };
        if r == DXGI_ERROR_DEVICE_REMOVED || r == DXGI_ERROR_DEVICE_RESET { Err("the graphics driver restarted".into()) } else { Ok(()) }
    }

    pub fn resize(&mut self, w: u32, h: u32) -> Result<()> {
        self.back = None;
        unsafe {
            self.gpu.unbind_textures();
            self.gpu.ctx.OMSetRenderTargets(None, None);
            self.gpu.forget();
            dx!("resize screen", self.chain.ResizeBuffers(0, w.max(1), h.max(1), DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0)))
        }
    }
}

pub struct Window {
    pub hwnd: HWND,
    pub size: [u32; 2],
    place: Place,
    comp: IDCompositionDevice,
    _target: IDCompositionTarget,
    pub root: IDCompositionVisual,
}

const CLASS: PCWSTR = w!("SlabWallpaper");

unsafe extern "system" fn procedure(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match m {
            // The owner decides what happens to the window.
            WM_CLOSE => {
                let _ = PostMessageW(Some(h), WM_APP, w, l);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            _ => DefWindowProcW(h, m, w, l),
        }
    }
}

/// The window all desktop icons live in, and whether wallpapers have to sit right inside it.
/// Windows creates the layer for wallpapers when asked with an old, undocumented message.
fn desktop() -> Result<(HWND, Option<HWND>)> {
    unsafe {
        let progman = FindWindowW(w!("Progman"), None).map_err(|_| "the desktop is not there")?;
        let raised = GetWindowLongPtrW(progman, GWL_EXSTYLE) as u32 & WS_EX_NOREDIRECTIONBITMAP.0 != 0;
        let icons = FindWindowExW(Some(progman), None, w!("SHELLDLL_DefView"), None).ok();
        let worker = if raised { FindWindowExW(Some(progman), None, w!("WorkerW"), None).ok() } else { None };
        if worker.is_none() {
            SendMessageTimeoutW(progman, 0x052C, WPARAM(0xD), LPARAM(1), SMTO_NORMAL, 1000, None);
        }
        let icons = icons.or_else(|| FindWindowExW(Some(progman), None, w!("SHELLDLL_DefView"), None).ok());
        if raised && icons.is_some() {
            return Ok((progman, icons));
        }
        // Older systems move the icons to a window of their own; the one behind it is free.
        let mut found = HWND::default();
        let _ = EnumWindows(Some(behind_icons), LPARAM(&raw mut found as isize));
        if found.is_invalid() { Err("the desktop is not ready".into()) } else { Ok((found, None)) }
    }
}

unsafe extern "system" fn behind_icons(h: HWND, out: LPARAM) -> windows::core::BOOL {
    unsafe {
        if FindWindowExW(Some(h), None, w!("SHELLDLL_DefView"), None).is_ok()
            && let Ok(w) = FindWindowExW(None, Some(h), w!("WorkerW"), None)
        {
            *(out.0 as *mut HWND) = w;
        }
        true.into()
    }
}

impl Window {
    /// `rect` is in screen coordinates. The window stays hidden until `show`.
    pub fn new(gpu: &Gpu, place: Place, title: &str, rect: RECT) -> Result<Self> {
        static CLASS_READY: Once = Once::new();
        unsafe {
            let module = dx!("window", GetModuleHandleW(None))?;
            CLASS_READY.call_once(|| {
                let c = WNDCLASSW {
                    lpfnWndProc: Some(procedure),
                    hInstance: module.into(),
                    lpszClassName: CLASS,
                    hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                    hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
                    ..Default::default()
                };
                RegisterClassW(&c);
            });
            let base = WS_EX_NOREDIRECTIONBITMAP;
            let (style, ex) = match place {
                // The same window styles Windows wants from anything between the icons and its own wallpaper.
                Place::Desktop => (WS_POPUP, base | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT),
                Place::Framed => (WS_OVERLAPPEDWINDOW, base),
                Place::Cover => (WS_POPUP, base | WS_EX_TOPMOST | WS_EX_TOOLWINDOW),
                Place::Inside(_) => (WS_CHILD, base),
            };
            let mut outer = rect;
            if place == Place::Framed {
                let _ = AdjustWindowRectEx(&mut outer, style, false, ex);
            }
            let parent = if let Place::Inside(p) = place { Some(p) } else { None };
            let hwnd = dx!(
                "window",
                CreateWindowExW(ex, CLASS, &HSTRING::from(title), style, outer.left, outer.top, outer.right - outer.left, outer.bottom - outer.top, parent, None, Some(module.into()), None)
            )?;
            let build = || {
                let comp: IDCompositionDevice = DCompositionCreateDevice(&gpu.dev.cast::<IDXGIDevice>()?)?;
                let target = comp.CreateTargetForHwnd(hwnd, true)?;
                let root = comp.CreateVisual()?;
                target.SetRoot(&root)?;
                Ok((comp, target, root))
            };
            let (comp, _target, root) = match build() {
                Ok(v) => v,
                Err(e) => {
                    let _ = DestroyWindow(hwnd);
                    return err_window(e);
                }
            };
            let size = [rect.right - rect.left, rect.bottom - rect.top].map(|v| v.max(1) as u32);
            let mut w = Self { hwnd, size, place, comp, _target, root };
            if place == Place::Desktop {
                w.settle(rect)?;
            }
            Ok(w)
        }
    }

    /// Goes to its place on the desktop. Do this again when the desktop or the screens changed.
    pub fn settle(&mut self, rect: RECT) -> Result<()> {
        let (home, icons) = desktop()?;
        self.size = [rect.right - rect.left, rect.bottom - rect.top].map(|v| v.max(1) as u32);
        unsafe {
            if GetParent(self.hwnd).ok() != Some(home) {
                let style = GetWindowLongPtrW(self.hwnd, GWL_STYLE) as u32;
                SetWindowLongPtrW(self.hwnd, GWL_STYLE, (style & !WS_POPUP.0 | WS_CHILD.0) as isize);
                let _ = SetLayeredWindowAttributes(self.hwnd, Default::default(), 255, LWA_ALPHA);
                dx!("desktop", SetParent(self.hwnd, Some(home)))?;
            }
            let mut p = [windows::Win32::Foundation::POINT { x: rect.left, y: rect.top }];
            MapWindowPoints(None, Some(home), &mut p);
            // Right below the icons, so a new wallpaper covers the old one while it arrives.
            let after = icons.unwrap_or(HWND_TOP);
            dx!("desktop", SetWindowPos(self.hwnd, Some(after), p[0].x, p[0].y, self.size[0] as i32, self.size[1] as i32, SWP_NOACTIVATE))
        }
    }

    /// Whether the desktop still holds this window; it takes everything with it when Explorer restarts.
    pub fn alive(&self) -> bool {
        unsafe { IsWindow(Some(self.hwnd)).as_bool() }
    }

    /// Adds a picture above the ones added before.
    pub fn surface(&self, gpu: &Rc<Gpu>, see_through: bool) -> Result<Surface> {
        let s = Surface::new(gpu, &self.comp, self.size[0], self.size[1], see_through)?;
        dx!("screen", unsafe { self.root.AddVisual(&s.visual, false, None) })?;
        self.commit()?;
        Ok(s)
    }

    /// Adds an empty layer for a browser to draw in.
    pub fn layer(&self) -> Result<IDCompositionVisual> {
        let v = dx!("screen", unsafe { self.comp.CreateVisual() })?;
        dx!("screen", unsafe { self.root.AddVisual(&v, true, None) })?;
        Ok(v)
    }

    pub fn remove(&self, v: &IDCompositionVisual) {
        let _ = unsafe { self.root.RemoveVisual(v) };
        let _ = self.commit();
    }

    pub fn commit(&self) -> Result<()> {
        dx!("screen", unsafe { self.comp.Commit() })
    }

    pub fn show(&self, on: bool) {
        let how = match (on, self.place) {
            (false, _) => SW_HIDE,
            (true, Place::Desktop) => SW_SHOWNOACTIVATE,
            _ => SW_SHOW,
        };
        let _ = unsafe { ShowWindow(self.hwnd, how) };
    }
}

fn err_window<T>(e: windows::core::Error) -> Result<T> {
    Err(format!("window: {e}"))
}

impl Drop for Window {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}

/// Handles waiting window messages. Returns whether one of our windows was asked to close.
pub fn pump() -> bool {
    let (mut m, mut close) = (MSG::default(), false);
    unsafe {
        while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
            close |= m.message == WM_APP || m.message == WM_QUIT;
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
    close
}
