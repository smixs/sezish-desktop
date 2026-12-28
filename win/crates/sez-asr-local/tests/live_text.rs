//! The macOS `LiveTextTests`.

use sez_asr_local::LiveText;

fn live(stable: &str, tentative: &str) -> LiveText {
    LiveText {
        stable: stable.to_owned(),
        tentative: tentative.to_owned(),
    }
}

#[test]
fn words_both_readings_share_are_settled() {
    assert_eq!(
        LiveText::reading("", "давай откроем кот", "давай откроем код вообще"),
        live("давай откроем", " код вообще")
    );
}

#[test]
fn committed_text_stays_in_front_of_the_reading() {
    assert_eq!(LiveText::reading("Раз.", "", "два"), live("Раз.", " два"));
    assert_eq!(
        LiveText::reading("Раз.", "два", "два"),
        live("Раз. два", "")
    );
    assert_eq!(LiveText::reading("", "", "два"), live("", "два"));
    assert!(LiveText::reading("", "два", "").is_empty());
}

#[test]
fn tail_keeps_the_last_whole_words_and_their_halves() {
    let text = live("один два три", " четыре");
    assert_eq!(text.tail(100), text);
    assert_eq!(text.tail(11), live("три", " четыре"));
    assert_eq!(text.tail(6), live("", "четыре"));
    assert_eq!(live("сверхдлинноеслово", "").tail(5), live("слово", ""));
}

#[test]
fn tail_is_always_a_fitting_suffix() {
    let whole: Vec<char> = "а бб ввв гггг ддддд".chars().collect();
    let text_of = |chars: &[char]| chars.iter().collect::<String>();
    for split in 0..=whole.len() {
        let text = live(&text_of(&whole[..split]), &text_of(&whole[split..]));
        for limit in 1..=whole.len() + 1 {
            let tail = text.tail(limit);
            let shown = format!("{}{}", tail.stable, tail.tentative);
            assert!(shown.chars().count() <= limit);
            assert!(text_of(&whole).ends_with(&shown));
            assert!(!tail.is_empty());
        }
    }
}
