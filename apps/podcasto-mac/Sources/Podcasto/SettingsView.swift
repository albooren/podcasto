import AppKit
import PodcastoKit
import SwiftUI

struct SettingsView: View {
    @ObservedObject var model: StudioModel

    var body: some View {
        Form {
            LabeledContent("Kayıt klasörü") {
                HStack {
                    Text(model.sessionsRoot.path)
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .frame(maxWidth: 280, alignment: .leading)
                    Button("Değiştir…") { choose() }
                        .disabled(model.isRecording)
                    Button("Göster") { reveal(model.sessionsRoot) }
                }
            }
            Text("Her kayıt bu klasörde \"tarih saat bölüm adı\" adlı bir klasöre yazılır.")
                .font(.caption)
                .foregroundStyle(.secondary)
        }
        .padding(20)
        .frame(width: 560)
    }

    private func choose() {
        let panel = NSOpenPanel()
        panel.canChooseDirectories = true
        panel.canChooseFiles = false
        panel.canCreateDirectories = true
        panel.prompt = "Seç"
        panel.directoryURL = model.sessionsRoot
        if panel.runModal() == .OK, let url = panel.url {
            model.sessionsRoot = url
            model.scanInterrupted()
        }
    }
}
