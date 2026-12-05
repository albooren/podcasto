import PodcastoKit
import SwiftUI

struct MarkersPanel: View {
    @ObservedObject var model: StudioModel

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                SectionTitle(text: "İşaretler")
                Spacer()
                Text("⌘M").font(.system(size: 11)).foregroundStyle(Theme.muted)
            }
            if model.markers.isEmpty {
                Text(model.isRecording ? "Önemli anları ⌘M ile işaretleyin." : "Henüz işaret yok.")
                    .foregroundStyle(Theme.muted)
            }
            ForEach(model.markers) { marker in
                HStack(spacing: 8) {
                    Text(formatElapsed(frames: marker.atFrame))
                        .font(.system(size: 12, design: .monospaced))
                        .foregroundStyle(Theme.live)
                    TextField("Not", text: Binding(
                        get: { marker.label },
                        set: { model.renameMarker(index: marker.index, label: $0) }
                    ))
                    .textFieldStyle(.plain)
                    .disabled(!model.isRecording)
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .panel()
    }
}
