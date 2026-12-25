#if os(macOS)
@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import SwiftUI
import XCTest

@MainActor @Observable
private final class MemoSwitch {
    var isShown = true
}

private struct SwitchedMemo: View {
    let memo: MemoSwitch
    let scratchpad: ProjectScratchpad

    var body: some View {
        if memo.isShown {
            scratchpad
        } else {
            Text("닫힘")
        }
    }
}

@MainActor
final class ProjectNoteThinkTests: XCTestCase {
    let create = "POST /api/sessions"
    private let held = "desk.tail.ts.net POST /api/sessions"
    let folder = FileManager.default.temporaryDirectory.appending(path: "project-notes-\(UUID().uuidString)")

    struct Phone {
        let desk: ScreenActionDesk
        let tokens: ScreenActionTokenStore
        let profiles: RemoteProfileStore
        let connection: ConnectionStore
        let notes: ProjectNotes
        let editor: ProjectNotes.Editor
        let workspace: WorkspaceClient

        @MainActor var note: String { notes.value(for: editor.project, in: editor.scope) }
    }

    func phone(scope: MobileScope = .standard) async throws -> Phone {
        let desk = try await ScreenActionDesk(scope: scope)
        desk.server.reply(create, #"{"status":"started","sessionId":"think-1"}"#)
        let directory = folder
        addTeardownBlock { try? FileManager.default.removeItem(at: directory) }
        let connection = ConnectionStore(initialState: ConnectionState(), reducer: ConnectionReducer()) { _, _ in }
        connection.send(.pairingSucceeded(desk.profile, attemptId: 0))
        let notes = ProjectNotes()
        notes.select(DirectoryScope(connection.state))
        let tokens = ScreenActionTokenStore()
        try tokens.saveToken("desk-token", forKey: "token.\(desk.profile.id)")
        let profiles = store(desk.api, tokens)
        let workspace = workspace(desk.profile, in: profiles, api: desk.api)
        notes.thinking.workspace = { _ in workspace }
        return Phone(
            desk: desk, tokens: tokens, profiles: profiles, connection: connection, notes: notes,
            editor: notes.editor(for: "atlas", in: DirectoryScope(connection.state)),
            workspace: workspace
        )
    }

    func store(_ api: AgentFlowAPIClient, _ tokens: ScreenActionTokenStore) -> RemoteProfileStore {
        RemoteProfileStore(
            tokenStore: tokens, apiClient: api,
            roomOutbox: RoomOutbox(directory: folder.appending(path: "rooms")),
            noteVault: ProjectNoteVault(directory: folder.appending(path: "notes"))
        )
    }

    func workspace(
        _ profile: RemoteHostProfile, in profiles: RemoteProfileStore, api: AgentFlowAPIClient
    ) -> WorkspaceClient {
        LiveAgentFlowRepository(apiClient: api, profileStore: profiles, signer: ScreenActionSigner()).workspace(for: profile)
    }

    func storedFiles() throws -> [URL] {
        let notes = folder.appending(path: "notes")
        guard FileManager.default.fileExists(atPath: notes.path) else { return [] }
        return try FileManager.default.subpathsOfDirectory(atPath: notes.path)
            .map { notes.appending(path: $0) }
            .filter { !$0.hasDirectoryPath && (try? FileManager.default.contentsOfDirectory(atPath: $0.path)) == nil }
    }

    func start(_ text: String, on phone: Phone, opened: @escaping @MainActor (String) -> Void) {
        phone.notes.thinking.start(text, from: phone.editor, notes: phone.notes, connection: phone.connection, opened: opened)
    }

    func restarted(_ phone: Phone) async -> String {
        let notes = ProjectNotes()
        notes.select(phone.editor.scope)
        let workspace = workspace(phone.desk.profile, in: store(phone.desk.api, phone.tokens), api: phone.desk.api)
        await notes.restore("atlas", in: phone.editor.scope, from: workspace)
        return notes.value(for: "atlas", in: phone.editor.scope)
    }

    private static func row(
        _ id: String, mode: String? = "ideation", project: String? = nil, archived: String? = nil,
        provider: String = "codex"
    ) -> [String: Any] {
        var row: [String: Any] = [
            "id": id, "title": "제목 \(id)", "provider": provider, "updatedAt": 1_700_000_000_000
        ]
        if let mode { row["sessionMode"] = mode }
        if let project { row["projectId"] = project }
        if let archived { row["archivedAt"] = archived }
        return row
    }

    private func directory(_ sessions: [[String: Any]], on phone: Phone) async throws
        -> (projects: [ProjectSummary], capabilities: PhaseBServerCapabilities, thinkSessions: [ProjectSessionSummary]) {
        let snapshot: [String: Any] = [
            "projects": [["id": "atlas", "name": "Atlas", "path": "/work/atlas"]], "sessions": sessions
        ]
        let data = try JSONSerialization.data(withJSONObject: snapshot)
        phone.desk.server.reply("GET /api/snapshot", String(decoding: data, as: UTF8.self))
        return try await phone.desk.repository.fetchProjectDirectory()
    }

    private func projects(
        _ sessions: [ProjectSessionSummary] = [],
        effect: @escaping @MainActor (ProjectsEffect) -> Void = { _ in }
    ) -> ProjectsStore {
        ProjectsStore(initialState: ProjectsState(thinkSessions: sessions), reducer: ProjectsReducer()) { next, _ in
            effect(next)
        }
    }

    func sheet(
        _ memo: String, on phone: Phone, projects: ProjectsStore? = nil,
        opened: @escaping @MainActor (String) -> Void = { _ in },
        save: @escaping (String) -> Void = { _ in }
    ) -> ProjectScratchpad {
        ProjectScratchpad(
            note: memo, draft: memo, editor: phone.editor, notes: phone.notes, connection: phone.connection,
            opened: opened, projects: projects, save: save
        )
    }

    private func past(_ screen: HostedScreen) -> Set<String> {
        Set(screen.identifiers().filter { $0.hasPrefix("project-note-past-") })
    }

    func failed(_ phone: Phone) async {
        await waitForScreen("실패가 보임") {
            phone.notes.thinking.failure(phone.editor) != nil && !phone.notes.thinking.isSending(phone.editor)
        }
    }

    func testTwoPressesStartOneThinkingConversationWithTheWebValues() async throws {
        let phone = try await phone()
        phone.desk.server.hold(held)
        var opened: [String] = []
        start("  아이디어  ", on: phone) { opened.append($0) }
        start("  아이디어  ", on: phone) { opened.append($0) }
        await waitForScreen("요청이 서버에 닿음") { phone.desk.server.waiting(self.held) == 1 }
        XCTAssertTrue(phone.notes.thinking.isSending(phone.editor))
        XCTAssertEqual(phone.note, "  아이디어  ")
        phone.desk.server.release(held)
        await waitForScreen("대화가 열림") { !opened.isEmpty && !phone.notes.thinking.isSending(phone.editor) }

        XCTAssertEqual(opened, ["think-1"])
        let sent = phone.desk.server.requests(create)
        XCTAssertEqual(sent.count, 1)
        let body = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(try XCTUnwrap(sent.first).body.utf8)) as? NSDictionary)
        XCTAssertEqual(body, ["role": "agent", "sessionMode": "ideation", "lens": "free_brainstorm", "input": ["text": "아이디어"]])
        XCTAssertEqual(phone.note, "")
        let kept = await restarted(phone)
        XCTAssertEqual(kept, "")
    }

    func testAFailedStartKeepsTheMemoAfterARestart() async throws {
        for reply in [
            (409, #"{"error":{"code":"provider_disabled","message":"지금은 시작할 수 없습니다"}}"#, "지금은 시작할 수 없습니다"),
            (200, #"{"status":"blocked","sessionId":"think-1"}"#, "서버가 대화를 시작하지 않았어요."),
            (0, "", "생각 세션을 시작할 수 없습니다.")
        ] {
            let phone = try await phone()
            phone.desk.server.reply(create, status: reply.0, reply.1)
            var opened: [String] = []
            start("남아야 하는 메모 \(reply.0)", on: phone) { opened.append($0) }
            await failed(phone)

            XCTAssertEqual(opened, [])
            let failure = try XCTUnwrap(phone.notes.thinking.failure(phone.editor))
            XCTAssertTrue(failure.hasPrefix("생각 세션을 시작할 수 없습니다."), failure)
            XCTAssertTrue(failure.contains(reply.2), failure)
            XCTAssertEqual(phone.note, "남아야 하는 메모 \(reply.0)")
            let kept = await restarted(phone)
            XCTAssertEqual(kept, "남아야 하는 메모 \(reply.0)")
        }
    }

    func testAViewOnlyPhoneSeesTheButtonAndReasonAndSendsNothing() async throws {
        let phone = try await phone(scope: .readonly)
        let screen = HostedScreen(
            ProjectNoteThinkButton(
                text: "아이디어", editor: phone.editor, notes: phone.notes, connection: phone.connection, opened: { _ in }
            )
        )
        defer { screen.close() }
        XCTAssertNotNil(screen.element("project-note-think"))
        XCTAssertFalse(screen.isEnabled("project-note-think"))
        XCTAssertTrue(screen.shows("보기 전용 기기에서는 생각 정리를 시작할 수 없어요."))

        start("아이디어", on: phone) { _ in XCTFail("보기 전용에서 대화를 열면 안 됩니다") }
        await failed(phone)
        XCTAssertEqual(phone.desk.server.requests(create), [])
        XCTAssertEqual(phone.note, "아이디어")
    }

    func testAPhoneThatMustPairAgainKeepsTheButtonAndSaysWhy() async throws {
        let phone = try await phone()
        phone.connection.send(.sessionUnauthorized)
        let screen = HostedScreen(
            ProjectNoteThinkButton(
                text: "아이디어", editor: phone.editor, notes: phone.notes, connection: phone.connection, opened: { _ in }
            )
        )
        defer { screen.close() }
        XCTAssertNotNil(screen.element("project-note-think"))
        XCTAssertFalse(screen.isEnabled("project-note-think"))
        XCTAssertTrue(screen.shows("연결 상태를 확인하세요."))
    }

    func testSavingOrErasingWhileThePhoneMustPairAgainSaysTheMemoWasNotKept() async throws {
        let phone = try await phone()
        phone.notes.thinking.workspace = { $0.state.workspace }
        phone.connection.send(.sessionUnauthorized)
        let scope = DirectoryScope(phone.connection.state)
        phone.notes.select(scope)
        let saved = phone.notes.editor(for: "atlas", in: scope)
        let erased = phone.notes.editor(for: "other", in: scope)

        phone.notes.thinking.keep("아이디어", from: saved, notes: phone.notes, connection: phone.connection)
        phone.notes.thinking.erase(from: erased, notes: phone.notes, connection: phone.connection)

        XCTAssertEqual(phone.notes.thinking.failure(saved), "메모를 이 기기에 저장하지 못했어요.")
        XCTAssertEqual(phone.notes.thinking.failure(erased), "메모를 이 기기에 저장하지 못했어요.")
    }

    func testAnAnswerThatArrivesAfterClosingTheMemoOpensNothingUnlessItWasReopened() async throws {
        for reopened in [false, true] {
            let phone = try await phone()
            phone.desk.server.hold(held)
            let memo = MemoSwitch()
            var opened: [String] = []
            var effects: [ProjectsEffect] = []
            let screen = HostedScreen(SwitchedMemo(memo: memo, scratchpad: sheet(
                "아이디어", on: phone, projects: projects { effects.append($0) }, opened: { opened.append($0) }
            )))
            defer { screen.close() }
            XCTAssertTrue(screen.press("project-note-think"))
            await waitForScreen("요청이 서버에 닿음") { phone.desk.server.waiting(self.held) == 1 }
            memo.isShown = false
            screen.settle()
            XCTAssertNil(screen.element("project-note-think"))
            if reopened {
                memo.isShown = true
                screen.settle()
                XCTAssertNotNil(screen.element("project-note-think"))
            }
            phone.desk.server.release(held)
            await waitForScreen("시작이 끝남") { !effects.isEmpty && !phone.notes.thinking.isSending(phone.editor) }

            XCTAssertEqual(opened, reopened ? ["think-1"] : [])
            XCTAssertEqual(effects, [.fetchProjects])
            XCTAssertEqual(phone.note, "")
        }
    }

    func testAnUnansweredStartReloadsTheListEvenAfterTheMemoWasClosed() async throws {
        for reopened in [false, true] {
            let phone = try await phone()
            phone.desk.server.reply(create, status: 502, "")
            phone.desk.server.hold(held)
            let memo = MemoSwitch()
            var effects: [ProjectsEffect] = []
            let screen = HostedScreen(SwitchedMemo(memo: memo, scratchpad: sheet(
                "아이디어", on: phone, projects: projects { effects.append($0) }
            )))
            defer { screen.close() }
            XCTAssertTrue(screen.press("project-note-think"))
            await waitForScreen("요청이 서버에 닿음") { phone.desk.server.waiting(self.held) == 1 }
            memo.isShown = false
            screen.settle()
            if reopened {
                memo.isShown = true
                screen.settle()
                XCTAssertNotNil(screen.element("project-note-think"))
            }
            phone.desk.server.release(held)
            await failed(phone)
            screen.settle()

            XCTAssertEqual(effects, [.fetchProjects])
            XCTAssertEqual(phone.note, "아이디어")
        }
    }

    func testPressingTheButtonStartsAndOpensTheConversation() async throws {
        let phone = try await phone()
        var opened: [String] = []
        let screen = HostedScreen(
            ProjectNoteThinkButton(
                text: "아이디어", editor: phone.editor, notes: phone.notes, connection: phone.connection,
                opened: { opened.append($0) }
            )
        )
        defer { screen.close() }
        XCTAssertTrue(screen.press("project-note-think"))
        await waitForScreen("대화가 열림") { opened == ["think-1"] }
        XCTAssertEqual(phone.desk.server.requests(create).count, 1)
    }

    func testSavingOrClosingTheMemoSendsNothing() async throws {
        let phone = try await phone()
        let screen = HostedScreen(
            ProjectScratchpad(
                note: "", draft: "아이디어", editor: phone.editor, notes: phone.notes, connection: phone.connection,
                opened: { _ in XCTFail("누르지 않았는데 대화를 열었습니다") }, save: { _ in }
            )
        )
        screen.close()
        phone.notes.thinking.keep("아이디어", from: phone.editor, notes: phone.notes, connection: phone.connection)
        try await Task.sleep(for: .milliseconds(100))

        XCTAssertEqual(phone.desk.server.requests(create), [])
        let kept = await restarted(phone)
        XCTAssertEqual(kept, "아이디어")
    }

    func testTheMemoIsEncryptedAndOnlyThisPairingReadsIt() async throws {
        let phone = try await phone()
        let workspace = phone.workspace
        try await workspace.saveProjectNote("비밀 아이디어", for: "atlas")

        let files = try storedFiles()
        XCTAssertEqual(files.count, 1)
        let stored = try Data(contentsOf: try XCTUnwrap(files.first))
        XCTAssertNil(stored.range(of: Data("비밀 아이디어".utf8)))
        let other = try await workspace.projectNote("other")
        XCTAssertEqual(other, "")

        try await phone.profiles.saveProfile(phone.desk.profile, bearerToken: "next-pairing")
        let afterPairing = try await workspace.projectNote("atlas")
        XCTAssertEqual(afterPairing, "")
    }

    func testTheListShowsOnlyProjectlessEverydayConversationsNewestFirst() async throws {
        let phone = try await phone()
        let loaded = try await directory([
            Self.row("general", mode: "general"),
            Self.row("ideation"),
            Self.row("doc", mode: "doc", provider: "never-seen"),
            Self.row("code", mode: "code"),
            Self.row("unknown", mode: "something-new"),
            Self.row("no-mode", mode: nil),
            Self.row("in-project", project: "atlas"),
            Self.row("archived", archived: "2026-01-01T00:00:00Z")
        ], on: phone)

        XCTAssertEqual(loaded.thinkSessions.map(\.id), ["doc", "ideation", "general"])
        XCTAssertEqual(loaded.thinkSessions.first?.title, "제목 doc")
        XCTAssertNotNil(loaded.thinkSessions.first?.updatedAt)
        XCTAssertEqual(loaded.projects.map(\.id), ["atlas"])
        XCTAssertEqual(loaded.projects.first?.sessions.map(\.id), ["in-project"])
    }

    func testTheListKeepsFiveAndCanBeEmpty() async throws {
        let phone = try await phone()
        let six = try await directory((1...6).map { Self.row("t\($0)") }, on: phone)
        XCTAssertEqual(six.thinkSessions.map(\.id), ["t6", "t5", "t4", "t3", "t2"])
        let none = try await directory([Self.row("code", mode: "code")], on: phone)
        XCTAssertEqual(none.thinkSessions, [])
    }

    func testAPastConversationOpensFromUnderTheMemoOnAViewOnlyPhone() async throws {
        let phone = try await phone(scope: .readonly)
        let loaded = try await directory(
            [Self.row("past-1"), Self.row("past-2", provider: "never-seen")], on: phone
        )
        var opened: [String] = []
        var saved: [String] = []
        let screen = HostedScreen(ProjectScratchpad(
            note: "", draft: "아이디어", editor: phone.editor, notes: phone.notes, connection: phone.connection,
            opened: { opened.append($0) }, projects: projects(loaded.thinkSessions), save: { saved.append($0) }
        ))
        defer { screen.close() }

        XCTAssertEqual(past(screen), ["project-note-past-past-1", "project-note-past-past-2"])
        XCTAssertFalse(screen.isEnabled("project-note-think"))
        XCTAssertTrue(screen.isEnabled("project-note-erase"))
        XCTAssertTrue(screen.press("project-note-past-past-2"))
        XCTAssertEqual(opened, ["past-2"])
        XCTAssertEqual(saved, ["아이디어"])
    }

    func testWithoutPastConversationsThereAreNoRows() async throws {
        let phone = try await phone()
        let screen = HostedScreen(sheet("", on: phone, projects: projects()))
        defer { screen.close() }
        XCTAssertNotNil(screen.element("project-note-erase"))
        XCTAssertFalse(screen.isEnabled("project-note-erase"))
        XCTAssertEqual(past(screen), [])
    }

    func testTheMemoScreenSaysItStaysOnThisPhone() async throws {
        let phone = try await phone()
        let screen = HostedScreen(sheet("아이디어", on: phone))
        defer { screen.close() }
        let line = try XCTUnwrap(screen.element("project-note-local") as? NSObject)
        let shown = ["accessibilityLabel", "accessibilityValue"].compactMap { line.value(forKey: $0) as? String }
        XCTAssertTrue(shown.contains("이 iPhone에만 남아요. 누르기 전에는 보내지 않아요."), "\(shown)")
    }

    func testABlankMemoCannotStart() async throws {
        let phone = try await phone()
        let screen = HostedScreen(sheet(" \n ", on: phone))
        defer { screen.close() }
        XCTAssertNotNil(screen.element("project-note-think"))
        XCTAssertFalse(screen.isEnabled("project-note-think"))
        start(" \n ", on: phone) { _ in XCTFail("빈 메모로 대화를 열면 안 됩니다") }
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertEqual(phone.desk.server.requests(create), [])
    }

    func testReopeningTheMemoWhileSendingStartsNothingMore() async throws {
        let phone = try await phone()
        phone.desk.server.hold(held)
        var opened: [String] = []
        start("아이디어", on: phone) { opened.append($0) }
        await waitForScreen("요청이 서버에 닿음") { phone.desk.server.waiting(self.held) == 1 }
        let reopened = HostedScreen(sheet("아이디어", on: phone, opened: { opened.append($0) }))
        defer { reopened.close() }
        XCTAssertNotNil(reopened.element("project-note-think"))
        XCTAssertFalse(reopened.isEnabled("project-note-think"))
        XCTAssertFalse(reopened.isEnabled("project-note-erase"))
        start("아이디어", on: phone) { opened.append($0) }
        phone.desk.server.release(held)
        await waitForScreen("대화가 열림") { !opened.isEmpty && !phone.notes.thinking.isSending(phone.editor) }

        XCTAssertEqual(opened, ["think-1"])
        XCTAssertEqual(phone.desk.server.requests(create).count, 1)
    }

    func testStartingAsksForTheConversationListAgain() async throws {
        let phone = try await phone()
        var effects: [ProjectsEffect] = []
        var opened: [String] = []
        let screen = HostedScreen(sheet(
            "아이디어", on: phone, projects: projects { effects.append($0) }, opened: { opened.append($0) }
        ))
        defer { screen.close() }
        XCTAssertTrue(screen.press("project-note-think"))
        await waitForScreen("대화가 열림") { opened == ["think-1"] }
        XCTAssertEqual(effects, [.fetchProjects])
    }

    func testAnUnansweredStartSaysItMayHaveStartedAndSendsOnce() async throws {
        let phone = try await phone()
        phone.desk.server.reply(create, status: 502, "{}")
        start("아이디어", on: phone) { _ in XCTFail("응답이 없는데 대화를 열었습니다") }
        await failed(phone)
        try await Task.sleep(for: .milliseconds(200))

        XCTAssertEqual(
            phone.notes.thinking.failure(phone.editor),
            "응답을 받지 못했어요. 대화가 시작됐을 수 있으니 지난 생각 정리를 확인해 주세요."
        )
        XCTAssertEqual(phone.desk.server.requests(create).count, 1)
        XCTAssertEqual(phone.note, "아이디어")
    }

    func testAServerFailureWithAReasonIsNotARefusalBecauseItMayHaveStarted() async throws {
        for status in [500, 502] {
            let phone = try await phone()
            phone.desk.server.reply(create, status: status, #"{"error":{"code":"internal_error","message":"첫 턴 저장 실패"}}"#)
            start("아이디어", on: phone) { _ in XCTFail("서버가 실패했는데 대화를 열었습니다") }
            await failed(phone)

            XCTAssertEqual(
                phone.notes.thinking.failure(phone.editor),
                "응답을 받지 못했어요. 대화가 시작됐을 수 있으니 지난 생각 정리를 확인해 주세요.",
                "\(status)"
            )
            XCTAssertEqual(phone.desk.server.requests(create).count, 1)
            XCTAssertEqual(phone.note, "아이디어")
        }
    }

    func testErasingRemovesTheStoredMemoAndSendsNothing() async throws {
        let phone = try await phone(scope: .readonly)
        try await phone.notes.keep("지울 메모", from: phone.editor, to: phone.workspace).value
        let before = await restarted(phone)
        XCTAssertEqual(before, "지울 메모")

        sheet("지울 메모", on: phone).erase()
        try await phone.notes.inOrder {}.value

        XCTAssertEqual(phone.note, "")
        let after = await restarted(phone)
        XCTAssertEqual(after, "")
        XCTAssertEqual(phone.desk.server.requests(create), [])
    }

    func testAnAnswerThatArrivesAfterChangingTheComputerOpensNothing() async throws {
        let phone = try await phone()
        phone.desk.server.hold(held)
        start("아이디어", on: phone) { _ in XCTFail("다른 컴퓨터에서 앞 컴퓨터의 대화를 열었습니다") }
        await waitForScreen("요청이 서버에 닿음") { phone.desk.server.waiting(self.held) == 1 }
        let other = try ScreenActionDesk.host("other")
        try await phone.profiles.saveProfile(other, bearerToken: "other-token")
        _ = try await phone.profiles.selectProfile(id: other.id)
        phone.connection.send(.pairingSucceeded(other, attemptId: phone.connection.state.pairingAttemptId))
        XCTAssertEqual(phone.connection.state.activeProfile?.id, other.id)
        phone.notes.select(DirectoryScope(phone.connection.state))
        phone.desk.server.release(held)
        await waitForScreen("시작이 끝남") { !phone.notes.thinking.isSending(phone.editor) }
        try await Task.sleep(for: .milliseconds(100))

        XCTAssertNil(phone.notes.thinking.failure(phone.editor))
        let kept = await restarted(phone)
        XCTAssertEqual(kept, "")
    }

    private func pairAgain(_ phone: Phone) -> ProjectNotes.Editor {
        phone.connection.send(.pairingSucceeded(phone.desk.profile, attemptId: phone.connection.state.pairingAttemptId))
        let scope = DirectoryScope(phone.connection.state)
        XCTAssertGreaterThan(scope.generation, phone.editor.scope.generation)
        phone.notes.select(scope)
        return phone.notes.editor(for: "atlas", in: scope)
    }

    func testAFailureFromBeforePairingAgainIsNotShownAfterwards() async throws {
        let phone = try await phone()
        phone.desk.server.reply(create, status: 502, "")
        start("아이디어", on: phone) { _ in XCTFail("응답이 없는데 대화를 열었습니다") }
        await failed(phone)

        XCTAssertNil(phone.notes.failure(pairAgain(phone)))
    }

    func testAFailureThatArrivesAfterPairingAgainIsNotShownOnTheNewPairing() async throws {
        let phone = try await phone()
        phone.desk.server.reply(create, status: 502, "")
        phone.desk.server.hold(held)
        var reloaded = false
        phone.notes.thinking.start(
            "아이디어", from: phone.editor, notes: phone.notes, connection: phone.connection,
            opened: { _ in XCTFail("앞 연결의 대화를 열었습니다") },
            failedAfterClosing: { reloaded = true }
        )
        await waitForScreen("요청이 서버에 닿음") { phone.desk.server.waiting(self.held) == 1 }
        phone.notes.thinking.memoDisappeared(phone.editor)
        try await phone.profiles.saveProfile(phone.desk.profile, bearerToken: "new-token")
        let again = pairAgain(phone)
        XCTAssertTrue(phone.notes.thinking.isSending(again))
        phone.desk.server.release(held)
        await waitForScreen("시작이 끝남") { !phone.notes.thinking.isSending(again) }

        XCTAssertNil(phone.notes.failure(again))
        XCTAssertFalse(reloaded)
    }

    func testAStepThatSucceedsClearsTheErrorAnEarlierStepLeft() async throws {
        let phone = try await phone()
        phone.notes.markUnread(true, for: phone.editor)
        phone.notes.thinking.keep("아이디어", from: phone.editor, notes: phone.notes, connection: phone.connection)
        phone.notes.thinking.erase(from: phone.editor, notes: phone.notes, connection: phone.connection)
        try await phone.notes.inOrder {}.value
        try await Task.sleep(for: .milliseconds(100))

        XCTAssertNil(phone.notes.thinking.failure(phone.editor))
    }

    func testAConversationWithoutAProjectSearchesEveryProject() {
        XCTAssertNil(TranscriptSearch.projectFilter(""))
        XCTAssertNil(TranscriptSearch.projectFilter(nil))
        XCTAssertEqual(TranscriptSearch.projectFilter("atlas"), "atlas")
    }

    func testThinkingAndThePastListWorkWithAnyProvider() async throws {
        let phone = try await phone()
        let providers = ["claude", "codex", "agy", "local-llm"]
        let listed = try await directory(providers.map { Self.row($0, provider: $0) }, on: phone)
        XCTAssertEqual(Set(listed.thinkSessions.map(\.id)), Set(providers))
        for provider in providers {
            phone.desk.server.reply(create, #"{"status":"started","sessionId":"think-\#(provider)","provider":"\#(provider)"}"#)
            var opened: [String] = []
            start("생각 \(provider)", on: phone) { opened.append($0) }
            await waitForScreen("\(provider) 대화가 열림") {
                opened == ["think-\(provider)"] && !phone.notes.thinking.isSending(phone.editor)
            }
        }
        let sent = phone.desk.server.requests(create).map(\.body)
        XCTAssertEqual(sent.count, providers.count)
        XCTAssertFalse(sent.contains { $0.contains("\"provider\"") || $0.contains("\"model\"") })
    }

    func testTheConversationRouteStaysUntilTheConnectionChanges() {
        let router = AppRouter()
        router.selectedTab = .projects
        router.push(.thinkSession(sessionId: "think-1"))
        router.reconcileProjects(["atlas"])
        XCTAssertEqual(router.projectsPath, [.thinkSession(sessionId: "think-1")])
        router.reconcileProjects([])
        XCTAssertEqual(router.projectsPath, [])
    }
}
#endif
