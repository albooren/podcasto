import XCTest
@testable import PodcastoKit

@MainActor
final class JoinModelTests: XCTestCase {
    var factory: FakeRoomFactory!
    var audio: FakeLiveAudio!
    var model: JoinModel!
    let link = "podcasto://join?a=192.168.1.5:4000&r=r1"

    override func setUp() async throws {
        factory = FakeRoomFactory()
        audio = FakeLiveAudio()
        model = JoinModel(factory: factory, makeAudio: { [audio] _ in audio! }, sessionsRoot: URL(fileURLWithPath: "/tmp/p"))
    }

    func ready() {
        model.link = link
        model.name = "Deniz"
        model.consent = true
    }

    func testBadLinkShowsError() {
        model.link = "https://example.com"
        XCTAssertNil(model.invite)
        XCTAssertEqual(model.linkError, "bu bir Podcasto davet bağlantısı değil")
        model.link = link
        XCTAssertEqual(model.invite?.title, "Bölüm 9")
        XCTAssertNil(model.linkError)
    }

    func testConsentAndNameRequiredBeforeJoin() {
        model.link = link
        model.name = "Deniz"
        XCTAssertFalse(model.canJoin)
        model.join()
        XCTAssertNil(factory.joinConfig)
        model.consent = true
        model.name = "  "
        XCTAssertFalse(model.canJoin)
        model.name = "Deniz"
        XCTAssertTrue(model.canJoin)
    }

    func testCannotJoinWhileThisMacRecordsAHostTake() {
        ready()
        model.hostTakeActive = true
        XCTAssertFalse(model.canJoin)
        XCTAssertNotNil(model.joinBlockedReason)
        model.hostTakeActive = false
        XCTAssertTrue(model.canJoin)
        XCTAssertNil(model.joinBlockedReason)
    }

    func testJoinWaitThenCall() {
        ready()
        model.device = "MOTIV Mix"
        model.join()
        XCTAssertEqual(factory.joinConfig, JoinConfig(link: link, name: "Deniz", sessionsRoot: "/tmp/p", device: "MOTIV Mix"))
        XCTAssertEqual(model.phase, .connecting)
        factory.guest.next.events = [.connected(1), .waiting]
        model.tick()
        XCTAssertEqual(model.phase, .waiting)
        factory.guest.next.events = [.admitted]
        model.tick()
        XCTAssertEqual(model.phase, .inCall)
        XCTAssertTrue(audio.started)
    }

    func testCallWithoutEchoCancellationWarnsAboutHeadphones() {
        audio.echoCancelled = false
        ready()
        model.join()
        factory.guest.next.events = [.connected(1), .admitted]
        model.tick()
        XCTAssertTrue(audio.started)
        XCTAssertEqual(model.liveAudioNote, LiveAudioNote.noEchoCancellation)
    }

    func testHostMuteShowsMutedAndGuestCanUnmute() {
        ready()
        model.join()
        factory.guest.next.events = [.admitted, .muted]
        factory.guest.next.muted = true
        model.tick()
        XCTAssertTrue(model.muted)
        XCTAssertTrue(audio.muted)
        model.toggleMute()
        XCTAssertEqual(factory.guest.calls.last, "muted false")
        model.tick()
        XCTAssertFalse(model.muted)
        XCTAssertFalse(audio.muted)
    }

    func testRecordingStateShown() {
        ready()
        model.join()
        let status = RecorderStatus(running: true, timelineFrames: 48_000, framesWritten: 48_000, droppedFrames: 0,
                                    xruns: 0, gaps: 0, levels: [0.1], failure: nil, diskFreeBytes: nil, diskSecondsLeft: nil)
        factory.guest.next.events = [.admitted, .recordingStarted(sessionId: "s1", dir: "/tmp/p/x (konuk)", videoMax: nil, video: false)]
        factory.guest.next.recording = GuestRecording(sessionId: "s1", dir: "/tmp/p/x (konuk)", status: status)
        model.tick()
        XCTAssertEqual(model.recordingElapsed, "00:00:01")
        XCTAssertEqual(model.recordingDir, URL(fileURLWithPath: "/tmp/p/x (konuk)"))
    }

    func testRemovedEndsWithFilesKeptMessage() {
        ready()
        model.join()
        factory.guest.next.events = [.admitted, .recordingStarted(sessionId: "s1", dir: "/tmp/p/x", videoMax: nil, video: false), .removed]
        model.tick()
        guard case .ended(let message) = model.phase else { return XCTFail("\(model.phase)") }
        XCTAssertTrue(message.contains("çıkardı"), message)
        XCTAssertTrue(message.contains("bu Mac'te"), message)
        XCTAssertTrue(audio.stopped)
        XCTAssertEqual(model.recordingDir, URL(fileURLWithPath: "/tmp/p/x"))
    }

    func testRejectedEnds() {
        ready()
        model.join()
        factory.guest.next.events = [.rejected("host reddetti")]
        model.tick()
        XCTAssertEqual(model.phase, .ended("host reddetti"))
    }

    func testDisconnectKeepsCallAndShowsReconnecting() {
        ready()
        model.join()
        factory.guest.next.events = [.admitted, .disconnected("timeout")]
        model.tick()
        XCTAssertEqual(model.phase, .inCall)
        XCTAssertTrue(model.reconnecting)
        factory.guest.next.events = [.connected(1), .admitted]
        model.tick()
        XCTAssertFalse(model.reconnecting)
    }

    func testLeaveClosesRoom() {
        ready()
        model.join()
        factory.guest.next.events = [.admitted]
        model.tick()
        model.leave()
        XCTAssertTrue(factory.guest.closed)
        XCTAssertTrue(audio.stopped)
        guard case .ended = model.phase else { return XCTFail() }
    }

    func testTransferProgressAndLeaveNeedsConfirmWhilePending() {
        ready()
        model.join()
        factory.guest.next.events = [.admitted]
        factory.guest.next.transfer = TransferProgress(sessionId: "s1", ackedBytes: 50, totalBytes: 200, done: false, failure: nil)
        factory.guest.next.pending = true
        model.tick()
        XCTAssertEqual(model.transferText, "Host'a gönderiliyor · %25")
        XCTAssertTrue(model.hasPendingTransfer)
        XCTAssertFalse(model.leave())
        XCTAssertTrue(model.confirmLeave)
        XCTAssertFalse(factory.guest.closed)
        XCTAssertTrue(model.leave(force: true))
        XCTAssertTrue(factory.guest.closed)
    }

    func testTransferDoneText() {
        ready()
        model.join()
        factory.guest.next.events = [.admitted]
        factory.guest.next.transfer = TransferProgress(sessionId: "s1", ackedBytes: 200, totalBytes: 200, done: true, failure: nil)
        model.tick()
        XCTAssertEqual(model.transferText, "Host'a gönderildi ✓")
        XCTAssertFalse(model.hasPendingTransfer)
        XCTAssertTrue(model.leave())
    }

    func testOwnMeterFallsSlowlyWhenATickBringsNoNewSound() {
        model.startPreview()
        audio.peak = 0.5
        model.tick()
        XCTAssertEqual(model.inputLevel, 0.5)
        audio.peak = 0
        model.tick()
        XCTAssertEqual(model.inputLevel, 0.4, accuracy: 0.0001, "no audio block arrived since the last tick; the meter must not blink to silence")
        for _ in 0..<40 { model.tick() }
        XCTAssertEqual(model.inputLevel, 0, "real silence still reaches zero")
    }
}
