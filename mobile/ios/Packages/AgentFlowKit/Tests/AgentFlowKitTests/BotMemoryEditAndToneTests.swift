#if os(macOS)
@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import SwiftUI
import XCTest

@MainActor
final class BotMemoryEditAndToneTests: XCTestCase {
    private let patch = "PATCH /api/bots/b1/memory/n1"

    private func note(rev: Int = 2, title: String = "규칙", status: String = "active", id: String = "n1") -> String {
        #"{"botId":"b1","noteId":"\#(id)","rev":\#(rev),"title":"\#(title)","body":"본문","bodySha256":"s","provenance":"owner","status":"\#(status)","pinned":false,"priority":7,"scopeRef":"team-a","expiresAt":99999999999999,"createdAt":1,"updatedAt":2,"expiryNoticeEmitted":false}"#
    }

    private func load(_ desk: ScreenActionDesk, canMutate: Bool = true) async -> (BotDashboardMemoryViewModel, LiveBotDashboardMemoryClient) {
        desk.server.reply("GET /api/bots/b1/dashboard", #"{"botId":"b1","state":"empty"}"#)
        desk.server.reply("GET /api/bots/b1/tone", #"{"tone":{"fileName":"tone.md","content":"짧게 말한다","sha256":"abcdef123456","bytes":16,"updatedAt":1}}"#)
        desk.server.reply("GET /api/bots/b1/pages", #"{"pages":[]}"#)
        desk.server.reply("GET /api/bots/b1/memory/pack", #"{"botId":"b1","memoryGeneration":1,"notes":[]}"#)
        desk.server.reply(
            "GET /api/bots/b1/memory",
            #"{"notes":[\#(note()),\#(note(status: "pending", id: "n2")),\#(note(status: "forgotten", id: "n3"))]}"#
        )
        let client = LiveBotDashboardMemoryClient(api: desk.api, profileStore: desk.profiles, boundHost: desk.profile)
        let model = BotDashboardMemoryViewModel()
        await model.loadAll(
            botId: "b1",
            hostId: desk.profile.id,
            authContextKey: "key",
            canMutate: canMutate,
            mutationDisabledReason: canMutate ? nil : "보기 전용 연결에서는 변경할 수 없습니다.",
            client: client
        )
        return (model, client)
    }

    private func sheet(
        _ model: BotDashboardMemoryViewModel,
        _ client: LiveBotDashboardMemoryClient,
        tab: BotDetailWorkspaceTab,
        canMutate: Bool = true
    ) -> HostedScreen {
        HostedScreen(
            BotDetailWorkspaceSheet(
                botId: "b1", botName: "도우미", initialTab: tab, canMutate: canMutate,
                mutationDisabledReason: nil, viewModel: model, client: client
            ),
            height: 3000
        )
    }

    private func editor(_ model: BotDashboardMemoryViewModel, _ client: LiveBotDashboardMemoryClient) throws -> HostedScreen {
        let note = try XCTUnwrap(model.memoryNotes.first { $0.noteId == "n1" })
        return HostedScreen(
            BotMemoryEditSheet(note: note, viewModel: model) { edit in
                await model.updateMemoryNote(note, edit: edit, client: client)
            }
        )
    }

    func testOnlyActiveNotesOfferEditAndReadonlyPhonesCannotPressIt() async throws {
        let desk = try await ScreenActionDesk()
        let (model, client) = await load(desk)
        let screen = sheet(model, client, tab: .memory)
        XCTAssertTrue(screen.isEnabled("bot-memory-edit-n1"))
        XCTAssertNil(screen.element("bot-memory-edit-n2"))
        XCTAssertNil(screen.element("bot-memory-edit-n3"))
        XCTAssertTrue(screen.press("bot-memory-edit-n1"))
        screen.close()

        let readonly = sheet(model, client, tab: .memory, canMutate: false)
        XCTAssertNotNil(readonly.element("bot-memory-edit-n1"))
        XCTAssertFalse(readonly.press("bot-memory-edit-n1"))
        readonly.close()
        XCTAssertTrue(desk.server.requests(patch).isEmpty)
    }

    func testSavePressedInTheEditorUpdatesTheNoteAndKeepsHiddenFields() async throws {
        let desk = try await ScreenActionDesk()
        let (model, client) = await load(desk)
        let screen = try editor(model, client)
        defer { screen.close() }
        desk.server.reply(patch, #"{"note":\#(note(rev: 3))}"#)
        desk.server.reply("GET /api/bots/b1/memory", #"{"notes":[\#(note(rev: 3, title: "새 규칙"))]}"#)
        XCTAssertTrue(screen.press("bot-memory-edit-submit"))
        await waitForScreen("다시 읽은 기억") { model.memoryNotes.first?.rev == 3 && !model.isMutating }

        XCTAssertEqual(model.memoryNotes.first?.title, "새 규칙")
        let sent = desk.server.requests(patch)
        XCTAssertEqual(sent.count, 1)
        XCTAssertEqual(
            try JSONSerialization.jsonObject(with: Data(XCTUnwrap(sent.first).body.utf8)) as? NSDictionary,
            ["expectedRev": 2, "title": "규칙", "body": "본문", "pinned": false, "priority": 7, "scopeRef": "team-a", "expiresAt": 99_999_999_999_999]
        )
    }

    func testConflictShowsTheLatestNoteAndNeedsAConfirmationBeforeOverwriting() async throws {
        let desk = try await ScreenActionDesk()
        let (model, client) = await load(desk)
        let screen = try editor(model, client)
        defer { screen.close() }
        XCTAssertNil(screen.element("bot-memory-edit-accept-latest"))
        desk.server.reply(patch, status: 409, #"{"error":{"code":"memory_revision_conflict","message":"Expected rev 2, actual rev 5"}}"#)
        desk.server.reply("GET /api/bots/b1/memory", #"{"notes":[\#(note(rev: 5, title: "다른 기기가 바꾼 제목"))]}"#)
        XCTAssertTrue(screen.press("bot-memory-edit-submit"))
        await waitForScreen("최신 기억") { model.memoryNotes.first?.rev == 5 && !model.isMutating }
        XCTAssertEqual(model.memoryError, "다른 기기나 턴에서 먼저 변경되었습니다. 최신 목록을 다시 불러와 확인해 주세요.")

        XCTAssertTrue(screen.press("bot-memory-edit-accept-latest"))
        desk.server.reply(patch, #"{"note":\#(note(rev: 6))}"#)
        XCTAssertTrue(screen.press("bot-memory-edit-submit"))
        await waitForScreen("두 번째 저장") { desk.server.requests(patch).count == 2 }
        XCTAssertTrue(try XCTUnwrap(desk.server.requests(patch).last).body.contains(#""expectedRev":5"#))
        XCTAssertTrue(try XCTUnwrap(desk.server.requests(patch).last).body.contains(#""title":"규칙""#))
    }

    func testToneTabShowsTheFileAndTheDesktopOnlyNoticeWithoutWriteButtons() async throws {
        let desk = try await ScreenActionDesk()
        let (model, client) = await load(desk)
        for scheme in [ColorScheme.light, .dark] {
            let screen = HostedScreen(
                BotDetailWorkspaceSheet(
                    botId: "b1", botName: "도우미", initialTab: .tone, canMutate: true,
                    mutationDisabledReason: nil, viewModel: model, client: client
                ),
                colorScheme: scheme
            )
            XCTAssertNotNil(screen.element("bot-tone-content"))
            XCTAssertNotNil(screen.element("bot-tone-mobile-restriction"))
            XCTAssertNil(screen.element("bot-tone-save-button"))
            XCTAssertNil(screen.element("bot-tone-delete-button"))
            screen.close()
        }
        XCTAssertTrue(BotDashboardMemoryPolicy.toneMobileRestrictionKo.contains("데스크톱"))
        XCTAssertTrue(desk.server.requests("PUT /api/bots/b1/tone").isEmpty)
        XCTAssertTrue(desk.server.requests("DELETE /api/bots/b1/tone").isEmpty)
    }
}
#endif
