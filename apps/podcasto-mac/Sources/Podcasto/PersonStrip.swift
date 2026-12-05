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
        // One layout for both widths, so a field inside keeps its focus when the width changes.
        StripLayout {
            avatar.layoutValue(key: StripRole.self, value: .avatar)
            identity.layoutValue(key: StripRole.self, value: .identity)
            meter.layoutValue(key: StripRole.self, value: .meter)
            HStack(spacing: 8) { trailing }.layoutValue(key: StripRole.self, value: .trailing)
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

private enum StripRole: LayoutValueKey {
    case avatar, identity, meter, trailing
    static let defaultValue = StripRole.meter
}

/// Avatar, identity, meter and actions on one line when they fit; otherwise the meter
/// moves to a second line under the others.
private struct StripLayout: Layout {
    let spacing: CGFloat = 16
    let identityWidth: CGFloat = 210
    let meterMinWidth: CGFloat = 140
    let lineGap: CGFloat = 10

    private struct Parts {
        var avatar: LayoutSubview?
        var identity: LayoutSubview?
        var meter: LayoutSubview?
        var trailing: LayoutSubview?
    }

    private func parts(_ subviews: Subviews) -> Parts {
        var p = Parts()
        for view in subviews {
            switch view[StripRole.self] {
            case .avatar: p.avatar = view
            case .identity: p.identity = view
            case .meter: p.meter = view
            case .trailing: p.trailing = view
            }
        }
        return p
    }

    private func fixedWidth(_ view: LayoutSubview?) -> CGFloat {
        guard let view else { return 0 }
        let w = view.sizeThatFits(.unspecified).width
        return w > 0 ? w : 0
    }

    private func wide(_ p: Parts, width: CGFloat) -> Bool {
        let trailing = fixedWidth(p.trailing)
        let used = fixedWidth(p.avatar) + identityWidth + meterMinWidth + trailing + spacing * (trailing > 0 ? 3 : 2)
        return used <= width
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let p = parts(subviews)
        let width = proposal.width ?? (fixedWidth(p.avatar) + identityWidth + meterMinWidth * 2 + fixedWidth(p.trailing) + spacing * 3)
        return CGSize(width: width, height: frames(p, width: width).map(\.frame.maxY).max() ?? 0)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        for (view, frame) in frames(parts(subviews), width: bounds.width) {
            view.place(at: CGPoint(x: bounds.minX + frame.minX, y: bounds.minY + frame.minY),
                       proposal: ProposedViewSize(frame.size))
        }
    }

    private func frames(_ p: Parts, width: CGFloat) -> [(view: LayoutSubview, frame: CGRect)] {
        let avatarSize = p.avatar?.sizeThatFits(.unspecified) ?? .zero
        let trailingSize = p.trailing?.sizeThatFits(.unspecified) ?? .zero
        let trailingGap = trailingSize.width > 0 ? spacing : 0
        var out: [(LayoutSubview, CGRect)] = []
        if wide(p, width: width) {
            let meterWidth = width - avatarSize.width - identityWidth - trailingSize.width - spacing * 2 - trailingGap
            let identityHeight = p.identity?.sizeThatFits(ProposedViewSize(width: identityWidth, height: nil)).height ?? 0
            let meterHeight = p.meter?.sizeThatFits(ProposedViewSize(width: meterWidth, height: nil)).height ?? 0
            let height = max(avatarSize.height, identityHeight, meterHeight, trailingSize.height)
            var x: CGFloat = 0
            func put(_ view: LayoutSubview?, _ size: CGSize) {
                guard let view else { return }
                out.append((view, CGRect(x: x, y: (height - size.height) / 2, width: size.width, height: size.height)))
                x += size.width + spacing
            }
            put(p.avatar, avatarSize)
            put(p.identity, CGSize(width: identityWidth, height: identityHeight))
            put(p.meter, CGSize(width: meterWidth, height: meterHeight))
            put(p.trailing, trailingSize)
        } else {
            let gap: CGFloat = 12
            let identityWidth = max(0, width - avatarSize.width - trailingSize.width - gap - (trailingSize.width > 0 ? gap : 0))
            let identityHeight = p.identity?.sizeThatFits(ProposedViewSize(width: identityWidth, height: nil)).height ?? 0
            let row = max(avatarSize.height, identityHeight, trailingSize.height)
            if let a = p.avatar { out.append((a, CGRect(x: 0, y: (row - avatarSize.height) / 2, width: avatarSize.width, height: avatarSize.height))) }
            if let i = p.identity {
                out.append((i, CGRect(x: avatarSize.width + gap, y: (row - identityHeight) / 2, width: identityWidth, height: identityHeight)))
            }
            if let t = p.trailing, trailingSize.width > 0 {
                out.append((t, CGRect(x: width - trailingSize.width, y: (row - trailingSize.height) / 2,
                                      width: trailingSize.width, height: trailingSize.height)))
            }
            if let m = p.meter {
                let h = m.sizeThatFits(ProposedViewSize(width: width, height: nil)).height
                out.append((m, CGRect(x: 0, y: row + lineGap, width: width, height: h)))
            }
        }
        return out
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

    /// Strips get smaller when this many people or more are on the page.
    static func compact(people: Int) -> Bool { people > 4 }

    /// Talking: loud enough to light the strip's border.
    static let talkingDB: Float = -30
}
