import XCTest
@testable import PodcastoKit

@MainActor
final class StudioModelTests: XCTestCase {
    var engine: FakeEngine!
    var defaults: UserDefaults!
    var model: StudioModel!
    let t0 = Date(timeIntervalSinceReferenceDate: 1000)

    override func setUp() async throws {
        engine = FakeEngine()
        defaults = UserDefaults(suiteName: "podcasto-tests-\(UUID().uuidString)")!
        model = StudioModel(engine: engine, defaults: defaults)
    }

    func testLoadsDevicesAndSizesLabels() {
        model.refreshDevices()
        XCTAssertEqual(model.devices.map(\.name), ["MOTIV Mix"])
        XCTAssertEqual(model.labels.count, 2)
    }

    func testDefaultSessionsRootIsMusicPodcasto() {
        XCTAssertTrue(model.sessionsRoot.path.hasSuffix("/Music/Podcasto"), model.sessionsRoot.path)
        model.sessionsRoot = URL(fileURLWithPath: "/Volumes/Kayit")
        XCTAssertEqual(StudioModel(engine: engine, defaults: defaults).sessionsRoot.path, "/Volumes/Kayit")
    }

    func testStartPassesTitleLabelsAndFolder() {
        model.refreshDevices()
        model.title = "Bölüm 42"
        model.labels = ["Sen", "Çağrı"]
        model.start(now: t0)
        XCTAssertEqual(model.phase, .recording)
        let cfg = engine.lastConfig!
        XCTAssertEqual(cfg.title, "Bölüm 42")
        XCTAssertEqual(cfg.labels, ["Sen", "Çağrı"])
        XCTAssertEqual(cfg.device, "MOTIV Mix")
        XCTAssertTrue(cfg.outDir.hasSuffix("2026-12-05 18.30 Bölüm 42"), cfg.outDir)
    }

    func testEveryChannelIsRecordedUntilOneIsTurnedOff() {
        model.refreshDevices()
        XCTAssertEqual(model.recordChannels, [true, true])
        model.start(now: t0)
        XCTAssertEqual(engine.lastConfig?.channels, [], "all channels: nothing to choose")
    }

    func testOnlyTheChosenChannelsAreRecorded() {
        model.refreshDevices()
        model.recordChannels = [false, true]
        model.start(now: t0)
        XCTAssertEqual(engine.lastConfig?.channels, [2])
        XCTAssertEqual(engine.lastConfig?.labels.count, 2, "labels still cover every channel")
    }

    func testNoChosenChannelDoesNotStart() {
        model.refreshDevices()
        model.recordChannels = [false, false]
        model.start(now: t0)
        XCTAssertEqual(model.phase, .idle)
        XCTAssertNil(engine.lastConfig)
        XCTAssertEqual(model.errorMessage, "Kaydedilecek en az bir kanal seçin.")
    }

    func testChannelChoiceIsRememberedPerDevice() {
        model.refreshDevices()
        model.recordChannels = [true, false]
        let again = StudioModel(engine: engine, defaults: defaults)
        again.refreshDevices()
        XCTAssertEqual(again.recordChannels, [true, false])
    }

    func testStartFailureShowsErrorAndStaysIdle() {
        engine.startError = "microphone access denied"
        model.start(now: t0)
        XCTAssertEqual(model.phase, .idle)
        XCTAssertEqual(model.errorMessage, "microphone access denied")
    }

    func testTickUpdatesMetersAndElapsed() {
        model.start(now: t0)
        model.tick(now: t0.addingTimeInterval(0.05))
        XCTAssertEqual(model.meters.count, 2)
        XCTAssertEqual(model.meters[0].level, -6.02, accuracy: 0.01)
        XCTAssertEqual(model.elapsed, "00:00:01")
        XCTAssertEqual(model.diskLeft, "1 sa 0 dk")
    }

    func testSelfStoppedFailureEndsInFailedSummary() {
        model.start(now: t0)
        engine.session.statuses = [FakeSession.status(running: false, failure: "audio device error: unplugged")]
        engine.session.summaryState = .failed
        engine.session.stopReason = "audio device error: unplugged"
        model.tick(now: t0.addingTimeInterval(0.05))
        guard case .finished(let summary) = model.phase else { return XCTFail("\(model.phase)") }
        XCTAssertEqual(summary.state, .failed)
        XCTAssertEqual(summary.stopReason, "audio device error: unplugged")
        XCTAssertTrue(engine.session.stopped)
    }

    func testStopAndMarkers() {
        model.start(now: t0)
        model.addMarker()
        model.renameMarker(index: 0, label: "Güzel an")
        XCTAssertEqual(model.markers.map(\.label), ["Güzel an"])
        XCTAssertEqual(engine.session.markers.map(\.label), ["Güzel an"])
        model.stop()
        guard case .finished(let summary) = model.phase else { return XCTFail("\(model.phase)") }
        XCTAssertEqual(summary.state, .finished)
        model.addMarker()
        XCTAssertEqual(model.markers.count, 1, "no markers after stop")
        model.newRecording()
        XCTAssertEqual(model.phase, .idle)
        XCTAssertTrue(model.markers.isEmpty)
    }

    func testInterruptedSessionsAreListedAndRepaired() {
        let s = SessionInfo(dir: "/x/a", title: "A", state: .recording, framesWritten: 10, startedAtUnixMs: 1)
        let done = SessionInfo(dir: "/x/b", title: "B", state: .finished, framesWritten: 10, startedAtUnixMs: 0)
        engine.sessions = [s, done]
        model.scanInterrupted()
        XCTAssertEqual(model.interrupted.map(\.title), ["A"])
        model.repair(s)
        XCTAssertEqual(engine.repaired.map(\.path), ["/x/a"])
        XCTAssertTrue(model.interrupted.isEmpty)
    }

    func testStatusErrorShowsMessageButKeepsRecording() {
        model.start(now: t0)
        engine.session.statusError = .malformed("levels")
        model.tick(now: t0.addingTimeInterval(0.05))
        XCTAssertEqual(model.phase, .recording)
        XCTAssertFalse(engine.session.stopped)
        XCTAssertNotNil(model.errorMessage)
    }

    func testSleepIsPreventedOnlyWhileRecording() {
        XCTAssertFalse(model.isPreventingSleep)
        model.start(now: t0)
        XCTAssertTrue(model.isPreventingSleep)
        model.stop()
        XCTAssertFalse(model.isPreventingSleep)
    }
}
