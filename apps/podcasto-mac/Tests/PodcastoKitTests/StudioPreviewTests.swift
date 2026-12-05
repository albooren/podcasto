import XCTest
@testable import PodcastoKit

/// The studio page shows the cameras before the take, and hands them to the take.
@MainActor
final class StudioPreviewTests: XCTestCase {
    var engine: FakeEngine!
    var defaults: UserDefaults!
    var primary: FakeVideo!
    var made: [FakeVideo] = []
    var model: StudioModel!
    var root: URL!

    override func setUp() async throws {
        engine = FakeEngine()
        defaults = UserDefaults(suiteName: "preview-\(UUID().uuidString)")!
        root = FileManager.default.temporaryDirectory.appendingPathComponent("preview-\(UUID())")
        primary = FakeVideo()
        primary.cameraList = [CameraInfo(id: "a", name: "Kamera A"), CameraInfo(id: "b", name: "Kamera B")]
        model = StudioModel(engine: engine, defaults: defaults, synthetic: 2, video: primary,
                            makeCamera: { [unowned self] in
                                let v = FakeVideo()
                                made.append(v)
                                return v
                            })
        model.sessionsRoot = root
        model.labels = ["Sen", "Deniz"]
        model.refreshDevices()
    }

    override func tearDown() async throws {
        try? FileManager.default.removeItem(at: root)
    }

    func twoCameraLayout() -> StudioLayout {
        StudioLayout(seats: [.init(camera: "a", consent: true), .init(camera: "b", consent: true)],
                     wide: nil, recordWide: true, delays: [:])
    }

    func testPreviewOpensTheCameraBeforeTheTake() async {
        model.videoPreset = .hd1080
        model.cameraID = "b"
        model.setPreviewShown(true)
        await model.settleVideo()
        XCTAssertEqual(primary.calls, ["preview 1080p"])
        XCTAssertEqual(model.cameraTiles.map(\.title), ["Kamera B"])
        XCTAssertEqual(model.cameraTiles.map(\.problem), [nil])
    }

    func testNoPreviewWhileVideoIsOff() async {
        model.setPreviewShown(true)
        await model.settleVideo()
        XCTAssertEqual(primary.calls, [])
        XCTAssertTrue(model.cameraTiles.isEmpty)
    }

    func testHidingOrLeavingTheStudioClosesTheCamera() async {
        model.videoPreset = .hd1080
        model.setPreviewShown(true)
        await model.settleVideo()
        model.studioPreviewHidden = true
        await model.settleVideo()
        XCTAssertEqual(primary.calls, ["preview 1080p", "close"])
        XCTAssertTrue(model.cameraTiles.isEmpty)
        model.studioPreviewHidden = false
        await model.settleVideo()
        model.setPreviewShown(false)
        await model.settleVideo()
        XCTAssertEqual(primary.calls, ["preview 1080p", "close", "preview 1080p", "close"])
    }

    func testHiddenPreviewIsRemembered() {
        model.studioPreviewHidden = true
        XCTAssertTrue(StudioModel(engine: engine, defaults: defaults, video: FakeVideo()).studioPreviewHidden)
    }

    func testTheTakeKeepsThePreviewCameraAndThePreviewComesBackAfter() async {
        model.videoPreset = .hd1080
        model.setPreviewShown(true)
        await model.settleVideo()
        model.start(now: Date())
        await model.settleVideo()
        model.setPreviewShown(false)
        await model.settleVideo()
        XCTAssertFalse(primary.calls.contains("close"), "leaving the page never stops the take's camera")
        model.setPreviewShown(true)
        model.stop()
        await model.settleVideo()
        XCTAssertEqual(primary.calls.first, "preview 1080p")
        XCTAssertTrue(primary.calls[1].hasPrefix("start 1080p"))
        XCTAssertEqual(Array(primary.calls.suffix(3)), ["stop", "close", "preview 1080p"])
    }

    func testLayoutPreviewCamerasRecordTheTake() async {
        model.videoPreset = .hd1080
        model.layout = twoCameraLayout()
        model.setPreviewShown(true)
        await model.settleVideo()
        XCTAssertEqual(made.count, 2)
        XCTAssertEqual(made.map(\.calls), [["preview 1080p"], ["preview 1080p"]])
        XCTAssertEqual(model.cameraTiles.map(\.title), ["Sen · Kamera A", "Deniz · Kamera B"])
        model.start(now: Date())
        await model.settleVideo()
        XCTAssertEqual(made.count, 2, "the take records with the cameras already open")
        XCTAssertTrue(made.allSatisfy { $0.calls.count == 2 && $0.calls[1].hasPrefix("start 1080p") })
    }

    func testMissingLayoutCameraShowsAsATile() async {
        primary.cameraList = [CameraInfo(id: "a", name: "Kamera A")]
        model.refreshDevices()
        model.videoPreset = .hd1080
        model.layout = twoCameraLayout()
        model.setPreviewShown(true)
        await model.settleVideo()
        XCTAssertEqual(made.count, 1)
        XCTAssertEqual(model.cameraTiles.map(\.problem), [nil, "Kamera bulunamadı"])
    }

    func testTurningVideoOnFromTheStudioOpensThePreview() async {
        model.setPreviewShown(true)
        await model.settleVideo()
        XCTAssertEqual(primary.calls, [])
        model.turnOnVideo()
        await model.settleVideo()
        XCTAssertEqual(model.videoPreset, .hd1080)
        XCTAssertEqual(primary.calls, ["preview 1080p"], "opening the camera asks for permission")
    }

    func testTurningVideoOnKeepsAChosenQuality() {
        model.videoPreset = .fourK
        model.turnOnVideo()
        XCTAssertEqual(model.videoPreset, .fourK)
    }

