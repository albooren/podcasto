import PodcastoKit
import SwiftUI

/// The bar above every page: what is being recorded, for how long, and the one or two
/// things this person can do now. A guest in a session gets the session's controls, not
/// the record button: the host runs the take.
struct HeaderBar: View {
    @ObservedObject var model: StudioModel
    @ObservedObject var room: RoomModel
    @ObservedObject var join: JoinModel
    @State private var showLayout = false

    private var isGuest: Bool { UpdatePolicy.isGuestSession(join.phase) }

    var body: some View {
        HStack(spacing: 16) {
            VStack(alignment: .leading, spacing: 3) {
                status
                if isGuest {
                    Text(join.invite?.title.isEmpty == false ? join.invite!.title : "Davet")
                        .font(.system(size: 24, weight: .heavy))
                        .lineLimit(1)
                } else {
                    TextField("Bölüm adı", text: $model.title)
                        .textFieldStyle(.plain)
                        .font(.system(size: 24, weight: .heavy))
                        .disabled(model.isRecording)
                }
            }
            .frame(minWidth: 200, maxWidth: .infinity, alignment: .leading)
            Text(elapsed)
                .font(.system(size: 34, weight: .bold, design: .monospaced))
                .foregroundStyle(running ? Theme.text : Color(hex: 0x6E7078))
                .accessibilityLabel("Geçen süre \(elapsed)")
                .fixedSize()
            if isGuest && !model.isRecording { guestControls } else { hostControls }
        }
        .padding(.horizontal, 24)
        .padding(.top, 34)
        .padding(.bottom, 14)
        .background(Color(hex: 0x1E1F23))
    }

    private var running: Bool { isGuest ? join.recordingElapsed != nil : model.isRecording }

    private var elapsed: String {
        isGuest ? (join.recordingElapsed ?? "00:00:00") : model.elapsed
    }

    private var status: some View {
        let (text, color) = statusText
        return HStack(spacing: 7) {
            Circle().fill(color).frame(width: 9, height: 9)
            Text(text).font(.system(size: 13, weight: .bold)).lineLimit(1)
        }
        .foregroundStyle(color == Theme.record ? Color(hex: 0xFF6B6E) : color)
        .accessibilityElement(children: .combine)
    }

    private var statusText: (String, Color) {
        if isGuest {
            switch join.phase {
            case .connecting: return ("Bağlanılıyor…", Theme.muted)
            case .waiting: return ("Host'un kabulü bekleniyor", Theme.warn)
            default:
                if join.reconnecting { return ("Bağlantı koptu, yeniden bağlanılıyor; kayıt sürüyor", Theme.warn) }
                return join.recordingElapsed != nil
                    ? ("Kayıt host'ta · bu Mac'te de kaydediliyor", Theme.record)
                    : ("Görüşmede · kaydı host başlatır", Theme.live)
            }
        }
        let guests = room.guests.filter { $0.badge != .waiting }.count
        if model.isRecording {
            let channels = model.meters.count
            return ("Kayıtta · \(channels) kanal" + (guests > 0 ? " · \(guests) konuk" : ""), Theme.record)
        }
        return (room.isOpen ? "Kayıtta değil · oda açık" : "Kayıtta değil", Theme.muted)
    }

    @ViewBuilder private var guestControls: some View {
        Button {
            join.toggleMute()
        } label: {
            Label(join.muted ? "Sesi aç" : "Sustur", systemImage: join.muted ? "mic.slash.fill" : "mic.fill")
        }
        .buttonStyle(.header)
        Button {
            _ = join.leave()
        } label: {
            Text(join.phase == .inCall ? "Ayrıl" : "Vazgeç").foregroundStyle(Color(hex: 0xFF9A9C))
        }
        .buttonStyle(.header)
    }

    @ViewBuilder private var hostControls: some View {
        if !model.isRecording {
            Button {
                showLayout = true
            } label: {
                Label("Stüdyo düzeni", systemImage: "rectangle.3.group")
            }
            .buttonStyle(.header)
            .help("Kişiler, kameralar ve genel plan")
            .sheet(isPresented: $showLayout) {
                StudioLayoutView(model: model) { showLayout = false }
            }
        }
        if model.isRecording {
            Button {
                model.addMarker()
            } label: {
                Label("İşaret", systemImage: "bookmark.fill")
            }
            .buttonStyle(.header)
            .help("İşaret ekle (⌘M)")
            HoldToStopButton { model.stop() }
        } else if case .finished = model.phase {
            Button("Yeni kayıt") { model.newRecording() }
                .buttonStyle(.header)
        } else {
            Button {
                model.start(now: Date())
            } label: {
                Label("Kaydı başlat", systemImage: "record.circle")
            }
            .buttonStyle(RecordButtonStyle())
            .disabled(model.channelCount == 0)
            .keyboardShortcut("r", modifiers: .command)
        }
    }
}
