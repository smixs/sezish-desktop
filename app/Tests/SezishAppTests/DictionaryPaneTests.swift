import Testing
@testable import SezishApp

@MainActor @Suite struct DictionaryPaneTests {
    @Test func dictionaryIsReachableInBothLanguages() {
        let panes = SettingsPane.allCases
        #expect(panes.map { $0.title(.forLanguage(.ru)) }.contains("Мой словарь"))
        #expect(panes.map { $0.title(.forLanguage(.uz)) }.contains("Lugʼatim"))
    }
}
