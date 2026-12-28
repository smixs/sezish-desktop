//! Personal dictionary: the user's own spellings, applied to a finished transcript.
//! Port of the Mac `PersonalDictionary.swift`; the file format is the same.

use fancy_regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::{fs, io};
use thiserror::Error;

/// One spelling and the ways it is heard. Field order keeps the Mac's sorted keys.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct Entry {
    pub aliases: Vec<String>,
    pub word: String,
}

impl Entry {
    pub fn id(&self) -> String {
        self.word.to_lowercase()
    }
}

#[derive(Debug, Error)]
pub enum Problem {
    #[error("the word or its variant is already in the dictionary")]
    Conflict,
    #[error("a dictionary word is empty")]
    Empty,
    #[error("dictionary file: {0}")]
    File(#[from] io::Error),
    #[error("dictionary rules: {0}")]
    Rules(#[from] Box<fancy_regex::Error>),
}

/// Russian noun endings a variant may be heard with.
const ENDINGS: [&str; 12] = [
    "а", "у", "ом", "ем", "е", "ы", "и", "ов", "ей", "ам", "ами", "ах",
];

/// Stands before a word written in two alphabets, in the text the rules run on.
const MIXED: char = '\u{E000}';

/// Runs one pass over the original transcript, so a replacement never triggers
/// another rule. Unlike the Mac, a variant also matches with a case ending, and a word
/// written in two alphabets at once matches by the look of its letters.
#[derive(Clone, Debug, Default)]
pub struct PersonalDictionary {
    entries: Vec<Entry>,
    /// Lowercase variant to spelling.
    replacements: HashMap<String, String>,
    /// The same, keyed by the look of the letters.
    looks: HashMap<String, String>,
    pattern: Option<Regex>,
}

fn clean(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn is_cyrillic(letter: char) -> bool {
    ('\u{400}'..='\u{4FF}').contains(&letter)
}

/// One letter for all that look or sound alike across the two alphabets.
fn look(letter: char) -> char {
    match letter {
        'a' => 'а',
        'b' | 'v' | 'w' | 'б' => 'в',
        'c' | 's' => 'с',
        'd' => 'д',
        'e' | 'ё' => 'е',
        'f' => 'ф',
        'g' => 'г',
        'h' | 'n' => 'н',
        'i' => 'и',
        'k' => 'к',
        'l' => 'л',
        'm' => 'м',
        'o' => 'о',
        'p' | 'r' | 'п' => 'р',
        't' => 'т',
        'x' => 'х',
        'u' | 'y' | 'й' => 'у',
        'z' => 'з',
        other => other,
    }
}

fn looks(text: &str) -> String {
    text.to_lowercase().chars().map(look).collect()
}

/// Whether a variant can be declined: its last word is long enough not to turn into
/// some other word, and ends in a consonant.
fn takes_endings(variant: &str) -> bool {
    let last = variant.rsplit(' ').next().unwrap_or_default();
    last.chars().count() >= 4
        && last.chars().all(char::is_alphabetic)
        && last
            .chars()
            .next_back()
            .is_some_and(|letter| !"аеёиоуыэюяйьъaeiouy".contains(letter))
}

/// The transcript as the rules see it: words in two alphabets are marked and reduced to
/// the look of their letters. `origins` maps its byte offsets back to the original.
struct Heard {
    text: String,
    origins: Vec<usize>,
}

impl Heard {
    fn new(original: &str) -> Self {
        let mut heard = Self {
            text: String::with_capacity(original.len()),
            origins: Vec::with_capacity(original.len() + 1),
        };
        let mut start = 0;
        while start < original.len() {
            let rest = &original[start..];
            let word = rest
                .find(|letter: char| !letter.is_alphanumeric())
                .unwrap_or(rest.len());
            let mixed = rest[..word].chars().any(is_cyrillic)
                && rest[..word].chars().any(|c| c.is_ascii_alphabetic());
            if mixed {
                heard.push(MIXED, start);
            }
            // The separator after the word goes along with it.
            let end = word + rest[word..].chars().next().map_or(0, char::len_utf8);
            for (offset, letter) in rest[..end].char_indices() {
                if mixed && offset < word {
                    for lower in letter.to_lowercase() {
                        heard.push(look(lower), start + offset);
                    }
                } else {
                    heard.push(letter, start + offset);
                }
            }
            start += end;
        }
        heard.origins.push(original.len());
        heard
    }

    fn push(&mut self, letter: char, origin: usize) {
        self.text.push(letter);
        self.origins.resize(self.text.len(), origin);
    }
}

impl PersonalDictionary {
    /// A missing file is an empty dictionary; a damaged one is an error, and the
    /// caller must leave it untouched until it can be recovered.
    pub fn load(path: &Path) -> Result<Self, Problem> {
        match fs::read(path) {
            Ok(bytes) => {
                Self::from_entries(serde_json::from_slice(&bytes).map_err(io::Error::from)?)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error.into()),
        }
    }

    fn from_entries(mut entries: Vec<Entry>) -> Result<Self, Problem> {
        entries.sort_by_key(Entry::id);
        let mut replacements: HashMap<String, String> = HashMap::new();
        for entry in &entries {
            for variant in std::iter::once(&entry.word).chain(&entry.aliases) {
                let key = clean(variant).to_lowercase();
                if key.is_empty() {
                    return Err(Problem::Empty);
                }
                if replacements
                    .get(&key)
                    .is_some_and(|other| *other != entry.word)
                {
                    return Err(Problem::Conflict);
                }
                replacements.insert(key, entry.word.clone());
            }
        }
        let pattern = rules(&replacements)?;
        let mut by_look = HashMap::new();
        for entry in &entries {
            for variant in std::iter::once(&entry.word).chain(&entry.aliases) {
                by_look
                    .entry(looks(&clean(variant)))
                    .or_insert_with(|| entry.word.clone());
            }
        }
        Ok(Self {
            entries,
            replacements,
            looks: by_look,
            pattern,
        })
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Adds a word, or edits the one with id `replacing`. Nothing changes, in memory
    /// or on disk, unless the whole new dictionary is valid and written.
    pub fn save(
        &mut self,
        word: &str,
        aliases: &[String],
        replacing: Option<&str>,
        path: &Path,
    ) -> Result<(), Problem> {
        let word = clean(word);
        let mut seen = HashSet::from([word.to_lowercase()]);
        let aliases = aliases
            .iter()
            .map(|alias| clean(alias))
            .filter(|alias| !alias.is_empty() && seen.insert(alias.to_lowercase()))
            .collect();
        let entry = Entry { aliases, word };
        let mut entries = self.entries.clone();
        entries.retain(|other| Some(other.id().as_str()) != replacing);
        if entries.iter().any(|other| other.id() == entry.id()) {
            return Err(Problem::Conflict);
        }
        entries.push(entry);
        self.replace(entries, path)
    }

    pub fn remove(&mut self, id: &str, path: &Path) -> Result<(), Problem> {
        let mut entries = self.entries.clone();
        entries.retain(|entry| entry.id() != id);
        self.replace(entries, path)
    }

    fn replace(&mut self, entries: Vec<Entry>, path: &Path) -> Result<(), Problem> {
        let next = Self::from_entries(entries)?;
        next.write(path)?;
        *self = next;
        Ok(())
    }

    /// Through a sibling file: a crash mid-write must not cost the user their words.
    fn write(&self, path: &Path) -> Result<(), io::Error> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let draft = path.with_extension("json.tmp");
        fs::write(&draft, serde_json::to_vec_pretty(&self.entries)?)?;
        fs::rename(&draft, path)
    }

    /// A transcript the rules cannot be run on comes back as it was: a dictation is
    /// never lost to the dictionary.
    pub fn apply(&self, text: &str) -> String {
        let Some(pattern) = &self.pattern else {
            return text.to_owned();
        };
        let heard = Heard::new(text);
        let mut result = String::with_capacity(text.len());
        let mut start = 0;
        for captures in pattern.captures_iter(&heard.text) {
            let Ok(captures) = captures else {
                return text.to_owned();
            };
            let Some(found) = captures.get(1) else {
                continue;
            };
            let Some(spelling) = self.spelling(found.as_str()) else {
                continue;
            };
            result.push_str(&text[start..heard.origins[found.start()]]);
            result.push_str(&spelling);
            start = heard.origins[found.end()];
        }
        result.push_str(&text[start..]);
        result
    }

    /// An exact variant first, then one with an ending. The ending stays only on a
    /// spelling that can carry it.
    /// The words of a variant may also be heard joined by a hyphen.
    fn spelling(&self, found: &str) -> Option<String> {
        self.exact_or_declined(found)
            .or_else(|| self.exact_or_declined(&found.replace('-', " ")))
    }

    fn exact_or_declined(&self, found: &str) -> Option<String> {
        let (words, key) = if found.contains(MIXED) {
            (&self.looks, looks(&clean(&found.replace(MIXED, ""))))
        } else {
            (&self.replacements, clean(found).to_lowercase())
        };
        if let Some(word) = words.get(&key) {
            return Some(word.clone());
        }
        ENDINGS.iter().find_map(|ending| {
            let written = if found.contains(MIXED) {
                looks(ending)
            } else {
                (*ending).to_owned()
            };
            let word = words.get(key.strip_suffix(&written)?)?;
            let declined = word.chars().next_back().is_some_and(is_cyrillic)
                && takes_endings(&word.to_lowercase());
            Some(format!("{word}{}", if declined { ending } else { "" }))
        })
    }
}

/// Same expression as the Mac: the longest variant first, whole words only, and
/// addresses, paths and domains matched ahead of the rules so they are skipped.
/// The only capture is a whole rule.
fn rules(replacements: &HashMap<String, String>) -> Result<Option<Regex>, Box<fancy_regex::Error>> {
    if replacements.is_empty() {
        return Ok(None);
    }
    let mut variants: Vec<&String> = replacements.keys().collect();
    variants.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    let endings = ENDINGS.join("|");
    let endings_by_look = looks(&endings);
    let choices = variants
        .into_iter()
        .map(|variant| {
            let words: Vec<&str> = variant.split(' ').collect();
            let last = words.len() - 1;
            words
                .iter()
                .enumerate()
                .map(|(index, word)| {
                    let plain = fancy_regex::escape(word);
                    let by_look = looks(word);
                    let by_look = fancy_regex::escape(&by_look);
                    if index == last && takes_endings(variant) {
                        format!("(?:{plain}(?:{endings})?|{MIXED}{by_look}(?:{endings_by_look})?)")
                    } else {
                        format!("(?:{plain}|{MIXED}{by_look})")
                    }
                })
                .collect::<Vec<_>>()
                .join(r"(?:[ \t]+|-)")
        })
        .collect::<Vec<_>>()
        .join("|");
    let protected = r"(?<!\S)\S*[/@\\]\S*|[\p{L}\p{N}\x{E000}_-]+(?:\.[\p{L}\p{N}\x{E000}_-]+)+";
    let edge = r"[\p{L}\p{M}\p{N}\x{E000}_'’ʻʼ-]";
    Regex::new(&format!("(?i){protected}|(?<!{edge})({choices})(?!{edge})"))
        .map(Some)
        .map_err(Box::new)
}

pub fn dictionary_path() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_default()
        .join("sezish")
        .join("PersonalDictionary.json")
}

#[cfg(test)]
mod tests {
    use super::{Entry, PersonalDictionary, Problem};
    use std::fs;
    use std::path::PathBuf;
    use tempfile::TempDir;

    fn file() -> (TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sezish").join("PersonalDictionary.json");
        (dir, path)
    }

    fn list(aliases: &[&str]) -> Vec<String> {
        aliases.iter().map(|alias| (*alias).to_owned()).collect()
    }

    fn with(word: &str, aliases: &[&str]) -> PersonalDictionary {
        let (_dir, path) = file();
        let mut words = PersonalDictionary::default();
        words.save(word, &list(aliases), None, &path).unwrap();
        words
    }

    /// The Mac's own test, line for line.
    #[test]
    fn editing_and_deleting_after_reopening_does_not_steal_another_spelling() {
        let (_dir, path) = file();
        let mut words = PersonalDictionary::load(&path).unwrap();
        words
            .save("Foo Bar", &list(&["фубар", "Фубар", "  "]), None, &path)
            .unwrap();
        words
            .save("C++", &list(&["си плюс плюс"]), None, &path)
            .unwrap();
        assert!(matches!(
            words.save("Foo", &list(&["ФУБАР"]), None, &path),
            Err(Problem::Conflict)
        ));
        assert!(matches!(
            words.save("foo BAR", &[], None, &path),
            Err(Problem::Conflict)
        ));
        let mut words = PersonalDictionary::load(&path).unwrap();
        let foo = words.entries().iter().find(|entry| entry.word == "Foo Bar");
        assert_eq!(foo.unwrap().aliases, ["фубар"]);
        words
            .save("FooBar", &list(&["фу бар"]), Some("foo bar"), &path)
            .unwrap();
        assert_eq!(
            words.apply("фубар Фу   бар си плюс плюс"),
            "фубар FooBar C++"
        );
        words.remove("foobar", &path).unwrap();
        let reopened = PersonalDictionary::load(&path).unwrap();
        assert_eq!(reopened.apply("фу бар си плюс плюс"), "фу бар C++");
    }

    #[test]
    fn a_heard_variant_becomes_the_word_in_any_case_and_next_to_punctuation() {
        let words = with("SwiftUI", &["свифт ю ай", "свифтуй"]);
        assert_eq!(
            words.apply("Свифтуй, свифт ю ай. «СВИФТУЙ»? swiftui"),
            "SwiftUI, SwiftUI. «SwiftUI»? SwiftUI"
        );
    }

    #[test]
    fn only_whole_words_change() {
        let words = with("Go", &["го"]);
        let text = "город много го-карт кого";
        assert_eq!(words.apply(text), text);
        assert_eq!(words.apply("пишу на го"), "пишу на Go");
    }

    #[test]
    fn addresses_paths_and_domains_stay_as_dictated() {
        let words = with("Foo", &["foo", "фу"]);
        let text = r"https://a.b/foo me@foo.uz C:\foo\bar foo.com фу.рф";
        assert_eq!(words.apply(text), text);
    }

    #[test]
    fn one_pass_and_the_longest_variant_wins() {
        let (_dir, path) = file();
        let mut words = PersonalDictionary::default();
        words.save("Beta", &list(&["альфа"]), None, &path).unwrap();
        words
            .save("Gamma", &list(&["альфа бета"]), None, &path)
            .unwrap();
        words.save("Delta", &list(&["бета"]), None, &path).unwrap();
        assert_eq!(words.apply("альфа бета альфа бета"), "Gamma Gamma");
        assert_eq!(words.apply("альфа и бета"), "Beta и Delta");
    }

    #[test]
    fn an_empty_dictionary_returns_the_text_untouched() {
        let text = "Обычный  текст.\n";
        assert_eq!(PersonalDictionary::default().apply(text), text);
    }

    #[test]
    fn an_empty_word_is_refused_and_nothing_is_written() {
        let (_dir, path) = file();
        let mut words = PersonalDictionary::default();
        let refused = words.save("  ", &list(&["фу"]), None, &path);
        assert!(matches!(refused, Err(Problem::Empty)));
        assert!(!path.exists());
        assert!(words.entries().is_empty());
    }

    #[test]
    fn a_damaged_file_is_an_error_and_stays_as_it_was() {
        let (_dir, path) = file();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "[{\"word\":").unwrap();
        assert!(matches!(
            PersonalDictionary::load(&path),
            Err(Problem::File(_))
        ));
        assert_eq!(fs::read_to_string(&path).unwrap(), "[{\"word\":");
    }

    /// A dictionary can be carried over from the Mac as is.
    #[test]
    fn the_mac_file_opens() {
        let (_dir, path) = file();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            "[\n  {\n    \"aliases\" : [\n      \"свифт ю ай\"\n    ],\n    \"word\" : \"SwiftUI\"\n  }\n]",
        )
        .unwrap();
        let words = PersonalDictionary::load(&path).unwrap();
        assert_eq!(words.apply("про свифт ю ай"), "про SwiftUI");
    }

