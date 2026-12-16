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

    private func refused(_ id: String, _ message: String) -> ApprovalOutcome {
        ApprovalOutcome(approvalId: id, decision: .deny, acceptedByServer: false, refusalCode: "approval_changed", message: message)
    }

    private func submit(
        _ state: InboxState,
        _ id: String,
        _ decision: ApprovalResolution,
        reason: String? = nil
    ) throws -> (state: InboxState, connection: Int, attempt: Int) {
        let result = reducer.reduce(state: state, intent: .decide(approvalId: id, decision: decision, reason: reason))
        guard case .executeDecision(_, _, _, let connection, let attempt) = try XCTUnwrap(result.effects.first) else {
            throw DomainError.invalidInput("decision effect missing")
        }
        return (result.state, connection, attempt)
    }

    func testLateDecisionResultFromPreviousConnectionCannotChangeNewConnection() throws {
        let first = tool(on: try host("desk-a"))
        let decided = try submit(loaded(InboxState(), [first]), first.id, .approve)
        let oldConnection = decided.connection
        let oldAttempt = decided.attempt
        let reset = reducer.reduce(state: decided.state, intent: .resetForConnectionChange).state
        XCTAssertNotEqual(reset.connectionGeneration, oldConnection)
        let second = tool(on: try host("desk-b"))
        let fresh = loaded(reset, [second])
        let submitted = try submit(fresh, second.id, .deny)
        let pending = submitted.state
        XCTAssertGreaterThan(submitted.attempt, oldAttempt)

        let firstKey = ApprovalDraftKey(approval: first)
        let secondKey = ApprovalDraftKey(approval: second)
        for late in [
            InboxIntent.decisionSubmitted(accepted(first.id, .approve), key: firstKey, connection: oldConnection, attempt: oldAttempt),
            .decisionSubmitted(refused(first.id, "old"), key: firstKey, connection: oldConnection, attempt: oldAttempt),
            .decisionFailed(key: firstKey, message: "old failure", connection: oldConnection, attempt: oldAttempt),
            .decisionSubmitted(accepted(first.id, .approve), key: firstKey, connection: pending.connectionGeneration, attempt: submitted.attempt),
            .decisionFailed(key: firstKey, message: "old failure", connection: pending.connectionGeneration, attempt: submitted.attempt),
            .decisionSubmitted(accepted(second.id, .deny), key: secondKey, connection: oldConnection, attempt: submitted.attempt)
        ] {
            let result = reducer.reduce(state: pending, intent: late)
            XCTAssertEqual(result.state, pending)
            XCTAssertTrue(result.effects.isEmpty)
        }

        let lost = reducer.reduce(state: pending, intent: .accessLost("mobile_scope_denied")).state
        XCTAssertGreaterThan(lost.connectionGeneration, pending.connectionGeneration)
        XCTAssertEqual(
            reducer.reduce(
                state: lost,
                intent: .decisionSubmitted(accepted(second.id, .deny), key: secondKey, connection: pending.connectionGeneration, attempt: submitted.attempt)
            ).state,
            lost
        )

        let current = reducer.reduce(
            state: pending,
            intent: .decisionSubmitted(accepted(second.id, .deny), key: secondKey, connection: pending.connectionGeneration, attempt: submitted.attempt)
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
        XCTAssertTrue(replaced.denialDraftOrder.isEmpty)

        let orphan = reducer.reduce(state: loaded(state, []), intent: .updateDenialDraft(key, "다른 글"))
        XCTAssertEqual(orphan.state.denialDraft(for: original), "rm 명령이 위험합니다")

        let cancelled = reducer.reduce(state: state, intent: .updateDenialDraft(key, "")).state
        XCTAssertTrue(cancelled.denialDrafts.isEmpty)
        XCTAssertTrue(cancelled.denialDraftOrder.isEmpty)

        let denied = try submit(state, original.id, .deny, reason: "rm 명령이 위험합니다")
        XCTAssertEqual(denied.state.denialDraft(for: original), "rm 명령이 위험합니다")
        let submitted = reducer.reduce(
            state: denied.state,
            intent: .decisionSubmitted(accepted(original.id, .deny), key: key, connection: denied.connection, attempt: denied.attempt)
        ).state
        XCTAssertTrue(submitted.denialDrafts.isEmpty)
        XCTAssertTrue(submitted.denialDraftOrder.isEmpty)

        XCTAssertTrue(reducer.reduce(state: state, intent: .resetForConnectionChange).state.denialDrafts.isEmpty)
        XCTAssertTrue(reducer.reduce(state: state, intent: .accessLost("forbidden")).state.denialDrafts.isEmpty)
    }

    func testRetainedDenialDraftsAreBoundedByMostRecentEdit() throws {
        let desk = try host("desk-a")
        let limit = InboxState.denialDraftLimit
        let items = (0..<(limit + 3)).map { tool(on: desk, id: String(format: "tool-approval:draft-%03d", $0)) }
        var state = loaded(InboxState(), items)
        for item in items {
            state = reducer.reduce(state: state, intent: .updateDenialDraft(ApprovalDraftKey(approval: item), "이유 \(item.id)")).state
        }
        let touched = items[0]
        state = reducer.reduce(state: state, intent: .updateDenialDraft(ApprovalDraftKey(approval: touched), "다시 쓴 이유")).state
        XCTAssertEqual(state.denialDrafts.count, limit + 3)

        let live = loaded(state, items)
        XCTAssertEqual(live.denialDrafts.count, limit + 3)

        let outage = loaded(state, [])
        XCTAssertEqual(outage.denialDrafts.count, limit)
        XCTAssertEqual(outage.denialDraftOrder.count, limit)
        let longerOutage = loaded(loaded(outage, []), [])
        XCTAssertEqual(longerOutage.denialDrafts, outage.denialDrafts)
        XCTAssertEqual(longerOutage.denialDraftOrder, outage.denialDraftOrder)

        let restored = loaded(outage, items)
        XCTAssertEqual(restored.denialDraft(for: touched), "다시 쓴 이유")
        for dropped in items[1...3] {
            XCTAssertEqual(restored.denialDraft(for: dropped), "")
        }
        for kept in items[4...] {
            XCTAssertEqual(restored.denialDraft(for: kept), "이유 \(kept.id)")
        }
        for item in items {
            XCTAssertEqual(restored.denialDraft(for: tool(on: try host("desk-b"), id: item.id)), "")
            XCTAssertEqual(restored.denialDraft(for: tool(on: desk, hash: String(repeating: "c", count: 64), id: item.id)), "")
        }

        let partial = loaded(state, Array(items.prefix(2)))
        XCTAssertEqual(partial.denialDraft(for: items[0]), "다시 쓴 이유")
        XCTAssertEqual(partial.denialDraft(for: items[1]), "이유 \(items[1].id)")
        XCTAssertEqual(partial.denialDrafts.count, limit + 2)
    }

    func testAcceptedDecisionStaysVisibleAfterRequestLeavesList() throws {
        let item = tool(on: try host("desk-a"))
        let decided = try submit(loaded(InboxState(), [item]), item.id, .deny)
        let submitted = reducer.reduce(
            state: decided.state,
            intent: .decisionSubmitted(accepted(item.id, .deny), key: ApprovalDraftKey(approval: item), connection: decided.connection, attempt: decided.attempt)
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
        XCTAssertEqual(
            submittedA.effects,
            [.executeDecision(approval: a, decision: .deny, reason: "A 이유", connection: draftedA.connectionGeneration, attempt: 1)]
        )
        let connection = submittedA.state.connectionGeneration

        let replaced = loaded(submittedA.state, [b])
        XCTAssertFalse(replaced.pendingSubmissionIds.contains(b.id))
        XCTAssertNil(replaced.pendingDecisions[b.id])
        XCTAssertNil(replaced.submissionKeys[b.id])
        XCTAssertNil(replaced.submissionAttempts[b.id])
        XCTAssertTrue(replaced.denialDrafts.isEmpty)
        let draftedB = reducer.reduce(state: replaced, intent: .updateDenialDraft(keyB, "B 이유")).state
        XCTAssertEqual(draftedB.denialDraft(for: b), "B 이유")

        let lateA: [InboxIntent] = [
            .decisionSubmitted(accepted(a.id, .deny), key: keyA, connection: connection, attempt: 1),
            .decisionSubmitted(refused(a.id, "A refused"), key: keyA, connection: connection, attempt: 1),
            .decisionFailed(key: keyA, message: "A failed", connection: connection, attempt: 1)
        ]
        for late in lateA {
            let result = reducer.reduce(state: draftedB, intent: late)
            XCTAssertEqual(result.state, draftedB)
            XCTAssertTrue(result.effects.isEmpty)
            XCTAssertNil(result.state.settledMessage(for: b.id))
            XCTAssertEqual(ApprovalDetailView.phase(for: b, state: result.state), .idle)
        }

        let pendingB = reducer.reduce(state: draftedB, intent: .decide(approvalId: b.id, decision: .deny, reason: "B 이유"))
        XCTAssertEqual(pendingB.effects, [.executeDecision(approval: b, decision: .deny, reason: "B 이유", connection: connection, attempt: 2)])
        for late in lateA {
            let result = reducer.reduce(state: pendingB.state, intent: late)
            XCTAssertEqual(result.state, pendingB.state)
            XCTAssertTrue(result.state.pendingSubmissionIds.contains(b.id))
            XCTAssertEqual(result.state.denialDraft(for: b), "B 이유")
        }

        let failedB = reducer.reduce(
            state: pendingB.state,
            intent: .decisionFailed(key: keyB, message: "B failed", connection: connection, attempt: 2)
        ).state
        XCTAssertEqual(failedB.decisionErrors[b.id], "B failed")
        XCTAssertEqual(failedB.denialDraft(for: b), "B 이유")
        for late in lateA {
            XCTAssertEqual(reducer.reduce(state: failedB, intent: late).state, failedB)
        }

        let acceptedB = reducer.reduce(
            state: pendingB.state,
            intent: .decisionSubmitted(accepted(b.id, .deny), key: keyB, connection: connection, attempt: 2)
        )
        XCTAssertEqual(acceptedB.state.acceptedMessages[b.id], "처리 결과를 접수했습니다.")
        XCTAssertTrue(acceptedB.state.denialDrafts.isEmpty)
        for late in lateA {
            XCTAssertEqual(reducer.reduce(state: acceptedB.state, intent: late).state, acceptedB.state)
        }
    }

    func testEarlierAttemptOfSamePayloadCannotSettleLaterAttempt() throws {
        let desk = try host("desk-a")
        let a = tool(on: desk)
        let b = tool(on: desk, hash: String(repeating: "b", count: 64))
        let other = tool(on: desk, id: "tool-approval:other")
        let keyA = ApprovalDraftKey(approval: a)
        let otherKey = ApprovalDraftKey(approval: other)

        let firstA = try submit(loaded(InboxState(), [a, other]), a.id, .deny, reason: "첫 이유")
        let otherPending = try submit(firstA.state, other.id, .deny)
        let viaB = loaded(otherPending.state, [b, other])
        XCTAssertNil(viaB.submissionAttempts[a.id])
        let backToA = loaded(viaB, [a, other])
        let drafted = reducer.reduce(state: backToA, intent: .updateDenialDraft(keyA, "새 이유")).state
        let secondA = try submit(drafted, a.id, .deny, reason: "새 이유")
        XCTAssertEqual(secondA.connection, firstA.connection)
        XCTAssertNotEqual(secondA.attempt, firstA.attempt)
        XCTAssertNotEqual(secondA.attempt, otherPending.attempt)
        XCTAssertEqual(secondA.state.submissionKeys[a.id], keyA)

        let stale: [InboxIntent] = [
            .decisionSubmitted(accepted(a.id, .deny), key: keyA, connection: firstA.connection, attempt: firstA.attempt),
            .decisionSubmitted(refused(a.id, "첫 거절"), key: keyA, connection: firstA.connection, attempt: firstA.attempt),
            .decisionFailed(key: keyA, message: "첫 실패", connection: firstA.connection, attempt: firstA.attempt),
            .decisionSubmitted(accepted(a.id, .deny), key: keyA, connection: firstA.connection, attempt: otherPending.attempt),
            .decisionFailed(key: keyA, message: "남의 시도", connection: firstA.connection, attempt: otherPending.attempt),
            .decisionSubmitted(accepted(a.id, .deny), key: keyA, connection: firstA.connection + 1, attempt: secondA.attempt)
        ]
        for late in stale {
            let result = reducer.reduce(state: secondA.state, intent: late)
            XCTAssertEqual(result.state, secondA.state)
            XCTAssertTrue(result.effects.isEmpty)
            XCTAssertTrue(result.state.pendingSubmissionIds.contains(a.id))
            XCTAssertNil(result.state.settledMessage(for: a.id))
            XCTAssertNil(result.state.refusals[a.id])
            XCTAssertNil(result.state.decisionErrors[a.id])
            XCTAssertEqual(result.state.denialDraft(for: a), "새 이유")
            XCTAssertTrue(result.state.pendingSubmissionIds.contains(other.id))
        }

        let otherDone = reducer.reduce(
            state: secondA.state,
            intent: .decisionSubmitted(accepted(other.id, .deny), key: otherKey, connection: otherPending.connection, attempt: otherPending.attempt)
        ).state
        XCTAssertEqual(otherDone.acceptedMessages[other.id], "처리 결과를 접수했습니다.")
        XCTAssertTrue(otherDone.pendingSubmissionIds.contains(a.id))
        XCTAssertEqual(otherDone.submissionAttempts[a.id], secondA.attempt)

        let failedSecond = reducer.reduce(
            state: secondA.state,
            intent: .decisionFailed(key: keyA, message: "새 실패", connection: secondA.connection, attempt: secondA.attempt)
        ).state
        XCTAssertEqual(failedSecond.decisionErrors[a.id], "새 실패")
        for late in stale {
            XCTAssertEqual(reducer.reduce(state: failedSecond, intent: late).state, failedSecond)
        }

        let acceptedSecond = reducer.reduce(
            state: secondA.state,
            intent: .decisionSubmitted(accepted(a.id, .deny), key: keyA, connection: secondA.connection, attempt: secondA.attempt)
        )
        XCTAssertEqual(acceptedSecond.state.acceptedMessages[a.id], "처리 결과를 접수했습니다.")
        XCTAssertFalse(acceptedSecond.state.pendingSubmissionIds.contains(a.id))
        XCTAssertEqual(acceptedSecond.effects, [.fetchApprovals(generation: acceptedSecond.state.loadGeneration)])
        for late in stale {
            XCTAssertEqual(reducer.reduce(state: acceptedSecond.state, intent: late).state, acceptedSecond.state)
        }

        let reconnected = reducer.reduce(state: secondA.state, intent: .resetForConnectionChange).state
        let resumed = try submit(loaded(reconnected, [a]), a.id, .deny)
        XCTAssertGreaterThan(resumed.attempt, secondA.attempt)
    }

    func testPreviousPayloadOutcomeDoesNotLeakIntoReplacement() throws {
        let desk = try host("desk-a")
        let a = tool(on: desk)
        let b = tool(on: desk, hash: String(repeating: "b", count: 64))
        let keyA = ApprovalDraftKey(approval: a)
        let decided = try submit(loaded(InboxState(), [a]), a.id, .deny)
        let connection = decided.connection

        let acceptedA = reducer.reduce(
            state: decided.state,
            intent: .decisionSubmitted(accepted(a.id, .deny), key: keyA, connection: connection, attempt: decided.attempt)
        ).state
        let refusedA = reducer.reduce(
            state: decided.state,
            intent: .decisionSubmitted(refused(a.id, "A refused"), key: keyA, connection: connection, attempt: decided.attempt)
        ).state
        let failedA = reducer.reduce(
            state: decided.state,
            intent: .decisionFailed(key: keyA, message: "A failed", connection: connection, attempt: decided.attempt)
        ).state

        for settled in [acceptedA, refusedA, failedA] {
            let replaced = loaded(settled, [b])
            XCTAssertNil(replaced.acceptedMessages[b.id])
            XCTAssertNil(replaced.settledMessage(for: b.id))
            XCTAssertNil(replaced.refusals[b.id])
            XCTAssertNil(replaced.decisionErrors[b.id])
            XCTAssertEqual(ApprovalDetailView.phase(for: b, state: replaced), .idle)
            XCTAssertEqual(
                reducer.reduce(state: replaced, intent: .decide(approvalId: b.id, decision: .deny)).effects,
                [.executeDecision(approval: b, decision: .deny, connection: connection, attempt: decided.attempt + 1)]
            )
        }
    }

    func testLateResultResolvesRequestThatLeftTheList() throws {
        let item = tool(on: try host("desk-a"))
        let key = ApprovalDraftKey(approval: item)
        let drafted = reducer.reduce(state: loaded(InboxState(), [item]), intent: .updateDenialDraft(key, "이유")).state
        let decided = try submit(drafted, item.id, .deny, reason: "이유")
        let gone = loaded(decided.state, [])
        XCTAssertTrue(gone.pendingSubmissionIds.contains(item.id))
        XCTAssertEqual(gone.denialDraft(for: item), "이유")

        let late = reducer.reduce(
            state: gone,
            intent: .decisionSubmitted(accepted(item.id, .deny), key: key, connection: decided.connection, attempt: decided.attempt)
        )
        XCTAssertEqual(late.effects, [.fetchApprovals(generation: late.state.loadGeneration)])
        XCTAssertFalse(late.state.pendingSubmissionIds.contains(item.id))
        XCTAssertTrue(late.state.denialDrafts.isEmpty)
        let settled = reducer.reduce(state: late.state, intent: .loaded([], generation: late.state.loadGeneration)).state
        XCTAssertEqual(settled.settledMessage(for: item.id), "처리 결과를 접수했습니다.")
        XCTAssertEqual(settled.resolvedOrder, [item.id])

        let failed = reducer.reduce(
            state: gone,
            intent: .decisionFailed(key: key, message: "끊김", connection: decided.connection, attempt: decided.attempt)
        ).state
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
            let decided = try submit(loaded(state, [item]), id, .deny)
            let submitted = reducer.reduce(
                state: decided.state,
                intent: .decisionSubmitted(accepted(id, .deny), key: ApprovalDraftKey(approval: item), connection: decided.connection, attempt: decided.attempt)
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
            let decided = try submit(both, item.id, .deny)
            both = reducer.reduce(
                state: decided.state,
                intent: .decisionSubmitted(accepted(item.id, .deny), key: ApprovalDraftKey(approval: item), connection: decided.connection, attempt: decided.attempt)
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
