import XCTest
@testable import PodcastoKit

@MainActor
final class StudioVideoTests: XCTestCase {
    var engine: FakeEngine!
    var video: FakeVideo!
    var defaults: UserDefaults!
    var model: StudioModel!
    let t0 = Date(timeIntervalSinceReferenceDate: 1000)

    override func setUp() async throws {
        engine = FakeEngine()
        video = FakeVideo()
        defaults = UserDefaults(suiteName: "video-\(UUID().uuidString)")!
        model = StudioModel(engine: engine, defaults: defaults, synthetic: 2, video: video)
    }

    func testVideoIsOffByDefaultAndTheTakeIsAudioOnly() async {
        XCTAssertEqual(model.videoPreset, .off)
        model.start(now: t0)
        await model.videoTask?.value
        XCTAssertEqual(engine.lastConfig?.video, false)
        XCTAssertEqual(video.calls, [])
        XCTAssertNil(model.videoText)
    }

    func testVideoStartsAndStopsWithTheTake() async {
        model.videoPreset = .hd1080
        XCTAssertEqual(StudioModel(engine: engine, defaults: defaults, video: video).videoPreset, .hd1080)
        model.start(now: t0)
        await model.videoTask?.value
        XCTAssertEqual(engine.lastConfig?.video, true)
        XCTAssertEqual(video.calls, ["start 1080p 2026-12-05 18.30 "])
        XCTAssertEqual(model.videoText, "Görüntü kaydediliyor · 1080p · FaceTime")
        model.stop()
        await model.settleVideo()
        XCTAssertEqual(video.calls.suffix(2), ["stop", "close"], "the camera turns off between takes")
        XCTAssertEqual(model.videoText, "Görüntü kaydedildi")
    }

    func testVideoThatStoppedOnItsOwnSaysWhyAfterTheTake() async {
        model.videoPreset = .hd1080
        video.stopResult = VideoManifest(camera: "C", width: 1, height: 1, fps: 30, codec: "hevc", state: "stopped",
                                         reason: "Kameradan görüntü gelmedi.", withdrawnAtNs: nil,
                                         deletedSegments: 0, segments: [])
        model.start(now: t0)
        await model.videoTask?.value
        model.stop()
        await model.settleVideo()
        XCTAssertEqual(model.videoText, "Görüntü kaydı durdu: Kameradan görüntü gelmedi.")
    }

    func testCameraProblemLeavesTheAudioRecording() async {
        model.videoPreset = .fourK
        video.outcome = .failed("Kamera izni yok.")
        model.start(now: t0)
        await model.videoTask?.value
        XCTAssertEqual(model.phase, .recording)
        XCTAssertEqual(model.videoText, "Görüntü kaydı yok: Kamera izni yok.")
    }

    func testLosingTheCameraStopsOnlyVideo() async {
        model.videoPreset = .hd1080
        model.start(now: t0)
        await model.videoTask?.value
        video.onFailure?("Kamera bağlantısı kesildi.")
        await model.videoTask?.value
        XCTAssertEqual(video.calls.suffix(2), ["fail Kamera bağlantısı kesildi.", "close"])
        XCTAssertEqual(model.phase, .recording)
        XCTAssertEqual(model.videoText, "Görüntü kaydı durdu: Kamera bağlantısı kesildi.")
    }

    func testFallbackFormatShowsTheRealSize() async {
        model.videoPreset = .hd1080
        video.outcome = .recording(VideoSettings(camera: "FaceTime", width: 1280, height: 720, fps: 30, codec: .hevc,
                                                 bitrate: 10_000_000))
        model.start(now: t0)
        await model.videoTask?.value
        XCTAssertEqual(model.videoText, "Görüntü kaydediliyor · 1280×720 · FaceTime")
    }

    func testDiskTimeCountsTheVideo() async {
        model.videoPreset = .hd1080
        model.start(now: t0)
        await model.videoTask?.value
        // Audio alone: 3600 s on 288 000 B/s. With 1 250 000 B/s of video: 674 s.
        model.tick(now: t0.addingTimeInterval(0.05))
        XCTAssertEqual(model.diskLeft, formatDuration(seconds: 674))
    }

    func testGuestVideoCapGoesToTheRoom() {
        let factory = FakeRoomFactory()
        let hostRoom = RoomModel(factory: factory, makeAudio: { _ in FakeLiveAudio() })
        hostRoom.open(title: "x")
        model.room = hostRoom
        XCTAssertEqual(model.guestVideoMax, .hd1080)
        model.guestVideoMax = .fourK
        model.start(now: t0)
        XCTAssertEqual(factory.host.lastVideoMax, .fourK)
    }
}

@MainActor
final class GuestVideoTests: XCTestCase {
    var factory: FakeRoomFactory!
    var video: FakeVideo!
    var model: JoinModel!

