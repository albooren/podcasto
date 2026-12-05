import PodcastoKit
import SwiftUI

/// One person in the "Konsol" studio: initial, name, what they are doing, a level meter and
/// what can be done with them. Lays itself out on two lines when the column is narrow.
struct PersonStrip<Tags: View, Meter: View, Trailing: View>: View {
    let initial: String
    let tint: Color
    let name: String
    let subtitle: String
    var border: Color = .white.opacity(0.06)
    var compact = false
    @ViewBuilder let tags: Tags
    @ViewBuilder let meter: Meter
    @ViewBuilder let trailing: Trailing

    private var avatarSize: CGFloat { compact ? 36 : 48 }

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 16) {
                avatar
                identity.frame(width: 210, alignment: .leading)
                meter.frame(minWidth: 140, maxWidth: .infinity)
                trailing
            }
            VStack(alignment: .leading, spacing: 10) {
                HStack(spacing: 12) {
                    avatar
                    identity.frame(maxWidth: .infinity, alignment: .leading)
                    trailing
                }
                meter
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, compact ? 8 : 14)
        .background(Theme.panel, in: RoundedRectangle(cornerRadius: 12))
        .overlay(RoundedRectangle(cornerRadius: 12).stroke(border, lineWidth: 1.5))
    }

    private var avatar: some View {
        Text(initial)
            .font(.system(size: avatarSize * 0.42, weight: .heavy))
            .frame(width: avatarSize, height: avatarSize)
            .background(tint, in: Circle())
            .accessibilityHidden(true)
    }

    private var identity: some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(name).font(.system(size: compact ? 16 : 19, weight: .heavy)).lineLimit(1)
            Text(subtitle).font(.system(size: 12)).foregroundStyle(Theme.muted).lineLimit(1)
            HStack(spacing: 6) { tags }
                .padding(.top, compact ? 0 : 3)
        }
    }
}

/// A short coloured label inside a strip.
struct StripTag: View {
    let text: String
    let color: Color

    init(_ text: String, _ color: Color) {
        self.text = text
        self.color = color
    }

    var body: some View {
        Text(text)
            .font(.system(size: 11, weight: .bold))
            .foregroundStyle(color)
            .lineLimit(1)
            .padding(.horizontal, 7)
            .padding(.vertical, 2)
            .background(color.opacity(0.15), in: RoundedRectangle(cornerRadius: 5))
    }
}

/// A level meter with its dB value, as the strips show it.
struct StripMeter: View {
    let reading: MeterReading
    var height: CGFloat = 20
    var dimmed = false

    var body: some View {
        HStack(spacing: 10) {
            LevelMeter(reading: reading)
                .frame(height: height)
                .opacity(dimmed ? 0.4 : 1)
            Text(reading.level <= MeterBallistics.floor ? "−∞" : String(format: "%.0f dB", reading.level))
                .font(.system(size: 15, weight: .bold, design: .monospaced))
                .foregroundStyle(reading.clipped ? Theme.record : Theme.text)
                .frame(width: 64, alignment: .trailing)
        }
    }
}

enum StripStyle {
    static let tints: [Color] = [0x3B4A7A, 0x5A3B6E, 0x2F5E55, 0x7A5A2F, 0x6E3B3B, 0x3B6A7A].map { Color(hex: $0) }

    /// Lighter versions of `tints`, for the level history lanes.
    static let laneColors: [Color] = [0x8EA2E0, 0xB98BD6, 0x7FC2B1, 0xD9B27A, 0xD98C8C, 0x8CC7D9].map { Color(hex: $0) }

    static func tint(_ index: Int) -> Color { tints[abs(index) % tints.count] }

    static func initial(_ name: String) -> String {
        name.trimmingCharacters(in: .whitespaces).first.map { String($0).uppercased(with: Locale(identifier: "tr_TR")) } ?? "?"
    }

    /// A reading for a live linear peak (0…1) from the call.
    static func reading(peak: Float) -> MeterReading {
        MeterReading(level: peak > 0 ? max(MeterBallistics.floor, 20 * log10(peak)) : MeterBallistics.floor)
    }

    /// Talking: loud enough to light the strip's border.
    static let talkingDB: Float = -30
}
