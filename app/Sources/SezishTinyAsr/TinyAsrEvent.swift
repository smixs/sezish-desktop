import Foundation
import SezishCore

/// A recognized word; `join` means it is written without a space before it.
struct TinyAsrWord: Decodable, Equatable {
    let text: String
    var join: Bool?

    static func list(json: String) throws -> [TinyAsrWord] {
        try JSONDecoder().decode([TinyAsrWord].self, from: Data(json.utf8))
    }

    static func append(_ words: [TinyAsrWord], to text: inout String) {
        for word in words {
            if !text.isEmpty, word.join != true { text += " " }
            text += word.text
        }
    }
}

/// What a live session reports after each piece of audio.
struct TinyAsrEvent: Decodable, Equatable {
    let type: String
    var words: [TinyAsrWord]?
    var open: [TinyAsrWord]?
    var tail: [TinyAsrWord]?

    static func list(json: String) throws -> [TinyAsrEvent] {
        try JSONDecoder().decode([TinyAsrEvent].self, from: Data(json.utf8))
    }
}

/// The take's text as the events build it up.
struct TinyAsrTranscript: Equatable {
    private var committed = ""
    private var pending: [TinyAsrWord] = []

    mutating func apply(_ events: [TinyAsrEvent]) {
        for event in events {
            switch event.type {
            case "commit":
                TinyAsrWord.append(event.words ?? [], to: &committed)
                pending = []
            case "partial":
                pending = (event.open ?? []) + (event.tail ?? [])
            default:
                break // end-of-turn scores
            }
        }
    }

    var live: LiveText {
        var whole = committed
        TinyAsrWord.append(pending, to: &whole)
        return LiveText(stable: committed, tentative: String(whole.dropFirst(committed.count)))
    }

    /// Everything said. After `finish` the library has committed every word.
    var text: String { Self.closed(live.stable + live.tentative) }

    /// The engine writes "..." where the speaker seems cut off mid-thought. Letting go of
    /// the key is the end of the phrase.
    static func closed(_ text: String) -> String {
        for ellipsis in ["...", "…"] where text.hasSuffix(ellipsis) {
            return text.dropLast(ellipsis.count) + "."
        }
        return text
    }
}
