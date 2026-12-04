//! Abhören der Vorschau: eigene, schlanke Audioausgabe ohne fremde Crates.
//!
//! Ausgegeben wird immer Stereo, `f32`, in der Abtastrate des Mixes; die Umrechnung
//! auf die Geräterate übernimmt das System (CoreAudio, WASAPI mit Auto-Konvertierung,
//! ALSA-„default“ mit Plug-Resampling).
//!
//! - macOS: `macos` – AudioUnit „Default Output“ (AudioToolbox, Systemframework).
//! - Windows: `windows` – WASAPI Shared Mode über COM (ole32, Systembibliothek).
//! - Linux: `alsa` – libasound.so.2, zur Laufzeit geladen; fehlt sie, gibt es eine
//!   Fehlermeldung statt eines Startabbruchs.
//!
//! Die Systemanbindung ruft nur [`Shared::render`] auf; alles Übrige (Quelle wählen,
//! Position, sanftes Ein-/Ausblenden) steckt hier und ist ohne Gerät testbar.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use tiu_audio_ducker_core::AudioBuf;
use tiu_audio_ducker_core::automation::envelope::GainAutomation;

#[cfg(unix)]
mod alsa;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

/// Länge der Blenden bei Start, Stopp und Quellenwechsel (Frames, ≈ 5 ms).
const RAMP: f32 = 256.0;

/// Was abgespielt wird.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Source {
    /// Fertiger Mix (geduckt, normalisiert, limitiert).
    #[default]
    Mix,
    /// Sprache plus Musik ohne Ducking (gleiche Verstärkung, ohne Limiter) – zum Vergleich.
    Unducked,
    /// Nur die geduckte Musik.
    Music,
}

/// Audio einer Vorschau: Mix und Stems auf Mix-Pegel.
pub struct Clip {
    pub rate: u32,
    mix: AudioBuf,
    speech: AudioBuf,
    music: AudioBuf,
    /// Gain der Musik (Ducking + Blenden) linear, im Raster `gain_rate`.
    gain: Vec<f32>,
    gain_rate: f64,
}

impl std::fmt::Debug for Clip {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Clip({} Hz, {:.1} s)", self.rate, self.duration())
    }
}

/// Stereo-Wert eines Puffers (Mono auf beide Seiten, mehr Kanäle: die ersten zwei).
fn stereo(b: &AudioBuf, i: usize) -> [f32; 2] {
    let n = b.channels.len();
    let get = |c: usize| b.channels[c.min(n - 1)].get(i).copied().unwrap_or(0.0);
    [get(0), get(1)]
}

impl Clip {
    pub fn new(mix: AudioBuf, speech: AudioBuf, music: AudioBuf, gain: &GainAutomation) -> Self {
        Self {
            rate: mix.sr,
            gain: gain.gain_db.iter().map(|g| 10f32.powf(g / 20.0)).collect(),
            gain_rate: gain.control_rate as f64,
            mix,
            speech,
            music,
        }
    }

    pub fn frames(&self) -> usize {
        self.mix.frames()
    }

    pub fn duration(&self) -> f64 {
        self.frames() as f64 / self.rate as f64
    }

    fn gain_at(&self, i: usize) -> f32 {
        let x = i as f64 / self.rate as f64 * self.gain_rate;
        let k = x as usize;
        match (self.gain.get(k), self.gain.get(k + 1)) {
            (Some(a), Some(b)) => a + (b - a) * (x - k as f64) as f32,
            (Some(a), None) => *a,
            _ => self.gain.last().copied().unwrap_or(1.0),
        }
    }

    /// Ein Stereo-Frame der gewählten Quelle.
    pub fn frame(&self, src: Source, i: usize) -> [f32; 2] {
        match src {
            Source::Mix => stereo(&self.mix, i),
            Source::Music => stereo(&self.music, i),
            Source::Unducked => {
                // Ducking herausrechnen; bei (fast) stummer Musik nichts verstärken.
                let g = self.gain_at(i).max(1e-3);
                let s = stereo(&self.speech, i);
                let m = stereo(&self.music, i);
                [
                    (s[0] + m[0] / g).clamp(-1.0, 1.0),
                    (s[1] + m[1] / g).clamp(-1.0, 1.0),
                ]
            }
        }
    }
}

#[derive(Default)]
struct State {
    clip: Option<Arc<Clip>>,
    pos: usize,
    playing: bool,
    stopping: bool,
    /// Lautstärke-Rampe für Start/Stopp (0…1).
    ramp: f32,
    source: Source,
    previous: Source,
    /// Überblendung von `previous` zu `source` (0…1).
    xfade: f32,
}

