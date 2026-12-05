// swift-tools-version:6.0
import PackageDescription

// The Rust recorder, built by scripts/build-ffi.sh.
let ffiLibDir = Context.packageDirectory + "/../../target/podcasto-ffi"

let package = Package(
    name: "Podcasto",
    platforms: [.macOS(.v14)],
    targets: [
        .target(
            name: "CPodcasto",
            linkerSettings: [
                .unsafeFlags(["-L", ffiLibDir]),
                .linkedFramework("AVFoundation"),
                .linkedFramework("AudioToolbox"),
                .linkedFramework("CoreAudio"),
                .linkedFramework("CoreFoundation"),
                .linkedFramework("Foundation"),
                .linkedLibrary("iconv"),
                .linkedLibrary("objc"),
            ]
        ),
        .target(name: "PodcastoKit", dependencies: ["CPodcasto"]),
        .executableTarget(
            name: "Podcasto",
            dependencies: ["PodcastoKit"],
            linkerSettings: [.linkedFramework("AppKit"), .linkedFramework("SwiftUI")]
        ),
        .testTarget(name: "PodcastoKitTests", dependencies: ["PodcastoKit"]),
    ]
)
