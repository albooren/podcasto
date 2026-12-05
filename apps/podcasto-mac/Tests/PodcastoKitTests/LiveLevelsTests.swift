import XCTest
@testable import PodcastoKit

/// Who is talking: a level per sender, how it falls when they stop, and the last five minutes.
final class LiveLevelsTests: XCTestCase {
    func tone(_ frame: Int) -> [Float] {
        (0..<OpusFrame.samples).map { i in 0.5 * sin(Float(frame * OpusFrame.samples + i) * 2 * .pi * 440 / 48_000) }
    }

    func testPlayoutPeaksArePerSenderAndReset() throws {
        let encoder = try OpusEncoder()
        let playout = Playout(target: 1)
        for f in 0..<10 {
            playout.receive(sender: 7, seq: UInt32(f), data: try XCTUnwrap(encoder.encode(tone(f))))
            _ = playout.nextFrame()
        }
        let peaks = playout.takePeaks()
        XCTAssertGreaterThan(peaks[7] ?? 0, 0.2)
        XCTAssertNil(peaks[8])
        XCTAssertTrue(playout.takePeaks().isEmpty, "read once, then reset")
    }

    func testSilentSenderDecaysToZero() {
        var levels = PeerLevels()
        levels.update([1: 0.8, 2: 0.4])
        XCTAssertEqual(levels.values[1], 0.8)
        for _ in 0..<40 { levels.update([2: 0.4]) }
        XCTAssertNil(levels.values[1], "gone once it is inaudible")
        XCTAssertEqual(levels.values[2], 0.4)
    }

    func testHistoryKeepsLastFiveMinutes() {
        var history = LevelHistory(seconds: 300)
        for t in 0..<400 {
            history.push([("c0", "Sen", Float(t % 10) / 10), ("g3", "Mert", 0.5)], at: TimeInterval(t) + 0.5)
        }
        XCTAssertEqual(history.lanes.map(\.name), ["Sen", "Mert"])
        XCTAssertEqual(history.lanes[0].values.count, 300)
        XCTAssertEqual(history.lanes[0].values.last ?? -1, 0.9, accuracy: 0.0001)
    }

    func testHistoryKeepsTheLoudestInEachSecondAndFillsGaps() {
        var history = LevelHistory(seconds: 300)
        history.push([("c0", "Sen", 0.2)], at: 10.1)
        history.push([("c0", "Sen", 0.7)], at: 10.6)
        history.push([("c0", "Sen", 0.3)], at: 13.2)
        XCTAssertEqual(history.lanes[0].values, [0.7, 0, 0, 0.3])
    }

    func testPeopleWithTheSameNameKeepTheirOwnLanes() {
        var history = LevelHistory(seconds: 300)
        history.push([("g1", "Mert", 0.8), ("g2", "Mert", 0.1)], at: 1)
        XCTAssertEqual(history.lanes.map(\.name), ["Mert", "Mert"])
        XCTAssertEqual(history.lanes.map { $0.values.last }, [0.8, 0.1])
    }

    func testRenamedPersonKeepsTheirLane() {
        var history = LevelHistory(seconds: 300)
        history.push([("c0", "Kanal 1", 0.5)], at: 1)
        history.push([("c0", "Sen", 0.5)], at: 2)
        XCTAssertEqual(history.lanes.map(\.name), ["Sen"])
        XCTAssertEqual(history.lanes[0].values.count, 2)
    }

    func testLaneOfSomeoneWhoLeftGoesOnceItsSilenceFillsTheWindow() {
        var history = LevelHistory(seconds: 3)
        history.push([("c0", "Sen", 0.5), ("g1", "Mert", 0.5)], at: 0)
        for t in 1...2 { history.push([("c0", "Sen", 0.5)], at: TimeInterval(t)) }
        XCTAssertEqual(history.lanes.map(\.name), ["Sen", "Mert"], "still in the picture while visible")
        history.push([("c0", "Sen", 0.5)], at: 3)
        XCTAssertEqual(history.lanes.map(\.name), ["Sen"])
    }
}

