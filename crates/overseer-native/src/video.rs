//! A clip played by Windows' own media engine in a child of the app's window,
//! from the video process. The low-power GPU's video hardware decodes it and
//! Windows composites it, so neither the CPU nor the app's own frame touches
//! its pixels.

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HMODULE, HWND, RECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION,
    D3D11CreateDevice, ID3D11Device, ID3D11Multithread,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_GPU_PREFERENCE_MINIMUM_POWER, IDXGIAdapter1, IDXGIFactory6,
};
use windows::Win32::Graphics::Gdi::{
    CombineRgn, CreateRectRgn, DeleteObject, RGN_DIFF, SetWindowRgn,
};
use windows::Win32::Media::MediaFoundation::{
    CLSID_MFMediaEngineClassFactory, IMFAttributes, IMFDXGIDeviceManager, IMFMediaEngine,
    IMFMediaEngineClassFactory, IMFMediaEngineEx, IMFMediaEngineNotify, IMFMediaEngineNotify_Impl,
    MF_MEDIA_ENGINE_CALLBACK, MF_MEDIA_ENGINE_DXGI_MANAGER, MF_MEDIA_ENGINE_EVENT_ENDED,
    MF_MEDIA_ENGINE_EVENT_ERROR, MF_MEDIA_ENGINE_EVENT_FIRSTFRAMEREADY,
    MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA, MF_MEDIA_ENGINE_EVENT_STREAMRENDERINGERROR,
    MF_MEDIA_ENGINE_PLAYBACK_HWND, MF_MEDIA_ENGINE_PRELOAD_AUTOMATIC,
    MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, MFCreateAttributes, MFCreateDXGIDeviceManager,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemServices::SS_BLACKRECT;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, SW_HIDE, SWP_DEFERERASE, SWP_NOACTIVATE, SWP_NOCOPYBITS,
    SWP_NOZORDER, SWP_SHOWWINDOW, SetWindowPos, ShowWindow, WINDOW_STYLE, WS_CHILD,
    WS_CLIPSIBLINGS, WS_DISABLED, WS_EX_NOPARENTNOTIFY,
};
use windows_core::{BSTR, Interface, PCWSTR, implement, w};

use crate::Placement;

/// How long a window just shown stays clipped to nothing while the engine
/// draws into it at its size. Without it the window came up white on every
/// try on the laptop this was tested on, and with 150 ms it never did.
const SETTLE: Duration = Duration::from_millis(150);

/// How long the first picture gets to come after a stream failed.
const PICTURE: Duration = Duration::from_secs(1);

thread_local! {
    /// The low-power GPU's device and the manager that shares it with the
    /// engine, made for the first clip and kept for every one after, since
    /// making them takes a moment on the window's thread.
    static DEVICE: RefCell<Option<(ID3D11Device, IMFDXGIDeviceManager)>> =
        const { RefCell::new(None) };
}

/// What the engine has said since the app last asked. Set on Media
/// Foundation's own threads, read on the window's.
struct Events {
    loaded: AtomicBool,
    ready: AtomicBool,
    ended: AtomicBool,
    failed: AtomicBool,
    /// When one stream failed. Nothing says which, but a picture that comes
    /// anyway means it was the sound, and the clip plays on without it.
    broke: OnceLock<Instant>,
    wake: Box<dyn Fn() + Send + Sync>,
}

#[implement(IMFMediaEngineNotify)]
struct Notify(Arc<Events>);

impl IMFMediaEngineNotify_Impl for Notify_Impl {
    fn EventNotify(&self, event: u32, _param1: usize, _param2: u32) -> windows_core::Result<()> {
        let is = |kind: i32| u32::try_from(kind).is_ok_and(|kind| kind == event);
        let flag = if is(MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA.0) {
            &self.0.loaded
        } else if is(MF_MEDIA_ENGINE_EVENT_FIRSTFRAMEREADY.0) {
            &self.0.ready
        } else if is(MF_MEDIA_ENGINE_EVENT_ENDED.0) {
            &self.0.ended
        } else if is(MF_MEDIA_ENGINE_EVENT_ERROR.0) {
            &self.0.failed
        } else if is(MF_MEDIA_ENGINE_EVENT_STREAMRENDERINGERROR.0) {
            let _first = self.0.broke.get_or_init(Instant::now);
            (self.0.wake)();
            return Ok(());
        } else {
            return Ok(());
        };
        flag.store(true, Ordering::Relaxed);
        (self.0.wake)();
        Ok(())
    }
}

