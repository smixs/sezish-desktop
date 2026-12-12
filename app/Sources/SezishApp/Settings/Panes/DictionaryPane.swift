import SwiftUI
import SezishCore

struct DictionaryPane: View {
    @Environment(AppState.self) private var state
    @State private var word = ""
    @State private var aliases = ""
    @State private var query = ""
    @State private var editing: String?
    @State private var issue: String?
    @FocusState private var focused: Bool

    private var uz: Bool { state.language == .uz }
    private var s: SettingsStrings { .forLanguage(state.language) }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            SettingsPageTitle(title: state.strings.dictionaryTitle)
            if let dictionary = state.personalDictionary {
                Text(uz ? "Soʼz qanday yozilishini kiriting. Agar sezish uni xato eshitsa, variantlarni vergul bilan ajrating."
                        : "Укажи правильное написание. Если sezish слышит слово по-разному, перечисли варианты через запятую.")
                    .font(.callout).foregroundStyle(Brand.muted).fixedSize(horizontal: false, vertical: true)
                HStack {
                    TextField(uz ? "Toʼgʼri yozilishi" : "Как писать", text: $word)
                        .focused($focused)
                    TextField(uz ? "Variantlar (ixtiyoriy)" : "Как слышится (необязательно)", text: $aliases)
                    if editing != nil {
                        Button(uz ? "Bekor qilish" : "Отмена") { reset() }
                    }
                    Button(editing == nil ? (uz ? "Qoʼshish" : "Добавить") : (uz ? "Saqlash" : "Сохранить")) {
                        save()
                    }
                    .disabled(word.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                    .buttonStyle(.borderedProminent)
                }
                .textFieldStyle(.roundedBorder)
                .onSubmit { save() }
                if let issue { Text(issue).foregroundStyle(Brand.red).font(.callout) }
                HStack {
                    SettingsSearchField(prompt: s.search, text: $query)
                    Text("\(dictionary.entries.count)").monospacedDigit().foregroundStyle(Brand.muted)
                }
                let results = dictionary.entries.filter { TextSearch.matches(query, in: [$0.word] + $0.aliases) }
                ScrollView {
                    LazyVStack(spacing: 0) {
                        if results.isEmpty {
                            Text(query.isEmpty ? (uz ? "Masalan, SwiftUI uchun «svift yu ay» variantini qoʼshing" : "Например, для SwiftUI добавь вариант «свифт ю ай»") : s.nothingFound)
                                .foregroundStyle(Brand.muted).padding()
                        }
                        ForEach(results) { entry in
                            HStack {
                                Text(entry.word).fontWeight(.medium)
                                Text(entry.aliases.joined(separator: ", ")).foregroundStyle(Brand.muted)
                                Spacer()
                                Button {
                                    editing = entry.id
                                    word = entry.word
                                    aliases = entry.aliases.joined(separator: ", ")
                                    issue = nil
                                    focused = true
                                } label: { Image(systemName: "pencil") }
                                .help(uz ? "Tahrirlash" : "Изменить")
                                Button {
                                    change { try $0.remove(entry.id, from: AppState.dictionaryURL) }
                                } label: { Image(systemName: "trash") }
                                .help(state.strings.delete)
                            }
                            .padding(.vertical, 9).padding(.horizontal, 8)
                            .buttonStyle(.borderless)
                            BrandDivider()
                        }
                    }
                }
            } else {
                Text(uz ? "Lugʼatni ochib boʼlmadi." : "Не удалось открыть файл словаря.").foregroundStyle(Brand.red)
            }
        }
        .padding(20).background(Brand.bg)
        .onAppear { focused = true }
    }

    private func reset() {
        editing = nil
        word = ""
        aliases = ""
        issue = nil
        focused = true
    }

    private func save() {
        guard !word.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return }
        change {
            try $0.save(word, aliases: aliases.components(separatedBy: ","), replacing: editing, to: AppState.dictionaryURL)
        }
        if issue == nil { query = "" }
    }

    private func change(_ action: (inout PersonalDictionary) throws -> Void) {
        guard var dictionary = state.personalDictionary else { return }
        do {
            try action(&dictionary)
            state.personalDictionary = dictionary
            reset()
        } catch PersonalDictionary.Problem.conflict {
            issue = uz ? "Soʼz yoki variant lugʼatda bor." : "Такое слово или вариант уже есть в словаре."
        } catch {
            issue = uz ? "Lugʼatni saqlab boʼlmadi." : "Не удалось сохранить словарь."
        }
    }
}
