//! The light streaming engine (macOS `TinyAsrTranscriber`): words appear while the user speaks.
//!
//! The library recognizes one language at a time and returns nothing for speech in another,
//! so the language is detected from the audio. The first detection opens the session; it is
//! checked again for [`SETTLE_SAMPLES`] more, and a changed answer reopens the session and
//! replays the take. At the end the whole take is checked once more.
//!
//! A session borrows the loaded models, so both live on one thread of their own, and the
//! messages to it keep the takes in order.

use crate::inference::{lock, seconds, waveform, LocalTranscriberError, STREAM_COVERAGE_SLACK};
use crate::{LiveText, ModelStore, OnText};
use sez_core::{SezError, Transcriber};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tinyasr::{lid, Event, Models, Options, Session, Transcription, Word, DEFAULT_BEAM};
use tokio::sync::oneshot;

/// Recognition languages offered by the app. The pack also knows Ukrainian, but short
/// Russian phrases are too easily taken for it.
const LANGUAGES: [&str; 2] = ["ru", "en"];
/// Shorter audio gives an unreliable language.
const DETECTION_SAMPLES: usize = 12_800; // 0.8 s @ 16 kHz
const SETTLE_SAMPLES: usize = 32_000; // 2 s
/// How sure the final check must be to throw away what the user has been reading.
const OVERRULE_CONFIDENCE: f32 = 0.7;

type Reply = oneshot::Sender<Result<String, LocalTranscriberError>>;

enum Message {
    /// A dictation with this number begins; the previous one is over.
    Start(u64),
    Feed(Vec<i16>),
    /// The dictation ended, and this is what the microphone recorded.
    Finish(Vec<i16>, Reply),
    /// A finished recording, apart from the dictation.
    Recording(Vec<i16>, Reply),
}

#[derive(Default)]
struct Shared {
    /// The number of the newest dictation.
    take: AtomicU64,
    on_text: Mutex<Option<OnText>>,
}

/// Handle on the engine's thread. The thread ends with the last clone.
#[derive(Clone)]
pub struct TinyTranscriber {
    messages: Sender<Message>,
    shared: Arc<Shared>,
}

impl TinyTranscriber {
    /// Starts the engine on the downloaded files and waits until they are loaded.
    ///
    /// # Errors
    ///
    /// Returns which file is missing or damaged.
    pub fn load(store: &ModelStore) -> Result<Self, LocalTranscriberError> {
        let file = |suffix: &str| {
            store
                .path_ending_with(suffix)
                .ok_or_else(|| failed(format!("no {suffix} file")))
        };
        let files = [file(".tzf")?, file("vad.onnx")?, file("lid.bin")?];
        let shared = Arc::new(Shared::default());
        let (messages, inbox) = channel();
        let (loaded, ready) = channel();
        let worker_shared = Arc::clone(&shared);
        std::thread::Builder::new()
            .name("tinyasr".to_owned())
            .spawn(move || {
                let engine = match Engine::load(&files) {
                    Ok(engine) => engine,
                    Err(error) => {
                        let _ = loaded.send(Err(error));
                        return;
                    }
                };
                let _ = loaded.send(Ok(()));
                // A panic costs the take it happened in, not every dictation after it.
                while catch_unwind(AssertUnwindSafe(|| engine.serve(&inbox, &worker_shared)))
                    .is_err()
                {
                    crate::log("tiny engine panicked");
                }
            })
            .map_err(failed)?;
        ready.recv().map_err(failed)??;
        Ok(Self { messages, shared })
    }

    pub fn set_on_text(&self, on_text: OnText) {
        *lock(&self.shared.on_text) = Some(on_text);
    }

    /// Hands over the recording as it is captured. Never waits for the model.
    pub fn feed(&self, samples: &[i16]) {
        if !samples.is_empty() {
            let _ = self.messages.send(Message::Feed(samples.to_vec()));
        }
    }

    /// Transcribes a finished recording, apart from the dictation being recorded.
    ///
    /// # Errors
    ///
    /// Returns the engine's failure.
    pub async fn transcribe_recording(
        &self,
        samples: &[i16],
    ) -> Result<String, LocalTranscriberError> {
        self.ask(|reply| Message::Recording(samples.to_vec(), reply))
            .await
            .map_err(failed)?
    }

    /// [`TinyTranscriber::transcribe_recording`] outside async code.
    ///
    /// # Errors
    ///
    /// Returns the engine's failure.
    pub fn transcribe_blocking(&self, samples: &[i16]) -> Result<String, LocalTranscriberError> {
        self.ask(|reply| Message::Recording(samples.to_vec(), reply))
            .blocking_recv()
            .map_err(failed)?
    }