    #[test]
    fn a_variant_is_recognised_with_russian_case_endings() {
        let words = with("SwiftUI", &["свифтуй", "свифт апп", "го"]);
        assert_eq!(
            words.apply("со свифт аппом"),
            "со свифт аппом",
            "short words take no endings"
        );
        let words = with("DeWalt", &["девольт"]);
        assert_eq!(
            words
                .apply("Девольт, девольта, девольту, с Девольтом, о девольте, девольты, девольтов"),
            "DeWalt, DeWalt, DeWalt, с DeWalt, о DeWalt, DeWalt, DeWalt"
        );
        let text = "девольтист девольтовский";
        assert_eq!(words.apply(text), text);
    }

    #[test]
    fn a_russian_spelling_keeps_the_ending() {
        let words = with("Сезиш", &["сизиш"]);
        assert_eq!(
            words.apply("с сизишем и сизиша, сезишу"),
            "с Сезишем и Сезиша, Сезишу"
        );
    }

    #[test]
    fn an_exact_variant_beats_an_ending() {
        let (_dir, path) = file();
        let mut words = PersonalDictionary::default();
        words
            .save("Alpha", &list(&["девольт"]), None, &path)
            .unwrap();
        words
            .save("Beta", &list(&["девольта"]), None, &path)
            .unwrap();
        assert_eq!(words.apply("девольт девольта девольту"), "Alpha Beta Alpha");
    }

