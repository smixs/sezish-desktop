//! Tray menu wording in the language of the app.
//!
//! Texts follow the Mac menu (`Localization.swift`) and the settings window. The
//! Uzbek lines are only the ones those two already have; the rest stay English until
//! someone who speaks Uzbek words them.

use crate::dto::ModelStatusDto;
use crate::settings::{AppLanguage, TranscriptionPreference};
use crate::tray::TrayPhase;

/// Items whose text depends on the language alone.
pub struct Labels {
    pub settings: &'static str,
    pub history: &'static str,
    pub updates: &'static str,
    pub quit: &'static str,
    pub no_recent: &'static str,
    pub no_text: &'static str,
}

pub fn labels(language: AppLanguage) -> Labels {
    match language {
        AppLanguage::Ru => Labels {
            settings: "Настройки…",
            history: "Открыть папку истории",
            updates: "Проверить обновления",
            quit: "Выйти",
            no_recent: "Пока пусто",
            no_text: "Текст не распознался",
        },
        AppLanguage::Uz => Labels {
            settings: "Sozlamalar…",
            history: "Papkani ochish",
            updates: "Yangilanishlarni tekshirish",
            quit: "Chiqish",
            no_recent: "Hozircha boʼsh",
            no_text: "Matn aniqlanmadi",
        },
    }
}

/// The status line, the dictation item and the icon tooltip of one phase.
pub struct PhaseText {
    pub state: &'static str,
    pub action: &'static str,
    pub tooltip: &'static str,
}

pub fn phase_text(phase: TrayPhase, language: AppLanguage) -> PhaseText {
    let (state, action, tooltip) = match (phase, language) {
        (TrayPhase::Idle, AppLanguage::Ru) => {
            ("Состояние: готов", "Начать диктовку", "sezish — готов")
        }
        (TrayPhase::Recording, AppLanguage::Ru) => (
            "Состояние: запись",
            "Остановить диктовку",
            "sezish — запись",
        ),
        (TrayPhase::Transcribing, AppLanguage::Ru) => (
            "Состояние: распознавание",
            "Распознаю…",
            "sezish — распознавание",
        ),
        (TrayPhase::Idle, AppLanguage::Uz) => ("State: Idle", "Start dictation", "sezish — Idle"),
        (TrayPhase::Recording, AppLanguage::Uz) => {
            ("State: Recording", "Stop dictation", "sezish — Recording")
        }
        (TrayPhase::Transcribing, AppLanguage::Uz) => (
            "State: Transcribing",
            "Transcribing…",
            "sezish — Transcribing",
        ),
    };
    PhaseText {
        state,
        action,
        tooltip,
    }
}

/// The model line and whether it can be clicked (only to start a download).
pub fn model_line(
    status: &ModelStatusDto,
    mode: TranscriptionPreference,
    language: AppLanguage,
) -> (String, bool) {
    let ru = language == AppLanguage::Ru;
    let remote = match mode {
        TranscriptionPreference::Cloud if ru => Some("Распознавание: облако"),
        TranscriptionPreference::Cloud => Some("Transcription: Cloud"),
        TranscriptionPreference::Openai if ru => Some("Распознавание: OpenAI"),
        TranscriptionPreference::Openai => Some("Transcription: OpenAI"),
        TranscriptionPreference::Gemini if ru => Some("Распознавание: Gemini"),
        TranscriptionPreference::Gemini => Some("Transcription: Gemini"),
        TranscriptionPreference::Local => None,
    };
    if let Some(remote) = remote {
        return (remote.to_owned(), false);
    }
    let pick = |russian: &str, uzbek: &str| if ru { russian } else { uzbek }.to_owned();
    match status {
        ModelStatusDto::Missing => (pick("Скачать модель", "Modelni yuklab olish"), true),
        ModelStatusDto::Downloading { fraction } => {
            let title = pick("Скачивание модели…", "Model yuklanmoqda…");
            (format!("{title} {}%", (fraction * 100.0) as u32), false)
        }
        ModelStatusDto::Ready => (pick("Модель установлена", "Model oʼrnatilgan"), false),
        ModelStatusDto::Failed { .. } => (pick("Повторить загрузку", "Qaytadan yuklash"), true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::AppLanguage::{Ru, Uz};
    use crate::settings::TranscriptionPreference::{Cloud, Local, Openai};
    use crate::tray::TrayPhase::{Idle, Recording, Transcribing};

    #[test]
    fn the_phase_is_worded_in_russian() {
        assert_eq!(phase_text(Idle, Ru).state, "Состояние: готов");
        assert_eq!(phase_text(Idle, Ru).action, "Начать диктовку");
        assert_eq!(phase_text(Recording, Ru).state, "Состояние: запись");
        assert_eq!(phase_text(Recording, Ru).action, "Остановить диктовку");
        assert_eq!(phase_text(Recording, Ru).tooltip, "sezish — запись");
        assert_eq!(phase_text(Transcribing, Ru).action, "Распознаю…");
    }

    #[test]
    fn the_fixed_items_follow_the_mac_wording() {
        assert_eq!(labels(Ru).settings, "Настройки…");
        assert_eq!(labels(Ru).history, "Открыть папку истории");
        assert_eq!(labels(Ru).updates, "Проверить обновления");
        assert_eq!(labels(Ru).quit, "Выйти");
        assert_eq!(labels(Uz).settings, "Sozlamalar…");
        assert_eq!(labels(Uz).quit, "Chiqish");
    }

    #[test]
    fn the_model_line_reports_the_download() {
        let line = |status| model_line(&status, Local, Ru);
        assert_eq!(
            line(ModelStatusDto::Missing),
            ("Скачать модель".to_owned(), true)
        );
        assert_eq!(
            line(ModelStatusDto::Downloading { fraction: 0.4 }),
            ("Скачивание модели… 40%".to_owned(), false)
        );
        assert_eq!(
            line(ModelStatusDto::Ready),
            ("Модель установлена".to_owned(), false)
        );
        let failed = ModelStatusDto::Failed {
            message: String::new(),
        };
        assert_eq!(line(failed), ("Повторить загрузку".to_owned(), true));
    }

    #[test]
    fn a_remote_engine_hides_the_local_model_status() {
        assert_eq!(
            model_line(&ModelStatusDto::Missing, Cloud, Ru),
            ("Распознавание: облако".to_owned(), false)
        );
        assert_eq!(
            model_line(&ModelStatusDto::Ready, Openai, Ru),
            ("Распознавание: OpenAI".to_owned(), false)
        );
    }
}
