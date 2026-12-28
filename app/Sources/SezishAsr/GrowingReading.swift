import SezishCore

/// The reading of a chunk that is still being spoken. It feeds the words on the HUD, and
/// it is why the text is there when the key is released.
///
/// The model reads whole utterances, and half a minute costs over a second. So:
/// - each step reads only the new audio plus some speech before it, and the two readings are
///   joined between two words both agree on;
/// - at a pause the step looks 10 s back, and its result, `base`, is what later steps build
///   on. Over 734 dictated words this gave 25 the spelling checker does not know, against 23
///   for whole chunks and 31 with 6 s;
/// - between pauses a step looks 6 s back from `base`, and only the next step replaces it.
/// The release then needs one short reading, or none after a pause.
struct GrowingReading {
    struct Reading: Equatable {
        /// The best token of every frame.
        var path: [Int] = []
        /// How many samples of the chunk it covers.
        var count = 0
    }

    /// One frame of the model's output: 40 ms.
    static let samplesPerFrame = 640
    /// Frames read again so that the new words have speech before them.
    static let solidOverlap = 250 // 10 s
    static let quickOverlap = 150 // 6 s
    static let pause = AudioChunker.probeWindow // 200 ms
    /// A pause is this much quieter than the loudest speech: a noisy room never gets under
    /// the absolute threshold.
    static let relativeQuiet: Float = 0.1
    /// New audio needed before the next update.
    static let minimumStep = 6_400 // 0.4 s @ 16 kHz
    /// Speech without a pause moves `base` too, or every step would grow.
    static let longestStep = 5 * 16_000

    private let blank: Int
    /// Tokens that begin a word. A seam inside a word would glue two spellings of it.
    private let wordStarts: Set<Int>
    private(set) var base = Reading()
    private(set) var latest = Reading()
    private var loudest: Float = 0
    private var step = minimumStep

    init(vocab: Vocab) {
        blank = vocab.blankId
        wordStarts = Set(vocab.tokens.indices.filter {
            vocab.tokens[$0].hasPrefix(CtcDecoder.spaceMarker)
        })
    }

    /// `new` is what was just added to the chunk.
    mutating func hear(_ new: [Float]) {
        for start in stride(from: 0, to: new.count, by: Self.pause) {
            loudest = max(loudest, AudioChunker.rms(new, start..<min(start + Self.pause, new.count)))
        }
    }

    /// Something was said since the last update, and either enough of it or a pause came.
    func wantsUpdate(_ chunk: [Float]) -> Bool {
        guard loudest >= AudioChunker.silenceRMS else { return false }
        if isPaused(chunk) { return !isQuiet(chunk, from: base.count) }
        return chunk.count - latest.count >= step
    }

    /// An update that took `seconds` earns a pause twice as long, so the updates never take
    /// more than a third of the engine.
    mutating func tookSeconds(_ seconds: Double) {
        step = max(Self.minimumStep, Int(seconds * 2 * 16_000))
    }

    /// `read` returns the best token per frame.
    mutating func update(to chunk: [Float], read: ([Float]) throws -> [Int]) rethrows {
        try extend(to: chunk, solid: isPaused(chunk) || chunk.count - base.count >= Self.longestStep, read: read)
    }

    private mutating func extend(
        to chunk: [Float], solid: Bool, read: ([Float]) throws -> [Int]
    ) rethrows {
        let from = max(base.path.count - (solid ? Self.solidOverlap : Self.quickOverlap), 0)
        let new = try read(Array(chunk[(from * Self.samplesPerFrame)...]))
        if from > 0, let seam = seam(from: from, new: new) {
            latest = Reading(path: Array(base.path[..<seam]) + new[(seam - from)...], count: chunk.count)
        } else {
            latest = Reading(path: from == 0 ? new : try read(chunk), count: chunk.count)
        }
        if solid { base = latest }
    }

    /// The reading of the finished chunk.
    mutating func finish(_ chunk: [Float], read: ([Float]) throws -> [Int]) rethrows -> [Int] {
        if try !isComplete(chunk, read: read) { try extend(to: chunk, solid: false, read: read) }
        return latest.path
    }

    /// No word followed the last update. Loudness alone cannot tell that — a last word may
    /// be whispered — so unless the rest is silent, `read` listens to it.
    private func isComplete(_ chunk: [Float], read: ([Float]) throws -> [Int]) rethrows -> Bool {
        guard latest.count > 0 else { return false }
        if latest.count == chunk.count { return true }
        guard isQuiet(chunk, from: latest.count) else { return false }
        let rest = Array(chunk[max(latest.count - Self.pause, 0)...])
        return try SilenceGate.isNearSilent(rest) || read(rest).allSatisfy { $0 == blank }
    }

    private func isPaused(_ chunk: [Float]) -> Bool {
        chunk.count >= Self.pause && isQuiet(chunk, from: chunk.count - Self.pause)
    }

    private func isQuiet(_ chunk: [Float], from start: Int) -> Bool {
        let limit = max(AudioChunker.silenceRMS, loudest * Self.relativeQuiet)
        return stride(from: start, to: chunk.count, by: Self.pause).allSatisfy {
            AudioChunker.rms(chunk, $0..<min($0 + Self.pause, chunk.count)) < limit
        }
    }

    /// The frame to switch readings at: silent in both, between the same two words, and as
    /// close as possible to the middle of the overlap, where both know the context best.
    private func seam(from: Int, new: [Int]) -> Int? {
        let shared = min(base.path.count - from, new.count)
        let old = Array(base.path[from..<from + shared])
        let margin = shared / 5
        let candidates = (margin..<max(shared - margin, margin)).filter { frame in
            guard old[frame] == blank, new[frame] == blank,
                  let next = old[frame...].first(where: { $0 != blank }), wordStarts.contains(next)
            else { return false }
            return next == new[frame..<shared].first { $0 != blank }
                && old[..<frame].last { $0 != blank } == new[..<frame].last { $0 != blank }
        }
        return candidates.min { abs($0 - shared / 2) < abs($1 - shared / 2) }.map { from + $0 }
    }
}
