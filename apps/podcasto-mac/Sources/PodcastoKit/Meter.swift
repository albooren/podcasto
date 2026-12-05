import Foundation

/// Turns raw peaks into what a level meter shows: dBFS with a falling bar, a peak hold
/// and a clip light.
public struct MeterBallistics: Equatable, Sendable {
    public static let floor: Float = -60
    public static let fallPerSecond: Float = 20
    public static let holdSeconds: Double = 1.5
    public static let clipThreshold: Float = -0.1
    public static let clipSeconds: Double = 2

    public private(set) var level: Float = MeterBallistics.floor
    public private(set) var hold: Float = MeterBallistics.floor
    private var holdAge: Double = 0
    private var clipAge: Double = .infinity

    public init() {}

    public static func decibels(_ peak: Float) -> Float {
        guard peak.isFinite, peak > 0 else { return floor }
        return max(floor, 20 * log10(peak))
    }

    /// Feeds one peak reading taken `dt` seconds after the previous one.
    public mutating func update(peak: Float, dt: Double) -> MeterReading {
        let db = Self.decibels(peak)
        level = max(db, level - Self.fallPerSecond * Float(dt), Self.floor)
        holdAge += dt
        if db >= hold || holdAge >= Self.holdSeconds {
            hold = max(db, level)
            if db >= hold { holdAge = 0 }
        }
        clipAge = db >= Self.clipThreshold ? 0 : clipAge + dt
        return MeterReading(level: level, hold: hold, clipped: clipAge < Self.clipSeconds)
    }
}

public struct MeterReading: Equatable, Sendable {
    /// dBFS, `MeterBallistics.floor` to 0.
    public var level: Float
    public var hold: Float
    public var clipped: Bool

    public init(level: Float = MeterBallistics.floor, hold: Float = MeterBallistics.floor, clipped: Bool = false) {
        self.level = level
        self.hold = hold
        self.clipped = clipped
    }
}