pub(crate) struct Clip {
    engine: IMFMediaEngine,
    child: HWND,
    events: Arc<Events>,
    placed: Option<Placement>,
    fitted: Option<[i32; 2]>,
    shown_at: Option<Instant>,
    blank: bool,
    /// Where the last scrub went while the one before was still going.
    next: Cell<Option<f64>>,
}

impl std::fmt::Debug for Clip {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Clip")
            .field("placed", &self.placed)
            .finish_non_exhaustive()
    }
}

impl Clip {
    /// Opens `file` in a child of `parent`, paused at its first frame and
    /// hidden until placed. `wake` is called, from another thread, whenever
    /// the engine has news.
    pub(crate) fn open(
        parent: HWND,
        file: &str,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self, String> {
        let events = Arc::new(Events {
            loaded: AtomicBool::new(false),
            ready: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            failed: AtomicBool::new(false),
            broke: OnceLock::new(),
            wake: Box::new(wake),
        });
        open_in(parent, file, Arc::clone(&events))
            .map(|(engine, child)| Self {
                engine,
                child,
                events,
                placed: None,
                fitted: None,
                shown_at: None,
                blank: false,
                next: Cell::new(None),
            })
            .map_err(|e| e.message())
    }

    pub(crate) fn play(&self) {
        // SAFETY: `engine` is a live engine this value owns, used on the
        // thread that made it.
        let _played = unsafe { self.engine.Play() };
    }

    pub(crate) fn pause(&self) {
        // SAFETY: as in `play`.
        let _paused = unsafe { self.engine.Pause() };
    }

    pub(crate) fn playing(&self) -> bool {
        // SAFETY: as in `play`.
        unsafe { !self.engine.IsPaused().as_bool() && !self.engine.IsEnded().as_bool() }
    }

    pub(crate) fn time(&self) -> f64 {
        // SAFETY: as in `play`.
        unsafe { self.engine.GetCurrentTime() }
    }

    pub(crate) fn seek(&self, at: f64) {
        self.next.set(None);
        // SAFETY: as in `play`.
        let _sought = unsafe { self.engine.SetCurrentTime(at.max(0.0)) };
    }

    pub(crate) fn scrub(&self, at: f64) {
        // SAFETY: as in `play`.
        if unsafe { self.engine.IsSeeking().as_bool() } {
            self.next.set(Some(at));
        } else {
            self.seek(at);
        }
    }

    /// Goes where the last scrub went, once the one before it is done.
    pub(crate) fn catch_up(&self) {
        if let Some(at) = self.next.get() {
            self.scrub(at);
        }
    }

    /// Whether it has to be looked at again although it isn't playing.
    pub(crate) fn waiting(&self) -> bool {
        self.next.get().is_some() || (self.pictureless() && !self.failed())
    }

    fn pictureless(&self) -> bool {
        self.events.broke.get().is_some() && !self.events.ready.load(Ordering::Relaxed)
    }

    pub(crate) fn set_rate(&self, rate: f64) {
        // SAFETY: as in `play`.
        unsafe {
            let _default = self.engine.SetDefaultPlaybackRate(rate);
            let _now = self.engine.SetPlaybackRate(rate);
        }
    }

    pub(crate) fn set_volume(&self, share: f64) {
        let share = share.clamp(0.0, 1.0);
        // SAFETY: as in `play`.
        unsafe {
            let _volume = self.engine.SetVolume(share);
            let _muted = self.engine.SetMuted(share <= 0.0);
        }
    }

    pub(crate) fn size(&self) -> Option<[u32; 2]> {
        let (mut wide, mut tall) = (0, 0);
        // SAFETY: as in `play`, with both pointers to locals that outlive the call.
        let read = unsafe {
            self.engine
                .GetNativeVideoSize(Some(&raw mut wide), Some(&raw mut tall))
        };
        (read.is_ok() && wide > 0 && tall > 0).then_some([wide, tall])
    }

    pub(crate) fn take_ended(&self) -> bool {
        self.events.ended.swap(false, Ordering::Relaxed)
    }

    pub(crate) fn failed(&self) -> bool {
        let late = |at: &Instant| at.elapsed() >= PICTURE;
        self.events.failed.load(Ordering::Relaxed)
            || (self.pictureless() && self.events.broke.get().is_some_and(late))
    }

    pub(crate) fn place(&mut self, shown: Option<&Placement>) -> bool {
        let shown = shown.filter(|_| self.events.ready.load(Ordering::Relaxed));
        let Some(place) = shown else {
            if self.placed.take().is_some() {
                // SAFETY: `child` is a window this value made and owns.
                let _was = unsafe { ShowWindow(self.child, SW_HIDE) };
            }
            self.shown_at = None;
            return false;
        };
        let [left, top, right, bottom] = place.frame;
        let [l, t, r, b] = place.seen;
        let settling = self.shown_at.get_or_insert_with(Instant::now).elapsed() < SETTLE;
        if self.placed.as_ref() != Some(place) || settling != self.blank {
            // SAFETY: `child` is a window this value made and owns. `seen` is
            // handed to the window, which frees it, and each temporary cutout
            // region is deleted right after subtracting it.
            unsafe {
                let _moved = SetWindowPos(
                    self.child,
                    None,
                    left,
                    top,
                    right - left,
                    bottom - top,
                    SWP_NOACTIVATE
                        | SWP_NOZORDER
                        | SWP_SHOWWINDOW
                        | SWP_DEFERERASE
                        | SWP_NOCOPYBITS,
                );
                let seen = if settling {
                    CreateRectRgn(0, 0, 0, 0)
                } else {
                    let region = CreateRectRgn(
                        l.saturating_sub(left),
                        t.saturating_sub(top),
                        r.saturating_sub(left),
                        b.saturating_sub(top),
                    );
                    if !region.is_invalid() {
                        for [cl, ct, cr, cb] in &place.cutouts {
                            if cl >= cr || ct >= cb {
                                continue;
                            }
                            let cut = CreateRectRgn(
                                cl.saturating_sub(left),
                                ct.saturating_sub(top),
                                cr.saturating_sub(left),
                                cb.saturating_sub(top),
                            );
                            if !cut.is_invalid() {
                                let _kind =
                                    CombineRgn(Some(region), Some(region), Some(cut), RGN_DIFF);
                                let _freed = DeleteObject(cut.into());
                            }
                        }
                    }
                    region
                };
                if !seen.is_invalid() && SetWindowRgn(self.child, Some(seen), true) == 0 {
                    let _freed = DeleteObject(seen.into());
                }
            }
            self.placed = Some(place.clone());
            self.blank = settling;
        }
        self.fit();
        settling
    }

    pub(crate) const fn on_screen(&self) -> bool {
        self.placed.is_some() && !self.blank
    }

    fn fit(&mut self) {
        let Some(place) = &self.placed else {
            return;
        };
        let [left, top, right, bottom] = place.frame;
        let size = [right - left, bottom - top];
        if !self.events.loaded.load(Ordering::Relaxed) || self.fitted == Some(size) {
            return;
        }
        let whole = RECT {
            left: 0,
            top: 0,
            right: size[0],
            bottom: size[1],
        };
        // SAFETY: as in `play`, with `whole` a local that outlives the call.
        let fitted = unsafe {
            self.engine
                .cast::<IMFMediaEngineEx>()
                .and_then(|ex| ex.UpdateVideoStream(None, Some(&raw const whole), None))
        };
        if fitted.is_ok() {
            self.fitted = Some(size);
        }
    }
}

impl Drop for Clip {
    fn drop(&mut self) {
        // SAFETY: the engine and the window are this value's, and nothing
        // uses either after this.
        unsafe {
            let _stopped = self.engine.Shutdown();
            let _gone = DestroyWindow(self.child);
        }
    }
}

fn open_in(
    parent: HWND,
    file: &str,
    events: Arc<Events>,
) -> windows_core::Result<(IMFMediaEngine, HWND)> {
    // SAFETY: every call is a documented Win32, DXGI, Direct3D or Media
    // Foundation call on the window's thread, given handles and interfaces
    // made just above it, and pointers only to locals that outlive the call.
    unsafe {
        let instance = GetModuleHandleW(None)?;
        // A static control, black so there is no grey before the engine's
        // first frame, and disabled, since Windows passes over a disabled
        // child when it picks which window gets the mouse. The parent is
        // another process's window, so that is the only way a click on the
        // video reaches the app.
        let child = CreateWindowExW(
            WS_EX_NOPARENTNOTIFY,
            w!("STATIC"),
            PCWSTR::null(),
            WS_CHILD | WS_CLIPSIBLINGS | WS_DISABLED | WINDOW_STYLE(SS_BLACKRECT.0),
            0,
            0,
            1,
            1,
            Some(parent),
            None,
            Some(instance.into()),
            None,
        )?;
        let made = engine_for(child, file, events);
        if made.is_err() {
            let _gone = DestroyWindow(child);
        }
        made.map(|engine| (engine, child))
    }
}

fn engine_for(
    child: HWND,
    file: &str,
    events: Arc<Events>,
) -> windows_core::Result<IMFMediaEngine> {
    let manager = shared_device()?;
    // SAFETY: as in `open_in`.
    unsafe {
        let mut attributes: Option<IMFAttributes> = None;
        MFCreateAttributes(&raw mut attributes, 4)?;
        let attributes = attributes.ok_or_else(windows_core::Error::empty)?;
        let notify: IMFMediaEngineNotify = Notify(events).into();
        attributes.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &notify)?;
        attributes.SetUnknown(&MF_MEDIA_ENGINE_DXGI_MANAGER, &manager)?;
        attributes.SetUINT64(&MF_MEDIA_ENGINE_PLAYBACK_HWND, child.0 as u64)?;
        attributes.SetUINT32(
            &MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT,
            u32::try_from(DXGI_FORMAT_B8G8R8A8_UNORM.0).unwrap_or_default(),
        )?;
        let engines: IMFMediaEngineClassFactory =
            CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)?;
        let engine = engines.CreateInstance(0, &attributes)?;
        engine.SetAutoPlay(false)?;
        engine.SetPreload(MF_MEDIA_ENGINE_PRELOAD_AUTOMATIC)?;
        engine.SetSource(&BSTR::from(file))?;
        Ok(engine)
    }
}

