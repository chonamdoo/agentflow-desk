#if os(macOS)
@testable import AgentFlowData
@testable import AgentFlowDesignSystem
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Factory
import SwiftUI
import XCTest

private struct SilentRealtimeClient: RoomRealtimeClient {
    func streamRoomEvents(roomId: String) -> AsyncStream<DeskRoomEvent> { AsyncStream { $0.finish() } }
    func streamAccountFailoverEvents() -> AsyncStream<DeskFailoverRealtimeEvent> { AsyncStream { $0.finish() } }
}

@MainActor
final class RecoveredBehaviorTests: XCTestCase {
    private let roomRoute = "GET /api/bots/rooms/r1"
    private let commitRoute = "POST /api/bots/rooms/r1/cards/card-1/commit"

    override func tearDown() async throws {
        Container.shared.manager.reset()
        Scope.singleton.reset()
    }

    private func prepare() async throws -> ScreenActionDesk {
        let desk = try await ScreenActionDesk()
        Container.shared.manager.reset()
        Scope.singleton.reset()
        Container.shared.apiClient.register { desk.api }
        Container.shared.remoteProfileStore.register { desk.profiles }
        Container.shared.biometricSigner.register { ScreenActionSigner() }
        Container.shared.roomRealtimeClient.register { SilentRealtimeClient() }
        return desk
    }

    private func room(cardStatus: String) -> String {
        """
        {"room":{"roomId":"r1","name":"회의","mode":"pipeline","state":"ACTIVE","members":["b1"],"roomSendScope":"0000000000000000000000000000000000000000000000000000000000000001","ownerCards":[
        {"cardId":"card-1","kind":"action_proposal","roomId":"r1","chainId":"c1","reason":"Write the summary next",
        "botId":"b1","prompt":"다음 작업을 골라 주세요.","status":"\(cardStatus)","createdAt":1796213600000,"seqOrder":1,
        "optionsJson":"[{\\"optionId\\":\\"save\\",\\"actionKind\\":\\"save_research_artifact\\",\\"label\\":\\"저장\\"}]"}]}}
        """
    }

    private func openRoom(_ desk: ScreenActionDesk) async -> AppStores {
        desk.server.reply(roomRoute, room(cardStatus: "pending"))
        let stores = AppStores(receivesSystemNotifications: false)
        stores.connection.send(.loaded(profiles: [desk.profile], activeId: desk.profile.id, vpn: stores.connection.state.vpnStatus))
        stores.roomDetail.send(.open(roomId: "r1"))
        await waitForScreen("방") { stores.roomDetail.state.room?.ownerCards.first?.status == .pending }
        return stores
    }

    private func press(_ stores: AppStores) {
        stores.roomDetail.send(
            .commitOwnerCard(cardId: "card-1", actionKind: .saveResearchArtifact, optionId: "save", params: nil, now: Date(timeIntervalSince1970: 0))
        )
    }