@MainActor
final class PeerListTests: XCTestCase {
    func testPeersExcludeSelfAndWaitingAndAddTheHost() {
        let factory = FakeRoomFactory()
        let audio = FakeLiveAudio()
        let model = JoinModel(factory: factory, makeAudio: { _ in audio }, sessionsRoot: URL(fileURLWithPath: "/tmp/p"))
        model.link = "podcasto://join?a=192.168.1.5:4000&r=r1"
        model.name = "Mert"
        model.consent = true
        model.join()
        factory.guest.next.participantId = 5
        factory.guest.next.events = [.connected(5), .admitted, .participants([
            ParticipantInfo(participantId: 5, name: "Mert", state: "admitted", muted: false),
            ParticipantInfo(participantId: 6, name: "Ayşe", state: "admitted", muted: true),
            ParticipantInfo(participantId: 7, name: "Can", state: "waiting", muted: false),
        ])]
        audio.peerPeaks = [0: 0.6]
        model.tick()
        XCTAssertEqual(model.peers.map(\.name), ["Stüdyo (host)", "Ayşe"])
        XCTAssertEqual(model.peers.map(\.isHost), [true, false])
        XCTAssertEqual(model.peers[1].muted, true)
        XCTAssertEqual(model.peers[0].level, 0.6, accuracy: 0.001)
    }
}

@MainActor
final class GuestLevelTests: XCTestCase {
    func testGuestRowCarriesTheirLiveLevel() {
        let factory = FakeRoomFactory()
        let audio = FakeLiveAudio()
        let model = RoomModel(factory: factory, makeAudio: { _ in audio })
        model.open(title: "x")
        factory.host.participants = [ParticipantInfo(participantId: 3, name: "Mert", state: "admitted", muted: false)]
        audio.peerPeaks = [3: 0.7]
        model.tick(now: Date())
        XCTAssertEqual(model.guests.first?.level ?? 0, 0.7, accuracy: 0.001)
        audio.peerPeaks = [:]
        for _ in 0..<40 { model.tick(now: Date()) }
        XCTAssertEqual(model.guests.first?.level, 0)
    }

    func testReopenedRoomDoesNotCarryTheLastRoomsLevels() {
        let factory = FakeRoomFactory()
        let audio = FakeLiveAudio()
        let model = RoomModel(factory: factory, makeAudio: { _ in audio })
        model.open(title: "x")
        factory.host.participants = [ParticipantInfo(participantId: 1, name: "Mert", state: "admitted", muted: false)]
        audio.peerPeaks = [1: 0.9]
        model.tick(now: Date())
        model.close()
        model.open(title: "y")
        factory.host.participants = [ParticipantInfo(participantId: 1, name: "Deniz", state: "admitted", muted: false)]
        audio.peerPeaks = [:]
        model.tick(now: Date())
        XCTAssertEqual(model.guests.first?.level, 0)
    }

    func testGuestWithoutANameIsCalledAsTheirStripCallsThem() {
        XCTAssertEqual(GuestRow(id: 4, name: " ", muted: false, badge: .connected, transfer: nil).displayName, "Konuk 4")
        XCTAssertEqual(GuestRow(id: 4, name: "Mert", muted: false, badge: .connected, transfer: nil).displayName, "Mert")
    }
}

@MainActor
final class TakeHistoryTests: XCTestCase {
    func testHistoryFollowsTheTakeWithChannelsThenGuests() {
        let engine = FakeEngine()
        let model = StudioModel(engine: engine, defaults: UserDefaults(suiteName: "hist-\(UUID())")!, synthetic: 2)
        model.sessionsRoot = FileManager.default.temporaryDirectory.appendingPathComponent("hist-\(UUID())")
        model.labels = ["Sen", ""]
        model.recordHistory(guests: [(id: 3, name: "Mert", level: 0.5)])
        XCTAssertTrue(model.history.lanes.isEmpty, "nothing before the take")
        model.start(now: Date())
        engine.session.statuses = [FakeSession.status(frames: 96_000, levels: [1.0, 0.0])]
        model.tick(now: Date())
        model.recordHistory(guests: [(id: 3, name: "Mert", level: 0.5)])
        XCTAssertEqual(model.history.lanes.map(\.name), ["Sen", "Kanal 2", "Mert"])
        XCTAssertEqual(model.history.lanes[2].values.last ?? 0, LevelScale.fraction(peak: 0.5), accuracy: 0.001)
        try? FileManager.default.removeItem(at: model.sessionsRoot)
    }

    func testLevelScaleMapsDecibelsToTheMeter() {
        XCTAssertEqual(LevelScale.fraction(dB: 0), 1)
        XCTAssertEqual(LevelScale.fraction(dB: -60), 0)
        XCTAssertEqual(LevelScale.fraction(dB: -90), 0)
        XCTAssertEqual(LevelScale.fraction(peak: 0.5), LevelScale.fraction(dB: 20 * log10(0.5)), accuracy: 0.0001)
        XCTAssertEqual(LevelScale.fraction(peak: 0), 0)
    }
}
