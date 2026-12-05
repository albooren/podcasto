import Foundation
@testable import PodcastoKit

/// Scripted engine for StudioModel tests.
final class FakeEngine: EngineAPI, @unchecked Sendable {
    var devicesResult: [DeviceInfo] = [
        DeviceInfo(name: "MOTIV Mix", isDefault: true, maxChannels: 2, sampleRates: [48_000], unavailable: nil)
    ]
    var startError: String?
    var lastConfig: StartConfig?
    var session = FakeSession()
    var sessions: [SessionInfo] = []
    var repaired: [URL] = []
    var scanError: String?

    func devices() throws -> [DeviceInfo] { devicesResult }

    func sessionDir(root: URL, title: String) throws -> URL {
        root.appendingPathComponent("2026-12-05 18.30 \(title)")
    }

    func start(_ config: StartConfig) throws -> (StartInfo, any RecordingSession) {
        lastConfig = config
        if let startError { throw EngineError.engine(startError) }
        return (StartInfo(dir: config.outDir, channels: 2, device: "MOTIV Mix"), session)
    }

    func scanSessions(root: URL) throws -> [SessionInfo] {
        if let scanError { throw EngineError.engine(scanError) }
        return sessions
    }

    func repair(dir: URL) throws -> RepairResult {
        repaired.append(dir)
        sessions.removeAll { $0.dir == dir.path }
        return RepairResult(tracks: [], frames: 48_000, state: .failed, failures: 0)
    }
}

final class FakeSession: RecordingSession {
    var statuses: [RecorderStatus] = []
    var markers: [MarkerInfo] = []
    var stopped = false
    var summaryState: SessionState = .finished
    var stopReason: String?

    static func status(running: Bool = true, frames: UInt64 = 48_000, levels: [Float] = [0.5, 0.25],
                       failure: String? = nil) -> RecorderStatus {
        RecorderStatus(running: running, timelineFrames: frames, framesWritten: frames, droppedFrames: 0,
                       xruns: 0, gaps: 0, levels: levels, failure: failure,
                       diskFreeBytes: 288_000 * 3600, diskSecondsLeft: 3600)
    }

    var statusError: EngineError?

    func status() throws -> RecorderStatus {
        if let statusError { throw statusError }
        return statuses.isEmpty ? Self.status() : statuses.removeFirst()
    }

    func addMarker(_ label: String) throws -> MarkerInfo {
        let m = MarkerInfo(index: markers.count, atFrame: 96_000, label: label)
        markers.append(m)
        return m
    }

    func setMarkerLabel(index: Int, label: String) throws {
        guard markers.indices.contains(index) else { throw EngineError.engine("no marker with index \(index)") }
        markers[index].label = label
    }

    func stop() throws -> SessionSummary {
        if stopped { throw EngineError.stopped }
        stopped = true
        return SessionSummary(dir: "/tmp/s", framesWritten: 48_000, droppedFrames: 0, state: summaryState,
                              stopReason: stopReason, manifestError: nil)
    }
}
