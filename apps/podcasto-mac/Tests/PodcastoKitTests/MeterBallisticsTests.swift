import XCTest
@testable import PodcastoKit

final class MeterBallisticsTests: XCTestCase {
    func testHalfScalePeakIsMinusSixDecibels() {
        var meter = MeterBallistics()
        let r = meter.update(peak: 0.5, dt: 0.05)
        XCTAssertEqual(r.level, -6.02, accuracy: 0.01)
        XCTAssertEqual(r.hold, -6.02, accuracy: 0.01)
        XCTAssertFalse(r.clipped)
    }

    func testSilenceIsTheFloor() {
        var meter = MeterBallistics()
        XCTAssertEqual(meter.update(peak: 0, dt: 0.05).level, MeterBallistics.floor)
        XCTAssertEqual(meter.update(peak: .nan, dt: 0.05).level, MeterBallistics.floor)
    }

    func testLevelFallsTwentyDecibelsPerSecond() {
        var meter = MeterBallistics()
        _ = meter.update(peak: 0.5, dt: 0.05)
        var r = meter.update(peak: 0, dt: 0.5)
        r = meter.update(peak: 0, dt: 0.5)
        XCTAssertEqual(r.level, -26.02, accuracy: 0.05)
    }

    func testHoldStaysOnePointFiveSecondsThenFollowsLevel() {
        var meter = MeterBallistics()
        _ = meter.update(peak: 0.5, dt: 0.05)
        XCTAssertEqual(meter.update(peak: 0, dt: 1.4).hold, -6.02, accuracy: 0.01)
        let after = meter.update(peak: 0, dt: 0.2)
        XCTAssertLessThan(after.hold, -6.5)
        XCTAssertEqual(after.hold, after.level, accuracy: 0.001)
    }

    func testClipLatchesForTwoSeconds() {
        var meter = MeterBallistics()
        XCTAssertTrue(meter.update(peak: 1.0, dt: 0.05).clipped)
        XCTAssertTrue(meter.update(peak: 0.1, dt: 1.9).clipped)
        XCTAssertFalse(meter.update(peak: 0.1, dt: 0.2).clipped)
    }
}
