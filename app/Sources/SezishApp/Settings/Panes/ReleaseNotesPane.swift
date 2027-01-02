import SwiftUI

struct ReleaseNotesPane: View {
    @Environment(AppState.self) private var state
    private var uz: Bool { state.language == .uz }

    var body: some View {
        let s = SettingsStrings.forLanguage(state.language)
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                SettingsPageTitle(title: state.strings.newsTitle + " · " + AppState.version)
                SettingsCard {
                    SettingsRow(icon: "arrow.down.circle", title: uz ? "Asosiy model yana oʼrnatiladi" : "Основная модель снова устанавливается",
                        hint: uz
                            ? "Rus, oʼzbek, qozoq va qirgʼiz tillari uchun model oxirigacha yuklanmayotgan edi. Endi yuklanadi."
                            : "Модель для русского, узбекского, казахского и кыргызского не докачивалась до конца. Теперь скачивается.",
                        divider: false) { EmptyView() }
                }
                SettingsCard {
                    SettingsRow(icon: "text.bubble", title: uz ? "Matn gapirayotganda koʼrinadi" : "Текст виден, пока говоришь",
                        hint: uz
                            ? "Diktovka paytida doira kengayadi va oxirgi soʼzlarni koʼrsatadi. Barcha mahalliy modellarda ishlaydi."
                            : "Во время диктовки круг растягивается и показывает последние слова. Работает со всеми локальными моделями.") { EmptyView() }
                    SettingsRow(icon: "bolt", title: uz ? "TinyASR modeli" : "Модель TinyASR",
                        hint: uz ? "Rus va ingliz tillari, tinish belgilari bilan, 45 MB."
                            : "Русский и английский, со знаками препинания, 45 МБ.",
                        divider: false) {
                        Button(uz ? "Modelni tanlash" : "Выбрать модель") { state.settingsPane = .general }
                    }
                }
                SettingsCard {
                    SettingsRow(icon: "character.book.closed", title: state.strings.dictionaryTitle,
                        hint: uz
                            ? "Ism yoki atamani qanday yozish kerakligini kiriting. Xato tanilgan variantlarni vergul bilan ajrating. Lugʼat faqat shu Macʼda saqlanadi."
                            : "Добавь имя или термин и укажи, как его обычно слышит sezish. Словарь хранится только на этом Mac.",
                        divider: false) {
                        Button(uz ? "Soʼz qoʼshish" : "Добавить слово") { state.settingsPane = .dictionary }
                            .buttonStyle(.borderedProminent)
                    }
                }
                SettingsCard {
                    SettingsRow(icon: "doc.on.clipboard", title: uz ? "Bufer tarixi" : "История буфера обмена",
                        hint: uz ? "Diktovkalar Raycast bufer tarixida ham qoladi."
                            : "Тексты диктовок теперь остаются в истории буфера Raycast.") { EmptyView() }
                    SettingsRow(icon: "doc.text", title: uz ? "Audio yonida matn" : "Текст рядом с аудио",
                        hint: uz ? "Oxirgi 11 ta diktovka uchun audio bilan birga .txt fayl saqlanadi."
                            : "В папке истории сохраняются последние 11 расшифровок в файлах .txt рядом с записями.",
                        divider: false) {
                        Button(state.strings.paneHistory) { state.settingsPane = .history }
                    }
                }
                SettingsSectionLabel(title: state.strings.general + " → " + s.advanced)
                SettingsCard {
                    SettingsRow(icon: "text.viewfinder", title: s.windowVocabulary, hint: s.windowHint) { EmptyView() }
                    SettingsRow(icon: "arrow.uturn.backward", title: s.keepCancelled,
                        hint: s.cancelledHint, divider: false) { EmptyView() }
                }
                Button(uz ? "Sozlamalarni ochish" : "Открыть настройки") { state.settingsPane = .general }
            }
            .padding(20)
        }
        .background(Brand.bg)
        .onAppear { UserDefaults.standard.set(AppState.version, forKey: AppState.seenVersionKey) }
    }
}
