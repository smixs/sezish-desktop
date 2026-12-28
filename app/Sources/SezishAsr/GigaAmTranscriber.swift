import Foundation
import os
import SezishCore
import OnnxRuntimeBindings

// SwiftPM's generated Bundle.module only checks the .app root and the dev .build
// path, but the app bundle ships resource bundles in Contents/Resources — look
// there first or resource lookup traps on any machine but the dev's.
//
// Files sit in a `Bundled` subdirectory, not `Resources`: a resource bundle with a
// top-level `Resources/` folder reads to iOS `codesign` as an old-style macOS bundle
// and fails to sign ("bundle format unrecognized"), which breaks the whole app build.
private let moduleResources: Bundle =
    Bundle.main.resourceURL.flatMap { Bundle(url: $0.appendingPathComponent("sezish_SezishAsr.bundle")) }
    ?? .module

public enum SezishAsrError: Error {
    case resourceMissing(String)
    case badVocabLine(String)
    case unexpectedOutput(String)
}

/// Native GigaAM multilingual CTC transcriber.
///
/// Runs a two-stage ONNX pipeline: a bundled preprocessor (waveform → log-mel features)
/// feeds the main CTC acoustic model (features → per-frame log-probabilities), whose output
/// is greedily CTC-decoded to text.
///
/// The acoustic model is large and injected by URL (never downloaded here). ORT sessions are
/// created lazily on the first `transcribe`/`warmup`. Being an `actor`, only one inference
/// runs at a time and the non-`Sendable` ORT objects stay confined to this instance.
///
/// Audio longer than `AudioChunker.defaultLimit` is cut and run piece by piece: the export's
/// attention mask is fixed at 200 s and one tensor with more than that in it throws.
///
/// Dictation drives it as a `StreamingTranscriber`: every chunk is transcribed while the user
/// is still speaking, so releasing the key costs the tail alone instead of the whole take.
public actor GigaAmTranscriber: StreamingTranscriber {
    private let modelURL: URL
    private let vocab: Vocab

    private var model: CtcModel?

    /// Filled from the realtime audio thread by `feed`, emptied on the actor.
    private nonisolated let inbox = SampleBuffer()
    /// Samples taken off the inbox that are not yet a whole chunk.
    private var cutter = StreamCutter()
    private var streamParts: [String] = []
    /// The first chunk that failed. It fails the whole take: half a transcript silently
    /// missing its middle is worse than none, and the coordinator keeps the audio and the
    /// reason so the user can run it again.
    private var streamFailure: Error?
    private var streaming = false
    /// The chunk being spoken, read while it is spoken.
    private var reading: GrowingReading
    /// What the HUD showed last, to tell settled words from new ones.
    private var shown = ""
    private var onText: (@Sendable (LiveText) -> Void)?

    /// The local engine failed silently until this existed: `.notice` and `.error` survive on
    /// disk, so `log show --predicate 'subsystem == "com.smixs.sezish"'` can say what happened.
    private nonisolated let logger = Logger(subsystem: "com.smixs.sezish", category: "asr.local")

    /// - Parameter modelURL: path to the main `multilingual_ctc*.onnx` acoustic model.
    /// Model weights plus the token table they were trained with.
    public init(modelURL: URL, vocab: Vocab) {
        self.modelURL = modelURL
        self.vocab = vocab
        reading = GrowingReading(vocab: vocab)
    }

    /// Weights with the token table shipped in the module bundle.
    public init(modelURL: URL) throws {
        self.init(modelURL: modelURL, vocab: try Vocab.bundled())
    }

    /// Runs a short buffer of silence to pay session-init/JIT costs up front.
    public func warmup() async throws {
        _ = try await transcribe([Float](repeating: 0, count: 8_000)) // 0.5 s @ 16 kHz
    }

    public func transcribe(_ samples16k: [Float]) async throws -> String {
        guard !samples16k.isEmpty else { return "" }
        let chunks = AudioChunker.split(samples16k)
        logger.notice("transcribe \(samples16k.count / 16_000) s in \(chunks.count) chunk(s)")

        var parts: [String] = []
        for (index, chunk) in chunks.enumerated() {
            let text: String
            do {
                text = try run(Array(samples16k[chunk]))
            } catch {
                // ORT's message is the whole diagnosis ("Attempting to broadcast an axis..."),
                // and it never reaches the user: the coordinator stores `unknown` for it.
                logger.error(
                    "chunk \(index + 1)/\(chunks.count) failed: \(error.localizedDescription, privacy: .public)")
                throw error
            }
            if !text.isEmpty { parts.append(text) }
        }
        return parts.joined(separator: " ")
    }

    // MARK: - StreamingTranscriber

    /// Clean slate plus the ONNX session, so the first chunk of the take does not pay for it.
    ///
    /// The inbox is deliberately left alone: `begin()` starts the mic and this in parallel, so
    /// the first tap can land before the take is marked open, and those samples are the
    /// beginning of the speech. Whatever the previous take left was taken by its own
    /// `finishStream` or dropped by its `cancelStream`.
    public func startStream() async { await startStream(onText: nil) }

    public func startStream(onText: @escaping @Sendable (LiveText) -> Void) async {
        await startStream(onText: Optional(onText))
    }

    private func startStream(onText: (@Sendable (LiveText) -> Void)?) async {
        resetTake()
        self.onText = onText
        streaming = true
        try? await warmup()
    }

    /// Realtime audio thread. Appending under the lock is all that happens here; the
    /// transcription is picked up on the actor by the task this hands off to.
    public nonisolated func feed(_ samples16k: [Float]) {
        guard !samples16k.isEmpty else { return }
        inbox.append(samples16k)
        Task { await self.transcribeReadyChunks() }
    }

    public func finishStream() async throws -> String {
        // Drains queued by `feed` may still be waiting for the actor. Everything they would
        // have taken is taken here, and they find the take closed and do nothing.
        streaming = false
        let last = inbox.takeAll()
        cutter.append(last)
        reading.hear(last)
        defer { resetTake() }

        if let streamFailure { throw streamFailure }
        if cutter.pending.count > AudioChunker.defaultLimit {
            // The drains never got the actor. `transcribe` cuts the same way they would have.
            let tail = try await transcribe(cutter.takeRest())
            return join(streamParts + [tail])
        }
        guard !cutter.pending.isEmpty else { return join(streamParts) }
        let clock = ContinuousClock()
        let start = clock.now
        let unread = cutter.pending.count - reading.latest.count
        let path = try reading.finish(cutter.pending) { try bestPath($0) }
        let spoken = cutter.pending.count / 16
        let took = Int((clock.now - start) / .milliseconds(1))
        logger.notice("released \(spoken) ms, unread \(unread / 16) ms, took \(took) ms")
        return join(streamParts + [text(of: path)])
    }

    private func join(_ parts: [String]) -> String {
        parts.filter { !$0.isEmpty }.joined(separator: " ")
    }

    public func cancelStream() async {
        streaming = false
        inbox.reset()
        resetTake()
    }

    /// Transcribes every chunk the stream has completed so far. No `await` inside, so the
    /// actor runs it to the end in one go: however the queued drains are scheduled, each one
    /// takes the oldest samples and appends its text before the next one starts, and the
    /// parts stay in the order they were spoken.
    private func transcribeReadyChunks() {
        guard streaming, streamFailure == nil else { return }
        let new = inbox.takeAll()
        cutter.append(new)
        reading.hear(new)
        while let chunk = cutter.nextChunk() {
            startReading()
            reading.hear(cutter.pending)
            do {
                let text = try run(chunk)
                if !text.isEmpty { streamParts.append(text) }
            } catch {
                logger.error(
                    "stream chunk failed: \(error.localizedDescription, privacy: .public)")
                streamFailure = error
                return
            }
        }
        updateReading()
    }

    /// A failure here is not the take's: the release reads the audio again.
    private func updateReading() {
        guard reading.wantsUpdate(cutter.pending) else { return }
        let clock = ContinuousClock()
        let start = clock.now
        guard (try? reading.update(to: cutter.pending) { try bestPath($0) }) != nil else { return }
        reading.tookSeconds((clock.now - start) / .seconds(1))
        if let onText {
            let current = text(of: reading.latest.path)
            onText(LiveText(committed: join(streamParts), previous: shown, current: current))
            shown = current
        }
    }

    private func startReading() {
        reading = GrowingReading(vocab: vocab)
        shown = ""
    }

    private func resetTake() {
        cutter = StreamCutter()
        streamParts = []
        streamFailure = nil
        startReading()
        onText = nil
    }

    /// One pass through the ONNX pipeline. The caller guarantees the buffer fits the model.
    private func run(_ samples16k: [Float]) throws -> String {
        text(of: try bestPath(samples16k))
    }

    private func text(of path: [Int]) -> String {
        CtcDecoder.decode(path: path, tokens: vocab.tokens, blankId: vocab.blankId)
    }

    private func bestPath(_ samples16k: [Float]) throws -> [Int] {
        try loadedModel().bestPath(samples16k)
    }

    private func loadedModel() throws -> CtcModel {
        if let model { return model }
        let loaded = try CtcModel(modelURL: modelURL)
        model = loaded
        return loaded
    }
}

