import CPodcasto
import Foundation

/// One track of the delivery package and where it was placed.
public struct MergeSource: Codable, Equatable, Sendable {
    public var file: String
    public var person: String
    public var offsetMs: Double
    public var driftPpm: Double
    /// `yüksek`, `orta` or `düşük`.
    public var confidence: String
    /// `reference` (the host's tracks), `clock` or `wall_clock`.
    public var method: String
    public var uncertaintyMs: Double?
    public var gapsS: [[Double]]

    public init(file: String, person: String, offsetMs: Double, driftPpm: Double, confidence: String,
                method: String, uncertaintyMs: Double?, gapsS: [[Double]]) {
        self.file = file
        self.person = person
        self.offsetMs = offsetMs
        self.driftPpm = driftPpm
        self.confidence = confidence
        self.method = method
        self.uncertaintyMs = uncertaintyMs
        self.gapsS = gapsS
    }
}

public struct MergeLoudness: Codable, Equatable, Sendable {
    public var gainDb: Double
    public var limitedByPeak: Bool
    public var lufsAfter: Double?
    public var truePeakAfterDb: Double?

    public init(gainDb: Double, limitedByPeak: Bool, lufsAfter: Double?, truePeakAfterDb: Double?) {
        self.gainDb = gainDb
        self.limitedByPeak = limitedByPeak
        self.lufsAfter = lufsAfter
        self.truePeakAfterDb = truePeakAfterDb
    }
}

/// One person's camera on the timeline.
public struct MergeVideo: Codable, Equatable, Sendable {
    public var person: String
    public var camera: String
    public var segments: Int
    public var startS: Double
    public var state: String

    public init(person: String, camera: String, segments: Int, startS: Double, state: String) {
        self.person = person
        self.camera = camera
        self.segments = segments
        self.startS = startS
        self.state = state
    }
}

/// The automatic program cut.
public struct MergeProgram: Codable, Equatable, Sendable {
    public struct Share: Codable, Equatable, Sendable {
        public var label: String
        public var seconds: Double
    }

    public var cuts: Int
    public var shots: [Share]

    public init(cuts: Int, shots: [Share]) {
        self.cuts = cuts
        self.shots = shots
    }
}

/// What `podcasto_merge` wrote to `teslim/`.
public struct MergeReport: Codable, Equatable, Sendable {
    public var dir: String
    public var lengthS: Double
    public var sources: [MergeSource]
    /// Guests or files left out, ready to show.
    public var problems: [String]
    public var loudness: MergeLoudness
    public var lufsTarget: Double
    public var truePeakTarget: Double
    public var video: [MergeVideo]
    /// `proje.fcpxml` (Final Cut Pro / DaVinci Resolve).
    public var timeline: String?
    public var program: MergeProgram?

    enum CodingKeys: String, CodingKey {
        case dir, lengthS, sources, problems, loudness, lufsTarget, truePeakTarget, video, timeline, program
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        dir = try c.decode(String.self, forKey: .dir)
        lengthS = try c.decode(Double.self, forKey: .lengthS)
        sources = try c.decode([MergeSource].self, forKey: .sources)
        problems = try c.decode([String].self, forKey: .problems)
        loudness = try c.decode(MergeLoudness.self, forKey: .loudness)
        lufsTarget = try c.decode(Double.self, forKey: .lufsTarget)
        truePeakTarget = try c.decode(Double.self, forKey: .truePeakTarget)
        video = try c.decodeIfPresent([MergeVideo].self, forKey: .video) ?? []
        timeline = try c.decodeIfPresent(String.self, forKey: .timeline)
        program = try c.decodeIfPresent(MergeProgram.self, forKey: .program)
    }

    public init(dir: String, lengthS: Double, sources: [MergeSource], problems: [String],
                loudness: MergeLoudness, lufsTarget: Double, truePeakTarget: Double,
                video: [MergeVideo] = [], timeline: String? = nil, program: MergeProgram? = nil) {
        self.program = program
        self.video = video
        self.timeline = timeline
        self.dir = dir
        self.lengthS = lengthS
        self.sources = sources
        self.problems = problems
        self.loudness = loudness
        self.lufsTarget = lufsTarget
        self.truePeakTarget = truePeakTarget
    }
}

/// Merges a finished take. Blocking: call it off the main thread.
public protocol MergeAPI: Sendable {
    func merge(dir: URL, lufs: Double, truePeak: Double) throws -> MergeReport
}

public struct FFIMerge: MergeAPI {
    public init() {}

    public func merge(dir: URL, lufs: Double, truePeak: Double) throws -> MergeReport {
        let config: [String: Any] = ["dir": dir.path, "lufs": lufs, "true_peak": truePeak]
        let data = try JSONSerialization.data(withJSONObject: config)
        let text = String(decoding: data, as: UTF8.self)
        return try take(MergeReport.self, podcasto_merge(text))
    }
}
