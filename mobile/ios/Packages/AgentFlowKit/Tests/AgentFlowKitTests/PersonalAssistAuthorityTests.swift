@testable import AgentFlowData
@testable import AgentFlowFeatures
import Foundation
import XCTest

private enum Reply: Sendable {
    case settings(ReplyStyleSettings)
    case examples([String])
    case draft(PersonalDraftSource)
    case styled(StyledPersonalDraft)
}

private struct PendingCall: Sendable {
    let name: String
    let continuation: CheckedContinuation<Reply, any Error>

    func succeed(_ reply: Reply) { continuation.resume(returning: reply) }
}

@MainActor
private final class ScriptedAccess: PersonalDraftAccess {
    private(set) var log: [String] = []
    private(set) var keys: [String] = []
    private var queue: [PendingCall] = []
    private var waiter: CheckedContinuation<PendingCall, Never>?

    func next() async -> PendingCall {
        if !queue.isEmpty { return queue.removeFirst() }
        return await withCheckedContinuation { waiter = $0 }
    }

    private func receive(_ name: String) async throws -> Reply {
        log.append(name)
        return try await withCheckedThrowingContinuation { continuation in
            let call = PendingCall(name: name, continuation: continuation)
            if let waiter {
                self.waiter = nil
                waiter.resume(returning: call)
            } else {
                queue.append(call)
            }
        }
    }

    func replyStyle(_ action: ReplyStyleAction) async throws -> ReplyStyleSettings {
        let name = switch action {
        case .load: "load"
        case .save: "save"
        case .revoke: "revoke"
        }
        switch action {
        case .load: break
        case let .save(_, _, permit), let .revoke(_, permit): try permit.claim()
        }
        guard case let .settings(value) = try await receive(name) else { throw ReplyStyleFailure.retry }
        return value
    }

    func personalExamples(_ settings: ReplyStyleSettings) async throws -> [String] {
        guard case let .examples(value) = try await receive("check:" + settings.identity.accountId) else {
            throw PersonalDraftFailure.unconfirmed
        }
        return value
    }

    func createPersonalDraft(
        _ settings: ReplyStyleSettings, key: String, input: String, permit: PersonalSendPermit
    ) async throws -> PersonalDraftSource {
        try permit.claim()
        keys.append(key)
        guard case let .draft(value) = try await receive("create") else { throw PersonalDraftFailure.unconfirmed }
        return value
    }

    func applyPersonalStyle(
        _ settings: ReplyStyleSettings, to draft: PersonalDraftSource, permit: PersonalSendPermit
    ) async throws -> StyledPersonalDraft {
        try permit.claim()
        guard case let .styled(value) = try await receive("apply") else { throw PersonalDraftFailure.unconfirmed }
        return value
    }
}

@MainActor
final class PersonalAssistAuthorityTests: XCTestCase {
    private static let owner = ReplyStyleContext(accountId: "user:1", deviceId: "ios.2")
    private static let settings = ReplyStyleSettings(identity: owner, count: 1)
    private static let styled = StyledPersonalDraft(body: "고맙습니다", examples: ["e1"])

    private static func draft() -> PersonalDraftSource {
        PersonalDraftSource(id: UUID(), identity: owner, requestId: "r:1", body: "감사합니다")
    }

    private func answer(
        _ authority: PersonalAssistAuthority, _ access: ScriptedAccess, _ name: String,
        _ result: Result<Reply, any Error>, line: UInt = #line
    ) async throws {
        let task = try XCTUnwrap(authority.task, line: line)
        let call = await access.next()
        XCTAssertEqual(call.name, name, line: line)
        call.continuation.resume(with: result)
        await task.value
    }

    private func prove(
        _ authority: PersonalAssistAuthority, _ access: ScriptedAccess,
        _ settings: ReplyStyleSettings = PersonalAssistAuthorityTests.settings, examples: [String] = ["e1"], line: UInt = #line
    ) async throws {
        XCTAssertNil(authority.grant, line: line)
        try await answer(authority, access, "load", .success(.settings(settings)), line: line)
        XCTAssertNil(authority.grant, line: line)
        try await answer(
            authority, access, "check:" + settings.identity.accountId, .success(.examples(examples)), line: line
        )
        XCTAssertNotNil(authority.grant, line: line)
        XCTAssertNil(authority.work, line: line)
    }

    private func ready() async throws -> (PersonalAssistAuthority, ScriptedAccess) {
        let authority = PersonalAssistAuthority()
        let access = ScriptedAccess()
        authority.attach(access, suspended: false)
        try await prove(authority, access)
        return (authority, access)
    }

    private func typed() async throws -> (PersonalAssistAuthority, ScriptedAccess) {
        let (authority, access) = try await ready()
        let grant = try XCTUnwrap(authority.grant)
        authority.open(grant)
        authority.type("감사 인사", as: grant)
        return (authority, access)
    }

    private func drafted() async throws -> (PersonalAssistAuthority, ScriptedAccess) {
        let (authority, access) = try await typed()
        authority.create(try XCTUnwrap(authority.grant))
        try await answer(authority, access, "create", .success(.draft(Self.draft())))
        return (authority, access)
    }

