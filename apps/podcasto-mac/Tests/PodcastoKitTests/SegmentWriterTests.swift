import AVFoundation
import CoreMedia
import Foundation
@testable import PodcastoKit
import XCTest

/// A synthetic camera frame at `index / fps` seconds after `base` (host-time seconds).
func syntheticFrame(_ index: Int, fps: Int32 = 30, base: Double = 1000) -> CMSampleBuffer {
    var pixels: CVPixelBuffer?
    let attrs = [kCVPixelBufferIOSurfacePropertiesKey: [:]] as CFDictionary
    CVPixelBufferCreate(nil, 320, 180, kCVPixelFormatType_32BGRA, attrs, &pixels)
    var format: CMVideoFormatDescription?
    CMVideoFormatDescriptionCreateForImageBuffer(allocator: nil, imageBuffer: pixels!, formatDescriptionOut: &format)
    let start = CMTime(seconds: base, preferredTimescale: fps)
    var timing = CMSampleTimingInfo(duration: CMTime(value: 1, timescale: fps),
                                    presentationTimeStamp: start + CMTime(value: Int64(index), timescale: fps),
                                    decodeTimeStamp: .invalid)
    var sample: CMSampleBuffer?
    CMSampleBufferCreateReadyWithImageBuffer(allocator: nil, imageBuffer: pixels!, formatDescription: format!,
                                             sampleTiming: &timing, sampleBufferOut: &sample)
    return sample!
}

final class SegmentWriterTests: XCTestCase {
    var dir: URL!
    let settings = VideoSettings(camera: "Test", width: 320, height: 180, fps: 30, codec: .h264, bitrate: 1_000_000)

    override func setUpWithError() throws {
        dir = FileManager.default.temporaryDirectory.appendingPathComponent("seg-\(UUID())")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws {
        try? FileManager.default.removeItem(at: dir)
    }

    /// Host time t seconds → t × 1e9 ns, so expected times are exact.
    func writer(segmentSeconds: Double = 1) -> SegmentWriter {
        SegmentWriter(dir: dir, settings: settings, segmentSeconds: segmentSeconds, realTime: false,
                      toContinuousNs: { UInt64(($0.seconds * 1e9).rounded()) })
    }

    func files() throws -> [String] {
        try FileManager.default.contentsOfDirectory(atPath: dir.path).sorted()
    }

    func testSegmentsRotateWithContiguousFrames() async throws {
        let w = writer()
        for i in 0..<75 { w.append(syntheticFrame(i)) }
        let m = await w.finish()
        XCTAssertEqual(m.state, "finished")
        XCTAssertEqual(m.segments.map(\.file), ["video-01-000.mov", "video-01-001.mov", "video-01-002.mov"])
        XCTAssertEqual(m.segments.map(\.frames), [30, 30, 15])
        XCTAssertEqual(m.segments[0].firstFrameNs, 1_000_000_000_000)
        let frameNs: UInt64 = 33_333_333
        for (a, b) in zip(m.segments, m.segments.dropFirst()) {
            XCTAssertEqual(Double(b.firstFrameNs - a.lastFrameNs), Double(frameNs), accuracy: 2)
        }
        XCTAssertEqual(try files(), ["video-01-000.mov", "video-01-001.mov", "video-01-002.mov", "video.json"])
        let asset = AVURLAsset(url: dir.appendingPathComponent("video-01-001.mov"))
        let duration = try await asset.load(.duration).seconds
        XCTAssertEqual(duration, 1.0, accuracy: 0.05)
    }

    func testManifestJsonUsesTheTransferFieldNames() async throws {
        let w = writer()
        for i in 0..<10 { w.append(syntheticFrame(i)) }
        _ = await w.finish()
        let json = try JSONSerialization.jsonObject(with: Data(contentsOf: dir.appendingPathComponent("video.json"))) as! [String: Any]
        XCTAssertEqual(json["state"] as? String, "finished")
        XCTAssertEqual(json["width"] as? Int, 320)
        XCTAssertEqual(json["codec"] as? String, "h264")
        let seg = (json["segments"] as! [[String: Any]])[0]
        XCTAssertEqual(seg["file"] as? String, "video-01-000.mov")
        XCTAssertNotNil(seg["first_frame_ns"])
        XCTAssertNotNil(seg["last_frame_ns"])
        XCTAssertEqual(seg["frames"] as? Int, 10)
    }

    func testRecordingStateIsWrittenAtStart() throws {
        _ = writer()
        let data = try Data(contentsOf: dir.appendingPathComponent("video.json"))
        XCTAssertEqual(try VideoManifest.decode(data).state, "recording")
    }

    func testNoFramesStillWritesAFinalManifestWithAReason() async throws {
        let m = await writer().finish()
        XCTAssertEqual(m.state, "stopped")
        XCTAssertEqual(m.segments, [])
        XCTAssertEqual(m.reason, "Kameradan görüntü gelmedi.")
        XCTAssertEqual(try files(), ["video.json"])
    }

    func testFailureStopsVideoWithTheReason() async throws {
        let w = writer()
        for i in 0..<40 { w.append(syntheticFrame(i)) }
        let m = await w.fail(reason: "Kamera bağlantısı kesildi.")
        XCTAssertEqual(m.state, "stopped")
        XCTAssertEqual(m.reason, "Kamera bağlantısı kesildi.")
        XCTAssertEqual(m.segments.count, 2)
        w.append(syntheticFrame(41))
        let after = await w.finish()
        XCTAssertEqual(after.segments.count, 2, "no frames after a stop")
    }

    func testWithdrawAndDeleteRemovesEverySegment() async throws {
        let w = writer()
        for i in 0..<45 { w.append(syntheticFrame(i)) }
        await w.withdraw(atNs: 42)
        w.append(syntheticFrame(46))
        XCTAssertEqual(try VideoManifest.decode(Data(contentsOf: dir.appendingPathComponent("video.json"))).state,
                       "withdrawing", "not final until the guest decides")
        let m = await w.resolveWithdrawal(delete: true)
        XCTAssertEqual(m.state, "withdrawn")
        XCTAssertEqual(m.withdrawnAtNs, 42)
        XCTAssertEqual(m.deletedSegments, 2)
        XCTAssertEqual(m.segments, [])
        XCTAssertEqual(try files(), ["video.json"])
    }

    func testWithdrawAndKeepKeepsTheSegments() async throws {
        let w = writer()
        for i in 0..<45 { w.append(syntheticFrame(i)) }
        await w.withdraw(atNs: 7)
        let m = await w.resolveWithdrawal(delete: false)
        XCTAssertEqual(m.state, "withdrawn")
        XCTAssertEqual(m.segments.map(\.frames), [30, 15])
        XCTAssertEqual(m.deletedSegments, 0)
    }

    func testHostClockConvertsToTheSleepInclusiveClock() {
        let now = CMClockGetTime(CMClockGetHostTimeClock())
        let converted = HostClock.continuousNs(now)
        let expected = clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW)
        XCTAssertLessThan(abs(Double(converted) - Double(expected)), 5e6)
    }

