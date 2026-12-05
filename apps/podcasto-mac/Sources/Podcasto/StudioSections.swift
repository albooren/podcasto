import AppKit
import PodcastoKit
import SwiftUI

/// "Bu Mac": this Mac's channels as strips, with the input picker in the section title.
struct LocalChannels: View {
    @ObservedObject var model: StudioModel

    private var compact: Bool { model.labels.count > 4 }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 8) {
                SectionTitle(text: "Bu Mac")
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
                    .buttonStyle(.secondary)
                    .help("Ses girişlerini yeniden tara")
                }
            }
            if model.channelCount == 0 && !model.isRecording {
                Text("Ses girişi bulunamadı. Mikrofonu veya ses kartını bağlayıp yeniden deneyin.")
                    .foregroundStyle(Theme.muted)
                Button("Yeniden tara") { model.refreshDevices() }.buttonStyle(.secondary)
            }
            ForEach(Array(model.labels.indices), id: \.self) { index in
                strip(index)
            }
        }
    }

    private func strip(_ index: Int) -> some View {
        let reading = model.meters.indices.contains(index) ? model.meters[index] : MeterReading()
        let recorded = model.recordChannels.indices.contains(index) ? model.recordChannels[index] : true
        let name = model.channelTitle(index)
        let named = name != "Kanal \(index + 1)"
        let device = model.isRecording ? model.recordingDevice : (model.selectedDevice ?? "")
        return PersonStrip(
            initial: named ? StripStyle.initial(name) : "\(index + 1)", tint: StripStyle.tint(index), name: name,
            subtitle: named ? "Kanal \(index + 1)" + (device.isEmpty ? "" : " · \(device)") : (device.isEmpty ? "Adsız kanal" : device),
            border: model.isRecording && reading.level > StripStyle.talkingDB ? Theme.ok : .white.opacity(0.06),
            compact: compact
        ) {
            if model.isRecording {
                StripTag(recorded ? "Kayıtta" : "Kaydedilmiyor", recorded ? Color(hex: 0xFF6B6E) : Theme.muted)
            } else {
                Toggle("Kayda dahil", isOn: Binding(
                    get: { recorded },
                    set: { if model.recordChannels.indices.contains(index) { model.recordChannels[index] = $0 } }
                ))
                .toggleStyle(.checkbox)
                .font(.system(size: 12, weight: .semibold))
                TextField("Ad (ör. Sen)", text: Binding(
                    get: { model.labels.indices.contains(index) ? model.labels[index] : "" },
                    set: { if model.labels.indices.contains(index) { model.labels[index] = $0 } }
                ))
                .textFieldStyle(.roundedBorder)
                .frame(width: 110)
                .disabled(!recorded)
            }
        } meter: {
            StripMeter(reading: reading, height: compact ? 12 : 20, dimmed: !recorded)
        } trailing: {
            EmptyView()
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Kanal \(index + 1), \(name)")
    }
}

/// "Konuklar": every guest of the open room as a strip with their controls.
struct GuestStrips: View {
    @ObservedObject var room: RoomModel
    let compact: Bool

