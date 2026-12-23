#if os(macOS)
@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import XCTest

extension ProjectNoteThinkTests {
    private func pause(_ notes: ProjectNotes) -> () -> Void {
        let (gate, handle) = AsyncStream<Void>.makeStream()
        _ = notes.inOrder { for await _ in gate {} }
        return { handle.finish() }
    }

    private func finished(_ notes: ProjectNotes) async throws {
        try await notes.inOrder {}.value
    }

    private func keep(_ text: String, on phone: Phone) {
        phone.notes.thinking.keep(text, from: phone.editor, notes: phone.notes, connection: phone.connection)
    }

    private func erase(on phone: Phone) {
        phone.notes.thinking.erase(from: phone.editor, notes: phone.notes, connection: phone.connection)
    }

    private func secondDesk(on phone: Phone) async throws -> (profile: RemoteHostProfile, workspace: WorkspaceClient) {
        let profile = try ScreenActionDesk.host("second")
        try await phone.profiles.saveProfile(profile, bearerToken: "second-token")
        return (profile, workspace(profile, in: phone.profiles, api: phone.desk.api))
    }

    func testTheMemoSurvivesARestartWithoutAskingTheServer() async throws {
        let phone = try await phone()
        keep("남길 메모", on: phone)
        try await finished(phone.notes)

        let kept = await restarted(phone)
        XCTAssertEqual(kept, "남길 메모")
        XCTAssertEqual(phone.desk.server.requests(create), [])
        XCTAssertEqual(phone.desk.server.requests("GET /api/snapshot"), [])
    }

    func testALateSaveDoesNotBringBackAnErasedMemo() async throws {
        let phone = try await phone()
        let resume = pause(phone.notes)
        keep("지울 메모", on: phone)
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertEqual(try storedFiles(), [])
        erase(on: phone)
        resume()
        try await finished(phone.notes)

        XCTAssertEqual(try storedFiles(), [])
        XCTAssertEqual(phone.note, "")
        let kept = await restarted(phone)
        XCTAssertEqual(kept, "")
    }

    func testALateReadDoesNotBringBackAnErasedMemo() async throws {
        let phone = try await phone()
        try await phone.workspace.saveProjectNote("전에 남긴 메모", for: "atlas")
        let resume = pause(phone.notes)
        let started = expectation(description: "읽기를 시작함")
        let restoring = Task {
            started.fulfill()
            await phone.notes.restore("atlas", in: phone.editor.scope, from: phone.workspace)
        }
        await fulfillment(of: [started], timeout: 5)
        erase(on: phone)
        resume()
        await restoring.value
        try await finished(phone.notes)

        XCTAssertEqual(phone.note, "")
        XCTAssertEqual(try storedFiles(), [])
    }

    func testClearingAfterSendingLeavesANewerMemo() async throws {
        let phone = try await phone()
        try await phone.notes.keep("보낸 메모", from: phone.editor, to: phone.workspace).value
        let resume = pause(phone.notes)
        keep("새 메모", on: phone)
        let clearing = Task { await phone.notes.clear(ifStill: "보낸 메모", from: phone.editor, to: phone.workspace) }
        resume()
        await clearing.value

        XCTAssertEqual(phone.note, "새 메모")
        let kept = await restarted(phone)
        XCTAssertEqual(kept, "새 메모")
    }

    func testSavingTheSentMemoAgainDoesNotBringItBack() async throws {
        let phone = try await phone()
        let resume = pause(phone.notes)
        keep("보낸 메모", on: phone)
        keep("보낸 메모", on: phone)
        let clearing = Task { await phone.notes.clear(ifStill: "보낸 메모", from: phone.editor, to: phone.workspace) }
        resume()
        await clearing.value

        XCTAssertEqual(phone.note, "")
        XCTAssertEqual(try storedFiles(), [])
    }

    func testOtherProjectsAndComputersNeverSeeTheMemo() async throws {
        let phone = try await phone()
        let second = try await secondDesk(on: phone)
        let resume = pause(phone.notes)
        keep("첫 컴퓨터 메모", on: phone)
        _ = try await phone.profiles.selectProfile(id: second.profile.id)
        resume()
        try await finished(phone.notes)

        let first = try await phone.workspace.projectNote("atlas")
        XCTAssertEqual(first, "첫 컴퓨터 메모")
        let otherProject = try await phone.workspace.projectNote("other")
        XCTAssertEqual(otherProject, "")
        let otherComputer = try await second.workspace.projectNote("atlas")
        XCTAssertEqual(otherComputer, "")
    }

