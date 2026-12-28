//! The macOS `GrowingReadingTests`. A stand-in model: every 40 ms frame of the audio carries
//! its own token in its level, so a reading can be checked without the real weights.

use sez_asr_local::growing::{GrowingReading, LONGEST_STEP, SAMPLES_PER_FRAME, SOLID_OVERLAP};
use sez_asr_local::Vocab;
use std::convert::Infallible;

/// 0 is blank, 1-5 begin words, 6-8 go inside them.
fn reading() -> GrowingReading {
    GrowingReading::new(&Vocab {
        tokens: ["<blk>", "▁a", "▁b", "▁c", "▁d", "▁e", "x", "y", "z"]
            .map(str::to_owned)
            .to_vec(),
        blank_id: 0,
    })
}

fn audio(tokens: &[usize]) -> Vec<f32> {
    tokens
        .iter()
        .flat_map(|&token| {
            (0..SAMPLES_PER_FRAME)
                .map(move |i| if i % 2 == 0 { 0.1 } else { -0.1 } * token as f32)
        })
        .collect()
}

fn tokens(samples: &[f32]) -> Vec<usize> {
    samples
        .chunks(SAMPLES_PER_FRAME)
        .map(|frame| (frame[0].abs() * 10.0).round() as usize)
        .collect()
}

fn read(samples: &[f32]) -> Result<Vec<usize>, Infallible> {
    Ok(tokens(samples))
}

/// Words of three frames with a blank after each.
fn speech(words: usize) -> Vec<usize> {
    (0..words)
        .flat_map(|word| [1 + word % 5, 6 + word % 3, 6 + (word / 2) % 3, 0])
        .collect()
}

fn joined(parts: &[&[usize]]) -> Vec<usize> {
    parts.concat()
}

const SILENCE: [usize; 10] = [0; 10];

fn ok<T>(result: Result<T, Infallible>) -> T {
    result.unwrap_or_else(|never| match never {})
}

#[test]
fn the_reading_in_parts_equals_the_whole_and_stays_short() {
    let whole = speech(180); // 28.8 s
    let samples = audio(&whole);
    let mut reading = reading();
    reading.hear(&samples);
    let mut longest = 0;
    for end in (16_000..=samples.len()).step_by(16_000) {
        ok(reading.update(&samples[..end], |part| {
            longest = longest.max(part.len());
            read(part)
        }));
        let path = &reading.latest().path;
        assert_eq!(path[..], whole[..path.len()]);
    }
    assert_eq!(ok(reading.finish(&samples, read)), whole);
    assert!(longest <= (SOLID_OVERLAP + 1) * SAMPLES_PER_FRAME + LONGEST_STEP + 16_000);
}

#[test]
fn a_release_after_a_pause_reads_nothing() {
    let spoken = audio(&joined(&[&speech(5), &SILENCE]));
    let mut reading = reading();
    reading.hear(&spoken);
    assert!(reading.wants_update(&spoken));
    ok(reading.update(&spoken, read));
    let released = [spoken.clone(), audio(&SILENCE)].concat();
    assert!(!reading.wants_update(&released));
    let mut readings = 0;
    let path = ok(reading.finish(&released, |part| {
        readings += 1;
        read(part)
    }));
    assert_eq!(path, tokens(&spoken));
    assert_eq!(readings, 0);
}

/// Under the pause threshold but not silent: the model decides whether it is a word.
#[test]
fn a_whispered_last_word_is_not_lost() {
    let spoken = audio(&joined(&[&speech(5), &SILENCE]));
    let whisper: Vec<f32> = (0..6_400)
        .map(|i| if i % 2 == 0 { 0.006 } else { -0.006 })
        .collect();
    let whole = [spoken.clone(), whisper].concat();
    let mut reading = reading();
    reading.hear(&whole);
    ok(reading.update(&spoken, read));
    let path = ok(reading.finish(&whole, |part| {
        let mut path = vec![0; part.len() / SAMPLES_PER_FRAME - 1];
        path.push(3);
        Ok(path)
    }));
    assert_eq!(path.last(), Some(&3));
}

#[test]
fn words_after_the_pause_are_read() {
    let first = joined(&[&speech(5), &SILENCE]);
    let all = joined(&[&first, &speech(3)]);
    let mut reading = reading();
    reading.hear(&audio(&all));
    ok(reading.update(&audio(&first), read));
    assert_eq!(ok(reading.finish(&audio(&all), read)), all);
}

/// Readings that never agree are not glued: the whole chunk is read instead.
#[test]
fn without_a_common_word_the_whole_chunk_is_read() {
    let whole = speech(60);
    let samples = audio(&whole);
    let mut reading = reading();
    ok(reading.update(&samples[..200 * SAMPLES_PER_FRAME], |_| Ok(vec![7; 200])));
    assert_eq!(ok(reading.finish(&samples, read)), whole);
}

/// A quick step is only shown: the reading at the pause does not build on its words.
#[test]
fn a_quick_reading_is_replaced_at_the_pause() {
    let whole = joined(&[&speech(5), &SILENCE, &speech(3)]);
    let paused = joined(&[&whole, &SILENCE]);
    let mut reading = reading();
    reading.hear(&audio(&paused));
    ok(reading.update(&audio(&whole), |part| Ok(vec![8; tokens(part).len()])));
    assert!(reading.latest().path.iter().all(|&token| token == 8));
    assert!(reading.base().path.is_empty());
    assert!(reading.wants_update(&audio(&paused)));
    ok(reading.update(&audio(&paused), read));
    assert_eq!(reading.base().path, paused);
    assert!(!reading.wants_update(&audio(&joined(&[&paused, &SILENCE]))));
}

#[test]
fn silence_is_never_read_and_a_slow_engine_is_asked_less_often() {
    let mut reading = reading();
    let quiet = vec![0.001; 32_000];
    reading.hear(&quiet);
    assert!(!reading.wants_update(&quiet));
    let loud = audio(&speech(5)); // 0.8 s
    reading.hear(&loud);
    assert!(reading.wants_update(&loud));
    reading.took_seconds(0.5);
    assert!(!reading.wants_update(&loud));
}
