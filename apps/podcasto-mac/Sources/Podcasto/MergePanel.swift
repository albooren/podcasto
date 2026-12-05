import PodcastoKit
import SwiftUI

/// After a take: merge it with the guests' files into the delivery package.
struct MergePanel: View {
    @ObservedObject var merge: MergeModel
    let dir: URL
    let pendingNames: [String]

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 10) {
                Text("Birleştirme").font(.system(size: 14, weight: .semibold))
                Spacer()
                if merge.isRunning {
                    ProgressView().controlSize(.small)
                    Text(merge.isAbout(dir) ? "Hizalanıyor…" : "Başka bir kayıt birleştiriliyor…")
                        .foregroundStyle(Theme.muted)
                }
                Button(isDone ? "Yeniden birleştir" : "Birleştir") {
                    Task { await merge.run(dir: dir) }
                }
                .buttonStyle(.secondary)
                .disabled(merge.isRunning)
            }
            Text("Konuk kayıtları host'un zaman çizgisine hizalanır; teslim klasörüne eşit uzunlukta izler, karışım (\(Int(merge.lufsTarget)) LUFS) ve işaretler yazılır. Asıl kayıtlar değişmez.")
                .font(.system(size: 11))
                .foregroundStyle(Theme.muted)
            if let warning = merge.pendingWarning(names: pendingNames) {
                Label(warning, systemImage: "hourglass")
                    .font(.system(size: 11))
                    .foregroundStyle(Theme.warn)
            }
            switch merge.state(for: dir) {
            case .done(let report):
                ForEach(merge.lines(for: dir), id: \.self) { line in
                    Text(line).font(.system(size: 12, design: .monospaced))
                }
                if let loudness = merge.loudnessText {
                    Text(loudness).font(.system(size: 12)).foregroundStyle(Theme.muted)
                }
                ForEach(report.problems, id: \.self) { problem in
                    Label(problem, systemImage: "exclamationmark.triangle.fill")
                        .font(.system(size: 11))
                        .foregroundStyle(Theme.warn)
                }
                if let program = merge.programText {
                    Text(program).font(.system(size: 12))
                }
                if report.timeline != nil {
                    Text("proje.fcpxml: izler ve görüntüler tek zaman çizgisinde (Final Cut Pro, DaVinci Resolve). Görüntü dosyaları yerinde kalır; oturum klasörünü taşımayın.")
                        .font(.system(size: 11)).foregroundStyle(Theme.muted)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Button("Teslim klasörünü göster") { reveal(URL(fileURLWithPath: report.dir)) }
                    .buttonStyle(.secondary)
            case .failed(let message):
                Label(message, systemImage: "exclamationmark.octagon.fill").foregroundStyle(Theme.warn)
            case .idle, .running:
                EmptyView()
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .panel()
    }

    private var isDone: Bool {
        if case .done = merge.state(for: dir) { return true }
        return false
    }
}
