import Foundation
import VideoToolbox

/// Video quality for a take. The host sets the session's highest; a guest may pick lower.
public enum VideoPreset: String, CaseIterable, Codable, Sendable {
    case fourK = "4k"
    case hd1080 = "1080p"
    case off

    public var title: String {
        switch self {
        case .fourK: "4K"
        case .hd1080: "1080p"
        case .off: "Kapalı"
        }
    }

    /// Target frame size; `nil` when off.
    public var size: (width: Int, height: Int)? {
        switch self {
        case .fourK: (3840, 2160)
        case .hd1080: (1920, 1080)
        case .off: nil
        }
    }

    /// Average encoder bitrate, bits per second.
    public var bitrate: Int {
        switch self {
        case .fourK: 30_000_000
        case .hd1080: 10_000_000
        case .off: 0
        }
    }

    public var bytesPerHour: Int64 { Int64(bitrate) / 8 * 3600 }

    private var rank: Int {
        switch self {
        case .off: 0
        case .hd1080: 1
        case .fourK: 2
        }
    }

    /// This preset, but never above the host's cap (`nil`: no cap).
    public func capped(by cap: VideoPreset?) -> VideoPreset {
        guard let cap, cap.rank < rank else { return self }
        return cap
    }
}

public enum VideoCodec: String, Codable, Sendable {
    case hevc
    case h264

    /// HEVC when this Mac encodes it in hardware, otherwise H.264.
    public static var preferred: VideoCodec {
        let spec = [kVTVideoEncoderSpecification_RequireHardwareAcceleratedVideoEncoder: true] as CFDictionary
        var properties: CFDictionary?
        var id: CFString?
        let status = VTCopySupportedPropertyDictionaryForEncoder(
            width: 1920, height: 1080, codecType: kCMVideoCodecType_HEVC, encoderSpecification: spec,
            encoderIDOut: &id, supportedPropertiesOut: &properties)
        return status == noErr ? .hevc : .h264
    }
}

/// What a segment writer encodes.
public struct VideoSettings: Equatable, Sendable {
    public var camera: String
    public var width: Int
    public var height: Int
    public var fps: Double
    public var codec: VideoCodec
    public var bitrate: Int

    public init(camera: String, width: Int, height: Int, fps: Double, codec: VideoCodec, bitrate: Int) {
        self.camera = camera
        self.width = width
        self.height = height
        self.fps = fps
        self.codec = codec
        self.bitrate = bitrate
    }
}

public extension VideoSettings {
    /// The preset's name ("1080p") when the camera gives that size, else the real size
    /// ("1280×720"): a camera that falls back to a lower format is shown as it is.
    func sizeTitle(preset: VideoPreset) -> String {
        if let size = preset.size, size.width == width, size.height == height { return preset.title }
        return "\(width)×\(height)"
    }
}
