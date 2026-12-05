import AppKit
import PodcastoKit
import SwiftUI

struct SettingsView: View {
    @ObservedObject var model: StudioModel
    @ObservedObject var merge: MergeModel
    @ObservedObject var updates: UpdateController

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
            Picker("Görüntü (bu Mac)", selection: Binding(get: { model.videoPreset }, set: { model.videoPreset = $0 })) {
                ForEach(VideoPreset.allCases, id: \.self) { Text($0.title).tag($0) }
            }
            .disabled(model.isRecording)
            Picker("Kamera", selection: Binding(get: { model.cameraID }, set: { model.cameraID = $0 })) {
                Text("Sistem varsayılanı").tag(String?.none)
                ForEach(model.video.cameras()) { Text($0.name).tag(Optional($0.id)) }
            }
            .disabled(model.isRecording || model.videoPreset == .off)
            Picker("Konuk görüntüsü en fazla", selection: Binding(get: { model.guestVideoMax }, set: { model.guestVideoMax = $0 })) {
                ForEach(VideoPreset.allCases, id: \.self) { Text($0.title).tag($0) }
            }
            Text("Her Mac kendi kamerasını yerelde, 5 dakikalık parçalar hâlinde kaydeder. 4K kişi başı saatte yaklaşık 13,5 GB, 1080p 4,5 GB tutar. Konuklar görüntüyü ayrıca onaylar; görüntü sesten sonra, kayıt yokken gönderilir.")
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
            LabeledContent("Güncellemeler") {
                HStack {
                    Toggle("Otomatik indir ve kur", isOn: $updates.automaticallyUpdates)
                    Button("Şimdi denetle") { updates.checkForUpdates() }
                }
            }
            Text("Sürüm \(UpdateController.currentVersion). Yeni sürüm günde bir denetlenir, arka planda indirilir ve uygulamadan çıkınca kurulur. Kayıt, görüşme ya da birleştirme sürerken denetlenmez.")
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