    var body: some View {
        let waiting = room.guests.filter { $0.badge == .waiting }.count
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                SectionTitle(text: "Konuklar")
                Spacer()
                if waiting > 0 {
                    Text("\(waiting) kişi bekliyor").font(.system(size: 12, weight: .bold)).foregroundStyle(Theme.warn)
                }
            }
            if let message = room.errorMessage {
                Text(message).foregroundStyle(Theme.warn).font(.system(size: 12))
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let note = room.liveAudioNote {
                Label(note, systemImage: "headphones").foregroundStyle(Theme.warn).font(.system(size: 12))
                    .fixedSize(horizontal: false, vertical: true)
            }
            if room.guests.isEmpty {
                Text("Henüz kimse bağlanmadı. Davet bağlantısını gönderin.")
                    .foregroundStyle(Theme.muted)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(14)
                    .background(Theme.panel, in: RoundedRectangle(cornerRadius: 12))
            }
            ForEach(Array(room.guests.enumerated()), id: \.element.id) { index, guest in
                strip(guest, index: index)
            }
        }
    }

    private func strip(_ guest: GuestRow, index: Int) -> some View {
        let name = guest.name.isEmpty ? "Konuk \(guest.id)" : guest.name
        let reading = StripStyle.reading(peak: guest.level)
        let waiting = guest.badge == .waiting
        return PersonStrip(
            initial: StripStyle.initial(name), tint: StripStyle.tint(index + 2), name: name,
            subtitle: subtitle(guest),
            border: waiting ? Theme.warn : reading.level > StripStyle.talkingDB ? Theme.ok : .white.opacity(0.06),
            compact: compact
        ) {
            if guest.muted { StripTag("Susturuldu", Theme.warn) }
            if let video = guest.video { StripTag("Görüntü: \(video)", Theme.live) }
            if let transfer = guest.transfer { transferTag(transfer) }
        } meter: {
            if waiting {
                Text("Kabul edene kadar sesi gelmez")
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.muted)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 12)
                    .frame(height: 24)
                    .background(Color(hex: 0x1A1B1E), in: RoundedRectangle(cornerRadius: 7))
            } else {
                StripMeter(reading: reading, height: compact ? 12 : 20, dimmed: guest.muted)
            }
        } trailing: {
            if waiting {
                Button("Reddet") { room.reject(guest.id) }.buttonStyle(.secondary)
                Button("Kabul et") { room.admit(guest.id) }
                    .buttonStyle(AdmitButtonStyle())
            } else {
                Button {
                    room.mute(guest.id)
                } label: {
                    Label("Sustur", systemImage: "mic.slash")
                }
                .buttonStyle(.secondary)
                .disabled(guest.muted)
                .help("Konuk sesini kendisi açabilir")
                Button("Çıkar") { room.remove(guest.id) }
                    .buttonStyle(.secondary)
                    .help("Konuğun kayıtları kendi Mac'inde kalır")
            }
        }
    }

    private func subtitle(_ guest: GuestRow) -> String {
        switch guest.badge {
        case .waiting: "Katılmak istiyor"
        case .connected: "Bağlı"
        case .recording(let elapsed): "Kendi Mac'inde kaydediyor · \(elapsed)"
        case .finished: "Kayıt bitti"
        case .failed(let reason): "Kayıt sorunu: \(reason)"
        case .offline(let since): "Bağlantı koptu · son sinyal \(since.formatted(date: .omitted, time: .standard))"
        }
    }

    @ViewBuilder private func transferTag(_ transfer: GuestRow.Transfer) -> some View {
        switch transfer {
        case .receiving(let bytes): StripTag("\(size(bytes)) geldi", Theme.live)
        case .audioDone(let bytes): StripTag("Ses geldi ✓ · görüntü \(size(bytes))", Theme.live)
        case .videoMissing: StripTag("Ses geldi ✓ · görüntü gelmedi", Theme.warn)
        case .done: StripTag("Dosyalar geldi ✓", Theme.ok)
        case .refused(let reason): StripTag(reason, Theme.warn)
        }
    }

    private func size(_ bytes: UInt64) -> String {
        ByteCountFormatter.string(fromByteCount: Int64(bytes), countStyle: .file)
    }
}

struct AdmitButtonStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.system(size: 13, weight: .bold))
            .padding(.horizontal, 14)
            .frame(height: 30)
            .background(Theme.ok.opacity(configuration.isPressed ? 0.8 : 1), in: RoundedRectangle(cornerRadius: 7))
            .foregroundStyle(Color(hex: 0x0E2418))
    }
}

/// The invite in the studio: large while nobody has started recording, one line during
/// the take, and "Odayı aç" when the room is closed. Address settings stay on the
/// "Konuk davet et" page.
struct InviteCard: View {
    @ObservedObject var room: RoomModel
    @ObservedObject var studio: StudioModel
    @ObservedObject var nav: NavigationModel
    @State private var confirmClose = false
    @State private var copied = false

    var body: some View {
        Group {
            if !room.isOpen {
                closed
            } else if studio.isRecording {
                slim
            } else {
                open
            }
        }
        .alert("Konuk dosyaları henüz gelmedi", isPresented: $confirmClose) {
            Button("Vazgeç", role: .cancel) {}
            Button("Yine de kapat", role: .destructive) { room.closeRoom(for: studio) }
        } message: {
            Text("Oda kapanırsa aktarım yarım kalır. Konukların kayıtları kendi Mac'lerinde durur.")
        }
    }