    func testPresetsCapAndSize() {
        XCTAssertEqual(VideoPreset.fourK.capped(by: .hd1080), .hd1080)
        XCTAssertEqual(VideoPreset.hd1080.capped(by: .fourK), .hd1080)
        XCTAssertEqual(VideoPreset.hd1080.capped(by: .off), .off)
        XCTAssertEqual(VideoPreset.fourK.capped(by: nil), .fourK)
        XCTAssertEqual(VideoPreset(rawValue: "1080p"), .hd1080)
        XCTAssertEqual(VideoPreset.fourK.bytesPerHour, 13_500_000_000)
        XCTAssertEqual(VideoPreset.hd1080.bytesPerHour, 4_500_000_000)
        XCTAssertEqual(VideoPreset.off.bytesPerHour, 0)
    }

    func testLowDiskStopsOnlyTheVideoAndSaysSo() async throws {
        let stopped = expectation(description: "stopped")
        let w = SegmentWriter(dir: dir, settings: settings, segmentSeconds: 1, realTime: false,
                              toContinuousNs: { UInt64(($0.seconds * 1e9).rounded()) },
                              freeBytes: { 100_000_000 })
        w.onStopped = { reason in
            XCTAssertEqual(reason, SegmentWriter.lowDiskReason)
            stopped.fulfill()
        }
        for i in 0..<10 { w.append(syntheticFrame(i)) }
        await fulfillment(of: [stopped], timeout: 5)
        let m = await w.finish()
        XCTAssertEqual(m.state, "stopped")
        XCTAssertEqual(m.reason, SegmentWriter.lowDiskReason)
        XCTAssertTrue(m.segments.isEmpty)
    }

    func testEnoughDiskKeepsRecording() async {
        let w = SegmentWriter(dir: dir, settings: settings, segmentSeconds: 1, realTime: false,
                              toContinuousNs: { UInt64(($0.seconds * 1e9).rounded()) },
                              freeBytes: { 50_000_000_000 })
        w.onStopped = { reason in XCTFail(reason) }
        for i in 0..<45 { w.append(syntheticFrame(i)) }
        let m = await w.finish()
        XCTAssertEqual(m.state, "finished")
    }

    func testOrphanedPartsOfThisCameraAreRemoved() throws {
        for name in [".video-01-003.mov.part.mov", ".video-02-000.mov.part.mov"] {
            try Data([1]).write(to: dir.appendingPathComponent(name))
        }
        _ = writer()
        XCTAssertEqual(try files(), [".video-02-000.mov.part.mov", "video.json"])
    }

    func testLastFrameTimeIsTakenWhenTheFrameArrives() async {
        final class Shift: @unchecked Sendable {
            private let lock = NSLock()
            private var ns: UInt64 = 0
            var value: UInt64 { lock.withLock { ns } }
            func set(_ v: UInt64) { lock.withLock { ns = v } }
        }
        let shift = Shift()
        // A clock that jumps (the Mac slept) between the last frame and the close.
        let w = SegmentWriter(dir: dir, settings: settings, segmentSeconds: 10, realTime: false,
                              toContinuousNs: { UInt64(($0.seconds * 1e9).rounded()) + shift.value })
        for i in 0..<10 { w.append(syntheticFrame(i)) }
        shift.set(3_600_000_000_000)
        let m = await w.finish()
        XCTAssertEqual(m.segments.first?.lastFrameNs, 1_000_300_000_000)
    }
}