    private func applied() async throws -> (PersonalAssistAuthority, ScriptedAccess) {
        let (authority, access) = try await drafted()
        authority.apply(try XCTUnwrap(authority.grant), at: try XCTUnwrap(authority.editor.state).version)
        try await answer(authority, access, "apply", .success(.styled(Self.styled)))
        return (authority, access)
    }

    func testGateOpensOnlyInOrderForTheCurrentGeneration() {
        var gate = PersonalAssistGate()
        gate.advance()
        let old = gate.generation
        XCTAssertFalse(gate.permissionConfirmed(at: old))
        XCTAssertTrue(gate.settingsLoaded(at: old))
        gate.advance()
        XCTAssertFalse(gate.permissionConfirmed(at: old))
        XCTAssertFalse(gate.settingsLoaded(at: old))
        gate.fail(at: old)
        gate.deny(at: old)
        XCTAssertEqual(gate.stage, .needsSettings)
        XCTAssertTrue(gate.settingsLoaded(at: gate.generation))
        XCTAssertFalse(gate.settingsLoaded(at: gate.generation))
        XCTAssertTrue(gate.permissionConfirmed(at: gate.generation))
        XCTAssertEqual(gate.stage, .open)
        gate.deny(at: gate.generation)
        XCTAssertFalse(gate.permissionConfirmed(at: gate.generation))
    }

    func testProvenAccessAllowsCreateApplyAndUndo() async throws {
        let (authority, access) = try await applied()
        XCTAssertEqual(authority.editor.state?.body, "고맙습니다")
        authority.undo(try XCTUnwrap(authority.grant), at: try XCTUnwrap(authority.editor.state).version)
        XCTAssertEqual(authority.editor.state?.body, "감사합니다")
        XCTAssertEqual(access.log, ["load", "check:user:1", "create", "apply"])
    }

    func testRefreshCoversEveryScreenAndRejectsOldGrants() async throws {
        for authorityAndAccess in [try await ready(), try await typed(), try await drafted(), try await applied()] {
            let (authority, access) = authorityAndAccess
            let old = try XCTUnwrap(authority.grant)
            let opened = authority.editor.opened
            let body = authority.editor.state?.body
            let version = authority.editor.state?.version
            let phase = authority.editor.state?.phase
            let attempt: @MainActor () -> Void = {
                authority.open(old)
                authority.close(old)
                authority.create(old)
                authority.save(old)
                authority.revokeExamples(old)
                if let version {
                    authority.apply(old, at: version)
                    authority.undo(old, at: version)
                }
            }
            authority.typeExample("예문", as: old)
            authority.refresh()
            attempt()
            XCTAssertNil(authority.grant)
            XCTAssertEqual(authority.work, .load)
            try await prove(authority, access)
            attempt()
            XCTAssertNil(authority.work)
            XCTAssertEqual(authority.editor.opened, opened)
            XCTAssertEqual(authority.editor.state?.body, body)
            XCTAssertEqual(authority.editor.state?.phase, phase)
            XCTAssertEqual(authority.exampleText, "예문")
        }
    }

    func testStaleReadsCannotOpenFailOrDenyANewerGeneration() async throws {
        let outcomes: [Result<Void, any Error>] = [
            .success(()), .failure(ReplyStyleFailure.denied), .failure(PersonalDraftFailure.denied),
            .failure(URLError(.networkConnectionLost)), .failure(CancellationError()),
        ]
        for checking in [false, true] {
            for outcome in outcomes {
                let (authority, access) = try await drafted()
                authority.refresh()
                if checking { try await answer(authority, access, "load", .success(.settings(Self.settings))) }
                let oldTask = try XCTUnwrap(authority.task)
                let stale = await access.next()
                authority.refresh()
                let newTask = try XCTUnwrap(authority.task)
                let current = await access.next()
                XCTAssertEqual(current.name, "load")

                let reply: Reply = checking ? .examples(["e1"]) : .settings(Self.settings)
                stale.continuation.resume(with: outcome.map { _ in reply })
                await oldTask.value
                XCTAssertNil(authority.grant)
                XCTAssertEqual(authority.work, .load)
                XCTAssertEqual(authority.gate.stage, .needsSettings)
                XCTAssertEqual(authority.editor.state?.body, "감사합니다")

                current.succeed(.settings(Self.settings))
                await newTask.value
                XCTAssertNil(authority.grant)
                try await answer(authority, access, "check:user:1", .success(.examples(["e1"])))
                XCTAssertNotNil(authority.grant)
            }
        }
    }

