import AVFoundation
import PodcastoKit
import SwiftUI

/// "Davete katıl" page: green room, then waiting, the call and the end. The guest session
/// is polled by `AppDelegate`, so it keeps running on every page. Mute and leave are in the
/// header while in a session.
struct JoinView: View {
    @ObservedObject var join: JoinModel
    @ObservedObject var studio: StudioModel

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            if let message = join.errorMessage {
                MessageRow(text: message, color: Theme.warn, systemImage: "exclamationmark.triangle.fill") {
                    join.errorMessage = nil
                }
            }
            if let note = join.liveAudioNote {
                Label(note, systemImage: "headphones").foregroundStyle(Theme.warn)
                    .fixedSize(horizontal: false, vertical: true)
            }
            switch join.phase {
            case .greenRoom: JoinForm(join: join, studio: studio)
            case .connecting: waiting("Bağlanılıyor…")
            case .waiting: waiting("Host'un kabul etmesi bekleniyor")
            case .inCall: GuestCall(join: join)
            case .ended(let message): ended(message)
            }
        }
        .frame(maxWidth: .infinity, alignment: .topLeading)
        .task {
            join.sessionsRoot = studio.sessionsRoot
            if AVCaptureDevice.authorizationStatus(for: .audio) == .notDetermined {
                _ = await AVCaptureDevice.requestAccess(for: .audio)
            }
            studio.refreshDevices()
            if join.device == nil { join.device = studio.selectedDevice }
            join.startPreview()
        }
        .onDisappear { join.stopPreview() }
    }

    private func waiting(_ title: String) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 10) {
                ProgressView().controlSize(.small)
                Text(title).font(.system(size: 20, weight: .heavy))
            }
            if let invite = join.invite, !invite.title.isEmpty {
                Text(invite.title).foregroundStyle(Theme.muted)
            }
            if join.reconnecting {
                Text("Bağlantı koptu, yeniden deneniyor…").foregroundStyle(Theme.warn)
            }
            Text("Host seni kabul edene kadar kimse seni duymaz ve kayıt başlamaz.")
                .foregroundStyle(Theme.muted)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(20)
        .background(Theme.panel, in: RoundedRectangle(cornerRadius: 12))
    }

    private func ended(_ message: String) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Oturum bitti").font(.system(size: 20, weight: .heavy))
            Text(message).fixedSize(horizontal: false, vertical: true)
            HStack(spacing: 8) {
                if let dir = join.recordingDir {
                    Button("Kaydı Finder'da göster") { reveal(dir) }.buttonStyle(.secondary)
                }
                Button("Yeni davet") { join.reset() }.buttonStyle(.secondary)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(20)
        .background(Theme.panel, in: RoundedRectangle(cornerRadius: 12))
    }
}

/// Before joining: the link, your name, your microphone, what you agree to, your camera.
private struct JoinForm: View {
    @ObservedObject var join: JoinModel
    @ObservedObject var studio: StudioModel
    @FocusState private var linkFocused: Bool

    var body: some View {
        HStack(alignment: .top, spacing: 20) {
            VStack(alignment: .leading, spacing: 14) {
                link
                SectionTitle(text: "Sen")
                PersonStrip(
                    initial: StripStyle.initial(join.name.isEmpty ? "?" : join.name), tint: StripStyle.tint(2),
                    name: join.name.isEmpty ? "Adın" : join.name,
                    subtitle: join.device ?? "Mikrofon seçilmedi",
                    border: join.inputLevel > 0.03 ? Theme.ok : .white.opacity(0.06)
                ) {
                    EmptyView()
                } meter: {
                    StripMeter(reading: StripStyle.reading(peak: join.inputLevel))
                } trailing: {
                    Picker("Mikrofon", selection: $join.device) {
                        ForEach(studio.devices) { device in
                            Text(device.name).tag(Optional(device.name))
                        }
                    }
                    .labelsHidden()
                    .frame(width: 190)
                }
                Label("Kulaklık tak: hoparlörden gelen ses mikrofonuna karışır.", systemImage: "headphones")
                    .foregroundStyle(Theme.muted)
                consents
            }
            .frame(maxWidth: .infinity)
            VStack(alignment: .leading, spacing: 14) {
                SectionTitle(text: "Kameran")
                camera
                Text("Host seni kabul edene kadar kimse seni duymaz ve kayıt başlamaz. Kaydı host başlatır ve durdurur.")
                    .foregroundStyle(Color(hex: 0xC9CACE))
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .panel()
                Button {
                    join.join()
                } label: {
                    Text("Katıl").frame(maxWidth: .infinity)
                }
                .buttonStyle(JoinButtonStyle())
                .disabled(!join.canJoin)
                .keyboardShortcut(.defaultAction)
            }
            .frame(width: 340)
        }
        .onAppear { if join.link.isEmpty { linkFocused = true } }
    }

