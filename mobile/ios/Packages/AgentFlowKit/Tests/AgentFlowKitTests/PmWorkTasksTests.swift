@testable import AgentFlowData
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
        XCTAssertFalse(missingCaps.supportsPmWorkTasks)

        let onCaps = PhaseBServerCapabilities.resolve(
            schema: 1,
            items: [PhaseBCapabilityContract.sessionsPmWorkTasks: .available]
        )
        XCTAssertTrue(onCaps.supportsPmWorkTasks)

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
    }
}