/// The two ONNX sessions, confined to the transcriber that owns them.
final class CtcModel {
    private let env: ORTEnv
    private let preprocessor: ORTSession
    private let acousticModel: ORTSession

    /// Repacking the int8 weights into the engine's own layout costs ~300 MB for the life
    /// of the session (peak 950 → 650 MB on a 20-minute meeting) and buys no speed here.
    ///
    /// Threads that sleep instead of spinning between steps: 1.3 against 1.8 s for 29 s of
    /// audio on a busy M4, and nothing taken from the other apps.
    static let sessionConfig = [
        "session.disable_prepacking": "1",
        "session.intra_op.allow_spinning": "0",
    ]

    /// The fast cores only: a step waits for its slowest thread.
    private static let threads: Int32 = {
        var count: Int32 = 0
        var size = MemoryLayout<Int32>.size
        guard sysctlbyname("hw.perflevel0.physicalcpu", &count, &size, nil, 0) == 0 else { return 2 }
        return min(max(count, 1), 4)
    }()

    init(modelURL: URL) throws {
        env = try ORTEnv(loggingLevel: .warning)
        let options = try ORTSessionOptions()
        try options.setIntraOpNumThreads(Self.threads)
        for (key, value) in Self.sessionConfig {
            try options.addConfigEntry(withKey: key, value: value)
        }
        let preprocessorURL = try Self.bundledResource("gigaam_v3_conv", "onnx")
        preprocessor = try ORTSession(
            env: env, modelPath: preprocessorURL.path, sessionOptions: options)
        acousticModel = try ORTSession(
            env: env, modelPath: modelURL.path, sessionOptions: options)
    }

