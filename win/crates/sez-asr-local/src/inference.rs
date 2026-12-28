use crate::{
    chunker, growing::LivePace, stream::StreamTake, AsrModel, CtcDecoder, OnText, Vocab, VocabError,
};
use ort::{session::Session, value::Tensor};
use sez_core::{SezError, Transcriber};
use std::{
    path::Path,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex, MutexGuard, PoisonError,
    },
    time::Instant,
};
use thiserror::Error;
use tokio::runtime::Handle;

const PREPROCESSOR: &[u8] = include_bytes!("../resources/gigaam_v3_conv.onnx");
const WARMUP_SAMPLES: usize = 8_000;

/// Repacking the int8 weights into the engine's own layout costs ~300 MB for the life of
/// the session and buys no speed here (measured on the Mac, same model and runtime).
///
/// Threads that sleep instead of spinning between steps: while the user speaks the model runs
/// again and again, and the other apps need the processor too.
const SESSION_CONFIG: &[(&str, &str)] = &[
    ("session.disable_prepacking", "1"),
    ("session.intra_op.allow_spinning", "0"),
];

fn session_builder() -> Result<ort::session::builder::SessionBuilder, ort::Error> {
    SESSION_CONFIG.iter().try_fold(
        Session::builder()?.with_intra_threads(threads())?,
        |builder, (key, value)| builder.with_config_entry(key, value),
    )
}

/// The fast cores only, as on the Mac: a step waits for its slowest thread. Half the logical
/// processors is the physical cores on most x86 machines, and past four little is gained.
pub(crate) fn threads() -> usize {
    std::thread::available_parallelism().map_or(1, |count| (count.get() / 2).clamp(1, 4))
}

/// How far the streamed take may fall short of the recording the microphone returned before it
/// is thrown away. The stream and the recording are resampled separately, so their lengths
/// differ by the filter delay and a partial block; 0.25 s covers that and nothing a listener
/// would notice missing.
pub(crate) const STREAM_COVERAGE_SLACK: usize = 4_000;

