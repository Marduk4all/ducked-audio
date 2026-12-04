//! Windows: WASAPI im Shared Mode, direkt über COM (ole32, Systembibliothek).
//! Der Strom läuft als Stereo-`f32` in der Rate des Mixes; `AUTOCONVERTPCM` lässt
//! Windows auf das Geräteformat umrechnen (ab Windows 10 verlässlich).
//! Alle COM-Objekte leben im Ausgabe-Thread.

use std::ffi::c_void;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::{Shared, ThreadStream, spawn_stream};

type HResult = i32;
type Ptr = *mut c_void;

#[repr(C)]
struct Guid(u32, u16, u16, [u8; 8]);

const CLSID_MM_DEVICE_ENUMERATOR: Guid = Guid(
    0xBCDE0395,
    0xE52F,
    0x467C,
    [0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E],
);
const IID_IMM_DEVICE_ENUMERATOR: Guid = Guid(
    0xA95664D2,
    0x9614,
    0x4F35,
    [0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6],
);
const IID_IAUDIO_CLIENT: Guid = Guid(
    0x1CB9AD4C,
    0xDBFA,
    0x4C32,
    [0xB1, 0x78, 0xC2, 0xF5, 0x68, 0xA7, 0x03, 0xB2],
);
const IID_IAUDIO_RENDER_CLIENT: Guid = Guid(
    0xF294ACFC,
    0x3146,
    0x4483,
    [0xA7, 0xBF, 0xAD, 0xDC, 0xA7, 0xC2, 0x60, 0xE2],
);

const CLSCTX_ALL: u32 = 0x17;
const COINIT_MULTITHREADED: u32 = 0;
const E_RENDER: i32 = 0;
const E_CONSOLE: i32 = 0;
const SHAREMODE_SHARED: u32 = 0;
const STREAMFLAGS_AUTOCONVERTPCM: u32 = 0x8000_0000;
const STREAMFLAGS_SRC_DEFAULT_QUALITY: u32 = 0x0800_0000;
const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
/// Puffer 100 ms (in 100-ns-Einheiten).
const BUFFER_HNS: i64 = 1_000_000;

#[repr(C, packed(2))]
struct WaveFormatEx {
    format_tag: u16,
    channels: u16,
    samples_per_sec: u32,
    avg_bytes_per_sec: u32,
    block_align: u16,
    bits_per_sample: u16,
    cb_size: u16,
}

#[repr(C)]
struct UnknownVtbl {
    query_interface: usize,
    add_ref: usize,
    release: unsafe extern "system" fn(Ptr) -> u32,
}

#[repr(C)]
struct EnumeratorVtbl {
    base: UnknownVtbl,
    enum_audio_endpoints: usize,
    get_default_audio_endpoint: unsafe extern "system" fn(Ptr, i32, i32, *mut Ptr) -> HResult,
}

#[repr(C)]
struct DeviceVtbl {
    base: UnknownVtbl,
    activate: unsafe extern "system" fn(Ptr, *const Guid, u32, Ptr, *mut Ptr) -> HResult,
}

#[repr(C)]
struct ClientVtbl {
    base: UnknownVtbl,
    initialize: unsafe extern "system" fn(
        Ptr,
        u32,
        u32,
        i64,
        i64,
        *const WaveFormatEx,
        *const Guid,
    ) -> HResult,
    get_buffer_size: unsafe extern "system" fn(Ptr, *mut u32) -> HResult,
    get_stream_latency: usize,
    get_current_padding: unsafe extern "system" fn(Ptr, *mut u32) -> HResult,
    is_format_supported: usize,
    get_mix_format: usize,
    get_device_period: usize,
    start: unsafe extern "system" fn(Ptr) -> HResult,
    stop: unsafe extern "system" fn(Ptr) -> HResult,
    reset: usize,
    set_event_handle: usize,
    get_service: unsafe extern "system" fn(Ptr, *const Guid, *mut Ptr) -> HResult,
}

#[repr(C)]
struct RenderVtbl {
    base: UnknownVtbl,
    get_buffer: unsafe extern "system" fn(Ptr, u32, *mut *mut u8) -> HResult,
    release_buffer: unsafe extern "system" fn(Ptr, u32, u32) -> HResult,
}

#[link(name = "ole32")]
unsafe extern "system" {
    fn CoInitializeEx(reserved: Ptr, coinit: u32) -> HResult;
    fn CoUninitialize();
    fn CoCreateInstance(
        clsid: *const Guid,
        outer: Ptr,
        ctx: u32,
        iid: *const Guid,
        out: *mut Ptr,
    ) -> HResult;
}

/// COM-Zeiger mit `Release` beim Verwerfen.
struct Com(Ptr);

impl Com {
    /// Vtable des Objekts als `T`.
    ///
    /// SAFETY: `T` muss die Vtable-Struktur des Interfaces sein.
    unsafe fn vt<T>(&self) -> &T {
        unsafe { &**(self.0 as *const *const T) }
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: gültiger COM-Zeiger, Release laut IUnknown.
            unsafe { (self.vt::<UnknownVtbl>().release)(self.0) };
        }
    }
}

fn check(what: &str, hr: HResult) -> Result<(), String> {
    if hr >= 0 {
        Ok(())
    } else {
        Err(format!("WASAPI {what}: 0x{:08X}", hr as u32))
    }
}

