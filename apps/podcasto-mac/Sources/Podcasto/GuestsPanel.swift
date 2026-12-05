import AppKit
import PodcastoKit
import SwiftUI

/// "Konuklar": the room, its invite link and each guest with their controls.
struct GuestsPanel: View {
    @ObservedObject var room: RoomModel
    @ObservedObject var studio: StudioModel

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                SectionTitle(text: "Konuklar")
                Spacer()
                if room.isOpen {
                    Button("Odayı kapat") {
                        studio.room = nil
                        room.close()
                    }
                    .buttonStyle(.borderless)
                    .disabled(studio.isRecording)
                    .help(studio.isRecording ? "Kayıt sürerken oda kapatılamaz" : "Konukların bağlantısı kesilir")
                }
            }
            if let message = room.errorMessage {
                Text(message).foregroundStyle(Theme.warn).font(.system(size: 12))
                    .fixedSize(horizontal: false, vertical: true)
            }
            if room.isOpen {
                invite
                if room.guests.isEmpty {
                    Text("Henüz kimse bağlanmadı.").foregroundStyle(Theme.muted).font(.system(size: 12))
                }
                ForEach(room.guests) { guest in
                    GuestRowView(guest: guest, room: room)
                }
            } else {
                Text("Uzaktaki konuklar Podcasto ile katılır; her biri kendi Mac'inde kaydeder.")
                    .foregroundStyle(Theme.muted).font(.system(size: 12))
                    .fixedSize(horizontal: false, vertical: true)
                Button("Oda aç") {
                    room.open(title: studio.title.trimmingCharacters(in: .whitespacesAndNewlines))
                    if room.isOpen { studio.room = room }
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .panel()
        .task(id: room.isOpen) {
            while room.isOpen, !Task.isCancelled {
                room.tick(now: Date())
                try? await Task.sleep(for: .milliseconds(50))
            }
        }
    }

    private var invite: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 6) {
                TextField("Adres", text: $room.address)
                    .textFieldStyle(.roundedBorder)
                    .font(.system(size: 12, design: .monospaced))
                    .onSubmit { room.applyAddress() }
                    .help("Bağlantıya yazılacak adres:port. Tailscale ya da yönlendirilmiş port için değiştirin.")
                Button("Uygula") { room.applyAddress() }
            }
            HStack(spacing: 6) {
                Text(room.link)
                    .font(.system(size: 11, design: .monospaced))
                    .foregroundStyle(Theme.muted)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .textSelection(.enabled)
                Button {
                    NSPasteboard.general.clearContents()
                    NSPasteboard.general.setString(room.link, forType: .string)
                } label: {
                    Label("Kopyala", systemImage: "doc.on.doc")
                }
                .help("Davet bağlantısını kopyala")
            }
        }
    }
}

private struct GuestRowView: View {
    let guest: GuestRow
    @ObservedObject var room: RoomModel

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 6) {
                Text(guest.name.isEmpty ? "Konuk \(guest.id)" : guest.name).font(.system(size: 13, weight: .semibold))
                if guest.muted {
                    Image(systemName: "mic.slash.fill").foregroundStyle(Theme.warn).help("Susturuldu")
                }
                Spacer()
                badge
            }
            HStack(spacing: 8) {
                if guest.badge == .waiting {
                    Button("Kabul") { room.admit(guest.id) }
                        .buttonStyle(.borderedProminent).tint(Theme.ok)
                    Button("Reddet") { room.reject(guest.id) }
                } else {
                    Button("Sustur") { room.mute(guest.id) }
                        .disabled(guest.muted)
                        .help("Konuk sesini kendisi açabilir")
                    Button("Çıkar") { room.remove(guest.id) }
                        .help("Konuğun kayıtları kendi Mac'inde kalır")
                }
            }
            .controlSize(.small)
        }
        .padding(8)
        .background(Theme.control, in: RoundedRectangle(cornerRadius: 8))
    }

    @ViewBuilder private var badge: some View {
        switch guest.badge {
        case .waiting: tag("Beklemede", Theme.warn)
        case .connected: tag("Bağlı", Theme.ok)
        case .recording(let elapsed): tag("Kayıtta · \(elapsed)", Theme.record)
        case .finished: tag("Kayıt bitti", Theme.ok)
        case .failed(let reason): tag("Kayıt sorunu", Theme.warn).help(reason)
        case .offline(let since):
            tag("Bağlantı koptu · son sinyal \(since.formatted(date: .omitted, time: .standard))", Theme.warn)
        }
    }

    private func tag(_ text: String, _ color: Color) -> some View {
        Text(text)
            .font(.system(size: 11, weight: .semibold))
            .foregroundStyle(color)
            .lineLimit(1)
    }
}
