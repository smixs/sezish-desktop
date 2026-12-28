import CTinyAsr
import Foundation

public struct TinyAsrError: LocalizedError {
    public let message: String
    public var errorDescription: String? { "TinyASR: " + message }
}

/// Runs a C call that reports its failure into a caller's buffer.
private func withErrorBuffer(
    _ call: (UnsafeMutablePointer<CChar>, Int) -> OpaquePointer?
) throws -> OpaquePointer {
    var buffer = [CChar](repeating: 0, count: 512)
    let result = buffer.withUnsafeMutableBufferPointer { call($0.baseAddress!, $0.count) }
    if let result { return result }
    let bytes = buffer.prefix { $0 != 0 }.map(UInt8.init(bitPattern:))
    throw TinyAsrError(message: String(decoding: bytes, as: UTF8.self))
}

/// The loaded recognizer and language detector. Immutable after loading; the library
/// allows sharing it between sessions.
final class TinyAsrModels: @unchecked Sendable {
    fileprivate let recognizer: OpaquePointer
    private let detector: OpaquePointer

    /// Recognition languages offered by the app. The pack also knows Ukrainian, but short
    /// Russian phrases are too easily taken for it.
    static let languages = ["ru", "en"]

    init(recognizer: URL, vad: URL, detector: URL) throws {
        let vadBytes = [UInt8](try Data(contentsOf: vad))
        let detectorBytes = [UInt8](try Data(contentsOf: detector))
        guard let lid = tinylid_load(detectorBytes, detectorBytes.count) else {
            throw TinyAsrError(message: "language model is damaged")
        }
        do {
            guard tinylid_set_vad(lid, vadBytes, vadBytes.count) == 0 else {
                throw TinyAsrError(message: "speech detector is damaged")
            }
            self.recognizer = try withErrorBuffer {
                tinyasr_load_file(recognizer.path, vad.path, $0, $1)
            }
        } catch {
            tinylid_free(lid)
            throw error
        }
        self.detector = lid
        tinyasr_set_threads(self.recognizer, Self.performanceCores)
    }

    deinit {
        tinyasr_free(recognizer)
        tinylid_free(detector)
    }

    /// More threads than the fast cores only wait for the slow ones.
    private static var performanceCores: UInt32 {
        var count: Int32 = 0
        var size = MemoryLayout<Int32>.size
        guard sysctlbyname("hw.perflevel0.physicalcpu", &count, &size, nil, 0) == 0 else { return 1 }
        return UInt32(min(max(count, 1), 4))
    }

    struct Detection: Equatable {
        let language: String
        let confidence: Float
    }

    /// Which offered language is spoken; nil when there is no speech.
    func detectLanguage(_ samples: [Float]) -> Detection? {
        var code = [CChar](repeating: 0, count: 32)
        var confidence: Float = 0
        let found = tinylid_detect(
            detector, samples, samples.count, Self.languages.joined(separator: ","),
            &code, code.count, &confidence)
        guard found == 1 else { return nil }
        let bytes = code.prefix { $0 != 0 }.map(UInt8.init(bitPattern:))
        return Detection(language: String(decoding: bytes, as: UTF8.self), confidence: confidence)
    }

    /// The full-context pass over finished audio.
    func recognize(_ samples: [Float], language: String) throws -> String {
        let file = try withErrorBuffer { tinyasr_file_new(recognizer, language, 0, $0, $1) }
        defer { tinyasr_file_free(file) }
        tinyasr_file_push(file, samples, samples.count)
        tinyasr_file_finish(file)
        var text = ""
        while let piece = tinyasr_file_next(file) {
            TinyAsrWord.append(try TinyAsrWord.list(json: String(cString: piece)), to: &text)
        }
        return text
    }
}

/// One live recognition in one language.
final class TinyAsrSession {
    let language: String
    private let models: TinyAsrModels // the session borrows the C models
    private let handle: OpaquePointer

    init(models: TinyAsrModels, language: String) throws {
        self.models = models
        self.language = language
        handle = try withErrorBuffer {
            tinyasr_session_new(models.recognizer, language, nil, 0, 0, $0, $1)
        }
    }

    deinit { tinyasr_session_free(handle) }

    func push(_ samples: [Float]) throws -> [TinyAsrEvent] {
        guard let json = tinyasr_session_push(handle, samples, samples.count) else { return [] }
        return try TinyAsrEvent.list(json: String(cString: json))
    }

    func finish() throws -> [TinyAsrEvent] {
        guard let json = tinyasr_session_finish(handle) else { return [] }
        return try TinyAsrEvent.list(json: String(cString: json))
    }
}
