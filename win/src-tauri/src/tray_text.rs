//! Tray menu wording in the language of the app.
//!
//! Texts follow the Mac menu (`Localization.swift`) and the settings window. The
//! Uzbek lines are only the ones those two already have; the rest stay English until
//! someone who speaks Uzbek words them.

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dto::ModelStatusDto;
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
