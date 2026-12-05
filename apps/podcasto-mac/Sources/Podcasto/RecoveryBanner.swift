import PodcastoKit
import SwiftUI

/// Sessions that were still recording when the app or the Mac stopped.
struct RecoveryBanner: View {
    @ObservedObject var model: StudioModel

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Label("\(model.interrupted.count) kayıt yarım kaldı", systemImage: "bandage.fill")
                .font(.system(size: 13, weight: .semibold))
                .foregroundStyle(Theme.warn)
            Text("Uygulama ya da Mac kayıt sırasında kapandı. Onarım, diskte kalan sesi kurtarır.")
                .foregroundStyle(Theme.muted)
            ForEach(model.interrupted) { session in
                HStack {
                    Text(session.title)
                    Text(formatElapsed(frames: session.framesWritten)).foregroundStyle(Theme.muted)
                    Spacer()
                    Button("Göster") { reveal(URL(fileURLWithPath: session.dir)) }.buttonStyle(.secondary)
                    Button("Onar") { model.repair(session) }.buttonStyle(.secondary)
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .panel()
    }
}
