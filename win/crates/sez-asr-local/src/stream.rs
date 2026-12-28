//! One dictation transcribed while it is still being recorded.
//!
//! The recording is cut into chunks by [`StreamCutter`], and every chunk whose end is already
//! decided goes through the model at once, so releasing the hotkey costs the tail alone
//! instead of the whole take. The tail itself is read while it grows ([`GrowingReading`]).

use crate::chunker::StreamCutter;
use crate::growing::GrowingReading;
use crate::{CtcDecoder, LiveText, Vocab};
use std::time::Instant;

/// What one take accumulates between its first sample and the release of the hotkey.
///
/// The caller holds this behind a lock and hands it the inference callback, which is how the
/// chunks reach the model in the order they were spoken: a drain that arrives while another
/// one is running waits, then picks up the samples the first one did not have yet.
///
/// The callback returns the best token of every frame.
pub struct StreamTake<E> {
    vocab: Vocab,
    cutter: StreamCutter,
    /// The chunk being spoken, read while it is spoken.
    reading: GrowingReading,
    /// What the HUD showed last, to tell settled words from new ones.
    shown: String,
    parts: Vec<String>,
    /// The first chunk that failed. It fails the whole take: half a transcript silently
    /// missing its middle is worse than none, and the caller keeps the audio and the reason so
    /// the user can run it again.
    failure: Option<E>,
    fed: usize,
    open: bool,
}

impl<E> StreamTake<E> {
    /// A closed take with the shipped chunk limit.
    pub fn new(vocab: &Vocab) -> Self {
        Self::with_cutter(vocab, StreamCutter::new())
    }

    /// [`StreamTake::new`] over a cutter with test-sized limits.
    pub fn with_cutter(vocab: &Vocab, cutter: StreamCutter) -> Self {
        Self {
            reading: GrowingReading::new(vocab),
            vocab: vocab.clone(),
            shown: String::new(),
            cutter,
            parts: Vec::new(),
            failure: None,
            fed: 0,
            open: false,
        }
    }

    /// Opens a take, discarding whatever the previous one left behind.
    pub fn start(&mut self) {
        self.discard();
        self.open = true;
    }

    /// Whether a take is being recorded right now.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// How many samples this take has seen. The caller compares it against the recording the
    /// microphone returned: a stream that did not cover the take must not be trusted.
    pub fn fed(&self) -> usize {
        self.fed
    }

    /// Buffers samples captured since the last call. No inference happens here: this runs on
    /// the thread that drains the capture ring.
    pub fn append(&mut self, samples: &[f32]) {
        self.fed += samples.len();
        self.cutter.append(samples);
        self.reading.hear(samples);
    }

    /// Transcribes every chunk the take has completed so far, oldest first. Stops at the first
    /// failure and keeps it for [`StreamTake::finish`].
    pub fn transcribe_ready(&mut self, mut read: impl FnMut(&[f32]) -> Result<Vec<usize>, E>) {
        if !self.open || self.failure.is_some() {
            return;
        }
        while let Some(chunk) = self.cutter.next_chunk() {
            self.start_reading();
            self.reading.hear(self.cutter.pending());
            match read(&chunk) {
                Ok(path) => self.push(&path),
                Err(error) => {
                    self.failure = Some(error);
                    return;
                }
            }
        }
    }

    /// Reads the chunk being spoken as far as it goes, when there is something new in it.
    /// Returns the take's text for the HUD. A failure here is not the take's: the release
    /// reads the audio again.
    pub fn read_live(
        &mut self,
        read: impl FnMut(&[f32]) -> Result<Vec<usize>, E>,
    ) -> Option<LiveText> {
        if !self.open || self.failure.is_some() || !self.reading.wants_update(self.cutter.pending())
        {
            return None;
        }
        let started = Instant::now();
        self.reading.update(self.cutter.pending(), read).ok()?;
        self.reading.took_seconds(started.elapsed().as_secs_f64());
        let current = self.text(&self.reading.latest().path);
        let live = LiveText::reading(&self.parts.join(" "), &self.shown, &current);
        self.shown = current;
        Some(live)
    }

    /// Samples of the chunk being spoken that no reading covers yet.
    pub fn unread(&self) -> usize {
        self.cutter
            .pending()
            .len()
            .saturating_sub(self.reading.latest().count)
    }

    /// Closes the take and returns its transcript: the chunks already done plus the tail, which
    /// is what is left once the recording stops and is never longer than one chunk.
    ///
    /// # Errors
    ///
    /// Returns the failure of the first chunk that did not make it through the model, or the
    /// failure of the tail. Neither returns partial text.
    pub fn finish(
        &mut self,
        mut read: impl FnMut(&[f32]) -> Result<Vec<usize>, E>,
    ) -> Result<String, E> {
        self.transcribe_ready(&mut read);
        let result = self.finish_open(read);
        self.discard();
        result
    }

    fn finish_open(
        &mut self,
        read: impl FnMut(&[f32]) -> Result<Vec<usize>, E>,
    ) -> Result<String, E> {
        if let Some(failure) = self.failure.take() {
            return Err(failure);
        }

        // A take released exactly on a chunk boundary has no tail, and an empty buffer is not
        // something the model is asked to swallow.
        if !self.cutter.pending().is_empty() {
            let path = self.reading.finish(self.cutter.pending(), read)?;
            self.push(&path);
        }
        Ok(self.parts.join(" "))
    }

