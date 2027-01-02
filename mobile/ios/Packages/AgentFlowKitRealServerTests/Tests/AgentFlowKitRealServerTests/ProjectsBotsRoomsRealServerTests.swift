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

            let workspace = WorkspaceClient(api: phone.api, profiles: phone.profiles, host: phone.profile)
            let readonlyPhone = try await desk.pair(.readonly)
            let readonlyWorkspace = WorkspaceClient(api: readonlyPhone.api, profiles: readonlyPhone.profiles, host: readonlyPhone.profile)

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