/// Failures returned by the local transcription adapter.
#[derive(Debug, Error)]
pub enum LocalTranscriberError {
    /// ONNX Runtime failed to initialize, load a model, or run inference.
    #[error(transparent)]
    Ort(#[from] ort::Error),
    /// The token table could not be read or parsed.
    #[error(transparent)]
    Vocab(#[from] VocabError),
    /// A model did not return an output required by the two-stage pipeline.
    #[error("local model did not return {0}")]
    MissingOutput(&'static str),
    /// The acoustic output was not a valid `[1, time, vocab]` tensor.
    #[error("unexpected local model output: {0}")]
    UnexpectedOutput(String),
    /// A previous panic poisoned the inference lock.
    #[error("local inference lock was poisoned")]
    LockPoisoned,
    /// The light engine could not load its files or recognize the audio.
    #[error("TinyASR: {0}")]
    Tiny(String),
}

impl From<LocalTranscriberError> for SezError {
    fn from(error: LocalTranscriberError) -> Self {
        Self::Other(error.to_string())
    }
}

struct Sessions {
    preprocessor: Session,
    acoustic_model: Session,
}

struct Inner {
    sessions: Mutex<Sessions>,
    vocab: Vocab,
    /// Filled by [`LocalTranscriber::feed`] from the capture thread, emptied by the drain.
    /// Appending is all that happens under this lock: waiting for inference there would stop
    /// the capture ring from being drained and cost the recording its samples.
    inbox: Mutex<Inbox>,
    /// The dictation being recorded right now. The lock is held for the whole drain, which is
    /// what keeps the chunks in the order they were spoken.
    take: Mutex<Take>,
    /// One drain in flight at a time: samples arrive every few milliseconds, a chunk takes
    /// seconds, and a task per block would pile up behind the take lock.
    draining: AtomicBool,
    /// Chunks streamed in the current take, for the log line alone.
    streamed_chunks: AtomicUsize,
    pace: Mutex<LivePace>,
    on_text: Mutex<Option<OnText>>,
}

/// Samples on their way to the take they belong to. The number tells the drain that a new
/// take began, so opening one does not wait for the model to finish with the previous.
#[derive(Default)]
struct Inbox {
    take: u64,
    samples: Vec<i16>,
}

/// The dictation being recorded, and its number in the [`Inbox`].
struct Take {
    number: u64,
    stream: StreamTake<LocalTranscriberError>,
}

/// Two-stage ONNX Runtime local transcription adapter.
#[derive(Clone)]
pub struct LocalTranscriber {
    inner: Arc<Inner>,
    runtime: Handle,
}

impl LocalTranscriber {
    /// Loads the embedded preprocessor and the downloaded acoustic model.
    ///
    /// # Panics
    ///
    /// Panics when called outside a Tokio runtime. The captured runtime handle
    /// is required for the synchronous, fire-and-forget [`Transcriber::warmup`].
    pub fn new(
        model_path: impl AsRef<Path>,
        vocab_path: impl AsRef<Path>,
        model: AsrModel,
    ) -> Result<Self, LocalTranscriberError> {
        let runtime = Handle::current();
        let vocab = model.vocab(vocab_path.as_ref())?;
        ort::init().commit()?;
        let preprocessor = session_builder()?.commit_from_memory(PREPROCESSOR)?;
        let acoustic_model = session_builder()?.commit_from_file(model_path)?;

        Ok(Self {
            inner: Arc::new(Inner {
                sessions: Mutex::new(Sessions {
                    preprocessor,
                    acoustic_model,
                }),
                inbox: Mutex::default(),
                take: Mutex::new(Take {
                    number: 0,
                    stream: StreamTake::new(&vocab),
                }),
                vocab,
                draining: AtomicBool::new(false),
                streamed_chunks: AtomicUsize::new(0),
                pace: Mutex::default(),
                on_text: Mutex::new(None),
            }),
            runtime,
        })
    }

    /// Hands the recording to the model as it is captured. Runs on the thread that drains the
    /// capture ring, so it only appends: the chunks are transcribed on the blocking pool.
    pub fn feed(&self, samples: &[i16]) {
        if samples.is_empty() {
            return;
        }
        lock(&self.inner.inbox).samples.extend_from_slice(samples);
        self.schedule_drain();
    }

    /// Where the words go while the user is still speaking.
    pub fn set_on_text(&self, on_text: OnText) {
        *lock(&self.inner.on_text) = Some(on_text);
    }

    /// Opens a take. Whatever the previous one left is dropped here, so a dictation the user
    /// cancelled cannot leak its words into the next one.
    fn start_stream(&self) {
        let mut inbox = lock(&self.inner.inbox);
        inbox.take += 1;
        inbox.samples.clear();
    }

    /// Moves what the microphone delivered into the take, opening a new one when its number
    /// changed. Returns how many samples were moved.
    fn collect(&self, take: &mut Take) -> usize {
        let (number, queued) = {
            let mut inbox = lock(&self.inner.inbox);
            (inbox.take, std::mem::take(&mut inbox.samples))
        };
        if number != take.number {
            take.number = number;
            take.stream.start();
            self.inner.streamed_chunks.store(0, Ordering::Release);
        }
        if take.stream.is_open() {
            take.stream.append(&waveform(&queued));
        }
        queued.len()
    }

    fn schedule_drain(&self) {
        if self.inner.draining.swap(true, Ordering::AcqRel) {
            return;
        }
        let transcriber = self.clone();
        self.runtime.spawn_blocking(move || {
            transcriber.drain_ready_chunks();
            transcriber.inner.draining.store(false, Ordering::Release);
        });
    }

    /// Transcribes every chunk the take has completed so far, then reads the one being
    /// spoken. The inbox is picked up again after each pass, because a pass takes time and the
    /// microphone keeps recording.
    fn drain_ready_chunks(&self) {
        let mut take = lock(&self.inner.take);
        while self.collect(&mut take) > 0 && take.stream.is_open() {
            take.stream.transcribe_ready(|chunk| {
                let started = Instant::now();
                let result = self.run_locked(chunk);
                let n = self.inner.streamed_chunks.fetch_add(1, Ordering::AcqRel) + 1;
                crate::log(&format!(
                    "stream chunk n={n} audio={} infer={}ms",
                    seconds(chunk.len()),
                    started.elapsed().as_millis()
                ));
                result
            });
            self.read_live(&mut take);
        }
    }

    fn read_live(&self, take: &mut Take) {
        if lock(&self.inner.pace).is_off() {
            return;
        }
        let mut heard = 0;
        let started = Instant::now();
        let live = take.stream.read_live(|chunk| {
            heard += chunk.len();
            self.run_locked(chunk)
        });
        let Some(live) = live else { return };
        let mut pace = lock(&self.inner.pace);
        pace.record(heard, started.elapsed());
        if pace.is_off() {
            crate::log(&format!(
                "live reading off: {}ms for {}",
                started.elapsed().as_millis(),
                seconds(heard)
            ));
        }
        drop(pace);
        // A take the user has already replaced must not write into the new one's pill.
        if lock(&self.inner.inbox).take == take.number {
            if let Some(on_text) = lock(&self.inner.on_text).clone() {
                on_text(live);
            }
        }
    }

    /// The transcript of the take that just ended, or `None` when the stream cannot answer for
    /// it and the caller has to run the whole recording through the batch path.
    fn finish_stream(&self, recorded: usize) -> Result<Option<String>, LocalTranscriberError> {
        let mut take = lock(&self.inner.take);
        self.collect(&mut take);
        if !take.stream.is_open() {
            crate::log(&format!(
                "stream fallback reason=not_open recorded={recorded}"
            ));
            return Ok(None);
        }

        // The stream is only trusted when it saw the whole take. A microphone that was never
        // tapped, or one whose stream broke halfway, must not silently swallow the middle of a
        // dictation: the caller still has every sample and can transcribe them all.
        let fed = take.stream.fed();
        if fed + STREAM_COVERAGE_SLACK < recorded {
            take.stream.discard();
            crate::log(&format!(
                "stream fallback reason=coverage fed={fed} recorded={recorded}"
            ));
            return Ok(None);
        }

        let unread = take.stream.unread();
        let mut tail_samples = 0_usize;
        let mut infer = std::time::Duration::ZERO;
        let text = take.stream.finish(|chunk| {
            let started = Instant::now();
            let result = self.run_locked(chunk);
            infer += started.elapsed();
            tail_samples += chunk.len();
            result
        })?;
        crate::log(&format!(
            "stream finish fed={fed} recorded={recorded} unread={} read={} infer={}ms",
            seconds(unread),
            seconds(tail_samples),
            infer.as_millis()
        ));
        Ok(Some(text))
    }

    fn run_locked(&self, waveform: &[f32]) -> Result<Vec<usize>, LocalTranscriberError> {
        let mut sessions = self
            .inner
            .sessions
            .lock()
            .map_err(|_| LocalTranscriberError::LockPoisoned)?;
        Self::best_path(&mut sessions, waveform)
    }

    /// Transcribes PCM16 mono 16 kHz samples through the local model pipeline.
    pub async fn transcribe(&self, samples: &[i16]) -> Result<String, LocalTranscriberError> {
        self.transcribe_sync(samples)
    }

    fn transcribe_sync(&self, samples: &[i16]) -> Result<String, LocalTranscriberError> {
        if samples.is_empty() {
            return Ok(String::new());
        }

        let waveform = waveform(samples);

        let mut sessions = self
            .inner
            .sessions
            .lock()
            .map_err(|_| LocalTranscriberError::LockPoisoned)?;

        // One buffer past the length the model was trained on comes back as mush, so long
        // audio is cut at silences and run piece by piece. A failing piece fails the take:
        // half a transcript is worse than an error the caller can retry.
        let started = Instant::now();
        let mut parts = Vec::new();
        let mut chunks = 0_usize;
        for chunk in chunker::split(&waveform) {
            chunks += 1;
            let path = Self::best_path(&mut sessions, &waveform[chunk])?;
            let vocab = &self.inner.vocab;
            let text = CtcDecoder::decode_path(&path, &vocab.tokens, vocab.blank_id);
            if !text.is_empty() {
                parts.push(text);
            }
        }
        crate::log(&format!(
            "batch transcribe audio={} chunks={chunks} infer={}ms",
            seconds(waveform.len()),
            started.elapsed().as_millis()
        ));
        Ok(parts.join(" "))
    }

    /// One pass through the ONNX pipeline: the best token of every 40 ms frame. The caller
    /// guarantees the buffer fits the model.
    fn best_path(
        sessions: &mut Sessions,
        waveform: &[f32],
    ) -> Result<Vec<usize>, LocalTranscriberError> {
        let sample_count = waveform.len();
        let waveforms = Tensor::from_array(([1_usize, sample_count], waveform.to_vec()))?;
        let waveform_lengths = Tensor::from_array((
            [1_usize],
            vec![i64::try_from(sample_count).map_err(|_| {
                LocalTranscriberError::UnexpectedOutput("sample count overflow".to_owned())
            })?],
        ))?;

        let Sessions {
            preprocessor,
            acoustic_model,
        } = sessions;
        let preprocessed = preprocessor.run(ort::inputs![
            "waveforms" => waveforms,
            "waveforms_lens" => waveform_lengths,
        ])?;
        let features = preprocessed
            .get("features")
            .ok_or(LocalTranscriberError::MissingOutput("features"))?;
        let feature_lengths = preprocessed
            .get("features_lens")
            .ok_or(LocalTranscriberError::MissingOutput("features_lens"))?;

        let acoustic = acoustic_model.run(ort::inputs![
            "features" => features,
            "feature_lengths" => feature_lengths,
        ])?;
        let log_probs = acoustic
            .get("log_probs")
            .ok_or(LocalTranscriberError::MissingOutput("log_probs"))?;
        let (shape, flat) = log_probs.try_extract_tensor::<f32>()?;
        if shape.len() != 3 {
            return Err(LocalTranscriberError::UnexpectedOutput(format!(
                "log_probs shape {shape}"
            )));
        }
        let time_steps = usize::try_from(shape[1]).map_err(|_| {
            LocalTranscriberError::UnexpectedOutput(format!("log_probs shape {shape}"))
        })?;
        let vocab_size = usize::try_from(shape[2]).map_err(|_| {
            LocalTranscriberError::UnexpectedOutput(format!("log_probs shape {shape}"))
        })?;
        let required = time_steps.checked_mul(vocab_size).ok_or_else(|| {
            LocalTranscriberError::UnexpectedOutput(format!("log_probs shape {shape}"))
        })?;
        if flat.len() < required {
            return Err(LocalTranscriberError::UnexpectedOutput(format!(
                "log_probs data {}",
                flat.len()
            )));
        }

        Ok(flat[..required]
            .chunks_exact(vocab_size)
            .filter_map(CtcDecoder::argmax)
            .collect())
    }
}

/// Sample count as seconds for the log, at the 16 kHz the pipeline runs at.
pub(crate) fn seconds(samples: usize) -> String {
    format!("{:.1}s", samples as f64 / 16_000.0)
}

/// PCM16 as the model wants it, normalized to `[-1, 1]`.
pub(crate) fn waveform(samples: &[i16]) -> Vec<f32> {
    samples
        .iter()
        .map(|&sample| f32::from(sample) / 32_768.0)
        .collect()
}

/// A panic inside inference poisons the take and inbox locks, but leaves plain buffers behind
/// them: a dictation is worth more than the poison flag, so the guard is recovered.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[async_trait::async_trait]
impl Transcriber for LocalTranscriber {
    fn warmup(&self) {
        // The coordinator calls this once per dictation, right after the microphone starts, so
        // this is where the take opens: samples fed from now on belong to it.
        self.start_stream();
        let transcriber = self.clone();
        self.runtime.spawn(async move {
            let silence = vec![0_i16; WARMUP_SAMPLES];
            let _ = transcriber.transcribe(&silence).await;
        });
    }

    async fn transcribe(&self, samples: &[i16]) -> Result<String, SezError> {
        // A tapped microphone has already run everything but the tail through the model while
        // the user was speaking. Without the tap, or when the stream fell short of the
        // recording, this is the whole take in one go, as it was before streaming.
        if let Some(text) = self.finish_stream(samples.len())? {
            return Ok(text);
        }
        LocalTranscriber::transcribe(self, samples)
            .await
            .map_err(Into::into)
    }
}

#[cfg(test)]
mod session_tests {
    use super::SESSION_CONFIG;

    /// Mac `GigaAmTranscriber.sessionConfig`: repacking the int8 weights costs ~300 MB for
    /// the life of the session and buys no speed here.
    #[test]
    fn sessions_skip_weight_prepacking() {
        assert!(SESSION_CONFIG.contains(&("session.disable_prepacking", "1")));
    }
}
