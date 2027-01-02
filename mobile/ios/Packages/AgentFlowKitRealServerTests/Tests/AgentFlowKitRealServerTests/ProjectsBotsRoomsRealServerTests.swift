#if os(macOS)
@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Factory
import Foundation
import XCTest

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

            try await desk.wait("첫 대화 완료 후 편집") {
                let room = try await repo.loadRoom(roomId: createdRoom.id).room
                return room.isCompleted || room.isHalted
            }
            let opening = try await repo.loadRoom(roomId: createdRoom.id).room
            let second = try await desk.pair(.standard)
            let updatedRoom = try await second.repository().updateRoom(
                roomId: createdRoom.id,
                name: "Nara 4봇 점검실 (확장)",
                botIds: botIds,
                mode: "pipeline",
                maxHops: 4,
                coordinatorBotId: botA,
                turnSeq: opening.turnSeq
            )
            XCTAssertEqual(updatedRoom.name, "Nara 4봇 점검실 (확장)")
            XCTAssertEqual(Set(updatedRoom.members), Set(botIds))
            XCTAssertGreaterThan(updatedRoom.turnSeq, opening.turnSeq)
            await assertRefused("오래된 구성원 교체", codes: ["turn_seq_conflict"]) {
                _ = try await repo.updateRoom(
                    roomId: createdRoom.id, name: nil, botIds: Array(botIds.prefix(2)), mode: nil,
                    maxHops: nil, coordinatorBotId: nil, turnSeq: opening.turnSeq
                )
            }
            let afterConflict = try await repo.loadRoom(roomId: createdRoom.id).room
            XCTAssertEqual(Set(afterConflict.members), Set(botIds))
            XCTAssertEqual(afterConflict.turnSeq, updatedRoom.turnSeq)
            Container.shared.manager.reset()
            Scope.singleton.reset()
            defer {
                Container.shared.manager.reset()
                Scope.singleton.reset()
            }
            Container.shared.apiClient.register { phone.api }
            Container.shared.remoteProfileStore.register { phone.profiles }
            Container.shared.biometricSigner.register { RealServerStubSigner() }
            let stores = AppStores(receivesSystemNotifications: false)
            let detail = stores.roomDetail
            detail.send(.open(roomId: createdRoom.id))
            try await desk.wait("편집할 그룹 로드") { detail.state.room?.turnSeq == afterConflict.turnSeq }
            let request = UUID()
            detail.send(.readMembers(roomId: createdRoom.id, request: request))
            try await desk.wait("편집 원본") { detail.state.memberRead?.source != nil }
            let draft = try XCTUnwrap(detail.state.memberRead?.source)
            XCTAssertEqual(Set(draft.members), Set(botIds))
            let selected = Array(botIds.prefix(3))
            detail.send(.updateMembers(name: draft.name, botIds: selected, mode: draft.mode, request: request))
            XCTAssertTrue(detail.state.isUpdatingMembers)
            detail.send(.closeMembers(request: request))
            try await desk.wait("편집창 닫은 후 저장") { !detail.state.isUpdatingMembers && detail.state.room?.members.count == selected.count }
            let saved = try await second.repository().loadRoom(roomId: createdRoom.id).room
            XCTAssertEqual(Set(saved.members), Set(selected))
            XCTAssertEqual(saved.turnSeq, draft.turnSeq + 1)
            XCTAssertNil(detail.state.errorMessage)
            XCTAssertNil(detail.state.memberRead)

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

            _ = try await repo.engageEstop(reason: "ios-3564-test")
            let estop = try await repo.fetchEstopState()
            XCTAssertTrue(estop.active)
            XCTAssertFalse(MobileBotActionGate.canMutateRoom(scope: .standard, estopActive: estop.active))
        }
    }
}
#endif