    func testRepeatedRefreshWaitsForEveryWriteAndRunsOnce() async throws {
        for work in ["create", "apply", "save"] {
            let (authority, access) = try await (work == "apply" ? drafted() : typed())
            let grant = try XCTUnwrap(authority.grant)
            let reply: Reply
            switch work {
            case "create":
                authority.create(grant)
                reply = .draft(Self.draft())
            case "apply":
                authority.apply(grant, at: try XCTUnwrap(authority.editor.state).version)
                reply = .styled(Self.styled)
            default:
                authority.typeExample("예문", as: grant)
                authority.save(grant)
                reply = .settings(ReplyStyleSettings(identity: Self.owner, count: 2))
            }
            let task = try XCTUnwrap(authority.task)
            let write = await access.next()
            XCTAssertEqual(write.name, work)
            for _ in 0..<5 { authority.refresh() }
            XCTAssertNil(authority.grant)
            XCTAssertEqual(access.log.last, work)
            write.succeed(reply)
            await task.value
            XCTAssertNil(authority.grant)
            try await prove(authority, access)
            XCTAssertEqual(access.log.suffix(3), [work, "load", "check:user:1"])
            XCTAssertEqual(access.log.filter { $0 == work }.count, 1)
            if work == "create" { XCTAssertEqual(authority.editor.state?.body, "감사합니다") }
            if work == "apply" { XCTAssertEqual(authority.editor.state?.phase, .applied) }
            if work == "save" {
                XCTAssertEqual(authority.exampleText, "")
                XCTAssertEqual(authority.grant?.settings.count, 1)
            }
        }
    }

    func testFailedReadsKeepEditsHiddenUntilFreshProof() async throws {
        let failures: [any Error] = [ReplyStyleFailure.retry, PersonalDraftFailure.unconfirmed, CancellationError()]
        for failure in failures {
            for checking in [false, true] {
                let (authority, access) = try await typed()
                let grant = try XCTUnwrap(authority.grant)
                authority.typeExample("예문", as: grant)
                authority.refresh()
                if checking { try await answer(authority, access, "load", .success(.settings(Self.settings))) }
                try await answer(authority, access, checking ? "check:user:1" : "load", .failure(failure))
                XCTAssertNil(authority.grant)
                XCTAssertNil(authority.work)
                XCTAssertNotNil(authority.failure)
                authority.create(grant)
                XCTAssertNil(authority.work)
                authority.retry()
                authority.retry()
                XCTAssertNil(authority.failure)
                try await prove(authority, access)
                XCTAssertEqual(authority.editor.input, "감사 인사")
                XCTAssertEqual(authority.exampleText, "예문")
                XCTAssertTrue(access.keys.isEmpty)
            }
        }
    }

    func testDeniedReadsClearEverythingUntilAnotherRefresh() async throws {
        for checking in [false, true] {
            let (authority, access) = try await drafted()
            authority.refresh()
            if checking { try await answer(authority, access, "load", .success(.settings(Self.settings))) }
            let denial: any Error = checking ? PersonalDraftFailure.denied : ReplyStyleFailure.denied
            try await answer(authority, access, checking ? "check:user:1" : "load", .failure(denial))
            XCTAssertEqual(authority.gate.stage, .denied)
            XCTAssertNil(authority.grant)
            XCTAssertNil(authority.failure)
            XCTAssertNil(authority.work)
            XCTAssertNil(authority.editor.state)
            XCTAssertFalse(authority.editor.opened)
            authority.refresh()
            try await prove(authority, access)
            XCTAssertNil(authority.editor.state)
        }
    }

    func testADeniedWriteDoesNotLoseTheQueuedRefresh() async throws {
        for queued in [false, true] {
            let (authority, access) = try await drafted()
            authority.apply(try XCTUnwrap(authority.grant), at: try XCTUnwrap(authority.editor.state).version)
            let task = try XCTUnwrap(authority.task)
            let write = await access.next()
            XCTAssertEqual(write.name, "apply")
            if queued { authority.refresh() }
            write.continuation.resume(throwing: PersonalDraftFailure.denied)
            await task.value
            XCTAssertNil(authority.grant)
            XCTAssertNil(authority.editor.state)
            if queued {
                try await prove(authority, access)
            } else {
                XCTAssertNil(authority.work)
                XCTAssertEqual(authority.gate.stage, .denied)
            }
        }
    }

    func testAccountOrDeviceChangeDropsOldContentAndLateInput() async throws {
        for identity in [
            ReplyStyleContext(accountId: "user:2", deviceId: "ios.2"),
            ReplyStyleContext(accountId: "user:1", deviceId: "ios.3"),
        ] {
            let (authority, access) = try await applied()
            let old = try XCTUnwrap(authority.grant)
            let version = try XCTUnwrap(authority.editor.state).version
            authority.typeExample("이전 예문", as: old)
            authority.refresh()
            try await prove(authority, access, ReplyStyleSettings(identity: identity, count: 1))
            XCTAssertFalse(authority.editor.opened)
            XCTAssertNil(authority.editor.state)
            let current = try XCTUnwrap(authority.grant)
            authority.open(current)
            authority.type("이전 입력", as: old)
            authority.typeExample("이전 예문", as: old)
            authority.edit("이전 초안", as: old, at: version)
            authority.revokeExamples(old)
            authority.apply(current, at: version)
            XCTAssertEqual(authority.editor.input, "")
            XCTAssertEqual(authority.exampleText, "")
            XCTAssertNil(authority.editor.state)
            XCTAssertNil(authority.work)
            authority.type("새 입력", as: current)
            XCTAssertEqual(authority.editor.input, "새 입력")
        }
    }

