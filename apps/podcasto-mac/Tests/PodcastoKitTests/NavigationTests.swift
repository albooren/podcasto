@testable import PodcastoKit
import XCTest

@MainActor
final class NavigationTests: XCTestCase {
    func testStartsOnStudio() {
        XCTAssertEqual(NavigationModel().page, .studio)
    }

    func testLinkOpensJoinPage() {
        let nav = NavigationModel()
        let join = JoinModel(sessionsRoot: URL(fileURLWithPath: "/tmp"))
        nav.openJoin(link: "podcasto://join?r=1", join: join)
        XCTAssertEqual(nav.page, .join)
        XCTAssertEqual(join.link, "podcasto://join?r=1")
    }

    func testLinkDoesNotReplaceARunningGuestSession() {
        let nav = NavigationModel()
        nav.openJoin(link: "podcasto://join?r=2", phase: .inCall) { _ in XCTFail("must not set the link") }
        XCTAssertEqual(nav.page, .join)
    }

    func testPageTitles() {
        XCTAssertEqual(SidebarPage.allCases.map(\.title), ["Stüdyo", "Konuk davet et", "Davete katıl", "Kayıtlar"])
    }
}

@MainActor
final class RecordingsModelTests: XCTestCase {
    func info(_ name: String, _ state: SessionState, at ms: UInt64, frames: UInt64 = 48_000 * 61) -> SessionInfo {
        SessionInfo(dir: "/r/\(name)", title: name, state: state, framesWritten: frames, startedAtUnixMs: ms)
    }

    func testRowsNewestFirstWithStatus() {
        let engine = FakeEngine()
        engine.sessions = [info("eski", .finished, at: 1), info("yeni", .finished, at: 3),
                           info("bozuk", .failed, at: 2), info("yarım", .recording, at: 0)]
        let model = RecordingsModel(engine: engine, isMerged: { $0.lastPathComponent == "yeni" })
        model.refresh(root: URL(fileURLWithPath: "/r"), recording: [])
        XCTAssertEqual(model.rows.map(\.info.title), ["yeni", "bozuk", "eski", "yarım"])
        XCTAssertEqual(model.rows.map(\.status), [.merged, .failed, .finished, .interrupted])
        XCTAssertEqual(model.rows.first?.duration, "00:01:01")
        XCTAssertEqual(model.rows.map(\.status.title),
                       ["Birleştirildi", "Kayıt başarısız", "Kayıt tamam", "Yarım kaldı"])
    }

    func testCurrentTakeIsNotInterrupted() {
        let engine = FakeEngine()
        engine.sessions = [info("şimdi", .recording, at: 5), info("yarım", .recording, at: 1)]
        let model = RecordingsModel(engine: engine, isMerged: { _ in false })
        model.refresh(root: URL(fileURLWithPath: "/r"), recording: [URL(fileURLWithPath: "/r/şimdi")])
        XCTAssertEqual(model.rows.map(\.status), [.recordingNow, .interrupted])
        XCTAssertEqual(model.rows.first?.status.title, "Kaydediliyor")
        XCTAssertEqual(model.attentionCount, 1)
    }

    func testGuestTakeInCallIsNotInterrupted() {
        let engine = FakeEngine()
        engine.sessions = [info("host", .recording, at: 5), info("Bölüm (konuk)", .recording, at: 4),
                           info("yarım", .recording, at: 1)]
        let model = RecordingsModel(engine: engine, isMerged: { _ in false })
        model.refresh(root: URL(fileURLWithPath: "/r"),
                      recording: [URL(fileURLWithPath: "/r/host"), URL(fileURLWithPath: "/r/Bölüm (konuk)/")])
        XCTAssertEqual(model.rows.map(\.status), [.recordingNow, .recordingNow, .interrupted])
        XCTAssertEqual(model.attentionCount, 1)
    }

    func testAttentionCountsInterrupted() {
        let engine = FakeEngine()
        engine.sessions = [info("a", .recording, at: 1), info("b", .recording, at: 2), info("c", .finished, at: 3)]
        let model = RecordingsModel(engine: engine, isMerged: { _ in false })
        model.refresh(root: URL(fileURLWithPath: "/r"), recording: [])
        XCTAssertEqual(model.attentionCount, 2)
    }

    func testScanFailureIsShown() {
        let engine = FakeEngine()
        engine.scanError = "izin yok"
        let model = RecordingsModel(engine: engine, isMerged: { _ in false })
        model.refresh(root: URL(fileURLWithPath: "/r"), recording: [])
        XCTAssertEqual(model.errorMessage, "izin yok")
        XCTAssertEqual(model.rows, [])
    }
}
