import AVFoundation
import CoreMedia
import Foundation

/// A camera this Mac can record from.
public struct CameraInfo: Identifiable, Hashable, Sendable {
    public var id: String
    public var name: String

    public init(id: String, name: String) {
        self.id = id
        self.name = name
    }
}

public enum VideoCaptureError: Error, Equatable, LocalizedError {
    case denied
    case noCamera
    case noFormat(String)
    case setup(String)

    public var errorDescription: String? {
        switch self {
        case .denied: "Kamera izni yok. Sistem Ayarları > Gizlilik ve Güvenlik > Kamera'dan Podcasto'ya izin verin."
        case .noCamera: "Kamera bulunamadı."
        case .noFormat(let name): "\(name) bu kalitede görüntü vermiyor."
        case .setup(let message): "Kamera açılamadı: \(message)"
        }
    }
}

/// Picks the camera format for a preset: the largest size not above the preset that can
/// do 30 fps, else the largest not above it at any rate. Returns the format and its rate.
func pickFormat(_ formats: [AVCaptureDevice.Format], preset: VideoPreset)
    -> (AVCaptureDevice.Format, Double)? {
    guard let target = preset.size else { return nil }
    func size(_ f: AVCaptureDevice.Format) -> (Int, Int) {
        let d = CMVideoFormatDescriptionGetDimensions(f.formatDescription)
        return (Int(d.width), Int(d.height))
    }
    let fitting = formats.filter { size($0).0 <= target.width && size($0).1 <= target.height }
    let byArea = fitting.sorted { size($0).0 * size($0).1 > size($1).0 * size($1).1 }
    let thirty = byArea.first { f in f.videoSupportedFrameRateRanges.contains { $0.minFrameRate <= 30 && $0.maxFrameRate >= 30 } }
    if let f = thirty { return (f, 30) }
    guard let f = byArea.first, let range = f.videoSupportedFrameRateRanges.max(by: { $0.maxFrameRate < $1.maxFrameRate })
    else { return nil }
    return (f, min(range.maxFrameRate, 30))
}

/// The camera session: preview, and while recording, frames into a `SegmentWriter`.
/// Untested by automation (no test may open a camera).
public final class VideoCapture: NSObject, AVCaptureVideoDataOutputSampleBufferDelegate, @unchecked Sendable {
    public let session = AVCaptureSession()
    private let queue = DispatchQueue(label: "podcasto.video.capture")
    private let lock = NSLock()
    private var writer: SegmentWriter?
    private var observers: [NSObjectProtocol] = []
    public private(set) var settings: VideoSettings?
    /// Called (on any thread) when the camera stops delivering: disconnected or failed.
    public var onFailure: (@Sendable (String) -> Void)?

    public static func cameras() -> [CameraInfo] {
        AVCaptureDevice.DiscoverySession(deviceTypes: [.builtInWideAngleCamera, .external, .continuityCamera],
                                         mediaType: .video, position: .unspecified)
            .devices.map { CameraInfo(id: $0.uniqueID, name: $0.localizedName) }
    }

    public static func requestAccess() async -> Bool {
        switch AVCaptureDevice.authorizationStatus(for: .video) {
        case .authorized: true
        case .notDetermined: await AVCaptureDevice.requestAccess(for: .video)
        default: false
        }
    }

    /// Opens the camera for preview with the preset's format (frame rate locked).
    public func open(cameraID: String?, preset: VideoPreset) throws(VideoCaptureError) -> VideoSettings {
        close()
        guard AVCaptureDevice.authorizationStatus(for: .video) == .authorized else { throw .denied }
        // A chosen camera that is gone is an error, never the default camera instead: that
        // could film someone who did not consent.
        let device = cameraID.map { AVCaptureDevice(uniqueID: $0) } ?? AVCaptureDevice.default(for: .video)
        guard let device else { throw .noCamera }
        guard let (format, fps) = pickFormat(device.formats, preset: preset) else {
            throw .noFormat(device.localizedName)
        }
        session.beginConfiguration()
        defer { session.commitConfiguration() }
        do {
            let input = try AVCaptureDeviceInput(device: device)
            guard session.canAddInput(input) else { throw VideoCaptureError.setup("giriş eklenemedi") }
            session.addInput(input)
            try device.lockForConfiguration()
            device.activeFormat = format
            let frame = CMTime(value: 1000, timescale: CMTimeScale((fps * 1000).rounded()))
            device.activeVideoMinFrameDuration = frame
            device.activeVideoMaxFrameDuration = frame
            device.unlockForConfiguration()
        } catch let e as VideoCaptureError {
            throw e
        } catch {
            throw .setup(error.localizedDescription)
        }
        let output = AVCaptureVideoDataOutput()
        output.alwaysDiscardsLateVideoFrames = true
        output.videoSettings = [kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange]
        output.setSampleBufferDelegate(self, queue: queue)
        guard session.canAddOutput(output) else { throw .setup("çıkış eklenemedi") }
        session.addOutput(output)
        let d = CMVideoFormatDescriptionGetDimensions(format.formatDescription)
        let s = VideoSettings(camera: device.localizedName, width: Int(d.width), height: Int(d.height), fps: fps,
                              codec: .preferred, bitrate: preset.bitrate)
        settings = s
        watch(device)
        queue.async { [self] in session.startRunning() }
        return s
    }

    /// Frames go to a new writer in `dir` until `stopRecording`.
    public func startRecording(dir: URL, camera: Int = 1) -> SegmentWriter? {
        guard let settings else { return nil }
        let w = SegmentWriter(dir: dir, camera: camera, settings: settings)
        lock.withLock { writer = w }
        return w
    }

    /// Detaches the writer (the caller finishes it).
    public func detachWriter() -> SegmentWriter? {
        lock.withLock {
            defer { writer = nil }
            return writer
        }
    }

    public func close() {
        for o in observers { NotificationCenter.default.removeObserver(o) }
        observers = []
        queue.sync { session.stopRunning() }
        session.beginConfiguration()
        session.inputs.forEach(session.removeInput)
        session.outputs.forEach(session.removeOutput)
        session.commitConfiguration()
        settings = nil
    }

    private func watch(_ device: AVCaptureDevice) {
        let center = NotificationCenter.default
        observers.append(center.addObserver(forName: AVCaptureDevice.wasDisconnectedNotification, object: device,
                                            queue: nil) { [weak self] _ in
            self?.onFailure?("Kamera bağlantısı kesildi.")
        })
        observers.append(center.addObserver(forName: AVCaptureSession.runtimeErrorNotification, object: session,
                                            queue: nil) { [weak self] note in
            let error = note.userInfo?[AVCaptureSessionErrorKey] as? Error
            self?.onFailure?("Kamera hatası: \(error?.localizedDescription ?? "bilinmeyen hata").")
        })
    }

    public func captureOutput(_ output: AVCaptureOutput, didOutput sampleBuffer: CMSampleBuffer,
                              from connection: AVCaptureConnection) {
        lock.withLock { writer }?.append(sampleBuffer)
    }

    public func captureOutput(_ output: AVCaptureOutput, didDrop sampleBuffer: CMSampleBuffer,
                              from connection: AVCaptureConnection) {
        lock.withLock { writer }?.noteDropped()
    }
}
