#if os(macOS)
@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Factory
import Foundation
import XCTest

private actor ResyncEventCollector {
    private var items: [DeskRoomEvent] = []

    func append(_ event: DeskRoomEvent) {
        items.append(event)
    }

    func snapshot() -> [DeskRoomEvent] {
        items
    }
}

@MainActor
final class RealtimeResyncRealServerTests: XCTestCase {
    func testOpenRoomStreamEmitsResyncWhenServerReportsEventGap() async throws {
        try await LiveDesk.run { desk in
            let binDir = desk.homeDir.appendingPathComponent("bin", isDirectory: true)
            try FileManager.default.createDirectory(at: binDir, withIntermediateDirectories: true)
            let scriptURL = binDir.appendingPathComponent("claude")
            let script = """
            #!/bin/sh
            case "$*" in *--no-session-persistence*) exit 0 ;; esac
            IFS= read -r first || first=
            printf '%s\\n' '{"type":"result","subtype":"success","result":"done","session_id":"cl-1"}'
            """
            try Data((script + "\n").utf8).write(to: scriptURL)
            try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: scriptURL.path)

            try await desk.call(
                "PATCH",
                "/api/settings",
                ["providers": ["allowlist": [["provider": "claude", "account": "default", "model": "claude-test-model"]]]]
            )
            let botA = try await desk.makeBot("bot-a")
            let botB = try await desk.makeBot("bot-b")
            try await desk.call(
                "POST",
                "/api/bots/rooms",
                ["roomId": "room-1", "name": "점검 방", "mode": "standup", "memberBotIds": [botA, botB]]
            )

            let phone = try await desk.pair(.standard)
            let repo = phone.repository()
            let realtime = LiveDeskRoomRealtimeClient(profileStore: phone.profiles)
            let collector = ResyncEventCollector()

            let streamTask = Task {
                for await event in realtime.streamRoomEvents(roomId: "room-1") {
                    await collector.append(event)
                }
            }
            defer { streamTask.cancel() }

            try await Task.sleep(for: .milliseconds(300))
            try await desk.call("POST", "/api/bots/rooms/room-1/messages", ["content": "첫 메시지"])

            try await desk.wait("첫 메시지 실시간 수신") {
                let events = await collector.snapshot()
                return events.contains { event in
                    if case .roomMessage(let roomId, _, _, _, let message) = event {
                        return roomId == "room-1" && message.content == "첫 메시지"
                    }
                    return false
                }
            }

            var lastHead = ""
            var quietSince = Date()
            try await desk.wait("events 정숙 대기") {
                let now = try desk.sql("SELECT COALESCE(MAX(seq), 0) FROM events;")
                if now != lastHead {
                    lastHead = now
                    quietSince = Date()
                }
                return Date().timeIntervalSince(quietSince) >= 1.0
            }

            try desk.sql(
                """
                BEGIN IMMEDIATE;
                INSERT INTO p4_room_messages (msg_id, room_id, chain_id, origin_class, author_ref, taint, body_ref, body_text, body_sha256, envelope_xml, created_at, seq_order)
                SELECT 'resync-missed', 'room-1', NULL, 'owner', 'owner', 0, 'msg:resync-missed', '지워진 알림의 말', '', NULL, CAST(strftime('%s', 'now') AS INTEGER) * 1000, MAX(seq_order) + 1 FROM p4_room_messages WHERE room_id = 'room-1';
                INSERT INTO events (type, payload, ts) VALUES ('resync.pruned', '{}', '2026-01-01T00:00:00Z');
                INSERT INTO events (type, payload, ts) VALUES ('resync.kept', '{}', '2026-01-01T00:00:00Z');
                DELETE FROM events WHERE seq < (SELECT MAX(seq) FROM events);
                COMMIT;
                """
            )

            try await desk.wait("서버 resync 프레임 수신") {
                let events = await collector.snapshot()
                return events.contains { event in
                    if case .resync(let roomId) = event {
                        return roomId == "room-1"
                    }
                    return false
                }
            }

            let recovered = try await repo.fetchRoomDetail(roomId: "room-1")
            XCTAssertTrue(recovered.messages.contains { $0.content == "지워진 알림의 말" })
        }
    }

    func testWorkspaceStreamReceivesLiveServerMutationAndResyncOnReconnect() async throws {
        try await LiveDesk.run { desk in
            let phone = try await desk.pair(.standard)
            PushTokenCenter.shared.update(deviceToken: Data([0xab, 0xcd]))
            Container.shared.manager.reset()
            Scope.singleton.reset()
            Container.shared.apiClient.register { phone.api }
            Container.shared.remoteProfileStore.register { phone.profiles }
            Container.shared.biometricSigner.register { RealServerStubSigner() }
            defer {
                Container.shared.manager.reset()
                Scope.singleton.reset()
            }

            let stores = AppStores(receivesSystemNotifications: false)
            stores.connection.send(
                .loaded(
                    profiles: [phone.profile],
                    activeId: phone.profile.id,
                    vpn: VpnInterfaceStatus(isConnected: true, hasUtunInterface: false, tailscaleIPv4: nil, interfaceNames: [])
                )
            )
            try await desk.wait("연결 프로필 로드 완료") {
                stores.connection.state.activeProfile != nil
            }

            let initialToken = stores.realtimeSignals.snapshot.botMemoryRevision
            let streamTask = Task { @MainActor in
                for await event in stores.roomRealtimeClient.streamWorkspaceEvents() {
                    stores.handleWorkspaceRealtimeEvent(event)
                }
            }
            defer { streamTask.cancel() }

            try await desk.wait("초기 resync가 AppStores 실시간 신호를 갱신") {
                stores.realtimeSignals.snapshot.botMemoryRevision != initialToken
            }

            let botId = try await desk.makeBot("ws-sync-bot")
            let memoryClient = LiveBotDashboardMemoryClient(api: phone.api, profileStore: phone.profiles)
            let memoryVM = BotDashboardMemoryViewModel()
            await memoryVM.loadAll(
                botId: botId,
                hostId: phone.profile.id,
                authContextKey: "\(phone.profile.id):0:standard:1",
                canMutate: true,
                mutationDisabledReason: nil,
                client: memoryClient
            )
            XCTAssertTrue(memoryVM.memoryNotes.isEmpty)

            let memoryBefore = stores.realtimeSignals.snapshot.botMemoryToken(for: botId)

            try await desk.call(
                "POST",
                "/api/bots/\(botId)/memory",
                ["noteId": "n-ws-sync-1", "title": "실시간 기억", "body": "실시간 기억 갱신 테스트"]
            )

            try await desk.wait("실서버 bot.memory 이벤트가 AppStores 신호를 갱신") {
                stores.realtimeSignals.snapshot.botMemoryToken(for: botId) != memoryBefore
            }

            await memoryVM.reloadMemory(client: memoryClient, recallClient: nil)
            XCTAssertTrue(memoryVM.memoryNotes.contains { $0.title == "실시간 기억" })

            streamTask.cancel()
            let tokenBeforeReconnect = stores.realtimeSignals.snapshot.botMemoryToken(for: botId)
            try await desk.call(
                "POST",
                "/api/bots/\(botId)/memory",
                ["noteId": "n-ws-sync-2", "title": "재연결 기억", "body": "재연결 resync 갱신 테스트"]
            )

            let reconnectTask = Task { @MainActor in
                for await event in stores.roomRealtimeClient.streamWorkspaceEvents() {
                    stores.handleWorkspaceRealtimeEvent(event)
                }
            }
            defer { reconnectTask.cancel() }

            try await desk.wait("재연결 resync가 AppStores 신호를 다시 갱신") {
                stores.realtimeSignals.snapshot.botMemoryToken(for: botId) != tokenBeforeReconnect
            }

            await memoryVM.reloadMemory(client: memoryClient, recallClient: nil)
            XCTAssertTrue(memoryVM.memoryNotes.contains { $0.title == "재연결 기억" })
        }
    }
}
#endif
