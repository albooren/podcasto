import PodcastoKit
import SwiftUI

struct ChannelsPanel: View {
    @ObservedObject var model: StudioModel

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                SectionTitle(text: "Giriş")
                Spacer()
                if model.isRecording {
                    Text(model.recordingDevice).foregroundStyle(Theme.muted)
                } else if PodcastoApp.syntheticChannels != nil {
                    Text("Test sesi (\(model.channelCount) kanal)").foregroundStyle(Theme.muted)
                } else {
                    DevicePicker(model: model)
                    Button {
                        model.refreshDevices()
                    } label: {
                        Image(systemName: "arrow.clockwise")
                    }
                    .buttonStyle(.borderless)
                    .help("Ses girişlerini yeniden tara")
                }
            }
            if model.channelCount == 0 && !model.isRecording {
                Text("Ses girişi bulunamadı. Mikrofonu veya ses kartını bağlayıp yeniden deneyin.")
                    .foregroundStyle(Theme.muted)
                Button("Yeniden tara") { model.refreshDevices() }
            }
            ForEach(Array(model.labels.enumerated()), id: \.offset) { index, _ in
                ChannelStrip(
                    number: index + 1,
                    label: Binding(
                        get: { model.labels.indices.contains(index) ? model.labels[index] : "" },
                        set: { if model.labels.indices.contains(index) { model.labels[index] = $0 } }
                    ),
                    record: Binding(
                        get: { model.recordChannels.indices.contains(index) ? model.recordChannels[index] : true },
                        set: { if model.recordChannels.indices.contains(index) { model.recordChannels[index] = $0 } }
                    ),
                    reading: model.meters.indices.contains(index) ? model.meters[index] : MeterReading(),
                    editable: !model.isRecording
                )
            }
        }
        .panel()
    }
}

private struct DevicePicker: View {
    @ObservedObject var model: StudioModel

    var body: some View {
        Picker("Giriş aygıtı", selection: $model.selectedDevice) {
            ForEach(model.devices) { device in
                Text(device.unavailable == nil ? "\(device.name) · \(device.maxChannels) kanal" : "\(device.name) (kullanılamıyor)")
                    .tag(Optional(device.name))
            }
        }
        .labelsHidden()
        .frame(maxWidth: 300)
    }
}

struct ChannelStrip: View {
    let number: Int
    @Binding var label: String
    @Binding var record: Bool
    let reading: MeterReading
    let editable: Bool

    var body: some View {
        HStack(spacing: 12) {
            Toggle(isOn: $record) {
                Text("Kanal \(number)")
                    .font(.system(size: 12, weight: .medium))
                    .foregroundStyle(Theme.muted)
            }
            .toggleStyle(.checkbox)
            .frame(width: 78, alignment: .leading)
            .disabled(!editable)
            .help(record ? "Bu kanal kaydedilir" : "Bu kanal kaydedilmez")
            TextField("Ad (ör. Sen)", text: $label)
                .textFieldStyle(.roundedBorder)
                .frame(width: 150)
                .disabled(!editable || !record)
            LevelMeter(reading: reading)
                .frame(height: 12)
                .opacity(record ? 1 : 0.4)
            Text(reading.level <= MeterBallistics.floor ? "−∞" : String(format: "%.0f dB", reading.level))
                .font(.system(size: 11, design: .monospaced))
                .foregroundStyle(reading.clipped ? Theme.record : Theme.muted)
                .frame(width: 48, alignment: .trailing)
        }
        .accessibilityElement(children: .combine)
        .accessibilityLabel("Kanal \(number) \(label)\(record ? "" : ", kaydedilmiyor")")
        .accessibilityValue(reading.clipped ? "Kırpılma" : String(format: "%.0f desibel", reading.level))
    }
}

/// Horizontal peak meter, −60…0 dBFS: green, then yellow above −18, red above −6.
struct LevelMeter: View {
    let reading: MeterReading

    private func fraction(_ db: Float) -> CGFloat {
        CGFloat((db - MeterBallistics.floor) / -MeterBallistics.floor).clamped()
    }

    var body: some View {
        GeometryReader { geo in
            let w = geo.size.width
            ZStack(alignment: .leading) {
                RoundedRectangle(cornerRadius: 3).fill(Color(hex: 0x0B0C0E))
                LinearGradient(
                    stops: [
                        .init(color: Theme.ok, location: 0),
                        .init(color: Theme.ok, location: 0.69),
                        .init(color: Theme.meterMid, location: 0.70),
                        .init(color: Theme.meterMid, location: 0.89),
                        .init(color: Theme.record, location: 0.90),
                    ],
                    startPoint: .leading, endPoint: .trailing
                )
                .mask(alignment: .leading) {
                    Rectangle().frame(width: w * fraction(reading.level))
                }
                Rectangle()
                    .fill(.white.opacity(0.85))
                    .frame(width: 2)
                    .offset(x: max(0, w * fraction(reading.hold) - 2))
                    .opacity(reading.hold > MeterBallistics.floor ? 1 : 0)
            }
            .clipShape(RoundedRectangle(cornerRadius: 3))
            .overlay(alignment: .trailing) {
                Circle().fill(reading.clipped ? Theme.record : Theme.track)
                    .frame(width: 8, height: 8)
                    .offset(x: 12)
            }
        }
        .padding(.trailing, 14)
    }
}

extension CGFloat {
    func clamped() -> CGFloat { Swift.min(1, Swift.max(0, self)) }
}