    func testAlreadySettledRoomCardSaysSoAndShowsWhatTheDeskRecorded() async throws {
        let desk = try await prepare()
        let stores = await openRoom(desk)
        desk.server.reply(commitRoute, status: 409, #"{"error":{"code":"card_already_settled","message":"Card card-1 is already dismissed"}}"#)
        desk.server.reply(roomRoute, room(cardStatus: "dismissed"))

        press(stores)

        await waitForScreen("다시 읽은 카드") { stores.roomDetail.state.room?.ownerCards.first?.status == .dismissed }
        XCTAssertEqual(stores.roomDetail.state.errorMessage, "이미 처리된 카드입니다.")
        XCTAssertEqual(desk.server.requests(roomRoute).count, 2)
    }

    func testAlreadySettledRoomCardIsNotSentAgainWhileTheRoomCannotBeRead() async throws {
        let desk = try await prepare()
        let stores = await openRoom(desk)
        desk.server.reply(commitRoute, status: 409, #"{"error":{"code":"card_already_settled","message":"already"}}"#)
        desk.server.reply(roomRoute, status: 500, #"{"error":{"code":"internal","message":"boom"}}"#)

        press(stores)
        await waitForScreen("다시 읽기") { desk.server.requests(roomRoute).count == 2 }
        await waitForScreen("읽기 끝") { !stores.roomDetail.state.isLoading && stores.roomDetail.state.errorMessage != nil }
        press(stores)
        try await Task.sleep(for: .milliseconds(300))

        XCTAssertEqual(desk.server.requests(commitRoute).count, 1)
        XCTAssertNotEqual(stores.roomDetail.state.room?.ownerCards.first?.status, .committed)

        desk.server.reply(roomRoute, room(cardStatus: "committed"))
        stores.roomDetail.send(.refresh)
        await waitForScreen("새로 고친 카드") { stores.roomDetail.state.room?.ownerCards.first?.status == .committed }
    }

    func testOtherCardFailuresStillAllowAnotherTry() async throws {
        let desk = try await prepare()
        let stores = await openRoom(desk)
        desk.server.reply(commitRoute, status: 500, #"{"error":{"code":"internal","message":"boom"}}"#)

        press(stores)
        await waitForScreen("실패") { stores.roomDetail.state.errorMessage != nil }
        press(stores)

        await waitForScreen("다시 보냄") { desk.server.requests(commitRoute).count == 2 }
    }

    private func openShell(_ desk: ScreenActionDesk) async -> (AppRouter, AppStores, HostedScreen) {
        let suiteName = "RecoveredBehaviorTests.\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: suiteName)!
        defaults.removePersistentDomain(forName: suiteName)
        let router = AppRouter(lastSessionDefaults: defaults)
        let stores = AppStores(receivesSystemNotifications: false)
        let screen = HostedScreen(RootView(router: router, stores: stores))
        await waitForScreen("컴퓨터 목록") { stores.connection.state.hasLoadedProfiles }
        return (router, stores, screen)
    }

    func testOpeningTheSameLinkAgainWithoutAComputerExplainsItAgain() async throws {
        let desk = try await prepare()
        try await desk.profiles.deleteProfile(id: desk.profile.id)
        let (router, _, screen) = await openShell(desk)
        defer { screen.close() }
        let url = try XCTUnwrap(URL(string: "agentflow://approval?approvalId=apr-1"))

        for attempt in 1...3 {
            router.handleDeepLink(url)
            await waitForScreen("\(attempt)번째 안내") {
                screen.settle()
                return router.linkNotice != nil
            }
            router.linkNotice = nil
            screen.settle()
        }
        XCTAssertEqual(router.homePath, [])
    }

    func testOpeningTheSameLinkWithAComputerOpensItEveryTime() async throws {
        let desk = try await prepare()
        let (router, _, screen) = await openShell(desk)
        defer { screen.close() }
        let url = try XCTUnwrap(URL(string: "agentflow://approval?approvalId=apr-1"))

        for attempt in 1...2 {
            router.handleDeepLink(url)
            await waitForScreen("\(attempt)번째 열기") {
                screen.settle()
                return router.homePath.last == .approval(approvalId: "apr-1")
            }
            XCTAssertNil(router.linkNotice)
            router.homePath = []
            screen.settle()
        }
    }

    func testHaltScreenSaysThereIsNoComputerInsteadOfWaiting() async throws {
        let desk = try await prepare()
        try await desk.profiles.deleteProfile(id: desk.profile.id)
        let (router, _, screen) = await openShell(desk)
        defer { screen.close() }

        router.push(.halt)

        await waitForScreen("컴퓨터가 없다는 안내") {
            screen.settle()
            return screen.texts().contains { $0.contains("연결된 컴퓨터가 없습니다. 컴퓨터를 연결하면 정지 상태를 확인합니다.") }
        }
        XCTAssertFalse(screen.texts().contains { $0.contains("호스트에 상태를 묻는 중입니다.") })
    }

    func testHaltScreenStillSaysItIsAskingBeforeTheComputersAreRead() async throws {
        let screen = HostedScreen(GlobalHaltView(state: GlobalHaltState()) { _ in })
        defer { screen.close() }
        screen.settle()

        XCTAssertTrue(screen.texts().contains { $0.contains("호스트에 상태를 묻는 중입니다.") })
    }

    func testProposalCardKeepsTheBotsOwnReasonAndAHaltCardIsTranslated() {
        func card(_ kind: RoomOwnerCardKind, _ reason: String) -> RoomOwnerCard {
            RoomOwnerCard(cardId: "c", kind: kind, roomId: "r1", chainId: "c1", reason: reason, status: .pending)
        }

        XCTAssertEqual(card(.actionProposal, "Write the summary next").displayReasonKo, "Write the summary next")
        XCTAssertEqual(card(.askOwner, "Pick a database").displayReasonKo, "Pick a database")
        XCTAssertEqual(card(.haltedLoop, "max_hops").displayReasonKo, "반복 한도에 도달해 중단되었습니다.")
        XCTAssertEqual(card(.haltedBudget, "token_budget").displayReasonKo, "토큰 예산 한도에 도달해 중단되었습니다.")
        XCTAssertNil(card(.actionProposal, "  ").displayReasonKo)
    }

    func testServerRoomHaltReasonsWithValuesAreTranslatedAndHangulIsKept() {
        XCTAssertEqual(
            UserFacingCopy.roomHaltReasonLabelKo("max_hops_exceeded:5>4"),
            "봇끼리 주고받을 수 있는 횟수를 넘어 멈췄습니다."
        )
        XCTAssertEqual(
            UserFacingCopy.roomHaltReasonLabelKo("duplicate_edge:a->b"),
            "같은 전달이 되풀이되어 멈췄습니다."
        )
        XCTAssertEqual(
            UserFacingCopy.roomHaltReasonLabelKo("max_bot_visits_exceeded:bot-a:4"),
            "한 봇에게 전달이 너무 많이 몰려 멈췄습니다."
        )
        XCTAssertEqual(
            UserFacingCopy.roomHaltReasonLabelKo("duplicate_brief:bot-a"),
            "같은 전달이 되풀이되어 멈췄습니다."
        )
        XCTAssertEqual(
            UserFacingCopy.roomHaltReasonLabelKo("token_budget_exceeded:120>=100"),
            "토큰 예산 한도에 도달해 중단되었습니다."
        )
        XCTAssertEqual(
            UserFacingCopy.roomHaltReasonLabelKo("token_budget_exceeded:80+40>=100"),
            "토큰 예산 한도에 도달해 중단되었습니다."
        )
        XCTAssertEqual(
            UserFacingCopy.roomHaltReasonLabelKo("owner_stopped"),
            "사용자가 대화를 멈췄습니다."
        )
        XCTAssertEqual(
            UserFacingCopy.roomHaltReasonLabelKo("owner_deleted"),
            "사용자가 대화를 삭제해 중단되었습니다."
        )
        XCTAssertEqual(
            UserFacingCopy.roomHaltReasonLabelKo("room_member_unavailable"),
            "대화의 봇을 사용할 수 없어 중단되었습니다."
        )
        XCTAssertEqual(
            UserFacingCopy.roomHaltReasonLabelKo("room_attachment_unavailable"),
            "첨부 파일이나 자료를 불러오지 못해 중단되었습니다."
        )
        XCTAssertEqual(
            UserFacingCopy.roomHaltReasonLabelKo("room_target_unavailable"),
            "답장할 대상 봇을 사용할 수 없어 중단되었습니다."
        )
        XCTAssertEqual(
            UserFacingCopy.roomHaltReasonLabelKo("room_admission_failed"),
            "봇 실행을 시작하지 못해 중단되었습니다."
        )
        XCTAssertEqual(
            UserFacingCopy.roomHaltReasonLabelKo("room_queue_launch_uncertain"),
            "대기열 실행 상태를 확인하지 못해 중단되었습니다."
        )
        XCTAssertEqual(
            UserFacingCopy.roomHaltReasonLabelKo("invalid_reply_target"),
            "답장 대상 설정이 올바르지 않아 중단되었습니다."
        )
        XCTAssertEqual(
            UserFacingCopy.roomHaltReasonLabelKo("estop_active"),
            "전체 봇 멈춤으로 중단되었습니다."
        )
        XCTAssertEqual(
            UserFacingCopy.roomHaltReasonLabelKo("사용자 중단: 확인 필요"),
            "사용자 중단: 확인 필요"
        )
        XCTAssertEqual(
            UserFacingCopy.roomHaltReasonLabelKo("unknown_code:detail"),
            "실행이 중단되었습니다."
        )
        XCTAssertEqual(
            RoomOwnerCard(cardId: "c", kind: .haltedLoop, roomId: "r1", chainId: "c1", reason: "max_hops_exceeded:5>4", status: .pending).displayReasonKo,
            "봇끼리 주고받을 수 있는 횟수를 넘어 멈췄습니다."
        )
    }
}
#endif