    /// The reply fails when the engine's thread is gone or gave the message up.
    fn ask(
        &self,
        message: impl FnOnce(Reply) -> Message,
    ) -> oneshot::Receiver<Result<String, LocalTranscriberError>> {
        let (reply, answer) = oneshot::channel();
        let _ = self.messages.send(message(reply));
        answer
    }
}

#[async_trait::async_trait]
impl Transcriber for TinyTranscriber {
    /// The coordinator calls this once per dictation, right after the microphone starts.
    fn warmup(&self) {
        let take = self.shared.take.fetch_add(1, Ordering::AcqRel) + 1;
        let _ = self.messages.send(Message::Start(take));
    }

    async fn transcribe(&self, samples: &[i16]) -> Result<String, SezError> {
        self.ask(|reply| Message::Finish(samples.to_vec(), reply))
            .await
            .map_err(failed)?
            .map_err(Into::into)
    }
}

fn failed(error: impl std::fmt::Display) -> LocalTranscriberError {
    LocalTranscriberError::Tiny(error.to_string())
}

/// Which offered language is spoken, and how sure the detector is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Detection {
    pub language: &'static str,
    pub confidence: f32,
}

/// The live session's language stands unless the whole take clearly says otherwise.
pub fn final_language(
    live: Option<&'static str>,
    detection: Option<Detection>,
) -> Option<&'static str> {
    match (live, detection) {
        (Some(live), Some(heard)) if heard.confidence < OVERRULE_CONFIDENCE => Some(live),
        (_, Some(heard)) => Some(heard.language),
        (live, None) => live,
    }
}

/// The engine writes "..." where the speaker seems cut off mid-thought. Letting go of
/// the key is the end of the phrase.
pub fn closed(text: &str) -> String {
    ["...", "…"]
        .iter()
        .find_map(|ellipsis| text.strip_suffix(ellipsis))
        .map_or_else(|| text.to_owned(), |phrase| format!("{phrase}."))
}

/// `join` means the word is written without a space before it.
fn append(words: &[Word], text: &mut String) {
    for word in words {
        if !text.is_empty() && !word.join {
            text.push(' ');
        }
        text.push_str(&word.text);
    }
}

/// The take's text as the events build it up.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Transcript {
    committed: String,
    pending: Vec<Word>,
}

impl Transcript {
    pub fn apply(&mut self, events: Vec<Event>) {
        for event in events {
            match event {
                Event::Commit(words) => {
                    append(&words, &mut self.committed);
                    self.pending.clear();
                }
                Event::Replace(words) => {
                    self.committed.clear();
                    append(&words, &mut self.committed);
                }
                Event::Partial { open, tail } => self.pending = [open, tail].concat(),
                Event::Eou { .. } => {}
            }
        }
    }

    pub fn live(&self) -> LiveText {
        let mut whole = self.committed.clone();
        append(&self.pending, &mut whole);
        LiveText {
            tentative: whole.split_off(self.committed.len()),
            stable: whole,
        }
    }

    /// Everything said. After `finish` the library has committed every word.
    fn text(&self) -> String {
        let live = self.live();
        closed(&(live.stable + &live.tentative))
    }
}

/// The loaded recognizer and language detector.
struct Engine {
    models: Models,
    detector: lid::Model,
}

/// The dictation being recorded.
struct Take<'m> {
    number: u64,
    audio: Vec<f32>,
    pushed: usize,
    session: Option<(&'static str, Session<'m>)>,
    settled_at: Option<usize>,
    transcript: Transcript,
}

impl Engine {
    fn load([recognizer, vad, detector]: &[PathBuf; 3]) -> Result<Self, LocalTranscriberError> {
        let mut models = Models::load_file(recognizer, vad).map_err(failed)?;
        models.set_threads(threads());
        let mut detector = lid::Model::from_file(detector).map_err(failed)?;
        let vad = std::fs::read(vad).map_err(failed)?;
        detector.set_vad(&vad).map_err(failed)?;
        Ok(Self { models, detector })
    }

    fn serve(&self, inbox: &Receiver<Message>, shared: &Shared) {
        let mut take: Option<Take> = None;
        let mut next = None;
        while let Some(message) = next.take().or_else(|| inbox.recv().ok()) {
            match message {
                Message::Start(number) => take = Some(Take::new(number)),
                Message::Feed(mut samples) => {
                    // The microphone delivers every few milliseconds; take all there is.
                    while let Ok(message) = inbox.try_recv() {
                        match message {
                            Message::Feed(more) => samples.extend(more),
                            other => {
                                next = Some(other);
                                break;
                            }
                        }
                    }
                    if let Some(take) = &mut take {
                        self.recognize_new(take, &samples, shared);
                    }
                }
                Message::Finish(samples, reply) => {
                    let _ = reply.send(self.finish(take.take(), &samples));
                }
                Message::Recording(samples, reply) => {
                    let _ = reply.send(self.recognize(&waveform(&samples), None));
                }
            }
        }
    }