    func testBackgroundInterruptsDraftWorkAndWaitsForTheForeground() async throws {
        for creating in [false, true] {
            let (authority, access) = try await (creating ? typed() : drafted())
            let grant = try XCTUnwrap(authority.grant)
            if creating {
                authority.create(grant)
            } else {
                authority.apply(grant, at: try XCTUnwrap(authority.editor.state).version)
            }
            let task = try XCTUnwrap(authority.task)
            let write = await access.next()
            authority.suspend()
            authority.refresh()
            XCTAssertNil(authority.grant)
            XCTAssertNil(authority.work)
            write.succeed(creating ? .draft(Self.draft()) : .styled(Self.styled))
            await task.value
            XCTAssertNil(authority.grant)
            XCTAssertNil(authority.work)
            authority.resume()
            try await prove(authority, access)
            if creating {
                XCTAssertNil(authority.editor.state)
                XCTAssertEqual(authority.editor.requestNotice, PersonalDraftEditor.unconfirmedRequest)
                authority.create(try XCTUnwrap(authority.grant))
                try await answer(authority, access, "create", .success(.draft(Self.draft())))
                XCTAssertEqual(Set(access.keys).count, 1)
            } else {
                XCTAssertEqual(authority.editor.state?.body, "감사합니다")
                XCTAssertEqual(authority.editor.state?.notice, .cancelled)
            }
        }
    }

    func testBackgroundStopsReadsButKeepsAnExampleChange() async throws {
        let (authority, access) = try await typed()
        authority.refresh()
        let stale = await access.next()
        let oldTask = try XCTUnwrap(authority.task)
        authority.suspend()
        stale.succeed(.settings(Self.settings))
        await oldTask.value
        XCTAssertNil(authority.work)
        authority.resume()
        authority.resume()
        try await prove(authority, access)

        let grant = try XCTUnwrap(authority.grant)
        authority.typeExample("예문", as: grant)
        authority.save(grant)
        let saving = try XCTUnwrap(authority.task)
        let write = await access.next()
        authority.suspend()
        XCTAssertEqual(authority.work, .examples)
        write.succeed(.settings(Self.settings))
        await saving.value
        XCTAssertNil(authority.work)
        XCTAssertNil(authority.grant)
        XCTAssertEqual(authority.exampleText, "")
        authority.resume()
        try await prove(authority, access)
        XCTAssertEqual(access.log.filter { $0 == "save" }.count, 1)
    }

    func testAttachingInTheBackgroundReadsNothing() async throws {
        let authority = PersonalAssistAuthority()
        let access = ScriptedAccess()
        authority.attach(access, suspended: true)
        XCTAssertNil(authority.work)
        authority.resume()
        try await prove(authority, access)
    }

    func testEditingOrCancellingAnApplyKeepsTheQueuedRefresh() async throws {
        for refreshing in [false, true] {
            for editing in [false, true] {
                let (authority, access) = try await drafted()
                let at = try XCTUnwrap(authority.editor.state).version
                let grant = try XCTUnwrap(authority.grant)
                authority.apply(grant, at: at)
                let task = try XCTUnwrap(authority.task)
                let write = await access.next()
                if refreshing { authority.refresh() }
                if editing {
                    authority.edit("직접 고친 글", as: grant, at: at)
                } else {
                    authority.cancelApply(try XCTUnwrap(authority.applyOperation))
                }
                write.succeed(.styled(Self.styled))
                await task.value
                if refreshing {
                    try await prove(authority, access)
                } else {
                    XCTAssertNotNil(authority.grant)
                    XCTAssertNil(authority.work)
                }
                XCTAssertEqual(authority.editor.state?.body, editing ? "직접 고친 글" : "감사합니다")
                XCTAssertEqual(authority.editor.state?.phase, .closed)
            }
        }
    }

    func testUnconfirmedWritesHideAndAreNeverRetriedAutomatically() async throws {
        let failures: [any Error] = [
            PersonalDraftFailure.unconfirmed, PersonalDraftFailure.invalidReply, CancellationError(),
        ]
        for failure in failures {
            let (authority, access) = try await typed()
            authority.create(try XCTUnwrap(authority.grant))
            try await answer(authority, access, "create", .failure(failure))
            try await prove(authority, access)
            XCTAssertEqual(access.keys.count, 1)
            XCTAssertEqual(authority.editor.input, "감사 인사")
            XCTAssertEqual(authority.announcement, PersonalDraftEditor.unconfirmedRequest)
            authority.create(try XCTUnwrap(authority.grant))
            try await answer(authority, access, "create", .success(.draft(Self.draft())))
            XCTAssertEqual(access.keys.count, 2)
            XCTAssertEqual(Set(access.keys).count, 1)

            authority.apply(try XCTUnwrap(authority.grant), at: try XCTUnwrap(authority.editor.state).version)
            try await answer(authority, access, "apply", .failure(failure))
            try await prove(authority, access)
            XCTAssertEqual(authority.editor.state?.body, "감사합니다")
            XCTAssertEqual(access.log.filter { $0 == "apply" }.count, 1)
        }
    }