fn shared_device() -> windows_core::Result<IMFDXGIDeviceManager> {
    if let Some((device, manager)) = DEVICE.with_borrow(Clone::clone)
        // SAFETY: `device` is a live device. A driver reset loses it for good.
        && unsafe { device.GetDeviceRemovedReason() }.is_ok()
    {
        return Ok(manager);
    }
    // SAFETY: as in `open_in`.
    let made = unsafe {
        let factory: IDXGIFactory6 = CreateDXGIFactory1()?;
        let adapter: IDXGIAdapter1 =
            factory.EnumAdapterByGpuPreference(0, DXGI_GPU_PREFERENCE_MINIMUM_POWER)?;
        let mut device: Option<ID3D11Device> = None;
        D3D11CreateDevice(
            &adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&raw mut device),
            None,
            None,
        )?;
        let device = device.ok_or_else(windows_core::Error::empty)?;
        // The engine uses the device from threads of its own.
        let _was = device
            .cast::<ID3D11Multithread>()?
            .SetMultithreadProtected(true);
        let mut token = 0;
        let mut manager: Option<IMFDXGIDeviceManager> = None;
        MFCreateDXGIDeviceManager(&raw mut token, &raw mut manager)?;
        let manager = manager.ok_or_else(windows_core::Error::empty)?;
        manager.ResetDevice(&device, token)?;
        (device, manager)
    };
    DEVICE.with_borrow_mut(|kept| *kept = Some(made.clone()));
    Ok(made.1)
}
