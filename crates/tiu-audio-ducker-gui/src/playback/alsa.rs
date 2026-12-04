//! Linux: ALSA über `libasound.so.2`, zur Laufzeit per `dlopen` geladen.
//! Damit braucht weder der Build noch der Start die Bibliothek; fehlt sie, meldet die
//! Wiedergabe einen Fehler. Das Gerät „default“ wandelt Abtastrate und Format selbst um
//! (bei PulseAudio/PipeWire läuft es über deren ALSA-Plugin).
//!
//! Auf macOS wird das Modul nur übersetzt (Typprüfung, Test des Fehlerwegs).
#![cfg_attr(target_os = "macos", allow(dead_code))]

use std::ffi::{CStr, c_char, c_int, c_long, c_uint, c_ulong, c_void};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::{Shared, ThreadStream, spawn_stream};

#[cfg_attr(target_os = "linux", link(name = "dl"))]
unsafe extern "C" {
    fn dlopen(filename: *const c_char, flag: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

const RTLD_NOW: c_int = 2;
const STREAM_PLAYBACK: c_int = 0;
const FORMAT_FLOAT_LE: c_int = 14;
const ACCESS_RW_INTERLEAVED: c_int = 3;
/// Puffer-Latenz in µs.
const LATENCY_US: c_uint = 100_000;
/// Frames je Schreibvorgang (≈ 20 ms bei 48 kHz).
const CHUNK: usize = 1024;

type Pcm = *mut c_void;

struct Lib {
    open: unsafe extern "C" fn(*mut Pcm, *const c_char, c_int, c_int) -> c_int,
    set_params: unsafe extern "C" fn(Pcm, c_int, c_int, c_uint, c_uint, c_int, c_uint) -> c_int,
    writei: unsafe extern "C" fn(Pcm, *const c_void, c_ulong) -> c_long,
    recover: unsafe extern "C" fn(Pcm, c_int, c_int) -> c_int,
    stop: unsafe extern "C" fn(Pcm) -> c_int,
    close: unsafe extern "C" fn(Pcm) -> c_int,
    strerror: unsafe extern "C" fn(c_int) -> *const c_char,
}

/// Funktionszeiger aus einem `dlsym`-Ergebnis.
///
/// SAFETY: `F` muss ein Funktionszeiger mit der Signatur des Symbols sein.
unsafe fn cast<F: Copy>(p: *mut c_void) -> F {
    debug_assert_eq!(std::mem::size_of::<F>(), std::mem::size_of::<*mut c_void>());
    unsafe { std::mem::transmute_copy(&p) }
}

impl Lib {
    fn load() -> Result<Lib, String> {
        // SAFETY: dlopen/dlsym mit nullterminierten Namen; die Signaturen entsprechen
        // der ALSA-API (alsa/pcm.h). Die Bibliothek bleibt geladen.
        unsafe {
            let h = dlopen(c"libasound.so.2".as_ptr(), RTLD_NOW);
            if h.is_null() {
                return Err("libasound.so.2 nicht gefunden (ALSA)".into());
            }
            let sym = |name: &CStr| {
                let p = dlsym(h, name.as_ptr());
                if p.is_null() {
                    Err(format!("ALSA: {} fehlt", name.to_string_lossy()))
                } else {
                    Ok(p)
                }
            };
            Ok(Lib {
                open: cast(sym(c"snd_pcm_open")?),
                set_params: cast(sym(c"snd_pcm_set_params")?),
                writei: cast(sym(c"snd_pcm_writei")?),
                recover: cast(sym(c"snd_pcm_recover")?),
                stop: cast(sym(c"snd_pcm_drop")?),
                close: cast(sym(c"snd_pcm_close")?),
                strerror: cast(sym(c"snd_strerror")?),
            })
        }
    }

    fn error(&self, what: &str, err: c_int) -> String {
        // SAFETY: snd_strerror liefert einen statischen C-String.
        let msg = unsafe {
            let p = (self.strerror)(err);
            if p.is_null() {
                String::new()
            } else {
                CStr::from_ptr(p).to_string_lossy().into_owned()
            }
        };
        format!("ALSA {what}: {msg} ({err})")
    }
}

struct Device {
    lib: Lib,
    pcm: Pcm,
}

// SAFETY: Das PCM-Handle wird nur im Ausgabe-Thread benutzt.
unsafe impl Send for Device {}

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: Handle aus snd_pcm_open, nur hier geschlossen.
        unsafe {
            (self.lib.stop)(self.pcm);
            (self.lib.close)(self.pcm);
        }
    }
}

fn open_device(rate: u32) -> Result<Device, String> {
    let lib = Lib::load()?;
    let mut pcm: Pcm = std::ptr::null_mut();
    // SAFETY: Aufrufe nach alsa/pcm.h.
    unsafe {
        let e = (lib.open)(&mut pcm, c"default".as_ptr(), STREAM_PLAYBACK, 0);
        if e < 0 {
            return Err(lib.error("Öffnen", e));
        }
        let dev = Device { lib, pcm };
        let e = (dev.lib.set_params)(
            pcm,
            FORMAT_FLOAT_LE,
            ACCESS_RW_INTERLEAVED,
            2,
            rate,
            1,
            LATENCY_US,
        );
        if e < 0 {
            return Err(dev.lib.error("Format", e));
        }
        Ok(dev)
    }
}

fn run(dev: Device, shared: &Shared, alive: &AtomicBool) {
    let mut buf = vec![0.0f32; CHUNK * 2];
    while alive.load(Ordering::Relaxed) {
        shared.render(&mut buf);
        let mut done = 0usize;
        while done < CHUNK && alive.load(Ordering::Relaxed) {
            // SAFETY: `buf` enthält CHUNK Stereo-Frames; geschrieben wird der Rest ab `done`.
            let n = unsafe {
                (dev.lib.writei)(
                    dev.pcm,
                    buf[done * 2..].as_ptr() as *const c_void,
                    (CHUNK - done) as c_ulong,
                )
            };
            if n < 0 {
                // Unterlauf o. Ä.: wiederherstellen, sonst aufgeben.
                // SAFETY: wie oben.
                if unsafe { (dev.lib.recover)(dev.pcm, n as c_int, 1) } < 0 {
                    return;
                }
            } else {
                done += n as usize;
            }
        }
    }
}

pub fn open(rate: u32, shared: Arc<Shared>) -> Result<ThreadStream, String> {
    spawn_stream(shared, move || open_device(rate), run)
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    #[test]
    fn missing_library_is_an_error_not_a_crash() {
        let e = super::Lib::load().err().unwrap_or_default();
        assert!(e.contains("libasound"), "{e}");
    }
}
