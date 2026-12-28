import SezishCore

/// Live text from a model that only reads finished audio: the last few seconds are read
/// again and again while the user speaks. For the screen only — the transcript itself comes
/// from the full chunks, so the preview can use short pieces without costing accuracy.
struct LivePreview {
    /// The piece being re-read never grows past this, which bounds the cost of one update.
    static let pieceLimit = 8 * 16_000
    static let searchWindow = 4 * 16_000
    /// New audio needed before the next update.
    static let minimumStep = 6_400 // 0.4 s @ 16 kHz

    private var cutter = StreamCutter(limit: pieceLimit, searchWindow: searchWindow)
    private var committed = ""
    private var reading = ""
    private var unread = 0
    private var step = minimumStep

    mutating func append(_ samples: [Float]) {
        cutter.append(samples)
        unread += samples.count
    }

    /// Reads the audio when enough of it is new, and returns what to show.
    mutating func update(read: ([Float]) throws -> String) rethrows -> LiveText? {
        guard unread >= step else { return nil }
        unread = 0
        while let piece = cutter.nextChunk() {
            let text = try read(piece)
            committed = [committed, text].filter { !$0.isEmpty }.joined(separator: " ")
            reading = ""
        }
        guard !SilenceGate.isNearSilent(cutter.pending) else { return nil }
        let current = try read(cutter.pending)
        defer { reading = current }
        return LiveText(committed: committed, previous: reading, current: current)
    }

    /// An update that took `seconds` earns a pause twice as long, so the preview never
    /// takes more than a third of the engine.
    mutating func tookSeconds(_ seconds: Double) {
        step = max(Self.minimumStep, Int(seconds * 2 * 16_000))
    }
}