    func testDeniedCameraOffersThePermission() async {
        primary.previewError = VideoCaptureError.denied
        model.videoPreset = .hd1080
        model.setPreviewShown(true)
        await model.settleVideo()
        XCTAssertEqual(model.cameraTiles.map(\.needsPermission), [true])
    }

    func testCameraThatCannotOpenSaysWhy() async {
        primary.previewError = VideoCaptureError.denied
        model.videoPreset = .hd1080
        model.setPreviewShown(true)
        await model.settleVideo()
        XCTAssertEqual(model.cameraTiles.map(\.problem), [VideoCaptureError.denied.localizedDescription])
    }

    func testChangingTheCameraReopensThePreview() async {
        model.videoPreset = .hd1080
        model.cameraID = "a"
        model.setPreviewShown(true)
        await model.settleVideo()
        model.cameraID = "b"
        await model.settleVideo()
        XCTAssertEqual(primary.calls, ["preview 1080p", "close", "preview 1080p"])
        XCTAssertEqual(model.cameraTiles.map(\.title), ["Kamera B"])
    }

    func testFewerChannelsCloseTheCameraTheTakeWillNotRecord() async {
        model.videoPreset = .hd1080
        model.layout = twoCameraLayout()
        model.setPreviewShown(true)
        await model.settleVideo()
        model.labels = ["Sen"]
        await model.settleVideo()
        XCTAssertEqual(made[1].calls.last, "close")
        XCTAssertEqual(model.cameraTiles.map(\.title), ["Sen · Kamera A"])
    }

    func testRenamedSeatRenamesItsTile() async {
        model.videoPreset = .hd1080
        model.layout = twoCameraLayout()
        model.setPreviewShown(true)
        await model.settleVideo()
        model.labels = ["Ayşe", "Deniz"]
        await model.settleVideo()
        XCTAssertEqual(model.cameraTiles.map(\.title), ["Ayşe · Kamera A", "Deniz · Kamera B"])
        XCTAssertEqual(made.count, 2, "renaming does not reopen the cameras")
    }

    func testTakeStartedWhileThePreviewOpensGetsThePreviewBackAfter() async {
        let (gate, release) = AsyncStream<Void>.makeStream()
        primary.previewHold = Task { for await _ in gate { break } }
        model.videoPreset = .hd1080
        model.setPreviewShown(true)
        for _ in 0..<10 { await Task.yield() }
        model.start(now: Date())
        release.yield()
        release.finish()
        await model.settleVideo()
        model.stop()
        await model.settleVideo()
        XCTAssertEqual(primary.calls.last, "preview 1080p")
        XCTAssertEqual(model.cameraTiles.count, 1)
    }

    func testAudioOnlyTakeStartedWhileThePreviewOpensClosesTheCamera() async {
        let (gate, release) = AsyncStream<Void>.makeStream()
        primary.previewHold = Task { for await _ in gate { break } }
        model.videoPreset = .hd1080
        model.setPreviewShown(true)
        for _ in 0..<10 { await Task.yield() }
        model.videoPreset = .off
        model.start(now: Date())
        release.yield()
        release.finish()
        await model.settleVideo()
        XCTAssertEqual(primary.calls.last, "close", "no camera stays on during an audio-only take")
    }

    func testCameraLeftOutIsPreviewedButNotRecorded() async {
        model.videoPreset = .hd1080
        model.setPreviewShown(true)
        await model.settleVideo()
        model.setCameraRecorded("single", false)
        await model.settleVideo()
        XCTAssertEqual(model.cameraTiles.map(\.recorded), [false])
        XCTAssertEqual(primary.calls, ["preview 1080p"], "the preview stays on")
        model.start(now: Date())
        await model.settleVideo()
        XCTAssertEqual(engine.lastConfig?.video, false, "an audio-only take")
        XCTAssertFalse(primary.calls.contains { $0.hasPrefix("start") })
    }

    func testLayoutCameraLeftOutIsNotRecorded() async {
        model.videoPreset = .hd1080
        model.layout = twoCameraLayout()
        model.setCameraRecorded("b", false)
        model.setPreviewShown(true)
        await model.settleVideo()
        XCTAssertEqual(model.cameraTiles.map(\.recorded), [true, false])
        XCTAssertEqual(made.count, 2, "both cameras are previewed")
        model.start(now: Date())
        await model.settleVideo()
        XCTAssertEqual(engine.lastConfig?.video, true)
        XCTAssertTrue(made[0].calls.contains { $0.hasPrefix("start") })
        XCTAssertFalse(made[1].calls.contains { $0.hasPrefix("start") })
        XCTAssertEqual(made[1].calls.last, "close")
    }

    func testAllLayoutCamerasLeftOutMakeAnAudioOnlyTake() async {
        model.videoPreset = .hd1080
        model.layout = twoCameraLayout()
        model.setCameraRecorded("a", false)
        model.setCameraRecorded("b", false)
        model.start(now: Date())
        await model.settleVideo()
        XCTAssertEqual(engine.lastConfig?.video, false)
    }

    func testCameraChoiceIsRemembered() {
        model.setCameraRecorded("b", false)
        let again = StudioModel(engine: engine, defaults: defaults, video: FakeVideo())
        XCTAssertFalse(again.isCameraRecorded("b"))
        XCTAssertTrue(again.isCameraRecorded("a"))
    }

    func testLeavingTheStudioClosesLayoutCameras() async {
        model.videoPreset = .hd1080
        model.layout = twoCameraLayout()
        model.setPreviewShown(true)
        await model.settleVideo()
        model.setPreviewShown(false)
        await model.settleVideo()
        XCTAssertEqual(made.map { $0.calls.last }, ["close", "close"])
        XCTAssertTrue(model.cameraTiles.isEmpty)
    }
}
