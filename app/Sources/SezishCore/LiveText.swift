/// What a take has said so far, shown on the HUD while the user is still speaking.
/// Display only: it is never pasted or stored.
public struct LiveText: Sendable, Equatable {
    /// Words the engine no longer changes.
    public var stable: String
    /// Words it may still rewrite. Carries its own leading space, so the two halves
    /// concatenate as they are.
    public var tentative: String

    public init(stable: String = "", tentative: String = "") {
        self.stable = stable
        self.tentative = tentative
    }

    public var isEmpty: Bool { stable.isEmpty && tentative.isEmpty }

    /// `committed` text plus the newest reading of what follows it. The words the previous
    /// reading already had, from the start, count as settled.
    public init(committed: String, previous: String, current: String) {
        let old = previous.split(separator: " ")
        let new = current.split(separator: " ")
        let agreed = zip(old, new).prefix { $0 == $1 }.count
        let settled = new.prefix(agreed).joined(separator: " ")
        stable = [committed, settled].filter { !$0.isEmpty }.joined(separator: " ")
        let rest = new.dropFirst(agreed).joined(separator: " ")
        tentative = rest.isEmpty || stable.isEmpty ? rest : " " + rest
    }

    /// The last words that fit `limit` characters: the HUD shows one line, and a
    /// ten-minute take must not be laid out for it. Cuts at a word, keeps the halves.
    public func tail(_ limit: Int) -> LiveText {
        var excess = stable.count + tentative.count - limit
        guard excess > 0 else { return self }
        var characters = Array(stable + tentative)
        if let space = characters[excess...].firstIndex(of: " ") { excess = space + 1 }
        characters.removeFirst(excess)
        let kept = max(stable.count - excess, 0)
        return LiveText(stable: String(characters.prefix(kept)),
                        tentative: String(characters.dropFirst(kept)))
    }
}