    override func setUp() async throws {
        factory = FakeRoomFactory()
        video = FakeVideo()
        model = JoinModel(factory: factory, makeAudio: { _ in FakeLiveAudio() }, video: video,
                          sessionsRoot: URL(fileURLWithPath: "/tmp/p"))
        model.link = "podcasto://join?a=1"
        model.name = "Mert"
        model.consent = true
    }

    func started(video: Bool, max: String?) {
        factory.guest.next.events = [.admitted, .recordingStarted(sessionId: "s1", dir: "/tmp/p/take", videoMax: max, video: video)]
    }

    func testVideoConsentIsSeparateAndOffByDefault() {
        XCTAssertFalse(model.videoConsent)
        XCTAssertTrue(model.canJoin)
        model.join()
        XCTAssertEqual(factory.guest.calls, ["video false"])
        XCTAssertEqual(video.calls, [], "no camera without consent, not even a preview")
    }

    func testConsentOpensThePreviewAndIsSentToTheRoom() async {
        await model.setVideoConsent(true)
        XCTAssertEqual(video.calls, ["preview 1080p"])
        model.join()
        XCTAssertEqual(factory.guest.calls, ["video true"])
        await model.setVideoConsent(false)
        XCTAssertEqual(video.calls.last, "close")
        XCTAssertEqual(factory.guest.calls.last, "video false")
    }

    func testTickedVideoBoxHoldsTheCamera() async {
        XCTAssertFalse(model.holdsCamera)
        await model.setVideoConsent(true)
        XCTAssertTrue(model.holdsCamera)
        await model.setVideoConsent(false)
        XCTAssertFalse(model.holdsCamera)
    }

    func testCameraThatCannotOpenLeavesConsentOff() async {
        video.previewError = VideoCaptureError.denied
        await model.setVideoConsent(true)
        XCTAssertFalse(model.videoConsent)
        XCTAssertEqual(model.videoText, VideoCaptureError.denied.errorDescription)
    }

    func testTakeWithoutPromisedVideoNeverStartsTheCamera() async {
        model.join()
        started(video: false, max: "4k")
        model.tick()
        await model.videoTask?.value
        XCTAssertFalse(video.calls.contains { $0.hasPrefix("start") })
    }

    func testGuestQualityIsCappedByTheHost() async {
        model.videoPreset = .fourK
        await model.setVideoConsent(true)
        model.join()
        started(video: true, max: "1080p")
        model.tick()
        await model.videoTask?.value
        XCTAssertEqual(video.calls.last, "start 1080p take")
        XCTAssertEqual(factory.guest.calls.last, "videoStatus kaydediyor 1080p")
        XCTAssertEqual(model.videoText, "Görüntün kaydediliyor · 1080p")
    }

    func testGuestFallbackFormatShowsTheRealSize() async {
        await model.setVideoConsent(true)
        model.join()
        video.outcome = .recording(VideoSettings(camera: "C", width: 1280, height: 720, fps: 30, codec: .hevc,
                                                 bitrate: 10_000_000))
        started(video: true, max: "1080p")
        model.tick()
        await model.videoTask?.value
        XCTAssertEqual(model.videoText, "Görüntün kaydediliyor · 1280×720")
        XCTAssertEqual(factory.guest.calls.last, "videoStatus kaydediyor 1280×720")
    }

    func testStopEndsTheVideo() async {
        await model.setVideoConsent(true)
        model.join()
        started(video: true, max: nil)
        model.tick()
        await model.videoTask?.value
        factory.guest.next.events = [.recordingStopped(sessionId: "s1", dir: "/tmp/p/take", summary: nil)]
        model.tick()
        await model.videoTask?.value
        XCTAssertEqual(video.calls.suffix(2), ["stop", "close"])
    }

    func testVideoThatStoppedOnItsOwnIsReportedToTheHost() async {
        await model.setVideoConsent(true)
        model.join()
        started(video: true, max: nil)
        model.tick()
        await model.videoTask?.value
        video.stopResult = VideoManifest(camera: "C", width: 1, height: 1, fps: 30, codec: "hevc", state: "stopped",
                                         reason: "Diskte yer azaldı.", withdrawnAtNs: nil,
                                         deletedSegments: 0, segments: [])
        factory.guest.next.events = [.recordingStopped(sessionId: "s1", dir: "/tmp/p/take", summary: nil)]
        model.tick()
        await model.videoTask?.value
        XCTAssertEqual(model.videoText, "Görüntü kaydı durdu: Diskte yer azaldı.")
        XCTAssertEqual(factory.guest.calls.last, "videoStatus durdu: Diskte yer azaldı.")
    }

