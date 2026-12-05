import XCTest
@testable import PodcastoKit

/// Runs the real Rust library with a synthetic source.
final class EngineIntegrationTests: XCTestCase {
    func testSyntheticRecordingThroughFFI() throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent("podcasto-it-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: root) }
        let engine = FFIEngine()
        let dir = try engine.sessionDir(root: root, title: "Deneme: 1")
        XCTAssertTrue(dir.lastPathComponent.hasSuffix(" Deneme- 1"), dir.path)
        let (info, session) = try engine.start(StartConfig(outDir: dir.path, title: "Deneme", synthetic: 1))
        XCTAssertEqual(info.channels, 1)
        Thread.sleep(forTimeInterval: 0.3)
        let status = try session.status()
        XCTAssertTrue(status.running)
        XCTAssertEqual(status.levels.count, 1)
        XCTAssertNotNil(status.diskSecondsLeft)
        XCTAssertEqual(try session.addMarker("Güzel an").index, 0)
        let summary = try session.stop()
        XCTAssertEqual(summary.state, .finished)
        XCTAssertThrowsError(try session.status()) { XCTAssertEqual($0 as? EngineError, .stopped) }
        XCTAssertTrue(FileManager.default.fileExists(atPath: dir.appendingPathComponent("track-01-ch1.wav").path))
        let sessions = try engine.scanSessions(root: root)
        XCTAssertEqual(sessions.first?.title, "Deneme")
        XCTAssertEqual(try engine.repair(dir: dir).failures, 0)
    }

    func testStartErrorIsThrown() {
        XCTAssertThrowsError(try FFIEngine().start(StartConfig(outDir: "/tmp/x", synthetic: 0))) {
            guard case EngineError.engine(let message) = $0 else { return XCTFail("\($0)") }
            XCTAssertTrue(message.contains("at least 1"), message)
        }
    }
}

final class HeaderSyncTests: XCTestCase {
    func testCheckedInHeaderMatchesCrateHeader() throws {
        let here = URL(fileURLWithPath: #filePath)
        let pkg = here.deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        let copy = try String(contentsOf: pkg.appendingPathComponent("Sources/CPodcasto/include/podcasto.h"), encoding: .utf8)
        let source = try String(contentsOf: pkg.appendingPathComponent("../../crates/podcasto-ffi/include/podcasto.h"), encoding: .utf8)
        XCTAssertEqual(copy, source, "run: cp crates/podcasto-ffi/include/podcasto.h apps/podcasto-mac/Sources/CPodcasto/include/")
    }
}
