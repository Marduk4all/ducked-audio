//! macOS: AudioUnit „Default Output“ aus AudioToolbox (Systemframework, ab macOS 10.11).
//! Das System ruft `render_cb` im eigenen Echtzeit-Thread auf; die Abtastrate des
//! Stroms wandelt die AudioUnit selbst auf die Geräterate um.

use std::ffi::c_void;
use std::sync::Arc;

use super::{Shared, Stream};

type OsStatus = i32;
type AudioUnit = *mut c_void;

#[repr(C)]
struct AudioComponentDescription {
    component_type: u32,
    component_sub_type: u32,
    component_manufacturer: u32,
    component_flags: u32,
    component_flags_mask: u32,
}

#[repr(C)]
struct AudioStreamBasicDescription {
    sample_rate: f64,
    format_id: u32,
    format_flags: u32,
    bytes_per_packet: u32,
    frames_per_packet: u32,
    bytes_per_frame: u32,
    channels_per_frame: u32,
    bits_per_channel: u32,
    reserved: u32,
}

#[repr(C)]
struct AudioBuffer {
    number_channels: u32,
    data_byte_size: u32,
    data: *mut c_void,
}

#[repr(C)]
struct AudioBufferList {
    number_buffers: u32,
    buffers: [AudioBuffer; 1],
}

type RenderProc = unsafe extern "C" fn(
    *mut c_void,
    *mut u32,
    *const c_void,
    u32,
    u32,
    *mut AudioBufferList,
) -> OsStatus;

#[repr(C)]
struct RenderCallback {
    input_proc: RenderProc,
    input_proc_ref_con: *mut c_void,
}

#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {
    fn AudioComponentFindNext(
        component: *mut c_void,
        desc: *const AudioComponentDescription,
    ) -> *mut c_void;
    fn AudioComponentInstanceNew(component: *mut c_void, out: *mut AudioUnit) -> OsStatus;
    fn AudioComponentInstanceDispose(unit: AudioUnit) -> OsStatus;
    fn AudioUnitSetProperty(
        unit: AudioUnit,
        id: u32,
        scope: u32,
        element: u32,
        data: *const c_void,
        size: u32,
    ) -> OsStatus;
    fn AudioUnitInitialize(unit: AudioUnit) -> OsStatus;
    fn AudioUnitUninitialize(unit: AudioUnit) -> OsStatus;
    fn AudioOutputUnitStart(unit: AudioUnit) -> OsStatus;
    fn AudioOutputUnitStop(unit: AudioUnit) -> OsStatus;
}

const fn fourcc(s: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*s)
}

const PROPERTY_STREAM_FORMAT: u32 = 8;
const PROPERTY_SET_RENDER_CALLBACK: u32 = 23;
const SCOPE_INPUT: u32 = 1;
const FORMAT_FLAG_FLOAT_PACKED: u32 = 1 | 8;

unsafe extern "C" fn render_cb(
    ref_con: *mut c_void,
    _flags: *mut u32,
    _time: *const c_void,
    _bus: u32,
    frames: u32,
    data: *mut AudioBufferList,
) -> OsStatus {
    // SAFETY: `ref_con` zeigt auf das `Arc<Shared>` aus `open`, das erst nach dem
    // Anhalten und Freigeben der AudioUnit verworfen wird; `data` stellt das System.
    unsafe {
        let shared = &*(ref_con as *const Arc<Shared>);
        if data.is_null() || (*data).number_buffers == 0 {
            return 0;
        }
        let b = &mut (*data).buffers[0];
        if b.data.is_null() {
            return 0;
        }
        let n = (b.data_byte_size as usize / 4).min(frames as usize * 2);
        let out = std::slice::from_raw_parts_mut(b.data as *mut f32, n);
        shared.render(out);
    }
    0
}

pub struct CoreAudioStream {
    unit: AudioUnit,
    ref_con: *mut Arc<Shared>,
}

// SAFETY: Die AudioUnit wird nur über ihre (thread-sicheren) C-Funktionen angesprochen.
unsafe impl Send for CoreAudioStream {}

impl Stream for CoreAudioStream {}

impl Drop for CoreAudioStream {
    fn drop(&mut self) {
        // SAFETY: erst anhalten und freigeben, dann den Zeiger für den Callback verwerfen.
        unsafe {
            AudioOutputUnitStop(self.unit);
            AudioUnitUninitialize(self.unit);
            AudioComponentInstanceDispose(self.unit);
            drop(Box::from_raw(self.ref_con));
        }
    }
}

fn check(what: &str, st: OsStatus) -> Result<(), String> {
    if st == 0 {
        Ok(())
    } else {
        Err(format!("CoreAudio {what}: Status {st}"))
    }
}

pub fn open(rate: u32, shared: Arc<Shared>) -> Result<CoreAudioStream, String> {
    let desc = AudioComponentDescription {
        component_type: fourcc(b"auou"),
        component_sub_type: fourcc(b"def "),
        component_manufacturer: fourcc(b"appl"),
        component_flags: 0,
        component_flags_mask: 0,
    };
    // SAFETY: Aufrufe nach der Dokumentation von AudioToolbox; Zeiger leben lange genug.
    unsafe {
        let comp = AudioComponentFindNext(std::ptr::null_mut(), &desc);
        if comp.is_null() {
            return Err("kein Audio-Ausgabegerät".into());
        }
        let mut unit: AudioUnit = std::ptr::null_mut();
        check("Öffnen", AudioComponentInstanceNew(comp, &mut unit))?;
        let ref_con = Box::into_raw(Box::new(shared));
        // Ab hier räumt `Drop` auf, auch bei Fehlern.
        let stream = CoreAudioStream { unit, ref_con };
        let fmt = AudioStreamBasicDescription {
            sample_rate: rate as f64,
            format_id: fourcc(b"lpcm"),
            format_flags: FORMAT_FLAG_FLOAT_PACKED,
            bytes_per_packet: 8,
            frames_per_packet: 1,
            bytes_per_frame: 8,
            channels_per_frame: 2,
            bits_per_channel: 32,
            reserved: 0,
        };
        check(
            "Format",
            AudioUnitSetProperty(
                unit,
                PROPERTY_STREAM_FORMAT,
                SCOPE_INPUT,
                0,
                &fmt as *const _ as *const c_void,
                std::mem::size_of::<AudioStreamBasicDescription>() as u32,
            ),
        )?;
        let cb = RenderCallback {
            input_proc: render_cb,
            input_proc_ref_con: ref_con as *mut c_void,
        };
        check(
            "Callback",
            AudioUnitSetProperty(
                unit,
                PROPERTY_SET_RENDER_CALLBACK,
                SCOPE_INPUT,
                0,
                &cb as *const _ as *const c_void,
                std::mem::size_of::<RenderCallback>() as u32,
            ),
        )?;
        check("Initialisieren", AudioUnitInitialize(unit))?;
        check("Start", AudioOutputUnitStart(unit))?;
        Ok(stream)
    }
}
