import AgentFlowDesignSystem
import AgentFlowDomain
import Foundation
import XCTest
@testable import AgentFlowFeatures

final class ToolApprovalFollowUpTests: XCTestCase {
    private let reducer = InboxReducer()
    private let created = Date(timeIntervalSince1970: 1_764_115_200)

    private func host(_ id: String) throws -> RemoteHostProfile {
        RemoteHostProfile(id: id, label: id, baseURL: try XCTUnwrap(URL(string: "https://\(id).tail.ts.net")), scope: .standard)
    }

    private func tool(
        on profile: RemoteHostProfile,
        hash: String = String(repeating: "a", count: 64),
        id: String = "tool-approval:ta-1"
    ) -> ApprovalRequest {
        ApprovalRequest(
            id: id, cardId: nil, source: .sessionTool,
            botId: "s1", botName: "claude", runId: "s1", actionId: "req-1",
            actionClass: .shell, title: "Bash (low)", authorityTool: "Bash",
            authorityTarget: "프로젝트: p1\n실행 폴더: /work/p1",
            payloadSha256: hash, botExplanation: "{\n  \"command\" : \"pwd\"\n}",
            reversible: false, tainted: false, policyEpoch: 0,
            createdAt: created, expiresAt: created.addingTimeInterval(600),
            sessionTool: SessionToolBinding(host: profile, approvalId: "ta-1", turnId: "t1", risk: "low", mobileApprovable: true)
        )
    }

    private func loaded(_ state: InboxState, _ items: [ApprovalRequest]) -> InboxState {
        let loading = reducer.reduce(state: state, intent: .load).state
        return reducer.reduce(state: loading, intent: .loaded(items, generation: loading.loadGeneration)).state
    }

    private func accepted(_ id: String, _ decision: ApprovalResolution) -> ApprovalOutcome {
        ApprovalOutcome(approvalId: id, decision: decision, acceptedByServer: true, message: "처리 결과를 접수했습니다.")
    }

    func testLateDecisionResultFromPreviousConnectionCannotChangeNewConnection() throws {
        let first = tool(on: try host("desk-a"))
        let decided = reducer.reduce(state: loaded(InboxState(), [first]), intent: .decide(approvalId: first.id, decision: .approve))
        guard case .executeDecision(_, _, _, let oldConnection) = try XCTUnwrap(decided.effects.first) else {
            return XCTFail("decision effect missing")
        }
        let reset = reducer.reduce(state: decided.state, intent: .resetForConnectionChange).state
        XCTAssertNotEqual(reset.connectionGeneration, oldConnection)
        let second = tool(on: try host("desk-b"))
        let fresh = loaded(reset, [second])
        let pending = reducer.reduce(state: fresh, intent: .decide(approvalId: second.id, decision: .deny)).state

        let firstKey = ApprovalDraftKey(approval: first)
        let secondKey = ApprovalDraftKey(approval: second)
        for late in [
            InboxIntent.decisionSubmitted(accepted(first.id, .approve), key: firstKey, connection: oldConnection),
            .decisionSubmitted(
                ApprovalOutcome(approvalId: first.id, decision: .approve, acceptedByServer: false, refusalCode: "approval_changed", message: "old"),
                key: firstKey,
                connection: oldConnection
            ),
            .decisionFailed(key: firstKey, message: "old failure", connection: oldConnection),
            .decisionSubmitted(accepted(first.id, .approve), key: firstKey, connection: pending.connectionGeneration),
            .decisionFailed(key: firstKey, message: "old failure", connection: pending.connectionGeneration)
        ] {
            let result = reducer.reduce(state: pending, intent: late)
            XCTAssertEqual(result.state, pending)
            XCTAssertTrue(result.effects.isEmpty)
        }

        let lost = reducer.reduce(state: pending, intent: .accessLost("mobile_scope_denied")).state
        XCTAssertGreaterThan(lost.connectionGeneration, pending.connectionGeneration)
        XCTAssertEqual(
            reducer.reduce(state: lost, intent: .decisionSubmitted(accepted(second.id, .deny), key: secondKey, connection: pending.connectionGeneration)).state,
            lost
        )

        let current = reducer.reduce(
            state: pending,
            intent: .decisionSubmitted(accepted(second.id, .deny), key: secondKey, connection: pending.connectionGeneration)
        )
        XCTAssertEqual(current.state.acceptedMessages[second.id], "처리 결과를 접수했습니다.")
        XCTAssertFalse(current.state.pendingSubmissionIds.contains(second.id))
    }

