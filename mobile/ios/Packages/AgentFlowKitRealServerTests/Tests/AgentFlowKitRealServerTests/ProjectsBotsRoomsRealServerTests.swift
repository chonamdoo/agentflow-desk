#if os(macOS)
@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

private actor SessionScheduleEventCollector {
    private var items: [DeskSessionEvent] = []

    func append(_ event: DeskSessionEvent) {
        items.append(event)
    }

    func snapshot() -> [DeskSessionEvent] {
        items
    }
}

@MainActor
final class ProjectsBotsRoomsRealServerTests: XCTestCase {
    func testProjectGroupingFiltersAndMultiBotRoomAgainstRealServer() async throws {
        var stoppedBaseURL: URL?
        var stoppedToken: String?
        var stoppedProfileId: String?
        try await LiveDesk.run { desk in
            let phone = try await desk.pair(.standard)
            let repo = phone.repository()
            let surface = LiveSurfaceRepository(
                apiClient: phone.api,
                profileStore: phone.profiles,
                approvals: repo
            )

            let projectDir = desk.homeDir.appendingPathComponent("proj-nara-3564", isDirectory: true)
            try FileManager.default.createDirectory(at: projectDir, withIntermediateDirectories: true)
            let registered = try await desk.call("POST", "/api/projects", ["name": "Nara 3564", "path": projectDir.path])
            let projectId = try XCTUnwrap((registered["project"] as? [String: Any])?["id"] as? String ?? registered["id"] as? String)

            let s1 = try await desk.call(
                "POST",
                "/api/sessions",
                [
                    "projectId": projectId,
                    "cwd": projectDir.path,
                    "title": "승인 대기 대화",
                    "provider": "claude",
                    "role": "agent",
                    "autonomy": "supervised"
                ]
            )
            let sessionId1 = try XCTUnwrap((s1["session"] as? [String: Any])?["id"] as? String ?? s1["id"] as? String)

            _ = try await desk.call(
                "POST",
                "/api/sessions",
                [
                    "projectId": projectId,
                    "cwd": projectDir.path,
                    "title": "일반 진행 대화",
                    "provider": "claude",
                    "role": "agent",
                    "autonomy": "supervised"
                ]
            )

            let botA = try await desk.makeBot("nara-alpha")
            let botB = try await desk.makeBot("nara-beta")
            let botC = try await desk.makeBot("nara-gamma")
            let botD = try await desk.makeBot("nara-delta")
            let botIds = [botA, botB, botC, botD]

            let fetchedBots = try await repo.fetchBots()
            XCTAssertGreaterThanOrEqual(fetchedBots.count, 4)
            XCTAssertTrue(Set(botIds).isSubset(of: Set(fetchedBots.map(\.id))))
            for bot in fetchedBots {
                let face = NaraBotFaceMapper.preset(
                    for: bot.id,
                    preset: bot.avatarPreset
                )
                XCTAssertEqual(face, bot.resolvedAvatarPreset)
            }

            let createdRoom = try await repo.createRoom(
                name: "Nara 4봇 점검실",
                mode: "coordinator",
                botIds: Array(botIds.prefix(2)),
                maxHops: 4,
                coordinatorBotId: botA,
                starterPrompt: "테스트 시작"
            )
            XCTAssertEqual(createdRoom.name, "Nara 4봇 점검실")

            let updatedRoom = try await repo.updateRoom(
                roomId: createdRoom.id,
                name: "Nara 4봇 점검실 (확장)",
                botIds: botIds,
                mode: "pipeline",
                maxHops: 4,
                coordinatorBotId: botA
            )
            XCTAssertEqual(updatedRoom.name, "Nara 4봇 점검실 (확장)")
            XCTAssertEqual(Set(updatedRoom.members), Set(botIds))

            let baseDate = Date(timeIntervalSince1970: 1_760_000_000)
            let formatter = ISO8601DateFormatter()
            let tOpen = formatter.string(from: baseDate)
            let tClosed = formatter.string(from: baseDate.addingTimeInterval(-5))
            let tInfo = formatter.string(from: baseDate.addingTimeInterval(5))
            let inboxOpenId = "inbox-open-3564"
            let inboxClosedId = "inbox-closed-3564"
            let inboxInfoId = "inbox-info-3564"
            try desk.sql(
                """
                INSERT INTO inbox_items (id, kind, status, priority, title, body, project_id, session_id, created_at, updated_at)
                VALUES
                    ('\(inboxOpenId)', 'approval', 'open', 'normal', '배포 승인 요청', '확인', '\(projectId)', '\(sessionId1)', '\(tOpen)', '\(tOpen)'),
                    ('\(inboxClosedId)', 'approval', 'resolved', 'normal', '닫힌 승인 요청', '종료', '\(projectId)', '\(sessionId1)', '\(tClosed)', '\(tClosed)'),
                    ('\(inboxInfoId)', 'info', 'open', 'normal', '알림 전용 항목', '정보', '\(projectId)', '\(sessionId1)', '\(tInfo)', '\(tInfo)');
                """
            )

            let projects = try await repo.fetchProjects()
            let notifications = try await surface.fetchNotifications()
            XCTAssertTrue(notifications.contains { $0.id == inboxOpenId && $0.isOpen })
            XCTAssertFalse(notifications.contains { $0.id == inboxClosedId })

            let projectionAll = ProjectSessionProjection.build(
                projects: projects,
                notifications: notifications,
                readNotificationIds: [],
                lastReadAt: baseDate.addingTimeInterval(-1)
            )
            XCTAssertEqual(projectionAll.needsYou.count, 1)
            XCTAssertEqual(projectionAll.needsYou.first?.requestTitle, "배포 승인 요청")
            XCTAssertEqual(projectionAll.counts.waiting, 1)
            XCTAssertEqual(projectionAll.counts.unread, 1)

            let projectionRead = ProjectSessionProjection.build(
                projects: projects,
                notifications: notifications,
                filter: .unread,
                readNotificationIds: [],
                lastReadAt: baseDate.addingTimeInterval(10)
            )
            XCTAssertTrue(projectionRead.items.isEmpty)

            let capabilities = try await repo.fetchServerCapabilities()
            XCTAssertTrue(capabilities.supportsSessionSchedules)
            XCTAssertTrue(capabilities.supportsWorkflowTrials)
            let unsupportedCapabilities = PhaseBServerCapabilities.resolve(schema: 1, items: [:])
            XCTAssertFalse(unsupportedCapabilities.supportsSessionSchedules)
            XCTAssertFalse(unsupportedCapabilities.supportsWorkflowTrials)
            XCTAssertFalse(unsupportedCapabilities.supportsRemoteEncrypted)
            XCTAssertNotNil(unsupportedCapabilities.remoteEncryptedUnavailableReason)

            let workspace = WorkspaceClient(api: phone.api, profiles: phone.profiles, host: phone.profile)
            let readonlyPhone = try await desk.pair(.readonly)
            let readonlyWorkspace = WorkspaceClient(api: readonlyPhone.api, profiles: readonlyPhone.profiles, host: readonlyPhone.profile)

            let trialSha = String(repeating: "0", count: 64)
            let trialNowMs = Int64(Date().timeIntervalSince1970 * 1000)
            let trialId = "wft_ios_r2_real"
            try desk.sql(
                """
                BEGIN IMMEDIATE;
                INSERT INTO workflow_trials (
                    trial_id, bot_id, project_id, request_id, request_sha256,
                    status, revision, generation, trigger_profile, policy_epoch,
                    tools_json, tools_sha256, draft_definition_json, initial_state_json,
                    stubs_json, locked_spec_json, locked_spec_sha256, model_calls,
                    created_at, updated_at
                ) VALUES (
                    '\(trialId)', '\(botA)', '\(projectId)', 'req-ios-r2-trial', '\(trialSha)',
                    'passed', 1, 1, 'manual', 1,
                    '{}', '\(trialSha)', '{}', '{}',
                    '{}', '{}', '\(trialSha)', 2,
                    \(trialNowMs), \(trialNowMs)
                );
                INSERT INTO workflow_trial_attempts (
                    trial_id, attempt, input_role, steps_json, behavior_sha256,
                    status, started_at, ended_at
                ) VALUES (
                    '\(trialId)', 1, 'visible', '[]', '\(trialSha)',
                    'passed', \(trialNowMs), \(trialNowMs + 50)
                );
                INSERT INTO workflow_trial_steps (
                    trial_id, attempt, input_role, step_index, step_kind, step_name,
                    evidence_mode, status, input_sha256, output_json, started_at, ended_at
                ) VALUES (
                    '\(trialId)', 1, 'visible', 0, 'check', 'check-step',
                    'real', 'succeeded', '\(trialSha)', '{}', \(trialNowMs), \(trialNowMs + 25)
                );
                COMMIT;
                """
            )
            let trialDetail = try await workspace.workflowTrialDetail(botId: botA, trialId: trialId)
            XCTAssertEqual(trialDetail.trialId, trialId)
            XCTAssertEqual(trialDetail.status, "passed")
            XCTAssertEqual(trialDetail.steps.count, 1)
            XCTAssertEqual(trialDetail.steps.first?.stepIndex, 0)
            XCTAssertEqual(trialDetail.steps.first?.stepName, "check-step")
            XCTAssertEqual(trialDetail.steps.first?.status, "succeeded")
            XCTAssertNil(trialDetail.verifiedTrialReceipt?.botPolicyPins)

            let mobileCtxForTrial = try await phone.profiles.boundRequestContext(for: phone.profile, requireWrite: true)
            let mobileTrialToken = try XCTUnwrap(mobileCtxForTrial.token)
            var trialPostReq = URLRequest(url: desk.baseURL.appendingPathComponent("/api/bots/\(botA)/workflow-trials"))
            trialPostReq.httpMethod = "POST"
            trialPostReq.setValue("Bearer \(mobileTrialToken)", forHTTPHeaderField: "Authorization")
            trialPostReq.setValue("application/json", forHTTPHeaderField: "Content-Type")
            trialPostReq.httpBody = Data("{}".utf8)
            let (_, trialPostResp) = try await URLSession.shared.data(for: trialPostReq)
            XCTAssertEqual((trialPostResp as? HTTPURLResponse)?.statusCode, 403)

            let skillDir = projectDir.appendingPathComponent(".agent-flow/skills/r2-demo", isDirectory: true)
            try FileManager.default.createDirectory(at: skillDir, withIntermediateDirectories: true)
            try "---\nname: r2-demo\ndescription: R2 demo skill\n---\nBody\n".write(
                to: skillDir.appendingPathComponent("SKILL.md"),
                atomically: true,
                encoding: .utf8
            )
            do {
                _ = try await workspace.projectSkillTrust(projectId: projectId)
                XCTFail("Expected mobile GET /api/agent-config/skills to be forbidden on mobile token")
            } catch {
                let eval = ProjectSkillTrustEvaluation.evaluate(trust: nil, isError: true)
                XCTAssertTrue(eval.trustUnavailable)
                XCTAssertTrue(eval.isSlashSkillAllowed("user-skill", source: "user"))
                XCTAssertFalse(eval.isSlashSkillAllowed("r2-demo", source: "project"))
            }
            var ownerSkillReq = URLRequest(url: try XCTUnwrap(URL(string: "\(desk.baseURL.absoluteString)/api/agent-config/skills?projectId=\(projectId)")))
            ownerSkillReq.httpMethod = "GET"
            ownerSkillReq.setValue("Bearer \(desk.token)", forHTTPHeaderField: "Authorization")
            let (ownerSkillData, ownerSkillResp) = try await URLSession.shared.data(for: ownerSkillReq)
            XCTAssertEqual((ownerSkillResp as? HTTPURLResponse)?.statusCode, 200)
            let ownerSkillDto = try JSONDecoder().decode(ProjectSkillListResponseDTO.self, from: ownerSkillData)
            let ownerTrust = try XCTUnwrap(DtoMapper.mapProjectSkillTrust(ownerSkillDto))
            XCTAssertNotNil(ownerTrust.version)
            XCTAssertTrue(ownerTrust.candidates.contains { $0.approval.slug == "r2-demo" })

            let gatedPanel = OverviewPanelModel()
            await gatedPanel.refresh(
                sessionId: "missing-session-r3-fail-closed",
                projectId: projectId,
                hostId: phone.profile.id,
                authContextKey: "r3-fail-closed",
                scope: .standard,
                workspace: workspace,
                liveSurfaceCapabilities: nil,
                schedulesSupported: unsupportedCapabilities.supportsSessionSchedules
            )
            XCTAssertFalse(gatedPanel.schedules.isSupported)
            XCTAssertNil(gatedPanel.schedulesLoadError)

            await assertRefused("없는 대화 예약 조회는 session_not_found 오류", codes: ["session_not_found"]) {
                _ = try await workspace.fetchSessionSchedules(sessionId: "missing-session-r2")
            }

            try await desk.call(
                "POST",
                "/api/sessions/\(sessionId1)/schedule-drafts",
                [
                    "requestId": "ios-r2-draft-1",
                    "title": "아침 점검",
                    "promptMd": "진행 상황을 요약해 줘",
                    "scheduleText": "평일 오전 9시",
                    "timezone": "Asia/Seoul"
                ]
            )

            let draftSnapshot = try await workspace.fetchSessionSchedules(sessionId: sessionId1)
            XCTAssertTrue(draftSnapshot.isSupported)
            XCTAssertTrue(draftSnapshot.canManage)
            XCTAssertEqual(draftSnapshot.drafts.count, 1)
            let draft = try XCTUnwrap(draftSnapshot.drafts.first)
            XCTAssertTrue(draft.isReadyToConfirm)
            XCTAssertEqual(draft.nextRunsMs.count, SessionScheduleDraft.requiredPreviewRunCount)
            XCTAssertEqual(draft.timing?.timezone, "Asia/Seoul")
            XCTAssertEqual(draft.timing?.summaryKo, "평일 09:00")

            for invalidCount in [1, 2] {
                let shortDraft = SessionScheduleDraft(
                    id: draft.id,
                    sessionId: draft.sessionId,
                    revision: draft.revision,
                    state: draft.state,
                    title: draft.title,
                    promptMd: draft.promptMd,
                    timing: draft.timing,
                    nextRunsMs: Array(draft.nextRunsMs.prefix(invalidCount)),
                    autonomy: draft.autonomy,
                    questions: draft.questions
                )
                XCTAssertFalse(shortDraft.isReadyToConfirm)
                do {
                    try await workspace.confirmSessionScheduleDraft(sessionId: sessionId1, draft: shortDraft)
                    XCTFail("Expected invalidInput for nextRunsMs.count == \(invalidCount)")
                } catch DomainError.invalidInput {
                }
            }

            let sessionReducer = ProjectSessionReducer()
            var retryState = ProjectSessionState(
                sessionId: sessionId1,
                projectName: "Nara 3564",
                composerText: "ORIG-A"
            )
            let sentRes = sessionReducer.reduce(state: retryState, intent: .sendMessage)
            retryState = sentRes.state
            let ackRes = sessionReducer.reduce(
                state: retryState,
                intent: .messageSent(sessionId: sessionId1, sentText: "ORIG-A", sendToken: retryState.nextSendToken)
            )
            retryState = ackRes.state
            retryState.isAwaitingReply = false
            retryState = sessionReducer.reduce(state: retryState, intent: .updateComposer("UNSENT-B")).state
            let draftAttachment = ChatAttachmentDraft(
                id: "draft-b-file",
                name: "unsent-b.txt",
                mimeType: "text/plain",
                dataBase64: "ZHI=",
                sizeBytes: 2
            )
            retryState.attachments = [draftAttachment]
            let exhaustedEvent = ProviderFailoverNotification(
                scope: "session",
                reason: "all_exhausted",
                fromProvider: "claude",
                fromAccountLabel: "Claude A",
                toProvider: nil,
                toAccountLabel: nil,
                resetsAt: nil,
                targetId: sessionId1,
                projectId: projectId,
                title: nil,
                body: nil
            )
            let draftModel = ComposerModel(accountId: "acct-draft", provider: "codex", model: "gpt-6-2", label: "Draft Model")
            retryState.selectedModel = draftModel
            retryState = sessionReducer.reduce(
                state: retryState,
                intent: .realtimeFailover(sessionId: sessionId1, event: exhaustedEvent)
            ).state
            XCTAssertEqual(retryState.failoverRetryPayload?.text, "ORIG-A")
            let retryRes = sessionReducer.reduce(state: retryState, intent: .retryFailoverMessage)
            retryState = retryRes.state
            XCTAssertEqual(retryState.composerText, "UNSENT-B")
            XCTAssertEqual(retryState.selectedModel, draftModel)
            if case .postMessage(_, let retriedText, _, let retriedModel, _, _) = retryRes.effects.first {
                XCTAssertEqual(retriedText, "ORIG-A")
                XCTAssertNil(retriedModel)
            } else {
                XCTFail("Expected postMessage retry effect for ORIG-A")
            }
            let retryFail = sessionReducer.reduce(
                state: retryState,
                intent: .sendFailed(sessionId: sessionId1, message: "일시 실패", sendToken: retryState.nextSendToken)
            ).state
            XCTAssertEqual(retryFail.failoverRetryPayload?.text, "ORIG-A")
            XCTAssertNotNil(retryFail.failoverNotice)
            let retryAgain = sessionReducer.reduce(state: retryFail, intent: .retryFailoverMessage)
            let retryAck = sessionReducer.reduce(
                state: retryAgain.state,
                intent: .messageSent(sessionId: sessionId1, sentText: "ORIG-A", sendToken: retryAgain.state.nextSendToken)
            )
            XCTAssertEqual(retryAck.state.composerText, "UNSENT-B")
            XCTAssertEqual(retryAck.state.attachments.map(\.id), ["draft-b-file"])
            XCTAssertEqual(retryAck.state.selectedModel, draftModel)

            var multiFailState = retryAck.state
            multiFailState.composerText = "MSG-B"
            multiFailState.attachments = []
            let sendB = sessionReducer.reduce(state: multiFailState, intent: .sendMessage)
            multiFailState = sessionReducer.reduce(
                state: sendB.state,
                intent: .messageSent(sessionId: sessionId1, sentText: "MSG-B", sendToken: sendB.state.nextSendToken)
            ).state
            multiFailState.messages = [
                ProjectSessionMessage(id: "m-b", clientMessageId: sendB.state.clientMessageIdsBySendToken[sendB.state.nextSendToken], role: .user, content: "MSG-B")
            ]
            multiFailState = sessionReducer.reduce(
                state: multiFailState,
                intent: .realtimeFailover(sessionId: sessionId1, event: exhaustedEvent)
            ).state
            XCTAssertEqual(multiFailState.failoverRetryPayload?.text, "MSG-B")

            var choiceState = multiFailState
            let sendChoice = sessionReducer.reduce(state: choiceState, intent: .submitChoice("CHOICE-B"))
            choiceState = sessionReducer.reduce(
                state: sendChoice.state,
                intent: .messageSent(sessionId: sessionId1, sentText: "CHOICE-B", sendToken: sendChoice.state.nextSendToken)
            ).state
            choiceState.messages = [
                ProjectSessionMessage(id: "m-choice", clientMessageId: sendChoice.state.clientMessageIdsBySendToken[sendChoice.state.nextSendToken], role: .user, content: "CHOICE-B")
            ]
            choiceState = sessionReducer.reduce(
                state: choiceState,
                intent: .realtimeFailover(sessionId: sessionId1, event: exhaustedEvent)
            ).state
            XCTAssertEqual(choiceState.failoverRetryPayload?.text, "CHOICE-B")

            var desktopState = choiceState
            desktopState.messages = [
                ProjectSessionMessage(id: "m-desktop", clientMessageId: "desktop-client-msg", role: .user, content: "DESKTOP-B")
            ]
            desktopState = sessionReducer.reduce(
                state: desktopState,
                intent: .realtimeFailover(sessionId: sessionId1, event: exhaustedEvent)
            ).state
            XCTAssertEqual(desktopState.failoverRetryPayload?.text, "DESKTOP-B")

            var desktopWithAttachment = choiceState
            desktopWithAttachment.messages = [
                ProjectSessionMessage(id: "m-desktop-att", clientMessageId: "desktop-att-msg", role: .user, content: "DESKTOP-ATT", hasAttachments: true)
            ]
            desktopWithAttachment = sessionReducer.reduce(
                state: desktopWithAttachment,
                intent: .realtimeFailover(sessionId: sessionId1, event: exhaustedEvent)
            ).state
            XCTAssertNil(desktopWithAttachment.failoverRetryPayload)

            let errorPanel = OverviewPanelModel()
            await errorPanel.refresh(
                sessionId: sessionId1,
                hostId: phone.profile.id,
                fetchers: OverviewRefreshFetchers(
                    fetchFlow: { .empty(sessionId: sessionId1) },
                    fetchArtifacts: { [] },
                    fetchWorkItems: { [] },
                    fetchDiff: { [] },
                    fetchGitHub: { SessionGitHubLinks(linkedPr: nil, linkedIssue: nil) },
                    fetchSchedules: { throw DomainError.serverRefused(code: "unavailable", message: "일시 오류") }
                )
            )
            XCTAssertNotNil(errorPanel.schedulesLoadError)
            XCTAssertNotNil(errorPanel.loadError)
            await errorPanel.reloadSchedules(
                sessionId: sessionId1,
                hostId: phone.profile.id,
                workspace: workspace,
                isSupported: true
            )
            XCTAssertNil(errorPanel.schedulesLoadError)
            XCTAssertNil(errorPanel.loadError)
            XCTAssertEqual(errorPanel.schedules.drafts.count, 1)

            let staleRefreshTask = Task {
                await errorPanel.refresh(
                    sessionId: sessionId1,
                    hostId: phone.profile.id,
                    fetchers: OverviewRefreshFetchers(
                        fetchFlow: { .empty(sessionId: sessionId1) },
                        fetchArtifacts: { [] },
                        fetchWorkItems: { [] },
                        fetchDiff: { [] },
                        fetchGitHub: { SessionGitHubLinks(linkedPr: nil, linkedIssue: nil) },
                        fetchSchedules: {
                            try await Task.sleep(for: .milliseconds(250))
                            return .empty(sessionId: sessionId1, isSupported: true)
                        }
                    )
                )
            }
            try await Task.sleep(for: .milliseconds(50))
            await errorPanel.reloadSchedules(
                sessionId: sessionId1,
                hostId: phone.profile.id,
                workspace: workspace,
                isSupported: true
            )
            await staleRefreshTask.value
            XCTAssertEqual(errorPanel.schedules.drafts.count, 1)

            let readonlySnapshot = try await readonlyWorkspace.fetchSessionSchedules(sessionId: sessionId1)
            XCTAssertTrue(readonlySnapshot.isSupported)
            XCTAssertFalse(readonlySnapshot.canManage)

            let realtime = LiveDeskRoomRealtimeClient(profileStore: phone.profiles)
            let scheduleCollector = SessionScheduleEventCollector()
            let scheduleStreamTask = Task {
                for await event in realtime.streamSessionEvents(sessionId: sessionId1) {
                    await scheduleCollector.append(event)
                }
            }
            defer { scheduleStreamTask.cancel() }
            try await Task.sleep(for: .milliseconds(300))

            try await workspace.confirmSessionScheduleDraft(sessionId: sessionId1, draft: draft)
            try await desk.wait("session_schedules 실시간 프레임 수신") {
                let events = await scheduleCollector.snapshot()
                return events.contains(.schedulesUpdated(sessionId: sessionId1))
            }

            let activeSnapshot = try await workspace.fetchSessionSchedules(sessionId: sessionId1)
            XCTAssertEqual(activeSnapshot.schedules.count, 1)
            let activeSchedule = try XCTUnwrap(activeSnapshot.schedules.first)
            XCTAssertTrue(activeSchedule.isActive)
            XCTAssertTrue(activeSchedule.canRunNow)
            XCTAssertTrue(activeSchedule.canPause)

            try await desk.call("PATCH", "/api/settings", ["automations": ["enabled": false]])
            let rejectedRun = try await workspace.runSessionScheduleNow(
                sessionId: sessionId1,
                scheduleId: activeSchedule.id,
                expectedRevision: activeSchedule.revision
            )
            let runInfo = try XCTUnwrap(rejectedRun.run)
            XCTAssertTrue(runInfo.isRejectedOrHeld)
            XCTAssertTrue(runInfo.isFailure)
            XCTAssertFalse(runInfo.isSkipped)
            XCTAssertEqual(runInfo.reason, "automations_paused")
            XCTAssertTrue(SessionScheduleReasonCopy.rejectedMessageKo(reason: runInfo.reason).contains("자동화가 일시중지"))

            try await desk.call("PATCH", "/api/settings", ["automations": ["enabled": true]])
            let refreshedBeforePause = try await workspace.fetchSessionSchedules(sessionId: sessionId1)
            let beforePauseSchedule = try XCTUnwrap(refreshedBeforePause.schedules.first)
            XCTAssertEqual(beforePauseSchedule.lastRun?.reason, "automations_paused")
            XCTAssertEqual(beforePauseSchedule.lastRun?.isRejectedOrHeld, true)

            await assertRefused("읽기 전용 기기 예약 일시정지 거절") {
                try await readonlyWorkspace.pauseSessionSchedule(
                    sessionId: sessionId1,
                    scheduleId: beforePauseSchedule.id,
                    expectedRevision: beforePauseSchedule.revision
                )
            }

            try await workspace.pauseSessionSchedule(
                sessionId: sessionId1,
                scheduleId: beforePauseSchedule.id,
                expectedRevision: beforePauseSchedule.revision
            )
            let pausedSnapshot = try await workspace.fetchSessionSchedules(sessionId: sessionId1)
            let pausedSchedule = try XCTUnwrap(pausedSnapshot.schedules.first)
            XCTAssertFalse(pausedSchedule.isActive)
            XCTAssertTrue(pausedSchedule.canResume)

            try await workspace.resumeSessionSchedule(
                sessionId: sessionId1,
                scheduleId: pausedSchedule.id,
                expectedRevision: pausedSchedule.revision
            )
            let resumedSnapshot = try await workspace.fetchSessionSchedules(sessionId: sessionId1)
            XCTAssertEqual(resumedSnapshot.schedules.first?.isActive, true)

            let liveCatalog = try await repo.fetchComposerModelCatalog(for: .session(sessionId1))
            XCTAssertNil(liveCatalog.omitted)

            let decoder = JSONDecoder()
            let partialUnattributedJson = """
            {
              "models": [
                {"accountId": "acc-a", "provider": "provider-a", "model": "model-a", "label": "Model A"},
                {"bad": true},
                {"accountId": "acc-b", "provider": "provider-b", "model": "model-b", "label": "Model B"}
              ]
            }
            """
            let partialUnattributed = try decoder.decode(
                ComposerCatalogDTO.self,
                from: Data(partialUnattributedJson.utf8)
            ).catalog
            XCTAssertEqual(partialUnattributed.models.count, 2)
            let partialOmitted = try XCTUnwrap(partialUnattributed.omitted)
            XCTAssertEqual(partialOmitted.count, 1)
            XCTAssertEqual(partialOmitted.unattributedCount, 1)
            XCTAssertTrue(partialOmitted.byProvider.isEmpty)
            XCTAssertEqual(partialOmitted.reason, ComposerOmittedModelsInfo.unreadableReasonKo)

            let testProviders = ProviderDirectory([
                ProviderEntry(id: ProviderId("provider-a"), displayName: "Provider A"),
                ProviderEntry(id: ProviderId("provider-b"), displayName: "Provider B")
            ], isReceived: true)
            let partialGroups = ComposerModelFormatters.groupedByAccount(
                partialUnattributed.models,
                directory: .unloaded,
                providers: testProviders
            )
            let noticeOnProviderA = ComposerModelSheet.resolvedDroppedNotice(
                models: partialUnattributed.models,
                omittedModels: partialOmitted,
                tab: .provider("provider-a"),
                groups: partialGroups,
                searchText: "",
                providers: testProviders
            )
            XCTAssertEqual(
                noticeOnProviderA,
                "제공자를 알 수 없는 모델 1개를 목록에서 제외했어요 · 응답 형식을 읽지 못했어요"
            )

            let dedupAndSpeculativeJson = """
            {
              "models": [
                {"accountId": "acc-a", "provider": "provider-a", "model": "model-a", "label": "Model A"},
                {"accountId": "acc-b", "provider": "provider-b", "model": "model-b", "label": "Model B"},
                {"accountId": "acc-b1", "provider": "provider-b", "model": "broken-1"},
                {"accountId": "acc-b1", "provider": "provider-b", "model": "broken-1"},
                {"accountId": "acc-b2", "provider": "provider-b", "model": "broken-1"}
              ],
              "omittedCount": 99,
              "skippedCount": 88,
              "droppedCount": 77,
              "omittedReason": "speculative",
              "droppedModels": [{"reason": "speculative"}]
            }
            """
            let dedupCatalog = try decoder.decode(
                ComposerCatalogDTO.self,
                from: Data(dedupAndSpeculativeJson.utf8)
            ).catalog
            XCTAssertEqual(dedupCatalog.models.count, 2)
            let dedupOmitted = try XCTUnwrap(dedupCatalog.omitted)
            XCTAssertEqual(dedupOmitted.count, 2)
            XCTAssertEqual(dedupOmitted.count(forProvider: "provider-a", providers: testProviders), 0)
            XCTAssertEqual(dedupOmitted.count(forProvider: "provider-b", providers: testProviders), 2)
            XCTAssertEqual(dedupOmitted.unattributedCount, 0)
            XCTAssertEqual(dedupOmitted.reason, ComposerOmittedModelsInfo.unreadableReasonKo)
            let dedupGroups = ComposerModelFormatters.groupedByAccount(
                dedupCatalog.models,
                directory: .unloaded,
                providers: testProviders
            )
            XCTAssertNil(
                ComposerModelSheet.resolvedDroppedNotice(
                    models: dedupCatalog.models,
                    omittedModels: dedupOmitted,
                    tab: .provider("provider-a"),
                    groups: dedupGroups,
                    searchText: "",
                    providers: testProviders
                )
            )
            XCTAssertEqual(
                ComposerModelSheet.resolvedDroppedNotice(
                    models: dedupCatalog.models,
                    omittedModels: dedupOmitted,
                    tab: .provider("provider-b"),
                    groups: dedupGroups,
                    searchText: "",
                    providers: testProviders
                ),
                "모델 2개를 목록에서 제외했어요 · 응답 형식을 읽지 못했어요"
            )

            let speculativeOnlyJson = """
            {
              "models": [
                {"accountId": "acc-a", "provider": "provider-a", "model": "model-a", "label": "Model A"}
              ],
              "omittedCount": 5,
              "droppedReason": "ignored"
            }
            """
            let speculativeOnly = try decoder.decode(
                ComposerCatalogDTO.self,
                from: Data(speculativeOnlyJson.utf8)
            ).catalog
            XCTAssertEqual(speculativeOnly.models.count, 1)
            XCTAssertNil(speculativeOnly.omitted)

            let allDroppedJson = """
            {
              "models": [
                {"bad": true},
                {"accountId": "acc-a", "provider": "provider-a", "model": "broken-all"}
              ]
            }
            """
            let allDroppedCatalog = try decoder.decode(
                ComposerCatalogDTO.self,
                from: Data(allDroppedJson.utf8)
            ).catalog
            XCTAssertTrue(allDroppedCatalog.models.isEmpty)
            let allDroppedOmitted = try XCTUnwrap(allDroppedCatalog.omitted)
            XCTAssertEqual(allDroppedOmitted.count, 2)
            XCTAssertTrue(
                ComposerModelSheet.isAllModelsDropped(
                    models: allDroppedCatalog.models,
                    rawDecodedModelCount: allDroppedCatalog.models.count,
                    omittedModels: allDroppedOmitted
                )
            )
            XCTAssertNil(
                ComposerModelSheet.resolvedTab(
                    pickedTab: .favorites,
                    homeTab: nil,
                    groups: [],
                    allModelsDropped: true
                )
            )
            let allDroppedNotice = ComposerModelSheet.resolvedDroppedNotice(
                models: allDroppedCatalog.models,
                rawDecodedModelCount: allDroppedCatalog.models.count,
                omittedModels: allDroppedOmitted,
                tab: nil,
                groups: [],
                searchText: "",
                providers: testProviders
            )
            XCTAssertEqual(
                allDroppedNotice,
                "표시할 수 있는 모델이 없어요 · 모델 2개를 목록에서 제외했어요 · 응답 형식을 읽지 못했어요"
            )

            let hiddenValidWithDroppedJson = """
            {
              "models": [
                {"accountId": "acc-a", "provider": "provider-a", "model": "model-a", "label": "Model A"},
                {"bad": true}
              ]
            }
            """
            let hiddenValidCatalog = try decoder.decode(
                ComposerCatalogDTO.self,
                from: Data(hiddenValidWithDroppedJson.utf8)
            ).catalog
            XCTAssertEqual(hiddenValidCatalog.models.count, 1)
            let hiddenValidOmitted = try XCTUnwrap(hiddenValidCatalog.omitted)
            XCTAssertEqual(hiddenValidOmitted.count, 1)
            let visibleAfterHide = ModelPreferences(hidden: ["provider-a": ["model-a"]])
                .filteringHiddenModels(in: hiddenValidCatalog.models)
            XCTAssertTrue(visibleAfterHide.isEmpty)
            var hiddenLoadState = ComposerModelLoadState()
            hiddenLoadState.beginLoad(scope: nil, target: .session(sessionId1))
            XCTAssertTrue(
                hiddenLoadState.applySuccess(
                    scope: nil,
                    target: .session(sessionId1),
                    models: visibleAfterHide,
                    rawDecodedCount: hiddenValidCatalog.models.count,
                    omitted: hiddenValidOmitted
                )
            )
            XCTAssertEqual(hiddenLoadState.rawDecodedCount, 1)
            let hiddenAllDropped = ComposerModelSheet.isAllModelsDropped(
                models: hiddenLoadState.models,
                rawDecodedModelCount: hiddenLoadState.rawDecodedCount,
                omittedModels: hiddenLoadState.omitted
            )
            XCTAssertFalse(hiddenAllDropped)
            XCTAssertEqual(
                ComposerModelSheet.resolvedTab(
                    pickedTab: .favorites,
                    homeTab: nil,
                    groups: [],
                    allModelsDropped: hiddenAllDropped
                ),
                .favorites
            )
            let hiddenDroppedNotice = ComposerModelSheet.resolvedDroppedNotice(
                models: hiddenLoadState.models,
                rawDecodedModelCount: hiddenLoadState.rawDecodedCount,
                omittedModels: hiddenLoadState.omitted,
                tab: .favorites,
                groups: [],
                searchText: "",
                providers: testProviders
            )
            XCTAssertEqual(
                hiddenDroppedNotice,
                "모델 1개를 목록에서 제외했어요 · 응답 형식을 읽지 못했어요"
            )
            XCTAssertFalse(hiddenDroppedNotice?.contains("표시할 수 있는 모델이 없어요") ?? false)

            for invalidTopLevel in ["[]", "\"bad\"", "{}", "{\"models\":null}", "{\"models\":{}}"] {
                XCTAssertThrowsError(
                    try decoder.decode(ComposerCatalogDTO.self, from: Data(invalidTopLevel.utf8)),
                    "Expected decoding error for \(invalidTopLevel)"
                )
            }

            let noSpeedModel = ComposerModel(
                accountId: "acc-a",
                provider: "provider-a",
                model: "no-speed",
                label: "No Speed",
                serviceTiers: []
            )
            let fastSpeedModel = ComposerModel(
                accountId: "acc-a",
                provider: "provider-a",
                model: "with-speed",
                label: "With Speed",
                serviceTiers: [ModelServiceTier(id: "fast", label: "빠름")]
            )
            XCTAssertNil(
                ComposerModelFormatters.activeModelWithServiceTiers(
                    selection: noSpeedModel,
                    models: [noSpeedModel, fastSpeedModel]
                )
            )
            XCTAssertNotNil(
                ComposerModelFormatters.activeModelWithServiceTiers(
                    selection: fastSpeedModel,
                    models: [noSpeedModel, fastSpeedModel]
                )
            )

            let standardCliSummary = await workspace.cachedCliUpdateSummary(providers: ProviderDirectory())
            if case .available = standardCliSummary {
            } else {
                XCTFail("Expected .available for mobile:standard GET /api/updates, got \(standardCliSummary)")
            }
            let readonlyCliSummary = await readonlyWorkspace.cachedCliUpdateSummary(providers: ProviderDirectory())
            if case .available = readonlyCliSummary {
            } else {
                XCTFail("Expected .available for mobile:readonly GET /api/updates without refresh=1, got \(readonlyCliSummary)")
            }

            let standardCtx = try await phone.profiles.boundRequestContext(for: phone.profile, requireWrite: false)
            let readonlyCtx = try await readonlyPhone.profiles.boundRequestContext(for: readonlyPhone.profile, requireWrite: false)
            let standardToken = try XCTUnwrap(standardCtx.token)
            let readonlyToken = try XCTUnwrap(readonlyCtx.token)

            for (label, token, path) in [
                ("readonly refresh=1", readonlyToken, "/api/updates?refresh=1"),
                ("standard provider update", standardToken, "/api/providers/codex/update"),
                ("readonly provider update", readonlyToken, "/api/providers/codex/update")
            ] {
                let url = try XCTUnwrap(URL(string: desk.baseURL.absoluteString + path))
                var req = URLRequest(url: url)
                req.httpMethod = "GET"
                req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
                let (_, resp) = try await URLSession.shared.data(for: req)
                XCTAssertEqual((resp as? HTTPURLResponse)?.statusCode, 403, "Expected 403 for \(label)")
            }

            stoppedBaseURL = desk.baseURL
            stoppedToken = standardToken
            stoppedProfileId = phone.profile.id

            var summaryGate = ProviderCliUpdateSummaryGate()
            let staleGen = summaryGate.beginLoad(hostId: phone.profile.id)
            summaryGate.invalidate()
            XCTAssertNil(summaryGate.result)
            let freshGen = summaryGate.beginLoad(hostId: phone.profile.id)
            let freshItem = ProviderCliUpdateStatusSummary(
                provider: "codex",
                installed: true,
                currentVersion: "0.179.0",
                latestVersion: "0.179.0",
                checkStatus: .upToDate
            )
            XCTAssertTrue(
                summaryGate.finish(
                    generation: freshGen,
                    hostId: phone.profile.id,
                    pairedGeneration: 1,
                    outcome: .available([freshItem]),
                    currentHostId: phone.profile.id,
                    currentPairedGeneration: 1,
                    isOnline: true
                )
            )
            XCTAssertFalse(
                summaryGate.finish(
                    generation: staleGen,
                    hostId: phone.profile.id,
                    pairedGeneration: 1,
                    outcome: .failed("늦은 실패"),
                    currentHostId: phone.profile.id,
                    currentPairedGeneration: 1,
                    isOnline: true
                )
            )
            XCTAssertEqual(summaryGate.result, .available([freshItem]))

            let healthyState = ConnectionState(
                profiles: [phone.profile],
                activeProfileId: phone.profile.id,
                health: ServerHealth(ok: true, name: "Live", version: "1.0.0", uptimeSec: 1)
            )
            XCTAssertTrue(ProviderCliUpdateSummaryGate.isEffectiveOnline(isOnline: true, connectionState: healthyState))
            XCTAssertFalse(ProviderCliUpdateSummaryGate.isEffectiveOnline(isOnline: false, connectionState: healthyState))
            XCTAssertFalse(
                ProviderCliUpdateSummaryGate.isEffectiveOnline(
                    isOnline: true,
                    connectionState: healthyState,
                    hostLinkPhase: .failed
                )
            )
            var repairState = healthyState
            repairState.requiresRepair = true
            XCTAssertFalse(ProviderCliUpdateSummaryGate.isEffectiveOnline(isOnline: true, connectionState: repairState))

            let connReducer = ConnectionReducer()
            let probe1 = connReducer.reduce(state: healthyState, intent: .checkHealth)
            let gen1 = probe1.state.healthProbeGeneration
            let probe2 = connReducer.reduce(state: probe1.state, intent: .checkHealth)
            let gen2 = probe2.state.healthProbeGeneration
            XCTAssertGreaterThan(gen2, gen1)
            let recovered = connReducer.reduce(
                state: probe2.state,
                intent: .healthChecked(ServerHealth(ok: true, name: "Live", version: "1.0.0", uptimeSec: 2), generation: gen2)
            ).state
            let afterStaleFailure = connReducer.reduce(
                state: recovered,
                intent: .healthFailed("늦은 연결 실패", generation: gen1)
            ).state
            XCTAssertEqual(afterStaleFailure.health?.ok, true)
            XCTAssertNil(afterStaleFailure.errorMessage)

            let afterStaleUnauthorized = connReducer.reduce(
                state: recovered,
                intent: .healthProbeUnauthorized(hostId: phone.profile.id, generation: gen1)
            ).state
            XCTAssertFalse(afterStaleUnauthorized.requiresRepair)
            XCTAssertEqual(afterStaleUnauthorized.health?.ok, true)
            XCTAssertNil(afterStaleUnauthorized.errorMessage)

            let afterWrongHostUnauthorized = connReducer.reduce(
                state: recovered,
                intent: .healthProbeUnauthorized(hostId: "other-host", generation: gen2)
            ).state
            XCTAssertFalse(afterWrongHostUnauthorized.requiresRepair)
            XCTAssertEqual(afterWrongHostUnauthorized.health?.ok, true)

            let afterCurrentUnauthorized = connReducer.reduce(
                state: recovered,
                intent: .healthProbeUnauthorized(hostId: phone.profile.id, generation: gen2)
            ).state
            XCTAssertTrue(afterCurrentUnauthorized.requiresRepair)
            XCTAssertNil(afterCurrentUnauthorized.health)
            XCTAssertGreaterThan(afterCurrentUnauthorized.healthProbeGeneration, gen2)
            XCTAssertFalse(
                ProviderCliUpdateSummaryGate.isEffectiveOnline(
                    isOnline: true,
                    connectionState: afterCurrentUnauthorized
                )
            )

            let initialProbe = connReducer.reduce(
                state: ConnectionState(profiles: [phone.profile], activeProfileId: phone.profile.id),
                intent: .checkHealth
            )
            let initialFailedState = connReducer.reduce(
                state: initialProbe.state,
                intent: .healthFailed("초기 연결 실패", generation: initialProbe.state.healthProbeGeneration)
            ).state
            XCTAssertFalse(
                ProviderCliUpdateSummaryGate.isEffectiveOnline(
                    isOnline: true,
                    connectionState: initialFailedState
                )
            )
            XCTAssertTrue(AppStores.shouldRecheckHealthOnRecovery(initialFailedState))
            var sawInitialResync = false
            var recoveryRecheckCount = 0
            var recoveryRefreshCount = 0
            RootView.handleHostResourcesEvent(
                .reconnected,
                hostId: phone.profile.id,
                sawInitialHostResync: &sawInitialResync,
                sendHostResources: { _ in },
                shouldPoll: true,
                refreshData: { recoveryRefreshCount += 1 },
                recheckHealthIfNeeded: {
                    if AppStores.shouldRecheckHealthOnRecovery(initialFailedState) {
                        recoveryRecheckCount += 1
                    }
                }
            )
            XCTAssertEqual(recoveryRecheckCount, 1)
            XCTAssertTrue(sawInitialResync)
            let recoveryProbe = connReducer.reduce(state: initialFailedState, intent: .checkHealth)
            XCTAssertFalse(AppStores.shouldRecheckHealthOnRecovery(recoveryProbe.state))
            let liveRecoveredHealth = try await phone.profiles.checkHealth(profile: phone.profile)
            let recoveredFromInitialFailure = connReducer.reduce(
                state: recoveryProbe.state,
                intent: .healthChecked(liveRecoveredHealth, generation: recoveryProbe.state.healthProbeGeneration)
            ).state
            XCTAssertEqual(recoveredFromInitialFailure.health?.ok, true)
            XCTAssertTrue(
                ProviderCliUpdateSummaryGate.isEffectiveOnline(
                    isOnline: true,
                    connectionState: recoveredFromInitialFailure
                )
            )
            XCTAssertFalse(AppStores.shouldRecheckHealthOnRecovery(recoveredFromInitialFailure))
            RootView.handleHostResourcesEvent(
                .reconnected,
                hostId: phone.profile.id,
                sawInitialHostResync: &sawInitialResync,
                sendHostResources: { _ in },
                shouldPoll: true,
                refreshData: { recoveryRefreshCount += 1 },
                recheckHealthIfNeeded: { recoveryRecheckCount += 1 }
            )
            XCTAssertEqual(recoveryRefreshCount, 1)

            let revokedPhone = try await desk.pair(.standard)
            let revokedWorkspace = WorkspaceClient(
                api: revokedPhone.api,
                profiles: revokedPhone.profiles,
                host: revokedPhone.profile
            )
            let preRevokeCliSummary = await revokedWorkspace.cachedCliUpdateSummary(providers: ProviderDirectory())
            if case .available = preRevokeCliSummary {
            } else {
                XCTFail("Expected .available before device revocation, got \(preRevokeCliSummary)")
            }
            let revokedCtx = try await revokedPhone.profiles.boundRequestContext(for: revokedPhone.profile, requireWrite: false)
            let revokedToken = try XCTUnwrap(revokedCtx.token)
            var revokeRequest = URLRequest(url: try XCTUnwrap(URL(string: desk.baseURL.absoluteString + "/api/mobile/devices/current")))
            revokeRequest.httpMethod = "DELETE"
            revokeRequest.setValue("Bearer \(revokedToken)", forHTTPHeaderField: "Authorization")
            let (_, revokeResponse) = try await URLSession.shared.data(for: revokeRequest)
            let revokeStatus = (revokeResponse as? HTTPURLResponse)?.statusCode ?? 0
            XCTAssertTrue((200..<300).contains(revokeStatus), "Expected 2xx device revoke, got \(revokeStatus)")
            let postRevokeCliSummary = await revokedWorkspace.cachedCliUpdateSummary(providers: ProviderDirectory())
            XCTAssertEqual(postRevokeCliSummary, .unauthorized)

            var revokedGate = ProviderCliUpdateSummaryGate()
            let revokedGen = revokedGate.beginLoad(hostId: revokedPhone.profile.id)
            XCTAssertTrue(
                revokedGate.finish(
                    generation: revokedGen,
                    hostId: revokedPhone.profile.id,
                    pairedGeneration: 1,
                    outcome: postRevokeCliSummary,
                    currentHostId: revokedPhone.profile.id,
                    currentPairedGeneration: 1,
                    isOnline: true
                )
            )
            XCTAssertEqual(revokedGate.result, .unauthorized)
            let revokedConn = connReducer.reduce(
                state: ConnectionState(
                    profiles: [revokedPhone.profile],
                    activeProfileId: revokedPhone.profile.id,
                    health: ServerHealth(ok: true, name: "Live", version: "1.0.0", uptimeSec: 1)
                ),
                intent: .sessionUnauthorized
            ).state
            XCTAssertTrue(revokedConn.requiresRepair)
            XCTAssertFalse(
                ProviderCliUpdateSummaryGate.isEffectiveOnline(
                    isOnline: true,
                    connectionState: revokedConn
                )
            )
            revokedGate.invalidate(preserveUnauthorized: revokedConn.requiresRepair)
            XCTAssertEqual(revokedGate.result, .unauthorized)
            XCTAssertEqual(
                revokedGate.displayState(isOnline: false, connectionState: revokedConn),
                .unauthorized
            )
            revokedGate.invalidate()
            XCTAssertNil(revokedGate.result)

            let koVoiceLocation = VoiceProcessingLocationNotice.text(for: Locale(identifier: "ko_KR"))
            XCTAssertEqual(koVoiceLocation, "처리 위치: iOS 음성 인식 (기기 내 전용 미설정 · 기기 밖 전송 가능)")
            XCTAssertFalse(koVoiceLocation.contains("한국어 인식을 지원합니다"))
            XCTAssertFalse(koVoiceLocation.contains("한국어를 지원합니다"))
            let koVoiceStatus = VoiceProcessingLocationNotice.deviceStatusNote(
                for: Locale(identifier: "ko_KR"),
                status: .available
            )
            XCTAssertTrue(koVoiceStatus.contains("기기 음성 설정에서 확인"))
            XCTAssertFalse(koVoiceStatus.contains("한국어를 지원합니다"))
            XCTAssertFalse(koVoiceStatus.contains("한국어 인식을 지원합니다"))
            XCTAssertEqual(VoiceProcessingLocationNotice.deviceSpeechServiceStatus(), .unverified)

            let localCliSlice = ProviderFailoverSlice(
                provider: ProviderId("local-cli"),
                providerName: "Local CLI",
                usesLogin: false,
                capabilities: .allDisabled,
                hasReportedCapabilities: true
            )
            XCTAssertFalse(AccountManagementPolicy.canAddAccount(localCliSlice, multiAccountLoginAvailable: true))

            let liveSessionDetail = try await repo.fetchSessionDetail(sessionId: sessionId1)
            XCTAssertEqual(liveSessionDetail.session.id, sessionId1)
            XCTAssertTrue(liveSessionDetail.activityCards.isEmpty)

            let rawActivityCard = SessionActivityCard(
                id: "b3-raw-1",
                kind: .command,
                title: "echo api_key=docs-example-value",
                detail: #"password="correct horse battery""#
            )
            XCTAssertFalse(rawActivityCard.hasRedaction)
            XCTAssertEqual(rawActivityCard.title, "echo api_key=docs-example-value")
            XCTAssertEqual(rawActivityCard.detail, #"password="correct horse battery""#)

            let redactedActivityCard = SessionActivityCard(
                id: "b3-redacted-1",
                kind: .fileChange,
                title: "Sources/App.swift",
                detail: "token=[REDACTED sha256:0123456789ab]"
            )
            XCTAssertTrue(redactedActivityCard.hasRedaction)
            XCTAssertEqual(redactedActivityCard.detail, "token=[REDACTED sha256:0123456789ab]")

            let privacyRows = PrivacySettingsModel.buildPermissionRows(
                notifications: .granted,
                microphone: .denied,
                camera: .prompt,
                canOpenAppSettings: true
            )
            XCTAssertEqual(privacyRows.count, 7)
            XCTAssertTrue(privacyRows.first(where: { $0.id == "notifications" })?.canOpenAppSettings == true)
            XCTAssertFalse(privacyRows.first(where: { $0.id == "host_accessibility" })?.canOpenAppSettings == true)
            let privacyPreview = PrivacySettingsModel.buildRedactedDiagnosticsPreview(
                connected: true,
                scopeRawValue: phone.profile.scope.rawValue,
                permissions: privacyRows
            )
            XCTAssertTrue(privacyPreview.contains("\"redacted\" : true"))
            XCTAssertTrue(privacyPreview.contains("\"autoSent\" : false"))
            XCTAssertTrue(PrivacySettingsModel.shouldRefreshPermissions(permissionsExpanded: true, previewOpen: false))
            XCTAssertFalse(PrivacySettingsModel.shouldRefreshPermissions(permissionsExpanded: false, previewOpen: false))

            XCTAssertEqual(
                FirstProjectEmptyGuideCopy.subtitle(requiresRepair: false, isOffline: false, isReadonly: false),
                "프로젝트마다 대화와 작업이 따로 모여요."
            )
            XCTAssertEqual(
                FirstProjectEmptyGuideCopy.subtitle(requiresRepair: true, isOffline: false, isReadonly: false),
                "연결을 다시 확인하면 첫 프로젝트를 추가할 수 있어요."
            )
            XCTAssertEqual(
                FirstProjectEmptyGuideCopy.subtitle(requiresRepair: false, isOffline: true, isReadonly: false),
                "컴퓨터가 연결되면 첫 프로젝트를 추가할 수 있어요."
            )
            XCTAssertEqual(
                FirstProjectEmptyGuideCopy.subtitle(requiresRepair: false, isOffline: false, isReadonly: true),
                "보기만 권한에서는 프로젝트를 추가할 수 없어요."
            )
            XCTAssertTrue(FirstProjectEmptyGuideCopy.canShowActions(canEditWorkspace: true, isLoading: false))
            XCTAssertFalse(FirstProjectEmptyGuideCopy.canShowActions(canEditWorkspace: false, isLoading: false))
            XCTAssertFalse(FirstProjectEmptyGuideCopy.canShowActions(canEditWorkspace: true, isLoading: true))
            XCTAssertFalse(FirstProjectEmptyGuideCopy.canShowActions(canEditWorkspace: true, isLoading: false, isOffline: true))
            XCTAssertFalse(FirstProjectEmptyGuideCopy.canShowActions(canEditWorkspace: true, isLoading: false, isOffline: false, hasProjectsStore: false))
            let healthyConn = ConnectionState(
                profiles: [phone.profile],
                activeProfileId: phone.profile.id,
                health: ServerHealth(ok: true, name: "Live", version: "1.0.0", uptimeSec: 1)
            )
            XCTAssertFalse(healthyConn.isHealthOffline)
            XCTAssertTrue(healthyConn.canEditWorkspace)
            XCTAssertTrue(healthyConn.canEditWorkspaceOnline(isHostReachableOnline: true))
            XCTAssertFalse(healthyConn.canEditWorkspaceOnline(isHostReachableOnline: false))
            XCTAssertFalse(
                ProjectChooser.canAddProject(
                    connectionState: healthyConn,
                    isHostReachableOnline: false,
                    isLoading: false
                )
            )
            XCTAssertTrue(
                ProjectChooser.canAddProject(
                    connectionState: healthyConn,
                    isHostReachableOnline: true,
                    isLoading: false
                )
            )
            XCTAssertFalse(
                AddProjectForm.canSubmitProjectAdd(
                    connectionState: healthyConn,
                    isHostReachableOnline: false
                )
            )
            XCTAssertTrue(
                AddProjectForm.canSubmitProjectAdd(
                    connectionState: healthyConn,
                    isHostReachableOnline: true
                )
            )
            XCTAssertFalse(
                BriefingView.canOpenProjectChooser(
                    isConnected: true,
                    hasProjectsStore: true,
                    hasSelectableProjects: false,
                    hasSelectedProject: false,
                    isHostReachableOnline: false
                )
            )
            XCTAssertTrue(
                BriefingView.canOpenProjectChooser(
                    isConnected: true,
                    hasProjectsStore: true,
                    hasSelectableProjects: true,
                    hasSelectedProject: false,
                    isHostReachableOnline: false
                )
            )
            XCTAssertFalse(FirstProjectEmptyGuideCopy.isOffline(connectionState: healthyConn, isHostReachableOnline: true))
            XCTAssertTrue(FirstProjectEmptyGuideCopy.isOffline(connectionState: healthyConn, isHostReachableOnline: false))

            let navRouter = AppRouter()
            navRouter.homePath = [
                .projectSession(
                    projectId: projectId,
                    sessionId: sessionId1,
                    projectName: "Nara 3564",
                    initialTitle: "승인 대기 대화"
                )
            ]
            navRouter.selectedTab = .projects
            navRouter.startWithoutProject()
            XCTAssertEqual(navRouter.selectedTab, .home)
            XCTAssertTrue(navRouter.homePath.isEmpty)

            XCTAssertTrue(BotLiveRunView.canMutateBotControl(scope: .standard, estopActive: false, requiresRepair: false))
            XCTAssertFalse(BotLiveRunView.canMutateBotControl(scope: .readonly, estopActive: false, requiresRepair: false))
            XCTAssertFalse(BotLiveRunView.canMutateBotControl(scope: .standard, estopActive: true, requiresRepair: false))
            XCTAssertFalse(BotLiveRunView.canMutateBotControl(scope: .standard, estopActive: false, requiresRepair: true))
            XCTAssertFalse(BotLiveRunView.shouldDismissPendingBotAlerts(scope: .standard, estopActive: false, requiresRepair: false))
            XCTAssertTrue(BotLiveRunView.shouldDismissPendingBotAlerts(scope: .standard, estopActive: false, requiresRepair: true))
            XCTAssertTrue(BotLiveRunView.shouldDismissPendingBotAlerts(scope: .readonly, estopActive: false, requiresRepair: false))
            XCTAssertTrue(BotLiveRunView.shouldDismissPendingBotAlerts(scope: .standard, estopActive: true, requiresRepair: false))

            let permBotId = try await desk.makeBot("b3-perm-bot")
            let roPermPhone = try await desk.pair(.readonly)
            let roPermRepo = roPermPhone.repository()
            let spoofRoPhone = try await desk.pair(.readonly, shownAs: .standard)
            let spoofRoRepo = spoofRoPhone.repository()
            let revokedPermRepo = revokedPhone.repository()

            do {
                _ = try await roPermRepo.toggleBotState(botId: permBotId, active: false)
                XCTFail("Expected readonly local refusal for toggleBotState")
            } catch DomainError.serverRefused(let code, _) {
                XCTAssertEqual(code, "mobile_readonly")
            }
            do {
                _ = try await spoofRoRepo.toggleBotState(botId: permBotId, active: false)
                XCTFail("Expected real server 403 for spoofed readonly toggleBotState")
            } catch DomainError.actionForbiddenOnMobile {
            } catch DomainError.serverRefused(let code, _) {
                XCTAssertTrue(["403", "forbidden", "mobile_readonly", "readonly_forbidden"].contains(code.lowercased()), "unexpected code: \(code)")
            }
            do {
                try await spoofRoRepo.deleteBot(botId: permBotId)
                XCTFail("Expected real server 403 for spoofed readonly deleteBot")
            } catch DomainError.actionForbiddenOnMobile {
            } catch DomainError.serverRefused(let code, _) {
                XCTAssertTrue(["403", "forbidden", "mobile_readonly", "readonly_forbidden"].contains(code.lowercased()), "unexpected code: \(code)")
            }
            do {
                _ = try await revokedPermRepo.toggleBotState(botId: permBotId, active: false)
                XCTFail("Expected real server 401 for revoked token toggleBotState")
            } catch DomainError.unauthorized {
            }
            do {
                try await revokedPermRepo.deleteBot(botId: permBotId)
                XCTFail("Expected real server 401 for revoked token deleteBot")
            } catch DomainError.unauthorized {
            }
            let pausedBot = try await repo.toggleBotState(botId: permBotId, active: false)
            XCTAssertEqual(pausedBot.state, .paused)
            let resumedBot = try await repo.toggleBotState(botId: permBotId, active: true)
            XCTAssertNotEqual(resumedBot.state, .paused)
            try await repo.deleteBot(botId: permBotId)

            let permProjectDir = desk.homeDir.appendingPathComponent("proj-b3-perm", isDirectory: true)
            try FileManager.default.createDirectory(at: permProjectDir, withIntermediateDirectories: true)
            let rawSpoofRoToken = await spoofRoPhone.profiles.bearerToken(for: spoofRoPhone.profile.id)
            let spoofRoToken = try XCTUnwrap(rawSpoofRoToken)
            func postProjectStatus(token: String, name: String, path: String) async throws -> Int {
                var req = URLRequest(url: try XCTUnwrap(URL(string: desk.baseURL.absoluteString + "/api/projects")))
                req.httpMethod = "POST"
                req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
                req.setValue("application/json", forHTTPHeaderField: "Content-Type")
                req.httpBody = try JSONSerialization.data(withJSONObject: ["name": name, "path": path])
                let (_, resp) = try await URLSession.shared.data(for: req)
                return (resp as? HTTPURLResponse)?.statusCode ?? 0
            }
            let roProjStatus = try await postProjectStatus(token: spoofRoToken, name: "RO Blocked", path: permProjectDir.path)
            XCTAssertEqual(roProjStatus, 403)
            let revokedProjStatus = try await postProjectStatus(token: revokedToken, name: "Revoked Blocked", path: permProjectDir.path)
            XCTAssertEqual(revokedProjStatus, 401)
            let stdProjStatus = try await postProjectStatus(token: standardToken, name: "Std Added", path: permProjectDir.path)
            XCTAssertTrue((200..<300).contains(stdProjStatus), "Expected 2xx project create, got \(stdProjStatus)")

            _ = try await repo.engageEstop(reason: "ios-3564-test")
            let estop = try await repo.fetchEstopState()
            XCTAssertTrue(estop.active)
            XCTAssertFalse(MobileBotActionGate.canMutateRoom(scope: .standard, estopActive: estop.active))
        }

        if let stoppedBaseURL, let stoppedToken, let stoppedProfileId {
            let offlineApi = AgentFlowAPIClient()
            let offlineProfiles = RemoteProfileStore(tokenStore: RealServerTokenStore(), apiClient: offlineApi)
            let stoppedProfile = RemoteHostProfile(
                id: stoppedProfileId,
                label: "Stopped Live",
                baseURL: stoppedBaseURL,
                scope: .standard
            )
            try await offlineProfiles.saveProfile(stoppedProfile, bearerToken: stoppedToken)
            _ = try await offlineProfiles.selectProfile(id: stoppedProfile.id)
            let offlineWorkspace = WorkspaceClient(api: offlineApi, profiles: offlineProfiles, host: stoppedProfile)
            let offlineSummary = await offlineWorkspace.cachedCliUpdateSummary(providers: ProviderDirectory())
            if case .failed = offlineSummary {
            } else {
                XCTFail("Expected .failed when real server is stopped, got \(offlineSummary)")
            }
            let reducer = ConnectionReducer()
            let probe = reducer.reduce(
                state: ConnectionState(profiles: [stoppedProfile], activeProfileId: stoppedProfile.id),
                intent: .checkHealth
            )
            do {
                _ = try await offlineProfiles.checkHealth(profile: stoppedProfile)
                XCTFail("Expected checkHealth to fail after real server stopped")
            } catch {
                let offlineState = reducer.reduce(
                    state: probe.state,
                    intent: .healthFailed(
                        (error as? DomainError)?.userFacingMessageKo ?? "연결 실패",
                        generation: probe.state.healthProbeGeneration
                    )
                ).state
                XCTAssertFalse(
                    ProviderCliUpdateSummaryGate.isEffectiveOnline(
                        isOnline: true,
                        connectionState: offlineState
                    )
                )
                XCTAssertNil(offlineState.health)
                XCTAssertTrue(offlineState.isHealthOffline)
                XCTAssertFalse(offlineState.canEditWorkspace)
                XCTAssertTrue(FirstProjectEmptyGuideCopy.isOffline(connectionState: offlineState))
                XCTAssertFalse(
                    FirstProjectEmptyGuideCopy.canShowActions(
                        canEditWorkspace: offlineState.canEditWorkspace,
                        isLoading: false,
                        isOffline: FirstProjectEmptyGuideCopy.isOffline(connectionState: offlineState)
                    )
                )
                XCTAssertEqual(
                    FirstProjectEmptyGuideCopy.subtitle(
                        requiresRepair: offlineState.requiresRepair,
                        isOffline: FirstProjectEmptyGuideCopy.isOffline(connectionState: offlineState),
                        isReadonly: false
                    ),
                    "컴퓨터가 연결되면 첫 프로젝트를 추가할 수 있어요."
                )
            }
            try await offlineProfiles.deleteProfile(id: stoppedProfile.id)
        }
    }
}
#endif
