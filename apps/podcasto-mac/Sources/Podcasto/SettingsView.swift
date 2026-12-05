import AppKit
import PodcastoKit
import SwiftUI

struct SettingsView: View {
    @ObservedObject var model: StudioModel
    @ObservedObject var merge: MergeModel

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
            Picker("Karışım ses yüksekliği", selection: $merge.lufsTarget) {
                ForEach(MergeModel.lufsChoices, id: \.self) { value in
                    Text("\(Int(value)) LUFS").tag(value)
                }
            }
            Picker("Tepe sınırı", selection: $merge.truePeakTarget) {
                ForEach([-1.0, -1.5, -2.0], id: \.self) { value in
                    Text(String(format: "%.1f dBTP", value).replacingOccurrences(of: ".", with: ",")).tag(value)
                }
            }
            Text("Birleştirmenin yazdığı karisim.wav bu hedefe göre ayarlanır. Tek tek izlere dokunulmaz. Podcast platformları için -16 LUFS yaygındır, yayın için -23 LUFS.")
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
