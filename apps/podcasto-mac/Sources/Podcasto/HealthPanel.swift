import PodcastoKit
import SwiftUI

/// "Kayıt sağlığı": what could make this recording unusable, at a glance.
struct HealthPanel: View {
    @ObservedObject var model: StudioModel

    var body: some View {
        let s = model.status
        VStack(alignment: .leading, spacing: 8) {
            SectionTitle(text: "Kayıt sağlığı")
            row("Disk", model.diskLeft.map { "\($0) yer var" } ?? "—",
                level: (s?.diskSecondsLeft ?? .max) < 1800 ? .warn : .ok)
            if let video = model.videoText {
                row("Görüntü", video, level: videoLevel(video))
            }
            row("Kayıp örnek", s.map { "\($0.droppedFrames)" } ?? "—", level: (s?.droppedFrames ?? 0) > 0 ? .warn : .ok)
            row("Boşluk", s.map { "\($0.gaps)" } ?? "—", level: (s?.gaps ?? 0) > 0 ? .warn : .ok)
            row("Aygıt kesintisi", s.map { "\($0.xruns)" } ?? "—", level: (s?.xruns ?? 0) > 0 ? .warn : .ok)
            if let failure = s?.failure {
                Label(MacState.explain(failure), systemImage: "exclamationmark.octagon.fill")
                    .foregroundStyle(Theme.warn)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let dir = model.sessionDir {
                Text(dir.lastPathComponent)
                    .font(.system(size: 11))
                    .foregroundStyle(Theme.muted)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .help(dir.path)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .panel()
    }

    private enum Level { case ok, warn }

    private var hasData: Bool { model.status != nil }

    /// Green while recording, and after the take when nothing was added to "N kamera".
    private func videoLevel(_ text: String) -> Level {
        if text.hasPrefix("Görüntü kaydediliyor") { return .ok }
        let parts = text.components(separatedBy: " · ")
        return parts.first == "Görüntü kaydedildi" && parts.count <= 2 ? .ok : .warn
    }

    private func row(_ name: String, _ value: String, level: Level) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Circle().fill(!hasData ? Theme.track : level == .ok ? Theme.ok : Theme.warn).frame(width: 7, height: 7)
            Text(name).fixedSize()
            Spacer(minLength: 8)
            Text(value)
                .font(.system(size: 12, design: .monospaced))
                .foregroundStyle(Theme.muted)
                .multilineTextAlignment(.trailing)
                .fixedSize(horizontal: false, vertical: true)
        }
    }
}
