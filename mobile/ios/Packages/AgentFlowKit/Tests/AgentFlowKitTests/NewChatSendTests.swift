#if os(macOS)
@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import SwiftUI
import XCTest

extension ChatStartTests {
    private var openChat: String { "POST /api/orchestration/projects/a/pm" }
    private var firstMessage: String { "POST /api/sessions/pm-1/messages" }
    private var picking: String {
        #"""
        {"settings":{"mobile":{"allowConversationAccountSwitch":true}},
        "providers":[{"id":"codex","displayName":"Codex","loginCommand":"codex login"}],
        "projects":[{"id":"a","name":"독서 모임","path":"/a"},{"id":"b","name":"가계부","path":"/b"}],"sessions":[]}
        """#
    }

    private func chat(seq: Int) -> String {
        #"{"session":{"id":"pm-1","projectId":"a","title":"독서 모임 PM","status":"idle","role":"pm"},"seq":\#(seq)}"#
    }

    private func startNewChat(_ project: String, _ stores: AppStores, _ router: AppRouter) async {
        await waitForScreen("프로젝트 목록") { stores.projects.state.projects.contains { $0.id == project } && router.chat != .unopened }
        stores.orchestrator.send(.dismissProjectRequestCard)
        stores.orchestrator.send(.selectProjectTarget(id: project, name: project))
        router.showChat(.newChat)
        await waitForScreen("새 대화") { stores.orchestrator.state.selectedProjectId == project }
    }

    private func pick(_ account: String, _ desk: ScreenActionDesk, _ stores: AppStores, of provider: ProviderId = .codex) async {
        if !stores.accountFailover.state.settingsSlice.allowConversationAccountSwitch {
            let accounts = ["cx2", "cx3"].map { id in
                #"{"id":"\#(id)","account":{"id":"\#(id)","providerKind":"\(provider.wire)","label":"계정 \#(id)","authMode":"subscription_cli","enabled":true},"status":{"verificationState":"verified"}}"#
            }
            desk.server.reply("GET /api/provider-accounts", #"{"accounts":[\#(accounts.joined(separator: ","))]}"#)
            stores.accountFailover.send(.load)
            await waitForScreen("계정 목록") { stores.accountFailover.state.settingsSlice.allowConversationAccountSwitch }
        }
        stores.accountFailover.send(.selectConversationAccount(provider: provider, accountId: account))
        XCTAssertEqual(picked(stores, of: provider), account)
    }

    private func picked(_ stores: AppStores, of provider: ProviderId = .codex) -> String? {
        stores.accountFailover.state.settingsSlice.selectedNewChatAccounts[provider]
    }

    private func pressSend(_ text: String, _ stores: AppStores, _ screen: HostedScreen) async {
        stores.orchestrator.send(.updateComposer(text))
        await waitForScreen("보내기 단추") {
            screen.settle()
            return screen.isEnabled("home-composer-send")
        }
        XCTAssertTrue(screen.press("home-composer-send"))
    }

    func testTheFirstMessageStaysOnTheComputerItWasSentFrom() async throws {
        let studio = try ScreenActionDesk.host("studio")
        let (desk, stores, router, screen) = try await openApp(picking, alsoPaired: studio)
        defer { screen.close() }
        await startNewChat("a", stores, router)
        desk.server.reply(openChat, chat(seq: 7))
        desk.server.reply(firstMessage, #"{"sessionId":"pm-1","status":"sent"}"#)
        let held = "desk.tail.ts.net \(openChat)"
        desk.server.hold(held)
        stores.orchestrator.send(.updateComposer("명단을 정리해 줘"))
        stores.orchestrator.send(.updateAttachments([
            ChatAttachmentDraft(id: "f1", name: "명단.txt", mimeType: "text/plain", dataBase64: "YWJj", sizeBytes: 3)
        ]))
        stores.orchestrator.send(.submitPrompt)
        await waitForScreen("대화 만들기 요청") { desk.server.waiting(held) == 1 }

        stores.connection.send(.selectProfile(studio.id))
        await waitForScreen("컴퓨터 바꾸기") { stores.connection.state.activeProfile?.id == studio.id }
        desk.server.release(held)
        await waitForScreen("첫 말") { !desk.server.requests(self.firstMessage).isEmpty }
        let sent = desk.server.requests(firstMessage)
        XCTAssertEqual(sent.map(\.host), ["desk.tail.ts.net"])
        XCTAssertTrue(sent.first?.body.contains("명단.txt") == true)
        XCTAssertNotEqual(root(router), "pm-1")
    }

    func testPickingAProjectWhileTheFirstMessageIsSendingSaysWhyAndWorksAfterward() async throws {
        let listed = #"""
        {"projects":[{"id":"a","name":"독서 모임","path":"/a"},{"id":"b","name":"가계부","path":"/b"},{"id":"c","name":"여행","path":"/c"}],
        "sessions":[{"id":"a1","projectId":"c","title":"대화 a1","status":"idle","updatedAt":"2026-12-01T00:00:00.000Z"}]}
        """#
        let (desk, stores, router, screen) = try await openApp(listed)
        defer { screen.close() }
        await startNewChat("a", stores, router)
        desk.server.reply(request, #"{"kind":"delivered","bindingId":"bind-1","homeMessageId":"hm-1","projectId":"a","sessionId":"pm-1"}"#)
        let held = "desk.tail.ts.net \(request)"
        desk.server.hold(held)
        await pressSend("모임 일정을 정리해 줘", stores, screen)
        await waitForScreen("첫 말 요청") { desk.server.waiting(held) == 1 }

        let reading = ChatRoot.session(projectId: "c", sessionId: "a1", projectName: "여행", title: "대화 a1")
        router.showChat(reading)
        await waitForScreen("읽던 대화의 제목") {
            screen.settle()
            return screen.isEnabled("home-project-target")
        }
        XCTAssertTrue(screen.press("home-project-target"))
        await waitForScreen("프로젝트 고르기") {
            screen.settle()
            return screen.identifiers().contains("project-choice-b")
        }
        XCTAssertFalse(screen.isEnabled("project-choice-b"))
        XCTAssertFalse(screen.isEnabled("project-choice-all"))
        XCTAssertTrue(screen.isEnabled("project-choice-c"))
        XCTAssertTrue(screen.texts().contains(HomeStartCopy.waitsForSend))
        XCTAssertEqual(router.chat, reading)

        desk.server.release(held)
        await waitForScreen("다시 고를 수 있음") {
            screen.settle()
            return screen.isEnabled("project-choice-b")
        }
        XCTAssertFalse(screen.texts().contains(HomeStartCopy.waitsForSend))
        XCTAssertTrue(screen.press("project-choice-b"))
        await waitForScreen("고른 프로젝트의 새 대화") {
            router.chat == .newChat && stores.orchestrator.state.selectedProjectId == "b"
        }
    }

    func testTheDrawerKeepsProjectsAndSaysWhyWhileTheFirstMessageIsSending() async throws {
        let (desk, stores, router, screen) = try await openApp(picking)
        defer { screen.close() }
        await startNewChat("a", stores, router)
        desk.server.reply(request, status: 500, #"{"error":{"code":"internal","message":"잠시 뒤 다시"}}"#)
        let held = "desk.tail.ts.net \(request)"
        desk.server.hold(held)
        await pressSend("모임 일정을 정리해 줘", stores, screen)
        await waitForScreen("첫 말 요청") { desk.server.waiting(held) == 1 }
        XCTAssertTrue(screen.press("home-drawer-button"))
        await waitForScreen("메뉴") {
            screen.settle()
            return screen.identifiers().contains("home-drawer-more")
        }
        XCTAssertTrue(screen.press("home-drawer-more"))
        await waitForScreen("메뉴의 프로젝트") {
            screen.settle()
            return screen.identifiers().contains("drawer-project-b")
        }
        XCTAssertFalse(screen.isEnabled("drawer-project-b"))
        XCTAssertTrue(screen.texts().contains(HomeStartCopy.waitsForSend))
        desk.server.release(held)
        await waitForScreen("다시 고를 수 있음") {
            screen.settle()
            return screen.isEnabled("drawer-project-b")
        }
        XCTAssertEqual(stores.orchestrator.state.composerText, "모임 일정을 정리해 줘")
    }

    func testAMaterialOfAnotherProjectSaysWhyItCannotBeUsedWhileSending() async {
        let projects = ProjectsStore(initialState: ProjectsState(), reducer: ProjectsReducer()) { _, _ in }
        let item = ProjectMaterialItem(
            materialId: "m1", projectId: "b", relPath: "docs/plan.md", title: "plan.md", kind: .document,
            sizeBytes: 3, mtime: "2026-12-01T00:00:00Z", sha256: "abc"
        )
        for waits in [true, false] {
            let sheet = ProjectMaterialsBrowserSheet(
                projectId: "b", projectName: "가계부", projects: projects, canAttachForSend: true, onAttachMaterial: { _ in }
            )
            .environment(\.materialAttachWaits) { _ in waits }
            let screen = HostedScreen(sheet, height: 844)
            defer { screen.close() }
            projects.send(.materialPreviewLoaded(ProjectMaterialPreview(item: item, content: "abc", previewAvailable: true, truncated: false)))
            await waitForScreen("자료 미리보기 \(waits)") {
                screen.settle()
                return screen.identifiers().contains("project-material-attach")
            }
            XCTAssertEqual(screen.isEnabled("project-material-attach"), !waits)
            XCTAssertEqual(screen.texts().contains(HomeStartCopy.materialWaitsForSend), waits)
        }
    }

    func testAPickedAccountIsUsedOnceAndTheNextChatFollowsTheServerDefault() async throws {
        let (desk, stores, router, screen) = try await openApp(picking, provider: "local-llm")
        defer { screen.close() }
        await startNewChat("a", stores, router)
        await pick("cx2", desk, stores)
        desk.server.reply(openChat, chat(seq: 7))
        desk.server.reply(firstMessage, #"{"sessionId":"pm-1","status":"sent"}"#)
        await waitForScreen("고른 계정 안내") {
            screen.settle()
            return screen.texts().contains("시작 AI: Codex · 계정 cx2")
        }
        await pressSend("명단을 정리해 줘", stores, screen)
        await waitForScreen("전달된 대화") { self.root(router) == "pm-1" }
        XCTAssertTrue(desk.server.requests(openChat).first?.body.contains(#""accountId":"cx2""#) == true)
        XCTAssertNil(picked(stores))

        desk.server.reply(request, #"{"kind":"delivered","bindingId":"bind-1","homeMessageId":"hm-1","projectId":"b","sessionId":"b1"}"#)
        await startNewChat("b", stores, router)
        await waitForScreen("기본 AI 안내") {
            screen.settle()
            return screen.texts().contains("시작 AI: 컴퓨터에 정한 기본 AI")
        }
        await pressSend("지출을 정리해 줘", stores, screen)
        await waitForScreen("다음 대화") { self.root(router) == "b1" && stores.projectSession.state.session?.id == "b1" }
        XCTAssertEqual(stores.projectSession.state.session?.provider, "local-llm")
        XCTAssertEqual(desk.server.requests("POST /api/orchestration/projects/b/pm").count, 0)
        XCTAssertEqual(desk.server.requests(request).count, 1)
        XCTAssertFalse(desk.server.requests(request).first?.body.contains("account") == true)
    }

    func testAnAccountOfAnUnseenProviderIsUsedOnceAndARepickStays() async throws {
        let unseen = #"""
        {"settings":{"mobile":{"allowConversationAccountSwitch":true}},
        "providers":[{"id":"nova-cli","displayName":"노바","aliases":["nova"],"loginCommand":"nova login"}],
        "projects":[{"id":"a","name":"독서 모임","path":"/a","defaultProvider":"nova"},
        {"id":"b","name":"가계부","path":"/b","defaultProvider":"nova"}],"sessions":[]}
        """#
        let nova = ProviderId("nova-cli")
        let (desk, stores, router, screen) = try await openApp(unseen)
        defer { screen.close() }
        await startNewChat("a", stores, router)
        await pick("cx2", desk, stores, of: nova)
        await waitForScreen("고른 계정 안내") {
            screen.settle()
            return screen.texts().contains("시작 AI: 노바 · 계정 cx2")
        }
        desk.server.reply(openChat, chat(seq: 7))
        desk.server.reply(firstMessage, #"{"sessionId":"pm-1","status":"sent"}"#)
        let held = "desk.tail.ts.net \(openChat)"
        desk.server.hold(held)
        await pressSend("명단을 정리해 줘", stores, screen)
        await waitForScreen("대화 만들기 요청") { desk.server.waiting(held) == 1 }
        await pick("cx3", desk, stores, of: nova)
        desk.server.release(held)
        await waitForScreen("전달된 대화") { self.root(router) == "pm-1" }
        XCTAssertTrue(desk.server.requests(openChat).first?.body.contains(#""accountId":"cx2""#) == true)
        XCTAssertEqual(picked(stores, of: nova), "cx3")

        let openNext = "POST /api/orchestration/projects/b/pm"
        desk.server.reply(openNext, #"{"session":{"id":"b1","projectId":"b","title":"가계부 PM","status":"idle","role":"pm"},"seq":9}"#)
        desk.server.reply("POST /api/sessions/b1/messages", #"{"sessionId":"b1","status":"sent"}"#)
        await startNewChat("b", stores, router)
        await pressSend("지출을 정리해 줘", stores, screen)
        await waitForScreen("다음 대화") { self.root(router) == "b1" }
        XCTAssertTrue(desk.server.requests(openNext).first?.body.contains(#""accountId":"cx3""#) == true)
        XCTAssertNil(picked(stores, of: nova))
    }

    func testAPickedAccountStaysUntilTheServerSaysTheChatWasMade() async throws {
        for status in [500, 0] {
            let (desk, stores, router, screen) = try await openApp(picking)
            defer { screen.close() }
            await startNewChat("a", stores, router)
            await pick("cx2", desk, stores)
            desk.server.reply(openChat, status: status, #"{"error":{"code":"internal","message":"잠시 뒤 다시"}}"#)
            desk.server.reply(firstMessage, #"{"sessionId":"pm-1","status":"sent"}"#)
            await pressSend("명단을 정리해 줘", stores, screen)
            await waitForScreen("실패 \(status)") {
                if case .error = stores.orchestrator.state.projectRequestState { return true }
                return false
            }
            XCTAssertEqual(picked(stores), "cx2", "\(status)")

            desk.server.reply(openChat, chat(seq: 7))
            await pressSend("명단을 정리해 줘", stores, screen)
            await waitForScreen("다시 보낸 대화") { self.root(router) == "pm-1" }
            XCTAssertTrue(desk.server.requests(openChat).last?.body.contains(#""accountId":"cx2""#) == true, "\(status)")
            XCTAssertNil(picked(stores), "\(status)")
        }
    }

    func testAnAccountPickedWhileWaitingSurvivesTheLateAnswer() async throws {
        for next in ["cx3", "cx2"] {
            let (desk, stores, router, screen) = try await openApp(picking)
            defer { screen.close() }
            await startNewChat("a", stores, router)
            await pick("cx2", desk, stores)
            desk.server.reply(openChat, chat(seq: 7))
            desk.server.reply(firstMessage, #"{"sessionId":"pm-1","status":"sent"}"#)
            let held = "desk.tail.ts.net \(openChat)"
            desk.server.hold(held)
            await pressSend("명단을 정리해 줘", stores, screen)
            await waitForScreen("대화 만들기 요청") { desk.server.waiting(held) == 1 }
            await pick(next, desk, stores)
            desk.server.release(held)
            await waitForScreen("전달된 대화") { self.root(router) == "pm-1" }
            XCTAssertTrue(desk.server.requests(openChat).first?.body.contains(#""accountId":"cx2""#) == true, next)
            XCTAssertEqual(picked(stores), next)
        }
    }

    func testAChatThatAlreadyExistedDoesNotUseUpThePickedAccount() async throws {
        let (desk, stores, router, screen) = try await openApp(picking)
        defer { screen.close() }
        await startNewChat("a", stores, router)
        await pick("cx2", desk, stores)
        desk.server.reply(openChat, chat(seq: 0))
        desk.server.reply(firstMessage, #"{"sessionId":"pm-1","status":"sent"}"#)
        await pressSend("명단을 정리해 줘", stores, screen)
        await waitForScreen("있던 대화") { self.root(router) == "pm-1" }
        XCTAssertEqual(picked(stores), "cx2")
    }

    func testAnUnreadableSeqStillStartsTheChatAndKeepsThePickedAccount() async throws {
        let session = #""session":{"id":"pm-1","projectId":"a","title":"독서 모임 PM","status":"idle","role":"pm"}"#
        let cases: [(seq: String, kept: String?)] = [
            (#","seq":7"#, nil), (#","seq":0"#, "cx2"), ("", "cx2"), (#","seq":null"#, "cx2"),
            (#","seq":"abc""#, "cx2"), (#","seq":"5""#, "cx2"), (#","seq":1.5"#, "cx2"),
        ]
        for item in cases {
            let (desk, stores, router, screen) = try await openApp(picking)
            defer { screen.close() }
            await startNewChat("a", stores, router)
            await pick("cx2", desk, stores)
            desk.server.reply(openChat, "{\(session)\(item.seq)}")
            desk.server.reply(firstMessage, #"{"sessionId":"pm-1","status":"sent"}"#)
            await pressSend("명단을 정리해 줘", stores, screen)
            await waitForScreen("시작한 대화 \(item.seq)") { self.root(router) == "pm-1" }
            XCTAssertEqual(desk.server.requests(firstMessage).count, 1, item.seq)
            XCTAssertEqual(picked(stores), item.kept, item.seq)
        }
    }

    func testAMadeChatUsesUpThePickedAccountEvenIfItsFirstMessageFails() async throws {
        let (desk, stores, router, screen) = try await openApp(picking)
        defer { screen.close() }
        await startNewChat("a", stores, router)
        await pick("cx2", desk, stores)
        desk.server.reply(openChat, chat(seq: 7))
        desk.server.reply(firstMessage, status: 500, #"{"error":{"code":"internal","message":"잠시 뒤 다시"}}"#)
        await pressSend("명단을 정리해 줘", stores, screen)
        await waitForScreen("첫 말 실패") {
            if case .error = stores.orchestrator.state.projectRequestState { return true }
            return false
        }
        XCTAssertNil(picked(stores))
        XCTAssertEqual(stores.orchestrator.state.composerText, "명단을 정리해 줘")
    }

    func testTheNewTaskScreenNamesItsOwnAIBeforeSending() async throws {
        let listed = #"""
        {"projects":[{"id":"a","name":"독서 모임","path":"/a","defaultProvider":"local-llm"},
        {"id":"b","name":"가계부","path":"/b"}],"sessions":[]}
        """#
        let (_, stores, router, screen) = try await openApp(listed)
        defer { screen.close() }
        await startNewChat("b", stores, router)
        router.push(.newProjectSession(projectId: "a", projectName: "독서 모임"))
        await waitForScreen("새 작업의 시작 AI") {
            screen.settle()
            return screen.texts().contains("시작 AI: local-llm · 기본 계정")
        }
    }

    func testANewTaskUsesThePickedAccountOnce() async throws {
        for (status, left) in [(500, "cx2"), (200, nil)] as [(Int, String?)] {
            let (desk, stores, router, screen) = try await openApp(picking)
            defer { screen.close() }
            await startNewChat("a", stores, router)
            await pick("cx2", desk, stores)
            desk.server.reply(
                "POST /api/sessions", status: status,
                status == 200
                    ? #"{"session":{"id":"a1","projectId":"a","title":"새 작업","status":"idle","role":"agent"}}"#
                    : #"{"error":{"code":"internal","message":"잠시 뒤 다시"}}"#
            )
            router.push(.newProjectSession(projectId: "a", projectName: "독서 모임"))
            await waitForScreen("새 작업의 초안") {
                screen.settle()
                return screen.identifiers().contains { $0.hasPrefix("starter-usage-") }
            }
            let starter = try XCTUnwrap(screen.identifiers().first { $0.hasPrefix("starter-usage-") })
            XCTAssertTrue(screen.press(starter))
            await waitForScreen("새 작업의 보내기 단추") {
                screen.settle()
                return screen.isEnabled("new-session-composer-send")
            }
            XCTAssertTrue(screen.texts().contains("시작 AI: Codex · 계정 cx2"))
            XCTAssertTrue(screen.press("new-session-composer-send"))
            await waitForScreen("새 작업 \(status)") {
                screen.settle()
                return desk.server.requests("POST /api/sessions").count == 1
                    && (status == 200 ? self.root(router) == "a1" : screen.isEnabled("new-session-composer-send"))
            }
            XCTAssertTrue(desk.server.requests("POST /api/sessions").first?.body.contains(#""accountId":"cx2""#) == true)
            XCTAssertEqual(picked(stores), left)
        }
    }

    func testALateAnswerOfThePreviousComputerKeepsTheNewPick() {
        let reducer = AccountFailoverReducer()
        let account = ProviderAccountItem(
            id: "cx2", provider: .codex, label: "계정 2", authMode: "subscription_cli", enabled: true, priority: 0, verificationState: "verified"
        )
        let listed = AccountFailoverSnapshot(policies: [:], accounts: [account], allowConversationAccountSwitch: true)
        func picking(_ state: AccountFailoverState) -> AccountFailoverState {
            let loading = reducer.reduce(state: state, intent: .load).state
            let loaded = reducer.reduce(state: loading, intent: .loaded(listed, generation: loading.loadGeneration, startEpoch: 0)).state
            return reducer.reduce(state: loaded, intent: .selectConversationAccount(provider: .codex, accountId: "cx2")).state
        }
        let first = picking(AccountFailoverState())
        let sent = NewChatSelection(first.settingsSlice).account(defaultProvider: "codex", providers: knownProviders)
        XCTAssertEqual(sent?.accountId, "cx2")
        let second = picking(reducer.reduce(state: first, intent: .resetForConnectionChange).state)
        guard let sent else { return }
        XCTAssertEqual(reducer.reduce(state: second, intent: .newChatAccountUsed(sent)).state, second)
        XCTAssertTrue(reducer.reduce(state: first, intent: .newChatAccountUsed(sent)).state.settingsSlice.selectedNewChatAccounts.isEmpty)
    }

    func testTheComposerNamesTheAIOfANewChatWithoutKnowingTheProvider() {
        let none = NewChatSelection.empty
        XCTAssertEqual(none.startLabel(defaultProvider: nil, providers: knownProviders), "시작 AI: 컴퓨터에 정한 기본 AI")
        XCTAssertEqual(none.startLabel(defaultProvider: "codex", providers: knownProviders), "시작 AI: Codex · 기본 계정")
        XCTAssertEqual(none.startLabel(defaultProvider: "local-llm", providers: knownProviders), "시작 AI: local-llm · 기본 계정")
        XCTAssertEqual(none.startLabel(defaultProvider: "nova-cli", providers: knownProviders), "시작 AI: nova-cli · 기본 계정")
    }
}
#endif
