//! DSP-Kern des TIU Audio Duckers.

pub mod align;
pub mod analysis;
pub mod audio;
pub mod automation;
pub mod dsp;
pub mod finish;
pub mod pipeline;
pub mod preset;
pub mod qa;
pub mod render;
pub mod resample;
pub mod wav;

#[cfg(any(test, feature = "testsignals"))]
pub mod testsignals;

pub use audio::AudioBuf;
