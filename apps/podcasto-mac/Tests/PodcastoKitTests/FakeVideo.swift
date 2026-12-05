import AVFoundation
import Foundation
@testable import PodcastoKit

@MainActor
final class FakeVideo: VideoRecorderAPI {
    var calls: [String] = []
    var outcome: VideoStartOutcome = .recording(VideoSettings(camera: "FaceTime", width: 1920, height: 1080, fps: 30,
                                                              codec: .hevc, bitrate: 10_000_000))
    var previewError: Error?
    var onFailure: ((String) -> Void)?
    var previewSession: AVCaptureSession? { nil }

    var cameraList = [CameraInfo(id: "c1", name: "FaceTime")]
    var lastIndex: Int?
    var camerasCalls = 0
    func cameras() -> [CameraInfo] {
        camerasCalls += 1
        return cameraList
    }

    func openPreview(cameraID: String?, preset: VideoPreset) async throws {
        calls.append("preview \(preset.rawValue)")
        if let previewError { throw previewError }
    }

    func closePreview() { calls.append("close") }

    func start(dir: URL, preset: VideoPreset, cameraID: String?, index: Int) async -> VideoStartOutcome {
        lastIndex = index
        calls.append("start \(preset.rawValue) \(dir.lastPathComponent)")
        return outcome
    }

    var stopResult: VideoManifest?
    func stop() async -> VideoManifest? {
        calls.append("stop")
        return stopResult
    }

    func fail(reason: String) async { calls.append("fail \(reason)") }
    func withdraw(atNs: UInt64) async { calls.append("withdraw") }
    func resolveWithdrawal(delete: Bool) async { calls.append("resolve \(delete)") }
}