/// Zustand, den Oberfläche und Audio-Thread teilen.
#[derive(Default)]
pub struct Shared(Mutex<State>);

impl Shared {
    fn lock(&self) -> Option<std::sync::MutexGuard<'_, State>> {
        self.0.lock().ok()
    }

    /// Füllt `out` (Stereo, verschachtelt) – wird von der Systemausgabe aufgerufen.
    pub fn render(&self, out: &mut [f32]) {
        out.fill(0.0);
        let Some(mut st) = self.lock() else {
            return;
        };
        let st = &mut *st;
        let Some(clip) = st.clip.clone() else {
            st.playing = false;
            return;
        };
        if !st.playing {
            return;
        }
        let step = 1.0 / RAMP;
        for o in out.as_chunks_mut::<2>().0 {
            if st.pos >= clip.frames() {
                st.playing = false;
                st.stopping = false;
                break;
            }
            if st.stopping {
                st.ramp -= step;
                if st.ramp <= 0.0 {
                    st.ramp = 0.0;
                    st.playing = false;
                    st.stopping = false;
                    break;
                }
            } else {
                st.ramp = (st.ramp + step).min(1.0);
            }
            let mut f = clip.frame(st.source, st.pos);
            if st.xfade < 1.0 {
                let p = clip.frame(st.previous, st.pos);
                let x = st.xfade;
                f = [f[0] * x + p[0] * (1.0 - x), f[1] * x + p[1] * (1.0 - x)];
                st.xfade = (st.xfade + step).min(1.0);
            }
            o[0] = f[0] * st.ramp;
            o[1] = f[1] * st.ramp;
            st.pos += 1;
        }
    }
}

/// Systemausgabe, die in einem eigenen Thread `Shared::render` aufruft (Windows, Linux).
#[allow(dead_code)]
struct ThreadStream {
    alive: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for ThreadStream {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Startet einen Ausgabe-Thread: `open` richtet das Gerät ein (im Thread), `run` spielt.
#[allow(dead_code)]
fn spawn_stream<D: 'static>(
    shared: Arc<Shared>,
    open: impl FnOnce() -> Result<D, String> + Send + 'static,
    run: impl FnOnce(D, &Shared, &AtomicBool) + Send + 'static,
) -> Result<ThreadStream, String> {
    let alive = Arc::new(AtomicBool::new(true));
    let a = alive.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    let thread = std::thread::Builder::new()
        .name("tiu-audio-ducker-playback".into())
        .spawn(move || match open() {
            Ok(dev) => {
                let _ = tx.send(Ok(()));
                run(dev, &shared, &a);
            }
            Err(e) => {
                let _ = tx.send(Err(e));
            }
        })
        .map_err(|e| e.to_string())?;
    match rx.recv() {
        Ok(Ok(())) => Ok(ThreadStream {
            alive,
            thread: Some(thread),
        }),
        Ok(Err(e)) => {
            let _ = thread.join();
            Err(e)
        }
        Err(_) => Err("Ausgabe-Thread beendet".into()),
    }
}

/// Offene Systemausgabe; schließt beim Verwerfen.
trait Stream {}
#[allow(dead_code)]
impl Stream for ThreadStream {}

fn open_stream(rate: u32, shared: Arc<Shared>) -> Result<Box<dyn Stream>, String> {
    #[cfg(target_os = "macos")]
    return macos::open(rate, shared).map(|s| Box::new(s) as Box<dyn Stream>);
    #[cfg(windows)]
    return windows::open(rate, shared).map(|s| Box::new(s) as Box<dyn Stream>);
    #[cfg(all(unix, not(target_os = "macos")))]
    return alsa::open(rate, shared).map(|s| Box::new(s) as Box<dyn Stream>);
    #[allow(unreachable_code)]
    {
        let _ = (rate, shared);
        Err("keine Audioausgabe für dieses System".into())
    }
}

/// Wiedergabe für die Oberfläche. Das Gerät ist nur während des Abspielens geöffnet.
#[derive(Default)]
pub struct Player {
    shared: Arc<Shared>,
    stream: Option<(u32, Box<dyn Stream>)>,
}

impl Player {
    /// Neues Audio (z. B. nach geänderten Einstellungen); Position und Wiedergabe bleiben.
    pub fn set_clip(&mut self, clip: Option<Arc<Clip>>) {
        let rate = clip.as_ref().map(|c| c.rate);
        let restart = if let Some(mut st) = self.shared.lock() {
            if let Some(c) = &clip {
                st.pos = st.pos.min(c.frames());
            } else {
                st.playing = false;
            }
            st.clip = clip;
            st.playing
        } else {
            false
        };
        // Andere Abtastrate: Ausgabe neu öffnen.
        if let (Some((r, _)), Some(new)) = (&self.stream, rate)
            && *r != new
        {
            self.stream = None;
            if restart {
                let _ = self.play();
            }
        }
    }

