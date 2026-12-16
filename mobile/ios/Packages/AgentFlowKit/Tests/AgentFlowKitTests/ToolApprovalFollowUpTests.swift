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

    private func tool(on profile: RemoteHostProfile, hash: String = String(repeating: "a", count: 64)) -> ApprovalRequest {
        ApprovalRequest(
            id: "tool-approval:ta-1", cardId: nil, source: .sessionTool,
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

        for late in [
            InboxIntent.decisionSubmitted(accepted(first.id, .approve), connection: oldConnection),
            .decisionSubmitted(
                ApprovalOutcome(approvalId: first.id, decision: .approve, acceptedByServer: false, refusalCode: "approval_changed", message: "old"),
                connection: oldConnection
            ),
            .decisionFailed(approvalId: first.id, message: "old failure", connection: oldConnection)
        ] {
            let result = reducer.reduce(state: pending, intent: late)
            XCTAssertEqual(result.state, pending)
            XCTAssertTrue(result.effects.isEmpty)
        }

        let lost = reducer.reduce(state: pending, intent: .accessLost("mobile_scope_denied")).state
        XCTAssertGreaterThan(lost.connectionGeneration, pending.connectionGeneration)
        XCTAssertEqual(
            reducer.reduce(state: lost, intent: .decisionSubmitted(accepted(second.id, .deny), connection: pending.connectionGeneration)).state,
            lost
        )

        let current = reducer.reduce(state: pending, intent: .decisionSubmitted(accepted(second.id, .deny), connection: pending.connectionGeneration))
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
            intent: .decisionSubmitted(accepted(original.id, .deny), connection: denied.connectionGeneration)
        ).state
        XCTAssertTrue(submitted.denialDrafts.isEmpty)

        XCTAssertTrue(reducer.reduce(state: state, intent: .resetForConnectionChange).state.denialDrafts.isEmpty)
        XCTAssertTrue(reducer.reduce(state: state, intent: .accessLost("forbidden")).state.denialDrafts.isEmpty)
    }

    func testAcceptedDecisionStaysVisibleAfterRequestLeavesList() throws {
        let item = tool(on: try host("desk-a"))
        let decided = reducer.reduce(state: loaded(InboxState(), [item]), intent: .decide(approvalId: item.id, decision: .deny)).state
        let submitted = reducer.reduce(state: decided, intent: .decisionSubmitted(accepted(item.id, .deny), connection: decided.connectionGeneration)).state
        let gone = loaded(submitted, [])
        XCTAssertTrue(gone.approvals.isEmpty)
        XCTAssertEqual(gone.settledMessage(for: item.id), "처리 결과를 접수했습니다.")
        XCTAssertEqual(loaded(gone, []).settledMessage(for: item.id), "처리 결과를 접수했습니다.")
        XCTAssertNil(reducer.reduce(state: gone, intent: .resetForConnectionChange).state.settledMessage(for: item.id))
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
