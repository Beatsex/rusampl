// swift-tools-version: 6.0
// Die Swift-Oberfläche (ADR 0004). Gebaut wird mit macos/build.sh, das zuerst den Rust-Kern (crates/ffi)
// baut und dessen Swift-Anbindung nach Sources/ legt.
import Foundation
import PackageDescription

let repoRoot = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent().path

var targets: [Target] = [
    // Der C-Header, den UniFFI für den Rust-Kern erzeugt.
    .target(name: "rusampl_ffiFFI"),
    // Anbindung und App-Zustand, ohne SwiftUI: baut und testet auch unter Linux.
    .target(
        name: "RusamplCore",
        dependencies: ["rusampl_ffiFFI"],
        linkerSettings: [
            // Die statische Bibliothek mit vollem Pfad, damit nie die dylib daneben gewählt wird.
            .unsafeFlags(["\(repoRoot)/target/mac/release/librusampl_ffi.a"]),
            .linkedFramework("CoreAudio", .when(platforms: [.macOS])),
            .linkedFramework("AudioToolbox", .when(platforms: [.macOS])),
            .linkedFramework("AudioUnit", .when(platforms: [.macOS])),
            .linkedFramework("CoreFoundation", .when(platforms: [.macOS])),
            .linkedFramework("CoreServices", .when(platforms: [.macOS])),
            .linkedLibrary("iconv", .when(platforms: [.macOS])),
            .linkedLibrary("asound", .when(platforms: [.linux])),
            .linkedLibrary("m", .when(platforms: [.linux])),
            // Signalsmith Stretch (Vorhören in Tempo und Tonart) ist C++.
            .linkedLibrary("c++", .when(platforms: [.macOS])),
            .linkedLibrary("stdc++", .when(platforms: [.linux])),
        ]
    ),
    .testTarget(name: "RusamplCoreTests", dependencies: ["RusamplCore"]),
]
#if os(macOS)
targets.append(.executableTarget(name: "Rusampl", dependencies: ["RusamplCore"]))
#endif

let package = Package(name: "Rusampl", platforms: [.macOS("26.0")], targets: targets, swiftLanguageModes: [.v5])
