//! Interner Audiopuffer: planar, `f32`, Wertebereich nominell [-1, 1].

#[derive(Clone, Debug, PartialEq)]
pub struct AudioBuf {
    pub sr: u32,
    /// Ein `Vec` pro Kanal, alle gleich lang.
    pub channels: Vec<Vec<f32>>,
}

impl AudioBuf {
    /// Erzeugt einen Puffer; alle Kanäle müssen gleich lang sein.
    pub fn new(sr: u32, channels: Vec<Vec<f32>>) -> Self {
        assert!(!channels.is_empty(), "mindestens ein Kanal");
        let n = channels[0].len();
        assert!(
            channels.iter().all(|c| c.len() == n),
            "Kanäle ungleich lang"
        );
        Self { sr, channels }
    }

    pub fn silent(sr: u32, num_channels: usize, frames: usize) -> Self {
        Self::new(sr, vec![vec![0.0; frames]; num_channels])
    }

    pub fn mono(sr: u32, samples: Vec<f32>) -> Self {
        Self::new(sr, vec![samples])
    }

    pub fn frames(&self) -> usize {
        self.channels[0].len()
    }

    pub fn num_channels(&self) -> usize {
        self.channels.len()
    }

    pub fn duration(&self) -> f64 {
        self.frames() as f64 / self.sr as f64
    }

    /// Mittelwert aller Kanäle (für die Analyse).
    pub fn to_mono(&self) -> Vec<f32> {
        if self.num_channels() == 1 {
            return self.channels[0].clone();
        }
        let k = 1.0 / self.num_channels() as f32;
        (0..self.frames())
            .map(|i| self.channels.iter().map(|c| c[i]).sum::<f32>() * k)
            .collect()
    }

    /// Wandelt in 1 oder 2 Kanäle: Mono → Stereo dupliziert, Stereo → Mono mittelt.
    pub fn with_channels(&self, n: usize) -> AudioBuf {
        assert!(n == 1 || n == 2, "nur Mono oder Stereo");
        match (self.num_channels(), n) {
            (a, b) if a == b => self.clone(),
            (1, 2) => AudioBuf::new(
                self.sr,
                vec![self.channels[0].clone(), self.channels[0].clone()],
            ),
            (_, 1) => AudioBuf::mono(self.sr, self.to_mono()),
            (a, b) => unreachable!("{a} → {b} Kanäle nicht unterstützt"),
        }
    }

    /// Verlängert mit Stille oder kürzt auf `frames`.
    pub fn resize(&mut self, frames: usize) {
        self.channels.iter_mut().for_each(|c| c.resize(frames, 0.0));
    }

    pub fn peak(&self) -> f32 {
        self.channels
            .iter()
            .flatten()
            .fold(0.0f32, |m, v| m.max(v.abs()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_conversion() {
        let m = AudioBuf::mono(48_000, vec![0.5, -0.5]);
        let s = m.with_channels(2);
        assert_eq!(s.channels, vec![vec![0.5, -0.5], vec![0.5, -0.5]]);
        let st = AudioBuf::new(48_000, vec![vec![1.0, 0.0], vec![0.0, 1.0]]);
        assert_eq!(st.with_channels(1).channels, vec![vec![0.5, 0.5]]);
        assert_eq!(st.with_channels(2), st);
    }

    #[test]
    fn resize_and_duration() {
        let mut b = AudioBuf::silent(1000, 2, 500);
        assert_eq!(b.duration(), 0.5);
        b.resize(1500);
        assert_eq!(b.frames(), 1500);
        b.resize(10);
        assert_eq!(b.frames(), 10);
    }

    #[test]
    #[should_panic(expected = "ungleich")]
    fn rejects_ragged_channels() {
        AudioBuf::new(1000, vec![vec![0.0; 3], vec![0.0; 4]]);
    }
}