    func testUnconfirmedExampleChangeKeepsTextAndNotice() async throws {
        let (authority, access) = try await ready()
        let grant = try XCTUnwrap(authority.grant)
        authority.typeExample("예문", as: grant)
        authority.save(grant)
        try await answer(authority, access, "save", .failure(ReplyStyleFailure.retry))
        try await prove(authority, access)
        XCTAssertEqual(authority.exampleText, "예문")
        XCTAssertNotNil(authority.exampleNotice)
        XCTAssertEqual(access.log.filter { $0 == "save" }.count, 1)

        authority.save(try XCTUnwrap(authority.grant))
        try await answer(authority, access, "save", .failure(ReplyStyleFailure.rejected))
        XCTAssertNotNil(authority.grant)
        XCTAssertEqual(authority.exampleText, "예문")
        authority.save(try XCTUnwrap(authority.grant))
        try await answer(
            authority, access, "save", .success(.settings(ReplyStyleSettings(identity: Self.owner, count: 2)))
        )
        authority.typeExample("늦은 예문", as: grant)
        try await prove(authority, access, ReplyStyleSettings(identity: Self.owner, count: 2))
        XCTAssertEqual(authority.grant?.settings.count, 2)
        XCTAssertEqual(authority.exampleText, "")
        XCTAssertNil(authority.exampleNotice)
    }

    func testExampleChangesStopApplyButNeverACreation() async throws {
        let (applying, access) = try await drafted()
        applying.apply(try XCTUnwrap(applying.grant), at: try XCTUnwrap(applying.editor.state).version)
        let task = try XCTUnwrap(applying.task)
        let write = await access.next()
        applying.stylesChanged()
        write.succeed(.styled(Self.styled))
        await task.value
        try await prove(applying, access)
        XCTAssertEqual(applying.editor.state?.body, "감사합니다")
        XCTAssertEqual(applying.editor.state?.notice, .examplesChanged)

        let (creating, other) = try await typed()
        let grant = try XCTUnwrap(creating.grant)
        creating.create(grant)
        creating.revokeExamples(grant)
        XCTAssertEqual(creating.work, .create)
        let creation = try XCTUnwrap(creating.task)
        let request = await other.next()
        XCTAssertEqual(request.name, "create")
        creating.stylesChanged()
        creating.revokeExamples(grant)
        XCTAssertEqual(creating.work, .create)
        request.succeed(.draft(Self.draft()))
        await creation.value
        try await prove(creating, other)
        XCTAssertEqual(creating.editor.state?.phase, .ready)
    }

    func testChangedExamplesFoundByTheCheckRestoreTheOriginal() async throws {
        let (authority, access) = try await applied()
        authority.refresh()
        try await prove(authority, access, examples: ["e2"])
        XCTAssertEqual(authority.editor.state?.body, "감사합니다")
        XCTAssertEqual(authority.editor.state?.notice, .examplesChanged)
    }

    func testLateEditsWhileHiddenAreKeptWithoutOpening() async throws {
        let (authority, access) = try await drafted()
        let first = try XCTUnwrap(authority.editor.state).version
        let old = try XCTUnwrap(authority.grant)
        authority.refresh()
        for text in ["직접", "직접 고친 글"] {
            authority.edit(text, as: old, at: first)
            XCTAssertEqual(authority.editor.state?.body, text)
        }
        XCTAssertNil(authority.grant)
        let second = try XCTUnwrap(authority.editor.state).version
        authority.edit("이어서 고친 글", as: old, at: second)
        authority.edit("늦은 입력", as: old, at: first)
        try await prove(authority, access)
        XCTAssertEqual(authority.editor.state?.body, "이어서 고친 글")
        authority.apply(try XCTUnwrap(authority.grant), at: first)
        XCTAssertNil(authority.work)
    }

    func testAnEditFromBeforeReauthCannotStopANewerApply() async throws {
        let (authority, access) = try await drafted()
        let old = try XCTUnwrap(authority.grant)
        let at = try XCTUnwrap(authority.editor.state).version
        authority.refresh()
        try await prove(authority, access)
        let current = try XCTUnwrap(authority.grant)
        XCTAssertGreaterThan(current.generation, old.generation)

        authority.apply(current, at: at)
        let operation = try XCTUnwrap(authority.applyOperation)
        let task = try XCTUnwrap(authority.task)
        let write = await access.next()
        XCTAssertEqual(write.name, "apply")
        authority.edit("늦은 입력", as: old, at: at)
        XCTAssertEqual(authority.applyOperation, operation)
        XCTAssertEqual(authority.editor.state?.version, at)
        XCTAssertEqual(authority.editor.state?.body, "감사합니다")
        XCTAssertEqual(authority.editor.state?.phase, .pending)

        authority.edit("새로 고친 글", as: current, at: at)
        XCTAssertNil(authority.work)
        XCTAssertEqual(authority.editor.state?.phase, .closed)
        authority.edit("늦은 입력", as: old, at: at)
        write.succeed(.styled(Self.styled))
        await task.value
        XCTAssertNil(authority.work)
        XCTAssertNotNil(authority.grant)
        XCTAssertEqual(authority.editor.state?.body, "새로 고친 글")
        authority.edit("새로 고친 글!", as: current, at: at)
        XCTAssertEqual(authority.editor.state?.body, "새로 고친 글!")
    }