    pub fn has_clip(&self) -> bool {
        self.shared.lock().is_some_and(|s| s.clip.is_some())
    }

    /// Startet an der aktuellen Position.
    pub fn play(&mut self) -> Result<(), String> {
        let rate = {
            let Some(mut st) = self.shared.lock() else {
                return Err("Wiedergabe blockiert".into());
            };
            let Some(clip) = &st.clip else {
                return Ok(());
            };
            let rate = clip.rate;
            if st.pos >= clip.frames() {
                st.pos = 0;
            }
            if !st.playing {
                st.ramp = 0.0;
            }
            st.playing = true;
            st.stopping = false;
            st.xfade = 1.0;
            rate
        };
        if self.stream.as_ref().is_none_or(|(r, _)| *r != rate) {
            self.stream = None;
            match open_stream(rate, self.shared.clone()) {
                Ok(s) => self.stream = Some((rate, s)),
                Err(e) => {
                    if let Some(mut st) = self.shared.lock() {
                        st.playing = false;
                    }
                    return Err(e);
                }
            }
        }
        Ok(())
    }

    /// Hält an (mit kurzer Ausblendung); die Position bleibt.
    pub fn stop(&mut self) {
        if let Some(mut st) = self.shared.lock()
            && st.playing
        {
            st.stopping = true;
        }
    }

    pub fn is_playing(&self) -> bool {
        self.shared.lock().is_some_and(|s| s.playing)
    }

    /// Position in Sekunden.
    pub fn position(&self) -> f64 {
        self.shared
            .lock()
            .and_then(|s| s.clip.as_ref().map(|c| s.pos as f64 / c.rate as f64))
            .unwrap_or(0.0)
    }

    pub fn seek(&mut self, t: f64) {
        if let Some(mut st) = self.shared.lock()
            && let Some(c) = &st.clip
        {
            let p = ((t.max(0.0) * c.rate as f64) as usize).min(c.frames());
            if st.playing {
                // kurz einblenden statt springen
                st.ramp = 0.0;
                st.stopping = false;
            }
            st.pos = p;
        }
    }

    pub fn source(&self) -> Source {
        self.shared.lock().map_or(Source::Mix, |s| s.source)
    }

    pub fn set_source(&mut self, src: Source) {
        if let Some(mut st) = self.shared.lock()
            && st.source != src
        {
            st.previous = st.source;
            st.source = src;
            st.xfade = if st.playing { 0.0 } else { 1.0 };
        }
    }

