@testable import AgentFlowData
@testable import AgentFlowDesignSystem
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

private final class StubPmWorkTasksRepo: PmWorkTasksRepository, @unchecked Sendable {
    var views: [PmWorkTasksView]
    var detailsByTaskId: [String: Result<PmWorkTaskDetail, Error>]
    var listError: Error?
    var fetchDetailCalls: [String] = []
    var continueCalls: [String] = []
    var continueGate: (@Sendable () async -> Void)?

    init(
        views: [PmWorkTasksView],
        detailsByTaskId: [String: Result<PmWorkTaskDetail, Error>] = [:]
    ) {
        self.views = views
        self.detailsByTaskId = detailsByTaskId
    }

    func fetchWorkTasks(sessionId: String) async throws -> PmWorkTasksView {
        if let listError { throw listError }
        return views.count > 1 ? views.removeFirst() : views[0]
    }

    func fetchWorkTaskDetail(sessionId: String, taskId: String) async throws -> PmWorkTaskDetail {
        fetchDetailCalls.append(taskId)
        if let entry = detailsByTaskId[taskId] {
            return try entry.get()
        }
        throw DomainError.serverRefused(code: "work_task_not_found", message: "missing")
    }

    func pauseWorkTask(sessionId: String, taskId: String) async throws -> PmWorkTask {
        throw DomainError.serverRefused(code: "unsupported", message: "stub")
    }

    func resumeWorkTask(sessionId: String, taskId: String) async throws -> PmWorkTask {
        throw DomainError.serverRefused(code: "unsupported", message: "stub")
    }

    func continuePmTeam(sessionId: String) async throws -> ResumeRecoveryOutcome {
        continueCalls.append(sessionId)
        if let continueGate {
            await continueGate()
        }
        return ResumeRecoveryOutcome(ok: true, sessionId: sessionId, alreadyQueued: false, turnId: "turn-resumed")
    }
}

private final class StubSessionAgentsRepo: SessionAgentsRepository, @unchecked Sendable {
    var calls: [(sessionId: String, scope: SessionAgentsScope, limit: Int, cursor: String?)] = []
    var handlers: [(String, SessionAgentsScope, Int, String?) async throws -> SessionAgentsPage] = []

    func fetchSessionAgents(
        sessionId: String,
        scope: SessionAgentsScope,
        limit: Int,
        cursor: String?
    ) async throws -> SessionAgentsPage {
        calls.append((sessionId, scope, limit, cursor))
        if !handlers.isEmpty {
            let next = handlers.count > 1 ? handlers.removeFirst() : handlers[0]
            return try await next(sessionId, scope, limit, cursor)
        }
        return SessionAgentsPage(
            sessionId: sessionId,
            scope: scope,
            revision: "rev-default",
            observation: .observed,
            counts: SessionAgentCounts()
        )
    }
}