    private var link: some View {
        VStack(alignment: .leading, spacing: 12) {
            field("Davet bağlantısı") {
                TextField("podcasto://join?… bağlantısını yapıştır", text: $join.link)
                    .font(.system(size: 14, design: .monospaced))
                    .focused($linkFocused)
            }
            if let error = join.linkError {
                Label(error, systemImage: "exclamationmark.triangle.fill").foregroundStyle(Theme.warn)
            } else if let invite = join.invite {
                HStack(spacing: 10) {
                    Image(systemName: "checkmark.circle.fill").foregroundStyle(Theme.ok).font(.system(size: 18))
                    VStack(alignment: .leading, spacing: 2) {
                        Text(invite.title.isEmpty ? "Adsız bölüm" : invite.title).font(.system(size: 15, weight: .heavy))
                        Text("Host: \(invite.addrs.joined(separator: ", "))").font(.system(size: 12)).foregroundStyle(Color(hex: 0x9FD9B8))
                    }
                }
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(Color(hex: 0x1A2A22), in: RoundedRectangle(cornerRadius: 8))
            }
            field("Adın") {
                TextField("Ör. Mert", text: $join.name).font(.system(size: 15, weight: .semibold))
            }
        }
        .panel()
    }

    private func field<F: View>(_ label: String, @ViewBuilder _ content: () -> F) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(label).font(.system(size: 12, weight: .bold)).foregroundStyle(Theme.muted)
            content()
                .textFieldStyle(.plain)
                .padding(.horizontal, 12)
                .frame(height: 38)
                .background(Color(hex: 0x1A1B1E), in: RoundedRectangle(cornerRadius: 8))
                .overlay(RoundedRectangle(cornerRadius: 8).stroke(Theme.track, lineWidth: 1))
        }
    }

    private var consents: some View {
        VStack(alignment: .leading, spacing: 0) {
            consent(JoinModel.consentText, detail: "Bağlantı kopsa da kayıt sürer.", isOn: $join.consent)
            Divider().overlay(.white.opacity(0.06))
            consent(JoinModel.videoConsentText, detail: "Host daha düşük bir sınır koyduysa onunla kaydedilir.",
                    isOn: Binding(get: { join.videoConsent }, set: { on in Task { await join.setVideoConsent(on) } }))
        }
        .panel()
    }

    private func consent(_ title: String, detail: String, isOn: Binding<Bool>) -> some View {
        Toggle(isOn: isOn) {
            VStack(alignment: .leading, spacing: 2) {
                Text(title).font(.system(size: 14, weight: .bold)).fixedSize(horizontal: false, vertical: true)
                Text(detail).font(.system(size: 12)).foregroundStyle(Theme.muted)
            }
        }
        .toggleStyle(.checkbox)
        .padding(.vertical, 10)
    }

    @ViewBuilder private var camera: some View {
        if join.videoConsent {
            ZStack {
                Color.black
                if let session = join.video.previewSession {
                    CameraPreview(session: session)
                } else {
                    Text("Kamera açılıyor…").foregroundStyle(Theme.muted)
                }
            }
            .aspectRatio(16 / 9, contentMode: .fit)
            .clipShape(RoundedRectangle(cornerRadius: 10))
            VStack(spacing: 8) {
                Picker("Kamera", selection: $join.cameraID) {
                    Text("Sistem varsayılanı").tag(String?.none)
                    ForEach(join.video.cameras()) { Text($0.name).tag(Optional($0.id)) }
                }
                Picker("Kalite", selection: $join.videoPreset) {
                    Text("4K").tag(VideoPreset.fourK)
                    Text("1080p").tag(VideoPreset.hd1080)
                }
            }
            .panel()
        } else {
            VStack(spacing: 8) {
                Image(systemName: "video.slash").font(.system(size: 22))
                Text("Görüntü kaydı kapalı. Açmak için soldaki görüntü kutusunu işaretle.")
                    .multilineTextAlignment(.center)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .foregroundStyle(Theme.muted)
            .padding(16)
            .frame(maxWidth: .infinity)
            .aspectRatio(16 / 9, contentMode: .fit)
            .background(.black, in: RoundedRectangle(cornerRadius: 10))
        }
        if let text = join.videoText {
            Text(text).foregroundStyle(Theme.warn).font(.system(size: 12))
        }
        if let reason = join.joinBlockedReason {
            Label(reason, systemImage: "record.circle").foregroundStyle(Theme.warn)
                .fixedSize(horizontal: false, vertical: true)
        }
    }
}

