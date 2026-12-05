import XCTest
@testable import PodcastoKit

@MainActor
final class RoomModelTests: XCTestCase {
    var factory: FakeRoomFactory!
    var audio: FakeLiveAudio!
    var model: RoomModel!
    let t0 = Date(timeIntervalSince1970: 1_000)

    override func setUp() async throws {
        factory = FakeRoomFactory()
        audio = FakeLiveAudio()
        model = RoomModel(factory: factory, makeAudio: { [audio] _ in audio! })
    }

    func waiting(_ pid: UInt32, _ name: String) -> ParticipantInfo {
        ParticipantInfo(participantId: pid, name: name, state: "waiting", muted: false)
    }

    func testOpenShowsLinkAndStartsLiveAudio() {
        model.open(title: "Bölüm 9")
        XCTAssertEqual(factory.openedTitle, "Bölüm 9")
        XCTAssertEqual(model.link, factory.host.info.link)
        XCTAssertEqual(model.address, "192.168.1.5:4000")
        XCTAssertTrue(model.isOpen)
        XCTAssertTrue(audio.started)
    }

    func testLiveAudioFailureKeepsRoomOpen() {
        audio.startError = EngineError.engine("mic")
        model.open(title: "x")
        XCTAssertTrue(model.isOpen)
        XCTAssertNotNil(model.errorMessage)
    }

    func testNoEchoCancellationWarnsAboutHeadphones() {
        audio.echoCancelled = false
        model.open(title: "x")
        XCTAssertTrue(audio.started)
        XCTAssertEqual(model.liveAudioNote, LiveAudioNote.noEchoCancellation)
        XCTAssertNil(model.errorMessage)
    }

    func testEchoCancellationNeedsNoNote() {
        model.open(title: "x")
        XCTAssertNil(model.liveAudioNote)
    }

    func testEditedAddressRebuildsLink() {
        model.open(title: "x")
        model.address = " 100.64.0.2:4000 "
        model.applyAddress()
        XCTAssertEqual(factory.host.calls.last, "invite 100.64.0.2:4000")
        XCTAssertEqual(model.link, "podcasto://join?a=100.64.0.2:4000")
    }

    func testAdmitFlow() {
        model.open(title: "x")
        factory.host.participants = [waiting(1, "Deniz")]
        factory.host.pending = [.guestWaiting(1, name: "Deniz")]
        model.tick(now: t0)
        XCTAssertEqual(model.guests.map(\.name), ["Deniz"])
        XCTAssertEqual(model.guests.first?.badge, .waiting)
        model.admit(1)
        XCTAssertEqual(factory.host.calls.last, "admit 1")
        factory.host.participants[0].state = "admitted"
        model.tick(now: t0)
        XCTAssertEqual(model.guests.first?.badge, .connected)
    }

    func testRejectMuteRemoveGoToRoom() {
        model.open(title: "x")
        model.reject(3)
        model.mute(4)
        model.remove(5)
        XCTAssertEqual(factory.host.calls, ["reject 3", "mute 4", "remove 5"])
    }

    func testRecordingIsForwardedAndGuestStatusShown() {
        model.open(title: "x")
        factory.host.participants = [ParticipantInfo(participantId: 1, name: "Deniz", state: "admitted", muted: false)]
        model.recordingStarted(sessionId: "s1", dir: URL(fileURLWithPath: "/tmp/host"))
        model.markerAdded(label: "giriş")
        XCTAssertEqual(factory.host.calls, ["start s1", "marker giriş"])
        factory.host.pending = [.guestStatus(1, GuestRecordingStatus(
            sessionId: "s1", elapsedFrames: 96_000, droppedFrames: 0, failure: nil, state: "recording"))]
        model.tick(now: t0)
        XCTAssertEqual(model.guests.first?.badge, .recording(elapsed: "00:00:02"))
        model.recordingStopped()
        XCTAssertEqual(factory.host.calls.last, "stop")
        factory.host.pending = [.guestStatus(1, GuestRecordingStatus(
            sessionId: "s1", elapsedFrames: 96_000, droppedFrames: 0, failure: "disk dolu", state: "failed"))]
        model.tick(now: t0)
        XCTAssertEqual(model.guests.first?.badge, .failed("disk dolu"))
    }

    func testDisconnectedGuestShowsLastSignal() {
        model.open(title: "x")
        factory.host.participants = [ParticipantInfo(participantId: 1, name: "Deniz", state: "disconnected", muted: false)]
        factory.host.pending = [.guestDisconnected(1)]
        model.tick(now: t0)
        XCTAssertEqual(model.guests.first?.badge, .offline(since: t0))
    }

    func testCloseStopsAudioThenRoom() {
        model.open(title: "x")
        model.close()
        XCTAssertTrue(audio.stopped)
        XCTAssertTrue(factory.host.closed)
        XCTAssertFalse(model.isOpen)
        XCTAssertTrue(model.guests.isEmpty)
    }

