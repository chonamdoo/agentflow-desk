import AgentFlowDesignSystem
import AgentFlowDomain
import AgentFlowFeatures
import SwiftUI
import XCTest
#if canImport(AppKit)
import AppKit
#endif

final class FourTabShellLayoutTests: XCTestCase {
    #if os(macOS)
    @MainActor
    func testBoardEvidenceAndThreadsViewsRenderCleanlyAt390WidthAcrossThemes() {
        let profile = RemoteHostProfile(
            id: "http://127.0.0.1:19128",
            label: "Local Desk",
            baseURL: URL(string: "http://127.0.0.1:19128")!,
            scope: .standard
        )
        let connection = ConnectionStore(
            initialState: ConnectionState(profiles: [profile], activeProfileId: profile.id),
            reducer: ConnectionReducer(),
            effectHandler: { _, _ in }
        )
        let card = BoardCard(
            id: "card-1",
            title: "파일 변경 승인 대기",
            cardState: .needsYou,
            waitingKind: .human,
            origin: .approval(approvalId: "apr-1"),
            characterSeed: "bot-1"
        )
        let board = BoardStore(
            initialState: BoardState(cards: [card], hasLoaded: true),
            reducer: BoardReducer(),
            effectHandler: { _, _ in }
        )
        let bot = BotSummary(
            id: "bot-1",
            slug: "pr-review",
            displayName: "PR 리뷰",
            role: "reviewer",
            state: .idle,
            cardState: .idle,
            autonomyLevel: 1,
            policyEpoch: 1,
            pendingApprovals: 0
        )
        let room = RoomSummary(
            id: "room-1",
            name: "릴리즈 점검",
            mode: "coordinator",
            state: "ready",
            memberCount: 2,
            maxHops: 4
        )
        let bots = BotsStore(
            initialState: BotsState(bots: [bot], rooms: [room]),
            reducer: BotsReducer(),
            effectHandler: { _, _ in }
        )
        let project = ProjectSummary(
            id: "proj-1",
            name: "agentflow-desk",
            path: "/Users/dev/agentflow-desk",
            activeSessions: 0,
            needsYouCount: 0,
            cardState: .idle,
            sessions: []
        )
        let projects = ProjectsStore(
            initialState: ProjectsState(projects: [project]),
            reducer: ProjectsReducer(),
            effectHandler: { _, _ in }
        )

        for scheme in [ColorScheme.dark, ColorScheme.light] {
            let boardView = BoardView(
                board: board,
                connection: connection,
                unreadCount: 1,
                estopActive: false,
                onOpenCard: { _ in },
                onOpenNotifications: {},
                onOpenHalt: {},
                onOpenSettings: {},
                onPair: {}
            )
            .frame(width: 390, height: 760)
            .environment(\.colorScheme, scheme)
            let boardSize = NSHostingController(rootView: boardView)
                .sizeThatFits(in: CGSize(width: 390, height: 760))
            XCTAssertEqual(boardSize.width, 390, accuracy: 0.5)
            XCTAssertGreaterThan(boardSize.height, 0)

            let evidenceView = EvidenceListView(
                board: board,
                projects: projects,
                connection: connection,
                qaPendingCount: 0,
                onOpen: { _ in },
                onOpenSession: { _, _ in },
                onOpenQa: {},
                onPair: {}
            )
            .frame(width: 390, height: 760)
            .environment(\.colorScheme, scheme)
            let evidenceSize = NSHostingController(rootView: evidenceView)
                .sizeThatFits(in: CGSize(width: 390, height: 760))
            XCTAssertEqual(evidenceSize.width, 390, accuracy: 0.5)
            XCTAssertGreaterThan(evidenceSize.height, 0)

            let threadsView = ThreadsView(
                bots: bots,
                connection: connection,
                estopActive: false,
                onOpenBot: { _ in },
                onOpenRoom: { _ in },
                onOpenSchedules: {},
                onOpenCatalog: {},
                onOpenHealthStudio: {},
                onDeleteBot: { _ in },
                onPair: {}
            )
            .frame(width: 390, height: 760)
            .environment(\.colorScheme, scheme)
            let threadsSize = NSHostingController(rootView: threadsView)
                .sizeThatFits(in: CGSize(width: 390, height: 760))
            XCTAssertEqual(threadsSize.width, 390, accuracy: 0.5)
            XCTAssertGreaterThan(threadsSize.height, 0)
        }
    }
    #endif
}