    func testLeavingTurnsTheCameraOffAndTheNextCallAsksAgain() async {
        await model.setVideoConsent(true)
        model.join()
        _ = model.leave()
        await model.videoTask?.value
        XCTAssertEqual(video.calls.last, "close")
        model.reset()
        XCTAssertFalse(model.videoConsent, "video consent is per call, like the audio consent")
    }

    func testWithdrawingAsksKeepOrDelete() async {
        await model.setVideoConsent(true)
        model.join()
        started(video: true, max: "1080p")
        factory.guest.next.recording = GuestRecording(sessionId: "s1", dir: "/tmp/p/take",
                                                      status: FakeSession.status(frames: 48_000 * 75),
                                                      videoMax: "1080p", video: true)
        model.tick()
        await model.videoTask?.value
        await model.withdrawVideo()
        XCTAssertEqual(video.calls.last, "withdraw")
        XCTAssertTrue(model.askVideoDecision)
        XCTAssertEqual(factory.guest.calls.suffix(2), ["video false", "videoStatus kapattı 00:01:15"])
        await model.resolveVideo(delete: true)
        XCTAssertEqual(video.calls.suffix(2), ["resolve true", "close"], "the camera turns off too")
        XCTAssertFalse(model.askVideoDecision)
        XCTAssertFalse(model.videoConsent)
        XCTAssertEqual(model.videoText, "Görüntü kaydı kapalı; bu bölümdeki görüntün silindi.")
    }

    func testTransferTextsWithVideo() {
        model.join()
        factory.guest.next.transfer = TransferProgress(sessionId: "s1", ackedBytes: 10, totalBytes: 10, done: false,
                                                       failure: nil, audioDone: true, videoAckedBytes: 250,
                                                       videoTotalBytes: 1000)
        factory.guest.next.pending = true
        model.tick()
        XCTAssertEqual(model.transferText, "Ses gönderildi ✓ · görüntü gönderiliyor · %25")
        XCTAssertEqual(model.leaveWarning,
                       "Görüntünün 750 bayt kısmı henüz gönderilmedi. Ayrılırsan gönderim yarıda kalır ve kaldığı yerden devam etmez; dosyalar bu Mac'te kalır.")
    }
}

@MainActor
final class RoomVideoTests: XCTestCase {
    func testGuestRowShowsVideoAndAudioDone() {
        let factory = FakeRoomFactory()
        let model = RoomModel(factory: factory, makeAudio: { _ in FakeLiveAudio() })
        model.open(title: "x")
        model.recordingStarted(sessionId: "s1", dir: nil, videoMax: .hd1080)
        factory.host.participants = [ParticipantInfo(participantId: 1, name: "Mert", state: "admitted", muted: false)]
        factory.host.pending = [
            .guestStatus(1, GuestRecordingStatus(sessionId: "s1", elapsedFrames: 0, droppedFrames: 0, failure: nil,
                                                 state: "finished", video: "kapattı 00:23:10")),
            .guestTransfer(1, GuestTransferStatus(sessionId: "s1", receivedBytes: 9, filesDone: 2, filesTotal: 3,
                                                  state: "audio_done", message: nil)),
        ]
        model.tick(now: Date())
        XCTAssertEqual(model.guests.first?.video, "kapattı 00:23:10")
        XCTAssertEqual(model.guests.first?.transfer, .audioDone(bytes: 9))
        XCTAssertEqual(model.pendingTransferNames, [], "the audio is there; merge need not warn")
        XCTAssertTrue(model.hasPendingTransfers, "video still on its way")
    }

    func testGuestWhoLeftDuringVideoUploadIsNotPendingForever() {
        let factory = FakeRoomFactory()
        let model = RoomModel(factory: factory, makeAudio: { _ in FakeLiveAudio() })
        model.open(title: "x")
        model.recordingStarted(sessionId: "s1", dir: nil, videoMax: .hd1080)
        factory.host.participants = [ParticipantInfo(participantId: 1, name: "Mert", state: "disconnected", muted: false)]
        factory.host.pending = [
            .guestTransfer(1, GuestTransferStatus(sessionId: "s1", receivedBytes: 9, filesDone: 2, filesTotal: 3,
                                                  state: "audio_done", message: nil)),
        ]
        model.tick(now: Date())
        XCTAssertEqual(model.guests.first?.transfer, .videoMissing(bytes: 9))
        XCTAssertFalse(model.hasPendingTransfers, "a guest who is gone cannot send the rest")
        factory.host.participants = []
        model.tick(now: Date())
        XCTAssertFalse(model.hasPendingTransfers)
        factory.host.participants = [ParticipantInfo(participantId: 1, name: "Mert", state: "admitted", muted: false)]
        model.tick(now: Date())
        XCTAssertTrue(model.hasPendingTransfers, "back again: the video may still come")
    }
}
