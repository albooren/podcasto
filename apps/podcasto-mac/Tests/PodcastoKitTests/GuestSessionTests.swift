import XCTest
@testable import PodcastoKit

/// A guest in a session records for the host; this Mac must not start its own take.
@MainActor
final class GuestSessionTests: XCTestCase {
    func testGuestSessionBlocksStart() {
        let engine = FakeEngine()
        let model = StudioModel(engine: engine, defaults: UserDefaults(suiteName: "guest-\(UUID())")!, synthetic: 2)
        model.sessionsRoot = FileManager.default.temporaryDirectory.appendingPathComponent("guest-\(UUID())")
        model.guestSessionActive = true
        model.start(now: Date())
        XCTAssertNil(engine.lastConfig)
        XCTAssertFalse(model.isRecording)
        model.guestSessionActive = false
        model.start(now: Date())
        XCTAssertNotNil(engine.lastConfig, "the block ends with the session")
        try? FileManager.default.removeItem(at: model.sessionsRoot)
    }
}
