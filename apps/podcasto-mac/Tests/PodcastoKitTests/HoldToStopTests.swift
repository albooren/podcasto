import XCTest
@testable import PodcastoKit

final class HoldToStopTests: XCTestCase {
    let t0 = Date(timeIntervalSinceReferenceDate: 1000)

    func testShortPressDoesNotStop() {
        var hold = HoldToStop()
        hold.press(at: t0)
        XCTAssertFalse(hold.release(at: t0.addingTimeInterval(0.9)))
    }

    func testOneSecondPressStops() {
        var hold = HoldToStop()
        hold.press(at: t0)
        XCTAssertEqual(hold.progress(at: t0.addingTimeInterval(0.5)), 0.5, accuracy: 0.001)
        XCTAssertTrue(hold.isComplete(at: t0.addingTimeInterval(1.0)))
        XCTAssertTrue(hold.release(at: t0.addingTimeInterval(1.0)))
    }

    func testReleaseWithoutPressAndProgressAfterRelease() {
        var hold = HoldToStop()
        XCTAssertFalse(hold.release(at: t0))
        hold.press(at: t0)
        _ = hold.release(at: t0.addingTimeInterval(0.3))
        XCTAssertEqual(hold.progress(at: t0.addingTimeInterval(2)), 0)
    }
}
