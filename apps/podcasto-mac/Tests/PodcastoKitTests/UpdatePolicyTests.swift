@testable import PodcastoKit
import XCTest

final class UpdatePolicyTests: XCTestCase {
    func testIdleAppMayUpdate() {
        XCTAssertNil(UpdatePolicy.blocker(UpdatePolicy.Activity()))
    }

    func testRecordingCallsAndMergesHoldUpdates() {
        XCTAssertEqual(UpdatePolicy.blocker(.init(recording: true)),
                       "Kayıt sürerken güncelleme denetlenmez; kayıt bitince denenir.")
        XCTAssertEqual(UpdatePolicy.blocker(.init(guestSession: true)),
                       "Görüşme sürerken güncelleme denetlenmez; görüşme bitince denenir.")
        XCTAssertEqual(UpdatePolicy.blocker(.init(roomOpen: true)),
                       "Oda açıkken güncelleme denetlenmez; oda kapanınca denenir.")
        XCTAssertEqual(UpdatePolicy.blocker(.init(transfersPending: true)),
                       "Konuk dosyaları aktarılırken güncelleme denetlenmez; aktarım bitince denenir.")
        XCTAssertEqual(UpdatePolicy.blocker(.init(merging: true)),
                       "Birleştirme sürerken güncelleme denetlenmez; bitince denenir.")
    }

    func testRecordingIsNamedFirst() {
        XCTAssertEqual(UpdatePolicy.blocker(.init(recording: true, roomOpen: true, merging: true)),
                       "Kayıt sürerken güncelleme denetlenmez; kayıt bitince denenir.")
    }

    func testGuestSessionCountsFromConnectingUntilTheEnd() {
        XCTAssertFalse(UpdatePolicy.isGuestSession(.greenRoom))
        XCTAssertTrue(UpdatePolicy.isGuestSession(.connecting))
        XCTAssertTrue(UpdatePolicy.isGuestSession(.waiting))
        XCTAssertTrue(UpdatePolicy.isGuestSession(.inCall))
        XCTAssertFalse(UpdatePolicy.isGuestSession(.ended("bitti")))
    }
}
