import XCTest
@testable import PodcastoKit

final class OpusCodecTests: XCTestCase {
    func tone(_ frame: Int) -> [Float] {
        (0..<OpusFrame.samples).map { i in 0.5 * sin(Float(frame * OpusFrame.samples + i) * 2 * .pi * 440 / 48_000) }
    }

    func rms(_ x: [Float]) -> Float { sqrt(x.reduce(0) { $0 + $1 * $1 } / Float(max(1, x.count))) }

    func testRoundTripKeepsToneEnergy() throws {
        let encoder = try OpusEncoder()
        let decoder = try OpusDecoder()
        var decoded: [Float] = []
        for f in 0..<20 {
            let packet = try XCTUnwrap(encoder.encode(tone(f)))
            XCTAssertLessThan(packet.count, 400)
            let pcm = decoder.decode(packet)
            XCTAssertEqual(pcm.count, OpusFrame.samples)
            decoded += pcm
        }
        let tail = Array(decoded.suffix(OpusFrame.samples * 10))
        XCTAssertEqual(rms(tail), rms(tone(0)), accuracy: rms(tone(0)) * 0.3)
    }

    func testLostPacketDecodesToSilenceOfOneFrame() throws {
        let decoder = try OpusDecoder()
        XCTAssertEqual(decoder.decode(nil), [Float](repeating: 0, count: OpusFrame.samples))
    }

    func testWrongFrameSizeIsRefused() throws {
        XCTAssertNil(try OpusEncoder().encode([0, 1, 2]))
    }
}

final class JitterBufferTests: XCTestCase {
    func d(_ n: UInt8) -> Data { Data([n]) }

    func testBuffersUntilTargetThenPlaysInOrder() {
        var jb = JitterBuffer(target: 3)
        jb.push(seq: 11, payload: d(11))
        jb.push(seq: 10, payload: d(10))
        XCTAssertEqual(jb.pop(), .buffering)
        jb.push(seq: 12, payload: d(12))
        XCTAssertEqual(jb.pop(), .packet(d(10)))
        XCTAssertEqual(jb.pop(), .packet(d(11)))
        XCTAssertEqual(jb.pop(), .packet(d(12)))
    }

    func testMissingPacketIsLostAndLateOneDropped() {
        var jb = JitterBuffer(target: 2)
        jb.push(seq: 1, payload: d(1))
        jb.push(seq: 3, payload: d(3))
        XCTAssertEqual(jb.pop(), .packet(d(1)))
        XCTAssertEqual(jb.pop(), .lost)
        jb.push(seq: 2, payload: d(2)) // too late
        XCTAssertEqual(jb.pop(), .packet(d(3)))
        jb.push(seq: 3, payload: d(3)) // duplicate of a played one
        XCTAssertEqual(jb.pop(), .lost)
    }

    func testSequenceWrapsAround() {
        var jb = JitterBuffer(target: 2)
        jb.push(seq: UInt32.max, payload: d(1))
        jb.push(seq: 0, payload: d(2))
        XCTAssertEqual(jb.pop(), .packet(d(1)))
        XCTAssertEqual(jb.pop(), .packet(d(2)))
    }

    func testLongSilenceResetsToBuffering() {
        var jb = JitterBuffer(target: 1)
        jb.push(seq: 5, payload: d(5))
        XCTAssertEqual(jb.pop(), .packet(d(5)))
        for _ in 0..<JitterBuffer.resetAfterMisses { _ = jb.pop() }
        XCTAssertEqual(jb.pop(), .buffering)
        jb.push(seq: 900, payload: d(9))
        XCTAssertEqual(jb.pop(), .packet(d(9)))
    }

    func testBacklogIsTrimmedToKeepLatencyLow() {
        var jb = JitterBuffer(target: 2)
        for s in UInt32(0)..<20 { jb.push(seq: s, payload: d(UInt8(s))) }
        guard case .packet(let first) = jb.pop() else { return XCTFail() }
        XCTAssertGreaterThan(first[0], 10, "old packets should have been skipped")
    }
}

final class PlayoutTests: XCTestCase {
    func testMixesSendersAndClamps() throws {
        XCTAssertEqual(mix([[0.75, -0.5], [0.5, -0.75]], count: 2), [1, -1])
        XCTAssertEqual(mix([], count: 3), [0, 0, 0])
    }

    func testPlayoutDecodesAndMixesPerSender() throws {
        let encoder = try OpusEncoder()
        let playout = Playout(target: 1)
        let tone = (0..<OpusFrame.samples).map { i in 0.3 * sin(Float(i) * 2 * .pi * 440 / 48_000) }
        for seq in UInt32(0)..<6 {
            playout.receive(sender: 1, seq: seq, data: try XCTUnwrap(encoder.encode(tone)))
        }
        var energy: Float = 0
        for _ in 0..<6 {
            let frame = playout.nextFrame()
            XCTAssertEqual(frame.count, OpusFrame.samples)
            energy += frame.reduce(0) { $0 + $1 * $1 }
        }
        XCTAssertGreaterThan(energy, 1)
        XCTAssertEqual(playout.activeSenders, [1])
    }

    func testRingKeepsLatencyBounded() {
        let ring = SampleRing(capacity: 100, maxBacklog: 50)
        ring.write([Float](repeating: 1, count: 80))
        var out = [Float](repeating: 0, count: 60)
        out.withUnsafeMutableBufferPointer { ring.read(into: $0) }
        XCTAssertEqual(out.filter { $0 == 1 }.count, 50)
        XCTAssertEqual(out.suffix(10), [Float](repeating: 0, count: 10)[...])
    }
}

final class VoiceProcessingFallbackTests: XCTestCase {
    struct Refused: Error {}

    func testUsesEchoCancellationWhenItStarts() throws {
        var attempts: [Bool] = []
        var resets = 0
        let cancelled = try VoiceProcessingFallback.start({ attempts.append($0) }, reset: { resets += 1 })
        XCTAssertTrue(cancelled)
        XCTAssertEqual(attempts, [true])
        XCTAssertEqual(resets, 0)
    }

    func testFallsBackWithoutEchoCancellation() throws {
        var attempts: [Bool] = []
        var resets = 0
        let cancelled = try VoiceProcessingFallback.start({ vp in
            attempts.append(vp)
            if vp { throw Refused() }
        }, reset: { resets += 1 })
        XCTAssertFalse(cancelled)
        XCTAssertEqual(attempts, [true, false])
        XCTAssertEqual(resets, 1)
    }

    func testThrowsWhenNeitherStarts() {
        XCTAssertThrowsError(try VoiceProcessingFallback.start({ _ in throw Refused() }, reset: {})) {
            XCTAssertTrue($0 is Refused)
        }
    }
}
