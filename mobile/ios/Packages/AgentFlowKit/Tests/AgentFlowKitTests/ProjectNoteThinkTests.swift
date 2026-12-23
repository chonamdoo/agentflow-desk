#if os(macOS)
@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import SwiftUI
import XCTest

@MainActor
final class ProjectNoteThinkTests: XCTestCase {
    private let create = "POST /api/sessions"
    private let held = "desk.tail.ts.net POST /api/sessions"
    private let folder = FileManager.default.temporaryDirectory.appending(path: "project-notes-\(UUID().uuidString)")

    private struct Phone {
        let desk: ScreenActionDesk
        let connection: ConnectionStore
        let notes: ProjectNotes
        let editor: ProjectNotes.Editor
        let workspace: WorkspaceClient

        @MainActor var note: String { notes.value(for: editor.project, in: editor.scope) }
    }

    private func phone(scope: MobileScope = .standard) async throws -> Phone {
        let desk = try await ScreenActionDesk(scope: scope)
        desk.server.reply(create, #"{"status":"started","sessionId":"think-1"}"#)
        let directory = folder
        addTeardownBlock { try? FileManager.default.removeItem(at: directory) }
        let connection = ConnectionStore(initialState: ConnectionState(), reducer: ConnectionReducer()) { _, _ in }
        connection.send(.pairingSucceeded(desk.profile, attemptId: 0))
        let notes = ProjectNotes(vault: folder)
        notes.select(DirectoryScope(connection.state))
        let workspace = desk.repository.workspace(for: desk.profile)
        notes.thinking.workspace = { _ in workspace }
        return Phone(
            desk: desk, connection: connection, notes: notes,
            editor: notes.editor(for: "atlas", in: DirectoryScope(connection.state)),
            workspace: workspace
        )
    }

    private func start(_ text: String, on phone: Phone, opened: @escaping @MainActor (String) -> Void) {
        phone.notes.thinking.start(text, from: phone.editor, notes: phone.notes, connection: phone.connection, opened: opened)
    }

    private func restarted(_ phone: Phone) async -> String {
        let notes = ProjectNotes(vault: folder)
        notes.select(phone.editor.scope)
        await notes.restore("atlas", in: phone.editor.scope, from: phone.workspace)
        return notes.value(for: "atlas", in: phone.editor.scope)
    }

    private func failed(_ phone: Phone) async {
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
            (500, #"{"error":{"code":"provider_unavailable","message":"지금은 시작할 수 없습니다"}}"#),
            (200, #"{"status":"blocked","sessionId":"think-1"}"#),
            (0, "")
        ] {
            let phone = try await phone()
            phone.desk.server.reply(create, status: reply.0, reply.1)
            var opened: [String] = []
            start("남아야 하는 메모 \(reply.0)", on: phone) { opened.append($0) }
            await failed(phone)

            XCTAssertEqual(opened, [])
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
        XCTAssertNotNil(screen.element("project-note-think-reason"))

        start("아이디어", on: phone) { _ in XCTFail("보기 전용에서 대화를 열면 안 됩니다") }
        await failed(phone)
        XCTAssertEqual(phone.desk.server.requests(create), [])
        XCTAssertEqual(phone.note, "아이디어")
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
        try await workspace.saveProjectNote("비밀 아이디어", for: "atlas", in: folder)

        let files = try FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil)
        XCTAssertEqual(files.count, 1)
        let stored = try Data(contentsOf: try XCTUnwrap(files.first))
        XCTAssertNil(stored.range(of: Data("비밀 아이디어".utf8)))
        let other = try await workspace.projectNote("other", in: folder)
        XCTAssertEqual(other, "")

        try await phone.desk.profiles.saveProfile(phone.desk.profile, bearerToken: "next-pairing")
        let afterPairing = try await workspace.projectNote("atlas", in: folder)
        XCTAssertEqual(afterPairing, "")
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
