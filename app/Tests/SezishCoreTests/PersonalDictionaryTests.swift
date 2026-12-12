import Foundation
import Testing
import SezishCore

@Suite struct PersonalDictionaryTests {
    @Test func editingAndDeletingAfterReopeningDoesNotStealAnotherSpelling() throws {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: url) }
        var words = try PersonalDictionary(contentsOf: url)
        try words.save("Foo Bar", aliases: ["фубар", "Фубар", "  "], to: url)
        try words.save("C++", aliases: ["си плюс плюс"], to: url)
        #expect(throws: PersonalDictionary.Problem.conflict) {
            try words.save("Foo", aliases: ["ФУБАР"], to: url)
        }
        #expect(throws: PersonalDictionary.Problem.conflict) {
            try words.save("foo BAR", aliases: [], to: url)
        }
        words = try PersonalDictionary(contentsOf: url)
        #expect(words.entries.first { $0.word == "Foo Bar" }?.aliases == ["фубар"])
        try words.save("FooBar", aliases: ["фу бар"], replacing: "foo bar", to: url)
        #expect(words.apply(to: "фубар Фу   бар си плюс плюс") == "фубар FooBar C++")
        try words.remove("foobar", from: url)
        let reopened = try PersonalDictionary(contentsOf: url)
        #expect(reopened.apply(to: "фу бар си плюс плюс") == "фу бар C++")
    }
}
