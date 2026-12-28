import Testing
@testable import SezishAsr

/// A stand-in model: every 40 ms frame of the audio carries its own token in its level, so a
/// reading can be checked against the audio without the real weights.
@Suite struct GrowingReadingTests {
    /// 0 is blank, 1-5 begin words, 6-8 go inside them.
    private static let vocab: Vocab = {
        try! Vocab(tokens: ["<blk>", "▁a", "▁b", "▁c", "▁d", "▁e", "x", "y", "z"], blankId: 0)
    }()

    private func audio(_ tokens: [Int]) -> [Float] {
        tokens.flatMap { token in
            (0..<GrowingReading.samplesPerFrame).map { ($0 % 2 == 0 ? 1 : -1) * Float(token) / 10 }
        }
    }

    private func read(_ samples: [Float]) -> [Int] {
        stride(from: 0, to: samples.count, by: GrowingReading.samplesPerFrame).map {
            Int((abs(samples[$0]) * 10).rounded())
        }
    }

    /// Words of three frames with a blank after each.
    private func speech(words: Int) -> [Int] {
        (0..<words).flatMap { [1 + $0 % 5, 6 + $0 % 3, 6 + ($0 / 2) % 3, 0] }
    }

    private let silence = [Int](repeating: 0, count: 10)

    @Test func theReadingInPartsEqualsTheWholeAndStaysShort() {
        let whole = speech(words: 180) // 28.8 s
        let samples = audio(whole)
        var reading = GrowingReading(vocab: Self.vocab)
        reading.hear(samples)
        var longest = 0
        for end in stride(from: 16_000, through: samples.count, by: 16_000) {
            let chunk = Array(samples[..<end])
            reading.update(to: chunk) { longest = max(longest, $0.count); return read($0) }
            #expect(reading.latest.path == Array(whole.prefix(reading.latest.path.count)))
        }
        #expect(reading.finish(samples) { read($0) } == whole)
        #expect(longest <= (GrowingReading.solidOverlap + 1) * 640 + GrowingReading.longestStep + 16_000)
    }

    @Test func aReleaseAfterAPauseReadsNothing() {
        let spoken = audio(speech(words: 5) + silence)
        var reading = GrowingReading(vocab: Self.vocab)
        reading.hear(spoken)
        #expect(reading.wantsUpdate(spoken))
        reading.update(to: spoken) { read($0) }
        let released = spoken + audio(silence)
        #expect(!reading.wantsUpdate(released))
        var readings = 0
        #expect(reading.finish(released) { readings += 1; return read($0) } == read(spoken))
        #expect(readings == 0)
    }

    /// Under the pause threshold but not silent: the model decides whether it is a word.
    @Test func aWhisperedLastWordIsNotLost() {
        let spoken = audio(speech(words: 5) + silence)
        let whisper = (0..<6_400).map { $0 % 2 == 0 ? Float(0.006) : -0.006 }
        var reading = GrowingReading(vocab: Self.vocab)
        reading.hear(spoken + whisper)
        reading.update(to: spoken) { read($0) }
        let path = reading.finish(spoken + whisper) { [Int](repeating: 0, count: $0.count / 640 - 1) + [3] }
        #expect(path.last == 3)
    }

    @Test func wordsAfterThePauseAreRead() {
        let first = speech(words: 5) + silence
        let all = first + speech(words: 3)
        var reading = GrowingReading(vocab: Self.vocab)
        reading.hear(audio(all))
        reading.update(to: audio(first)) { read($0) }
        #expect(reading.finish(audio(all)) { read($0) } == all)
    }

    /// Readings that never agree are not glued: the whole chunk is read instead.
    @Test func withoutACommonWordTheWholeChunkIsRead() {
        let whole = speech(words: 60)
        let samples = audio(whole)
        var reading = GrowingReading(vocab: Self.vocab)
        let first = Array(samples[..<(200 * 640)])
        reading.update(to: first) { _ in [Int](repeating: 7, count: 200) }
        #expect(reading.finish(samples) { read($0) } == whole)
    }

    /// A quick step is only shown: the reading at the pause does not build on its words.
    @Test func aQuickReadingIsReplacedAtThePause() {
        let whole = speech(words: 5) + silence + speech(words: 3)
        let paused = whole + silence
        var reading = GrowingReading(vocab: Self.vocab)
        reading.hear(audio(paused))
        reading.update(to: audio(whole)) { [Int](repeating: 8, count: read($0).count) }
        #expect(reading.latest.path.allSatisfy { $0 == 8 })
        #expect(reading.base == .init())
        #expect(reading.wantsUpdate(audio(paused)))
        reading.update(to: audio(paused)) { read($0) }
        #expect(reading.base.path == paused)
        #expect(!reading.wantsUpdate(audio(paused + silence)))
    }

    @Test func silenceIsNeverReadAndASlowEngineIsAskedLessOften() {
        var reading = GrowingReading(vocab: Self.vocab)
        let quiet = [Float](repeating: 0.001, count: 32_000)
        reading.hear(quiet)
        #expect(!reading.wantsUpdate(quiet))
        let loud = audio(speech(words: 5)) // 0.8 s
        reading.hear(loud)
        #expect(reading.wantsUpdate(loud))
        reading.tookSeconds(0.5)
        #expect(!reading.wantsUpdate(loud))
    }
}
