import Testing
import SezishCore
@testable import SezishTinyAsr

@Suite struct TinyAsrTranscriptTests {
    private func transcript(_ steps: String...) throws -> TinyAsrTranscript {
        var transcript = TinyAsrTranscript()
        for json in steps { transcript.apply(try TinyAsrEvent.list(json: json)) }
        return transcript
    }

    @Test func aPartialIsReplacedAndACommitStays() throws {
        let open = #"[{"type":"partial","open":[{"text":"Спроси","start":0.44,"end":0.8}],"tail":[{"text":"вер","start":0.8,"end":0.9}]}]"#
        #expect(try transcript(open).live == LiveText(tentative: "Спроси вер"))
        let next = #"[{"type":"commit","words":[{"text":"Спроси","start":0.4,"end":0.8},{"text":",","start":0.8,"end":0.8,"join":true}]},{"type":"eou","at":1.2,"p":0.9},{"type":"partial","open":[{"text":"где","start":1,"end":2}],"tail":[]}]"#
        #expect(try transcript(open, next).live == LiveText(stable: "Спроси,", tentative: " где"))
    }

    @Test func theTrailingEllipsisBecomesAFullStop() {
        #expect(TinyAsrTranscript.closed("Я уже ему написал...") == "Я уже ему написал.")
        #expect(TinyAsrTranscript.closed("Ну… ладно") == "Ну… ладно")
        #expect(TinyAsrTranscript.closed("") == "")
    }

    @Test func onlyAConfidentCheckOverrulesTheLiveLanguage() {
        typealias T = TinyAsrTranscriber
        #expect(T.finalLanguage(live: "ru", detection: .init(language: "en", confidence: 0.5)) == "ru")
        #expect(T.finalLanguage(live: "ru", detection: .init(language: "en", confidence: 0.9)) == "en")
        #expect(T.finalLanguage(live: nil, detection: .init(language: "en", confidence: 0.1)) == "en")
        #expect(T.finalLanguage(live: "ru", detection: nil) == "ru")
        #expect(T.finalLanguage(live: nil, detection: nil) == nil)
    }
}