final class PmWorkTasksTests: XCTestCase {
    private func fixtureRoot() throws -> [String: Any] {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 {
            url.deleteLastPathComponent()
        }
        let fixtureURL = url.appendingPathComponent("design/fixtures/pm-work-tasks/responses.json")
        let data = try Data(contentsOf: fixtureURL)
        return try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])
    }

    private func fixtureData(_ object: Any?) throws -> Data {
        try JSONSerialization.data(withJSONObject: try XCTUnwrap(object))
    }

    func testSharedFixtureListDetailsAndEventDecode() throws {
        let root = try fixtureRoot()

        let list = try JSONDecoder().decode(PmWorkTasksView.self, from: try fixtureData(root["list"]))
        XCTAssertEqual(list.schema, PmWorkTasksContract.schema)
        XCTAssertEqual(list.sessionId, "session-pm")
        XCTAssertEqual(list.projectId, "project-1")
        XCTAssertEqual(list.revision, "0123456789abcdef")
        XCTAssertEqual(list.pm?.answerCount, 0)
        XCTAssertEqual(list.pm?.children?.running, 1)
        XCTAssertEqual(list.pm?.children?.done, 1)
        XCTAssertEqual(list.pm?.team?.state, .running)
        XCTAssertEqual(list.pm?.team?.limitTokens, 1_000_000)
        XCTAssertEqual(list.pm?.team?.usageComplete, false)
        XCTAssertEqual(list.pm?.unobserved, [])
        XCTAssertEqual(list.tasks.count, 6)
        XCTAssertEqual(list.tasks.first?.id, "slice-poster")
        XCTAssertEqual(list.tasks.first?.status, .needsReview)
        XCTAssertEqual(list.tasks.first?.completion, .humanChoice)
        XCTAssertEqual(list.tasks.first?.children?.total, 0)
        XCTAssertEqual(list.tasks.first?.request?.id, "wreq-poster")
        XCTAssertEqual(list.tasks.last?.waitingFor.map(\.ref), ["poster", "copy"])

        let details = try XCTUnwrap(root["details"] as? [String: Any])
        for key in [
            "approvalDone",
            "approvalOpen",
            "choiceDone",
            "choiceOpen",
            "questionOpen",
            "retriedDone",
            "sendCheckDone",
            "sendCheckOpen",
            "sendDone",
            "sendOpen",
        ] {
            let detail = try JSONDecoder().decode(PmWorkTaskDetail.self, from: try fixtureData(details[key]))
            XCTAssertTrue(detail.hasAttemptsField, key)
            XCTAssertFalse(detail.task.id.isEmpty, key)
        }

        let questionDetail = try JSONDecoder().decode(PmWorkTaskDetail.self, from: try fixtureData(details["questionOpen"]))
        XCTAssertEqual(questionDetail.task.team?.state, .running)
        XCTAssertEqual(questionDetail.childItems.count, 8)
        XCTAssertEqual(questionDetail.childItems.first(where: { $0.id == "mate-price" })?.totalTokens, 17_959)
        XCTAssertEqual(questionDetail.childItems.first(where: { $0.id == "mate-visit" })?.waitingLabelKo, "승인 대기")
        XCTAssertEqual(questionDetail.childItems.first(where: { $0.id == "mate-photo" })?.waitingLabelKo, "한도 대기")
        XCTAssertEqual(questionDetail.childItems.first(where: { $0.id == "mate-forum" })?.statusLabelKo, "확인할 수 없음")

        let retried = try JSONDecoder().decode(PmWorkTaskDetail.self, from: try fixtureData(details["retriedDone"]))
        XCTAssertEqual(retried.attempts.count, 2)
        XCTAssertEqual(retried.attempts[0].sessionId, "session-copy-1")
        XCTAssertNil(retried.attempts[1].sessionId)
        XCTAssertEqual(retried.attempts[1].status, .failed)
        XCTAssertFalse(retried.task.isUnfinished)

        let eventData = try fixtureData(root["event"])
        let events = DeskRealtimeFrameParser.parseWorkTasksEvents(from: eventData)
        XCTAssertEqual(events.count, 1)
        XCTAssertEqual(events[0].sessionId, "session-pm")
        XCTAssertEqual(events[0].projectId, "project-1")
        XCTAssertEqual(events[0].revision, "0123456789abcdef")

        let invalidEvent = Data(#"{"type":"work_tasks","action":"deleted","projectId":"p","sessionId":"s","revision":"r","at":"2026-12-23T05:00:00Z"}"#.utf8)
        XCTAssertTrue(DeskRealtimeFrameParser.parseWorkTasksEvents(from: invalidEvent).isEmpty)

        XCTAssertEqual(
            PmWorkTaskTextSanitizer.sanitize("file:///Users/alice/결재 완료/Private/Plan.pdf"),
            "[경로 숨김]"
        )
        XCTAssertEqual(
            PmWorkTaskTextSanitizer.sanitize(#"C:\Users\Alice\Acme Corp (KR)\Business Plan"#),
            "[경로 숨김]"
        )
        XCTAssertEqual(
            PmWorkTaskTextSanitizer.sanitize("C:/Users/Alice/Acme.Co Ltd/Private/Plan.pdf"),
            "[경로 숨김]"
        )
        XCTAssertEqual(
            PmWorkTaskTextSanitizer.sanitize("~/Acme Corp (KR)/Plan.pdf"),
            "[경로 숨김]"
        )
        XCTAssertEqual(
            PmWorkTaskTextSanitizer.sanitize("/Users/alice/Acme.Co Ltd/Private/Plan.pdf 확인해 주세요"),
            "[경로 숨김] 확인해 주세요"
        )
        XCTAssertEqual(
            PmWorkTaskTextSanitizer.sanitize("/Users/alice/결재 완료/Private/Plan.pdf was reviewed by team"),
            "[경로 숨김] was reviewed by team"
        )
        XCTAssertEqual(
            PmWorkTaskTextSanitizer.sanitize("/data/user/0/Acme Corp (KR)/Business Plan"),
            "[경로 숨김]"
        )
        XCTAssertEqual(
            PmWorkTaskTextSanitizer.sanitize("/Users/alice/Plan.pdf 확인 후 1/2 진행"),
            "[경로 숨김] 확인 후 1/2 진행"
        )
        XCTAssertEqual(
            PmWorkTaskTextSanitizer.sanitize("key=sk-abcdefghijkl123456 user=alice@example.com"),
            "key=[비밀 숨김] user=[계정 숨김]"
        )

        let runningOverBudget = PmWorkTaskTeamSummary(state: .running, stopReason: nil, usedTokens: 1_200_000, limitTokens: 1_000_000, usageComplete: true)
        XCTAssertFalse(runningOverBudget.isLimitStopped)
        let userStopped = PmWorkTaskTeamSummary(state: .stopped, stopReason: .user, usedTokens: 1_200_000, limitTokens: 1_000_000, usageComplete: true)
        XCTAssertFalse(userStopped.isLimitStopped)
        let budgetStopped = PmWorkTaskTeamSummary(state: .stopped, stopReason: .budget, usedTokens: 1_000_000, limitTokens: 1_000_000, usageComplete: true)
        XCTAssertTrue(budgetStopped.isLimitStopped)
        let timeoutStopped = PmWorkTaskTeamSummary(state: .stopped, stopReason: .timeout, usedTokens: 500_000, limitTokens: 1_000_000, usageComplete: false)
        XCTAssertTrue(timeoutStopped.isLimitStopped)

        let unconfirmedChildren = PmWorkTaskChildrenCounts(done: 1, unconfirmed: 2)
        XCTAssertEqual(unconfirmedChildren.summaryLabelKo, "완료 1 · 확인할 수 없음 2")
        let finishedTeam = PmWorkTaskTeamSummary(state: .finished, usedTokens: 100, limitTokens: 1_000_000, usageComplete: true)
        XCTAssertEqual(finishedTeam.effectiveStateLabelKo(children: unconfirmedChildren), "확인할 수 없음")
        XCTAssertEqual(finishedTeam.effectiveStateTone(children: unconfirmedChildren), .needs)
        XCTAssertEqual(finishedTeam.effectiveStateLabelKo(children: PmWorkTaskChildrenCounts(done: 1)), "팀 완료")
        let pmStoppedZero = PmWorkTaskPmSummary(answerCount: 0, team: budgetStopped)
        XCTAssertTrue(pmStoppedZero.hasTeamInfo)
        XCTAssertEqual(pmStoppedZero.emptyTasksSummaryKo, "개별 작업 목록 없이 PM 팀이 멈춰 있어요.")
        let pmRunningZero = PmWorkTaskPmSummary(answerCount: 0, team: runningOverBudget)
        XCTAssertEqual(pmRunningZero.emptyTasksSummaryKo, "개별 작업 목록 없이 PM 팀이 동작하고 있어요.")
        let pmUnconfirmedFinish = PmWorkTaskPmSummary(answerCount: 0, children: unconfirmedChildren, team: finishedTeam)
        XCTAssertEqual(pmUnconfirmedFinish.emptyTasksSummaryKo, "개별 작업 목록 없이 PM 팀 상태를 확인할 수 없어요.")

        let endedChild = PmWorkTaskChildItem(id: "c1", title: "worker", status: "in_progress", unconfirmed: false)
        XCTAssertEqual(endedChild.effectiveStatusLabelKo(parentTeamActive: false), "확인할 수 없음")
        XCTAssertEqual(endedChild.effectiveStatusLabelKo(parentTeamActive: true), "진행 중")

        XCTAssertEqual(PmWorkTaskUnblockTarget.projectPermission.buttonLabelKo, "프로젝트 권한 설정")
        XCTAssertEqual(PmWorkTaskUnblockTarget.permissionLimits.buttonLabelKo, "권한 상한 설정")
        XCTAssertEqual(PmWorkTaskUnblockTarget.inbox.buttonLabelKo, "확인 탭 열기")
        XCTAssertNil(PmWorkTaskUnblockTarget.unknown("future_target").buttonLabelKo)

        let runningSub = SessionObservedSubagent(
            id: "sub-1",
            turnId: "t1",
            childThreadId: "child-1",
            status: .running,
            model: "claude-sonnet-4-6",
            description: "조사",
            controllable: true,
            controlId: "ctrl-1"
        )
        XCTAssertTrue(runningSub.isActivelyRunning(parentTurnActive: true))
        XCTAssertFalse(runningSub.isActivelyRunning(parentTurnActive: false))
        XCTAssertTrue(runningSub.isEffectivelyUnconfirmed(parentTurnActive: false))
        XCTAssertEqual(runningSub.effectiveStatusLabelKo(parentTurnActive: false), "확인할 수 없음")
        let partialUpdate = SessionObservedSubagent(
            id: "sub-1",
            turnId: "t1",
            childThreadId: "child-1",
            status: .completed,
            summary: "완료 요약"
        )
        let mergedSub = partialUpdate.mergingRealtimeUpdate(from: runningSub)
        XCTAssertEqual(mergedSub.model, "claude-sonnet-4-6")
        XCTAssertEqual(mergedSub.description, "조사")
        XCTAssertEqual(mergedSub.summary, "완료 요약")
        let endedTurnState = ProjectSessionState(
            sessionId: "s1",
            session: ProjectSessionSummary(id: "s1", projectId: "p1", title: "PM", status: "idle"),
            observedSubagents: [runningSub],
            isRealtimeConnected: true
        )
        XCTAssertFalse(endedTurnState.canStopSubagent(runningSub, sessionScope: .standard, parentTurnActive: false))
        XCTAssertTrue(endedTurnState.canStopSubagent(runningSub, sessionScope: .standard, parentTurnActive: true))

        let noResultTask = PmWorkTask(
            id: "slice-nr",
            ref: "nr",
            batchId: "b1",
            title: "결과 없음",
            status: .needsReview,
            reason: "no_result",
            completion: .humanApproval,
            canResume: true
        )
        let regularReviewTask = PmWorkTask(
            id: "slice-rev",
            ref: "rev",
            batchId: "b1",
            title: "일반 확인",
            status: .needsReview,
            reason: "result",
            completion: .humanApproval,
            canResume: false
        )
        let failedTask = PmWorkTask(
            id: "slice-fail",
            ref: "fail",
            batchId: "b1",
            title: "실패",
            status: .failed,
            reason: "turn_failed",
            completion: .checks,
            canResume: false
        )
        let doneTask = PmWorkTask(
            id: "slice-done",
            ref: "done",
            batchId: "b1",
            title: "완료",
            status: .done,
            completion: .checks,
            runId: "run-1"
        )
        let sliceNr = SwarmPlanSlice(ref: "nr", sliceId: "slice-nr", task: "t", ownedPaths: [], acceptanceCommand: "", provider: "claude", model: "sonnet", effort: nil, composition: nil, state: "submitted", status: "unknown", retryable: true)
        let sliceRev = SwarmPlanSlice(ref: "rev", sliceId: "slice-rev", task: "t", ownedPaths: [], acceptanceCommand: "", provider: "claude", model: "sonnet", effort: nil, composition: nil, state: "submitted", status: "unknown", retryable: true)
        let sliceFail = SwarmPlanSlice(ref: "fail", sliceId: "slice-fail", task: "t", ownedPaths: [], acceptanceCommand: "", provider: "claude", model: "sonnet", effort: nil, composition: nil, state: "submitted", status: "failed", retryable: true)
        let sliceDone = SwarmPlanSlice(ref: "done", sliceId: "slice-done", task: "t", ownedPaths: [], acceptanceCommand: "", provider: "claude", model: "sonnet", effort: nil, composition: nil, state: "submitted", status: "failed", retryable: true)
        let sliceUnknown = SwarmPlanSlice(ref: "unk", sliceId: "slice-unk", task: "t", ownedPaths: [], acceptanceCommand: "", provider: "claude", model: "sonnet", effort: nil, composition: nil, state: "unknown", status: "unknown", retryable: true)
        let bridgeBatch = SwarmPlanBatch(batchId: "b1", planSha: "sha1", state: "partial_failure", baseOid: "abc", slices: [sliceNr, sliceRev, sliceFail, sliceDone, sliceUnknown])
        let shared = [noResultTask, regularReviewTask, failedTask, doneTask]
        XCTAssertTrue(SwarmPlanWorkTaskBridge.isSliceRetryAllowed(slice: sliceNr, matchedTask: noResultTask, hasWorkTaskResume: true))
        XCTAssertFalse(SwarmPlanWorkTaskBridge.isSliceRetryAllowed(slice: sliceNr, matchedTask: noResultTask, hasWorkTaskResume: false))
        XCTAssertFalse(SwarmPlanWorkTaskBridge.isSliceRetryAllowed(slice: sliceRev, matchedTask: regularReviewTask, hasWorkTaskResume: true))
        XCTAssertFalse(SwarmPlanWorkTaskBridge.isSliceRetryAllowed(slice: sliceDone, matchedTask: doneTask, hasWorkTaskResume: true))
        XCTAssertEqual(
            PmWorkTaskTextSanitizer.sanitize(#"파일 "/Users/alice/계약 기밀자료.pdf" 확인"#),
            #"파일 "[경로 숨김]" 확인"#
        )
        XCTAssertEqual(
            PmWorkTaskTextSanitizer.sanitize(#"파일 "/Users/alice/May Payroll Report.pdf" 확인"#),
            #"파일 "[경로 숨김]" 확인"#
        )
        XCTAssertEqual(
            PmWorkTaskTextSanitizer.sanitize("/Users/alice/고객 확인 자료/급여.xlsx 확인"),
            "[경로 숨김] 확인"
        )
        XCTAssertEqual(
            PmWorkTaskTextSanitizer.sanitize(#""/Users/alice/인사 평가 최종본""#),
            #""[경로 숨김]""#
        )
        XCTAssertEqual(
            PmWorkTaskTextSanitizer.sanitize("/Users/alice/기획 결과.pdf를 확인해 주세요"),
            "[경로 숨김]를 확인해 주세요"
        )
        XCTAssertEqual(
            PmWorkTaskTextSanitizer.sanitize("/Users/alice/Plan.pdf 작업 성공/실패 확인"),
            "[경로 숨김] 작업 성공/실패 확인"
        )
        XCTAssertEqual(
            PmWorkTaskTextSanitizer.sanitize("See /Users/alice/report.pdf and a/b test"),
            "See [경로 숨김] and a/b test"
        )
        XCTAssertEqual(
            PmWorkTaskTextSanitizer.sanitize("file:///Users/alice/Plan.pdf to dev/null"),
            "[경로 숨김] to dev/null"
        )
        XCTAssertEqual(
            PmWorkTaskTextSanitizer.sanitize("/Users/alice/Acme.Co 고객/급여.xlsx 확인"),
            "[경로 숨김] 확인"
        )
        XCTAssertEqual(
            PmWorkTaskTextSanitizer.sanitize("/Users/alice/Acme.Co 고객/최종 급여.xlsx 확인"),
            "[경로 숨김] 확인"
        )
        XCTAssertEqual(
            PmWorkTaskTextSanitizer.sanitize(#""/Users/alice/Report.pdf 최종 급여.xlsx""#),
            #""[경로 숨김]""#
        )
        XCTAssertEqual(
            PmWorkTaskTextSanitizer.sanitize(#""/Users/alice/Report.pdf 최종 급여.xlsx" 확인"#),
            #""[경로 숨김]" 확인"#
        )
        XCTAssertEqual(
            PmWorkTaskTextSanitizer.sanitize("/Users/alice/Plan.pdf 결과 성공/실패 확인"),
            "[경로 숨김] 결과 성공/실패 확인"
        )
        XCTAssertEqual(
            PmWorkTaskTextSanitizer.sanitize("/Users/alice/Plan.pdf 처리 상태 성공/실패/대기 확인"),
            "[경로 숨김] 처리 상태 성공/실패/대기 확인"
        )
        let refFailedEvidence = PmWorkTaskSkillEvidence(
            schema: 1,
            status: .delivered,
            attempt: 1,
            provider: "claude",
            skills: [
                PmWorkTaskSkillEvidenceEntry(
                    skillId: "alpha",
                    status: .delivered,
                    bodyStatus: .delivered,
                    referenceStatus: .failed
                )
            ]
        )
        XCTAssertTrue(refFailedEvidence.isContradictory)

        let startUnknownTask = PmWorkTask(
            id: "slice-su",
            ref: "su",
            batchId: "b1",
            title: "시작 미확인",
            status: .needsReview,
            reason: "start_unknown",
            completion: .checks,
            canResume: false
        )
        let mcpUnsupportedTask = PmWorkTask(
            id: "slice-mcp",
            ref: "mcp",
            batchId: "b1",
            title: "제출 불가",
            status: .needsReview,
            reason: "provider_mcp_unsupported",
            completion: .humanApproval,
            canResume: false
        )
        let sliceSu = SwarmPlanSlice(ref: "su", sliceId: "slice-su", task: "t", ownedPaths: [], acceptanceCommand: "", provider: "claude", model: "sonnet", effort: nil, composition: nil, state: "submitted", status: "unknown", retryable: false)
        XCTAssertTrue(SwarmPlanWorkTaskBridge.isEffectiveUnknownSlice(slice: sliceSu, matchedTask: startUnknownTask))
        XCTAssertEqual(startUnknownTask.resultBucket(), .missing)
        XCTAssertEqual(startUnknownTask.resolveEvidence().outcomeLabelKo, "관측 불가")
        XCTAssertEqual(mcpUnsupportedTask.resultBucket(), .missing)

        let emptyObjBatch = SwarmPlanBatch(
            batchId: "b-empty-obj",
            planSha: "sha-e",
            state: "proposed",
            baseOid: "abc",
            slices: [
                SwarmPlanSlice(ref: "s1", sliceId: "id1", task: " {} ", ownedPaths: [], acceptanceCommand: "", provider: "claude", model: "sonnet", effort: nil, composition: nil, state: "scoped", status: "proposed", retryable: false)
            ]
        )
        XCTAssertFalse(emptyObjBatch.hasApprovablePlan)
        let mixedEmptyBatch = SwarmPlanBatch(
            batchId: "b-mixed-empty",
            planSha: "sha-m",
            state: "proposed",
            baseOid: "abc",
            slices: [
                SwarmPlanSlice(ref: "s1", sliceId: "id1", task: "정상 작업", ownedPaths: [], acceptanceCommand: "", provider: "claude", model: "sonnet", effort: nil, composition: nil, state: "scoped", status: "proposed", retryable: false),
                SwarmPlanSlice(ref: "s2", sliceId: "id2", task: " {} ", ownedPaths: [], acceptanceCommand: "", provider: "claude", model: "sonnet", effort: nil, composition: nil, state: "scoped", status: "proposed", retryable: false)
            ]
        )
        XCTAssertFalse(mixedEmptyBatch.hasApprovablePlan)
        let mixedBlankBatch = SwarmPlanBatch(
            batchId: "b-mixed-blank",
            planSha: "sha-mb",
            state: "proposed",
            baseOid: "abc",
            slices: [
                SwarmPlanSlice(ref: "s1", sliceId: "id1", task: "정상 작업", ownedPaths: [], acceptanceCommand: "", provider: "claude", model: "sonnet", effort: nil, composition: nil, state: "scoped", status: "proposed", retryable: false),
                SwarmPlanSlice(ref: "s2", sliceId: "id2", task: "   ", ownedPaths: [], acceptanceCommand: "", provider: "claude", model: "sonnet", effort: nil, composition: nil, state: "scoped", status: "proposed", retryable: false)
            ]
        )
        XCTAssertFalse(mixedBlankBatch.hasApprovablePlan)
        XCTAssertFalse(
            SwarmPlanEditSheet.canSaveEdits(
                slices: [SwarmPlanSliceEdit(ref: "s1", task: " {} ", ownedPaths: [], acceptanceCommand: "", provider: "claude", model: "sonnet", effort: .keep, composition: .keep, completion: "human_approval")],
                canMutate: true,
                isSaving: false
            )
        )
        XCTAssertFalse(
            SwarmPlanEditSheet.canSaveEdits(
                slices: [SwarmPlanSliceEdit(ref: "s1", task: "정상 작업", ownedPaths: [], acceptanceCommand: "", provider: "claude", model: "sonnet", effort: .keep, composition: .keep, completion: "human_approval")],
                canMutate: false,
                isSaving: false
            )
        )
        let unstartableBatch = SwarmPlanBatch(
            batchId: "b-unstart",
            planSha: "sha-u",
            state: "proposed",
            baseOid: "abc",
            slices: [
                SwarmPlanSlice(
                    ref: "s1",
                    sliceId: "id1",
                    task: "유효한 작업",
                    ownedPaths: [],
                    acceptanceCommand: "",
                    provider: "claude",
                    model: "sonnet",
                    effort: nil,
                    composition: nil,
                    state: "scoped",
                    status: "proposed",
                    retryable: false,
                    startable: false,
                    blocked: SwarmPlanSliceBlocked(code: "worker_permission", message: "권한이 부족해요.")
                )
            ]
        )
        XCTAssertTrue(unstartableBatch.hasUnstartableSlice)
        XCTAssertTrue(SwarmPlanSection.isActionDisabled(canMutate: true, inFlightBatchId: nil, isPlanLoading: true))
        XCTAssertTrue(SwarmPlanSection.isActionDisabled(canMutate: true, inFlightBatchId: nil, hasPlanLoadError: true))

        let skillEvidenceJSON = Data(
            #"{"schema":1,"status":"delivered","attempt":2,"provider":"claude","skillTransport":"host","promptDispatched":true,"catalogAttached":true,"workerReadConfirmed":false,"workerReadStatus":"unobservable","counts":{"bodyDeliveredAllowedCount":1},"skills":[{"skillId":"alpha-skill","status":"delivered","bodyStatus":"delivered","source":"local_project","version":"1.0.0","approvalVersion":1,"bodyBytes":42,"deliveryChannel":"mcp"}]}"#.utf8
        )
        let decodedEvidence = try JSONDecoder().decode(PmWorkTaskSkillEvidence.self, from: skillEvidenceJSON)
        XCTAssertEqual(decodedEvidence.status, .delivered)
        XCTAssertEqual(decodedEvidence.skills.first?.skillId, "alpha-skill")
        XCTAssertEqual(PmWorkTaskSkillEvidence.sourceLabelKo("local_project"), "프로젝트")
        XCTAssertNil(
            PmWorkTaskSkillEvidence.scoped(
                decodedEvidence,
                expectedAttempt: 1,
                expectedSessionId: "s-work",
                completion: .humanApproval,
                scopeMatches: true,
                connectionStale: false
            )
        )
        XCTAssertNotNil(
            PmWorkTaskSkillEvidence.scoped(
                decodedEvidence,
                expectedAttempt: 2,
                expectedSessionId: "s-work",
                completion: .humanApproval,
                scopeMatches: true,
                connectionStale: false
            )
        )
        XCTAssertThrowsError(
            try JSONDecoder().decode(PmWorkTaskSkillEvidence.self, from: Data(#"{"schema":99,"status":"delivered"}"#.utf8))
        )
        XCTAssertThrowsError(
            try JSONDecoder().decode(PmWorkTaskSkillEvidence.self, from: Data(#"{"schema":1,"status":"delivered"}"#.utf8))
        )
        XCTAssertThrowsError(
            try JSONDecoder().decode(PmWorkTaskSkillEvidence.self, from: Data(#"{"schema":1,"status":"delivered","attempt":0,"provider":"claude"}"#.utf8))
        )
        let contradictoryEvidence = try JSONDecoder().decode(
            PmWorkTaskSkillEvidence.self,
            from: Data(#"{"schema":1,"status":"delivered","attempt":1,"provider":"claude","skills":[{"skillId":"alpha-skill","status":"delivered","missing":true}]}"#.utf8)
        )
        XCTAssertTrue(contradictoryEvidence.isContradictory)
        XCTAssertNil(
            PmWorkTaskSkillEvidence.scoped(
                contradictoryEvidence,
                expectedAttempt: 1,
                expectedSessionId: "s-work",
                completion: .humanApproval,
                scopeMatches: true,
                connectionStale: false
            )
        )
        XCTAssertEqual(SwarmPlanWorkTaskBridge.effectiveKnownFailedRetryRefs(batch: bridgeBatch, sharedTasks: shared), ["fail"])
        XCTAssertEqual(SwarmPlanWorkTaskBridge.effectiveUnknownCount(batch: bridgeBatch, sharedTasks: shared), 1)
        XCTAssertEqual(
            SwarmPlanWorkTaskBridge.unknownSliceHintKo(canRetry: true),
            "상태를 확인하지 못했습니다. 중복 실행 위험을 확인한 뒤 개별 재시도해 주세요."
        )
        XCTAssertEqual(
            SwarmPlanWorkTaskBridge.unknownSliceHintKo(canRetry: false),
            "상태를 확인하지 못해 자동 재시도를 잠갔습니다."
        )
        XCTAssertFalse(SwarmPlanViewModel.canMutate(scope: .standard, estopActive: false, hostMode: .normal, isOffline: false, isArchived: true))

        let generalAgentsEvent = Data(#"{"type":"session_agents","action":"updated","projectId":null,"sessionId":"s-gen","revision":"rev-2","at":"2027-01-02T05:00:00Z"}"#.utf8)
        let parsedAgentsEvents = DeskRealtimeFrameParser.parseSessionAgentsEvents(from: generalAgentsEvent)
        XCTAssertTrue(parsedAgentsEvents.count == 1 && parsedAgentsEvents[0].projectId == nil && parsedAgentsEvents[0].sessionId == "s-gen" && parsedAgentsEvents[0].revision == "rev-2")
        XCTAssertTrue(DeskRealtimeFrameParser.parseSessionAgentsEvents(from: Data(#"{"type":"session_agents","action":"deleted","sessionId":"s-gen","revision":"rev-2","at":"2027-01-02T05:00:00Z"}"#.utf8)).isEmpty)

        let agentsPageData = Data("""
        {
          "schema": "desk-session-agents/1",
          "sessionId": "s-pm",
          "projectId": "p-1",
          "scope": "active",
          "revision": "0123456789abcdef",
          "observation": "unobservable",
          "unobserved": ["children"],
          "counts": null,
          "taskCounts": { "running": 1, "waiting": 0, "blocked": 0, "done": 1, "failed": 0, "cancelled": 0, "unconfirmed": 0, "active": 1, "past": 1, "total": 2 },
          "items": [
            {
              "key": "task:s-pm:slice-1:1",
              "parentKey": null,
              "kind": "task",
              "status": "running",
              "title": "자료 정리",
              "role": null,
              "provider": "claude",
              "model": "claude-sonnet",
              "reason": "slot",
              "detail": null,
              "attempt": 1,
              "startedAt": "2027-01-02T05:00:00Z",
              "endedAt": null,
              "unobserved": ["children"],
              "target": { "type": "task", "sessionId": "s-pm", "taskId": "slice-1" }
            },
            {
              "key": "thread:s-pm:child-1",
              "parentKey": "task:s-pm:slice-1:1",
              "kind": "teammate",
              "status": "unconfirmed",
              "title": "",
              "role": "검수자",
              "provider": "codex",
              "model": null,
              "reason": null,
              "detail": null,
              "attempt": null,
              "startedAt": "2027-01-02T14:00:00+09:00",
              "endedAt": "2027-01-02T14:35:00+09:00",
              "unobserved": [],
              "target": { "type": "run", "runId": "run-123" }
            },
            {
              "key": "task:s-pm:raw-secret-key:2",
              "parentKey": "task:s-pm:missing-parent:1",
              "kind": "task",
              "status": "done",
              "title": "   ",
              "role": null,
              "provider": "claude",
              "target": { "type": "teammate", "sessionId": "s-pm", "threadId": "", "itemId": "" }
            }
          ],
          "nextCursor": "cursor-2"
        }
        """.utf8)
        let agentsPage = try JSONDecoder().decode(SessionAgentsPage.self, from: agentsPageData)
        XCTAssertTrue(agentsPage.isCountUnobservable && agentsPage.counts == nil)
        XCTAssertEqual(agentsPage.scopeCountBadge(for: .active, loadedItemsCount: 50), "50+")
        let observedPaginated = SessionAgentsPage(
            sessionId: "s-pm",
            scope: .past,
            revision: "rev-obs",
            observation: .observed,
            counts: SessionAgentCounts(done: 52, past: 52, total: 52),
            items: agentsPage.items,
            nextCursor: "cursor-2"
        )
        XCTAssertEqual(observedPaginated.scopeCountBadge(for: .past, loadedItemsCount: 50), "52")
        XCTAssertEqual(agentsPage.items.map { $0.target?.isNavigable == true }, [true, false, false])
        XCTAssertTrue(agentsPage.items[1].title == "검수자" && !agentsPage.items[1].title.contains("thread:"))
        XCTAssertTrue(!agentsPage.items[2].title.isEmpty && !agentsPage.items[2].title.contains("raw-secret-key"))
        XCTAssertFalse(agentsPage.items[2].parentLabelKo(parentTitle: nil)?.contains("missing-parent") ?? true)

        let utcDate = try XCTUnwrap(SessionAgentTimeFormatter.parseRFC3339("2027-01-02T05:00:00Z"))
        let kstDate = try XCTUnwrap(SessionAgentTimeFormatter.parseRFC3339("2027-01-02T14:00:00+09:00"))
        let fracDate = try XCTUnwrap(SessionAgentTimeFormatter.parseRFC3339("2027-01-02T05:00:00.000000Z"))
        XCTAssertEqual(utcDate.timeIntervalSince1970, kstDate.timeIntervalSince1970, accuracy: 0.001)
        XCTAssertEqual(utcDate.timeIntervalSince1970, fracDate.timeIntervalSince1970, accuracy: 0.001)
        let seoulTz = try XCTUnwrap(TimeZone(secondsFromGMT: 9 * 3600))
        XCTAssertEqual(
            SessionAgentTimeFormatter.formatTimeRange(
                startedAt: "2027-01-02T14:00:00+09:00",
                endedAt: "2027-01-02T14:35:00+09:00",
                timeZone: seoulTz
            ),
            "시작 01/02 14:00 · 종료 14:35"
        )

        let multiTurnSubagents = [
            SessionObservedSubagent(id: "item-turn-1", turnId: "t1", childThreadId: "child-shared", status: .completed),
            SessionObservedSubagent(id: "item-turn-2", turnId: "t2", childThreadId: "child-shared", status: .completed)
        ]
        XCTAssertEqual(
            SessionAgentTargetResolver.resolveTeammateSubagentId(
                targetItemId: "item-turn-1",
                targetThreadId: "child-shared",
                in: multiTurnSubagents
            ),
            "item-turn-1"
        )
        XCTAssertEqual(
            SessionAgentTargetResolver.resolveTeammateSubagentId(
                targetItemId: "missing-item",
                targetThreadId: "child-shared",
                in: multiTurnSubagents
            ),
            "item-turn-2"
        )

        let handoffDetailJSON = Data("""
        {
          "session": {
            "id": "s-handoff",
            "projectId": "p-1",
            "title": "인계 테스트",
            "status": "idle",
            "provider": "grok",
            "model": "grok-4",
            "contextHandoff": {
              "seqIndex": 3,
              "sources": [
                { "provider": "claude", "model": "claude-opus", "accountId": "acct-raw-secret-1", "switchedAt": "2027-01-02T04:00:00Z" },
                { "provider": "codex", "model": "gpt-5.4", "accountId": "acct-raw-secret-2", "accountDisplayName": "업무", "switchedAt": "2027-01-02T04:10:00Z" },
                { "provider": "agy", "model": "gemini-3", "accountId": "acct-raw-secret-3", "accountDisplayName": "acct-raw-secret-3", "switchedAt": "2027-01-02T04:20:00Z" }
              ],
              "target": { "provider": "grok", "model": "grok-4", "switchedAt": "2027-01-02T04:30:00Z" },
              "updatedAt": "2027-01-02T04:30:00Z"
            }
          },
          "items": [
            {
              "sessionId": "s-handoff",
              "turnId": "context-handoff:3",
              "position": 1,
              "item": {
                "id": "notice-ch-3",
                "kind": "notice",
                "status": "completed",
                "level": "info",
                "code": "context_handoff",
                "message": "컨텍스트 인계",
                "data": {
                  "seqIndex": 3,
                  "sources": [
                    { "provider": "claude", "model": "claude-opus" },
                    { "provider": "codex", "model": "gpt-5.4" },
                    { "provider": "agy", "model": "gemini-3" }
                  ],
                  "target": { "provider": "grok", "model": "grok-4" }
                }
              }
            }
          ]
        }
        """.utf8)
        let handoffDto = try JSONDecoder().decode(SessionDetailResponseDTO.self, from: handoffDetailJSON)
        let handoffDetail = DtoMapper.mapSessionDetail(handoffDto, fallbackSessionId: "s-handoff")
        let sessionHandoff = try XCTUnwrap(handoffDetail.session.contextHandoff)
        let chain = sessionHandoff.toModelHandoffChain(providers: ProviderDirectory())
        XCTAssertEqual(chain.steps.map(\.label), ["claude-opus", "gpt-5.4", "gemini-3", "grok-4"])
        XCTAssertTrue(chain.steps[0].accountBadge == nil && chain.steps[1].accountBadge != nil && chain.steps[2].accountBadge == nil)
        XCTAssertTrue(chain.steps.allSatisfy { !($0.accountBadge?.contains("acct-raw") ?? false) && !$0.label.contains("acct-raw") })
        let handoffNotice = try XCTUnwrap(handoffDetail.messages.first)
        XCTAssertTrue(handoffNotice.isNotice && handoffNotice.noticeCode == "context_handoff" && handoffNotice.contextHandoff?.allHops.count == 4)

        let omitJson = try JSONSerialization.jsonObject(with: try JSONEncoder().encode(ContextHandoffRequest(provider: "claude", model: "m1", accountPatch: .omit))) as? [String: Any]
        XCTAssertTrue(omitJson?.keys.contains("accountId") == false && omitJson?.keys.contains("serviceTier") == false)
        let explicitNullJson = try JSONSerialization.jsonObject(with: try JSONEncoder().encode(ContextHandoffRequest(provider: "claude", model: "m1", accountPatch: .explicitNull))) as? [String: Any]
        XCTAssertTrue(explicitNullJson?.keys.contains("accountId") == true && explicitNullJson?["accountId"] is NSNull)
        let accountJson = try JSONSerialization.jsonObject(with: try JSONEncoder().encode(ContextHandoffRequest(provider: "claude", model: "m1", accountPatch: .account("acc-2")))) as? [String: Any]
        XCTAssertEqual(accountJson?["accountId"] as? String, "acc-2")

        XCTAssertTrue(SessionContextHandoffPolicy.canRevertToHostDefault(multiAccountLoginAvailable: false, activeRegisteredAccountCountForTargetProvider: 2))
        XCTAssertEqual(
            SessionContextHandoffPolicy.resolveAccountPatch(
                targetRawAccountId: "host:claude",
                currentAccountId: "acc-1",
                sameProvider: true,
                multiAccountLoginAvailable: true,
                activeRegisteredAccountCountForTargetProvider: 0
            ),
            .patch(.explicitNull)
        )
        XCTAssertEqual(
            SessionContextHandoffPolicy.resolveAccountPatch(
                targetRawAccountId: "host:claude",
                currentAccountId: "acc-1",
                sameProvider: true,
                multiAccountLoginAvailable: true,
                activeRegisteredAccountCountForTargetProvider: 1
            ),
            .hostDefaultRevertUnavailable
        )

        let baseSession = ProjectSessionSummary(id: "s-1", projectId: "p-1", title: "T", status: "idle", provider: "claude", accountId: "acc-1", model: "claude-opus")
        XCTAssertTrue(SessionContextHandoffPolicy.isNoChange(targetProvider: "claude", targetModel: "claude-opus", accountPatch: .account("acc-1"), session: baseSession))
        XCTAssertFalse(SessionContextHandoffPolicy.isNoChange(targetProvider: "claude", targetModel: "claude-opus", accountPatch: .explicitNull, session: baseSession))
        XCTAssertTrue(SessionContextHandoffPolicy.evaluate(sessionsHandoffAvailable: true, isConnected: true, requiresRepair: false, scope: .standard, session: baseSession).allowed)
        let blockedMatrix: [(String, ContextHandoffEligibility)] = [
            ("cap_off", SessionContextHandoffPolicy.evaluate(sessionsHandoffAvailable: false, isConnected: true, requiresRepair: false, scope: .standard, session: baseSession)),
            ("offline", SessionContextHandoffPolicy.evaluate(sessionsHandoffAvailable: true, isConnected: false, requiresRepair: false, scope: .standard, session: baseSession)),
            ("readonly", SessionContextHandoffPolicy.evaluate(sessionsHandoffAvailable: true, isConnected: true, requiresRepair: false, scope: .readonly, session: baseSession)),
            ("pm_past", SessionContextHandoffPolicy.evaluate(sessionsHandoffAvailable: true, isConnected: true, requiresRepair: false, scope: .standard, session: baseSession, isPmPastAttemptReadOnly: true)),
            ("in_flight", SessionContextHandoffPolicy.evaluate(sessionsHandoffAvailable: true, isConnected: true, requiresRepair: false, scope: .standard, session: baseSession, isInFlight: true)),
            ("af_run", SessionContextHandoffPolicy.evaluate(sessionsHandoffAvailable: true, isConnected: true, requiresRepair: false, scope: .standard, session: ProjectSessionSummary(id: "s-af", projectId: "p-1", title: "AF", status: "idle", provider: "claude", afRun: "run-1"))),
            ("archived", SessionContextHandoffPolicy.evaluate(sessionsHandoffAvailable: true, isConnected: true, requiresRepair: false, scope: .standard, session: ProjectSessionSummary(id: "s-arc", projectId: "p-1", title: "Arc", status: "archived", provider: "claude"))),
        ] + ["queued", "starting", "running", "waiting"].map { status in
            (status, SessionContextHandoffPolicy.evaluate(sessionsHandoffAvailable: true, isConnected: true, requiresRepair: false, scope: .standard, session: ProjectSessionSummary(id: "s-1", projectId: "p-1", title: "T", status: status, provider: "claude", model: "claude-opus")))
        }
        XCTAssertTrue(blockedMatrix.allSatisfy { !$0.1.allowed })

        let sessionReducer = ProjectSessionReducer()
        var sessionState = ProjectSessionState(sessionId: "s-1", session: baseSession, composerText: "안녕")
        sessionState = sessionReducer.reduce(state: sessionState, intent: .setContextHandoffInFlight(true)).state
        let blockedSend = sessionReducer.reduce(state: sessionState, intent: .sendMessage)
        XCTAssertTrue(sessionState.isSendBusy && blockedSend.effects.isEmpty && !blockedSend.state.isSending)

        let connReducer = ConnectionReducer()
        let hostA = RemoteHostProfile(id: "h-a", label: "A", baseURL: URL(string: "http://127.0.0.1:4100")!, scope: .standard)
        let hostB = RemoteHostProfile(id: "h-b", label: "B", baseURL: URL(string: "http://127.0.0.1:4200")!, scope: .standard)
        var connState = ConnectionState(profiles: [hostA, hostB], activeProfileId: hostA.id)
        let tokenBeforeSwitch = ContextHandoffGuardToken(
            sessionId: "s-1",
            hostId: hostA.id,
            connectionGeneration: connState.connectionGeneration,
            authContextKey: "k1",
            handoffGeneration: 1
        )
        connState = connReducer.reduce(state: connState, intent: .selectProfile(hostB.id)).state
        connState = connReducer.reduce(state: connState, intent: .profileSelected(hostB.id)).state
        XCTAssertTrue(
            connState.connectionGeneration > tokenBeforeSwitch.connectionGeneration
                && !tokenBeforeSwitch.matches(
                    sessionId: "s-1",
                    hostId: connState.activeProfileId,
                    connectionGeneration: connState.connectionGeneration,
                    authContextKey: "k1",
                    handoffGeneration: 1
                )
        )
    }

    func testCapabilitiesAndLegacyServerCompatibility() throws {
        let offCaps = DtoMapper.mapPhaseBCapabilities(
            try JSONDecoder().decode(
                SnapshotResponseDTO.CapabilitiesEnvelopeDTO.self,
                from: Data(#"{"schema":1,"items":{"sessions.pm_work_tasks":{"state":"unavailable","reason":"disabled"}}}"#.utf8)
            )
        )
        XCTAssertFalse(offCaps.supportsPmWorkTasks)

        let missingCaps = PhaseBServerCapabilities.resolve(schema: 1, items: [:])
        XCTAssertFalse(missingCaps.supportsPmWorkTasks || missingCaps.supportsSessionHandoff || missingCaps.supportsSessionAgents || missingCaps.supportsMultiAccountLogin)

        let onCaps = PhaseBServerCapabilities.resolve(
            schema: 1,
            items: [
                PhaseBCapabilityContract.sessionsPmWorkTasks: .available,
                PhaseBCapabilityContract.sessionsHandoff: .available,
                PhaseBCapabilityContract.sessionsAgents: .available,
                PhaseBCapabilityContract.providersMultiAccountLogin: .available,
            ]
        )
        XCTAssertTrue(onCaps.supportsPmWorkTasks && onCaps.supportsSessionHandoff && onCaps.supportsSessionAgents && onCaps.supportsMultiAccountLogin)

        let oldDetailJSON = Data(#"{"session":{"id":"s-pm","projectId":"p-1","title":"PM","status":"idle","role":"pm"},"items":[]}"#.utf8)
        let oldDetailDto = try JSONDecoder().decode(SessionDetailResponseDTO.self, from: oldDetailJSON)
        XCTAssertNil(DtoMapper.mapSessionDetail(oldDetailDto, fallbackSessionId: "s-pm").workTasks)

        let malformedDetailJSON = Data(#"{"session":{"id":"s-pm","projectId":"p-1","title":"PM","status":"idle","role":"pm"},"items":[],"workTasks":{"schema":"future/99","sessionId":"s-pm","projectId":"p-1","revision":"r","tasks":[]}}"#.utf8)
        let malformedDetailDto = try JSONDecoder().decode(SessionDetailResponseDTO.self, from: malformedDetailJSON)
        XCTAssertNil(DtoMapper.mapSessionDetail(malformedDetailDto, fallbackSessionId: "s-pm").workTasks)

        let list = try XCTUnwrap(try fixtureRoot()["list"])
        let detailJSON = try JSONSerialization.data(withJSONObject: [
            "session": ["id": "session-pm", "projectId": "project-1", "title": "PM", "status": "idle", "role": "pm"],
            "items": [],
            "workTasks": list,
        ])
        let decodedDetail = try JSONDecoder().decode(SessionDetailResponseDTO.self, from: detailJSON)
        XCTAssertEqual(DtoMapper.mapSessionDetail(decodedDetail, fallbackSessionId: "session-pm").workTasks?.tasks.count, 6)

        let details = try XCTUnwrap(try fixtureRoot()["details"] as? [String: Any])
        var legacyTaskDetail = try XCTUnwrap(details["approvalDone"] as? [String: Any])
        legacyTaskDetail.removeValue(forKey: "attempts")
        let legacyDecoded = try JSONDecoder().decode(PmWorkTaskDetail.self, from: try fixtureData(legacyTaskDetail))
        XCTAssertFalse(legacyDecoded.hasAttemptsField)
        XCTAssertTrue(legacyDecoded.attempts.isEmpty)

        let unknownStatus = PmWorkTaskStatus(rawValue: "future_state")
        XCTAssertEqual(unknownStatus.labelKo, "확인 필요")
    }

    func testWorkTaskSessionsExcludedFromListsAndPreserveParentForReturn() throws {
        let snapshotJSON = Data("""
        {
          "projects": [{"id": "p-1", "name": "Demo", "path": "/tmp/demo"}],
          "sessions": [
            {"id": "s-pm", "projectId": "p-1", "title": "PM", "status": "idle", "role": "pm"},
            {"id": "s-work", "projectId": "p-1", "title": "포스터 시안", "purpose": "work_task", "parentSessionId": "s-pm", "status": "idle", "role": "worker"},
            {"id": "s-free-work", "projectId": null, "title": "일반 업무", "purpose": "work_task", "parentSessionId": "s-pm", "status": "idle", "role": "worker", "sessionMode": "general"},
            {"id": "s-everyday", "projectId": null, "title": "일반", "status": "idle", "role": "agent", "sessionMode": "general"}
          ]
        }
        """.utf8)
        let snapshot = try JSONDecoder().decode(SnapshotResponseDTO.self, from: snapshotJSON)
        let projects = DtoMapper.mapRegisteredProjects(snapshot)
        XCTAssertEqual(projects.first?.sessions.map(\.id), ["s-pm"])
        XCTAssertEqual(DtoMapper.mapProjectlessSessions(snapshot).map(\.id), ["s-everyday"])
        XCTAssertEqual(DtoMapper.mapEverydaySessions(snapshot).map(\.id), ["s-everyday"])

        let detailJSON = Data("""
        {
          "session": {"id": "s-work", "projectId": "p-1", "title": "포스터 시안", "purpose": "work_task", "parentSessionId": "s-pm", "status": "idle", "role": "worker"},
          "items": []
        }
        """.utf8)
        let dto = try JSONDecoder().decode(SessionDetailResponseDTO.self, from: detailJSON)
        let detail = DtoMapper.mapSessionDetail(dto, fallbackSessionId: "s-work")
        XCTAssertTrue(detail.session.isWorkTask)
        XCTAssertEqual(detail.session.parentSessionId, "s-pm")
        XCTAssertEqual(detail.session.withLinkedCardState(.working).parentSessionId, "s-pm")
        XCTAssertTrue(detail.session.withPinnedAt("2026-12-23T05:00:00Z").isWorkTask)
    }

    @MainActor
    func testExistingResponseBridgesPreserveRecipientSubjectAndBody() async throws {
        let details = try XCTUnwrap(try fixtureRoot()["details"] as? [String: Any])

        let choice = try JSONDecoder().decode(PmWorkTaskDetail.self, from: try fixtureData(details["choiceOpen"]))
        let choiceReq = try XCTUnwrap(choice.request)
        XCTAssertNil(choiceReq.toApprovalRequest(projectId: "project-1"))
        XCTAssertEqual(choiceReq.choiceAnswerResponse(optionId: "option-2"), .answer(["choice": ["option-2"]]))
        XCTAssertNil(choiceReq.choiceAnswerResponse(optionId: "option-99"))
        XCTAssertEqual(choiceReq.feedbackAnswerResponse(text: "밝게 해 주세요"), .answer(["feedback": ["밝게 해 주세요"]]))
        XCTAssertNil(choiceReq.feedbackAnswerResponse(text: "   "))

        let question = try JSONDecoder().decode(PmWorkTaskDetail.self, from: try fixtureData(details["questionOpen"]))
        let questionReq = try XCTUnwrap(question.request)
        XCTAssertNil(questionReq.toApprovalRequest(projectId: "project-1"))
        XCTAssertEqual(questionReq.questionAnswerResponse(text: "서울"), .answer(["answer": ["서울"]]))

        let sendCheck = try JSONDecoder().decode(PmWorkTaskDetail.self, from: try fixtureData(details["sendCheckOpen"]))
        let sendCheckReq = try XCTUnwrap(sendCheck.request)
        XCTAssertEqual(sendCheckReq.sendCheckAnswerResponse(sent: true), .answer(["choice": ["sent"]]))
        XCTAssertEqual(sendCheckReq.sendCheckAnswerResponse(sent: false), .answer(["choice": ["not_sent"]]))

        let approval = try JSONDecoder().decode(PmWorkTaskDetail.self, from: try fixtureData(details["approvalOpen"]))
        let approvalCard = try XCTUnwrap(approval.request?.toApprovalRequest(projectId: "project-1"))
        XCTAssertEqual(approvalCard.source, .decisionInbox)
        XCTAssertEqual(approvalCard.inboxSessionId, "session-copy")
        XCTAssertEqual(approvalCard.inboxRequestId, "wreq-copy")
        XCTAssertEqual(approvalCard.inboxKind, "approval")

        let send = try JSONDecoder().decode(PmWorkTaskDetail.self, from: try fixtureData(details["sendOpen"]))
        let sendCard = try XCTUnwrap(send.request?.toApprovalRequest(projectId: "project-1"))
        XCTAssertEqual(sendCard.inboxSessionId, "session-mail")
        XCTAssertEqual(sendCard.inboxRequestId, "wreq-mail")
        XCTAssertEqual(sendCard.sendPreview?.connectorId, "team-mail")
        XCTAssertEqual(sendCard.sendPreview?.kind, "gmail")
        XCTAssertEqual(sendCard.sendPreview?.accountLabel, "홍보 메일")
        XCTAssertEqual(sendCard.sendPreview?.recipientsOrTarget, ["press@example.com", "partner@example.com"])
        XCTAssertEqual(sendCard.sendPreview?.subject, "신청 안내")
        XCTAssertEqual(sendCard.sendPreview?.bodyPreview, "내일 10시에 신청을 엽니다.")
        XCTAssertEqual(sendCard.sendPreview?.threadId, "thread-1")
        XCTAssertFalse(sendCard.requiresBiometric)

        let missingSessionSend = PmWorkTaskRequestDetail(
            id: "wreq-mail",
            type: .send,
            sessionId: nil,
            title: send.request?.title ?? "",
            options: [],
            createdAt: "2026-12-23T05:00:00Z",
            content: send.request?.content ?? .unknown
        )
        XCTAssertNil(missingSessionSend.toApprovalRequest(projectId: "project-1"))

        let doneMissingTask = PmWorkTask(
            id: "task-missing",
            ref: "copy",
            batchId: "b-1",
            title: "승인 작업",
            status: .done,
            completion: .humanApproval,
            attempt: 1,
            sessionId: "s-copy"
        )
        let runningSameTask = PmWorkTask(
            id: "task-missing",
            ref: "copy",
            batchId: "b-1",
            title: "승인 작업",
            status: .running,
            completion: .humanApproval,
            attempt: 1,
            sessionId: "s-copy"
        )
        XCTAssertNotEqual(runningSameTask.scopeKey, doneMissingTask.scopeKey)

        let listMissing = PmWorkTasksView(
            sessionId: "s-pm",
            projectId: "p-1",
            revision: "rev-1",
            pm: PmWorkTaskPmSummary(
                answerCount: 1,
                team: PmWorkTaskTeamSummary(state: .stopped, stopReason: .budget, usedTokens: 1_000_000, limitTokens: 1_000_000, usageComplete: true)
            ),
            tasks: [doneMissingTask]
        )
        let detailNullResult = PmWorkTaskDetail(task: doneMissingTask, request: nil, result: nil)
        let repo = StubPmWorkTasksRepo(
            views: [listMissing],
            detailsByTaskId: ["task-missing": .success(detailNullResult)]
        )
        let vm = PmWorkTasksViewModel(seenStore: PmWorkTasksAnswerSeenStore())
        vm.seedInitialSnapshot(
            listMissing,
            hostId: "h1",
            authContextKey: "auth1",
            expectedProjectId: "p-1",
            pmSessionId: "s-pm",
            currentSessionId: "s-pm",
            isWorkTaskSession: false
        )
        XCTAssertEqual(vm.taskResultVerification(for: doneMissingTask), .pending)
        XCTAssertFalse(vm.resultsSummary.allComplete)

        await vm.load(
            hostId: "h1",
            authContextKey: "auth1",
            expectedProjectId: "p-1",
            pmSessionId: "s-pm",
            currentSessionId: "s-pm",
            isWorkTaskSession: false,
            repository: repo,
            allowLoad: true
        )
        for _ in 0..<20 where vm.taskResultVerification(for: doneMissingTask) == .pending {
            try await Task.sleep(for: .milliseconds(10))
        }
        XCTAssertEqual(vm.taskResultVerification(for: doneMissingTask), .missing)
        XCTAssertEqual(vm.missingCount, 1)
        XCTAssertFalse(vm.resultsSummary.allComplete)

        vm.setInspectedTaskId("task-missing")
        await vm.loadDetail(taskId: "task-missing", repository: repo)
        let detailCallsBeforeReconnect = repo.fetchDetailCalls.count
        vm.markConnectionStale()
        XCTAssertEqual(vm.taskResultVerification(for: doneMissingTask), .pending)
        await vm.handleRealtimeEvent(.resync, expectedProjectId: "p-1", repository: repo, allowLoad: true)
        XCTAssertGreaterThan(repo.fetchDetailCalls.count, detailCallsBeforeReconnect)

        let detailFailRepo = StubPmWorkTasksRepo(
            views: [listMissing],
            detailsByTaskId: ["task-missing": .failure(DomainError.serverRefused(code: "internal", message: "boom"))]
        )
        await vm.load(
            hostId: "h1",
            authContextKey: "auth1",
            expectedProjectId: "p-1",
            pmSessionId: "s-pm",
            currentSessionId: "s-pm",
            isWorkTaskSession: false,
            repository: detailFailRepo,
            allowLoad: true,
            forceReloadDetail: true
        )
        for _ in 0..<20 where vm.taskResultVerification(for: doneMissingTask) == .pending {
            try await Task.sleep(for: .milliseconds(10))
        }
        XCTAssertEqual(vm.taskResultVerification(for: doneMissingTask), .failed)
        XCTAssertFalse(vm.resultsSummary.allComplete)
        XCTAssertNil(vm.taskSkillEvidence(for: doneMissingTask))

        let runningSkillEvidence = PmWorkTaskSkillEvidence(
            schema: 1,
            status: .delivered,
            attempt: 1,
            provider: "claude",
            skills: [PmWorkTaskSkillEvidenceEntry(skillId: "alpha-skill", status: .delivered, bodyStatus: .delivered)]
        )
        let runningSkillTask = PmWorkTask(
            id: "task-run-skill",
            ref: "rs",
            batchId: "b-skill",
            title: "실행 중 스킬 작업",
            status: .running,
            completion: .humanApproval,
            attempt: 1,
            sessionId: "s-run-skill",
            skillEvidence: runningSkillEvidence
        )
        let runningSkillList = PmWorkTasksView(sessionId: "s-pm-skill", projectId: "p-1", revision: "r-s1", tasks: [runningSkillTask])
        let runningSkillDetail = PmWorkTaskDetail(task: runningSkillTask, request: nil, result: nil)
        let runningSkillRepo = StubPmWorkTasksRepo(
            views: [runningSkillList],
            detailsByTaskId: ["task-run-skill": .success(runningSkillDetail)]
        )
        await vm.load(
            hostId: "h1",
            authContextKey: "auth1",
            expectedProjectId: "p-1",
            pmSessionId: "s-pm-skill",
            currentSessionId: "s-pm-skill",
            isWorkTaskSession: false,
            repository: runningSkillRepo,
            allowLoad: true
        )
        await vm.loadDetail(taskId: "task-run-skill", repository: runningSkillRepo)
        XCTAssertEqual(vm.taskSkillEvidence(for: runningSkillTask)?.status, .delivered)

        let runningSkillFailRepo = StubPmWorkTasksRepo(
            views: [runningSkillList],
            detailsByTaskId: ["task-run-skill": .failure(DomainError.serverRefused(code: "internal", message: "detail_fail"))]
        )
        await vm.loadDetail(taskId: "task-run-skill", repository: runningSkillFailRepo)
        XCTAssertNotNil(vm.detailError)
        XCTAssertNil(vm.taskSkillEvidence(for: runningSkillTask))

        await vm.load(
            hostId: "h1",
            authContextKey: "auth1",
            expectedProjectId: "p-1",
            pmSessionId: "s-pm-skill",
            currentSessionId: "s-pm-skill",
            isWorkTaskSession: false,
            repository: runningSkillFailRepo,
            allowLoad: true,
            forceReloadDetail: true
        )
        for _ in 0..<20 where !vm.skillEvidenceFailedScopeKeys.contains(runningSkillTask.scopeKey) {
            try await Task.sleep(for: .milliseconds(10))
        }
        XCTAssertTrue(vm.skillEvidenceFailedScopeKeys.contains(runningSkillTask.scopeKey))
        XCTAssertNil(vm.taskSkillEvidence(for: runningSkillTask))

        let mismatchedOwnerView = PmWorkTasksView(sessionId: "other-pm", projectId: "p-other", revision: "r-mis", tasks: [])
        let mismatchedRepo = StubPmWorkTasksRepo(views: [mismatchedOwnerView])
        await vm.load(
            hostId: "h1",
            authContextKey: "auth1",
            expectedProjectId: "p-1",
            pmSessionId: "s-pm-mis",
            currentSessionId: "s-pm-mis",
            isWorkTaskSession: false,
            repository: mismatchedRepo,
            allowLoad: true
        )
        XCTAssertTrue(vm.isMismatchedOwner)
        XCTAssertTrue(vm.hasResolvedInitialLoad)

        repo.listError = DomainError.serverRefused(code: "service_unavailable", message: "503")
        await vm.load(
            hostId: "h1",
            authContextKey: "auth1",
            expectedProjectId: "p-1",
            pmSessionId: "s-pm",
            currentSessionId: "s-pm",
            isWorkTaskSession: false,
            repository: repo,
            allowLoad: true
        )
        XCTAssertFalse(vm.isLoading)
        XCTAssertNotNil(vm.loadError)
        XCTAssertTrue(vm.canRetryLoad)
        XCTAssertEqual(vm.taskResultVerification(for: doneMissingTask), .failed)
        XCTAssertFalse(vm.resultsSummary.allComplete)
        XCTAssertNil(vm.taskSkillEvidence(for: doneMissingTask))

        let presentTask = PmWorkTask(
            id: "task-present",
            ref: "p",
            batchId: "b-2",
            title: "승인 완료",
            status: .done,
            completion: .humanApproval,
            attempt: 1,
            sessionId: "s-present"
        )
        let presentDetail = PmWorkTaskDetail(
            task: presentTask,
            result: PmWorkTaskResult(type: .result, title: "완료", content: .approval(summary: "요약", format: "markdown", content: "본문"))
        )
        let presentList = PmWorkTasksView(sessionId: "s-pm", projectId: "p-1", revision: "r-present", tasks: [presentTask])
        let presentRepo = StubPmWorkTasksRepo(views: [presentList], detailsByTaskId: ["task-present": .success(presentDetail)])
        await vm.load(
            hostId: "h1",
            authContextKey: "auth1",
            expectedProjectId: "p-1",
            pmSessionId: "s-pm",
            currentSessionId: "s-pm",
            isWorkTaskSession: false,
            repository: presentRepo,
            allowLoad: true,
            forceReloadDetail: true
        )
        await vm.loadDetail(taskId: "task-present", repository: presentRepo)
        XCTAssertTrue(vm.resultsSummary.allComplete)
        presentRepo.listError = DomainError.serverRefused(code: "service_unavailable", message: "503")
        await vm.load(
            hostId: "h1",
            authContextKey: "auth1",
            expectedProjectId: "p-1",
            pmSessionId: "s-pm",
            currentSessionId: "s-pm",
            isWorkTaskSession: false,
            repository: presentRepo,
            allowLoad: true
        )
        XCTAssertFalse(vm.resultsSummary.allComplete)

        let notFoundRepo = StubPmWorkTasksRepo(views: [])
        notFoundRepo.listError = DomainError.serverRefused(code: "work_tasks_not_found", message: "none")
        await vm.load(
            hostId: "h1",
            authContextKey: "auth1",
            expectedProjectId: "p-1",
            pmSessionId: "s-pm-empty",
            currentSessionId: "s-pm-empty",
            isWorkTaskSession: false,
            repository: notFoundRepo,
            allowLoad: true
        )
        XCTAssertTrue(vm.hasResolvedInitialLoad)
        XCTAssertNil(vm.loadError)

        let disabledRepo = StubPmWorkTasksRepo(views: [])
        disabledRepo.listError = DomainError.serverRefused(code: "capability_unavailable", message: "off")
        await vm.load(
            hostId: "h1",
            authContextKey: "auth1",
            expectedProjectId: "p-1",
            pmSessionId: "s-pm-off",
            currentSessionId: "s-pm-off",
            isWorkTaskSession: false,
            repository: disabledRepo,
            allowLoad: true
        )
        XCTAssertTrue(vm.isFeatureDisabled)
        XCTAssertTrue(vm.hasResolvedInitialLoad)
        XCTAssertNil(vm.loadError)

        repo.listError = nil
        await vm.load(
            hostId: "h1",
            authContextKey: "auth1",
            expectedProjectId: "p-1",
            pmSessionId: "s-pm",
            currentSessionId: "s-pm",
            isWorkTaskSession: false,
            repository: repo,
            allowLoad: true
        )
        XCTAssertNil(vm.loadError)

        repo.continueCalls = []
        repo.continueGate = {
            try? await Task.sleep(for: .milliseconds(60))
        }
        async let firstContinue: Void = vm.continuePmTeam(canMutate: true, repository: repo)
        try await Task.sleep(for: .milliseconds(10))
        await vm.continuePmTeam(canMutate: true, repository: repo)
        await firstContinue
        XCTAssertEqual(repo.continueCalls, ["s-pm"])

        let agentsVm = SessionAgentsViewModel()
        let agentsRepo = StubSessionAgentsRepo()
        await agentsVm.loadInitial(
            sessionId: "s-ag",
            hostId: "h1",
            authContextKey: "a1",
            isAvailableNow: { false },
            repository: agentsRepo
        )
        XCTAssertTrue(agentsRepo.calls.isEmpty)

        agentsRepo.handlers = [
            { sid, scope, _, _ in
                SessionAgentsPage(
                    sessionId: sid,
                    scope: scope,
                    revision: "rev-1",
                    observation: .observed,
                    counts: SessionAgentCounts(running: 1, active: 1, past: 2, total: 3),
                    items: [SessionAgentItem(key: "task:s-ag:1:1", kind: "task", status: "running", title: "작업 1")],
                    nextCursor: "cur-active-2"
                )
            }
        ]
        await agentsVm.loadInitial(
            sessionId: "s-ag",
            hostId: "h1",
            authContextKey: "a1",
            isAvailableNow: { true },
            repository: agentsRepo
        )
        XCTAssertEqual(agentsVm.items.count, 1)
        XCTAssertEqual(agentsVm.currentNextCursor, "cur-active-2")

        await agentsVm.selectScope(
            .past,
            sessionId: "s-ag",
            hostId: "h1",
            authContextKey: "a1",
            isAvailableNow: { true },
            isOffline: true,
            repository: agentsRepo
        )
        XCTAssertTrue(agentsVm.page == nil && agentsVm.items.isEmpty && agentsVm.currentNextCursor == nil && agentsVm.isUnqueriedForCurrentScope)
        let callsBeforeBlockedMore = agentsRepo.calls.count
        await agentsVm.loadMore(
            sessionId: "s-ag",
            hostId: "h1",
            authContextKey: "a1",
            isAvailableNow: { true },
            isOffline: false,
            repository: agentsRepo
        )
        XCTAssertEqual(agentsRepo.calls.count, callsBeforeBlockedMore)

        agentsRepo.handlers = [
            { sid, scope, _, _ in
                SessionAgentsPage(
                    sessionId: sid,
                    scope: scope,
                    revision: "rev-p1",
                    observation: .observed,
                    counts: SessionAgentCounts(done: 2, past: 2, total: 2),
                    items: [SessionAgentItem(key: "task:s-ag:p1:1", kind: "task", status: "done", title: "이전 1")],
                    nextCursor: "stale-cursor"
                )
            },
            { _, _, _, _ in
                throw DomainError.serverRefused(code: "agents_cursor_stale", message: "stale")
            },
            { sid, scope, _, _ in
                SessionAgentsPage(
                    sessionId: sid,
                    scope: scope,
                    revision: "rev-p2",
                    observation: .observed,
                    counts: SessionAgentCounts(done: 2, past: 2, total: 2),
                    items: [SessionAgentItem(key: "task:s-ag:p2:1", kind: "task", status: "done", title: "최신 1")],
                    nextCursor: nil
                )
            }
        ]
        await agentsVm.loadInitial(
            sessionId: "s-ag",
            hostId: "h1",
            authContextKey: "a1",
            scope: .past,
            isAvailableNow: { true },
            repository: agentsRepo
        )
        await agentsVm.loadMore(
            sessionId: "s-ag",
            hostId: "h1",
            authContextKey: "a1",
            isAvailableNow: { true },
            repository: agentsRepo
        )
        XCTAssertTrue(agentsVm.lastRevision == "rev-p2" && agentsVm.items.first?.title == "최신 1" && agentsVm.staleReloadNotice != nil)

        let callsBeforeSameRevWs = agentsRepo.calls.count
        await agentsVm.handleRealtimeEvent(
            .updated(SessionAgentsRealtimeEvent(action: "updated", sessionId: "s-ag", revision: "rev-p2", at: "2027-01-02T05:00:00Z")),
            sessionId: "s-ag",
            hostId: "h1",
            authContextKey: "a1",
            isAvailableNow: { true },
            repository: agentsRepo
        )
        XCTAssertEqual(agentsRepo.calls.count, callsBeforeSameRevWs)

        agentsRepo.handlers = [
            { _, _, _, _ in
                throw DomainError.serverRefused(code: "capability_unavailable", message: "off")
            }
        ]
        var capOffNotified = false
        await agentsVm.handleRealtimeEvent(
            .updated(SessionAgentsRealtimeEvent(action: "updated", sessionId: "s-ag", revision: "rev-p3", at: "2027-01-02T05:01:00Z")),
            sessionId: "s-ag",
            hostId: "h1",
            authContextKey: "a1",
            isAvailableNow: { true },
            repository: agentsRepo,
            onCapabilityUnavailable: { capOffNotified = true }
        )
        let callsAfterCapOff = agentsRepo.calls.count
        await agentsVm.loadInitial(
            sessionId: "s-ag",
            hostId: "h1",
            authContextKey: "a1",
            isAvailableNow: { true },
            repository: agentsRepo
        )
        XCTAssertTrue(capOffNotified && agentsVm.isCapabilityUnavailable && agentsVm.errorMessage != nil && agentsRepo.calls.count == callsAfterCapOff)

        agentsVm.syncCapability(available: true)
        agentsRepo.handlers = [
            { sid, scope, _, _ in
                SessionAgentsPage(
                    sessionId: sid,
                    scope: scope,
                    revision: "rev-recovered",
                    observation: .observed,
                    counts: SessionAgentCounts(done: 1, past: 1, total: 1),
                    items: [SessionAgentItem(key: "task:\(sid):1:1", kind: "task", status: "done", title: "복구됨")]
                )
            },
            { sid, scope, _, _ in
                SessionAgentsPage(
                    sessionId: sid,
                    scope: scope,
                    revision: "rev-next-session",
                    observation: .observed,
                    counts: SessionAgentCounts(running: 1, active: 1, total: 1),
                    items: [SessionAgentItem(key: "task:\(sid):2:1", kind: "task", status: "running", title: "새 대화")]
                )
            }
        ]
        await agentsVm.loadInitial(
            sessionId: "s-ag",
            hostId: "h1",
            authContextKey: "a1",
            isAvailableNow: { true },
            repository: agentsRepo
        )
        XCTAssertTrue(!agentsVm.isCapabilityUnavailable && agentsVm.selectedScope == .past && agentsVm.lastRevision == "rev-recovered")
        await agentsVm.loadInitial(
            sessionId: "s-ag-2",
            hostId: "h1",
            authContextKey: "a1",
            isAvailableNow: { true },
            repository: agentsRepo
        )
        XCTAssertTrue(agentsVm.selectedScope == .active && agentsVm.lastRevision == "rev-next-session")

        let unauthVm = SessionAgentsViewModel()
        let unauthRepo = StubSessionAgentsRepo()
        unauthRepo.handlers = [{ _, _, _, _ in throw DomainError.unauthorized }]
        var unauthNotified = false
        await unauthVm.loadInitial(
            sessionId: "s-unauth",
            hostId: "h1",
            authContextKey: "a1",
            isAvailableNow: { true },
            repository: unauthRepo,
            onUnauthorized: { unauthNotified = true }
        )
        let unauthCalls = unauthRepo.calls.count
        await unauthVm.loadInitial(
            sessionId: "s-unauth",
            hostId: "h1",
            authContextKey: "a1",
            isAvailableNow: { true },
            repository: unauthRepo
        )
        XCTAssertTrue(unauthNotified && unauthVm.isUnauthorized && unauthVm.errorMessage != nil && unauthRepo.calls.count == unauthCalls)

        let previewTaskA = PmWorkTask(id: "slice-a", ref: "a", batchId: "b", title: "작업 A", status: .running, completion: .checks, attempt: 1, sessionId: "s-worker-a")
        let previewTaskB = PmWorkTask(id: "slice-b", ref: "b", batchId: "b", title: "작업 B", status: .done, completion: .checks, attempt: 1, sessionId: "s-worker-b")
        let previewDetailB = PmWorkTaskDetail(task: previewTaskB, request: nil, result: nil)
        let previewList = PmWorkTasksView(sessionId: "s-pm-prev", projectId: "p-1", revision: "rev-prev", tasks: [previewTaskA])
        let previewRepo = StubPmWorkTasksRepo(
            views: [previewList],
            detailsByTaskId: [
                "slice-a": .success(PmWorkTaskDetail(task: previewTaskA, request: nil, result: nil)),
                "slice-b": .success(previewDetailB)
            ]
        )
        let previewVm = PmWorkTasksViewModel(seenStore: PmWorkTasksAnswerSeenStore())
        previewVm.setInspectedTaskId("slice-b")
        await previewVm.loadDetail(
            taskId: "slice-b",
            pmSessionIdOverride: "s-pm-prev",
            hostIdOverride: "h1",
            authContextKeyOverride: "a1",
            currentSessionIdOverride: "s-worker-a",
            repository: previewRepo
        )
        XCTAssertEqual(previewVm.selectedDetail?.task.id, "slice-b")
        await previewVm.load(
            hostId: "h1",
            authContextKey: "a1",
            expectedProjectId: "p-1",
            pmSessionId: "s-pm-prev",
            currentSessionId: "s-worker-a",
            isWorkTaskSession: true,
            repository: previewRepo,
            allowLoad: true
        )
        XCTAssertEqual(previewVm.selectedDetail?.task.id, "slice-b")

        let warningModel = NaraApprovalWarningModel(
            requestId: "req-p1",
            reasons: [
                NaraApprovalWarningReason(kind: .securityWarning, title: "보안 경고", summary: "위험 경로 접근"),
                NaraApprovalWarningReason(kind: .securityWarning, title: "보안 경고", summary: "위험 경로 접근"),
                NaraApprovalWarningReason(kind: .hiddenCharacters, title: "숨은 문자", summary: "숨은 문자 포함", hiddenCharacterCount: 2)
            ],
            reviewActionLabel: "검토"
        )
        XCTAssertEqual(warningModel.reasons.count, 2)
        XCTAssertEqual(warningModel.totalHiddenCharacterCount, 2)

        var sessionState = ProjectSessionState(
            sessionId: "sess-turns",
            projectName: "proj",
            messages: [
                ProjectSessionMessage(
                    id: "msg-10",
                    turnId: "turn-10",
                    role: .user,
                    content: "최신",
                    createdAt: Date(timeIntervalSince1970: 100)
                )
            ]
        )
        sessionState.earlierTurnsState = .idle(hasMore: true, earlierCount: 3)
        sessionState.oldestTurnId = "turn-10"
        let reducer = ProjectSessionReducer()
        let firstLoad = reducer.reduce(state: sessionState, intent: .loadEarlierTurns)
        sessionState = firstLoad.state
        XCTAssertEqual(firstLoad.effects.count, 1)
        XCTAssertTrue(sessionState.earlierTurnsState.isLoading)
        XCTAssertEqual(sessionState.earlierTurnsState.buttonLabelKo, "이전 턴을 불러오는 중...")
        let duplicateLoad = reducer.reduce(state: sessionState, intent: .loadEarlierTurns)
        sessionState = duplicateLoad.state
        XCTAssertTrue(duplicateLoad.effects.isEmpty)
        let loadedResult = reducer.reduce(
            state: sessionState,
            intent: .earlierTurnsLoaded(
                sessionId: "sess-turns",
                cursor: "turn-10",
                olderMessages: [
                    ProjectSessionMessage(
                        id: "msg-1",
                        turnId: "turn-1",
                        role: .user,
                        content: "이전",
                        createdAt: Date(timeIntervalSince1970: 50)
                    )
                ],
                hasMoreTurns: false,
                earlierTurns: 0,
                nextOldestTurnId: "turn-1"
            )
        )
        sessionState = loadedResult.state
        XCTAssertEqual(sessionState.earlierTurnsState, .end)
        XCTAssertEqual(sessionState.messages.first?.id, "msg-1")

        let refreshDetail = ProjectSessionDetail(
            session: ProjectSessionSummary(
                id: "sess-turns",
                projectId: "p1",
                title: "t",
                status: "idle"
            ),
            messages: [
                ProjectSessionMessage(
                    id: "msg-10",
                    turnId: "turn-10",
                    role: .user,
                    content: "최신",
                    createdAt: Date(timeIntervalSince1970: 100)
                ),
                ProjectSessionMessage(
                    id: "msg-11",
                    turnId: "turn-11",
                    role: .assistant,
                    content: "응답",
                    createdAt: Date(timeIntervalSince1970: 110)
                )
            ],
            hasMoreTurns: true,
            earlierTurns: 3,
            oldestTurnId: "turn-10"
        )
        let refreshed = reducer.reduce(state: sessionState, intent: .loaded(refreshDetail, generation: sessionState.loadGeneration))
        XCTAssertEqual(refreshed.state.messages.map(\.id), ["msg-1", "msg-10", "msg-11"])
        XCTAssertEqual(refreshed.state.earlierTurnsState, .end)
        XCTAssertEqual(refreshed.state.oldestTurnId, "turn-1")
    }
}
