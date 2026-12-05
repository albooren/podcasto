import Foundation

/// Live levels of the other people in a call, one per sender: rises at once, falls
/// smoothly, and disappears when the sender has been silent long enough to be inaudible.
public struct PeerLevels: Equatable, Sendable {
    /// Fraction kept per 50 ms tick when no louder peak arrives.
    static let fall: Float = 0.8
    static let floor: Float = 0.003

    public private(set) var values: [UInt32: Float] = [:]

    public init() {}

    public mutating func update(_ peaks: [UInt32: Float]) {
        var next: [UInt32: Float] = [:]
        for id in Set(values.keys).union(peaks.keys) {
            let level = max(peaks[id] ?? 0, (values[id] ?? 0) * Self.fall)
            if level >= Self.floor { next[id] = level }
        }
        values = next
    }
}

/// The loudest level of each second for the last few minutes, one lane per person, for
/// the studio's "Son 5 dakika" picture.
public struct LevelHistory: Equatable, Sendable {
    public struct Lane: Equatable, Sendable {
        public let name: String
        public fileprivate(set) var values: [Float]
    }

    public let seconds: Int
    public private(set) var lanes: [Lane] = []
    private var lastSecond: Int?

    public init(seconds: Int = 300) {
        self.seconds = seconds
    }

    /// `levels` in display order; `time` is the take's clock in seconds.
    public mutating func push(_ levels: [(name: String, level: Float)], at time: TimeInterval) {
        let second = Int(time.rounded(.down))
        if let last = lastSecond, second < last { return }
        let advance = lastSecond.map { second - $0 } ?? 1
        lastSecond = second
        for (name, _) in levels where !lanes.contains(where: { $0.name == name }) {
            lanes.append(Lane(name: name, values: []))
        }
        let byName = Dictionary(levels.map { ($0.name, $0.level) }, uniquingKeysWith: max)
        lanes = lanes.map { lane in
            var values = lane.values
            if advance > 0 || values.isEmpty {
                values += [Float](repeating: 0, count: min(seconds, max(1, advance)))
            }
            values[values.count - 1] = max(values[values.count - 1], byName[lane.name] ?? 0)
            if values.count > seconds { values.removeFirst(values.count - seconds) }
            return Lane(name: lane.name, values: values)
        }
    }

    public mutating func reset() {
        lanes = []
        lastSecond = nil
    }
}

/// Someone else in the call, as a guest sees them.
public struct Peer: Identifiable, Equatable, Sendable {
    public let id: UInt32
    public let name: String
    public let muted: Bool
    public let connected: Bool
    public let level: Float
    public var isHost: Bool { id == Peer.hostId }

    /// The host's participant id in the room (`HOST_ID` in crates/room/src/host.rs).
    public static let hostId: UInt32 = 0
}

/// How far along a level meter a level sits: 0 at `MeterBallistics.floor` (−60 dBFS), 1 at 0 dBFS.
public enum LevelScale {
    public static func fraction(dB: Float) -> Float {
        min(1, max(0, (dB - MeterBallistics.floor) / -MeterBallistics.floor))
    }

    /// From a linear sample peak (0…1).
    public static func fraction(peak: Float) -> Float {
        peak > 0 ? fraction(dB: 20 * log10(peak)) : 0
    }
}