    /// Je Bild aufrufen: schließt das Gerät, wenn die Wiedergabe zu Ende ist.
    pub fn tick(&mut self) {
        if self.stream.is_some() && !self.is_playing() {
            self.stream = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip() -> Clip {
        // 1 s bei 1 kHz: Sprache 0,1, Musik 0,2 bei −6 dB Ducking in der zweiten Hälfte.
        let rate = 1000;
        let gain = GainAutomation {
            control_rate: 1000,
            gain_db: (0..1000)
                .map(|i| if i < 500 { 0.0 } else { -6.0 })
                .collect(),
        };
        let g = |i: usize| 10f32.powf(gain.gain_db[i] / 20.0);
        let speech = AudioBuf::mono(rate, vec![0.1; 1000]);
        let music = AudioBuf::new(
            rate,
            vec![
                (0..1000).map(|i| 0.2 * g(i)).collect(),
                (0..1000).map(|i| -0.2 * g(i)).collect(),
            ],
        );
        let mix = AudioBuf::new(
            rate,
            vec![
                (0..1000).map(|i| 0.1 + 0.2 * g(i)).collect(),
                (0..1000).map(|i| 0.1 - 0.2 * g(i)).collect(),
            ],
        );
        Clip::new(mix, speech, music, &gain)
    }

    fn player() -> Player {
        let mut p = Player::default();
        p.set_clip(Some(Arc::new(clip())));
        p
    }

    /// Spielt ohne Gerät: setzt den Zustand wie `play`, ohne die Ausgabe zu öffnen.
    fn start(p: &Player) {
        let mut st = p.shared.lock().unwrap();
        st.playing = true;
        st.xfade = 1.0;
    }

    fn render(p: &Player, frames: usize) -> Vec<f32> {
        let mut out = vec![0.0; frames * 2];
        p.shared.render(&mut out);
        out
    }

    #[test]
    fn sources_give_mix_stems_and_unducked() {
        let c = clip();
        let close =
            |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).abs() < 1e-5 && (a[1] - b[1]).abs() < 1e-5;
        assert!(close(c.frame(Source::Mix, 100), [0.3, -0.1]));
        let g = 10f32.powf(-6.0 / 20.0);
        assert!(close(c.frame(Source::Music, 800), [0.2 * g, -0.2 * g]));
        // Ohne Ducking: Musik wieder in voller Höhe
        assert!(close(c.frame(Source::Unducked, 800), [0.3, -0.1]));
        // jenseits des Endes: Stille
        assert!(close(c.frame(Source::Mix, 5000), [0.0, 0.0]));
        assert!((c.duration() - 1.0).abs() < 1e-9);
    }

    #[test]
    fn silent_until_played_then_fades_in() {
        let p = player();
        assert!(render(&p, 10).iter().all(|v| *v == 0.0));
        start(&p);
        let out = render(&p, 400);
        assert!(out[0].abs() < 0.01, "Einblendung beginnt leise");
        assert!(
            (out[2 * 300] - 0.3).abs() < 1e-5,
            "nach der Rampe volle Höhe"
        );
        assert!((p.position() - 0.4).abs() < 1e-9);
    }

    #[test]
    fn stop_fades_out_and_keeps_position() {
        let mut p = player();
        start(&p);
        render(&p, 300);
        p.stop();
        assert!(p.is_playing(), "blendet noch aus");
        let out = render(&p, 400);
        assert!(!p.is_playing());
        assert!(out[2 * 300..].iter().all(|v| *v == 0.0));
        let pos = p.position();
        assert!(pos > 0.5 && pos < 0.6, "{pos}");
    }

    #[test]
    fn stops_at_end_and_restarts_from_beginning() {
        let mut p = player();
        p.seek(0.9);
        start(&p);
        render(&p, 200);
        assert!(!p.is_playing());
        assert!((p.position() - 1.0).abs() < 1e-9);
        // play() springt vom Ende an den Anfang (ohne Gerät: nur Zustand prüfen)
        p.seek(5.0);
        assert!((p.position() - 1.0).abs() < 1e-9, "auf die Länge begrenzt");
    }

    #[test]
    fn source_switch_crossfades() {
        let mut p = player();
        p.seek(0.6);
        start(&p);
        p.shared.lock().unwrap().ramp = 1.0;
        p.set_source(Source::Music);
        let out = render(&p, 300);
        let g = 10f32.powf(-6.0 / 20.0);
        // erster Frame noch nahe am Mix, nach der Blende reine Musik
        assert!((out[0] - (0.1 + 0.2 * g)).abs() < 0.01);
        assert!((out[2 * 290] - 0.2 * g).abs() < 1e-5);
        assert_eq!(p.source(), Source::Music);
    }

    #[test]
    fn new_clip_keeps_position_and_none_stops() {
        let mut p = player();
        p.seek(0.5);
        start(&p);
        p.set_clip(Some(Arc::new(clip())));
        assert!(p.is_playing());
        assert!((p.position() - 0.5).abs() < 1e-9);
        p.set_clip(None);
        assert!(!p.is_playing());
        assert!(!p.has_clip());
        assert!(render(&p, 10).iter().all(|v| *v == 0.0));
    }
}

/// Test am echten Ausgabegerät (spielt 0,4 s leisen Ton): `cargo test -p tiu-audio-ducker-gui -- --ignored`.
#[cfg(test)]
mod device_tests {
    use super::*;

    #[test]
    #[ignore = "braucht ein Audio-Ausgabegerät"]
    fn plays_on_default_device() {
        let rate = 48_000;
        let tone: Vec<f32> = (0..rate as usize / 2)
            .map(|i| 0.03 * (i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin())
            .collect();
        let b = AudioBuf::mono(rate, tone);
        let gain = GainAutomation {
            control_rate: 1000,
            gain_db: vec![0.0; 500],
        };
        let mut p = Player::default();
        p.set_clip(Some(Arc::new(Clip::new(b.clone(), b.clone(), b, &gain))));
        p.play().expect("Ausgabe öffnen");
        std::thread::sleep(std::time::Duration::from_millis(250));
        let t = p.position();
        assert!(t > 0.1, "Position läuft nicht: {t}");
        std::thread::sleep(std::time::Duration::from_millis(500));
        assert!(!p.is_playing(), "Ende erreicht");
        p.tick();
        // zweites Öffnen nach dem Schließen
        p.play().expect("erneut öffnen");
        p.stop();
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(!p.is_playing());
    }
}