    func testNewerDraftActivityRejectsEditsFromTheOldGrant() async throws {
        for activity in ["edit", "cancel", "refused", "undo", "reopen"] {
            let (authority, access) = try await (activity == "undo" ? applied() : drafted())
            let old = try XCTUnwrap(authority.grant)
            authority.refresh()
            try await prove(authority, access)
            let current = try XCTUnwrap(authority.grant)
            let at = try XCTUnwrap(authority.editor.state).version
            switch activity {
            case "edit":
                authority.edit("감사합니다", as: current, at: at)
                XCTAssertEqual(authority.editor.state?.phase, .ready)
            case "cancel":
                authority.apply(current, at: at)
                authority.cancelApply(try XCTUnwrap(authority.applyOperation))
            case "refused":
                authority.apply(current, at: at)
                try await answer(
                    authority, access, "apply", .failure(PersonalDraftFailure.refused("style_pending"))
                )
            case "undo":
                authority.undo(current, at: at)
            default:
                authority.close(current)
                let reopened = try XCTUnwrap(authority.grant)
                authority.open(reopened)
                authority.edit("늦은 입력", as: old, at: at)
                XCTAssertNil(authority.editor.state)
                authority.type("감사 인사", as: reopened)
                authority.create(reopened)
                try await answer(authority, access, "create", .success(.draft(Self.draft())))
                authority.edit("늦은 입력", as: current, at: at)
            }
            let latest = try XCTUnwrap(authority.editor.state).version
            authority.edit("늦은 입력", as: old, at: latest)
            XCTAssertEqual(authority.editor.state?.body, "감사합니다", activity)
            XCTAssertEqual(authority.editor.state?.version, latest, activity)
            authority.edit("새로 고친 글", as: try XCTUnwrap(authority.grant), at: latest)
            XCTAssertEqual(authority.editor.state?.body, "새로 고친 글", activity)
        }
    }

    func testAReplacedComposerRejectsCallbacksFromTheSameGeneration() async throws {
        for discarding in [false, true] {
            for refreshing in [false, true] {
                let (authority, access) = try await (discarding ? drafted() : typed())
                let old = try XCTUnwrap(authority.grant)
                let version = authority.editor.state?.version
                if discarding {
                    authority.discard(old)
                } else {
                    authority.close(old)
                    authority.type("닫힌 뒤 입력", as: old)
                    XCTAssertEqual(authority.editor.input, "")
                    authority.open(old)
                    XCTAssertFalse(authority.editor.opened)
                    authority.open(try XCTUnwrap(authority.grant))
                }
                let current = try XCTUnwrap(authority.grant)
                XCTAssertEqual(current.generation, old.generation)
                XCTAssertGreaterThan(current.draftSerial, old.draftSerial)
                XCTAssertTrue(authority.editor.opened)
                for text in ["늦", "늦은", "늦은 입력"] { authority.type(text, as: old) }
                XCTAssertEqual(authority.editor.input, "")

                authority.type("새 입력", as: current)
                if refreshing { authority.refresh() }
                authority.type("늦은 입력", as: old)
                authority.create(old)
                authority.open(old)
                authority.discard(old)
                authority.close(old)
                if let version {
                    authority.edit("늦은 입력", as: old, at: version)
                    authority.apply(old, at: version)
                    authority.undo(old, at: version)
                }
                XCTAssertTrue(authority.editor.opened)
                XCTAssertEqual(authority.editor.input, "새 입력")
                XCTAssertNil(authority.editor.state)
                XCTAssertEqual(authority.work, refreshing ? .load : nil)
                if refreshing {
                    for text in ["새 입력!", "새 입력!!"] { authority.type(text, as: current) }
                    try await prove(authority, access)
                    authority.type("늦은 입력", as: old)
                    XCTAssertEqual(authority.editor.input, "새 입력!!")
                }
                authority.create(try XCTUnwrap(authority.grant))
                try await answer(authority, access, "create", .success(.draft(Self.draft())))
                XCTAssertEqual(authority.editor.state?.phase, .ready)
            }
        }
    }

    func testARepeatedOpenKeepsTheTextTypedSinceTheFirst() async throws {
        let (authority, _) = try await ready()
        let grant = try XCTUnwrap(authority.grant)
        authority.open(grant)
        authority.type("감사 인사", as: grant)
        authority.open(grant)
        XCTAssertEqual(authority.editor.input, "감사 인사")
    }