    private var closed: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("Konuk davet et").font(.system(size: 18, weight: .heavy))
            Text("Uzaktaki konuklar bağlantıyla Podcasto'dan katılır; her biri kendi Mac'inde kaydeder.")
                .foregroundStyle(Theme.muted)
                .fixedSize(horizontal: false, vertical: true)
            if let message = room.errorMessage {
                Label(message, systemImage: "exclamationmark.triangle.fill")
                    .foregroundStyle(Theme.warn)
                    .font(.system(size: 12))
                    .fixedSize(horizontal: false, vertical: true)
            }
            Button {
                room.openRoom(for: studio)
            } label: {
                Label("Odayı aç", systemImage: "person.2.fill")
            }
            .buttonStyle(.header)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .panel()
    }

    private var open: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("Konuk davet et").font(.system(size: 18, weight: .heavy))
            Text("Bağlantıyı gönder. Konuk kendi Mac'inde Podcasto ile katılır; sen kabul edince odaya girer.")
                .foregroundStyle(Color(hex: 0xC9D6FF))
                .fixedSize(horizontal: false, vertical: true)
            Text(room.link)
                .font(.system(size: 12, design: .monospaced))
                .lineLimit(1)
                .truncationMode(.middle)
                .textSelection(.enabled)
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(Color(hex: 0x141B2E), in: RoundedRectangle(cornerRadius: 8))
            HStack(spacing: 8) {
                Button {
                    copyLink()
                } label: {
                    Label(copied ? "Kopyalandı" : "Bağlantıyı kopyala", systemImage: copied ? "checkmark" : "doc.on.doc")
                }
                .buttonStyle(InviteButtonStyle())
                Button("Adres…") { nav.page = .invite }
                    .buttonStyle(.secondary)
                    .help("Bağlantıdaki adresi değiştir (Tailscale, yönlendirilmiş port)")
                Spacer(minLength: 0)
                Button("Odayı kapat") {
                    if room.hasPendingTransfers { confirmClose = true } else { room.closeRoom(for: studio) }
                }
                .buttonStyle(.secondary)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(16)
        .background(Color(hex: 0x1F2A44), in: RoundedRectangle(cornerRadius: 12))
        .overlay(RoundedRectangle(cornerRadius: 12).stroke(Theme.live, lineWidth: 1.5))
    }

    private var slim: some View {
        HStack(spacing: 8) {
            SectionTitle(text: "Davet")
            Text(room.link)
                .font(.system(size: 11, design: .monospaced))
                .foregroundStyle(Theme.muted)
                .lineLimit(1)
                .truncationMode(.middle)
            Button(copied ? "Kopyalandı" : "Kopyala") { copyLink() }.buttonStyle(.secondary)
        }
        .panel()
    }

    private func copyLink() {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(room.link, forType: .string)
        copied = true
        Task {
            try? await Task.sleep(for: .seconds(2))
            copied = false
        }
    }
}

struct InviteButtonStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.system(size: 13, weight: .bold))
            .padding(.horizontal, 12)
            .frame(height: 30)
            .background(Theme.live.opacity(configuration.isPressed ? 0.8 : 1), in: RoundedRectangle(cornerRadius: 7))
            .foregroundStyle(Color(hex: 0x0E1424))
    }
}

extension RoomModel {
    /// Opens the room under the studio's title and links the studio's takes to it.
    func openRoom(for studio: StudioModel) {
        open(title: studio.title.trimmingCharacters(in: .whitespacesAndNewlines))
        if isOpen { studio.room = self }
    }

    func closeRoom(for studio: StudioModel) {
        studio.room = nil
        close()
    }
}

/// Before the take: what is ready and what is not, from what the app knows.
struct ReadyChecklist: View {
    @ObservedObject var model: StudioModel
    @ObservedObject var room: RoomModel

    private enum State { case ok, warn, off }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            SectionTitle(text: "Kayda hazır mı?").padding(.bottom, 6)
            ForEach(Array(rows.enumerated()), id: \.offset) { _, row in
                HStack(spacing: 12) {
                    Image(systemName: row.state == .ok ? "checkmark.circle.fill" : row.state == .warn ? "exclamationmark.circle.fill" : "minus.circle")
                        .font(.system(size: 18))
                        .foregroundStyle(row.state == .ok ? Theme.ok : row.state == .warn ? Theme.warn : Theme.muted)
                    Text(row.title).font(.system(size: 15, weight: .bold))
                    Spacer()
                    Text(row.detail).foregroundStyle(Theme.muted).multilineTextAlignment(.trailing)
                }
                .padding(.vertical, 9)
                .overlay(alignment: .top) { Divider().overlay(.white.opacity(0.06)) }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .panel()
    }

