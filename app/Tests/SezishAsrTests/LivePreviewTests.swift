import Testing
import SezishCore
@testable import SezishAsr

@Suite struct LivePreviewTests {
    private func speech(_ seconds: Double) -> [Float] {
        (0..<Int(seconds * 16_000)).map { $0 % 2 == 0 ? 0.3 : -0.3 }
    }

    @Test func waitsForEnoughNewAudio() throws {
        var preview = LivePreview()
        preview.append(speech(0.3))
        #expect(preview.update { _ in "рано" } == nil)
        preview.append(speech(0.1))
        #expect(preview.update { _ in "раз" } == LiveText(tentative: "раз"))
        #expect(preview.update { _ in "ещё" } == nil)
        preview.append(speech(0.4))
        #expect(preview.update { _ in "раз два" } == LiveText(stable: "раз", tentative: " два"))
    }

    @Test func aSlowEngineIsAskedLessOften() {
        var preview = LivePreview()
        preview.tookSeconds(0.5)
        preview.append(speech(0.9))
        #expect(preview.update { _ in "x" } == nil)
        preview.append(speech(0.1))
        #expect(preview.update { _ in "x" } != nil)
    }

    /// However long the take, one reading stays short and no audio is skipped.
    @Test func readingsStayShortAndFinishedPiecesStayOnScreen() {
        var preview = LivePreview()
        var longest = 0
        var last: LiveText?
        for _ in 0..<60 {
            preview.append(speech(0.5))
            if let text = preview.update(read: { longest = max(longest, $0.count); return "\($0.count)" }) { last = text }
        }
        #expect(longest <= LivePreview.pieceLimit)
        let read = ((last?.stable ?? "") + (last?.tentative ?? "")).split(separator: " ").compactMap { Int($0) }
        #expect(read.reduce(0, +) == 30 * 16_000)
    }

    @Test func silenceIsNotRead() {
        var preview = LivePreview()
        preview.append([Float](repeating: 0, count: 16_000))
        #expect(preview.update { _ in "Спасибо." } == nil)
    }
}
