#if os(macOS)
@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Factory
import SwiftUI
import XCTest

@MainActor
final class ConversationUnavailableTests: XCTestCase {
    private let session = "GET /api/sessions/s-pm"
    private let workItems = "GET /api/sessions/s-pm/work-items"
    private let opened = #"{"session":{"id":"s-pm","projectId":"p","title":"봄 모집 준비","status":"idle","role":"pm","updatedAt":"2026-12-02T00:00:00.000Z"},"items":[{"sessionId":"s-pm","turnId":"t1","position":1,"item":{"id":"m-1","kind":"assistant_message","text":"저장된 내용"}}]}"#

    override func tearDown() async throws {
        Container.shared.manager.reset()
        Scope.singleton.reset()
    }

    private func open(_ desk: ScreenActionDesk, _ store: ProjectSessionStore) -> HostedScreen {
        HostedScreen(
            ProjectSessionView(
                sessionId: "s-pm", projectName: "독서 모임", initialTitle: "대화", store: store,
                realtimeClient: nil, sessionScope: .standard, hostId: "desk",
                workItemsRepository: LiveSessionWorkItemsRepository(api: desk.api, profileStore: desk.profiles)
            ),
            colorScheme: .light, width: 320
        )
    }

    private func composers(_ screen: HostedScreen) -> [String] {
        screen.identifiers().filter { $0.contains("composer") }
    }

    private func conversationAppeared(_ store: ProjectSessionStore, on screen: HostedScreen) async {
        await waitForScreen("대화") {
            screen.settle()
            return store.state.messages.map(\.content) == ["저장된 내용"] && !composers(screen).isEmpty
        }
    }

    func testAConversationThePhoneMayNotSeeKeepsWhatWasReceivedAndSaysWhy() async throws {
        for (status, code) in [(403, "project_forbidden"), (404, "session_not_found"), (404, "project_not_found")] {
            let desk = try await ScreenActionDesk()
            desk.server.reply(session, opened)
            let store = AppStores.makeProjectSessionStore(projectRepo: desk.repository)
            let screen = open(desk, store)
            defer { screen.close() }
            await conversationAppeared(store, on: screen)
            store.send(.updateComposer("쓰던 글"))
            desk.server.reply(session, status: status, #"{"error":{"code":"\#(code)","message":"denied"}}"#)
            store.send(.forceRefresh)
            await waitForScreen(code) {
                screen.settle()
                return screen.element("conversation-unavailable") != nil
            }
            XCTAssertEqual(store.state.session?.title, "봄 모집 준비", code)
            XCTAssertEqual(store.state.messages.map(\.content), ["저장된 내용"], code)
            XCTAssertEqual(store.state.composerText, "쓰던 글", code)
            XCTAssertFalse(composers(screen).isEmpty, code)

            desk.server.reply(session, opened)
            let workItemReads = desk.server.requests(workItems).count
            XCTAssertTrue(screen.press("conversation-unavailable-retry"), code)
            await waitForScreen("\(code) 다시 확인") {
                screen.settle()
                return screen.element("conversation-unavailable") == nil && desk.server.requests(workItems).count > workItemReads
            }
            await conversationAppeared(store, on: screen)
            XCTAssertFalse(store.state.isUnavailable, code)
            XCTAssertEqual(store.state.composerText, "쓰던 글", code)
        }
    }

    func testARevokedPhoneIsAskedToReconnectInsteadOfLosingTheConversation() async throws {
        let desk = try await ScreenActionDesk()
        desk.server.reply(session, opened)
        let store = AppStores.makeProjectSessionStore(projectRepo: desk.repository)
        let screen = open(desk, store)
        defer { screen.close() }
        await conversationAppeared(store, on: screen)
        desk.server.reply(session, status: 403, #"{"error":{"code":"token_revoked","message":"denied"}}"#)
        store.send(.forceRefresh)
        await waitForScreen("다시 연결 안내") { store.state.errorMessage?.contains("기기를 다시 연결해 주세요") == true }
        XCTAssertFalse(store.state.isUnavailable)
        XCTAssertEqual(store.state.session?.title, "봄 모집 준비")
    }
}
#endif
