import Foundation

/// An input device as the recorder sees it.
public struct DeviceInfo: Codable, Equatable, Identifiable, Sendable {
    public var name: String
    public var isDefault: Bool
    public var maxChannels: Int
    public var sampleRates: [UInt32]
    /// Why the device cannot be used, if it cannot.
    public var unavailable: String?
    public var id: String { name }

    public init(name: String, isDefault: Bool, maxChannels: Int, sampleRates: [UInt32], unavailable: String?) {
        self.name = name
        self.isDefault = isDefault
        self.maxChannels = maxChannels
        self.sampleRates = sampleRates
        self.unavailable = unavailable
    }
}

public enum SessionState: String, Codable, Sendable {
    case recording, finished, failed
}

/// What the app asks the recorder to start.
public struct StartConfig: Encodable, Equatable, Sendable {
    public var outDir: String
    public var title: String?
    /// Device name; nil is the system default input.
    public var device: String?
    /// Test tone with this many channels instead of a device.
    public var synthetic: Int?
    public var labels: [String]
    /// Input channels to record (1-based); empty records every channel.
    public var channels: [Int]
    public var allowSilence: Bool
    /// Video is recorded with this take (`session.json` promises `video.json`).
    public var video: Bool

    public init(outDir: String, title: String? = nil, device: String? = nil, synthetic: Int? = nil,
                labels: [String] = [], channels: [Int] = [], allowSilence: Bool = false, video: Bool = false) {
        self.channels = channels
        self.video = video
        self.outDir = outDir
        self.title = title
        self.device = device
        self.synthetic = synthetic
        self.labels = labels
        self.allowSilence = allowSilence
    }
}

public struct StartInfo: Codable, Equatable, Sendable {
    public var dir: String
    public var channels: Int
    public var device: String
}

/// A live snapshot of a recording.
public struct RecorderStatus: Codable, Equatable, Sendable {
    public var running: Bool
    public var timelineFrames: UInt64
    public var framesWritten: UInt64
    public var droppedFrames: UInt64
    public var xruns: UInt64
    public var gaps: UInt64
    /// Peak per channel since the previous status, 1.0 = full scale.
    public var levels: [Float]
    public var failure: String?
    public var diskFreeBytes: UInt64?
    public var diskSecondsLeft: UInt64?
}

public struct MarkerInfo: Codable, Equatable, Identifiable, Sendable {
    public var index: Int
    public var atFrame: UInt64
    public var label: String
    public var id: Int { index }
}

public struct SessionSummary: Codable, Equatable, Sendable {
    public var dir: String
    public var framesWritten: UInt64
    public var droppedFrames: UInt64
    public var state: SessionState
    public var stopReason: String?
    public var manifestError: String?
}

public struct SessionInfo: Codable, Equatable, Identifiable, Sendable {
    public var dir: String
    public var title: String
    public var state: SessionState
    public var framesWritten: UInt64
    public var startedAtUnixMs: UInt64
    public var id: String { dir }
}

public struct TrackOutcome: Codable, Equatable, Sendable {
    public var file: String
    public var headerFrames: UInt64
    public var recoveredFrames: UInt64
    public var changed: Bool
    public var trimmedTo: UInt64?
    public var error: String?
}

public struct RepairResult: Codable, Equatable, Sendable {
    public var tracks: [TrackOutcome]
    public var frames: UInt64
    /// The new session state, if `session.json` was changed.
    public var state: SessionState?
    public var failures: Int
}
