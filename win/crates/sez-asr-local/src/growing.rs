//! The reading of a chunk that is still being spoken (macOS `GrowingReading`). It feeds the
//! words on the HUD, and it is why the text is there when the key is released.
//!
//! The model reads whole utterances, and half a minute costs over a second. So:
//! - each step reads only the new audio plus some speech before it, and the two readings are
//!   joined between two words both agree on;
//! - at a pause the step looks 10 s back, and its result, `base`, is what later steps build on;
//! - between pauses a step looks 6 s back from `base`, and only the next step replaces it.
//!
//! The release then needs one short reading, or none after a pause.

use crate::chunker::{rms, PROBE_WINDOW, SILENCE_RMS};
use crate::{CtcDecoder, Vocab};
use std::time::Duration;

/// One frame of the model's output: 40 ms.
pub const SAMPLES_PER_FRAME: usize = 640;
/// Frames read again so that the new words have speech before them.
pub const SOLID_OVERLAP: usize = 250; // 10 s
const QUICK_OVERLAP: usize = 150; // 6 s
const PAUSE: usize = PROBE_WINDOW; // 200 ms
/// A pause is this much quieter than the loudest speech: a noisy room never gets under
/// the absolute threshold.
const RELATIVE_QUIET: f32 = 0.1;
/// New audio needed before the next update.
const MINIMUM_STEP: usize = 6_400; // 0.4 s @ 16 kHz
/// Speech without a pause moves `base` too, or every step would grow.
pub const LONGEST_STEP: usize = 5 * 16_000;
/// macOS `SilenceGate`: audio whose every 30 ms, with the microphone's constant offset
/// removed, stays under -50 dBFS holds no speech. A whisper sits near -43 dBFS.
const NEAR_SILENT_DBFS: f32 = -50.0;
const NEAR_SILENT_WINDOW: usize = 480;

/// The best token of every frame, and how many samples of the chunk they cover.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reading {
    pub path: Vec<usize>,
    pub count: usize,
}

/// See the module documentation.
pub struct GrowingReading {
    blank: usize,
    /// Whether a token begins a word. A seam inside a word would glue two spellings of it.
    word_starts: Vec<bool>,
    base: Reading,
    latest: Reading,
    loudest: f32,
    step: usize,
}

impl GrowingReading {
    pub fn new(vocab: &Vocab) -> Self {
        Self {
            blank: vocab.blank_id,
            word_starts: vocab
                .tokens
                .iter()
                .map(|token| token.starts_with(CtcDecoder::SPACE_MARKER))
                .collect(),
            base: Reading::default(),
            latest: Reading::default(),
            loudest: 0.0,
            step: MINIMUM_STEP,
        }
    }

    /// Starts over for the next chunk.
    pub fn reset(&mut self) {
        self.base = Reading::default();
        self.latest = Reading::default();
        self.loudest = 0.0;
        self.step = MINIMUM_STEP;
    }

    pub fn base(&self) -> &Reading {
        &self.base
    }

    pub fn latest(&self) -> &Reading {
        &self.latest
    }

    /// `new` is what was just added to the chunk.
    pub fn hear(&mut self, new: &[f32]) {
        for window in new.chunks(PAUSE) {
            self.loudest = self.loudest.max(rms(window));
        }
    }

    /// Something was said since the last update, and either enough of it or a pause came.
    pub fn wants_update(&self, chunk: &[f32]) -> bool {
        if self.loudest < SILENCE_RMS {
            return false;
        }
        if self.is_paused(chunk) {
            return !self.is_quiet(&chunk[self.base.count.min(chunk.len())..]);
        }
        chunk.len().saturating_sub(self.latest.count) >= self.step
    }

    /// An update that took `seconds` earns a pause twice as long, so the updates never take
    /// more than a third of the engine.
    pub fn took_seconds(&mut self, seconds: f64) {
        self.step = MINIMUM_STEP.max((seconds * 2.0 * 16_000.0) as usize);
    }

    /// `read` returns the best token per frame.
    ///
    /// # Errors
    ///
    /// Returns the failure of `read`; the readings stay as they were.
    pub fn update<E>(
        &mut self,
        chunk: &[f32],
        read: impl FnMut(&[f32]) -> Result<Vec<usize>, E>,
    ) -> Result<(), E> {
        let solid =
            self.is_paused(chunk) || chunk.len().saturating_sub(self.base.count) >= LONGEST_STEP;
        self.extend(chunk, solid, read)
    }

    fn extend<E>(
        &mut self,
        chunk: &[f32],
        solid: bool,
        mut read: impl FnMut(&[f32]) -> Result<Vec<usize>, E>,
    ) -> Result<(), E> {
        let overlap = if solid { SOLID_OVERLAP } else { QUICK_OVERLAP };
        let from = self.base.path.len().saturating_sub(overlap);
        // The model may round the frame count up, so the last frame can start past the audio.
        let new = read(&chunk[(from * SAMPLES_PER_FRAME).min(chunk.len())..])?;
        let path = if from == 0 {
            new
        } else if let Some(seam) = self.seam(from, &new) {
            [&self.base.path[..seam], &new[seam - from..]].concat()
        } else {
            read(chunk)?
        };
        self.latest = Reading {
            path,
            count: chunk.len(),
        };
        if solid {
            self.base = self.latest.clone();
        }
        Ok(())
    }