    /// The recogniser sometimes writes one word in two alphabets at once.
    #[test]
    fn a_word_in_mixed_alphabets_is_read_by_its_look_or_sound() {
        let words = with("DeWalt", &["девольт", "де вольт"]);
        assert_eq!(
            words.apply("Д\u{65}вольт. С \u{44}евольтом удобно, \u{44}е вольт, дe\u{76}ольта"),
            "DeWalt. С DeWalt удобно, DeWalt, DeWalt"
        );
        let words = with("Photoshop", &["фотошоп"]);
        assert_eq!(words.apply("в \u{46}отошопе"), "в Photoshop");
    }

    #[test]
    fn look_alikes_do_not_touch_words_in_one_alphabet() {
        let words = with("Bar", &["барс", "сор"]);
        let text = "варс cop Bapc IT-отдел MAк";
        assert_eq!(words.apply(text), text);
        let text = "https://a.b/б\u{430}pc б\u{430}pc.рф";
        assert_eq!(words.apply(text), text);
    }

    #[test]
    fn a_large_dictionary_still_builds() {
        let entries = (0..200)
            .map(|n| Entry {
                aliases: list(&[&format!("слово номер{n}к"), &format!("вариант{n}м")]),
                word: format!("Word{n}"),
            })
            .collect();
        let words = PersonalDictionary::from_entries(entries).unwrap();
        assert_eq!(words.apply("это вариант199м"), "это Word199");
    }

    #[test]
    fn a_variant_of_several_words_is_found_with_a_hyphen() {
        let words = with("DeWalt", &["де вольт"]);
        assert_eq!(
            words.apply("Де-вольт, с де-вольтом, \u{44}е-вольт"),
            "DeWalt, с DeWalt, DeWalt"
        );
        let text = "де-вольт-ампер, де - вольт";
        assert_eq!(words.apply(text), text);
    }
}