/// In the call: you, the others, what has reached the host, and your camera.
private struct GuestCall: View {
    @ObservedObject var join: JoinModel

    var body: some View {
        HStack(alignment: .top, spacing: 20) {
            VStack(alignment: .leading, spacing: 12) {
                SectionTitle(text: "Sen")
                PersonStrip(
                    initial: StripStyle.initial(join.name), tint: StripStyle.tint(2), name: join.name,
                    subtitle: join.device ?? "Mikrofon",
                    border: !join.muted && join.inputLevel > 0.03 ? Theme.ok : .white.opacity(0.06)
                ) {
                    if join.recordingElapsed != nil {
                        StripTag("Ses kaydediliyor", Color(hex: 0xFF6B6E))
                    } else {
                        StripTag("Kaydı host başlatır", Theme.muted)
                    }
                    if join.muted { StripTag("Sesin kapalı", Theme.warn) }
                } meter: {
                    StripMeter(reading: StripStyle.reading(peak: join.muted ? 0 : join.inputLevel), dimmed: join.muted)
                } trailing: {
                    EmptyView()
                }
                if join.muted {
                    Text("Sesin kapalı; diğerleri seni duymuyor. Kendi kaydın sürüyor.")
                        .foregroundStyle(Theme.muted).font(.system(size: 12))
                }
                if let problem = join.recordingProblem {
                    Label(problem, systemImage: "exclamationmark.octagon.fill").foregroundStyle(Theme.warn)
                        .fixedSize(horizontal: false, vertical: true)
                }
                if join.reconnecting {
                    Label("Bağlantı koptu, yeniden bağlanılıyor. Kaydın sürüyor.", systemImage: "wifi.exclamationmark")
                        .foregroundStyle(Theme.warn)
                }
                SectionTitle(text: "Odadakiler").padding(.top, 6)
                ForEach(Array(join.peers.enumerated()), id: \.element.id) { index, peer in
                    peerStrip(peer, index: index)
                }
                TransferCard(join: join)
            }
            .frame(maxWidth: .infinity)
            VStack(alignment: .leading, spacing: 12) {
                SectionTitle(text: "Kameran")
                ownCamera
            }
            .frame(width: 340)
        }
    }

    private func peerStrip(_ peer: Peer, index: Int) -> some View {
        let reading = StripStyle.reading(peak: peer.level)
        return PersonStrip(
            initial: StripStyle.initial(peer.name), tint: StripStyle.tint(peer.isHost ? 0 : index + 3), name: peer.name,
            subtitle: (peer.isHost ? "Host" : "Konuk") + (peer.connected ? "" : " · bağlantı koptu"),
            border: reading.level > StripStyle.talkingDB ? Theme.ok : .white.opacity(0.06)
        ) {
            StripTag("Canlı ses", Theme.live)
            if peer.muted { StripTag("Susturuldu", Theme.warn) }
        } meter: {
            StripMeter(reading: reading, dimmed: !peer.connected)
        } trailing: {
            EmptyView()
        }
    }

