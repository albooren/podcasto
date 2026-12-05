import Foundation

/// The main window's pages, in sidebar order.
public enum SidebarPage: String, CaseIterable, Identifiable, Sendable {
    case studio, invite, join, recordings

    public var id: String { rawValue }

    public var title: String {
        switch self {
        case .studio: "Stüdyo"
        case .invite: "Konuk davet et"
        case .join: "Davete katıl"
        case .recordings: "Kayıtlar"
        }
    }
}

/// Which page the main window shows.
@MainActor
public final class NavigationModel: ObservableObject {
    @Published public var page: SidebarPage = .studio

    public init() {}

    /// A `podcasto://join` link arrived (clicked, or opened with the app). It fills the
    /// join page only in the green room; a guest session already under way keeps its link.
    public func openJoin(link: String, join: JoinModel) {
        openJoin(link: link, phase: join.phase) { join.link = $0 }
    }

    func openJoin(link: String, phase: JoinModel.Phase, setLink: (String) -> Void) {
        if phase == .greenRoom { setLink(link) }
        page = .join
    }
}