struct Device {
    // Reihenfolge = Freigabe-Reihenfolge; COM zuletzt beenden (`Drop`).
    render: Com,
    client: Com,
    _device: Com,
    _enumerator: Com,
    frames: u32,
}

// SAFETY: Das Gerät wird im Thread erzeugt, in dem es auch benutzt wird.
unsafe impl Send for Device {}

/// Beendet COM im Ausgabe-Thread, nachdem alle Objekte freigegeben sind.
struct ComInit;

impl Drop for ComInit {
    fn drop(&mut self) {
        // SAFETY: Gegenstück zu CoInitializeEx im selben Thread.
        unsafe { CoUninitialize() };
    }
}

fn open_device(rate: u32) -> Result<(ComInit, Device), String> {
    // SAFETY: COM-Aufrufe nach der Windows-Dokumentation; jeder Zeiger wird vor der
    // Benutzung geprüft und über `Com` freigegeben.
    unsafe {
        check(
            "COM",
            CoInitializeEx(std::ptr::null_mut(), COINIT_MULTITHREADED),
        )?;
        let com = ComInit;
        let mut p: Ptr = std::ptr::null_mut();
        check(
            "Geräteliste",
            CoCreateInstance(
                &CLSID_MM_DEVICE_ENUMERATOR,
                std::ptr::null_mut(),
                CLSCTX_ALL,
                &IID_IMM_DEVICE_ENUMERATOR,
                &mut p,
            ),
        )?;
        let enumerator = Com(p);
        let mut p: Ptr = std::ptr::null_mut();
        check(
            "Standardgerät",
            (enumerator.vt::<EnumeratorVtbl>().get_default_audio_endpoint)(
                enumerator.0,
                E_RENDER,
                E_CONSOLE,
                &mut p,
            ),
        )?;
        let device = Com(p);
        let mut p: Ptr = std::ptr::null_mut();
        check(
            "Aktivieren",
            (device.vt::<DeviceVtbl>().activate)(
                device.0,
                &IID_IAUDIO_CLIENT,
                CLSCTX_ALL,
                std::ptr::null_mut(),
                &mut p,
            ),
        )?;
        let client = Com(p);
        let fmt = WaveFormatEx {
            format_tag: WAVE_FORMAT_IEEE_FLOAT,
            channels: 2,
            samples_per_sec: rate,
            avg_bytes_per_sec: rate * 8,
            block_align: 8,
            bits_per_sample: 32,
            cb_size: 0,
        };
        let cv = client.vt::<ClientVtbl>();
        check(
            "Initialisieren",
            (cv.initialize)(
                client.0,
                SHAREMODE_SHARED,
                STREAMFLAGS_AUTOCONVERTPCM | STREAMFLAGS_SRC_DEFAULT_QUALITY,
                BUFFER_HNS,
                0,
                &fmt,
                std::ptr::null(),
            ),
        )?;
        let mut frames = 0u32;
        check("Puffer", (cv.get_buffer_size)(client.0, &mut frames))?;
        let mut p: Ptr = std::ptr::null_mut();
        check(
            "Ausgabe",
            (cv.get_service)(client.0, &IID_IAUDIO_RENDER_CLIENT, &mut p),
        )?;
        let render = Com(p);
        let dev = Device {
            render,
            client,
            _device: device,
            _enumerator: enumerator,
            frames,
        };
        Ok((com, dev))
    }
}

/// Füllt den freien Teil des Gerätepuffers.
fn feed(dev: &Device, shared: &Shared) -> Result<(), String> {
    // SAFETY: GetBuffer liefert Platz für `free` Frames (Stereo-f32), freigegeben mit
    // ReleaseBuffer derselben Länge.
    unsafe {
        let cv = dev.client.vt::<ClientVtbl>();
        let rv = dev.render.vt::<RenderVtbl>();
        let mut padding = 0u32;
        check(
            "Füllstand",
            (cv.get_current_padding)(dev.client.0, &mut padding),
        )?;
        let free = dev.frames.saturating_sub(padding);
        if free == 0 {
            return Ok(());
        }
        let mut data: *mut u8 = std::ptr::null_mut();
        check(
            "Puffer holen",
            (rv.get_buffer)(dev.render.0, free, &mut data),
        )?;
        if !data.is_null() {
            let out = std::slice::from_raw_parts_mut(data as *mut f32, free as usize * 2);
            shared.render(out);
        }
        check("Puffer abgeben", (rv.release_buffer)(dev.render.0, free, 0))
    }
}

fn run((com, dev): (ComInit, Device), shared: &Shared, alive: &AtomicBool) {
    if feed(&dev, shared).is_ok() {
        // SAFETY: Client ist initialisiert.
        unsafe { ((dev.client.vt::<ClientVtbl>()).start)(dev.client.0) };
        while alive.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(10));
            if feed(&dev, shared).is_err() {
                break;
            }
        }
        // SAFETY: wie oben.
        unsafe { ((dev.client.vt::<ClientVtbl>()).stop)(dev.client.0) };
    }
    drop(dev);
    drop(com);
}

pub fn open(rate: u32, shared: Arc<Shared>) -> Result<ThreadStream, String> {
    spawn_stream(shared, move || open_device(rate), run)
}
