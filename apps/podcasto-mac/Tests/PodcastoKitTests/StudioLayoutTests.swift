import Foundation
@testable import PodcastoKit
import XCTest

final class StudioLayoutTests: XCTestCase {
    let cameras = [CameraInfo(id: "a", name: "Kamera A"), CameraInfo(id: "b", name: "Kamera B"),
                   CameraInfo(id: "c", name: "Kamera C")]
    let labels = ["Sen", "Deniz"]

    func layout(_ seats: [StudioLayout.Seat], wide: String? = "c", recordWide: Bool = true) -> StudioLayout {
        StudioLayout(seats: seats, wide: wide, recordWide: recordWide, delays: ["c": 40])
    }

    func testPlanDedupesTwoShotAndHonoursConsent() {
        let twoShot = layout([.init(camera: "a", consent: true), .init(camera: "a", consent: true)])
        XCTAssertEqual(twoShot.plan(labels: labels, cameras: cameras), [
            PlannedCamera(index: 1, cameraID: "a", name: "Kamera A", role: "close", people: ["Sen", "Deniz"], delayMs: 0,
                          connected: true),
            PlannedCamera(index: 2, cameraID: "c", name: "Kamera C", role: "wide", people: [], delayMs: 40,
                          connected: true),
        ])
        let refused = layout([.init(camera: "a", consent: true), .init(camera: "b", consent: false)])
        XCTAssertEqual(refused.plan(labels: labels, cameras: cameras).map(\.cameraID), ["a", "c"],
                       "Deniz's close camera is never opened")
        let shared = layout([.init(camera: "a", consent: true), .init(camera: "a", consent: false)], wide: nil)
        XCTAssertEqual(shared.plan(labels: labels, cameras: cameras), [],
                       "a camera that films someone without consent is never opened, even for a two-shot")
        XCTAssertTrue(shared.warnings(labels: labels, cameras: cameras, preset: .hd1080)
            .contains("Kamera A kaydedilmeyecek: Deniz görüntü kaydına izin vermedi ve bu kamera onu da çekiyor."))
    }

    func testCamerasWithVideoOffWarn() {
        let l = layout([.init(camera: "a", consent: true)], wide: nil)
        XCTAssertTrue(l.warnings(labels: labels, cameras: cameras, preset: .off)
            .contains("Kamera seçili ama görüntü kaydı kapalı; kayıt yalnızca ses alır."))
        XCTAssertFalse(l.warnings(labels: labels, cameras: cameras, preset: .hd1080)
            .contains("Kamera seçili ama görüntü kaydı kapalı; kayıt yalnızca ses alır."))
    }

    func testWideConsentWarning() {
        let l = layout([.init(camera: "a", consent: true), .init(camera: "b", consent: false)])
        XCTAssertTrue(l.warnings(labels: labels, cameras: cameras, preset: .hd1080)
            .contains("Deniz görüntü kaydına izin vermedi, Kamera C onu da çekiyor."))
        let off = layout([.init(camera: "a", consent: true), .init(camera: "b", consent: false)], recordWide: false)
        XCTAssertEqual(off.plan(labels: labels, cameras: cameras).map(\.cameraID), ["a"])
        XCTAssertFalse(off.warnings(labels: labels, cameras: cameras, preset: .hd1080).contains { $0.contains("Kamera C") })
    }

    func testUnknownCameraAndExtraSeatsAreSkippedWithWarning() {
        let l = layout([.init(camera: "zzz", consent: true), .init(camera: nil, consent: true),
                        .init(camera: "b", consent: true)], wide: nil)
        XCTAssertEqual(l.plan(labels: labels, cameras: cameras).map(\.cameraID), ["zzz"],
                       "a seat beyond the channels is ignored")
        XCTAssertEqual(l.plan(labels: labels, cameras: cameras).map(\.connected), [false],
                       "a missing camera stays in the plan so the take says it was missing")
        XCTAssertTrue(l.warnings(labels: labels, cameras: cameras, preset: .hd1080)
            .contains("Sen için seçilen kamera bulunamadı (bağlı değil ya da değişti)."))
    }

    func testExtraSeatsWarn() {
        let l = layout([.init(camera: "a"), .init(camera: "b"), .init(camera: nil), .init(camera: "c")], wide: nil)
        XCTAssertTrue(l.warnings(labels: labels, cameras: cameras, preset: .hd1080)
            .contains("Düzende 4 kişi var ama girişte 2 kanal; fazlası yok sayılır."))
        let unused = layout([.init(camera: "a"), .init(camera: "b"), .init(camera: nil)], wide: nil)
        XCTAssertFalse(unused.warnings(labels: labels, cameras: cameras, preset: .hd1080).contains { $0.hasPrefix("Düzende") },
                       "an extra seat without a camera changes nothing")
    }