    func testDenialDraftSurvivesTransientToolOutageAndIsScopedByHostRequestAndHash() throws {
        let desk = try host("desk-a")
        let original = tool(on: desk)
        let key = ApprovalDraftKey(approval: original)
        var state = loaded(InboxState(), [original])
        state = reducer.reduce(state: state, intent: .updateDenialDraft(key, "rm 명령이 위험합니다")).state
        XCTAssertEqual(state.denialDraft(for: original), "rm 명령이 위험합니다")

        state = loaded(state, [])
        XCTAssertNil(state.approvals.first)
        state = loaded(state, [original])
        XCTAssertEqual(state.denialDraft(for: original), "rm 명령이 위험합니다")

        XCTAssertEqual(state.denialDraft(for: tool(on: try host("desk-b"))), "")
        let changed = tool(on: desk, hash: String(repeating: "b", count: 64))
        XCTAssertEqual(state.denialDraft(for: changed), "")
        let replaced = loaded(state, [changed])
        XCTAssertTrue(replaced.denialDrafts.isEmpty)

        let orphan = reducer.reduce(state: loaded(state, []), intent: .updateDenialDraft(key, "다른 글"))
        XCTAssertEqual(orphan.state.denialDraft(for: original), "rm 명령이 위험합니다")

        let cancelled = reducer.reduce(state: state, intent: .updateDenialDraft(key, "")).state
        XCTAssertTrue(cancelled.denialDrafts.isEmpty)

        let denied = reducer.reduce(
            state: state,
            intent: .decide(approvalId: original.id, decision: .deny, reason: "rm 명령이 위험합니다")
        ).state
        XCTAssertEqual(denied.denialDraft(for: original), "rm 명령이 위험합니다")
        let submitted = reducer.reduce(
            state: denied,
            intent: .decisionSubmitted(accepted(original.id, .deny), key: key, connection: denied.connectionGeneration)
        ).state
        XCTAssertTrue(submitted.denialDrafts.isEmpty)

        XCTAssertTrue(reducer.reduce(state: state, intent: .resetForConnectionChange).state.denialDrafts.isEmpty)
        XCTAssertTrue(reducer.reduce(state: state, intent: .accessLost("forbidden")).state.denialDrafts.isEmpty)
    }

    func testAcceptedDecisionStaysVisibleAfterRequestLeavesList() throws {
        let item = tool(on: try host("desk-a"))
        let decided = reducer.reduce(state: loaded(InboxState(), [item]), intent: .decide(approvalId: item.id, decision: .deny)).state
        let submitted = reducer.reduce(
            state: decided,
            intent: .decisionSubmitted(accepted(item.id, .deny), key: ApprovalDraftKey(approval: item), connection: decided.connectionGeneration)
        ).state
        let gone = loaded(submitted, [])
        XCTAssertTrue(gone.approvals.isEmpty)
        XCTAssertEqual(gone.settledMessage(for: item.id), "처리 결과를 접수했습니다.")
        XCTAssertEqual(loaded(gone, []).settledMessage(for: item.id), "처리 결과를 접수했습니다.")
        XCTAssertNil(reducer.reduce(state: gone, intent: .resetForConnectionChange).state.settledMessage(for: item.id))
    }

