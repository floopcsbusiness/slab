//! Plays videos, as wallpapers and as textures inside scenes. Windows decodes them on the graphics card.
use crate::gfx::{Gpu, Target, dx};
use formats::Result;
use std::cell::{Cell, OnceCell};
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Once};
use windows::Win32::Foundation::{RECT, S_OK};
use windows::Win32::Graphics::Direct3D11::ID3D11Multithread;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::core::{BSTR, Interface, implement};

/// What Windows reports from its own threads.
#[derive(Default)]
struct Signals {
    ends: AtomicU32,
    /// 1 to 4 say why a video cannot be played.
    failed: AtomicU32,
}

#[implement(IMFMediaEngineNotify)]
struct Listener(Arc<Signals>);

impl IMFMediaEngineNotify_Impl for Listener_Impl {
    fn EventNotify(&self, event: u32, reason: usize, _: u32) -> windows::core::Result<()> {
        match MF_MEDIA_ENGINE_EVENT(event as i32) {
            MF_MEDIA_ENGINE_EVENT_ENDED => _ = self.0.ends.fetch_add(1, Relaxed),
            MF_MEDIA_ENGINE_EVENT_ERROR => self.0.failed.store((reason as u32).max(1), Relaxed),
            _ => {}
        }
        Ok(())
    }
}

