import Foundation
import SezishCore
import os

/// The light streaming engine: words appear while the user speaks.
///
/// The library recognizes one language at a time and returns nothing for speech in another,
/// so the language is detected from the audio. The first detection opens the session; it is
/// checked again for `settleSamples` more, and a changed answer reopens the session and
/// replays the take. At the end the whole take is checked once more.
public actor TinyAsrTranscriber: StreamingTranscriber {
    /// Shorter audio gives an unreliable language.
    static let detectionSamples = 12_800 // 0.8 s @ 16 kHz
    static let settleSamples = 32_000 // 2 s
    /// How sure the final check must be to throw away what the user has been reading.
    static let overruleConfidence: Float = 0.7

    private let files: (recognizer: URL, vad: URL, detector: URL)
    private var loaded: TinyAsrModels?

    private nonisolated let inbox = SampleBuffer()
    private var take: [Float] = []
    private var pushed = 0
    private var session: TinyAsrSession?
    private var settledAt: Int?
    private var transcript = TinyAsrTranscript()
    private var failure: Error?
    private var streaming = false
    private var onText: (@Sendable (LiveText) -> Void)?

    private nonisolated let logger = Logger(subsystem: "com.smixs.sezish", category: "asr.tiny")

    public init(recognizer: URL, vad: URL, detector: URL) {
        files = (recognizer, vad, detector)
    }

    public func warmup() async throws { _ = try models() }

    public func transcribe(_ samples16k: [Float]) async throws -> String {
        guard !samples16k.isEmpty else { return "" }
        let models = try models()
        guard let language = models.detectLanguage(samples16k)?.language else { return "" }
        return try recognize(samples16k, language: language)
    }

    // MARK: - StreamingTranscriber

    public func startStream() async { await startStream(onText: { _ in }) }

    /// The inbox is left alone: the mic starts in parallel, and what it already delivered is
    /// the beginning of the speech.
    public func startStream(onText: @escaping @Sendable (LiveText) -> Void) async {
        resetTake()
        self.onText = onText
        streaming = true
        do { _ = try models() } catch { fail(error) }
    }

    public nonisolated func feed(_ samples16k: [Float]) {
        guard !samples16k.isEmpty else { return }
        inbox.append(samples16k)
        Task { await self.recognizeNewAudio() }
    }

    public func finishStream() async throws -> String {
        streaming = false
        take += inbox.takeAll()
        defer { resetTake() }
        if let failure { throw failure }

        let detection = try models().detectLanguage(take)
        guard let language = Self.finalLanguage(live: session?.language, detection: detection) else {
            return ""
        }
        guard let session, session.language == language else {
            return try recognize(take, language: language)
        }
        transcript.apply(try session.push(Array(take[pushed...])))
        transcript.apply(try session.finish())
        let text = transcript.text
        return text.isEmpty ? try recognize(take, language: language) : text
    }

    public func cancelStream() async {
        streaming = false
        inbox.reset()
        resetTake()
    }

    /// The live session's language stands unless the whole take clearly says otherwise.
    static func finalLanguage(live: String?, detection: TinyAsrModels.Detection?) -> String? {
        guard let live else { return detection?.language }
        guard let detection, detection.confidence >= overruleConfidence else { return live }
        return detection.language
    }

    // MARK: - Take

    private func recognizeNewAudio() {
        guard streaming, failure == nil else { return }
        let new = inbox.takeAll()
        guard !new.isEmpty else { return }
        take += new
        do {
            try chooseLanguage()
            guard let session else { return }
            let events = try session.push(Array(take[pushed...]))
            pushed = take.count
            let before = transcript
            transcript.apply(events)
            if transcript != before { onText?(transcript.live) }
        } catch {
            fail(error)
        }
    }

    private func chooseLanguage() throws {
        guard take.count >= Self.detectionSamples else { return }
        if let settledAt, take.count > settledAt { return }
        let models = try models()
        guard let detection = models.detectLanguage(take) else { return }
        if settledAt == nil { settledAt = take.count + Self.settleSamples }
        guard detection.language != session?.language else { return }
        session = try TinyAsrSession(models: models, language: detection.language)
        transcript = TinyAsrTranscript()
        pushed = 0
    }

    /// Detection can miss on a word or two, and the wrong language gives no text at all:
    /// then the other one is tried.
    private func recognize(_ samples: [Float], language: String) throws -> String {
        let models = try models()
        for candidate in [language] + TinyAsrModels.languages.filter({ $0 != language }) {
            let text = try models.recognize(samples, language: candidate)
            if !text.isEmpty { return TinyAsrTranscript.closed(text) }
        }
        return ""
    }

    private func models() throws -> TinyAsrModels {
        if let loaded { return loaded }
        let models = try TinyAsrModels(
            recognizer: files.recognizer, vad: files.vad, detector: files.detector)
        loaded = models
        return models
    }

    private func fail(_ error: Error) {
        logger.error("stream failed: \(error.localizedDescription, privacy: .public)")
        failure = error
    }

    private func resetTake() {
        take = []
        pushed = 0
        session = nil
        settledAt = nil
        transcript = TinyAsrTranscript()
        failure = nil
        onText = nil
    }
}