    func testAReadThatEndsAfterChangingTheComputerIsDropped() async throws {
        let phone = try await phone()
        let second = try await secondDesk(on: phone)
        try await phone.workspace.saveProjectNote("첫 컴퓨터 메모", for: "atlas")
        let resume = pause(phone.notes)
        let started = expectation(description: "읽기를 시작함")
        let restoring = Task {
            started.fulfill()
            await phone.notes.restore("atlas", in: phone.editor.scope, from: phone.workspace)
        }
        await fulfillment(of: [started], timeout: 5)
        phone.connection.send(.pairingSucceeded(second.profile, attemptId: phone.connection.state.pairingAttemptId))
        let next = DirectoryScope(phone.connection.state)
        XCTAssertNotEqual(next, phone.editor.scope)
        phone.notes.select(next)
        resume()
        await restoring.value

        XCTAssertEqual(phone.notes.value(for: "atlas", in: next), "")
        XCTAssertEqual(phone.note, "")
    }

    func testDisconnectingRemovesOnlyThatComputersMemos() async throws {
        let phone = try await phone()
        let second = try await secondDesk(on: phone)
        try await phone.workspace.saveProjectNote("첫 컴퓨터 메모", for: "atlas")
        try await phone.workspace.saveProjectNote("다른 프로젝트 메모", for: "other")
        try await second.workspace.saveProjectNote("둘째 컴퓨터 메모", for: "atlas")
        XCTAssertEqual(try storedFiles().count, 3)
        let resume = pause(phone.notes)
        keep("늦은 저장", on: phone)

        try await phone.profiles.deleteProfile(id: phone.desk.profile.id)
        resume()
        try await finished(phone.notes)

        XCTAssertEqual(try storedFiles().count, 1)
        let left = try await second.workspace.projectNote("atlas")
        XCTAssertEqual(left, "둘째 컴퓨터 메모")
    }

    func testOnlyANewPairingRemovesTheMemo() async throws {
        let phone = try await phone()
        try await phone.workspace.saveProjectNote("남길 메모", for: "atlas")
        try await phone.profiles.saveProfile(phone.desk.profile, bearerToken: "desk-token")
        let same = try await phone.workspace.projectNote("atlas")
        XCTAssertEqual(same, "남길 메모")

        try await phone.profiles.saveProfile(phone.desk.profile, bearerToken: "next-pairing")
        XCTAssertEqual(try storedFiles(), [])
    }

    func testAnUnreadableMemoSaysSoAndIsNeverOverwritten() async throws {
        let phone = try await phone()
        try await phone.workspace.saveProjectNote("읽지 못할 메모", for: "atlas")
        let file = try XCTUnwrap(storedFiles().first)
        let damaged = Data("damaged".utf8)
        try damaged.write(to: file)

        await phone.notes.restore("atlas", in: phone.editor.scope, from: phone.workspace)
        XCTAssertEqual(phone.notes.failure(phone.editor), "저장된 메모를 읽지 못했어요. 새로 쓰려면 먼저 지워 주세요.")
        let screen = HostedScreen(sheet("", on: phone))
        XCTAssertNotNil(screen.element("project-note-think-failure"))
        XCTAssertTrue(screen.isEnabled("project-note-erase"))
        screen.close()

        for text in ["새 메모", ""] {
            keep(text, on: phone)
            try await finished(phone.notes)
            XCTAssertEqual(try Data(contentsOf: file), damaged)
        }
        start("새 메모", on: phone) { _ in XCTFail("저장하지 못한 메모로 대화를 열면 안 됩니다") }
        await failed(phone)
        XCTAssertEqual(try Data(contentsOf: file), damaged)
        XCTAssertEqual(phone.desk.server.requests(create), [])

        sheet("", on: phone).erase()
        try await finished(phone.notes)
        XCTAssertEqual(try storedFiles(), [])
        XCTAssertNil(phone.notes.failure(phone.editor))
        keep("새 메모", on: phone)
        try await finished(phone.notes)
        let kept = await restarted(phone)
        XCTAssertEqual(kept, "새 메모")
    }

    func testAMemoReadableAgainComesBackWhenOpened() async throws {
        let phone = try await phone()
        try await phone.workspace.saveProjectNote("다시 읽을 메모", for: "atlas")
        let file = try XCTUnwrap(storedFiles().first)
        let sealed = try Data(contentsOf: file)
        try Data("damaged".utf8).write(to: file)
        await phone.notes.restore("atlas", in: phone.editor.scope, from: phone.workspace)
        XCTAssertTrue(phone.notes.isUnread(phone.editor))

        try sealed.write(to: file)
        await phone.notes.restore("atlas", in: phone.editor.scope, from: phone.workspace)
        XCTAssertFalse(phone.notes.isUnread(phone.editor))
        XCTAssertEqual(phone.note, "다시 읽을 메모")
    }
}
#endif
