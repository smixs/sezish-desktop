import Testing
@testable import SezishApp

@MainActor @Suite struct DictionaryPaneTests {
    @Test func dictionaryIsReachableInBothLanguages() {
        let panes = SettingsPane.allCases
        #expect(panes.map { $0.title(.forLanguage(.ru)) }.contains("Мой словарь"))
        #expect(panes.map { $0.title(.forLanguage(.uz)) }.contains("Lugʼatim"))
    }
}

extension DictionaryPaneTests {
    @Test func releaseNotesAreTheFirstPageOnlyUntilSeenAndRemainAccessible() {
        let first = SettingsPane.initial(version: "0.1.27", seen: "0.1.24")
        #expect(first.title(.ru) == "Что нового")
        #expect(first.title(.uz) == "Yangiliklar")
        #expect(SettingsPane.initial(version: "0.1.27", seen: nil) == first)
        #expect(SettingsPane.initial(version: "0.1.27", seen: "0.1.27") == .general)
        #expect(SettingsPane.allCases.contains(first))
    }
}