    private var rows: [(title: String, detail: String, state: State)] {
        let recorded = model.recordChannels.filter { $0 }.count
        let input: (String, String, State) = model.channelCount == 0
            ? ("Giriş", "Ses girişi yok", .warn)
            : recorded == 0
                ? ("Giriş", "Kaydedilecek kanal seçilmedi", .warn)
                : ("Giriş", "\(recorded) kanal kaydedilecek", .ok)
        let waiting = room.guests.filter { $0.badge == .waiting }.count
        let inRoom = room.guests.count - waiting
        let guests: (String, String, State) = !room.isOpen
            ? ("Konuklar", "Oda kapalı", .off)
            : waiting > 0
                ? ("Konuklar", "\(inRoom) bağlı · \(waiting) bekliyor", .warn)
                : ("Konuklar", inRoom == 0 ? "Henüz kimse yok" : "\(inRoom) bağlı", inRoom == 0 ? .off : .ok)
        let cameras: (String, String, State) = model.videoPreset == .off
            ? ("Kameralar", "Görüntü kaydı kapalı", .off)
            : model.takeRecordsVideo
                ? ("Kameralar", "\(model.recordedCameraCount) kamera · \(model.videoPreset.title)", .ok)
                : ("Kameralar", "Hiçbir kamera kayda dahil değil", .warn)
        let disk: (String, String, State) = model.diskLeft.map { ("Disk", "\($0) yer var", .ok) } ?? ("Disk", "Bilinmiyor", .off)
        return [input, guests, cameras, disk]
    }
}

/// During the take: everyone's level over the last five minutes, markers as flags.
struct HistoryCard: View {
    @ObservedObject var model: StudioModel

    var body: some View {
        let lanes = model.history.lanes
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                SectionTitle(text: "Son 5 dakika")
                Spacer()
                Text("turuncu bayrak = işaret").font(.system(size: 11)).foregroundStyle(Theme.muted)
            }
            HStack(alignment: .top, spacing: 10) {
                VStack(alignment: .leading, spacing: 0) {
                    ForEach(lanes, id: \.name) { lane in
                        Text(lane.name)
                            .font(.system(size: 12, weight: .bold))
                            .lineLimit(1)
                            .frame(height: laneHeight, alignment: .center)
                    }
                }
                .frame(width: 80, alignment: .leading)
                Canvas { context, size in draw(lanes: lanes, in: &context, size: size) }
                    .frame(height: max(1, CGFloat(lanes.count)) * laneHeight)
                    .accessibilityLabel("Son beş dakikanın ses seviyeleri")
            }
        }
        .panel()
    }

    private let laneHeight: CGFloat = 40

    private func draw(lanes: [LevelHistory.Lane], in context: inout GraphicsContext, size: CGSize) {
        let span = CGFloat(model.history.seconds)
        let step = size.width / span
        for (i, lane) in lanes.enumerated() {
            let mid = laneHeight * (CGFloat(i) + 0.5)
            let color = StripStyle.laneColors[i % StripStyle.laneColors.count]
            let start = span - CGFloat(lane.values.count)
            var path = Path()
            for (j, v) in lane.values.enumerated() where v > 0 {
                let h = max(1, CGFloat(v) * (laneHeight / 2 - 3))
                path.addRect(CGRect(x: (start + CGFloat(j)) * step, y: mid - h, width: max(1, step - 0.5), height: h * 2))
            }
            context.fill(path, with: .color(color))
        }
        guard let now = model.status.map({ Double($0.timelineFrames) / Double(sampleRate) }) else { return }
        for marker in model.markers {
            let at = Double(marker.atFrame) / Double(sampleRate)
            let age = now - at
            guard age >= 0, age <= Double(span) else { continue }
            let x = size.width - CGFloat(age) * step
            context.fill(Path(CGRect(x: x - 1, y: 0, width: 2, height: size.height)), with: .color(Theme.warn))
            context.fill(Path(CGRect(x: x, y: 0, width: 10, height: 8)), with: .color(Theme.warn))
        }
        context.fill(Path(CGRect(x: size.width - 2, y: 0, width: 2, height: size.height)), with: .color(Theme.record))
    }
}
