import XCTest
@testable import PodcastoKit

/// The recorder's English stop reasons, told to the user in Turkish with the likely cause.
final class RecorderReasonTests: XCTestCase {
    let silence = "no audio signal: every sample has been digital silence; the input may be muted or blocked (check System Settings → Privacy & Security → Microphone)"

    func testClosedLidIsNamedEvenWithPermission() {
        let text = RecorderReason.text(silence, micAccess: true, lidClosed: true)
        XCTAssertTrue(text.contains("kapağı kapalı"), text)
        XCTAssertFalse(text.contains("izin"), text)
    }

    func testMissingPermissionPointsToSettings() {
        let text = RecorderReason.text(silence, micAccess: false, lidClosed: false)
        XCTAssertTrue(text.contains("Gizlilik ve Güvenlik → Mikrofon"), text)
    }

    func testPermissionGrantedDoesNotBlamePermission() {
        let text = RecorderReason.text(silence, micAccess: true, lidClosed: false)
        XCTAssertTrue(text.hasPrefix("Mikrofondan hiç ses gelmedi"), text)
        XCTAssertFalse(text.contains("izin"), text)
    }

    func testOtherReasonsAreKept() {
        XCTAssertEqual(RecorderReason.text("disk full", micAccess: true, lidClosed: true), "disk full")
    }
}
