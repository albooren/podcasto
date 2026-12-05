import AVFoundation
import PodcastoKit
import SwiftUI

/// "Davete katıl": green room, then waiting, the call and the end.
struct JoinView: View {
    @ObservedObject var join: JoinModel
    @ObservedObject var studio: StudioModel

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            switch join.phase {
            case .greenRoom: greenRoom
            case .connecting: status("Bağlanılıyor…", detail: join.invite?.title)
            case .waiting: status("Host'un kabul etmesi bekleniyor", detail: join.invite?.title)
            case .inCall: call
            case .ended(let message): ended(message)
            }
            if let message = join.errorMessage {
                Text(message).foregroundStyle(Theme.warn).fixedSize(horizontal: false, vertical: true)
            }
            Spacer(minLength: 0)
        }
        .padding(20)
        .frame(minWidth: 460, minHeight: 420, alignment: .topLeading)
        .background(Theme.window)
        .foregroundStyle(Theme.text)
        .preferredColorScheme(.dark)
        .task {
            join.sessionsRoot = studio.sessionsRoot
            if AVCaptureDevice.authorizationStatus(for: .audio) == .notDetermined {
                _ = await AVCaptureDevice.requestAccess(for: .audio)
            }
            studio.refreshDevices()
            if join.device == nil { join.device = studio.selectedDevice }
            join.startPreview()
            while !Task.isCancelled {
                join.tick()
                try? await Task.sleep(for: .milliseconds(50))
            }
        }
        .onDisappear { join.stopPreview() }
        .alert("Kayıtların henüz host'a ulaşmadı", isPresented: $join.confirmLeave) {
            Button("Kal", role: .cancel) {}
            Button("Yine de ayrıl", role: .destructive) { join.leave(force: true) }
        } message: {
            Text("Ayrılırsan gönderim yarım kalır. Dosyalar bu Mac'te durur; host'a elle gönderebilirsin.")
        }
    }

    private var greenRoom: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Davete katıl").font(.system(size: 20, weight: .semibold))
            TextField("podcasto://join?… bağlantısını yapıştır", text: $join.link)
                .textFieldStyle(.roundedBorder)
            if let error = join.linkError {
                Text(error).foregroundStyle(Theme.warn).font(.system(size: 12))
            } else if let invite = join.invite {
                Text("Bölüm: \(invite.title.isEmpty ? "adsız" : invite.title)").foregroundStyle(Theme.muted)
            }
            TextField("Adın", text: $join.name).textFieldStyle(.roundedBorder)
            Picker("Mikrofon (kayıt)", selection: $join.device) {
                ForEach(studio.devices) { device in
                    Text(device.name).tag(Optional(device.name))
                }
            }
            HStack(spacing: 8) {
                Text("Seviye").foregroundStyle(Theme.muted).font(.system(size: 12))
                LevelBar(level: join.inputLevel)
            }
            Label("Kulaklık tak: hoparlörden gelen ses mikrofonuna karışır.", systemImage: "headphones")
                .foregroundStyle(Theme.muted)
            Toggle(JoinModel.consentText, isOn: $join.consent)
                .toggleStyle(.checkbox)
            Button("Katıl") { join.join() }
                .buttonStyle(.borderedProminent)
                .tint(Theme.ok)
                .disabled(!join.canJoin)
                .keyboardShortcut(.defaultAction)
        }
    }

    private func status(_ title: String, detail: String?) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                ProgressView().controlSize(.small)
                Text(title).font(.system(size: 17, weight: .semibold))
            }
            if let detail, !detail.isEmpty { Text(detail).foregroundStyle(Theme.muted) }
            if join.reconnecting { Text("Bağlantı koptu, yeniden deneniyor…").foregroundStyle(Theme.warn) }
            Button("Vazgeç") { join.leave() }
        }
    }

    private var call: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(join.invite?.title ?? "Oturum").font(.system(size: 20, weight: .semibold))
            if join.reconnecting {
                Label("Bağlantı koptu, yeniden bağlanılıyor. Kaydın sürüyor.", systemImage: "wifi.exclamationmark")
                    .foregroundStyle(Theme.warn)
            }
            HStack(spacing: 8) {
                Circle().fill(join.recordingElapsed == nil ? Theme.track : Theme.record).frame(width: 10, height: 10)
                Text(join.recordingElapsed.map { "Bu Mac'te kayıtta · \($0)" } ?? "Kayıtta değil")
                    .font(.system(size: 14, weight: .semibold))
            }
            if let problem = join.recordingProblem {
                Text(problem).foregroundStyle(Theme.warn)
            }
            if let text = join.transferText {
                Label(text, systemImage: join.transfer?.done == true ? "checkmark.circle.fill" : "arrow.up.circle")
                    .foregroundStyle(join.transfer?.failure != nil ? Theme.warn
                        : join.transfer?.done == true ? Theme.ok : Theme.muted)
            }
            HStack(spacing: 8) {
                Text("Mikrofon").foregroundStyle(Theme.muted).font(.system(size: 12))
                LevelBar(level: join.muted ? 0 : join.inputLevel)
            }
            HStack(spacing: 10) {
                Button {
                    join.toggleMute()
                } label: {
                    Label(join.muted ? "Sesi aç" : "Sustur", systemImage: join.muted ? "mic.slash.fill" : "mic.fill")
                }
                Button("Ayrıl") { join.leave() }
            }
            if join.muted {
                Text("Sesin kapalı; diğerleri seni duymuyor. Kendi kaydın sürüyor.")
                    .foregroundStyle(Theme.muted).font(.system(size: 12))
            }
        }
    }

    private func ended(_ message: String) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Oturum bitti").font(.system(size: 20, weight: .semibold))
            Text(message)
            if let dir = join.recordingDir {
                Button("Kaydı Finder'da göster") { reveal(dir) }
            }
            Button("Yeni davet") { join.reset() }
        }
    }
}

private struct LevelBar: View {
    let level: Float

    var body: some View {
        GeometryReader { geo in
            ZStack(alignment: .leading) {
                RoundedRectangle(cornerRadius: 3).fill(Theme.track)
                RoundedRectangle(cornerRadius: 3).fill(Theme.ok)
                    .frame(width: geo.size.width * CGFloat(min(1, max(0, level))))
            }
        }
        .frame(height: 8)
        .accessibilityLabel("Mikrofon seviyesi")
    }
}
