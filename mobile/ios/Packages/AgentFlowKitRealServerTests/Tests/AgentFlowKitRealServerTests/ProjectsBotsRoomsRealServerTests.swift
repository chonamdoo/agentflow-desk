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
            let unsupportedCapabilities = PhaseBServerCapabilities.resolve(schema: 1, items: [:])
            XCTAssertFalse(unsupportedCapabilities.supportsSessionSchedules)

            let workspace = WorkspaceClient(api: phone.api, profiles: phone.profiles, host: phone.profile)
            let readonlyPhone = try await desk.pair(.readonly)
            let readonlyWorkspace = WorkspaceClient(api: readonlyPhone.api, profiles: readonlyPhone.profiles, host: readonlyPhone.profile)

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

            _ = try await repo.engageEstop(reason: "ios-3564-test")
            let estop = try await repo.fetchEstopState()
            XCTAssertTrue(estop.active)
            XCTAssertFalse(MobileBotActionGate.canMutateRoom(scope: .standard, estopActive: estop.active))
        }
    }
}
#endif