    func testReplacedPayloadIsProtectedFromLateResultOfPreviousPayload() throws {
        let desk = try host("desk-a")
        let a = tool(on: desk)
        let b = tool(on: desk, hash: String(repeating: "b", count: 64))
        let keyA = ApprovalDraftKey(approval: a)
        let keyB = ApprovalDraftKey(approval: b)
        XCTAssertEqual(a.id, b.id)
        XCTAssertNotEqual(keyA, keyB)

        let draftedA = reducer.reduce(state: loaded(InboxState(), [a]), intent: .updateDenialDraft(keyA, "A 이유")).state
        let submittedA = reducer.reduce(state: draftedA, intent: .decide(approvalId: a.id, decision: .deny, reason: "A 이유"))
        XCTAssertEqual(submittedA.effects, [.executeDecision(approval: a, decision: .deny, reason: "A 이유", connection: draftedA.connectionGeneration)])
        let connection = submittedA.state.connectionGeneration

        let replaced = loaded(submittedA.state, [b])
        XCTAssertFalse(replaced.pendingSubmissionIds.contains(b.id))
        XCTAssertNil(replaced.pendingDecisions[b.id])
        XCTAssertNil(replaced.submissionKeys[b.id])
        XCTAssertTrue(replaced.denialDrafts.isEmpty)
        let draftedB = reducer.reduce(state: replaced, intent: .updateDenialDraft(keyB, "B 이유")).state
        XCTAssertEqual(draftedB.denialDraft(for: b), "B 이유")

        let lateA: [InboxIntent] = [
            .decisionSubmitted(accepted(a.id, .deny), key: keyA, connection: connection),
            .decisionSubmitted(
                ApprovalOutcome(approvalId: a.id, decision: .deny, acceptedByServer: false, refusalCode: "approval_changed", message: "A refused"),
                key: keyA,
                connection: connection
            ),
            .decisionFailed(key: keyA, message: "A failed", connection: connection)
        ]
        for late in lateA {
            let result = reducer.reduce(state: draftedB, intent: late)
            XCTAssertEqual(result.state, draftedB)
            XCTAssertTrue(result.effects.isEmpty)
            XCTAssertNil(result.state.settledMessage(for: b.id))
            XCTAssertEqual(ApprovalDetailView.phase(for: b, state: result.state), .idle)
        }

        let pendingB = reducer.reduce(state: draftedB, intent: .decide(approvalId: b.id, decision: .deny, reason: "B 이유"))
        XCTAssertEqual(pendingB.effects, [.executeDecision(approval: b, decision: .deny, reason: "B 이유", connection: connection)])
        for late in lateA {
            let result = reducer.reduce(state: pendingB.state, intent: late)
            XCTAssertEqual(result.state, pendingB.state)
            XCTAssertTrue(result.state.pendingSubmissionIds.contains(b.id))
            XCTAssertEqual(result.state.denialDraft(for: b), "B 이유")
        }

        let failedB = reducer.reduce(state: pendingB.state, intent: .decisionFailed(key: keyB, message: "B failed", connection: connection)).state
        XCTAssertEqual(failedB.decisionErrors[b.id], "B failed")
        XCTAssertEqual(failedB.denialDraft(for: b), "B 이유")
        for late in lateA {
            XCTAssertEqual(reducer.reduce(state: failedB, intent: late).state, failedB)
        }

        let acceptedB = reducer.reduce(state: pendingB.state, intent: .decisionSubmitted(accepted(b.id, .deny), key: keyB, connection: connection))
        XCTAssertEqual(acceptedB.state.acceptedMessages[b.id], "처리 결과를 접수했습니다.")
        XCTAssertTrue(acceptedB.state.denialDrafts.isEmpty)
        for late in lateA {
            XCTAssertEqual(reducer.reduce(state: acceptedB.state, intent: late).state, acceptedB.state)
        }
    }