    func testReplacingTheComposerKeepsExampleInputValid() async throws {
        let (authority, access) = try await typed()
        let old = try XCTUnwrap(authority.grant)
        authority.close(old)
        authority.typeExample("예문", as: old)
        XCTAssertEqual(authority.exampleText, "예문")
        authority.save(old)
        try await answer(authority, access, "save", .success(.settings(Self.settings)))
        try await prove(authority, access)
        XCTAssertEqual(authority.exampleText, "")
    }

    func testARejectedRevokeReconfirmsWithoutTheSaveMessage() async throws {
        let (authority, access) = try await applied()
        let old = try XCTUnwrap(authority.grant)
        authority.typeExample("예문", as: old)
        authority.revokeExamples(old)
        try await answer(authority, access, "revoke", .failure(ReplyStyleFailure.rejected))
        XCTAssertEqual(authority.exampleNotice, "예문 철회 결과를 확인하지 못했어요.")
        XCTAssertNil(authority.grant)
        XCTAssertEqual(authority.work, .load)
        try await prove(authority, access)
        XCTAssertEqual(authority.exampleNotice, "예문 철회 결과를 확인하지 못했어요.")
        XCTAssertEqual(authority.exampleText, "예문")
        XCTAssertEqual(authority.editor.state?.body, "감사합니다")
        XCTAssertEqual(access.log.filter { $0 == "revoke" }.count, 1)

        authority.save(try XCTUnwrap(authority.grant))
        try await answer(authority, access, "save", .failure(ReplyStyleFailure.rejected))
        XCTAssertNotNil(authority.grant)
        XCTAssertEqual(authority.exampleNotice, "예문을 저장하지 못했어요. 입력 내용을 확인하세요.")
    }

    func testRefreshOrBackgroundWithdrawsWorkThatWasNotSent() async throws {
        for suspending in [false, true] {
            for work in ["create", "apply", "save", "revoke"] {
                let (authority, access) = try await (work == "apply" ? drafted() : typed())
                let grant = try XCTUnwrap(authority.grant)
                authority.typeExample("예문", as: grant)
                switch work {
                case "create": authority.create(grant)
                case "apply": authority.apply(grant, at: try XCTUnwrap(authority.editor.state).version)
                case "save": authority.save(grant)
                default: authority.revokeExamples(grant)
                }
                let withdrawn = try XCTUnwrap(authority.task)
                if suspending { authority.suspend() } else { authority.refresh() }
                XCTAssertEqual(authority.work, suspending ? nil : .load)
                await withdrawn.value
                if suspending { authority.resume() }
                try await prove(authority, access)
                XCTAssertEqual(access.log.suffix(2), ["load", "check:user:1"])
                XCTAssertEqual(access.log.filter { $0 == work }.count, 0)
                XCTAssertEqual(authority.exampleText, "예문")
                switch work {
                case "create":
                    XCTAssertEqual(authority.editor.input, "감사 인사")
                    XCTAssertEqual(authority.editor.requestNotice, PersonalDraftEditor.unsentRequest)
                    XCTAssertFalse(authority.editor.creating)
                case "apply":
                    XCTAssertEqual(authority.editor.state?.phase, .ready)
                    XCTAssertEqual(authority.editor.state?.notice, .unsent)
                default:
                    XCTAssertNotNil(authority.exampleNotice)
                }
            }
        }
    }

    func testExampleMutationExpiresTheOldGrant() async throws {
        for revoking in [false, true] {
            let (authority, access) = try await applied()
            let old = try XCTUnwrap(authority.grant)
            authority.typeExample("예문", as: old)
            if revoking { authority.revokeExamples(old) } else { authority.save(old) }
            let latest = ReplyStyleSettings(identity: Self.owner, count: revoking ? 0 : 2)
            try await answer(authority, access, revoking ? "revoke" : "save", .success(.settings(latest)))
            XCTAssertNil(authority.grant)
            XCTAssertEqual(authority.work, .load)
            authority.typeExample("늦은 예문", as: old)
            authority.save(old)
            authority.revokeExamples(old)
            try await prove(authority, access, latest, examples: revoking ? [] : ["e1", "e2"])
            authority.typeExample("늦은 예문", as: old)
            authority.revokeExamples(old)
            XCTAssertNil(authority.work)
            XCTAssertEqual(authority.exampleText, "")
            XCTAssertEqual(authority.grant?.settings.count, latest.count)
            XCTAssertEqual(authority.editor.state?.body, "감사합니다")
        }
    }

    func testDelayedTypingIsKeptOnlyUntilTheNewGrantStartsEditing() async throws {
        for repeated in [false, true] {
            let (authority, access) = try await typed()
            let old = try XCTUnwrap(authority.grant)
            authority.refresh()
            for text in ["가", "가나"] {
                authority.type(text, as: old)
                authority.typeExample(text, as: old)
            }
            XCTAssertNil(authority.grant)
            try await prove(authority, access)
            authority.type("가나다", as: old)
            authority.typeExample("가나다", as: old)
            XCTAssertEqual(authority.editor.input, "가나다")
            XCTAssertEqual(authority.exampleText, "가나다")

            let current = try XCTUnwrap(authority.grant)
            let text = repeated ? "가나다" : "새 입력"
            authority.type(text, as: current)
            authority.typeExample(text, as: current)
            authority.type("늦은 입력", as: old)
            authority.typeExample("늦은 입력", as: old)
            XCTAssertEqual(authority.editor.input, text)
            XCTAssertEqual(authority.exampleText, text)
            authority.type(text + "!", as: current)
            authority.typeExample(text + "!", as: current)
            XCTAssertEqual(authority.editor.input, text + "!")
            XCTAssertEqual(authority.exampleText, text + "!")
        }
    }

