import Testing
@testable import SezishCore

@Suite struct LiveTextTests {
    @Test func wordsBothReadingsShareAreSettled() {
        let text = LiveText(committed: "", previous: "давай откроем кот", current: "давай откроем код вообще")
        #expect(text == LiveText(stable: "давай откроем", tentative: " код вообще"))
    }

    @Test func committedTextStaysInFrontOfTheReading() {
        #expect(LiveText(committed: "Раз.", previous: "", current: "два")
            == LiveText(stable: "Раз.", tentative: " два"))
        #expect(LiveText(committed: "Раз.", previous: "два", current: "два")
            == LiveText(stable: "Раз. два", tentative: ""))
        #expect(LiveText(committed: "", previous: "", current: "два")
            == LiveText(stable: "", tentative: "два"))
        #expect(LiveText(committed: "", previous: "два", current: "").isEmpty)
    }

    @Test func tailKeepsTheLastWholeWordsAndTheirHalves() {
        let text = LiveText(stable: "один два три", tentative: " четыре")
        #expect(text.tail(100) == text)
        #expect(text.tail(11) == LiveText(stable: "три", tentative: " четыре"))
        #expect(text.tail(6) == LiveText(stable: "", tentative: "четыре"))
        #expect(LiveText(stable: "сверхдлинноеслово").tail(5) == LiveText(stable: "слово"))
    }

    /// Whatever the halves, the tail is a suffix of the text and fits the limit.
    @Test func tailIsAlwaysAFittingSuffix() {
        let whole = "а бб ввв гггг ддддд"
        for split in 0...whole.count {
            let text = LiveText(stable: String(whole.prefix(split)), tentative: String(whole.dropFirst(split)))
            for limit in 1...whole.count + 1 {
                let tail = text.tail(limit)
                #expect((tail.stable + tail.tentative).count <= limit)
                #expect(whole.hasSuffix(tail.stable + tail.tentative))
                #expect(!tail.isEmpty)
            }
        }
    }
}
