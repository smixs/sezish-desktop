import Foundation

/// Local, user-authored spellings. Run one pass on the original transcript so
/// replacements cannot trigger further rules or be overwritten by window hints.
public struct PersonalDictionary: Sendable {
    public struct Entry: Codable, Identifiable, Sendable {
        public let word: String
        public let aliases: [String]
        public var id: String { word.lowercased() }
    }
    public enum Problem: Error { case conflict, empty }
    public private(set) var entries: [Entry] = []
    private var replacements: [String: String] = [:]
    private var pattern: NSRegularExpression?

    public init() {}

    public init(contentsOf url: URL) throws {
        do {
            try self.init(entries: JSONDecoder().decode([Entry].self, from: Data(contentsOf: url)))
        } catch CocoaError.fileReadNoSuchFile {
            self.init()
        }
    }

    private static func clean(_ value: String) -> String {
        value.split(whereSeparator: \.isWhitespace).joined(separator: " ")
    }

    private init(entries: [Entry]) throws {
        self.entries = entries.sorted { $0.id < $1.id }
        for entry in entries {
            for variant in [entry.word] + entry.aliases {
                let key = Self.clean(variant).lowercased()
                guard !key.isEmpty else { throw Problem.empty }
                if let other = replacements[key], other != entry.word { throw Problem.conflict }
                replacements[key] = entry.word
            }
        }
        guard !replacements.isEmpty else { return }
        let choices = replacements.keys.sorted { $0.utf8.count > $1.utf8.count }.map {
            NSRegularExpression.escapedPattern(for: $0).replacingOccurrences(of: " ", with: #"[ \t]+"#)
        }.joined(separator: "|")
        // Skip addresses, paths and domains. The only capture is a whole rule.
        let protected = #"(?<!\S)\S*[/@\\]\S*|[\p{L}\p{N}_-]+(?:\.[\p{L}\p{N}_-]+)+"#
        let edge = #"[\p{L}\p{M}\p{N}_'’ʻʼ-]"#
        pattern = try NSRegularExpression(pattern: protected + "|(?<!" + edge + ")(" + choices + ")(?!" + edge + ")",
                                          options: .caseInsensitive)
    }

    public mutating func save(_ word: String, aliases: [String], replacing id: String? = nil, to url: URL) throws {
        let name = Self.clean(word)
        var seen = Set([name.lowercased()])
        let variants = aliases.map(Self.clean).filter { !$0.isEmpty && seen.insert($0.lowercased()).inserted }
        let entry = Entry(word: name, aliases: variants)
        let remaining = entries.filter { $0.id != id }
        guard !remaining.contains(where: { $0.id == entry.id }) else { throw Problem.conflict }
        let next = try Self(entries: remaining + [entry])
        try next.write(to: url)
        self = next
    }

    public mutating func remove(_ id: String, from url: URL) throws {
        let next = try Self(entries: entries.filter { $0.id != id })
        try next.write(to: url)
        self = next
    }

    private func write(to url: URL) throws {
        try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        try encoder.encode(entries).write(to: url, options: .atomic)
    }

    public func apply(to text: String, window: WindowVocabulary? = nil) -> String {
        guard let pattern else { return window?.apply(to: text) ?? text }
        func fallback(_ part: Substring) -> String {
            window?.apply(to: String(part)) ?? String(part)
        }
        var result = ""
        var start = text.startIndex
        for match in pattern.matches(in: text, range: NSRange(text.startIndex..., in: text)) {
            guard let range = Range(match.range(at: 1), in: text),
                  let word = replacements[Self.clean(String(text[range])).lowercased()] else { continue }
            result += fallback(text[start..<range.lowerBound]) + word
            start = range.upperBound
        }
        return result + fallback(text[start...])
    }
}