    func testPreviousPayloadOutcomeDoesNotLeakIntoReplacement() throws {
        let desk = try host("desk-a")
        let a = tool(on: desk)
        let b = tool(on: desk, hash: String(repeating: "b", count: 64))
        let keyA = ApprovalDraftKey(approval: a)
        let decided = reducer.reduce(state: loaded(InboxState(), [a]), intent: .decide(approvalId: a.id, decision: .deny)).state
        let connection = decided.connectionGeneration

        let acceptedA = reducer.reduce(state: decided, intent: .decisionSubmitted(accepted(a.id, .deny), key: keyA, connection: connection)).state
        let refusedA = reducer.reduce(
            state: decided,
            intent: .decisionSubmitted(
                ApprovalOutcome(approvalId: a.id, decision: .deny, acceptedByServer: false, refusalCode: "approval_changed", message: "A refused"),
                key: keyA,
                connection: connection
            )
        ).state
        let failedA = reducer.reduce(state: decided, intent: .decisionFailed(key: keyA, message: "A failed", connection: connection)).state

        for settled in [acceptedA, refusedA, failedA] {
            let replaced = loaded(settled, [b])
            XCTAssertNil(replaced.acceptedMessages[b.id])
            XCTAssertNil(replaced.settledMessage(for: b.id))
            XCTAssertNil(replaced.refusals[b.id])
            XCTAssertNil(replaced.decisionErrors[b.id])
            XCTAssertEqual(ApprovalDetailView.phase(for: b, state: replaced), .idle)
            XCTAssertEqual(
                reducer.reduce(state: replaced, intent: .decide(approvalId: b.id, decision: .deny)).effects,
                [.executeDecision(approval: b, decision: .deny, connection: connection)]
            )
        }
    }

    func testLateResultResolvesRequestThatLeftTheList() throws {
        let item = tool(on: try host("desk-a"))
        let key = ApprovalDraftKey(approval: item)
        let drafted = reducer.reduce(state: loaded(InboxState(), [item]), intent: .updateDenialDraft(key, "이유")).state
        let decided = reducer.reduce(state: drafted, intent: .decide(approvalId: item.id, decision: .deny, reason: "이유")).state
        let gone = loaded(decided, [])
        XCTAssertTrue(gone.pendingSubmissionIds.contains(item.id))
        XCTAssertEqual(gone.denialDraft(for: item), "이유")

        let late = reducer.reduce(state: gone, intent: .decisionSubmitted(accepted(item.id, .deny), key: key, connection: gone.connectionGeneration))
        XCTAssertEqual(late.effects, [.fetchApprovals(generation: late.state.loadGeneration)])
        XCTAssertFalse(late.state.pendingSubmissionIds.contains(item.id))
        XCTAssertTrue(late.state.denialDrafts.isEmpty)
        let settled = reducer.reduce(state: late.state, intent: .loaded([], generation: late.state.loadGeneration)).state
        XCTAssertEqual(settled.settledMessage(for: item.id), "처리 결과를 접수했습니다.")
        XCTAssertEqual(settled.resolvedOrder, [item.id])

        let failed = reducer.reduce(state: gone, intent: .decisionFailed(key: key, message: "끊김", connection: gone.connectionGeneration)).state
        XCTAssertFalse(failed.pendingSubmissionIds.contains(item.id))
        XCTAssertEqual(failed.decisionErrors[item.id], "끊김")
    }