    func testSameLabelOnTwoChannelsKeepsEachPersonsCamera() throws {
        let same = ["Mic", "Mic"]
        let l = layout([.init(camera: "a"), .init(camera: "b")], wide: nil)
        let plan = l.plan(labels: same, cameras: cameras)
        let json = try JSONSerialization.jsonObject(with: l.layoutFile(labels: same, plan: plan)) as! [String: Any]
        let people = json["people"] as! [[String: Any]]
        XCTAssertEqual(people.map { $0["camera"] as? Int }, [1, 2])
    }

    func testTwoShotNamesBothPeople() throws {
        let l = layout([.init(camera: "a"), .init(camera: "a")], wide: nil)
        let plan = l.plan(labels: labels, cameras: cameras)
        let json = try JSONSerialization.jsonObject(with: l.layoutFile(labels: labels, plan: plan)) as! [String: Any]
        let cams = json["cameras"] as! [[String: Any]]
        XCTAssertEqual(cams.first?["person"] as? String, "Sen ve Deniz")
    }

    func testLoadEstimate() {
        let l = layout([.init(camera: "a", consent: true), .init(camera: "b", consent: true)])
        let w = l.warnings(labels: labels, cameras: cameras, preset: .fourK)
        XCTAssertTrue(w.contains { $0.hasPrefix("3 kamera · 4K · saatte ~") && $0.hasSuffix(" GB") }, "\(w)")
        XCTAssertTrue(w.contains("USB bant genişliği ve kodlama kapasitesi sınırda olabilir; önce kısa bir deneme kaydı yapın."))
        XCTAssertFalse(l.warnings(labels: labels, cameras: cameras, preset: .hd1080).contains { $0.hasPrefix("USB") })
    }

    func testLayoutFileForTheMerge() throws {
        let l = layout([.init(camera: "a", consent: true), .init(camera: "b", consent: true)])
        let plan = l.plan(labels: labels, cameras: cameras)
        let json = try JSONSerialization.jsonObject(with: l.layoutFile(labels: labels, plan: plan)) as! [String: Any]
        let people = json["people"] as! [[String: Any]]
        XCTAssertEqual(people.map { $0["track"] as! Int }, [1, 2])
        XCTAssertEqual(people.map { $0["camera"] as? Int }, [1, 2])
        let cams = json["cameras"] as! [[String: Any]]
        XCTAssertEqual(cams.map { $0["role"] as! String }, ["close", "close", "wide"])
        XCTAssertEqual(cams.last?["offset_ms"] as? Int, 40)
        XCTAssertEqual(cams.first?["person"] as? String, "Sen")
    }

    func testManifestNamePerCamera() async throws {
        XCTAssertEqual(VideoManifest.fileName(camera: 1), "video.json")
        XCTAssertEqual(VideoManifest.fileName(camera: 3), "video-03.json")
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("cam-\(UUID())")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let w = SegmentWriter(dir: dir, camera: 2, settings: VideoSettings(camera: "T", width: 320, height: 180, fps: 30,
                                                                          codec: .h264, bitrate: 1_000_000),
                              segmentSeconds: 1, realTime: false, toContinuousNs: { UInt64($0.seconds * 1e9) })
        w.append(syntheticFrame(0))
        _ = await w.finish()
        XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: dir.path).sorted(),
                       ["video-02-000.mov", "video-02.json"])
    }
}

@MainActor
final class StudioCamerasTests: XCTestCase {
    var engine: FakeEngine!
    var defaults: UserDefaults!
    var made: [FakeVideo] = []
    /// Start outcome per camera (in start order); the default fails the second camera.
    var outcomes: [Int: VideoStartOutcome] = [1: .failed("Kamera açılamadı.")]
    var model: StudioModel!
    var root: URL!

    override func setUp() async throws {
        engine = FakeEngine()
        defaults = UserDefaults(suiteName: "cams-\(UUID().uuidString)")!
        root = FileManager.default.temporaryDirectory.appendingPathComponent("cams-\(UUID())")
        let primary = FakeVideo()
        primary.cameraList = [CameraInfo(id: "a", name: "Kamera A"), CameraInfo(id: "b", name: "Kamera B"),
                              CameraInfo(id: "c", name: "Kamera C")]
        model = StudioModel(engine: engine, defaults: defaults, synthetic: 2, video: primary,
                            makeCamera: { [unowned self] in
                                let v = FakeVideo()
                                if let outcome = outcomes[made.count] { v.outcome = outcome }
                                made.append(v)
                                return v
                            })
        model.sessionsRoot = root
        model.labels = ["Sen", "Deniz"]
    }

