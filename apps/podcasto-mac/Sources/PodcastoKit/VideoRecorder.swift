import AVFoundation
import Foundation

public enum VideoStartOutcome: Equatable, Sendable {
    case recording(VideoSettings)
    /// No video for this take; `video.json` says why.
    case failed(String)
}

/// The camera as the studio and the green room use it (a fake in tests: no test may
/// open a camera).
@MainActor
public protocol VideoRecorderAPI: AnyObject {
    /// The camera stopped during a take (disconnected, failed).
    var onFailure: ((String) -> Void)? { get set }
    /// For the preview view; nil when the camera is closed.
    var previewSession: AVCaptureSession? { get }
    func cameras() -> [CameraInfo]
    /// Asks for camera access if needed and opens the camera for preview.
    func openPreview(cameraID: String?, preset: VideoPreset) async throws
    func closePreview()
    /// Records into `dir` (opening the camera if needed). On failure `video.json` is
    /// written with the reason, so a take that promised video still says what happened.
    /// `index` numbers the camera's files (`video-NN-…`; 1 writes `video.json`).
    func start(dir: URL, preset: VideoPreset, cameraID: String?, index: Int) async -> VideoStartOutcome
    /// Ends the take's video; the final `video.json` (nil if none was recording).
    func stop() async -> VideoManifest?
    func fail(reason: String) async
    func withdraw(atNs: UInt64) async
    func resolveWithdrawal(delete: Bool) async
}

/// `VideoRecorderAPI` on the Mac's camera.
@MainActor
public final class CameraRecorder: VideoRecorderAPI {
    public var onFailure: ((String) -> Void)?
    private var capture: VideoCapture?
    private var opened: (cameraID: String?, preset: VideoPreset)?
    private var writer: SegmentWriter?

    public init() {}

    public var previewSession: AVCaptureSession? { opened == nil ? nil : capture?.session }

    public func cameras() -> [CameraInfo] { VideoCapture.cameras() }

    public func openPreview(cameraID: String?, preset: VideoPreset) async throws {
        guard await VideoCapture.requestAccess() else { throw VideoCaptureError.denied }
        try open(cameraID: cameraID, preset: preset)
    }

    private func open(cameraID: String?, preset: VideoPreset) throws {
        if let opened, opened.cameraID == cameraID, opened.preset == preset { return }
        let capture = self.capture ?? VideoCapture()
        self.capture = capture
        capture.onFailure = { [weak self] message in
            Task { @MainActor in self?.onFailure?(message) }
        }
        _ = try capture.open(cameraID: cameraID, preset: preset)
        opened = (cameraID, preset)
    }

    public func closePreview() {
        guard writer == nil else { return }
        capture?.close()
        opened = nil
    }

    public func start(dir: URL, preset: VideoPreset, cameraID: String?, index: Int) async -> VideoStartOutcome {
        do {
            guard preset != .off else { throw VideoCaptureError.noFormat("Görüntü kapalı") }
            guard await VideoCapture.requestAccess() else { throw VideoCaptureError.denied }
            try open(cameraID: cameraID, preset: preset)
            guard let capture, let settings = capture.settings, let writer = capture.startRecording(dir: dir, camera: index) else {
                throw VideoCaptureError.noCamera
            }
            writer.onStopped = { [weak self] reason in
                Task { @MainActor in self?.onFailure?(reason) }
            }
            self.writer = writer
            return .recording(settings)
        } catch {
            let reason = error.localizedDescription
            let writer = SegmentWriter(dir: dir, camera: index, settings: VideoSettings(camera: "", width: 0, height: 0, fps: 0,
                                                                          codec: .h264, bitrate: 0))
            _ = await writer.fail(reason: reason)
            return .failed(reason)
        }
    }

    public func stop() async -> VideoManifest? {
        _ = capture?.detachWriter()
        guard let writer else { return nil }
        self.writer = nil
        return await writer.finish()
    }

    public func fail(reason: String) async {
        _ = capture?.detachWriter()
        guard let writer else { return }
        self.writer = nil
        _ = await writer.fail(reason: reason)
    }

    public func withdraw(atNs: UInt64) async {
        _ = capture?.detachWriter()
        await writer?.withdraw(atNs: atNs)
    }

    public func resolveWithdrawal(delete: Bool) async {
        guard let writer else { return }
        self.writer = nil
        _ = await writer.resolveWithdrawal(delete: delete)
    }
}
