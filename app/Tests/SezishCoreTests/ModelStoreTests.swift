import Foundation
import Testing
@testable import SezishCore

private func tmpDir() -> URL {
    FileManager.default.temporaryDirectory
        .appendingPathComponent("sezish-store-\(UUID().uuidString)", isDirectory: true)
}

private let fixtureFiles = [
    ModelFile(name: "weights.bin", size: 8),
    ModelFile(name: "vocab.txt", size: 3),
]

@Suite struct ModelStoreTests {
    @Test func emptyDirectoryIsNotComplete() {
        let store = ModelStore(root: tmpDir(), files: fixtureFiles)
        #expect(store.isComplete == false)
        #expect(store.missingFiles == fixtureFiles)
    }

    @Test func fullDirectoryIsComplete() throws {
        let dir = tmpDir()
        defer { try? FileManager.default.removeItem(at: dir) }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        try Data(repeating: 0, count: 8).write(to: dir.appendingPathComponent("weights.bin"))
        try Data(repeating: 0, count: 3).write(to: dir.appendingPathComponent("vocab.txt"))

        let store = ModelStore(root: dir, files: fixtureFiles)
        #expect(store.isComplete == true)
        #expect(store.missingFiles.isEmpty)
    }

    @Test func wrongSizeCountsAsMissing() throws {
        let dir = tmpDir()
        defer { try? FileManager.default.removeItem(at: dir) }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        try Data(repeating: 0, count: 7).write(to: dir.appendingPathComponent("weights.bin")) // 7 != 8
        try Data(repeating: 0, count: 3).write(to: dir.appendingPathComponent("vocab.txt"))

        let store = ModelStore(root: dir, files: fixtureFiles)
        #expect(store.isComplete == false)
        #expect(store.missingFiles == [fixtureFiles[0]])
    }

    @Test func urlsAreDerivedFromNames() {
        let store = ModelStore(root: URL(fileURLWithPath: "/tmp/models"), files: fixtureFiles)
        #expect(store.localURL(for: fixtureFiles[0]).path == "/tmp/models/weights.bin")
        #expect(
            store.remoteURL(for: fixtureFiles[0]).absoluteString ==
            "https://huggingface.co/istupakov/gigaam-multilingual-ctc-onnx/resolve/main/weights.bin"
        )
    }

    @Test func eachModelHasItsOwnFilesAndSource() {
        let root = URL(fileURLWithPath: "/tmp/models")
        let multilingual = ModelStore(model: .multilingual, root: root)
        let punctuated = ModelStore(model: .ruEnPunctuated, root: root)

        #expect(multilingual.files == ModelStore.gigaamFiles)
        #expect(multilingual.remoteBase == ModelStore.defaultRemoteBase)
        #expect(punctuated.remoteBase.absoluteString == "https://dl.sezi.sh/models/")
        #expect(Set(multilingual.files.map(\.name)).isDisjoint(with: punctuated.files.map(\.name)))

        // One shared directory: deleting a model must not take another one's files.
        let names = AsrModel.allCases.flatMap { $0.files.map(\.name) }
        #expect(Set(names).count == names.count)
        for model in AsrModel.allCases {
            switch model.runtime {
            case .ctc(let weights, let vocab):
                #expect(model.files.contains(weights) && model.files.contains(vocab))
            case .tinyAsr(let recognizer, let vad, let detector):
                #expect(model.files == [recognizer, vad, detector])
            }
            #expect(model.downloadBytes == model.files.reduce(0) { $0 + $1.size })
        }
    }

    @Test func removeDeletesFilesAndPartsAndIsIdempotent() throws {
        let dir = tmpDir()
        defer { try? FileManager.default.removeItem(at: dir) }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        try Data(repeating: 0, count: 8).write(to: dir.appendingPathComponent("weights.bin"))
        try Data(repeating: 0, count: 2).write(to: dir.appendingPathComponent("vocab.txt.part"))
        try Data(repeating: 0, count: 1).write(to: dir.appendingPathComponent("other.bin"))

        let store = ModelStore(root: dir, files: fixtureFiles)
        try store.remove()
        try store.remove()

        let left = try FileManager.default.contentsOfDirectory(atPath: dir.path)
        #expect(left == ["other.bin"])
        #expect(store.missingFiles == fixtureFiles)
    }

    // MARK: - The multilingual bundle needs only what the engine reads

    @Test func multilingualNeedsExactlyItsWeightsAndVocab() {
        #expect(AsrModel.multilingual.files == [
            ModelFile(name: "multilingual_ctc.int8.onnx", size: 224_762_204),
            ModelFile(name: "multilingual_vocab.txt", size: 393),
        ])
        #expect(ModelStore.gigaamFiles == AsrModel.multilingual.files)
    }

    /// `nil` — never downloaded, 152 — an old install, 186 — what the host serves today.
    @Test(arguments: [nil, 152, 186] as [Int?])
    func multilingualIsCompleteWhateverTheConfigIs(configSize: Int?) throws {
        let (store, dir) = try multilingualFixture(configSize: configSize)
        defer { try? FileManager.default.removeItem(at: dir) }

        #expect(store.isComplete)
        #expect(store.missingFiles.isEmpty)
        // Checking an install never touches the file an older version left behind.
        let config = dir.appendingPathComponent("config.json")
        #expect((try? Data(contentsOf: config))?.count == configSize)
    }

    @Test(arguments: ["multilingual_ctc.int8.onnx", "multilingual_vocab.txt"])
    func multilingualStillRejectsATruncatedOrAbsentNeededFile(name: String) throws {
        let (store, dir) = try multilingualFixture(configSize: 152)
        defer { try? FileManager.default.removeItem(at: dir) }
        let needed = try #require(store.files.first { $0.name == name })

        try Data(repeating: 0, count: needed.size - 1).write(to: store.localURL(for: needed))
        #expect(store.missingFiles == [needed])

        try FileManager.default.removeItem(at: store.localURL(for: needed))
        #expect(store.missingFiles == [needed])
    }

    @Test func removingTheMultilingualModelDeletesItsNeededFiles() throws {
        let (store, dir) = try multilingualFixture(configSize: 152)
        defer { try? FileManager.default.removeItem(at: dir) }

        try store.remove()

        #expect(!store.isComplete)
        let left = try FileManager.default.contentsOfDirectory(atPath: dir.path)
        #expect(left == ["config.json"])
    }
}

/// The real multilingual manifest with the weights shrunk to 8 bytes, fully on disk.
private func multilingualFixture(configSize: Int?) throws -> (store: ModelStore, directory: URL) {
    let dir = tmpDir()
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    let files = AsrModel.multilingual.files.map {
        $0.name.hasSuffix(".onnx") ? ModelFile(name: $0.name, size: 8) : $0
    }
    for file in files where file.name != "config.json" {
        try Data(repeating: 0, count: file.size).write(to: dir.appendingPathComponent(file.name))
    }
    if let configSize {
        try Data(repeating: 0, count: configSize).write(to: dir.appendingPathComponent("config.json"))
    }
    return (ModelStore(root: dir, files: files), dir)
}