    func testDelayedDraftEditAfterReauthIsKeptOnlyUntilTheNewGrantActs() async throws {
        let (authority, access) = try await drafted()
        let old = try XCTUnwrap(authority.grant)
        let first = try XCTUnwrap(authority.editor.state).version
        authority.refresh()
        try await prove(authority, access)
        let current = try XCTUnwrap(authority.grant)
        XCTAssertGreaterThan(current.generation, old.generation)

        authority.edit("재인증 직후 입력", as: old, at: first)
        XCTAssertEqual(authority.editor.state?.body, "재인증 직후 입력")
        XCTAssertEqual(authority.editor.state?.phase, .closed)

        let second = try XCTUnwrap(authority.editor.state).version
        authority.edit("새 권한 수정", as: current, at: second)
        XCTAssertEqual(authority.editor.state?.body, "새 권한 수정")

        let third = try XCTUnwrap(authority.editor.state).version
        authority.edit("오래된 권한 후속 입력", as: old, at: third)
        XCTAssertEqual(authority.editor.state?.body, "새 권한 수정")
        XCTAssertEqual(authority.editor.state?.version, third)
    }

    func testReturningOwnerNeverReceivesInputFromBeforeTheChange() async throws {
        for denied in [false, true] {
            let (authority, access) = try await typed()
            let old = try XCTUnwrap(authority.grant)
            if denied {
                authority.revokeAccess()
            } else {
                authority.refresh()
                let other = ReplyStyleContext(accountId: "user:2", deviceId: "ios.2")
                try await prove(authority, access, ReplyStyleSettings(identity: other, count: 1))
            }
            authority.refresh()
            try await prove(authority, access)
            let current = try XCTUnwrap(authority.grant)
            authority.typeExample("이전 예문", as: old)
            authority.open(current)
            authority.type("이전 입력", as: old)
            XCTAssertEqual(authority.exampleText, "")
            XCTAssertEqual(authority.editor.input, "")
            authority.type("새 입력", as: current)
            XCTAssertEqual(authority.editor.input, "새 입력")
        }
    }

    func testAStaleCancelCannotStopANewerApply() async throws {
        let (authority, access) = try await drafted()
        let at = try XCTUnwrap(authority.editor.state).version
        authority.apply(try XCTUnwrap(authority.grant), at: at)
        let old = try XCTUnwrap(authority.applyOperation)
        try await answer(authority, access, "apply", .failure(PersonalDraftFailure.refused("style_pending")))
        XCTAssertNil(authority.applyOperation)
        authority.cancelApply(old)
        XCTAssertEqual(authority.editor.state?.phase, .ready)

        authority.apply(try XCTUnwrap(authority.grant), at: at)
        authority.cancelApply(old)
        XCTAssertEqual(authority.work, .apply)
        XCTAssertEqual(authority.editor.state?.phase, .pending)
        try await answer(authority, access, "apply", .success(.styled(Self.styled)))
        XCTAssertEqual(authority.editor.state?.body, "고맙습니다")
    }

    func testARefreshErrorIsNotHiddenByAnEarlierExampleNotice() async throws {
        let (authority, access) = try await ready()
        authority.typeExample("예문", as: try XCTUnwrap(authority.grant))
        authority.save(try XCTUnwrap(authority.grant))
        try await answer(authority, access, "save", .failure(ReplyStyleFailure.rejected))
        let notice = try XCTUnwrap(authority.exampleNotice)
        authority.refresh()
        try await answer(authority, access, "load", .failure(ReplyStyleFailure.retry))
        XCTAssertEqual(authority.failure, "예문 설정을 확인하지 못했어요.")
        authority.retry()
        try await prove(authority, access)
        XCTAssertEqual(authority.exampleNotice, notice)
    }

    func testRevokedOrDetachedScreensIgnoreLateSuccess() async throws {
        for detached in [false, true] {
            let (authority, access) = try await typed()
            authority.create(try XCTUnwrap(authority.grant))
            let task = try XCTUnwrap(authority.task)
            let write = await access.next()
            authority.refresh()
            if detached { authority.detach() } else { authority.revokeAccess() }
            write.succeed(.draft(Self.draft()))
            await task.value
            XCTAssertNil(authority.grant)
            XCTAssertNil(authority.work)
            XCTAssertNil(authority.editor.state)
            XCTAssertEqual(authority.editor.input, "")
            authority.refresh()
            XCTAssertEqual(authority.work, detached ? nil : .load)
            if detached { authority.attach(access, suspended: false) }
            try await prove(authority, access)
        }
    }
}