    /// The reading of the finished chunk.
    ///
    /// # Errors
    ///
    /// Returns the failure of `read`.
    pub fn finish<E>(
        &mut self,
        chunk: &[f32],
        mut read: impl FnMut(&[f32]) -> Result<Vec<usize>, E>,
    ) -> Result<Vec<usize>, E> {
        if !self.is_complete(chunk, &mut read)? {
            self.extend(chunk, false, read)?;
        }
        Ok(self.latest.path.clone())
    }

    /// No word followed the last update. Loudness alone cannot tell that, since a last word
    /// may be whispered, so unless the rest is silent, `read` listens to it.
    fn is_complete<E>(
        &self,
        chunk: &[f32],
        read: &mut impl FnMut(&[f32]) -> Result<Vec<usize>, E>,
    ) -> Result<bool, E> {
        if self.latest.count == 0 {
            return Ok(false);
        }
        if self.latest.count >= chunk.len() {
            return Ok(true);
        }
        if !self.is_quiet(&chunk[self.latest.count..]) {
            return Ok(false);
        }
        let rest = &chunk[self.latest.count.saturating_sub(PAUSE)..];
        if is_near_silent(rest) {
            return Ok(true);
        }
        Ok(read(rest)?.iter().all(|&token| token == self.blank))
    }

    fn is_paused(&self, chunk: &[f32]) -> bool {
        chunk.len() >= PAUSE && self.is_quiet(&chunk[chunk.len() - PAUSE..])
    }

    fn is_quiet(&self, samples: &[f32]) -> bool {
        let limit = SILENCE_RMS.max(self.loudest * RELATIVE_QUIET);
        samples.chunks(PAUSE).all(|window| rms(window) < limit)
    }

    /// The frame to switch readings at: silent in both, between the same two words, and as
    /// close as possible to the middle of the overlap, where both know the context best.
    fn seam(&self, from: usize, new: &[usize]) -> Option<usize> {
        let shared = (self.base.path.len() - from).min(new.len());
        let old = &self.base.path[from..from + shared];
        let new = &new[..shared];
        let word = |token: &&usize| **token != self.blank;
        let margin = shared / 5;
        (margin..(shared - margin).max(margin))
            .filter(|&frame| {
                let next = old[frame..].iter().find(word);
                old[frame] == self.blank
                    && new[frame] == self.blank
                    && next.is_some_and(|&token| {
                        self.word_starts.get(token).copied().unwrap_or_default()
                    })
                    && next == new[frame..].iter().find(word)
                    && old[..frame].iter().rev().find(word) == new[..frame].iter().rev().find(word)
            })
            .min_by_key(|frame| frame.abs_diff(shared / 2))
            .map(|frame| from + frame)
    }
}

fn is_near_silent(samples: &[f32]) -> bool {
    samples.chunks(NEAR_SILENT_WINDOW).all(|window| {
        let count = window.len() as f32;
        let mean = window.iter().sum::<f32>() / count;
        let power = window.iter().map(|s| (s - mean).powi(2)).sum::<f32>() / count;
        10.0 * power.log10() < NEAR_SILENT_DBFS
    })
}

/// Turns live reading off on a computer too slow for it. There an update still running at the
/// release costs more than live text saves, so the tail alone is read, as before it existed.
#[derive(Debug, Default)]
pub struct LivePace {
    slow_in_a_row: u8,
}

impl LivePace {
    /// Reading one second of speech may take this long: three times an Apple M4.
    const SLOWEST: f64 = 0.15;
    /// Shorter readings are mostly the fixed cost of a run.
    const SHORTEST: usize = 32_000; // 2 s
    /// One busy moment is not a slow computer.
    const PATIENCE: u8 = 3;

    pub fn is_off(&self) -> bool {
        self.slow_in_a_row >= Self::PATIENCE
    }

    /// An update read `samples` of audio in `took`.
    pub fn record(&mut self, samples: usize, took: Duration) {
        if self.is_off() || samples < Self::SHORTEST {
            return;
        }
        let slow = took.as_secs_f64() > samples as f64 / 16_000.0 * Self::SLOWEST;
        self.slow_in_a_row = if slow { self.slow_in_a_row + 1 } else { 0 };
    }
}

#[cfg(test)]
mod tests {
    use super::LivePace;
    use std::time::Duration;

    #[test]
    fn only_a_steadily_slow_computer_loses_live_reading() {
        let mut pace = LivePace::default();
        let (slow, fast) = (Duration::from_millis(600), Duration::from_millis(100));
        for took in [slow, slow, fast, slow, slow] {
            pace.record(32_000, took);
        }
        pace.record(6_400, slow);
        assert!(!pace.is_off());
        pace.record(32_000, slow);
        assert!(pace.is_off());
        pace.record(32_000, fast);
        assert!(pace.is_off());
    }
}
