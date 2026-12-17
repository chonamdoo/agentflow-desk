import AgentFlowDesignSystem
import AgentFlowDomain
import AgentFlowFeatures
import SwiftUI
import XCTest
#if canImport(AppKit)
import AppKit
#endif

@MainActor
final class FourTabShellLayoutTests: XCTestCase {
    private func makeProfile(scope: MobileScope = .standard) -> RemoteHostProfile {
        RemoteHostProfile(
            id: "host-1",
            label: "Desk-Mac",
            baseURL: URL(string: "http://127.0.0.1:19129")!,
            scope: scope
        )
    }

    private func makeBot(id: String, name: String, role: String = "개발 보조") -> BotSummary {
        BotSummary(
            id: id,
            slug: id,
            displayName: name,
            role: role,
            state: .idle,
            cardState: .idle,
            autonomyLevel: 1,
            policyEpoch: 1,
            pendingApprovals: 0
        )
    }

    private func makeRoom(id: String, name: String) -> RoomSummary {
        RoomSummary(
            id: id,
            name: name,
            mode: "coordinator",
            state: "ready",
            memberCount: 2,
            maxHops: 4
        )
    }

    private func makeProject(id: String, name: String, needsYouCount: Int = 0) -> ProjectSummary {
        ProjectSummary(
            id: id,
            name: name,
            path: "/Users/dev/\(name)",
            activeSessions: 0,
            needsYouCount: needsYouCount,
            cardState: .idle,
            sessions: []
        )
    }

    #if canImport(AppKit)
    private func assertIntrinsicLayoutFitsWidth<V: View>(_ view: V, maxWidth: CGFloat = 390) {
        let controller = NSHostingController(rootView: view)
        let measured = controller.sizeThatFits(in: CGSize(width: maxWidth, height: 760))
        XCTAssertGreaterThan(measured.width, 0)
        XCTAssertLessThanOrEqual(measured.width, maxWidth + 0.5)
        XCTAssertGreaterThan(measured.height, 0)
    }
    #endif

    func testThreeTabsIntrinsicSizingAcrossStatesDarkAndLight() {
        #if canImport(AppKit)
        let botA = makeBot(id: "bot-a", name: "코드 리뷰 봇", role: "PR 리뷰")
        let botB = makeBot(id: "bot-b", name: "문서 정리 봇", role: "릴리즈 노트")
        let room = makeRoom(id: "room-1", name: "릴리즈 점검")
        let project = makeProject(id: "proj-1", name: "agentflow-desk", needsYouCount: 1)

        let scenarios: [(ConnectionState, BoardState, BotsState, ProjectsState, Int, Bool)] = [
            (
                ConnectionState(profiles: [makeProfile()], activeProfileId: "host-1"),
                BoardState(cards: [], filter: .all, hasLoaded: true),
                BotsState(bots: [botA, botB], rooms: [room]),
                ProjectsState(projects: [project]),
                3,
                false
            ),
            (
                ConnectionState(profiles: [], activeProfileId: nil),
                BoardState(cards: [], filter: .all, hasLoaded: false),
                BotsState(bots: [], rooms: []),
                ProjectsState(projects: []),
                0,
                false
            ),
            (
                ConnectionState(profiles: [makeProfile(scope: .readonly)], activeProfileId: "host-1"),
                BoardState(cards: [], filter: .all, hasLoaded: true, errorMessage: "네트워크 오류"),
                BotsState(bots: [], rooms: [], errorMessage: "불러오기 실패"),
                ProjectsState(projects: [], errorMessage: "프로젝트 조회 실패"),
                105,
                true
            )
        ]

        for (connState, boardState, botsState, projectsState, unread, estop) in scenarios {
            let connection = ConnectionStore(
                initialState: connState,
                reducer: ConnectionReducer(),
                effectHandler: { _, _ in }
            )
            let board = BoardStore(
                initialState: boardState,
                reducer: BoardReducer(),
                effectHandler: { _, _ in }
            )
            let bots = BotsStore(
                initialState: botsState,
                reducer: BotsReducer(),
                effectHandler: { _, _ in }
            )
            let projects = ProjectsStore(
                initialState: projectsState,
                reducer: ProjectsReducer(),
                effectHandler: { _, _ in }
            )

            for scheme in [ColorScheme.dark, ColorScheme.light] {
                assertIntrinsicLayoutFitsWidth(
                    BoardView(
                        board: board,
                        connection: connection,
                        unreadCount: unread,
                        estopActive: estop,
                        onOpenCard: { _ in },
                        onOpenNotifications: {},
                        onOpenHalt: {},
                        onOpenSettings: {},
                        onPair: {}
                    )
                    .environment(\.colorScheme, scheme)
                )

                assertIntrinsicLayoutFitsWidth(
                    EvidenceListView(
                        board: board,
                        selectedProjectId: .constant(nil),
                        projects: projects,
                        connection: connection,
                        qaPendingCount: unread,
                        onOpen: { _ in },
                        onOpenSession: { _, _ in },
                        onOpenQa: {},
                        onPair: {}
                    )
                    .environment(\.colorScheme, scheme)
                )

                assertIntrinsicLayoutFitsWidth(
                    ThreadsView(
                        bots: bots,
                        connection: connection,
                        estopActive: estop,
                        onOpenBot: { _ in },
                        onOpenRoom: { _ in },
                        onOpenSchedules: {},
                        onOpenCatalog: {},
                        onOpenHealthStudio: {},
                        onPair: {}
                    )
                    .environment(\.colorScheme, scheme)
                )
            }
        }
        #endif
    }

