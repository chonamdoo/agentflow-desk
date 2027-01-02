import AgentFlowAGUI
import AgentFlowDomain
import Foundation
import XCTest
@testable import AgentFlowData

final class SurfaceMapperTests: XCTestCase {
    private func decode<T: Decodable>(_ type: T.Type, _ json: String) throws -> T {
        try JSONDecoder().decode(type, from: Data(json.utf8))
    }

    func testApprovalSummaryReachesApprovalAndBoardCard() throws {
        let list = try decode(ApprovalsListResponseDTO.self, """
        {"approvals":[{"approvalId":"apr_1","cardId":"apr:apr_1","botId":"b1","botName":"Finance Recon","runId":"r1","actionClass":"financial",
          "payloadSha256":"abc","policyEpoch":7,"reversible":false,
          "summary":{"tool":"pay.invoice","target":"Vendor A","amount":{"minor":420000,"currency":"KRW","display":"₩420,000"},
                     "actionClass":"financial","sha256":"abc","epoch":7,"botName":"Finance Recon","createdAt":1764000000000}},
         {"approvalId":"apr_2","botId":"b1","runId":"r1","actionClass":"send",
          "summary":{"actionClass":"send","sha256":"def","epoch":3,"botName":"Scout","createdAt":1764000000000}},
         {"approvalId":"apr_3","botId":"b1","runId":"r1","actionClass":"send"}]}
        """)
        let mapped = list.approvals.map { DtoMapper.mapApproval($0) }
        XCTAssertEqual(mapped[0].summary?.amount?.display, "₩420,000")
        XCTAssertEqual(mapped[0].summary?.amount?.minor, 420000)
        XCTAssertEqual(mapped[0].authorityTool, "pay.invoice")
        XCTAssertEqual(mapped[0].authorityTarget, "Vendor A")
        XCTAssertEqual(mapped[0].summary?.epoch, 7)
        XCTAssertEqual(mapped[0].summary?.createdAt, Date(timeIntervalSince1970: 1_764_000_000))
        XCTAssertNil(mapped[1].summary?.amount)
        XCTAssertNil(mapped[1].summary?.tool)
        XCTAssertEqual(mapped[1].summary?.botName, "Scout")
        XCTAssertNil(mapped[2].summary)

        let board = SurfaceMapper.board(state: try decode(AfStateDTO.self, #"{"projects":[]}"#), approvals: mapped)
        XCTAssertEqual(board.cards.first { $0.id == "approval:apr_1" }?.summary?.amount?.display, "₩420,000")
        XCTAssertNil(board.cards.first { $0.id == "approval:apr_3" }?.summary)
    }

    func testAfStateBecomesBoardCardsWithApprovalsAndBackoffSection() throws {
        let state = try decode(AfStateDTO.self, """
        {"projects":[{"id":"p1","path":"/Users/me/desk","cards":[
          {"key":"k1","title":"#142 게이트 통과","run":"run_a","card_state":"READY_TO_MERGE"}],
         "runs":[
          {"run":"run_a","project":"p1","card_state":"READY_TO_MERGE","waiting":{"kind":"human","since":1000},
           "actions":[{"op":"approve","label":"병합 승인","argv":["af","merge","run_a"]},{"op":"decide","decision":"x"}]},
          {"run":"run_b","project":"p1","card_state":"WORKING","waiting":{"kind":"provider_backoff","since":2000,"retry_at":3600000,"retries":2}},
          {"run":"run_done","project":"p1","card_state":"MERGED"}],
         "prs":[{"run":"run_a","sha":"9f2a18c4d1","url":"https://x/pr/142","merged":false}]}]}
        """)
        let approval = ApprovalRequest(
            id: "ap1", botId: "b1", botName: "Finance", runId: "r", actionId: "a", actionClass: .financial,
            title: "결제", authorityTool: "pay.invoice", authorityTarget: "Vendor A", payloadSha256: "sha",
            botExplanation: "x", reversible: false, tainted: false, policyEpoch: 7,
            createdAt: Date(timeIntervalSince1970: 0), expiresAt: Date(timeIntervalSince1970: 300)
        )
        let snapshot = SurfaceMapper.board(state: state, approvals: [approval])

        XCTAssertEqual(snapshot.cards.map(\.id), ["run:run_a", "run:run_b", "approval:ap1"], "merged runs are not on the board")
        XCTAssertEqual(snapshot.cards[0].title, "#142 게이트 통과")
        XCTAssertEqual(snapshot.cards[0].projectName, "desk")
        XCTAssertEqual(snapshot.cards[0].waitingKind, .human)
        XCTAssertEqual(snapshot.cards[1].waitingKind, .providerBackoff)
        XCTAssertEqual(snapshot.cards[1].retries, 2)
        XCTAssertEqual(snapshot.cards[1].retryAt, Date(timeIntervalSince1970: 3600))
        XCTAssertEqual(snapshot.cards[2].cardState, .needsYou)
        XCTAssertTrue(snapshot.cards[2].requiresBiometric)
        XCTAssertEqual(snapshot.cards[2].kindTag, "approval")
        XCTAssertEqual(snapshot.pullRequests, [RunPullRequest(run: "run_a", sha: "9f2a18c4d1", url: "https://x/pr/142", merged: false)])

        // Only server-listed approve-style actions become `af act` buttons; argv is never built here.
        let actions = RunActionMapper.map(state.projects?.first?.runs?.first?.actions ?? [])
        XCTAssertEqual(actions.map(\.label), ["병합 승인", "decide"])
        XCTAssertEqual(actions.first?.index, 0)
        XCTAssertEqual(actions.first?.op, "approve")
    }

    func testInboxItemsMapToNotificationKindsAndErrors() throws {
        func map(_ kind: String) throws -> NotificationItem {
            let dto = try decode(InboxItemDTO.self, #"{"id":"i","kind":"\#(kind)","status":"open","title":"t","createdAt":1000}"#)
            return SurfaceMapper.notification(dto)
        }
        XCTAssertEqual(try map("approval").kind, .needsYou)
        XCTAssertEqual(try map("pr_review").kind, .ready)
        let failed = try map("run_failed")
        XCTAssertEqual(failed.kind, .blocked)
        XCTAssertTrue(failed.isError)
        let cleanup = try map("cleanup_failed")
        XCTAssertEqual(cleanup.kind, .cleanup)
        XCTAssertTrue(cleanup.isError)
        XCTAssertFalse(try map("approval").isError)
    }

    func testFactoryWorkerRefusalTitleIsShownForAProviderTheAppHasNeverSeen() throws {
        let title = "데모: 등록되지 않은 프로바이더예요: provider-from-the-future. 다른 프로바이더를 골라 주세요."
        let dto = try decode(
            InboxItemDTO.self,
            #"{"id":"factory:p1:worker:provider-from-the-future:unknown_provider","kind":"message","status":"open","title":"\#(title)","body":"공장이 새 작업을 시작하지 않아요.","projectId":"p1","createdAt":1000}"#
        )
        let item = SurfaceMapper.notification(dto)
        XCTAssertEqual(item.title, title)
        XCTAssertFalse(item.isError)
    }

    func testAttachStalledDecodesToNeedsYouToneAndLabelAndUnknownFallsBackSafely() throws {
        let dto = try decode(
            InboxItemDTO.self,
            #"{"id":"af:p1:card-1:attach_stalled","kind":"attach_stalled","status":"open","title":"워커 연결이 멈췄습니다","createdAt":1000}"#
        )
        let stalled = SurfaceMapper.notification(dto)
        XCTAssertEqual(stalled.kind, .needsYou)
        XCTAssertEqual(stalled.kind.cardState, .needsYou)
        XCTAssertEqual(stalled.kind.cardState.tone, .needs)
        XCTAssertFalse(stalled.isError)
        XCTAssertEqual(stalled.rawKind, "attach_stalled")
        XCTAssertTrue(stalled.isProtectedForSift)

        let label = UserFacingCopy.boardKindLabelKo("attach_stalled")
        XCTAssertEqual(label, "워커 연결 멈춤")
        XCTAssertFalse((label ?? "").isEmpty)

        for protectedKind in ["approval", "question", "triage", "setup_change", "conflict", "handover", "escalated", "spec_approval", "attach_stalled"] {
            let itemDto = try decode(
                InboxItemDTO.self,
                #"{"id":"inb-\#(protectedKind)","kind":"\#(protectedKind)","status":"open","title":"보호","createdAt":1000}"#
            )
            let mapped = SurfaceMapper.notification(itemDto)
            XCTAssertEqual(mapped.rawKind, protectedKind)
            XCTAssertTrue(mapped.isProtectedForSift, protectedKind)
        }

        let infoDto = try decode(
            InboxItemDTO.self,
            #"{"id":"inb-info","kind":"info","status":"open","title":"안내","createdAt":1000}"#
        )
        let info = SurfaceMapper.notification(infoDto)
        XCTAssertEqual(info.rawKind, "info")
        XCTAssertFalse(info.isProtectedForSift)

        let unknownDto = try decode(
            InboxItemDTO.self,
            #"{"id":"inb-unknown","kind":"future_unknown_kind","status":"open","title":"기타","createdAt":1000}"#
        )
        let unknown = SurfaceMapper.notification(unknownDto)
        XCTAssertEqual(unknown.kind, .info)
        XCTAssertFalse(unknown.isError)
        XCTAssertEqual(unknown.rawKind, "future_unknown_kind")
        XCTAssertFalse(unknown.isProtectedForSift)
        XCTAssertNil(UserFacingCopy.boardKindLabelKo("future_unknown_kind"))

        let afInfoDto = try decode(
            InboxItemDTO.self,
            #"{"id":"af:p1:card-1:info","kind":"info","status":"open","title":"자동 안내","createdAt":1000}"#
        )
        XCTAssertTrue(SurfaceMapper.notification(afInfoDto).isProtectedForSift)
    }

    func testUsageResponsesMapToOverviewWithoutInventingNumbers() throws {
        let report = try decode(UsageReportDTO.self, """
        {"timezone":"UTC","days":["2026-11-20","2026-11-21"],"totals":{"costUsd":22},
         "series":{"provider":[{"dailyCostUsd":[10,12]},{"dailyCostUsd":[0,0]}]},"billing":{"claude":"subscription"}}
        """)
        let limits = try decode(UsageLimitsDTO.self, """
        {"windows":[{"provider":"claude","windowId":"5h","label":"5시간 창","status":"warning","usedPercent":88.4,"resetsAt":1000}]}
        """)
        let budgets = try decode(UsageBudgetsDTO.self, """
        {"budgets":[{"budget":{"id":"b1","projectId":"p1","period":"daily","limitUsd":25,"warnAtPercent":80},"spentUsd":18.4,"state":"ok"},
                    {"budget":{"id":"b2","period":"monthly","limitUsd":300},"spentUsd":310,"state":"exceeded"}]}
        """)
        let usage = SurfaceMapper.usage(report: report, limits: limits, budgets: budgets, projectNames: ["p1": "storefront"])

        XCTAssertEqual(usage.totalCostUsd, 22)
        XCTAssertEqual(usage.averagePerDayUsd, 11)
        XCTAssertEqual(usage.dailyUsd, [10, 12])
        XCTAssertTrue(usage.billedBySubscription)
        XCTAssertEqual(usage.limits.first?.usedPercent, 88)
        XCTAssertEqual(usage.limits.first?.status, .warning)
        XCTAssertEqual(usage.budgets[0].scopeName, "storefront")
        XCTAssertEqual(usage.budgets[0].periodLabelKo, "하루 · 80%에서 알림")
        XCTAssertEqual(usage.budgets[1].scopeName, "전체 프로젝트")
        XCTAssertEqual(usage.budgets[1].state, .exceeded)
        XCTAssertEqual(usage.budgets[1].fraction, 1)
    }

    func testUsageLimitsPreserveMultiAccountIdentityAndLabels() throws {
        let report = try decode(UsageReportDTO.self, """
        {"timezone":"UTC","days":["2026-11-20"],"totals":{"costUsd":5},"series":{},"billing":{"claude":"subscription"}}
        """)
        let limits = try decode(UsageLimitsDTO.self, """
        {"windows":[
          {"provider":"claude","accountId":"acct-personal","accountLabel":"개인","windowId":"5h","label":"5시간 창","status":"ok","usedPercent":25.0},
          {"provider":"claude","accountId":"acct-work","windowId":"5h","label":"5시간 창","status":"warning","usedPercent":88.0},
          {"provider":"codex","accountId":"   ","windowId":"5h","label":"5시간 창","status":"ok","usedPercent":10.0},
          {"provider":"codex","windowId":"weekly","label":"주간 창","status":"ok","usedPercent":null}
        ]}
        """)
        let budgets = try decode(UsageBudgetsDTO.self, #"{"budgets":[]}"#)
        let usage = SurfaceMapper.usage(report: report, limits: limits, budgets: budgets, projectNames: [:])

        XCTAssertEqual(usage.limits.map(\.id), [
            "claude:acct-personal:5h",
            "claude:acct-work:5h",
            "codex:default:5h",
            "codex:default:weekly"
        ])
        XCTAssertTrue(usage.limits[0].label.contains("개인"))
        XCTAssertTrue(usage.limits[1].label.contains("acct-work"))
        XCTAssertEqual(usage.limits[2].label, "Codex · 5시간 창")
        XCTAssertEqual(usage.limits[3].label, "Codex · 주간 창")
    }

    func testIncidentsRoomsDevicesAndAfActDecode() throws {
        let incidents = try decode(IncidentsOverviewDTO.self, """
        {"drafts":[{"draft_id":"drf_1","contract_id":"ctr_a","reason_code":"cleanup_timeout","status":"linked_issue","owner_repo":"core","unique_occurrence_count":12,"linked_issue":"https://github.com/org/repo/issues/99"}],
         "privateDrafts":[{"draft_id":"drf_2","contract_id":"ctr_b","reason_code":"secret_in_log","status":"draft","owner_repo":"desk","unique_occurrence_count":1}],
         "unobserved":[{"occurrence_id":"o"}],"envOnly":[],"publishSupported":true}
        """)
        let overview = SurfaceMapper.incidents(incidents)
        XCTAssertEqual(overview.sharedDrafts.first?.statusLabelKo, "이슈 연결")
        XCTAssertEqual(overview.sharedDrafts.first?.ownerRepoLabel, "agentflow-core")
        XCTAssertEqual(overview.sharedDrafts.first?.linkedIssue, "https://github.com/org/repo/issues/99")
        XCTAssertEqual(overview.sharedDrafts.first?.occurrenceCount, 12)
        XCTAssertEqual(overview.privateDrafts.first?.isPrivate, true)
        XCTAssertEqual(overview.privateDrafts.first?.ownerRepoLabel, "agentflow-desk")
        XCTAssertEqual(overview.unobservedCount, 1)
        XCTAssertTrue(overview.publishSupported)

        let emptyStore = try decode(IncidentsOverviewDTO.self, #"{"incidents":[],"drafts":{}}"#)
        let emptyOverview = SurfaceMapper.incidents(emptyStore)
        XCTAssertTrue(emptyOverview.sharedDrafts.isEmpty)
        XCTAssertTrue(emptyOverview.privateDrafts.isEmpty)
        XCTAssertFalse(emptyOverview.publishSupported)

        let dictStore = try decode(IncidentsOverviewDTO.self, """
        {"incidents":[],"drafts":{"drf_9":{"id":"drf_9","title":"daemon_crash","action":"investigating","data":{"ownerRepo":"both","uniqueOccurrenceCount":3}}}}
        """)
        let dictOverview = SurfaceMapper.incidents(dictStore)
        XCTAssertEqual(dictOverview.sharedDrafts.first?.id, "drf_9")
        XCTAssertEqual(dictOverview.sharedDrafts.first?.ownerRepoLabel, "agentflow-core · desk")
        XCTAssertEqual(dictOverview.sharedDrafts.first?.statusLabelKo, "조사 중")
        XCTAssertEqual(dictOverview.sharedDrafts.first?.occurrenceCount, 3)

        let devices = try decode(MobileDevicesDTO.self, """
        {"devices":[{"id":"d1","label":"iPhone","scope":"mobile:standard","last_seen_at":"2026-11-26T00:00:00.000Z","is_current":true}],
         "push":{"apns":false,"fcm":false}}
        """)
        XCTAssertEqual(devices.devices.first?.isCurrent, true)
        XCTAssertEqual(devices.devices.first?.scope, "mobile:standard")
        XCTAssertNotNil(devices.devices.first?.lastSeenAt?.date)
        XCTAssertEqual(devices.push?.apns, false)

        let rooms = try decode(RoomsResponseDTO.self, """
        {"rooms":[{"roomId":"r1","name":"#launch","mode":"coordinator","state":"active","memberCount":3,"maxHops":6}]}
        """)
        XCTAssertEqual(rooms.rooms.first?.maxHops, 6)

        let act = try decode(AfOperationResultDTO.self, #"{"code":3,"stdout":"","stderr":"lock busy","timedOut":false}"#)
        XCTAssertEqual(ActionResult(exitCode: act.code, stderr: act.stderr ?? "").afExit, .busy)
    }

    func testOrchestratorMessageUsesServerInputShape() throws {
        let body = OrchestratorMessageRequestDTO(input: OrchestratorInput(text: "상태 알려줘"), whenBusy: "queue")
        let data = try JSONEncoder().encode(body)
        let json = try JSONSerialization.jsonObject(with: data) as? [String: Any]
        XCTAssertEqual((json?["input"] as? [String: String])?["text"], "상태 알려줘")
        XCTAssertEqual(json?["whenBusy"] as? String, "queue")
        XCTAssertNil(json?["modelSelection"])

        let model = ComposerModel(accountId: "acc-1", provider: "codex", model: "gpt-5", label: "GPT-5")
        let withModel = OrchestratorMessageRequestDTO(input: OrchestratorInput(text: "모델 지정"), whenBusy: "queue", model: model)
        let withModelJson = try JSONSerialization.jsonObject(with: try JSONEncoder().encode(withModel)) as? [String: Any]
        XCTAssertEqual(withModelJson?["modelSelection"] as? [String: String], ["accountId": "acc-1", "model": "gpt-5"])
    }

    func testNotificationMapsRoutingFieldsAndRealtimeParsesInboxEvents() throws {
        let dto = try decode(
            InboxItemDTO.self,
            #"{"id":"inb-q","kind":"question","status":"open","title":"선택 필요","projectId":"proj-1","sessionId":"sess-1","requestId":"req-9","createdAt":1000}"#
        )
        let item = SurfaceMapper.notification(dto)
        XCTAssertEqual(item.projectId, "proj-1")
        XCTAssertEqual(item.sessionId, "sess-1")
        XCTAssertEqual(item.requestId, "req-9")
        XCTAssertEqual(item.status, "open")

        let frame = #"{"type":"events","events":[{"seq":1,"type":"inbox.created","payload":{}},{"seq":2,"type":"session.updated","payload":{}},{"seq":3,"type":"inbox.updated","payload":{}},{"seq":4,"type":"inbox.retried","payload":{}}]}"#
        XCTAssertEqual(
            DeskRealtimeFrameParser.parseInboxChangedEvents(from: Data(frame.utf8)),
            ["inbox.created", "inbox.updated", "inbox.retried"]
        )
    }

    func testSkillScriptApprovalDecodesRealServerShapeAndKeepsBoardTitle() throws {
        let payloadSha = String(repeating: "a", count: 64)
        let treeSha = String(repeating: "b", count: 64)
        let fileSha = String(repeating: "c", count: 64)
        let cardJson = """
        {"approvalId":"apr_script_1","cardId":"apr:apr_script_1","kind":"approval","botId":"bot-allowed","botName":"Bot Allowed",
         "runId":"run_1","actionId":"skill_script:sk-script","actionClass":"write_scoped",
         "descriptor":{"tool":"skill_script","actionClass":"write_scoped","target":"Script Skill"},
         "reversible":false,"tainted":true,"payloadSha256":"\(payloadSha)","policyEpoch":3,"status":"pending",
         "createdAt":1764000000000,"expiresAt":"2026-12-25T08:30:00.000Z","approvedAt":null,"consumedAt":null,
         "approvedBy":null,"channel":null,
         "actions":[{"id":"approve","action":"approve","label":"Approve","variant":"primary"},
                    {"id":"deny","action":"deny","label":"Deny","variant":"danger"}],
         "source":"bot_approval","isAfItem":false,"questionOptions":[],
         "skillScript":{"skillId":"sk-script","skillName":"Script Skill","treeSha256":"\(treeSha)",
                        "files":[{"relPath":"scripts/run.sh","sha256":"\(fileSha)","bytes":128}],
                        "keptUntil":"content_or_policy_change"}}
        """
        let response = try decode(ApprovalsListResponseDTO.self, #"{"cards":[\#(cardJson)],"approvals":[\#(cardJson)],"items":[\#(cardJson)]}"#)
        let cardById = Dictionary(uniqueKeysWithValues: (response.cards ?? []).map { ($0.approvalId, $0) })
        let mapped = response.approvals.map { DtoMapper.mapApproval($0, card: cardById[$0.approvalId]) }
        XCTAssertEqual(mapped.count, 1)
        let approval = mapped[0]
        XCTAssertEqual(approval.title, "스크립트가 든 스킬을 쓸까요?")
        XCTAssertEqual(approval.skillScript?.skillId, "sk-script")
        XCTAssertEqual(approval.skillScript?.skillName, "Script Skill")
        XCTAssertEqual(approval.skillScript?.treeSha256, treeSha)
        XCTAssertEqual(approval.skillScript?.keptUntil, "content_or_policy_change")
        XCTAssertEqual(approval.skillScript?.files, [SkillScriptFile(relPath: "scripts/run.sh", sha256: fileSha, bytes: 128)])
        XCTAssertTrue(approval.requiresBiometric)

        let board = SurfaceMapper.board(state: try decode(AfStateDTO.self, #"{"projects":[]}"#), approvals: mapped)
        XCTAssertEqual(board.cards.first { $0.id == "approval:apr_script_1" }?.title, "스크립트가 든 스킬을 쓸까요?")

        let secJson = """
        {"approvals":[{"approvalId":"apr_sec_1","botId":"b1","runId":"r1","actionClass":"write_scoped",
          "tool":"ExitPlanMode","payloadSha256":"abc","policyEpoch":1,"reversible":true,
          "securityWarning":"외부 스크립트 실행이 감지됐어요.","turnHasNonEmptyPlan":false}]}
        """
        let secList = try decode(ApprovalsListResponseDTO.self, secJson)
        let secMapped = DtoMapper.mapApproval(secList.approvals[0])
        XCTAssertEqual(secMapped.securityWarning, "외부 스크립트 실행이 감지됐어요.")
        XCTAssertTrue(secMapped.isPlanApproval)
        XCTAssertTrue(secMapped.isPlanApprovalBlockedByEmptyBody)
        XCTAssertFalse(secMapped.orderedActionButtons.contains(.approve))
        let secBoard = SurfaceMapper.board(state: try decode(AfStateDTO.self, #"{"projects":[]}"#), approvals: [secMapped])
        XCTAssertEqual(secBoard.cards.first?.securityWarning, "외부 스크립트 실행이 감지됐어요.")

        let scan = NaraInvisibleCharacterScanner.scan("safe\u{202E}hidden\u{200B}end")
        XCTAssertEqual(scan.count, 2)
        XCTAssertTrue(scan.annotatedText.contains("<U+202E>"))
        XCTAssertTrue(scan.annotatedText.contains("<U+200B>"))

        XCTAssertFalse(PlanApprovalValidator.hasNonEmptyPlan(text: "{}"))
        XCTAssertFalse(PlanApprovalValidator.hasNonEmptyPlan(text: #"{"plan":"   "}"#))
        XCTAssertTrue(PlanApprovalValidator.hasNonEmptyPlan(text: #"{"plan":"ship"}"#))
        XCTAssertFalse(
            PlanApprovalValidator.canApprovePlan(
                isPlanApproval: true,
                turnHasNonEmptyPlan: false,
                rawToolInput: #"{"plan":"ship"}"#
            )
        )
        XCTAssertTrue(
            PlanApprovalValidator.canApprovePlan(
                isPlanApproval: true,
                turnHasNonEmptyPlan: true,
                rawToolInput: #"{"plan":"ship"}"#
            )
        )

        let sessionDetailJson = """
        {"session":{"id":"sess-inline","projectId":"p1","title":"t","status":"running","createdAt":1000,"updatedAt":2000},
         "items":[
           {"position":0,"turnId":"t1","item":{"id":"m-notice","kind":"notice","code":"inline_media_omitted","level":"warning"}},
           {"position":1,"turnId":"t1","item":{"id":"m-tool","kind":"tool_call","status":"running","label":"빌드 실행 중"}}
         ],
         "hasMoreTurns":true}
        """
        let sessionDetailDto = try decode(SessionDetailResponseDTO.self, sessionDetailJson)
        let sessionDetail = DtoMapper.mapSessionDetail(sessionDetailDto, fallbackSessionId: "sess-inline")
        XCTAssertTrue(sessionDetail.hasMoreTurns)
        XCTAssertEqual(sessionDetail.pendingToolProgressLabel, "빌드 실행 중")
        let inlineNotice = sessionDetail.messages.first(where: { $0.id == "m-notice" })
        XCTAssertEqual(inlineNotice?.noticeCode, "inline_media_omitted")
        XCTAssertTrue((inlineNotice?.content ?? "").contains("이전 그림 용량이 한도를 넘어"))
    }
}
