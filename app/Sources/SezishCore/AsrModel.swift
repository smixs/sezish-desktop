import Foundation

/// The on-device recognition models the user can pick between. Each one is a
/// self-contained set of files, described by `runtime`.
public enum AsrModel: String, Sendable, CaseIterable {
    /// Russian, Uzbek, Kazakh, Kyrgyz. Character-level output, no punctuation.
    /// The model every install already has, hence the default.
    case multilingual = "multilingual"
    /// Russian and English with punctuation, casing and normalized numbers.
    case ruEnPunctuated = "ru-en-punctuated"
    /// Russian and English on the light streaming engine (TinyASR, GPL).
    case tinyRuEn = "tinyasr-ru-en"

    public static let `default`: AsrModel = .multilingual

    /// Which engine runs the model, and which of its files is what.
    public enum Runtime: Sendable, Equatable {
        case ctc(weights: ModelFile, vocab: ModelFile)
        case tinyAsr(recognizer: ModelFile, vad: ModelFile, detector: ModelFile)
    }

    public var runtime: Runtime {
        switch self {
        case .multilingual:
            .ctc(weights: ModelStore.gigaamFiles[0], vocab: ModelStore.gigaamFiles[1])
        case .ruEnPunctuated:
            .ctc(weights: ModelFile(name: "v3_e2e_ctc.int8.onnx", size: 224_893_347),
                 vocab: ModelFile(name: "v3_e2e_ctc_vocab.txt", size: 2_007))
        case .tinyRuEn:
            .tinyAsr(recognizer: ModelFile(name: "tinyasr-en-ru-uk.tzf", size: 38_257_705),
                     vad: ModelFile(name: "tinyasr-vad.onnx", size: 2_204_103),
                     detector: ModelFile(name: "tinyasr-lid.bin", size: 4_443_098))
        }
    }

    public var files: [ModelFile] {
        // The multilingual set also downloads a config.json the app never reads.
        if self == .multilingual { return ModelStore.gigaamFiles }
        switch runtime {
        case .ctc(let weights, let vocab): return [weights, vocab]
        case .tinyAsr(let recognizer, let vad, let detector): return [recognizer, vad, detector]
        }
    }

    /// Where the files are fetched from; the file name is appended.
    public var remoteBase: URL {
        switch self {
        case .multilingual: return ModelStore.defaultRemoteBase
        case .ruEnPunctuated, .tinyRuEn: return URL(string: "https://dl.sezi.sh/models/")!
        }
    }

    /// Total bytes the user downloads for this model.
    public var downloadBytes: Int {
        files.reduce(0) { $0 + $1.size }
    }
}