    /// The best token of every 40 ms frame. The caller guarantees the buffer fits the model.
    func bestPath(_ samples16k: [Float]) throws -> [Int] {
        let sampleCount = samples16k.count
        let waveforms = try Self.floatTensor(samples16k, shape: [1, sampleCount])
        let waveformLengths = try Self.int64Tensor([Int64(sampleCount)], shape: [1])

        let features = try preprocessor.run(
            withInputs: ["waveforms": waveforms, "waveforms_lens": waveformLengths],
            outputNames: ["features", "features_lens"],
            runOptions: nil
        )
        guard let featureTensor = features["features"],
              let featureLengths = features["features_lens"] else {
            throw SezishAsrError.unexpectedOutput("preprocessor")
        }

        let logits = try acousticModel.run(
            withInputs: ["features": featureTensor, "feature_lengths": featureLengths],
            outputNames: ["log_probs"],
            runOptions: nil
        )
        guard let logProbs = logits["log_probs"] else {
            throw SezishAsrError.unexpectedOutput("log_probs")
        }
        return try Self.frames(from: logProbs).compactMap(CtcDecoder.argmax)
    }

    // MARK: - Tensor helpers

    private static func floatTensor(_ values: [Float], shape: [Int]) throws -> ORTValue {
        let data = values.withUnsafeBytes { NSMutableData(bytes: $0.baseAddress, length: $0.count) }
        return try ORTValue(
            tensorData: data, elementType: .float, shape: shape.map { NSNumber(value: $0) })
    }

    private static func int64Tensor(_ values: [Int64], shape: [Int]) throws -> ORTValue {
        let data = values.withUnsafeBytes { NSMutableData(bytes: $0.baseAddress, length: $0.count) }
        return try ORTValue(
            tensorData: data, elementType: .int64, shape: shape.map { NSNumber(value: $0) })
    }

    /// Reshapes the `[1, T, vocab]` float log-prob tensor into `T` rows.
    private static func frames(from tensor: ORTValue) throws -> [[Float]] {
        let info = try tensor.tensorTypeAndShapeInfo()
        let dims = info.shape.map(\.intValue)
        guard dims.count == 3 else {
            throw SezishAsrError.unexpectedOutput("log_probs shape \(dims)")
        }
        let timeSteps = dims[1]
        let vocabSize = dims[2]

        let data = try tensor.tensorData() as Data
        let flat: [Float] = data.withUnsafeBytes { Array($0.bindMemory(to: Float.self)) }
        guard flat.count >= timeSteps * vocabSize else {
            throw SezishAsrError.unexpectedOutput("log_probs data \(flat.count)")
        }

        var frames: [[Float]] = []
        frames.reserveCapacity(timeSteps)
        for step in 0..<timeSteps {
            let start = step * vocabSize
            frames.append(Array(flat[start..<start + vocabSize]))
        }
        return frames
    }

    private static func bundledResource(_ name: String, _ ext: String) throws -> URL {
        guard let url = moduleResources.url(
            forResource: name, withExtension: ext, subdirectory: "Bundled") else {
            throw SezishAsrError.resourceMissing("\(name).\(ext)")
        }
        return url
    }
}

extension Vocab {
    /// Loads the vocab shipped in the module bundle.
    static func bundled() throws -> Vocab {
        guard let url = moduleResources.url(
            forResource: "multilingual_vocab", withExtension: "txt", subdirectory: "Bundled") else {
            throw SezishAsrError.resourceMissing("multilingual_vocab.txt")
        }
        return try Vocab(contentsOf: url)
    }
}
