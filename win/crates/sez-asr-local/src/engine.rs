//! The local engine behind whichever model the user picked.

use crate::tiny::TinyTranscriber;
use crate::{AsrModel, LocalTranscriber, LocalTranscriberError, ModelStore, OnText};
use sez_core::{SezError, Transcriber};

/// One loaded local model. Clones share it.
#[derive(Clone)]
pub enum LocalEngine {
    Ctc(LocalTranscriber),
    Tiny(TinyTranscriber),
}

impl LocalEngine {
    /// Loads the downloaded `model`.
    ///
    /// # Errors
    ///
    /// Returns why the engine did not start: a missing, damaged or unreadable file.
    ///
    /// # Panics
    ///
    /// Panics when called outside a Tokio runtime (see [`LocalTranscriber::new`]).
    pub fn load(store: &ModelStore, model: AsrModel) -> Result<Self, LocalTranscriberError> {
        if model == AsrModel::TinyRuEn {
            return TinyTranscriber::load(store).map(Self::Tiny);
        }
        let missing = LocalTranscriberError::MissingOutput("a model file");
        let (Some(onnx), Some(vocab)) = (store.onnx_path(), store.vocab_path()) else {
            return Err(missing);
        };
        LocalTranscriber::new(onnx, vocab, model).map(Self::Ctc)
    }

    /// Hands over the recording as it is captured. Never waits for the model.
    pub fn feed(&self, samples: &[i16]) {
        match self {
            Self::Ctc(engine) => engine.feed(samples),
            Self::Tiny(engine) => engine.feed(samples),
        }
    }

    /// Where the words go while the user is still speaking.
    pub fn set_on_text(&self, on_text: OnText) {
        match self {
            Self::Ctc(engine) => engine.set_on_text(on_text),
            Self::Tiny(engine) => engine.set_on_text(on_text),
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
        match self {
            Self::Ctc(engine) => engine.transcribe(samples).await,
            Self::Tiny(engine) => engine.transcribe_recording(samples).await,
        }
    }
}

#[async_trait::async_trait]
impl Transcriber for LocalEngine {
    fn warmup(&self) {
        match self {
            Self::Ctc(engine) => engine.warmup(),
            Self::Tiny(engine) => engine.warmup(),
        }
    }

    async fn transcribe(&self, samples: &[i16]) -> Result<String, SezError> {
        match self {
            Self::Ctc(engine) => Transcriber::transcribe(engine, samples).await,
            Self::Tiny(engine) => Transcriber::transcribe(engine, samples).await,
        }
    }
}