pub enum From<'a> {
    File(&'a Path),
    Memory(&'a [u8]),
}

pub struct Video {
    engine: IMFMediaEngineEx,
    signals: Arc<Signals>,
    target: OnceCell<Target>,
    playing: Cell<bool>,
    looping: Cell<bool>,
    rate: Cell<f64>,
    volume: Cell<f64>,
    time: Cell<f64>,
    /// Rounds a looping video finished.
    rounds: Cell<u32>,
}

impl Video {
    pub fn open(gpu: &Gpu, from: From, sound: bool) -> Result<Self> {
        static START: Once = Once::new();
        let signals = Arc::new(Signals::default());
        unsafe {
            START.call_once(|| _ = MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET));
            // Decoding happens on other threads.
            _ = dx!("video", gpu.ctx.cast::<ID3D11Multithread>())?.SetMultithreadProtected(true);
            let (mut token, mut manager) = (0, None);
            dx!("video", MFCreateDXGIDeviceManager(&mut token, &mut manager))?;
            let manager = manager.ok_or("video: no device manager")?;
            dx!("video", manager.ResetDevice(&gpu.dev, token))?;
            let mut set = None;
            dx!("video", MFCreateAttributes(&mut set, 3))?;
            let set = set.ok_or("video: no settings")?;
            let listener: IMFMediaEngineNotify = Listener(signals.clone()).into();
            dx!("video", set.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &listener))?;
            dx!("video", set.SetUnknown(&MF_MEDIA_ENGINE_DXGI_MANAGER, &manager))?;
            dx!("video", set.SetUINT32(&MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM.0 as u32))?;
            let factory: IMFMediaEngineClassFactory = dx!("video", CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER))?;
            let flags = if sound { 0 } else { MF_MEDIA_ENGINE_FORCEMUTE.0 };
            let engine: IMFMediaEngineEx = dx!("video", factory.CreateInstance(flags as u32, &set).and_then(|e| e.cast()))?;
            dx!("video", engine.SetLoop(true))?;
            match from {
                From::File(p) => dx!("video", engine.SetSource(&BSTR::from(p.to_string_lossy().as_ref())))?,
                // shortcut: the whole file stays in memory, stream it from the package if someone packs huge videos
                From::Memory(b) => {
                    let s = SHCreateMemStream(Some(b)).ok_or("video: out of memory")?;
                    let s = dx!("video", MFCreateMFByteStreamOnStream(&s))?;
                    dx!("video", engine.SetSourceFromByteStream(&s, &BSTR::from("video.mp4")))?;
                }
            }
            Ok(Self {
                engine,
                signals,
                target: OnceCell::new(),
                playing: Cell::new(false),
                looping: Cell::new(true),
                rate: Cell::new(1.0),
                volume: Cell::new(1.0),
                time: Cell::new(0.0),
                rounds: Cell::new(0),
            })
        }
    }

    /// The current picture; there is none until the video has been opened.
    pub fn target(&self) -> Option<&Target> {
        self.target.get()
    }

    /// Makes room for pictures of a known size right away.
    pub fn sized(self, gpu: &Gpu, w: u32, h: u32) -> Result<Self> {
        let _ = self.target.set(gpu.target(w, h, DXGI_FORMAT_B8G8R8A8_UNORM, false)?);
        Ok(self)
    }

    /// Fetches the next picture if it is due, and tells whether it was.
    pub fn update(&self, gpu: &Gpu) -> Result<bool> {
        match self.signals.failed.load(Relaxed) {
            0 => {}
            4 => return Err("Windows cannot play this kind of video".into()),
            n => return Err(format!("the video is damaged or missing ({n})")),
        }
        unsafe {
            let mut at = 0;
            // The safe wrapper hides whether there is a new picture.
            if (self.engine.vtable().base__.OnVideoStreamTick)(self.engine.as_raw(), &mut at) != S_OK {
                return Ok(false);
            }
            let t = match self.target.get() {
                Some(t) => t,
                None => {
                    let (mut w, mut h) = (0, 0);
                    dx!("video", self.engine.GetNativeVideoSize(Some(&mut w), Some(&mut h)))?;
                    if w == 0 || h == 0 {
                        return Ok(false);
                    }
                    let t = gpu.target(w, h, DXGI_FORMAT_B8G8R8A8_UNORM, false)?;
                    self.target.get_or_init(|| t)
                }
            };
            let all = RECT { left: 0, top: 0, right: t.w as i32, bottom: t.h as i32 };
            dx!("video", self.engine.TransferVideoFrame(&t.tex, None, &all, None))?;
        }
        // Looping videos start over without telling anyone.
        let now = self.time();
        if self.looping.get() && now + 0.5 < self.time.get() {
            self.rounds.set(self.rounds.get() + 1);
        }
        self.time.set(now);
        Ok(true)
    }

    pub fn play(&self, on: bool) {
        if self.playing.replace(on) != on {
            let _ = unsafe { if on { self.engine.Play() } else { self.engine.Pause() } };
        }
    }

    /// Starts again after the end.
    pub fn replay(&self) {
        self.playing.set(true);
        let _ = unsafe { self.engine.Play() };
    }

    pub fn set_rate(&self, rate: f64) {
        let rate = rate.clamp(0.0625, 16.0);
        if self.rate.replace(rate) != rate {
            let _ = unsafe { self.engine.SetDefaultPlaybackRate(rate).and_then(|_| self.engine.SetPlaybackRate(rate)) };
        }
    }

    pub fn set_volume(&self, volume: f64) {
        let volume = volume.clamp(0.0, 1.0);
        if self.volume.replace(volume) != volume {
            let _ = unsafe { self.engine.SetVolume(volume).and_then(|_| self.engine.SetMuted(volume == 0.0)) };
        }
    }

    pub fn set_looping(&self, on: bool) {
        if self.looping.replace(on) != on {
            let _ = unsafe { self.engine.SetLoop(on) };
        }
    }

    pub fn seek(&self, to: f64) {
        self.time.set(to);
        let _ = unsafe { self.engine.SetCurrentTime(to) };
    }

    /// Whether it is still on its way to where `seek` sent it.
    pub fn seeking(&self) -> bool {
        unsafe { self.engine.IsSeeking() }.as_bool()
    }

    pub fn time(&self) -> f64 {
        unsafe { self.engine.GetCurrentTime() }
    }

    /// Seconds, or 0 while unknown.
    pub fn length(&self) -> f64 {
        let d = unsafe { self.engine.GetDuration() };
        if d.is_finite() { d } else { 0.0 }
    }

    /// Pictures per second, once known.
    pub fn fps(&self) -> Option<f32> {
        let v = unsafe { self.engine.GetStreamAttribute(self.stream()?, &MF_MT_FRAME_RATE) }.ok()?;
        let (n, d) = unsafe { (v.Anonymous.Anonymous.Anonymous.uhVal >> 32, v.Anonymous.Anonymous.Anonymous.uhVal & 0xFFFF_FFFF) };
        (d > 0 && n > 0).then(|| (n as f32 / d as f32).clamp(1.0, 240.0))
    }

    fn stream(&self) -> Option<u32> {
        let n = unsafe { self.engine.GetNumberOfStreams() }.ok()?;
        (0..n).find(|i| {
            let kind = unsafe { self.engine.GetStreamAttribute(*i, &MF_MT_MAJOR_TYPE) };
            kind.is_ok_and(|v| unsafe { !v.Anonymous.Anonymous.Anonymous.puuid.is_null() && *v.Anonymous.Anonymous.Anonymous.puuid == MFMediaType_Video })
        })
    }

    /// How often the end was reached.
    pub fn ends(&self) -> u32 {
        self.signals.ends.load(Relaxed) + self.rounds.get()
    }
}

impl Drop for Video {
    fn drop(&mut self) {
        let _ = unsafe { self.engine.Shutdown() };
    }
}