    override func tearDown() async throws {
        try? FileManager.default.removeItem(at: root)
    }

    func testLayoutWithOnlyUnusableCamerasNeverFallsBackToTheSettingsCamera() async {
        model.videoPreset = .hd1080
        model.cameraID = "b"
        model.layout = StudioLayout(seats: [.init(camera: "a", consent: true), .init(camera: "b", consent: false)],
                                    wide: nil, recordWide: true, delays: [:])
        (model.video as? FakeVideo)?.cameraList = [CameraInfo(id: "b", name: "Kamera B")]
        model.start(now: Date())
        await model.settleVideo()
        XCTAssertNil((model.video as? FakeVideo)?.lastIndex, "the single camera (Deniz's) is never started")
        XCTAssertEqual(made.count, 0, "Kamera A is not connected: no recorder may open some other camera")
        XCTAssertEqual(model.videoText, "Görüntü kaydı yok: Sen için seçilen kamera bağlı değil.")
        let dir = model.sessionDir!
        let manifest = try? VideoManifest.decode(Data(contentsOf: dir.appendingPathComponent("video.json")))
        XCTAssertEqual(manifest?.state, "stopped")
        XCTAssertEqual(manifest?.reason, "Kamera bağlı değil.")
    }

    func testCamerasAreListedOnRefreshOnly() {
        let primary = model.video as! FakeVideo
        let before = primary.camerasCalls
        _ = model.plannedCameras
        _ = model.layoutWarnings
        XCTAssertEqual(primary.camerasCalls, before, "rendering the sheet does not scan for cameras")
        model.refreshDevices()
        XCTAssertEqual(primary.camerasCalls, before + 1)
        XCTAssertEqual(model.availableCameras.map(\.id), ["a", "b", "c"])
    }

    func testCameraBelowThePresetIsNamedWithItsSize() async {
        let full = VideoSettings(camera: "C", width: 3840, height: 2160, fps: 30, codec: .hevc, bitrate: 30_000_000)
        outcomes = [0: .recording(VideoSettings(camera: "A", width: 1280, height: 720, fps: 30, codec: .hevc,
                                                bitrate: 30_000_000)),
                    1: .recording(full)]
        model.videoPreset = .fourK
        model.layout = StudioLayout(seats: [.init(camera: "a", consent: true), .init(camera: "c", consent: true)],
                                    wide: nil, recordWide: true, delays: [:])
        model.start(now: Date())
        await model.settleVideo()
        XCTAssertEqual(model.videoText, "Görüntü kaydediliyor · 2 kamera · 4K · Kamera A 1280×720")
    }

    func testLayoutPersists() {
        let l = StudioLayout(seats: [.init(camera: "a", consent: false)], wide: "c", recordWide: false, delays: ["c": 12])
        model.layout = l
        XCTAssertEqual(StudioModel(engine: engine, defaults: defaults, video: FakeVideo()).layout, l)
    }

    func testSeveralCamerasRecordAndOneFailingLeavesTheRest() async throws {
        model.videoPreset = .hd1080
        model.layout = StudioLayout(seats: [.init(camera: "a", consent: true), .init(camera: "b", consent: true)],
                                    wide: "c", recordWide: true, delays: [:])
        model.start(now: Date())
        await model.settleVideo()
        XCTAssertEqual(made.count, 3)
        XCTAssertEqual(made.map(\.lastIndex), [1, 2, 3])
        XCTAssertEqual(model.phase, .recording, "the audio take runs")
        XCTAssertEqual(model.videoText, "Görüntü kaydediliyor · 2/3 kamera · 1080p · Kamera B: Kamera açılamadı.")
        let dir = try XCTUnwrap(model.sessionDir)
        XCTAssertTrue(FileManager.default.fileExists(atPath: dir.appendingPathComponent("duzen.json").path))
        model.stop()
        await model.settleVideo()
        XCTAssertEqual(made[0].calls.suffix(2), ["stop", "close"])
        XCTAssertEqual(made[2].calls.suffix(2), ["stop", "close"])
        XCTAssertEqual(made[1].calls.filter { $0 == "stop" }.count, 0, "the failed camera is not stopped again")
        XCTAssertEqual(model.videoText, "Görüntü kaydedildi · 2 kamera · Kamera B: Kamera açılamadı.")
    }

    func testEmptyLayoutKeepsTheSingleCamera() async {
        model.videoPreset = .hd1080
        model.start(now: Date())
        await model.settleVideo()
        XCTAssertEqual(made.count, 0)
        XCTAssertEqual((model.video as? FakeVideo)?.lastIndex, 1)
    }
}
