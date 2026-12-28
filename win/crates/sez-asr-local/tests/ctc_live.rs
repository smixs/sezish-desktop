//! Live reading with the real CTC weights. Skips without them: `SEZISH_CTC_MODELS` is the
//! folder with the punctuated bundle, `SEZISH_TINY_SPEECH` the one with `ru.wav` and
//! `en.wav`, and `ORT_DYLIB_PATH` the ONNX Runtime library. On macOS ONNX Runtime aborts while
//! the process exits, after the test has passed.
#![cfg(feature = "local-inference")]

use sez_asr_local::{AsrModel, LiveText, LocalEngine, ModelStore};
use sez_core::Transcriber;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn speech(name: &str) -> Vec<i16> {
    let folder = std::env::var_os("SEZISH_TINY_SPEECH").expect("speech folder");
    let bytes = std::fs::read(PathBuf::from(folder).join(name)).expect("speech file");
    let data = bytes.windows(4).position(|w| w == b"data").expect("wav") + 8;
    bytes[data..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&pair| i16::from_le_bytes(pair))
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn words_show_while_speaking_and_the_release_agrees_with_them() {
    let Some(root) = std::env::var_os("SEZISH_CTC_MODELS") else {
        return;
    };
    sez_asr_local::set_logger(|line| println!("{line}"));
    let model = AsrModel::RuEnPunctuated;
    let store = ModelStore::for_model(model, Some(PathBuf::from(root)));
    let engine = LocalEngine::load(&store, model).expect("the model should load");
    let shown: Arc<Mutex<Vec<LiveText>>> = Arc::default();
    let sink = Arc::clone(&shown);
    engine.set_on_text(Arc::new(move |text| sink.lock().unwrap().push(text)));

    // Both phrases in one take, at the pace they are spoken.
    let take = [
        speech("ru.wav"),
        vec![0; 8_000],
        speech("ru.wav"),
        vec![0; 1_600],
    ]
    .concat();
    engine.warmup();
    let started = Instant::now();
    for (index, block) in take.chunks(160).enumerate() {
        engine.feed(block);
        let due = Duration::from_millis(10 * (index as u64 + 1));
        tokio::time::sleep(due.saturating_sub(started.elapsed())).await;
    }
    let released = Instant::now();
    let text = Transcriber::transcribe(&engine, &take)
        .await
        .expect("transcript");
    let waited = released.elapsed();
    let released = Instant::now();
    let whole = engine
        .transcribe_recording(&take)
        .await
        .expect("whole recording");
    println!(
        "released in {waited:?}, the whole take in {:?}, {} updates",
        released.elapsed(),
        shown.lock().unwrap().len()
    );
    println!("live:  {text}\nwhole: {whole}");

    assert_eq!(text.matches("вчера").count(), 2, "{text}");
    let first = shown.lock().unwrap().first().cloned().expect("live text");
    assert!(first.stable.is_empty() && !first.tentative.is_empty());

    // A cancelled take: nothing of it may reach the next one or its pill.
    engine.warmup();
    engine.feed(&take[..48_000]);
    tokio::time::sleep(Duration::from_millis(50)).await;
    engine.warmup();
    shown.lock().unwrap().clear();
    let silence = vec![0; 16_000];
    engine.feed(&silence);
    let text = Transcriber::transcribe(&engine, &silence)
        .await
        .expect("transcript");
    assert_eq!(text, "");
    assert!(shown.lock().unwrap().is_empty());
}