    func testStudioForwardsRecordingToRoom() {
        let engine = FakeEngine()
        let studio = StudioModel(engine: engine, defaults: UserDefaults(suiteName: "room-\(UUID())")!, synthetic: 2)
        model.open(title: "x")
        studio.room = model
        studio.start(now: t0)
        XCTAssertTrue(factory.host.calls.contains { $0.hasPrefix("start ") })
        studio.addMarker()
        XCTAssertTrue(factory.host.calls.contains("marker "))
        studio.stop()
        XCTAssertEqual(factory.host.calls.last, "stop")
    }

    func testTransferBadgeAndPendingFlag() {
        model.open(title: "x")
        factory.host.participants = [ParticipantInfo(participantId: 1, name: "Deniz", state: "admitted", muted: false)]
        model.recordingStarted(sessionId: "s1", dir: URL(fileURLWithPath: "/tmp/host"))
        XCTAssertEqual(factory.host.lastStartDir, URL(fileURLWithPath: "/tmp/host"))
        XCTAssertFalse(model.hasPendingTransfers)
        factory.host.pending = [.guestTransfer(1, GuestTransferStatus(
            sessionId: "s1", receivedBytes: 2_500_000, filesDone: 0, filesTotal: 1, state: "receiving", message: nil))]
        model.tick(now: t0)
        XCTAssertEqual(model.guests.first?.transfer, .receiving(bytes: 2_500_000))
        XCTAssertTrue(model.hasPendingTransfers)
        factory.host.pending = [.guestTransfer(1, GuestTransferStatus(
            sessionId: "s1", receivedBytes: 0, filesDone: 0, filesTotal: 1, state: "refused", message: "Host'un diskinde yer kalmadı; aktarım bekliyor."))]
        model.tick(now: t0)
        XCTAssertEqual(model.guests.first?.transfer, .refused("Host'un diskinde yer kalmadı; aktarım bekliyor."))
        XCTAssertTrue(model.hasPendingTransfers)
        factory.host.pending = [.guestTransfer(1, GuestTransferStatus(
            sessionId: "s1", receivedBytes: 3_000_000, filesDone: 2, filesTotal: 2, state: "done", message: nil))]
        model.tick(now: t0)
        XCTAssertEqual(model.guests.first?.transfer, .done)
        XCTAssertFalse(model.hasPendingTransfers)
    }

    func testStudioPassesSessionFolderToRoom() {
        let engine = FakeEngine()
        let studio = StudioModel(engine: engine, defaults: UserDefaults(suiteName: "room-\(UUID())")!, synthetic: 2)
        model.open(title: "x")
        studio.room = model
        studio.start(now: t0)
        XCTAssertEqual(factory.host.lastStartDir, studio.sessionDir)
    }

    func testEarlierTakeStillArrivingKeepsWarningAfterNextTakeStarts() {
        model.open(title: "x")
        factory.host.participants = [ParticipantInfo(participantId: 1, name: "Deniz", state: "admitted", muted: false)]
        model.recordingStarted(sessionId: "s1", dir: nil)
        factory.host.pending = [.guestTransfer(1, GuestTransferStatus(
            sessionId: "s1", receivedBytes: 10, filesDone: 0, filesTotal: 1, state: "receiving", message: nil))]
        model.tick(now: t0)
        model.recordingStarted(sessionId: "s2", dir: nil)
        model.tick(now: t0)
        XCTAssertTrue(model.hasPendingTransfers, "take 1 has not arrived yet")
        XCTAssertEqual(model.guests.first?.transfer, .receiving(bytes: 10))
        factory.host.pending = [.guestTransfer(1, GuestTransferStatus(
            sessionId: "s1", receivedBytes: 20, filesDone: 2, filesTotal: 2, state: "done", message: nil))]
        model.tick(now: t0)
        XCTAssertFalse(model.hasPendingTransfers)
    }

    func testPendingTransferNamesForTheMergeWarning() {
        model.open(title: "x")
        factory.host.participants = [ParticipantInfo(participantId: 1, name: "Deniz", state: "admitted", muted: false)]
        model.recordingStarted(sessionId: "s1", dir: nil)
        factory.host.pending = [.guestTransfer(1, GuestTransferStatus(
            sessionId: "s1", receivedBytes: 10, filesDone: 0, filesTotal: 1, state: "receiving", message: nil))]
        model.tick(now: t0)
        factory.host.participants = []
        model.tick(now: t0)
        XCTAssertEqual(model.pendingTransferNames, ["Deniz"], "a guest who left still has files missing")
        factory.host.participants = [ParticipantInfo(participantId: 1, name: "Deniz", state: "admitted", muted: false)]
        factory.host.pending = [.guestTransfer(1, GuestTransferStatus(
            sessionId: "s1", receivedBytes: 20, filesDone: 2, filesTotal: 2, state: "done", message: nil))]
        model.tick(now: t0)
        XCTAssertEqual(model.pendingTransferNames, [])
    }
}
