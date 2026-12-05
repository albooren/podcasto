// swift-tools-version:6.0
import PackageDescription

// The Rust recorder, built by scripts/build-ffi.sh.
let ffiLibDir = Context.packageDirectory + "/../../target/podcasto-ffi"

let package = Package(
    name: "Podcasto",
    platforms: [.macOS(.v14)],
    dependencies: [
        // Automatic updates; scripts/bundle-app.sh embeds Sparkle.framework in Contents/Frameworks.
        .package(url: "https://github.com/sparkle-project/Sparkle", from: "2.9.0"),
    ],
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
            dependencies: ["PodcastoKit", .product(name: "Sparkle", package: "Sparkle")],
            linkerSettings: [
                .unsafeFlags(["-Xlinker", "-rpath", "-Xlinker", "@executable_path/../Frameworks"]),
                .linkedFramework("AppKit"),
                .linkedFramework("SwiftUI"),
            ]
        ),
        .testTarget(name: "PodcastoKitTests", dependencies: ["PodcastoKit"]),
    ]
)