    fn push(&mut self, path: &[usize]) {
        let text = self.text(path);
        if !text.is_empty() {
            self.parts.push(text);
        }
    }

    fn text(&self, path: &[usize]) -> String {
        CtcDecoder::decode_path(path, &self.vocab.tokens, self.vocab.blank_id)
    }

    fn start_reading(&mut self) {
        self.reading.reset();
        self.shown.clear();
    }

    /// Drops the take without transcribing anything left in it.
    pub fn discard(&mut self) {
        self.cutter.take_rest();
        self.start_reading();
        self.parts.clear();
        self.failure = None;
        self.fed = 0;
        self.open = false;
    }
}

#[cfg(test)]
mod tests {
    use super::{LiveText, StreamCutter, StreamTake, Vocab};

    /// Loud enough that no probe window reads as silence, so the cuts land on the limit and
    /// the chunk boundaries are predictable.
    fn speech(count: usize) -> Vec<f32> {
        (0..count)
            .map(|index| {
                (0.4 * (2.0 * std::f64::consts::PI * 220.0 * index as f64 / 16_000.0).sin()) as f32
            })
            .collect()
    }

    /// Token `n` is the word `part{n}`; 0 is blank.
    fn vocab() -> Vocab {
        Vocab {
            tokens: (0..10).map(|n| format!("▁part{n}")).collect(),
            blank_id: 0,
        }
    }

    fn take() -> StreamTake<String> {
        StreamTake::with_cutter(&vocab(), StreamCutter::with_limits(1_000, 250))
    }

    #[test]
    fn chunks_reach_the_model_in_the_order_they_were_spoken() {
        let mut take = take();
        let samples = speech(2_500);
        let mut seen = Vec::new();

        take.start();
        for block in samples.chunks(300) {
            take.append(block);
            take.transcribe_ready(|chunk| {
                seen.push(chunk.len());
                Ok(vec![seen.len()])
            });
        }
        let text = take
            .finish(|chunk| {
                seen.push(chunk.len());
                Ok(vec![seen.len()])
            })
            .expect("no chunk failed");

        assert_eq!(seen, vec![1_000, 1_000, 500]);
        assert_eq!(text, "part1 part2 part3");
    }

    #[test]
    fn nothing_runs_before_a_chunk_is_certain() {
        let mut take = take();
        let mut runs = 0;

        take.start();
        take.append(&speech(1_000));
        take.transcribe_ready(|_| {
            runs += 1;
            Ok(Vec::new())
        });

        assert_eq!(runs, 0);
        assert_eq!(take.fed(), 1_000);
    }

    #[test]
    fn a_failed_chunk_fails_the_take_with_its_own_cause_and_no_partial_text() {
        let mut take = take();
        let mut runs = 0;

        take.start();
        take.append(&speech(3_500));
        take.transcribe_ready(|_| {
            runs += 1;
            if runs == 2 {
                Err("broadcast an axis by a dimension other than 1".to_owned())
            } else {
                Ok(vec![1])
            }
        });
        let result = take.finish(|_| Ok(vec![2]));

        // The third chunk was ready and was not run, and the tail did not replace the error.
        assert_eq!(runs, 2);
        assert_eq!(
            result,
            Err("broadcast an axis by a dimension other than 1".to_owned())
        );
    }

    #[test]
    fn a_new_take_keeps_nothing_of_the_one_before_it() {
        let mut take = take();

        take.start();
        take.append(&speech(1_500));
        take.transcribe_ready(|_| Ok(vec![1]));
        take.start();
        take.append(&speech(400));
        let text = take
            .finish(|chunk| {
                assert_eq!(chunk.len(), 400);
                Ok(vec![2])
            })
            .expect("no chunk failed");

        assert_eq!(text, "part2");
        assert!(!take.is_open());
    }

    /// The words show while they are spoken, and a release after a pause reads nothing.
    #[test]
    fn the_chunk_being_spoken_is_shown_and_not_read_again() {
        let mut take =
            StreamTake::<String>::with_cutter(&vocab(), StreamCutter::with_limits(100_000, 20_000));
        take.start();
        take.append(&speech(8_000));
        let live = take.read_live(|_| Ok(vec![1, 0]));
        assert_eq!(live, Some(LiveText::reading("", "", "part1")));
        assert_eq!(take.read_live(|_| Ok(vec![9])), None);

        take.append(&speech(8_000));
        take.append(&[0.0; 3_200]);
        let live = take.read_live(|_| Ok(vec![1, 0, 2, 0]));
        assert_eq!(live, Some(LiveText::reading("", "part1", "part1 part2")));

        take.append(&[0.0; 1_600]);
        let text = take.finish(|_| Err("read again".to_owned()));
        assert_eq!(text, Ok("part1 part2".to_owned()));
    }

    /// A failed live reading costs the words on screen only.
    #[test]
    fn a_failed_live_reading_does_not_fail_the_take() {
        let mut take =
            StreamTake::<String>::with_cutter(&vocab(), StreamCutter::with_limits(100_000, 20_000));
        take.start();
        take.append(&speech(8_000));
        assert_eq!(take.read_live(|_| Err("busy".to_owned())), None);
        assert_eq!(take.finish(|_| Ok(vec![3])), Ok("part3".to_owned()));
    }
}
