//! The macOS `TinyAsrTranscriptTests` and `TinyAsrIntegrationTests`.
#![cfg(feature = "local-inference")]

use sez_asr_local::tiny::{closed, final_language, Detection, TinyTranscriber, Transcript};
use sez_asr_local::{AsrModel, LiveText, ModelStore};
use sez_core::Transcriber;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tinyasr::{Event, Word};

fn word(text: &str, join: bool) -> Word {
    Word {
        text: text.to_owned(),
        start: 0.0,
        end: 0.0,
        join,
    }
}

fn live(stable: &str, tentative: &str) -> LiveText {
    LiveText {
        stable: stable.to_owned(),
        tentative: tentative.to_owned(),
    }
}

#[test]
fn a_partial_is_replaced_and_a_commit_stays() {
    let mut transcript = Transcript::default();
    transcript.apply(vec![Event::Partial {
        open: vec![word("Спроси", false)],
        tail: vec![word("вер", false)],
    }]);
    assert_eq!(transcript.live(), live("", "Спроси вер"));
    transcript.apply(vec![
        Event::Commit(vec![word("Спроси", false), word(",", true)]),
        Event::Eou { at: 1.2, p: 0.9 },
        Event::Partial {
            open: vec![word("где", false)],
            tail: vec![],
        },
    ]);
    assert_eq!(transcript.live(), live("Спроси,", " где"));
}

#[test]
fn the_trailing_ellipsis_becomes_a_full_stop() {
    assert_eq!(closed("Я уже ему написал..."), "Я уже ему написал.");
    assert_eq!(closed("Я уже ему написал…"), "Я уже ему написал.");
    assert_eq!(closed("Ну… ладно"), "Ну… ладно");
    assert_eq!(closed(""), "");
}

#[test]
fn only_a_confident_check_overrules_the_live_language() {
    let heard = |language, confidence| {
        Some(Detection {
            language,
            confidence,
        })
    };
    assert_eq!(final_language(Some("ru"), heard("en", 0.5)), Some("ru"));
    assert_eq!(final_language(Some("ru"), heard("en", 0.9)), Some("en"));
    assert_eq!(final_language(None, heard("en", 0.1)), Some("en"));
    assert_eq!(final_language(Some("ru"), None), Some("ru"));
    assert_eq!(final_language(None, None), None);
}

/// The real engine. `SEZISH_TINY_MODELS` is the folder with the three model files; the speech
/// is `ru.wav` and `en.wav` (PCM16, mono, 16 kHz) in `SEZISH_TINY_SPEECH`. Skips without them.
fn engine() -> Option<TinyTranscriber> {
    let root = PathBuf::from(std::env::var_os("SEZISH_TINY_MODELS")?);
    let store = ModelStore::for_model(AsrModel::TinyRuEn, Some(root));
    assert!(store.is_ready(), "model files missing or of a wrong size");
    Some(TinyTranscriber::load(&store).expect("the model should load"))
}

fn speech(name: &str) -> Option<Vec<i16>> {
    let path = PathBuf::from(std::env::var_os("SEZISH_TINY_SPEECH")?).join(name);
    let bytes = std::fs::read(path).expect("speech file");
    let data = bytes.windows(4).position(|w| w == b"data").expect("wav") + 8;
    Some(
        bytes[data..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| i16::from_le_bytes(pair))
            .collect(),
    )
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("runtime")
}

fn dictate(engine: &TinyTranscriber, samples: &[i16]) -> (String, Vec<LiveText>) {
    let shown = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&shown);
    engine.set_on_text(Arc::new(move |text| sink.lock().unwrap().push(text)));
    engine.warmup();
    for block in samples.chunks(1_600) {
        engine.feed(block);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let text = runtime()
        .block_on(Transcriber::transcribe(engine, samples))
        .expect("transcript");
    let shown = shown.lock().unwrap().clone();
    (text, shown)
}

#[test]
fn both_languages_are_heard_and_shown_live() {
    let Some(engine) = engine() else { return };
    for (file, expected) in [("en.wav", "logs"), ("ru.wav", "вчера")] {
        let Some(samples) = speech(file) else { return };
        let (text, live) = dictate(&engine, &samples);
        assert!(text.contains(expected), "{text}");
        assert!(live
            .iter()
            .any(|t| format!("{}{}", t.stable, t.tentative).contains(expected)));
        let batch = engine.transcribe_blocking(&samples).expect("batch");
        assert!(batch.contains(expected), "{batch}");
    }
}

#[test]
fn silence_gives_no_text() {
    let Some(engine) = engine() else { return };
    let silence = vec![0; 32_000];
    assert_eq!(engine.transcribe_blocking(&silence).expect("batch"), "");
    let (text, live) = dictate(&engine, &silence);
    assert!(text.is_empty() && live.is_empty());
}

#[test]
fn a_cancelled_take_leaves_nothing_behind() {
    let Some(engine) = engine() else { return };
    let Some(samples) = speech("ru.wav") else {
        return;
    };
    engine.warmup();
    engine.feed(&samples);
    let (text, live) = dictate(&engine, &vec![0; 16_000]);
    assert!(text.is_empty() && live.is_empty(), "{text}");
}

/// The tap that missed part of the recording is not trusted: the recording itself is read.
#[test]
fn a_stream_that_missed_the_speech_falls_back_to_the_recording() {
    let Some(engine) = engine() else { return };
    let Some(samples) = speech("ru.wav") else {
        return;
    };
    engine.warmup();
    engine.feed(&samples[..1_600]);
    let text = runtime()
        .block_on(Transcriber::transcribe(&engine, &samples))
        .expect("transcript");
    assert!(text.contains("вчера"), "{text}");
}
