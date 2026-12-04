//! DSP-Bausteine für den Finish-Schritt (Phase 2).
//!
//! `limiter` und `oversampler` stammen aus TIU Audio Leveler (eigenes Projekt,
//! MIT OR Apache-2.0) und sind unverändert bis auf Importpfade.

// Übernommener DSP-Code arbeitet bewusst mit Index-Schleifen (wie in TIU Audio Leveler).
#![allow(clippy::needless_range_loop)]

pub mod limiter;
pub mod oversampler;

pub use limiter::{LimiterParams, LimiterStats, TruePeakLimiter};
pub use oversampler::PeakOversampler;

/// Dezibel → linearer Faktor.
#[inline]
pub fn db_to_lin(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

/// Linearer Faktor → Dezibel (−∞ für 0).
#[inline]
pub fn lin_to_db(lin: f64) -> f64 {
    20.0 * lin.log10()
}