    @ViewBuilder private var ownCamera: some View {
        if let session = join.video.previewSession {
            CameraPreview(session: session)
                .aspectRatio(16 / 9, contentMode: .fit)
                .background(.black)
                .clipShape(RoundedRectangle(cornerRadius: 10))
                .overlay(alignment: .topTrailing) {
                    if join.recordingElapsed != nil {
                        Text("KAYITTA").font(.system(size: 11, weight: .heavy))
                            .padding(.horizontal, 7).padding(.vertical, 3)
                            .background(Theme.record, in: RoundedRectangle(cornerRadius: 5))
                            .padding(8)
                    }
                }
        } else {
            Text(join.videoConsent
                 ? "Kamera kayıt başlayınca açılır."
                 : join.recordingElapsed != nil ? "Görüntü kaydı kapalı; yalnızca sesin kaydediliyor."
                 : "Görüntü kaydı kapalı; kayıtta yalnızca sesin alınır.")
                .foregroundStyle(Theme.muted)
                .frame(maxWidth: .infinity, alignment: .leading)
                .panel()
        }
        if let text = join.videoText {
            VStack(alignment: .leading, spacing: 8) {
                Label(text, systemImage: "video").foregroundStyle(Theme.muted).fixedSize(horizontal: false, vertical: true)
                if text.hasPrefix("Görüntün kaydediliyor") {
                    Button("Görüntü kaydını durdur") { Task { await join.withdrawVideo() } }
                        .buttonStyle(.secondary)
                }
            }
        }
    }
}

/// "Host'a gönderim": the audio and the video on their way to the host.
private struct TransferCard: View {
    @ObservedObject var join: JoinModel

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                SectionTitle(text: "Host'a gönderim")
                Spacer()
                Text("kayıt sürerken parça parça gider").font(.system(size: 11)).foregroundStyle(Theme.muted)
            }
            if let t = join.transfer {
                bar("Ses", done: t.audioDone || t.done, failed: t.failure != nil && !t.audioDone && !t.done,
                    acked: t.ackedBytes, total: t.totalBytes)
                if t.videoTotalBytes > 0 {
                    bar("Görüntü", done: t.done, failed: t.failure != nil && !t.done,
                        acked: t.videoAckedBytes, total: t.videoTotalBytes)
                }
                if let text = join.transferText {
                    Text(text)
                        .foregroundStyle(t.failure != nil ? Theme.warn : t.done ? Theme.ok : Theme.muted)
                        .font(.system(size: 12))
                }
            } else {
                Text("Kayıt başlayınca dosyaların host'a gönderilmeye başlar.")
                    .foregroundStyle(Theme.muted)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .panel()
    }

    private func bar(_ label: String, done: Bool, failed: Bool, acked: UInt64, total: UInt64) -> some View {
        let fraction = done ? 1 : total == 0 ? 0 : min(1, Double(acked) / Double(total))
        return HStack(spacing: 12) {
            Text(label).font(.system(size: 14, weight: .bold)).frame(width: 70, alignment: .leading)
            GeometryReader { geo in
                ZStack(alignment: .leading) {
                    RoundedRectangle(cornerRadius: 4).fill(Color(hex: 0x0B0C0E))
                    RoundedRectangle(cornerRadius: 4).fill(done ? Theme.ok : failed ? Theme.warn : Theme.live)
                        .frame(width: geo.size.width * fraction)
                }
            }
            .frame(height: 12)
            Text(done ? "✓" : failed ? "gönderilemedi" : "%\(Int(fraction * 100)) · \(ByteCountFormatter.string(fromByteCount: Int64(total), countStyle: .file))")
                .font(.system(size: 12, design: .monospaced))
                .foregroundStyle(done ? Theme.ok : failed ? Theme.warn : Theme.muted)
                .frame(width: 120, alignment: .trailing)
        }
        .accessibilityElement(children: .combine)
    }
}

struct JoinButtonStyle: ButtonStyle {
    @Environment(\.isEnabled) private var isEnabled

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.system(size: 17, weight: .heavy))
            .frame(height: 50)
            .background(Theme.live.opacity(configuration.isPressed ? 0.8 : 1), in: RoundedRectangle(cornerRadius: 10))
            .foregroundStyle(Color(hex: 0x0E1424))
            .opacity(isEnabled ? 1 : 0.4)
    }
}
