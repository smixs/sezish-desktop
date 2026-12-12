import Foundation

/// A single take's spelling hints. The original window text never leaves the
/// reader. Match whole words, never substrings or edit-distance guesses.
public struct WindowVocabulary: Sendable {
    private let spellings: [String: String]
    private static let ignored: Set<String> = [
        "Search", "Settings", "File", "Window", "Edit", "History", "Help", "Open",
        "Close", "Save", "Today", "View", "Home", "New", "General", "Recent", "Share",
        "Cancel", "Back", "Delete", "Copy", "Paste", "More", "Tools", "Sidebar",
    ]
    // Skip addresses, file paths, and identifiers containing digits or underscores.
    private static let tokens = try! NSRegularExpression(
        pattern: #"(?<!\S)\S*[/@\\]\S*|[\p{L}\p{N}_]+(?:\.[\p{L}\p{N}_]+)+|([\p{L}\p{N}_]+(?:['’‘ʻʼ-][\p{L}\p{N}_]+)*)"#
    )

    public init(_ visibleText: String) {
        var choices: [String: Set<String>] = [:]
        var order: [String] = []
        let input = String(visibleText.prefix(12_000))
        for match in Self.tokens.matches(in: input, range: NSRange(input.startIndex..., in: input)) {
            guard let range = Range(match.range(at: 1), in: input) else { continue }
            let token = input[range]
            let parts = token.split(separator: "-")
            // A lowercase project slug can still carry useful names.
            for part in parts.count > 1 ? [token] + parts : [token] {
                let word = String(part)
                let acronym = word.allSatisfy(\.isUppercase)
                let slug = parts.count > 1 && word.count >= 5 && word.utf8.allSatisfy { $0 < 128 }
                guard ((acronym ? 3 : 4)...32).contains(word.count), !Self.ignored.contains(word),
                      slug || word.contains(where: \.isUppercase),
                      !word.contains(where: \.isNumber), !word.contains("_") else { continue }
                let key = Self.key(word)
                if choices[key] == nil { order.append(key) }
                choices[key, default: []].insert(word)
            }
        }
        var result: [String: String] = [:]
        for key in order {
            guard let words = choices[key], words.count == 1, let word = words.first else { continue }
            result[key] = word
            if result.count == 24 { break }
        }
        spellings = result
    }

    public func apply(to text: String) -> String {
        guard !spellings.isEmpty else { return text }
        var output = ""
        var start = text.startIndex
        for match in Self.tokens.matches(in: text, range: NSRange(text.startIndex..., in: text)) {
            guard let range = Range(match.range(at: 1), in: text), (3...32).contains(match.range(at: 1).length) else { continue }
            let raw = String(text[range])
            guard let term = spellings[Self.key(raw)], raw != term else { continue }
            // Sound-alikes only bridge Cyrillic speech to a Latin spelling.
            // Within one alphabet keep the actual letters, including in code.
            let sameWords = Self.fold(raw) == Self.fold(term)
            guard sameWords || (Self.hasCyrillic(raw) && !Self.hasCyrillic(term)) else { continue }
            if sameWords, Self.hasCyrillic(term), !term.dropFirst().contains(where: \.isUppercase) { continue }
            output += text[start..<range.lowerBound]
            output += term
            start = range.upperBound
        }
        output += text[start...]
        return output
    }

    private static let letters: [Character: String] = [
        "а":"a","б":"b","в":"v","г":"g","д":"d","е":"e","ё":"yo","ж":"j","з":"z",
        "и":"i","й":"y","к":"k","л":"l","м":"m","н":"n","о":"o","п":"p","р":"r",
        "с":"s","т":"t","у":"u","ф":"f","х":"x","ц":"ts","ч":"ch","ш":"sh","щ":"shch",
        "ъ":"'","ы":"y","ь":"","э":"e","ю":"yu","я":"ya","ў":"o'","ғ":"g'","қ":"q","ҳ":"h",
        "’":"'","‘":"'","ʻ":"'","ʼ":"'",
    ]

    private static func hasCyrillic(_ word: String) -> Bool {
        word.unicodeScalars.contains { (0x0400...0x052F).contains($0.value) }
    }

    private static func fold(_ word: String) -> String {
        String(word.lowercased().map { "’‘ʻʼ".contains($0) ? "'" : $0 })
    }

    private static func key(_ word: String) -> String {
        let lower = word.lowercased().replacingOccurrences(of: "дж", with: "ж")
        let latin = lower.map { letters[$0] ?? String($0) }.joined()
        return latin.replacingOccurrences(of: "ay", with: "ey")
            .replacingOccurrences(of: "ca", with: "ka")
    }
}
