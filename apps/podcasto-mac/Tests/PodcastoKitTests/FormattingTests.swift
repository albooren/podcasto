import XCTest
@testable import PodcastoKit

final class FormattingTests: XCTestCase {
    func testElapsed() {
        XCTAssertEqual(formatElapsed(frames: 0), "00:00:00")
        XCTAssertEqual(formatElapsed(frames: 48_000 * (42 * 60 + 17)), "00:42:17")
        XCTAssertEqual(formatElapsed(frames: 48_000 * (3 * 3600 + 5) + 47_999), "03:00:05")
    }

    func testDuration() {
        XCTAssertEqual(formatDuration(seconds: 3 * 3600 + 10 * 60 + 59), "3 sa 10 dk")
        XCTAssertEqual(formatDuration(seconds: 12 * 60), "12 dk")
        XCTAssertEqual(formatDuration(seconds: 59), "1 dk'dan az")
    }
}
