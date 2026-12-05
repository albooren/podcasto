import PodcastoKit
import SwiftUI

/// "Stüdyo düzeni": who sits at which input, their close camera and consent, the wide
/// camera, and each camera's delay. Saved for the next takes.
struct StudioLayoutView: View {
    @ObservedObject var model: StudioModel
    let dismiss: () -> Void

    private var labels: [String] { model.labels }
    private var cameras: [CameraInfo] { model.availableCameras }

    private func seat(_ i: Int) -> Binding<StudioLayout.Seat> {
        Binding(
            get: { i < model.layout.seats.count ? model.layout.seats[i] : StudioLayout.Seat() },
            set: { newValue in
                var layout = model.layout
                while layout.seats.count <= i { layout.seats.append(StudioLayout.Seat()) }
                layout.seats[i] = newValue
                model.layout = layout
            }
        )
    }

    private func delay(_ id: String) -> Binding<Int> {
        Binding(
            get: { model.layout.delays[id] ?? 0 },
            set: { newValue in
                var layout = model.layout
                layout.delays[id] = min(max(newValue, 0), 1000)
                model.layout = layout
            }
        )
    }

    private func name(_ i: Int) -> String {
        let label = labels[i].trimmingCharacters(in: .whitespaces)
        return label.isEmpty ? "Kanal \(i + 1)" : label
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack {
                Text("Stüdyo düzeni").font(.headline)
                Spacer()
                Button("Bitti", action: dismiss).keyboardShortcut(.defaultAction)
            }
            .padding(16)
            Form {
                Section("Kişiler ve yakın kameralar") {
                    if labels.isEmpty {
                        Text("Önce bir ses girişi seçin; her kanal bir kişidir.").foregroundStyle(.secondary)
                    }
                    ForEach(labels.indices, id: \.self) { i in
                        HStack {
                            Text("Giriş \(i + 1) · \(name(i))").frame(width: 150, alignment: .leading)
                            Picker("Yakın kamera", selection: seat(i).camera) {
                                Text("Yok").tag(String?.none)
                                ForEach(model.availableCameras) { Text($0.name).tag(Optional($0.id)) }
                            }
                            .labelsHidden()
                            Toggle("Görüntü kaydına izin veriyor", isOn: seat(i).consent)
                        }
                    }
                }
                Section("Genel plan") {
                    Picker("Kamera", selection: Binding(
                        get: { model.layout.wide },
                        set: { var l = model.layout; l.wide = $0; model.layout = l }
                    )) {
                        Text("Yok").tag(String?.none)
                        ForEach(model.availableCameras) { Text($0.name).tag(Optional($0.id)) }
                    }
                    Toggle("Genel planı kaydet", isOn: Binding(
                        get: { model.layout.recordWide },
                        set: { var l = model.layout; l.recordWide = $0; model.layout = l }
                    ))
                }
                if !model.plannedCameras.isEmpty {
                    Section("Kamera gecikmesi (HDMI)") {
                        ForEach(model.plannedCameras, id: \.cameraID) { cam in
                            Stepper(value: delay(cam.cameraID), in: 0...1000, step: 10) {
                                Text("\(cam.name): \(model.layout.delays[cam.cameraID] ?? 0) ms")
                            }
                        }
                        Text("Birleştirme her kameranın görüntüsünü bu kadar öne alır. Kameranızın gecikmesini bilmiyorsanız 0 bırakın ve kurguda kontrol edin.")
                            .font(.system(size: 11)).foregroundStyle(.secondary)
                    }
                }
                Section {
                    ForEach(model.layoutWarnings, id: \.self) { warning in
                        Label(warning, systemImage: "exclamationmark.triangle.fill")
                            .foregroundStyle(Theme.warn)
                    }
                    Text(model.videoPreset == .off
                         ? "Görüntü Ayarlar'da kapalı: düzen saklanır, kayıt yalnızca ses olur."
                         : "Kayıtta her kamera ayrı dosyalara yazılır. Birleştirme her kamerayı ayrı bir şeride koyar ve konuşana göre otomatik bir kurgu önerir.")
                        .font(.system(size: 11)).foregroundStyle(.secondary)
                }
            }
            .formStyle(.grouped)
        }
        .frame(width: 620, height: 520)
        .onAppear { model.refreshCameras() }
    }
}