    func testThreadsSearchFilteringAndEmptyMatch() {
        let bots = [
            makeBot(id: "b1", name: "코드 리뷰 봇", role: "PR 리뷰"),
            makeBot(id: "b2", name: "MCP Verify Bot", role: "검증")
        ]
        let rooms = [
            makeRoom(id: "r1", name: "릴리즈 점검")
        ]

        XCTAssertEqual(ThreadsView.filterBots(bots, query: "  ").count, 2)
        XCTAssertEqual(ThreadsView.filterBots(bots, query: "mcp").map(\.id), ["b2"])
        XCTAssertEqual(ThreadsView.filterBots(bots, query: "리뷰").map(\.id), ["b1"])
        XCTAssertTrue(ThreadsView.filterBots(bots, query: "존재하지않음").isEmpty)
        XCTAssertEqual(ThreadsView.filterRooms(rooms, query: "릴리즈").map(\.id), ["r1"])
        XCTAssertTrue(ThreadsView.filterRooms(rooms, query: "존재하지않음").isEmpty)
    }

    func testBotDetailShortcutRequiresExplicitSelectionWhenMultipleBotsExist() {
        let botA = makeBot(id: "bot-a", name: "코드 리뷰 봇")
        let botB = makeBot(id: "bot-b", name: "문서 정리 봇")

        XCTAssertNil(ThreadsView.directBotDetailTarget(bots: [], selectedBotId: nil))
        XCTAssertEqual(ThreadsView.directBotDetailTarget(bots: [botA], selectedBotId: nil)?.id, "bot-a")
        XCTAssertNil(ThreadsView.directBotDetailTarget(bots: [botA, botB], selectedBotId: nil))
        XCTAssertNil(ThreadsView.directBotDetailTarget(bots: [botA, botB], selectedBotId: "missing"))
        XCTAssertEqual(ThreadsView.directBotDetailTarget(bots: [botA, botB], selectedBotId: "bot-b")?.id, "bot-b")
    }

    func testResumableAndRoomGatesRespectEstopAndReadOnlyScope() {
        XCTAssertTrue(MobileBotActionGate.canResumeRecovery(scope: .standard, estopActive: false, hostMode: nil))
        XCTAssertFalse(MobileBotActionGate.canResumeRecovery(scope: .standard, estopActive: true, hostMode: nil))
        XCTAssertFalse(MobileBotActionGate.canResumeRecovery(scope: .readonly, estopActive: false, hostMode: nil))
        XCTAssertFalse(MobileBotActionGate.canMutateRoom(scope: .standard, estopActive: true))
        XCTAssertFalse(MobileBotActionGate.canMutateRoom(scope: .readonly, estopActive: false))
    }
}