    fn recognize_new<'m>(&'m self, take: &mut Take<'m>, samples: &[i16], shared: &Shared) {
        take.audio.extend(waveform(samples));
        self.choose_language(take);
        let Some((_, session)) = &mut take.session else {
            return;
        };
        let events = session.push(&take.audio[take.pushed..]);
        take.pushed = take.audio.len();
        let before = take.transcript.clone();
        take.transcript.apply(events);
        // A take the user has already replaced must not write into the new one's pill.
        if take.transcript != before && shared.take.load(Ordering::Acquire) == take.number {
            if let Some(on_text) = lock(&shared.on_text).clone() {
                on_text(take.transcript.live());
            }
        }
    }

    fn choose_language<'m>(&'m self, take: &mut Take<'m>) {
        if take.audio.len() < DETECTION_SAMPLES
            || take.settled_at.is_some_and(|end| take.audio.len() > end)
        {
            return;
        }
        let Some(heard) = self.detect(&take.audio) else {
            return;
        };
        take.settled_at
            .get_or_insert(take.audio.len() + SETTLE_SAMPLES);
        if take.session.as_ref().map(|(language, _)| *language) == Some(heard.language) {
            return;
        }
        match Session::new(&self.models, heard.language, Options::default()) {
            Ok(session) => {
                take.session = Some((heard.language, session));
                take.transcript = Transcript::default();
                take.pushed = 0;
            }
            Err(error) => crate::log(&format!("tiny session failed: {error}")),
        }
    }

    fn finish(
        &self,
        take: Option<Take>,
        recorded: &[i16],
    ) -> Result<String, LocalTranscriberError> {
        let started = Instant::now();
        // A tap that missed part of the recording must not swallow the middle of a dictation:
        // the recording itself has every sample.
        let Some(mut take) =
            take.filter(|take| take.audio.len() + STREAM_COVERAGE_SLACK >= recorded.len())
        else {
            crate::log(&format!("tiny fallback recorded={}", recorded.len()));
            return self.recognize(&waveform(recorded), None);
        };
        let live = take.session.as_ref().map(|(language, _)| *language);
        let Some(language) = final_language(live, self.detect(&take.audio)) else {
            return Ok(String::new());
        };
        let text = match take.session {
            Some((live, mut session)) if live == language => {
                take.transcript
                    .apply(session.push(&take.audio[take.pushed..]));
                take.transcript.apply(session.finish());
                take.transcript.text()
            }
            _ => String::new(),
        };
        let text = if text.is_empty() {
            self.recognize(&take.audio, Some(language))?
        } else {
            text
        };
        crate::log(&format!(
            "tiny finish audio={} language={language} took={}ms",
            seconds(take.audio.len()),
            started.elapsed().as_millis()
        ));
        Ok(text)
    }

    /// The full-context pass over finished audio. Detection can miss on a word or two, and the
    /// wrong language gives no text at all: then the other one is tried.
    fn recognize(
        &self,
        audio: &[f32],
        language: Option<&'static str>,
    ) -> Result<String, LocalTranscriberError> {
        let Some(first) = language.or_else(|| Some(self.detect(audio)?.language)) else {
            return Ok(String::new());
        };
        let others = LANGUAGES.into_iter().filter(|other| *other != first);
        for language in std::iter::once(first).chain(others) {
            let mut file =
                Transcription::new(&self.models, language, DEFAULT_BEAM).map_err(failed)?;
            file.push(audio);
            file.finish();
            let mut text = String::new();
            for words in file {
                append(&words, &mut text);
            }
            if !text.is_empty() {
                return Ok(closed(&text));
            }
        }
        Ok(String::new())
    }

    /// None when there is no speech.
    fn detect(&self, audio: &[f32]) -> Option<Detection> {
        if audio.is_empty() {
            return None;
        }
        let (code, confidence) = self.detector.detect(audio, &LANGUAGES)?;
        let language = LANGUAGES.into_iter().find(|language| *language == code)?;
        Some(Detection {
            language,
            confidence,
        })
    }
}

impl Take<'_> {
    fn new(number: u64) -> Self {
        Self {
            number,
            audio: Vec::new(),
            pushed: 0,
            session: None,
            settled_at: None,
            transcript: Transcript::default(),
        }
    }
}

/// Half the logical processors is the physical cores on most x86 machines, and more than four
/// threads gain nothing on a model this small.
fn threads() -> usize {
    std::thread::available_parallelism().map_or(1, |count| (count.get() / 2).clamp(1, 4))
}
