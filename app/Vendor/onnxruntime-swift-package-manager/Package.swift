// swift-tools-version: 5.9
//
// Microsoft's onnxruntime-swift-package-manager 1.24.2, commit
// b7fb7f7dea8a2469e6335d95a61b8f36d0dc83b2, vendored: the upstream repository and the
// binary archive on download.onnxruntime.ai are both gone (seen 2026-12-28). Sources are
// unmodified; the extensions product, the tests and the docs are left out.
//
// The archive comes from a mirror. Its checksum is the one upstream published in that
// commit, and SwiftPM refuses any other file.

import PackageDescription

let package = Package(
    name: "onnxruntime",
    platforms: [.iOS(.v15), .macOS(.v14)],
    products: [
        .library(name: "onnxruntime", type: .static, targets: ["OnnxRuntimeBindings"]),
    ],
    targets: [
        .target(
            name: "OnnxRuntimeBindings",
            dependencies: ["onnxruntime"],
            path: "objectivec",
            exclude: [
                "ReadMe.md", "format_objc.sh",
                "ort_checkpoint.mm", "ort_checkpoint_internal.h",
                "ort_training_session_internal.h", "ort_training_session.mm",
                "include/ort_checkpoint.h", "include/ort_training_session.h",
                "include/onnxruntime_training.h",
            ],
            cxxSettings: [.define("SPM_BUILD")]
        ),
        .binaryTarget(
            name: "onnxruntime",
            url: "https://github.com/mobilyze-llc/onnxruntime-swift-package-manager/releases/download/mirror-1.24.2/pod-archive-onnxruntime-c-1.24.2.zip",
            checksum: "f7100a992d2a8135168c8afd831e6a58b465349101982aa58b3e11d36e600b54"
        ),
    ],
    cxxLanguageStandard: .cxx17
)
