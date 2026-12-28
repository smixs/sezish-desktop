import Foundation
import Testing
import SezishCore
@testable import SezishTinyAsr

/// The real engine on synthesized speech. Self-skips where the model is not installed.
@Suite(.serialized) struct TinyAsrIntegrationTests {
    private func makeTranscriber() -> TinyAsrTranscriber? {
        let store = ModelStore(model: .tinyRuEn)
        guard store.isComplete, case .tinyAsr(let recognizer, let vad, let detector) = AsrModel.tinyRuEn.runtime
        else { return nil }
        return TinyAsrTranscriber(recognizer: store.localURL(for: recognizer),
                                  vad: store.localURL(for: vad), detector: store.localURL(for: detector))
    }

    /// 16 kHz mono speech from the system voice.
    private func speech(_ text: String, voice: String) throws -> [Float] {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString + ".wav")
        defer { try? FileManager.default.removeItem(at: url) }
        let say = Process()
        say.executableURL = URL(fileURLWithPath: "/usr/bin/say")
        say.arguments = ["-v", voice, "-o", url.path, "--data-format=LEF32@16000", text]
        try say.run()
        say.waitUntilExit()
        let data = try Data(contentsOf: url)
        guard let mark = data.range(of: Data("data".utf8)) else { return [] }
        return data[(mark.upperBound + 4)...].withUnsafeBytes { raw in
            (0..<raw.count / 4).map { raw.loadUnaligned(fromByteOffset: $0 * 4, as: Float.self) }
        }
    }

    private final class Shown: @unchecked Sendable {
        private let lock = NSLock()
        private var texts: [LiveText] = []
        func add(_ text: LiveText) { lock.withLock { texts.append(text) } }
        var all: [LiveText] { lock.withLock { texts } }
    }

    private func dictate(_ samples: [Float], to engine: TinyAsrTranscriber) async throws -> (String, [LiveText]) {
        let shown = Shown()
        await engine.startStream { shown.add($0) }
        for start in stride(from: 0, to: samples.count, by: 1_600) {
            engine.feed(Array(samples[start..<min(start + 1_600, samples.count)]))
            // The drains run on the actor; a call into it lets the queued ones go first.
            try await engine.warmup()
        }
        return (try await engine.finishStream(), shown.all)
    }

    @Test func englishAndRussianAreBothHeardAndShownLive() async throws {
        guard let engine = makeTranscriber() else { return }
        for (voice, phrase, word) in [
            ("Samantha", "Please check the deployment logs and tell me why it failed.", "logs"),
            ("Milena", "Проверь, пожалуйста, почему вчера не прошла выкладка сайта.", "вчера"),
        ] {
            let samples = try speech(phrase, voice: voice)
            guard samples.count > 16_000 else { continue } // voice not installed
            let (text, live) = try await dictate(samples, to: engine)
            #expect(text.contains(word), "\(text)")
            #expect(live.contains { ($0.stable + $0.tentative).contains(word) })
            #expect(try await engine.transcribe(samples).contains(word))
        }
    }

    @Test func silenceGivesNoText() async throws {
        guard let engine = makeTranscriber() else { return }
        let silence = [Float](repeating: 0, count: 32_000)
        #expect(try await engine.transcribe(silence) == "")
        let (text, live) = try await dictate(silence, to: engine)
        #expect(text == "" && live.isEmpty)
    }

    @Test func aCancelledTakeLeavesNothingBehind() async throws {
        guard let engine = makeTranscriber() else { return }
        let samples = try speech("Удали этот текст", voice: "Milena")
        await engine.startStream { _ in }
        engine.feed(samples)
        await engine.cancelStream()
        let (text, _) = try await dictate([Float](repeating: 0, count: 16_000), to: engine)
        #expect(text == "")
    }
}
