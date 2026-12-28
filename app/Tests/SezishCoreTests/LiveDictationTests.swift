import Foundation
import Testing
@testable import SezishCore

private struct LoudMic: MicCapture {
    func start() throws {}
    func stop() async throws -> [Float] { (0..<8_000).map { $0 % 2 == 0 ? 0.3 : -0.3 } }
}

private struct NoInserter: TextInserter {
    func insert(_ text: String) async throws {}
}

/// Hands every take's text callback to the test, so it can speak for any take at any time.
private final class LiveEngine: StreamingTranscriber, @unchecked Sendable {
    let callbacks: AsyncStream<@Sendable (LiveText) -> Void>
    private let continuation: AsyncStream<@Sendable (LiveText) -> Void>.Continuation
    init() { (callbacks, continuation) = AsyncStream.makeStream() }
    func transcribe(_ samples16k: [Float]) async throws -> String { "итог" }
    func startStream() async {}
    func startStream(onText: @escaping @Sendable (LiveText) -> Void) async { continuation.yield(onText) }
    func feed(_ samples16k: [Float]) {}
    func finishStream() async throws -> String { "итог" }
    func cancelStream() async {}
}

@MainActor
@Suite struct LiveDictationTests {
    /// Everything already queued on the main queue has run once this returns.
    private func drainMainQueue() async {
        await withCheckedContinuation { done in DispatchQueue.main.async { done.resume() } }
    }

    private func makeCoordinator(_ engine: LiveEngine) throws -> (DictationCoordinator, URL) {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        return (DictationCoordinator(
            mic: LoudMic(), transcriber: engine, engine: "local", inserter: NoInserter(),
            history: try DictationHistory(directory: dir)), dir)
    }

    @Test func liveTextsArriveInOrderWhileRecording() async throws {
        let engine = LiveEngine()
        let (coordinator, dir) = try makeCoordinator(engine)
        defer { try? FileManager.default.removeItem(at: dir) }
        var shown: [String] = []
        coordinator.onLiveText = { shown.append($0.stable) }
        var takes = engine.callbacks.makeAsyncIterator()

        coordinator.begin()
        let speak = await takes.next()!
        for index in 0..<50 { speak(LiveText(stable: "\(index)")) }
        await drainMainQueue()

        #expect(shown == (0..<50).map(String.init))
    }

    @Test func aLateTextNeverReachesTheNextTakeOrAFinishedOne() async throws {
        let engine = LiveEngine()
        let (coordinator, dir) = try makeCoordinator(engine)
        defer { try? FileManager.default.removeItem(at: dir) }
        var shown: [String] = []
        coordinator.onLiveText = { shown.append($0.stable) }
        var takes = engine.callbacks.makeAsyncIterator()

        coordinator.begin()
        let first = await takes.next()!
        #expect(await coordinator.end() == .inserted)
        first(LiveText(stable: "после конца"))
        await drainMainQueue()

        coordinator.begin()
        let second = await takes.next()!
        first(LiveText(stable: "из прошлой записи"))
        second(LiveText(stable: "новая"))
        await drainMainQueue()
        #expect(shown == ["новая"])

        await coordinator.cancel()
        second(LiveText(stable: "после отмены"))
        await drainMainQueue()
        #expect(shown == ["новая"])
    }
}