    func testResolvedMessagesAreBoundedInArrivalOrder() throws {
        let desk = try host("desk-a")
        let limit = InboxState.resolvedMessageLimit
        let ids = (0..<(limit + 5)).map { String(format: "tool-approval:ta-%03d", $0) }
        var state = InboxState()
        for id in ids.reversed() {
            let item = tool(on: desk, id: id)
            let decided = reducer.reduce(state: loaded(state, [item]), intent: .decide(approvalId: id, decision: .deny)).state
            let submitted = reducer.reduce(
                state: decided,
                intent: .decisionSubmitted(accepted(id, .deny), key: ApprovalDraftKey(approval: item), connection: decided.connectionGeneration)
            ).state
            state = loaded(submitted, [])
        }
        let newest = Array(ids.reversed().suffix(limit))
        XCTAssertEqual(state.resolvedOrder, newest)
        XCTAssertEqual(Set(state.resolvedMessages.keys), Set(newest))
        XCTAssertLessThanOrEqual(state.outcomeKeys.count, limit)
        for id in ids.suffix(5) {
            XCTAssertNil(state.settledMessage(for: id))
        }

        let pair = [tool(on: desk, id: "tool-approval:pair-b"), tool(on: desk, id: "tool-approval:pair-a")]
        var both = loaded(InboxState(), pair)
        for item in pair {
            let decided = reducer.reduce(state: both, intent: .decide(approvalId: item.id, decision: .deny)).state
            both = reducer.reduce(
                state: decided,
                intent: .decisionSubmitted(accepted(item.id, .deny), key: ApprovalDraftKey(approval: item), connection: decided.connectionGeneration)
            ).state
        }
        XCTAssertEqual(loaded(both, []).resolvedOrder, ["tool-approval:pair-a", "tool-approval:pair-b"])
    }

    func testDenyInProgressDoesNotClaimFaceId() throws {
        let item = tool(on: try host("desk-a"))
        XCTAssertTrue(item.requiresBiometric)
        let ready = loaded(InboxState(), [item])
        let denying = reducer.reduce(state: ready, intent: .decide(approvalId: item.id, decision: .deny, reason: "no")).state
        XCTAssertEqual(ApprovalDetailView.phase(for: item, state: denying), .working("요청 중"))
        let approving = reducer.reduce(state: ready, intent: .decide(approvalId: item.id, decision: .approve)).state
        XCTAssertEqual(ApprovalDetailView.phase(for: item, state: approving), .working("Face ID 확인 중"))
    }

    func testNewForbiddenCodeOnApprovalReadRevokesAccess() {
        let unknown = DomainError.approvalReadRefusal(status: 403, code: "approval_device_retired", message: "retired")
        XCTAssertEqual(unknown, .serverRefused(code: "http_403", message: "retired"))
        XCTAssertTrue(unknown?.revokesApprovalAccess ?? false)
        XCTAssertFalse(DomainError.serverRefused(code: "approval_device_retired", message: "retired").revokesApprovalAccess)
        XCTAssertEqual(
            DomainError.approvalReadRefusal(status: 403, code: "mobile_scope_denied", message: "scope"),
            .serverRefused(code: "mobile_scope_denied", message: "scope")
        )
        XCTAssertTrue(DomainError.approvalReadRefusal(status: 401, code: "device_revoked", message: nil)?.revokesApprovalAccess ?? false)
        XCTAssertNil(DomainError.approvalReadRefusal(status: 409, code: "approval_device_retired", message: nil))
        XCTAssertNil(DomainError.approvalReadRefusal(status: 500, code: nil, message: nil))
    }

    func testInboxBoundaryTrackerSeesFirstHostSwitch() throws {
        let a = try host("desk-a")
        let b = try host("desk-b")
        var tracker = InboxBoundaryTracker(ConnectionState(profiles: [a], activeProfileId: a.id))
        XCTAssertTrue(tracker.observe(ConnectionState(profiles: [a, b], activeProfileId: b.id)))
        XCTAssertFalse(tracker.observe(ConnectionState(profiles: [a, b], activeProfileId: b.id)))
        XCTAssertTrue(tracker.observe(ConnectionState(profiles: [a, b], activeProfileId: b.id, requiresRepair: true)))
        var empty = InboxBoundaryTracker(ConnectionState())
        XCTAssertFalse(empty.observe(ConnectionState()))
        XCTAssertTrue(empty.observe(ConnectionState(profiles: [a], activeProfileId: a.id)))
    }
}
