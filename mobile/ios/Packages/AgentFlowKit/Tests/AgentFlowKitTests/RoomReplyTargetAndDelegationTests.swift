@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import SwiftUI
import XCTest
#if os(macOS)
import AppKit
#endif

private final class RoomReplyMockURLProtocol: URLProtocol, @unchecked Sendable {
    private static let lock = NSLock()
    nonisolated(unsafe) private static var handler: ((URLRequest) throws -> (HTTPURLResponse, Data))?
    nonisolated(unsafe) private static var recorded: [URLRequest] = []

    static func configure(_ block: @escaping (URLRequest) throws -> (HTTPURLResponse, Data)) {
        lock.lock()
        handler = block
        recorded = []
        lock.unlock()
    }

    static func requests() -> [URLRequest] {
        lock.lock()
        defer { lock.unlock() }
        return recorded
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        Self.lock.lock()
        Self.recorded.append(request)
        let active = Self.handler
        Self.lock.unlock()

        guard let active else {
            client?.urlProtocol(self, didFailWithError: URLError(.badURL))
            return
        }
        do {
            let (response, data) = try active(request)
            client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
            client?.urlProtocol(self, didLoad: data)
            client?.urlProtocolDidFinishLoading(self)
        } catch {
            client?.urlProtocol(self, didFailWithError: error)
        }
    }

    override func stopLoading() {}
}

private final class RoomReplyTokenStore: SecureTokenStore, @unchecked Sendable {
    private var storage: [String: String] = [:]
    func saveToken(_ token: String, forKey key: String) throws { storage[key] = token }
    func loadToken(forKey key: String) -> String? { storage[key] }
    func deleteToken(forKey key: String) { storage.removeValue(forKey: key) }
}

private final class RoomReplySigner: BiometricSigner, @unchecked Sendable {
    func existingPublicKey() -> String? { "pub" }
    func createKeyIfNeeded() throws -> String { "pub" }
    func sign(payload: String, reason: String) async -> Result<String, DomainError> { .success("sig") }
}

private actor RecordingRoomBotRepository: BotRepository {
    var sentReplyTargets: [RoomReplyTarget?] = []

    func fetchBots() async throws -> [BotSummary] { [] }
    func fetchRooms() async throws -> [RoomSummary] { [] }
    func fetchDeliverables(botId: String) async throws -> [DeliverableReceipt] { [] }
    func fetchRunDiff(runId: String) async throws -> [DiffFile] { [] }
    func sendBotPrompt(botId: String, prompt: String, model: ComposerModel?) async throws -> String? { nil }
    func submitGenUi(botId: String, blockId: String, values: [String: String]) async throws -> GenUiSubmission {
        GenUiSubmission(blockId: blockId, approvalId: "ap-1", cardId: nil)
    }

    func sendRoomMessage(
        roomId: String,
        content: String,
        turnSeq: Int?,
        targetBotId: String?,
        attachments: [ChatAttachmentDraft],
        sendMode: RoomSendMode?,
        resume: Bool,
        deepDrill: Bool?,
        replyTarget: RoomReplyTarget?
    ) async throws -> RoomSummary {
        sentReplyTargets.append(replyTarget)
        return RoomSummary(
            id: roomId,
            name: "기획 룸",
            mode: "coordinator",
            state: "ACTIVE",
            memberCount: 2,
            maxHops: 6,
            members: ["bot-a", "bot-b"],
            workspacePath: "/tmp/desk-workspaces/rooms/\(roomId)",
            workspaceLabel: "기획-룸"
        )
    }
}

final class RoomReplyTargetAndDelegationTests: XCTestCase {
    private func makeRepo(scope: MobileScope = .standard) async throws -> LiveAgentFlowRepository {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [RoomReplyMockURLProtocol.self]
        let session = URLSession(configuration: config)
        let apiClient = AgentFlowAPIClient(session: session)
        let profileStore = RemoteProfileStore(tokenStore: RoomReplyTokenStore(), apiClient: apiClient)
        let profile = RemoteHostProfile(
            id: "https://desk.tail.ts.net",
            label: "Desk",
            baseURL: try XCTUnwrap(URL(string: "https://desk.tail.ts.net")),
            scope: scope
        )
        try await profileStore.saveProfile(profile, bearerToken: "tok_room_reply")
        _ = try await profileStore.selectProfile(id: profile.id)
        return LiveAgentFlowRepository(apiClient: apiClient, profileStore: profileStore, signer: RoomReplySigner())
    }

    private func readBody(_ request: URLRequest) -> Data {
        if let body = request.httpBody { return body }
        guard let stream = request.httpBodyStream else { return Data() }
        stream.open()
        defer { stream.close() }
        var data = Data()
        var buffer = [UInt8](repeating: 0, count: 4096)
        while stream.hasBytesAvailable {
            let count = stream.read(&buffer, maxLength: buffer.count)
            if count > 0 { data.append(buffer, count: count) } else { break }
        }
        return data
    }

    func testRoomReplyTargetPayloadEncodingForBotAllAndAuto() throws {
        let encoder = JSONEncoder()

        let scope = String(repeating: "b", count: 64)
        let botDTO = SendRoomMessageRequestDTO(
            content: "설계 검토 부탁", roomSendScope: scope,
            replyTarget: .bot(botId: "bot-arch", displayName: "설계 봇")
        )
        let botJson = try XCTUnwrap(
            try JSONSerialization.jsonObject(with: encoder.encode(botDTO)) as? [String: Any]
        )
        let botReplyTarget = try XCTUnwrap(botJson["replyTarget"] as? [String: Any])
        XCTAssertEqual(botReplyTarget["mode"] as? String, "bot")
        XCTAssertEqual(botReplyTarget["botId"] as? String, "bot-arch")

        let allDTO = SendRoomMessageRequestDTO(content: "모두 의견 주세요", roomSendScope: scope, replyTarget: .all)
        let allJson = try XCTUnwrap(
            try JSONSerialization.jsonObject(with: encoder.encode(allDTO)) as? [String: Any]
        )
        let allReplyTarget = try XCTUnwrap(allJson["replyTarget"] as? [String: Any])
        XCTAssertEqual(allReplyTarget["mode"] as? String, "all")
        XCTAssertNil(allReplyTarget["botId"])

        let autoDTO = SendRoomMessageRequestDTO(content: "자동 라우팅", roomSendScope: scope, replyTarget: .auto)
        let autoJson = try XCTUnwrap(
            try JSONSerialization.jsonObject(with: encoder.encode(autoDTO)) as? [String: Any]
        )
        XCTAssertNil(autoJson["replyTarget"])

        let blankBotDTO = SendRoomMessageRequestDTO(
            content: "빈 대상", roomSendScope: scope,
            replyTarget: .bot(botId: "   ", displayName: "빈 봇")
        )
        let blankJson = try XCTUnwrap(
            try JSONSerialization.jsonObject(with: encoder.encode(blankBotDTO)) as? [String: Any]
        )
        XCTAssertNil(blankJson["replyTarget"])
    }

    func testRoomReplayPreservesRequestAfterRestartAndRejectedRetry() async throws {
        let folder = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: folder) }
        let profile = RemoteHostProfile(id: "p", label: "P", baseURL: try XCTUnwrap(URL(string: "https://room.invalid")), scope: .standard)
        let scope = String(repeating: "a", count: 64)
        let key = try RoomDeliveryKey(profile: profile, token: "first", roomId: "r", scope: scope)
        let other = try RoomDeliveryKey(profile: profile, token: "second", roomId: "r", scope: scope)
        let attachment = ChatAttachmentDraft(name: "note", mimeType: "text/plain", dataBase64: "YWJj", sizeBytes: 3)
        for mode in RoomSendMode.allCases {
            let request = SendRoomMessageRequestDTO(
                content: "pending-secret", roomSendScope: scope, turnSeq: 18, attachments: [attachment],
                sendMode: mode.rawValue, deepDrill: true, replyTarget: .bot(botId: "editor", displayName: "E")
            )
            let saved = PendingRoomDelivery(id: request.clientMessageId, damaged: false)
            let first = RoomOutbox(directory: folder)
            let (stream, sink) = AsyncStream<Data>.makeStream()
            do {
                _ = try await first.deliver(key, request: request, retry: nil) { data in
                    sink.yield(data)
                    throw URLError(.networkConnectionLost)
                }
                XCTFail("Expected response loss")
            } catch let failure as RoomDeliveryDeferred {
                XCTAssertEqual(failure.record, saved)
            }
            sink.finish()
            var iterator = stream.makeAsyncIterator()
            let sent = await iterator.next()
            let bytes = try XCTUnwrap(sent)
            let encrypted = try Data(contentsOf: folder.appending(path: key.owner).appending(path: key.context.slot))
            XCTAssertNil(encrypted.range(of: Data(request.content.utf8)))
            let restart = RoomOutbox(directory: folder)
            let foreign = try await restart.pending(other)
            XCTAssertNil(foreign)
            do {
                _ = try await restart.deliver(key, request: nil, retry: saved) { data in
                    XCTAssertEqual(data, bytes)
                    throw DomainError.unauthorized
                }
                XCTFail("Expected rejection")
            } catch let failure as RoomDeliveryDeferred {
                XCTAssertEqual(failure.record, saved)
            }
            let pending = try await restart.pending(key)
            XCTAssertEqual(pending, saved)
            _ = try await restart.deliver(key, request: nil, retry: saved) { data in
                XCTAssertEqual(data, bytes)
                return RoomSummary(id: "r", name: "R", mode: "coordinator", state: "COMPLETED", memberCount: 2, maxHops: 4)
            }
            let empty = try await restart.pending(key)
            XCTAssertNil(empty)
            do {
                _ = try await restart.deliver(key, request: request, retry: nil) { _ in throw URLError(.timedOut) }
                XCTFail("Expected timeout")
            } catch let failure as RoomDeliveryDeferred {
                XCTAssertEqual(failure.record, saved)
            }
            do {
                _ = try await restart.deliver(key, request: nil, retry: saved) { _ in
                    throw RoomRequestRefused(cause: .serverRefused(code: "turn_seq_conflict", message: "conflict"))
                }
                XCTFail("Expected rejected retry")
            } catch let rejected as RoomRetryRejected {
                XCTAssertEqual(rejected.draft.composerText, request.content)
                XCTAssertEqual(rejected.draft.attachments.first?.dataBase64, attachment.dataBase64)
                XCTAssertEqual(rejected.draft.attachments.first?.sizeBytes, attachment.sizeBytes)
                XCTAssertEqual(rejected.draft.replyTarget, .bot(botId: "editor", displayName: "editor"))
            }
            let recovered = RoomOutbox(directory: folder)
            let preserved = try await recovered.pending(key)
            XCTAssertEqual(preserved, saved)
            try await recovered.discard(key, record: saved)
            let removed = try await recovered.pending(key)
            XCTAssertNil(removed)
        }
    }

    func testRepositorySendsReplyTargetPayloadAcrossBotAllAndAuto() async throws {
        let repo = try await makeRepo(scope: .standard)
        var capturedBodies: [[String: Any]] = []

        RoomReplyMockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            if request.httpMethod == "GET" {
                let json = #"{"roomId":"room-1","roomSendScope":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","maxHops":6}"#
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            }
            let body = try XCTUnwrap(
                try JSONSerialization.jsonObject(with: self.readBody(request)) as? [String: Any]
            )
            capturedBodies.append(body)
            let json = #"{"roomId":"room-1","name":"개발 룸","mode":"coordinator","state":"ACTIVE","maxHops":6,"members":["bot-a","bot-b"],"workspacePath":"/tmp/rooms/room-1","workspaceLabel":"테스트"}"#
            return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
        }

        _ = try await repo.sendRoomMessage(
            roomId: "room-1",
            content: "첫 번째",
            turnSeq: 1,
            targetBotId: nil,
            attachments: [],
            sendMode: nil,
            resume: false,
            deepDrill: nil,
            replyTarget: .bot(botId: "bot-a", displayName: "개발 봇")
        )
        _ = try await repo.sendRoomMessage(
            roomId: "room-1",
            content: "두 번째",
            turnSeq: 2,
            targetBotId: nil,
            attachments: [],
            sendMode: nil,
            resume: false,
            deepDrill: nil,
            replyTarget: .all
        )
        _ = try await repo.sendRoomMessage(
            roomId: "room-1",
            content: "세 번째",
            turnSeq: 3,
            targetBotId: nil,
            attachments: [],
            sendMode: nil,
            resume: false,
            deepDrill: nil,
            replyTarget: .auto
        )

        XCTAssertEqual(capturedBodies.count, 3)
        let firstTarget = try XCTUnwrap(capturedBodies[0]["replyTarget"] as? [String: Any])
        XCTAssertEqual(firstTarget["mode"] as? String, "bot")
        XCTAssertEqual(firstTarget["botId"] as? String, "bot-a")

        let secondTarget = try XCTUnwrap(capturedBodies[1]["replyTarget"] as? [String: Any])
        XCTAssertEqual(secondTarget["mode"] as? String, "all")
        XCTAssertNil(secondTarget["botId"])

        XCTAssertNil(capturedBodies[2]["replyTarget"])
        XCTAssertEqual(Set(capturedBodies.compactMap { $0["clientMessageId"] as? String }).count, 3)
        XCTAssertTrue(capturedBodies.allSatisfy { $0["roomSendScope"] as? String == String(repeating: "b", count: 64) })
    }

    func testDecodesWorkspaceLabelDurationMsDelegatedAfRunIdAndBotWriteMode() throws {
        let roomJson = #"""
        {
          "roomId": "room-w1",
          "name": "릴리스 룸",
          "mode": "coordinator",
          "state": "COMPLETED",
          "maxHops": 6,
          "members": ["bot-a", "bot-b"],
          "workspacePath": "/Users/dev/desk-workspaces/rooms/room-w1",
          "workspaceLabel": "테스트",
          "messages": [
            {
              "messageId": "m-1",
              "roomId": "room-w1",
              "senderRole": "assistant",
              "senderBotId": "bot-a",
              "content": "검토를 마쳤습니다.",
              "status": "done",
              "durationMs": 3200
            },
            {
              "messageId": "m-2",
              "roomId": "room-w1",
              "senderRole": "assistant",
              "senderBotId": "bot-b",
              "content": "빠른 응답입니다.",
              "status": "done",
              "durationMs": 420
            },
            {
              "messageId": "m-3",
              "roomId": "room-w1",
              "senderRole": "assistant",
              "senderBotId": "bot-b",
              "content": "구형 메시지",
              "status": "done"
            }
          ]
        }
        """#

        let envelope = try JSONDecoder().decode(RoomEnvelopeDTO.self, from: Data(roomJson.utf8))
        let room = SurfaceMapper.room(envelope.room)

        XCTAssertEqual(room.workspacePath, "/Users/dev/desk-workspaces/rooms/room-w1")
        XCTAssertEqual(room.workspaceLabel, "테스트")
        XCTAssertEqual(room.displayWorkspaceLabel, "테스트")
        XCTAssertEqual(room.messages.count, 3)
        XCTAssertEqual(room.messages[0].durationMs, 3200)
        XCTAssertEqual(room.messages[0].durationBadgeKo, "3s 작업 완료")
        XCTAssertEqual(room.messages[1].durationMs, 420)
        XCTAssertEqual(room.messages[1].durationBadgeKo, "1s 작업 완료")
        XCTAssertNil(room.messages[2].durationMs)
        XCTAssertNil(room.messages[2].durationBadgeKo)

        let pathOnlyJson = #"{"roomId":"room-w2","name":"경로 룸","mode":"coordinator","state":"IDLE","maxHops":4,"members":["bot-a","bot-b"],"workspacePath":"/tmp/desk-workspaces/rooms/room-w2"}"#
        let pathOnlyRoom = SurfaceMapper.room(
            try JSONDecoder().decode(RoomEnvelopeDTO.self, from: Data(pathOnlyJson.utf8)).room
        )
        XCTAssertNil(pathOnlyRoom.workspaceLabel)
        XCTAssertEqual(pathOnlyRoom.displayWorkspaceLabel, "room-w2")

        let legacyJson = #"{"roomId":"room-old","name":"구형 룸","mode":"coordinator","state":"IDLE","maxHops":4,"members":["bot-a","bot-b"]}"#
        let legacyRoom = SurfaceMapper.room(
            try JSONDecoder().decode(RoomEnvelopeDTO.self, from: Data(legacyJson.utf8)).room
        )
        XCTAssertNil(legacyRoom.workspacePath)
        XCTAssertNil(legacyRoom.workspaceLabel)
        XCTAssertNil(legacyRoom.displayWorkspaceLabel)

        let delegatedCommitJson = #"""
        {
          "ok": true,
          "delegated": true,
          "afRunId": "af-run-901",
          "card": {
            "cardId": "card-code-1",
            "kind": "action_proposal",
            "roomId": "room-w1",
            "chainId": "c-1",
            "reason": "구현 준비 완료",
            "status": "committed",
            "committedAction": "start_coding_new_branch",
            "committedRef": "af_run:af-run-901"
          },
          "execution": {
            "actionKind": "start_coding_new_branch",
            "requiresHumanConfirmation": false,
            "delegated": true,
            "afRunId": "af-run-901"
          }
        }
        """#
        let commitDto = try JSONDecoder().decode(CommitRoomCardResponseDTO.self, from: Data(delegatedCommitJson.utf8))
        let execution = try XCTUnwrap(SurfaceMapper.roomCardCommitExecution(commitDto))
        XCTAssertEqual(execution.delegated, true)
        XCTAssertEqual(execution.afRunId, "af-run-901")
        XCTAssertTrue(execution.isAfDelegated)
        XCTAssertEqual(execution.settledFeedbackKo, "새 브랜치 코딩 작업(af-run-901)을 시작했습니다.")

        let topLevelOnlyCommitJson = #"{"delegated":true,"afRunId":"af-run-top"}"#
        let topLevelDto = try JSONDecoder().decode(CommitRoomCardResponseDTO.self, from: Data(topLevelOnlyCommitJson.utf8))
        let topLevelExec = try XCTUnwrap(SurfaceMapper.roomCardCommitExecution(topLevelDto))
        XCTAssertTrue(topLevelExec.isAfDelegated)
        XCTAssertEqual(topLevelExec.afRunId, "af-run-top")
        XCTAssertEqual(topLevelExec.settledFeedbackKo, "새 브랜치 코딩 작업(af-run-top)을 시작했습니다.")

        let botsJson = #"""
        {
          "bots": [
            {
              "botId": "bot-1",
              "slug": "coding-lead",
              "displayName": "코딩 리드",
              "writeMode": "workspace_write"
            },
            {
              "botId": "bot-2",
              "slug": "researcher",
              "displayName": "리서치 봇",
              "writeMode": "read_only"
            },
            {
              "botId": "bot-3",
              "slug": "legacy-bot",
              "displayName": "구형 봇"
            }
          ]
        }
        """#
        let botsDto = try JSONDecoder().decode(BotsListResponseDTO.self, from: Data(botsJson.utf8))
        let mappedBots = botsDto.bots.map { DtoMapper.mapBot($0) }
        XCTAssertEqual(mappedBots[0].writeMode, "workspace_write")
        XCTAssertEqual(mappedBots[1].writeMode, "read_only")
        XCTAssertNil(mappedBots[2].writeMode)
    }

    func testRealtimeRoomMessagePreservesDurationMsThroughMergePolicy() {
        let wsFrame = #"{"type":"room.message","payload":{"roomId":"room-1","chainId":"c1","state":"ACTIVE","turnSeq":2,"message":{"messageId":"m-live","roomId":"room-1","senderRole":"assistant","senderBotId":"bot-a","content":"완료","status":"done","contentRevision":1,"durationMs":4800}}}"#
        let events = DeskRealtimeFrameParser.parseRoomEvents(from: Data(wsFrame.utf8))
        guard case .roomMessage(_, _, _, _, let liveMessage)? = events.first else {
            return XCTFail("Expected roomMessage event")
        }
        XCTAssertEqual(liveMessage.durationMs, 4800)
        XCTAssertEqual(liveMessage.durationBadgeKo, "5s 작업 완료")

        let partialUpdate = RoomMessage(
            messageId: "m-live",
            roomId: "room-1",
            senderRole: .assistant,
            senderBotId: "bot-a",
            content: "완료 (수정)",
            status: "done",
            contentRevision: 2,
            durationMs: nil
        )
        let merged = BotMessageMergePolicy.pick(local: liveMessage, incoming: partialUpdate)
        XCTAssertEqual(merged.content, "완료 (수정)")
        XCTAssertEqual(merged.durationMs, 4800)
    }

    func testOwnerMentionsNeverBecomeBotHandoffs() {
        let reducer = RoomDetailReducer()
        let room = RoomSummary(
            id: "room-1", name: "Review", mode: "coordinator", state: "IDLE",
            memberCount: 2, maxHops: 6, members: ["bot-a", "bot-b"]
        )
        let targets: [RoomReplyTarget] = [.auto, .all, .bot(botId: "bot-b", displayName: "B")]
        for target in targets {
            for text in ["@bot-a review", "@bot-a @bot-b review", "```\n@bot-a\n```"] {
                let draft = RoomDetailState(roomId: room.id, room: room, composerText: text)
                let state = reducer.reduce(state: draft, intent: .selectReplyTarget(target)).state
                let result = reducer.reduce(state: state, intent: .sendMessage(now: Date(timeIntervalSince1970: 1)))
                XCTAssertEqual(result.effects, [
                    .postMessage(
                        roomId: room.id, content: text, turnSeq: 0, targetBotId: nil,
                        attachments: [], sendMode: nil, resume: false, deepDrill: nil,
                        replyTarget: target == .auto ? nil : target
                    )
                ])
            }
        }
    }

    func testReducerReplyTargetTransitionsAndDelegatedAfCommit() {
        let reducer = RoomDetailReducer()
        let now = Date(timeIntervalSince1970: 1_796_214_000)
        let initialRoom = RoomSummary(
            id: "room-1",
            name: "아키텍처 룸",
            mode: "coordinator",
            state: "IDLE",
            memberCount: 2,
            maxHops: 6,
            members: ["bot-a", "bot-b"],
            workspacePath: "/tmp/desk-workspaces/rooms/room-1",
            workspaceLabel: "테스트"
        )
        var state = RoomDetailState(roomId: "room-1", room: initialRoom, composerText: "자동 메시지")
        XCTAssertEqual(state.replyTarget, .auto)
        XCTAssertEqual(state.replyTarget.labelKo, "답장: 자동")

        let autoSend = reducer.reduce(state: state, intent: .sendMessage(now: now))
        XCTAssertEqual(
            autoSend.effects,
            [.postMessage(roomId: "room-1", content: "자동 메시지", turnSeq: 0, targetBotId: nil, attachments: [], sendMode: nil, resume: false, deepDrill: nil, replyTarget: nil)]
        )

        state = reducer.reduce(state: state, intent: .selectReplyTarget(.all)).state
        XCTAssertEqual(state.replyTarget, .all)
        XCTAssertEqual(state.replyTarget.labelKo, "답장: 모든 봇")
        state.composerText = "전원 의견 주세요"
        let allSend = reducer.reduce(state: state, intent: .sendMessage(now: now))
        XCTAssertEqual(
            allSend.effects,
            [.postMessage(roomId: "room-1", content: "전원 의견 주세요", turnSeq: 0, targetBotId: nil, attachments: [], sendMode: nil, resume: false, deepDrill: nil, replyTarget: .all)]
        )

        let longTarget = RoomReplyTarget.bot(
            botId: "bot-a",
            displayName: "매우 긴 한국어 아키텍처 리서치 코디네이터 봇"
        )
        state = reducer.reduce(state: state, intent: .selectReplyTarget(longTarget)).state
        XCTAssertEqual(state.replyTarget, longTarget)
        XCTAssertEqual(state.replyTarget.labelKo, "답장: 매우 긴 한국어 아키텍처 리서치 코디네이터 봇")
        state.composerText = "설계 확인해줘"
        let botSend = reducer.reduce(state: state, intent: .sendMessage(now: now))
        XCTAssertEqual(
            botSend.effects,
            [.postMessage(roomId: "room-1", content: "설계 확인해줘", turnSeq: 0, targetBotId: nil, attachments: [], sendMode: nil, resume: false, deepDrill: nil, replyTarget: longTarget)]
        )

        let reducedRosterRoom = RoomSummary(
            id: "room-1",
            name: "아키텍처 룸",
            mode: "coordinator",
            state: "IDLE",
            memberCount: 2,
            maxHops: 6,
            members: ["bot-b", "bot-c"],
            workspacePath: "/tmp/desk-workspaces/rooms/room-1",
            workspaceLabel: "테스트"
        )
        state = reducer.reduce(state: state, intent: .roomUpdated(reducedRosterRoom)).state
        XCTAssertEqual(state.replyTarget, .auto)

        state = reducer.reduce(state: state, intent: .selectReplyTarget(.all)).state
        let switched = reducer.reduce(state: state, intent: .open(roomId: "room-2")).state
        XCTAssertEqual(switched.replyTarget, .auto)

        let delegatedResult = RoomCardCommitResult(
            room: initialRoom,
            execution: RoomCardCommitExecution(
                actionKind: .startCodingNewBranch,
                targetSurface: "session_start",
                requiresHumanConfirmation: true,
                delegated: true,
                afRunId: "af-run-42"
            )
        )
        let afterDelegated = reducer.reduce(
            state: RoomDetailState(roomId: "room-1", room: initialRoom, committingCardIds: ["card-1"]),
            intent: .ownerCardCommitted(cardId: "card-1", result: delegatedResult)
        ).state
        XCTAssertNil(afterDelegated.pendingCommitHandoff)
        XCTAssertEqual(afterDelegated.commitStatusBanner, "새 브랜치 코딩 작업(af-run-42)을 시작했습니다.")

        let remoteSettled = reducer.reduce(
            state: RoomDetailState(roomId: "room-1", room: initialRoom),
            intent: .ownerCardCommitSettledRemotely(cardId: "card-1", status: .committed, message: "이미 처리됨")
        ).state
        XCTAssertEqual(remoteSettled.room?.workspacePath, "/tmp/desk-workspaces/rooms/room-1")
        XCTAssertEqual(remoteSettled.room?.workspaceLabel, "테스트")
    }

    @MainActor
    func testRoomDetailStoreForwardsReplyTargetToRepository() async throws {
        let repo = RecordingRoomBotRepository()
        let room = RoomSummary(
            id: "room-1",
            name: "기획 룸",
            mode: "coordinator",
            state: "IDLE",
            memberCount: 2,
            maxHops: 6,
            members: ["bot-a", "bot-b"]
        )
        let expectation = expectation(description: "replyTarget sent")
        let store = RoomDetailStore(
            initialState: RoomDetailState(roomId: "room-1", room: room),
            reducer: RoomDetailReducer()
        ) { effect, dispatch in
            Task {
                if case .postMessage(let roomId, let content, let turnSeq, let targetBotId, let attachments, let sendMode, let resume, let deepDrill, let replyTarget, _) = effect {
                    do {
                        let updated = try await repo.sendRoomMessage(
                            roomId: roomId,
                            content: content,
                            turnSeq: turnSeq,
                            targetBotId: targetBotId,
                            attachments: attachments,
                            sendMode: sendMode,
                            resume: resume,
                            deepDrill: deepDrill,
                            replyTarget: replyTarget
                        )
                        dispatch(.messageSent(updated))
                        expectation.fulfill()
                    } catch {
                        XCTFail("Unexpected sendRoomMessage error: \(error)")
                    }
                }
            }
        }

        let target = RoomReplyTarget.bot(botId: "bot-b", displayName: "리뷰 봇")
        store.send(.selectReplyTarget(target))
        store.send(.updateComposer("PR 확인해 주세요"))
        store.send(.sendMessage(now: Date()))

        await fulfillment(of: [expectation], timeout: 2.0)
        let sent = await repo.sentReplyTargets
        XCTAssertEqual(sent, [target])
        XCTAssertEqual(store.state.room?.displayWorkspaceLabel, "기획-룸")
    }

    @MainActor
    func testNarrowWidthRoomComposerAndRoomDetailViewMeasureWithoutOverflow() {
        let longBotName = "매우 긴 한국어 아키텍처 리서치 코디네이터 봇 이름 테스트"
        let longWorkspace = "agentflow-desk-very-long-workspace-folder-name-for-narrow-375pt"
        let candidates = [
            RoomMentionParser.MentionCandidate(botId: "bot-a", slug: "arch", displayName: longBotName),
            RoomMentionParser.MentionCandidate(botId: "bot-b", slug: "review", displayName: "코드 리뷰어")
        ]
        XCTAssertEqual(
            RoomDetailView.composerPlaceholder(
                hasPendingAskOwner: false,
                isRunning: false,
                isCompleted: false,
                sendMode: .steer
            ),
            "그룹에 메시지 보내기, @로 봇 멘션"
        )
        XCTAssertEqual(
            RoomReplyTarget.bot(botId: "bot-a", displayName: longBotName).labelKo,
            "답장: \(longBotName)"
        )

        let room = RoomSummary(
            id: "room-narrow",
            name: "좁은 폭 검증 룸",
            mode: "coordinator",
            state: "COMPLETED",
            memberCount: 2,
            maxHops: 6,
            members: ["bot-a", "bot-b"],
            memberDetails: [
                RoomMemberDetail(botId: "bot-a", ordinal: 0, displayName: longBotName, slug: "arch", state: "active"),
                RoomMemberDetail(botId: "bot-b", ordinal: 1, displayName: "코드 리뷰어", slug: "review", state: "active")
            ],
            messages: [
                RoomMessage(
                    messageId: "m-1",
                    roomId: "room-narrow",
                    senderRole: .assistant,
                    senderBotId: "bot-a",
                    content: "답변 내용",
                    provider: "claude",
                    model: "claude-sonnet-4-6",
                    durationMs: 3400
                )
            ],
            workspacePath: "/tmp/desk-workspaces/rooms/\(longWorkspace)",
            workspaceLabel: longWorkspace
        )
        let store = RoomDetailStore(
            initialState: RoomDetailState(
                roomId: room.id,
                room: room,
                replyTarget: .bot(botId: "bot-a", displayName: longBotName)
            ),
            reducer: RoomDetailReducer()
        ) { _, _ in }

        #if os(macOS)
        for scheme in [ColorScheme.light, ColorScheme.dark] {
            let composerController = NSHostingController(
                rootView: NarrowRoomComposerHarness(
                    candidates: candidates,
                    replyTarget: .bot(botId: "bot-a", displayName: longBotName),
                    footerLabel: longWorkspace
                )
                .environment(\.colorScheme, scheme)
            )
            let composerSize = composerController.sizeThatFits(
                in: CGSize(width: 375, height: CGFloat.greatestFiniteMagnitude)
            )
            XCTAssertGreaterThan(composerSize.height, 44)
            XCTAssertLessThan(composerSize.height, 260)
            XCTAssertLessThanOrEqual(composerSize.width, 375.5)

            let roomController = NSHostingController(
                rootView: RoomDetailView(
                    roomId: room.id,
                    initialRoomName: room.name,
                    store: store,
                    allBots: [],
                    realtimeClient: NoopRoomRealtimeClient()
                )
                .environment(\.colorScheme, scheme)
            )
            let roomSize = roomController.sizeThatFits(in: CGSize(width: 375, height: 700))
            XCTAssertGreaterThan(roomSize.height, 0)
            XCTAssertLessThanOrEqual(roomSize.width, 375.5)
        }
        #endif
    }

    func testFetchRoomMessagesPageQueryParamsAndDecoding() async throws {
        let repo = try await makeRepo(scope: .standard)
        var capturedURLs: [URL] = []

        RoomReplyMockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            capturedURLs.append(url)
            let query = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? []
            let beforeSeq = query.first { $0.name == "beforeSeq" }?.value
            if beforeSeq == nil {
                let json = #"""
                {
                  "roomId": "room-big",
                  "messages": [
                    {
                      "messageId": "m-41",
                      "roomId": "room-big",
                      "senderRole": "user",
                      "content": "최신 질문",
                      "turnSeq": 41,
                      "status": "done"
                    },
                    {
                      "messageId": "m-42",
                      "roomId": "room-big",
                      "senderRole": "assistant",
                      "senderBotId": "bot-a",
                      "content": "최신 답변",
                      "turnSeq": 42,
                      "status": "done",
                      "durationMs": 2100
                    }
                  ],
                  "hasMore": true,
                  "nextBeforeSeq": "41",
                  "totalCount": 82
                }
                """#
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            }
            let json = #"""
            {
              "roomId": "room-big",
              "messages": [
                {
                  "messageId": "m-40",
                  "roomId": "room-big",
                  "senderRole": "assistant",
                  "senderBotId": "bot-b",
                  "content": "이전 답변",
                  "turnSeq": 40,
                  "status": "done"
                }
              ],
              "hasMore": false,
              "nextBeforeSeq": null,
              "totalCount": 82
            }
            """#
            return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
        }

        let rawFirstPage = try await repo.fetchRoomMessagesPage(roomId: "room-big", beforeSeq: nil, limit: 40)
        let firstPage = try XCTUnwrap(rawFirstPage)
        XCTAssertEqual(firstPage.roomId, "room-big")
        XCTAssertEqual(firstPage.messages.map(\.messageId), ["m-41", "m-42"])
        XCTAssertEqual(firstPage.messages.last?.durationMs, 2100)
        XCTAssertTrue(firstPage.hasMore)
        XCTAssertEqual(firstPage.nextBeforeSeq, "41")
        XCTAssertEqual(firstPage.totalCount, 82)

        let rawOlderPage = try await repo.fetchRoomMessagesPage(roomId: "room-big", beforeSeq: "41", limit: 40)
        let olderPage = try XCTUnwrap(rawOlderPage)
        XCTAssertEqual(olderPage.messages.map(\.messageId), ["m-40"])
        XCTAssertFalse(olderPage.hasMore)
        XCTAssertNil(olderPage.nextBeforeSeq)

        XCTAssertEqual(capturedURLs.count, 2)
        let firstQuery = URLComponents(url: capturedURLs[0], resolvingAgainstBaseURL: false)?.queryItems ?? []
        XCTAssertEqual(firstQuery.first { $0.name == "limit" }?.value, "40")
        XCTAssertNil(firstQuery.first { $0.name == "beforeSeq" })

        let secondQuery = URLComponents(url: capturedURLs[1], resolvingAgainstBaseURL: false)?.queryItems ?? []
        XCTAssertEqual(secondQuery.first { $0.name == "limit" }?.value, "40")
        XCTAssertEqual(secondQuery.first { $0.name == "beforeSeq" }?.value, "41")

        let numericCursorJson = #"{"roomId":"room-num","items":[{"messageId":"m-10","senderRole":"user","content":"hi","turnSeq":10}],"hasMore":true,"nextBeforeSeq":10}"#
        let numericDto = try JSONDecoder().decode(RoomMessagesPageDTO.self, from: Data(numericCursorJson.utf8))
        let numericPage = SurfaceMapper.roomMessagesPage(numericDto, fallbackRoomId: "room-num")
        XCTAssertTrue(numericPage.hasMore)
        XCTAssertEqual(numericPage.nextBeforeSeq, "10")
        XCTAssertEqual(numericPage.messages.map(\.messageId), ["m-10"])
    }

    func testReducerRoomPagingBoundsInitialHistoryAndDeduplicatesPrependedMessages() {
        let reducer = RoomDetailReducer()
        let unboundedMessages = (1...80).map { seq in
            RoomMessage(
                messageId: "m-\(seq)",
                roomId: "room-big",
                senderRole: seq.isMultiple(of: 2) ? .assistant : .user,
                senderBotId: seq.isMultiple(of: 2) ? "bot-a" : nil,
                content: "메시지 \(seq)",
                turnSeq: seq,
                durationMs: seq == 41 ? 3300 : nil
            )
        }
        let fullRoom = RoomSummary(
            id: "room-big",
            name: "대형 룸",
            mode: "coordinator",
            state: "IDLE",
            memberCount: 2,
            maxHops: 6,
            members: ["bot-a", "bot-b"],
            messages: unboundedMessages
        )
        let latestPage = RoomMessagesPage(
            roomId: "room-big",
            messages: Array(unboundedMessages.suffix(40)),
            hasMore: true,
            nextBeforeSeq: "41",
            totalCount: 80
        )

        var state = reducer.reduce(state: RoomDetailState(), intent: .open(roomId: "room-big")).state
        state = reducer.reduce(state: state, intent: .loadedPage(room: fullRoom, page: latestPage)).state
        XCTAssertEqual(state.room?.messages.count, 40)
        XCTAssertEqual(state.room?.messages.first?.messageId, "m-41")
        XCTAssertEqual(state.room?.messages.last?.messageId, "m-80")
        XCTAssertTrue(state.hasMoreMessages)
        XCTAssertEqual(state.nextBeforeSeq, "41")

        let loadOlder = reducer.reduce(state: state, intent: .loadOlderMessages)
        state = loadOlder.state
        XCTAssertTrue(state.isLoadingOlderMessages)
        XCTAssertEqual(
            loadOlder.effects,
            [.fetchOlderMessages(roomId: "room-big", beforeSeq: "41", limit: RoomDetailState.defaultMessagePageSize, requestToken: 2)]
        )

        let duplicateLoad = reducer.reduce(state: state, intent: .loadOlderMessages)
        XCTAssertTrue(duplicateLoad.effects.isEmpty)

        let overlappingDuplicate = RoomMessage(
            messageId: "m-41",
            roomId: "room-big",
            senderRole: .user,
            content: "메시지 41",
            turnSeq: 41,
            durationMs: nil
        )
        let olderPage = RoomMessagesPage(
            roomId: "room-big",
            messages: Array(unboundedMessages.prefix(40)) + [overlappingDuplicate],
            hasMore: false,
            nextBeforeSeq: nil,
            totalCount: 80
        )
        state = reducer.reduce(state: state, intent: .olderMessagesLoaded(roomId: "room-big", page: olderPage, requestToken: 2)).state
        XCTAssertFalse(state.isLoadingOlderMessages)
        XCTAssertFalse(state.hasMoreMessages)
        XCTAssertNil(state.nextBeforeSeq)
        XCTAssertEqual(state.room?.messages.count, 80)
        XCTAssertEqual(state.room?.messages.first?.messageId, "m-1")
        XCTAssertEqual(state.room?.messages.last?.messageId, "m-80")
        XCTAssertEqual(state.room?.messages.first { $0.messageId == "m-41" }?.durationMs, 3300)

        let exhaustedLoad = reducer.reduce(state: state, intent: .loadOlderMessages)
        XCTAssertTrue(exhaustedLoad.effects.isEmpty)

        let staleRoom = reducer.reduce(
            state: state,
            intent: .olderMessagesLoaded(roomId: "room-other", page: olderPage)
        ).state
        XCTAssertEqual(staleRoom.room?.messages.count, 80)

        var failingState = state
        failingState.isLoadingOlderMessages = true
        failingState = reducer.reduce(
            state: failingState,
            intent: .olderMessagesLoadFailed(roomId: "room-big", message: "네트워크 오류")
        ).state
        XCTAssertFalse(failingState.isLoadingOlderMessages)
        XCTAssertEqual(failingState.errorMessage, "네트워크 오류")
    }

    func testReducerPreservesPerRoomDraftAndReplyTargetAcrossSwitchesAndClearsOnSend() {
        let reducer = RoomDetailReducer()
        let now = Date(timeIntervalSince1970: 1_796_215_000)
        let room1 = RoomSummary(
            id: "room-1",
            name: "룸 1",
            mode: "coordinator",
            state: "IDLE",
            memberCount: 2,
            maxHops: 6,
            members: ["bot-a", "bot-b"]
        )
        let room2 = RoomSummary(
            id: "room-2",
            name: "룸 2",
            mode: "coordinator",
            state: "IDLE",
            memberCount: 2,
            maxHops: 6,
            members: ["bot-a", "bot-b"]
        )
        let botATarget = RoomReplyTarget.bot(botId: "bot-a", displayName: "설계 봇")

        var state = reducer.reduce(state: RoomDetailState(), intent: .open(roomId: "room-1")).state
        state = reducer.reduce(state: state, intent: .loaded(room1)).state
        state = reducer.reduce(state: state, intent: .updateComposer("룸1 작성 중인 초안")).state
        state = reducer.reduce(state: state, intent: .selectReplyTarget(botATarget)).state

        state = reducer.reduce(state: state, intent: .open(roomId: "room-2")).state
        XCTAssertEqual(state.roomId, "room-2")
        XCTAssertEqual(state.composerText, "")
        XCTAssertEqual(state.replyTarget, .auto)
        XCTAssertEqual(
            state.draftsByRoomId["room-1"],
            RoomComposerDraft(composerText: "룸1 작성 중인 초안", replyTarget: botATarget)
        )

        state = reducer.reduce(state: state, intent: .loaded(room2)).state
        state = reducer.reduce(state: state, intent: .updateComposer("룸2 작성 중인 초안")).state
        state = reducer.reduce(state: state, intent: .selectReplyTarget(.all)).state

        state = reducer.reduce(state: state, intent: .open(roomId: "room-1")).state
        XCTAssertEqual(state.composerText, "룸1 작성 중인 초안")
        XCTAssertEqual(state.replyTarget, botATarget)
        XCTAssertEqual(
            state.draftsByRoomId["room-2"],
            RoomComposerDraft(composerText: "룸2 작성 중인 초안", replyTarget: .all)
        )

        state = reducer.reduce(state: state, intent: .open(roomId: "room-2")).state
        state = reducer.reduce(state: state, intent: .loaded(room2)).state
        XCTAssertEqual(state.composerText, "룸2 작성 중인 초안")
        XCTAssertEqual(state.replyTarget, .all)

        let sendRes = reducer.reduce(state: state, intent: .sendMessage(now: now))
        state = sendRes.state
        XCTAssertEqual(state.composerText, "")
        state = reducer.reduce(state: state, intent: .messageSent(room2)).state
        XCTAssertNil(state.draftsByRoomId["room-2"])
        XCTAssertEqual(
            state.draftsByRoomId["room-1"],
            RoomComposerDraft(composerText: "룸1 작성 중인 초안", replyTarget: botATarget)
        )

        state = reducer.reduce(state: state, intent: .open(roomId: "room-1")).state
        XCTAssertEqual(state.composerText, "룸1 작성 중인 초안")
        XCTAssertEqual(state.replyTarget, botATarget)

        state = reducer.reduce(state: state, intent: .updateComposer("")).state
        state = reducer.reduce(state: state, intent: .selectReplyTarget(.auto)).state
        XCTAssertNil(state.draftsByRoomId["room-1"])
    }

    func testReturningDuringDeliveryDoesNotResurrectPendingOrMixScopes() {
        let reducer = RoomDetailReducer()
        let a = RoomSummary(id: "a", name: "A", mode: "coordinator", state: "IDLE", memberCount: 2, maxHops: 6)
        let slot = RoomDeliveryContext(roomId: a.id, scope: "first", slot: "1")
        let pending = PendingRoomDelivery(id: "record", damaged: false)
        var state = RoomDetailState()
        func apply(_ intent: RoomDetailIntent) {
            state = reducer.reduce(state: state, intent: intent).state
        }
        apply(.open(roomId: a.id))
        apply(.loaded(a))
        apply(.deliveryLoaded(roomId: a.id, context: slot, pending: nil))
        apply(.updateComposer("first"))
        apply(.sendMessage(now: Date(timeIntervalSince1970: 0)))
        apply(.open(roomId: "b"))
        apply(.open(roomId: a.id))
        apply(.loaded(a))
        apply(.deliveryLoaded(roomId: a.id, context: slot, pending: pending))
        XCTAssertFalse(state.canStartDelivery)
        XCTAssertNil(state.pending)
        apply(.messageSent(a, roomId: a.id))
        XCTAssertTrue(state.canStartDelivery)
        apply(.updateComposer("private"))
        apply(.deliveryLoaded(roomId: a.id, context: nil, pending: nil))
        XCTAssertEqual(state.composerText, "private")
        XCTAssertFalse(state.canStartDelivery)
        apply(.deliveryLoaded(roomId: a.id, context: slot, pending: nil))
        XCTAssertEqual(state.composerText, "private")
        apply(.open(roomId: "b"))
        apply(.open(roomId: a.id))
        apply(.loaded(a))
        apply(.deliveryLoaded(roomId: a.id, context: .init(roomId: a.id, scope: "second", slot: "2"), pending: nil))
        apply(.deliveryDeferred(slot, pending, message: "stale"))
        XCTAssertNil(state.pending)
        XCTAssertEqual(state.delivery?.slot, "2")
        XCTAssertEqual(state.composerText, "")
        XCTAssertTrue(state.canStartDelivery)
    }

    func testStaleRoomGuardsAndPerRoomInFlightTrackingPreventCrossContamination() {
        let reducer = RoomDetailReducer()
        let now = Date(timeIntervalSince1970: 1_796_216_000)
        let roomA = RoomSummary(
            id: "room-a",
            name: "룸 A",
            mode: "coordinator",
            state: "IDLE",
            memberCount: 2,
            maxHops: 6,
            members: ["bot-a", "bot-b"]
        )
        let roomB = RoomSummary(
            id: "room-b",
            name: "룸 B",
            mode: "coordinator",
            state: "IDLE",
            memberCount: 2,
            maxHops: 6,
            members: ["bot-c", "bot-d"]
        )

        var state = reducer.reduce(state: RoomDetailState(), intent: .open(roomId: "room-a")).state
        state = reducer.reduce(state: state, intent: .loaded(roomA)).state
        state = reducer.reduce(state: state, intent: .updateComposer("룸 A 전송 메시지")).state
        state = reducer.reduce(state: state, intent: .sendMessage(now: now)).state
        state = reducer.reduce(
            state: state,
            intent: .commitOwnerCard(cardId: "card-a", actionKind: .continueWithBot, optionId: "opt-1", params: nil, now: now)
        ).state
        XCTAssertTrue(state.sendingRoomIds.contains("room-a"))
        XCTAssertEqual(state.committingCardIdsByRoomId["room-a"], ["card-a"])

        state = reducer.reduce(state: state, intent: .open(roomId: "room-b")).state
        state = reducer.reduce(state: state, intent: .loaded(roomB)).state
        state = reducer.reduce(state: state, intent: .updateComposer("룸 B 작성 중")).state
        XCTAssertFalse(state.isSending)
        XCTAssertTrue(state.committingCardIds.isEmpty)

        state = reducer.reduce(state: state, intent: .messageSent(roomA, roomId: "room-a")).state
        XCTAssertEqual(state.room?.id, "room-b")
        XCTAssertEqual(state.composerText, "룸 B 작성 중")
        XCTAssertFalse(state.sendingRoomIds.contains("room-a"))

        let handoffResult = RoomCardCommitResult(
            room: roomA,
            execution: RoomCardCommitExecution(
                actionKind: .continueWithBot,
                targetSurface: "bot_chat",
                prefill: RoomCardCommitPrefill(botId: "bot-a", displayName: "설계 봇", prompt: "룸 A 이어가기")
            )
        )
        state = reducer.reduce(
            state: state,
            intent: .ownerCardCommitted(cardId: "card-a", result: handoffResult, roomId: "room-a")
        ).state
        XCTAssertEqual(state.room?.id, "room-b")
        XCTAssertNil(state.pendingBotHandoff)
        XCTAssertNil(state.commitStatusBanner)
        XCTAssertNil(state.committingCardIdsByRoomId["room-a"])

        state = reducer.reduce(state: state, intent: .roomStopped(roomA, roomId: "room-a")).state
        XCTAssertEqual(state.room?.id, "room-b")

        state = reducer.reduce(state: state, intent: .loadFailed("룸 A 실패", roomId: "room-a")).state
        XCTAssertNil(state.errorMessage)

        state = reducer.reduce(state: state, intent: .open(roomId: "room-a")).state
        state = reducer.reduce(state: state, intent: .loaded(roomA)).state
        state = reducer.reduce(state: state, intent: .updateComposer("재전송")).state
        state = reducer.reduce(state: state, intent: .sendMessage(now: now)).state
        state = reducer.reduce(state: state, intent: .open(roomId: "room-b")).state
        state = reducer.reduce(state: state, intent: .open(roomId: "room-a")).state
        XCTAssertTrue(state.isSending)
        let dupSend = reducer.reduce(state: state, intent: .sendMessage(now: now))
        XCTAssertTrue(dupSend.effects.isEmpty)
    }

    func testAttachmentDraftPreservationSendFailedRestoreAndLateMessageSentSafety() {
        let reducer = RoomDetailReducer()
        let now = Date(timeIntervalSince1970: 1_796_217_000)
        let attachment = ChatAttachmentDraft(
            id: "att-1",
            name: "spec.png",
            mimeType: "image/png",
            dataBase64: "AAAA",
            sizeBytes: 128
        )
        let roomA = RoomSummary(
            id: "room-a",
            name: "룸 A",
            mode: "coordinator",
            state: "IDLE",
            memberCount: 2,
            maxHops: 6,
            members: ["bot-a", "bot-b"]
        )

        var state = reducer.reduce(state: RoomDetailState(), intent: .open(roomId: "room-a")).state
        state = reducer.reduce(state: state, intent: .loaded(roomA)).state
        state = reducer.reduce(state: state, intent: .updateComposer("첨부 확인")).state
        state = reducer.reduce(state: state, intent: .updateAttachments([attachment])).state

        state = reducer.reduce(state: state, intent: .open(roomId: "room-b")).state
        XCTAssertTrue(state.attachments.isEmpty)
        XCTAssertEqual(state.draftsByRoomId["room-a"]?.attachments, [attachment])

        state = reducer.reduce(state: state, intent: .open(roomId: "room-a")).state
        XCTAssertEqual(state.composerText, "첨부 확인")
        XCTAssertEqual(state.attachments, [attachment])

        state = reducer.reduce(state: state, intent: .loaded(roomA)).state
        state = reducer.reduce(state: state, intent: .sendMessage(now: now)).state
        XCTAssertEqual(state.composerText, "")
        XCTAssertTrue(state.attachments.isEmpty)

        state = reducer.reduce(state: state, intent: .sendFailed("HTTP 400 invalid_reply_target", roomId: "room-a")).state
        XCTAssertEqual(state.composerText, "첨부 확인")
        XCTAssertEqual(state.attachments, [attachment])
        XCTAssertEqual(state.errorMessage, "HTTP 400 invalid_reply_target")

        state = reducer.reduce(state: state, intent: .sendMessage(now: now)).state
        state = reducer.reduce(state: state, intent: .updateComposer("전송 중 새로 입력한 초안")).state
        state = reducer.reduce(state: state, intent: .messageSent(roomA, roomId: "room-a")).state
        XCTAssertEqual(state.composerText, "전송 중 새로 입력한 초안")
        XCTAssertEqual(state.draftsByRoomId["room-a"]?.composerText, "전송 중 새로 입력한 초안")

        state = reducer.reduce(state: state, intent: .updateAttachments([attachment])).state
        state = reducer.reduce(state: state, intent: .sendMessage(now: now)).state
        state = reducer.reduce(state: state, intent: .updateComposer("추가 입력")).state
        state = reducer.reduce(state: state, intent: .sendFailed("HTTP 500", roomId: "room-a")).state
        XCTAssertEqual(state.composerText, "전송 중 새로 입력한 초안\n추가 입력")
        XCTAssertEqual(state.attachments, [attachment])

        let haltedRoom = RoomSummary(
            id: "room-a",
            name: "룸 A",
            mode: "coordinator",
            state: "HALTED_LOOP",
            memberCount: 2,
            maxHops: 6,
            members: ["bot-a", "bot-b"]
        )
        let haltedState = RoomDetailState(roomId: "room-a", room: haltedRoom, composerText: "미전송 초안", attachments: [attachment], replyTarget: .all)
        let explicit = reducer.reduce(state: haltedState, intent: .resumeRoom(prompt: "명시 재개 지시", now: now))
        XCTAssertEqual(explicit.effects, [
            .postMessage(roomId: "room-a", content: "명시 재개 지시", turnSeq: 0, targetBotId: nil, attachments: [], sendMode: nil, resume: true)
        ])
        XCTAssertEqual(explicit.state.composerText, "미전송 초안")
        XCTAssertEqual(explicit.state.attachments, [attachment])
    }

    func testHaltedDraftRequiresVersionedResumeAndSurvivesAnotherDeviceWinning() {
        let reducer = RoomDetailReducer()
        let now = Date(timeIntervalSince1970: 1_796_217_000)
        let attachment = ChatAttachmentDraft(id: "a", name: "file.txt", mimeType: "text/plain", dataBase64: "YQ==", sizeBytes: 1)
        let target = RoomReplyTarget.bot(botId: "b", displayName: "두 번째")
        let resume = RoomDetailIntent.resumeRoom(prompt: nil, now: now)
        for status in ["HALTED_BUDGET", "HALTED_LOOP", "ESTOPPED", "ARCHIVED", "CLOSED", "PAUSED", "STOPPED", "HALTED"] {
            let room = RoomSummary(id: "r", name: "방", mode: "coordinator", state: status, memberCount: 2, maxHops: 6, turnSeq: 7, members: ["a", "b"])
            let draft = RoomDetailState(roomId: "r", room: room, composerText: " 확인 ", attachments: [attachment], replyTarget: target)
            let blocked = reducer.reduce(state: draft, intent: .sendMessage(now: now))
            XCTAssertEqual(blocked.state, draft)
            XCTAssertTrue(blocked.effects.isEmpty)
            let first = reducer.reduce(state: draft, intent: resume)
            guard status == "HALTED_BUDGET" || status == "HALTED_LOOP" else {
                XCTAssertEqual(first.state, draft)
                XCTAssertTrue(first.effects.isEmpty)
                continue
            }
            XCTAssertEqual(first.effects, [
                .postMessage(roomId: "r", content: "확인", turnSeq: 7, targetBotId: nil, attachments: [attachment], sendMode: nil, resume: true, replyTarget: target)
            ])
            XCTAssertTrue(reducer.reduce(state: first.state, intent: resume).effects.isEmpty)
            let failed = reducer.reduce(state: first.state, intent: .sendFailed("다른 기기에서 재개했습니다.", roomId: "r", code: "turn_seq_conflict"))
            XCTAssertEqual(failed.effects, [.fetchRoom(roomId: "r")])
            XCTAssertEqual(failed.state.composerText, draft.composerText)
            XCTAssertEqual(failed.state.attachments, draft.attachments)
            XCTAssertEqual(failed.state.replyTarget, target)
            XCTAssertTrue(reducer.reduce(state: failed.state, intent: resume).effects.isEmpty)
            let active = room.applying(RoomSummaryPatch(roomId: "r", state: "TURN_ACTIVE", turnSeq: 8))
            let refreshed = reducer.reduce(state: failed.state, intent: .loaded(active))
            XCTAssertTrue(reducer.reduce(state: refreshed.state, intent: resume).effects.isEmpty)
            let event = DeskRoomEvent.roomHalted(roomId: "r", state: status, chainId: nil, reason: nil)
            let halt = reducer.reduce(state: refreshed.state, intent: .realtimeEvent(event, receivedAt: now))
            XCTAssertEqual(halt.effects, [.fetchRoom(roomId: "r")])
            XCTAssertTrue(reducer.reduce(state: halt.state, intent: resume).effects.isEmpty)
        }
    }

    func testActiveMemberReplyTargetValidationAndReplyButtonGuard() {
        let reducer = RoomDetailReducer()
        let now = Date(timeIntervalSince1970: 1_796_218_000)
        let room = RoomSummary(
            id: "room-1",
            name: "활성 체크 룸",
            mode: "coordinator",
            state: "IDLE",
            memberCount: 2,
            maxHops: 6,
            members: ["bot-active", "bot-paused"],
            memberDetails: [
                RoomMemberDetail(botId: "bot-active", ordinal: 0, displayName: "활성 봇", state: "active"),
                RoomMemberDetail(botId: "bot-paused", ordinal: 1, displayName: "멈춘 봇", state: "paused")
            ]
        )

        var state = RoomDetailState(
            roomId: "room-1",
            room: room,
            composerText: "테스트",
            replyTarget: .bot(botId: "bot-paused", displayName: "멈춘 봇")
        )
        state = reducer.reduce(state: state, intent: .loaded(room)).state
        XCTAssertEqual(state.replyTarget, .auto)

        state = reducer.reduce(
            state: state,
            intent: .selectReplyTarget(.bot(botId: "bot-paused", displayName: "멈춘 봇"))
        ).state
        XCTAssertEqual(state.replyTarget, .auto)

        state = reducer.reduce(
            state: state,
            intent: .selectReplyTarget(.bot(botId: "bot-active", displayName: "활성 봇"))
        ).state
        XCTAssertEqual(state.replyTarget, .bot(botId: "bot-active", displayName: "활성 봇"))

        let sendRes = reducer.reduce(state: state, intent: .sendMessage(now: now))
        XCTAssertEqual(
            sendRes.effects,
            [.postMessage(roomId: "room-1", content: "테스트", turnSeq: 0, targetBotId: nil, attachments: [], sendMode: nil, resume: false, deepDrill: nil, replyTarget: .bot(botId: "bot-active", displayName: "활성 봇"))]
        )

        let activeMsg = RoomMessage(messageId: "m1", roomId: "room-1", senderRole: .assistant, senderBotId: "bot-active", content: "ok")
        let pausedMsg = RoomMessage(messageId: "m2", roomId: "room-1", senderRole: .assistant, senderBotId: "bot-paused", content: "ok")
        let removedMsg = RoomMessage(messageId: "m3", roomId: "room-1", senderRole: .assistant, senderBotId: "bot-removed", content: "ok")
        let systemAfMsg = RoomMessage(messageId: "m4", roomId: "room-1", senderRole: .system, senderBotId: "af-core", content: "af 완료")
        let unknownMsg = RoomMessage(messageId: "m5", roomId: "room-1", senderRole: .unknown("tool"), senderBotId: "bot-active", content: "tool")

        XCTAssertTrue(RoomDetailView.canReplyToMessage(activeMsg, in: room, botById: [:], canMutate: true))
        XCTAssertFalse(RoomDetailView.canReplyToMessage(activeMsg, in: room, botById: [:], canMutate: false))
        XCTAssertFalse(RoomDetailView.canReplyToMessage(pausedMsg, in: room, botById: [:], canMutate: true))
        XCTAssertFalse(RoomDetailView.canReplyToMessage(removedMsg, in: room, botById: [:], canMutate: true))
        XCTAssertFalse(RoomDetailView.canReplyToMessage(systemAfMsg, in: room, botById: [:], canMutate: true))
        XCTAssertFalse(RoomDetailView.canReplyToMessage(unknownMsg, in: room, botById: [:], canMutate: true))
    }

    func testPagingWindowPreservedAcrossSendCommitAndStaleLoadOlderToken() {
        let reducer = RoomDetailReducer()
        let all80 = (1...80).map { seq in
            RoomMessage(
                messageId: "m-\(seq)",
                roomId: "room-paged",
                senderRole: seq.isMultiple(of: 2) ? .assistant : .user,
                senderBotId: seq.isMultiple(of: 2) ? "bot-a" : nil,
                content: "메시지 \(seq)",
                turnSeq: seq
            )
        }
        let room80 = RoomSummary(
            id: "room-paged",
            name: "페이징 룸",
            mode: "coordinator",
            state: "IDLE",
            memberCount: 2,
            maxHops: 6,
            members: ["bot-a", "bot-b"],
            messages: all80
        )
        let page41To80 = RoomMessagesPage(
            roomId: "room-paged",
            messages: Array(all80.suffix(40)),
            hasMore: true,
            nextBeforeSeq: "41",
            totalCount: 80
        )

        var state = reducer.reduce(state: RoomDetailState(), intent: .open(roomId: "room-paged")).state
        state = reducer.reduce(state: state, intent: .loadedPage(room: room80, page: page41To80)).state
        XCTAssertEqual(state.room?.messages.count, 40)

        let msg81 = RoomMessage(messageId: "m-81", roomId: "room-paged", senderRole: .user, content: "새 메시지", turnSeq: 81)
        let fullRoom81 = room80.withMessages(all80 + [msg81])
        state = reducer.reduce(state: state, intent: .messageSent(fullRoom81, roomId: "room-paged")).state
        XCTAssertEqual(state.room?.messages.count, 41)
        XCTAssertEqual(state.room?.messages.first?.messageId, "m-41")
        XCTAssertEqual(state.room?.messages.last?.messageId, "m-81")
        XCTAssertTrue(state.hasMoreMessages)
        XCTAssertEqual(state.nextBeforeSeq, "41")

        let commitResult = RoomCardCommitResult(room: fullRoom81, execution: nil)
        state = reducer.reduce(
            state: state,
            intent: .ownerCardCommitted(cardId: "card-1", result: commitResult, roomId: "room-paged")
        ).state
        XCTAssertEqual(state.room?.messages.count, 41)
        XCTAssertEqual(state.room?.messages.first?.messageId, "m-41")

        let olderTrigger = reducer.reduce(state: state, intent: .loadOlderMessages)
        state = olderTrigger.state
        guard case .fetchOlderMessages(_, _, _, let token1)? = olderTrigger.effects.first else {
            return XCTFail("Expected fetchOlderMessages effect")
        }
        state = reducer.reduce(state: state, intent: .open(roomId: "room-other")).state
        state = reducer.reduce(state: state, intent: .open(roomId: "room-paged")).state
        state = reducer.reduce(state: state, intent: .loadedPage(room: room80, page: page41To80)).state
        let staleOlderPage = RoomMessagesPage(
            roomId: "room-paged",
            messages: Array(all80.prefix(40)),
            hasMore: false,
            nextBeforeSeq: nil
        )
        state = reducer.reduce(
            state: state,
            intent: .olderMessagesLoaded(roomId: "room-paged", page: staleOlderPage, requestToken: token1)
        ).state
        XCTAssertEqual(state.room?.messages.count, 40)
        XCTAssertTrue(state.hasMoreMessages)

        let olderBeforeRefresh = reducer.reduce(state: state, intent: .loadOlderMessages)
        state = olderBeforeRefresh.state
        guard case .fetchOlderMessages(_, _, _, let tokenBeforeGap)? = olderBeforeRefresh.effects.first else {
            return XCTFail("Expected fetchOlderMessages effect")
        }
        let farNewMessages = (130...169).map { seq in
            RoomMessage(
                messageId: "m-\(seq)",
                roomId: "room-paged",
                senderRole: .assistant,
                senderBotId: "bot-a",
                content: "먼 최신 \(seq)",
                turnSeq: seq
            )
        }
        let nonOverlappingPage = RoomMessagesPage(
            roomId: "room-paged",
            messages: farNewMessages,
            hasMore: true,
            nextBeforeSeq: "130",
            totalCount: 169
        )
        state = reducer.reduce(
            state: state,
            intent: .loadedPage(room: room80.withMessages(farNewMessages), page: nonOverlappingPage)
        ).state
        XCTAssertNil(state.activeLoadOlderRequestToken)
        XCTAssertFalse(state.isLoadingOlderMessages)
        XCTAssertEqual(state.nextBeforeSeq, "130")
        state = reducer.reduce(
            state: state,
            intent: .olderMessagesLoaded(roomId: "room-paged", page: staleOlderPage, requestToken: tokenBeforeGap)
        ).state
        XCTAssertEqual(state.room?.messages.count, 40)
        XCTAssertEqual(state.room?.messages.first?.messageId, "m-130")
    }

    func testUnifiedChatComposerShowsStopButtonOnlyWhenRunningWithEmptyDraftAndAttachments() {
        let sampleAttachment = ChatAttachmentDraft(
            id: "att-1",
            name: "spec.txt",
            mimeType: "text/plain",
            dataBase64: "YQ==",
            sizeBytes: 1
        )

        XCTAssertTrue(
            UnifiedChatComposer.showsStopButton(
                isRunning: true,
                text: "",
                attachments: [],
                hasStopHandler: true
            )
        )
        XCTAssertTrue(
            UnifiedChatComposer.showsStopButton(
                isRunning: true,
                text: "   \n\t  ",
                attachments: [],
                hasStopHandler: true
            )
        )
        XCTAssertFalse(
            UnifiedChatComposer.showsStopButton(
                isRunning: true,
                text: "방향 수정",
                attachments: [],
                hasStopHandler: true
            )
        )
        XCTAssertFalse(
            UnifiedChatComposer.showsStopButton(
                isRunning: true,
                text: "",
                attachments: [sampleAttachment],
                hasStopHandler: true
            )
        )
        XCTAssertFalse(
            UnifiedChatComposer.showsStopButton(
                isRunning: false,
                text: "",
                attachments: [],
                hasStopHandler: true
            )
        )
        XCTAssertFalse(
            UnifiedChatComposer.showsStopButton(
                isRunning: true,
                text: "",
                attachments: [],
                hasStopHandler: false
            )
        )
        XCTAssertFalse(
            UnifiedChatComposer.showsStopButton(
                isRunning: true,
                isSending: true,
                isStopping: false,
                text: "",
                attachments: [],
                hasStopHandler: true
            )
        )
        XCTAssertFalse(
            UnifiedChatComposer.showsStopButton(
                isRunning: true,
                isSending: false,
                isStopping: true,
                text: "",
                attachments: [],
                hasStopHandler: true
            )
        )
        XCTAssertTrue(
            UnifiedChatComposer.showsStoppingIndicator(
                isStopping: true,
                isSending: false,
                text: "",
                attachments: []
            )
        )
        XCTAssertFalse(
            UnifiedChatComposer.showsStoppingIndicator(
                isStopping: true,
                isSending: true,
                text: "",
                attachments: []
            )
        )
        XCTAssertFalse(
            UnifiedChatComposer.showsStoppingIndicator(
                isStopping: true,
                isSending: false,
                text: "추가 지시",
                attachments: []
            )
        )
        XCTAssertFalse(
            UnifiedChatComposer.showsStoppingIndicator(
                isStopping: true,
                isSending: false,
                text: "",
                attachments: [sampleAttachment]
            )
        )
    }

    func testProjectSessionInterruptReducerAndRepositoryEndpoint() async throws {
        let reducer = ProjectSessionReducer()
        let activeSession = ProjectSessionSummary(
            id: "sess-42",
            projectId: "proj-1",
            title: "프로젝트 세션",
            status: "running"
        )
        var state = ProjectSessionState(
            sessionId: "sess-42",
            projectName: "agentflow-desk",
            session: activeSession,
            isAwaitingReply: true,
            liveProgressLabel: "코드 점검 중"
        )
        XCTAssertTrue(state.isTurnInFlight)
        XCTAssertFalse(state.isInterrupting)

        let interruptResult = reducer.reduce(state: state, intent: .interruptSession)
        state = interruptResult.state
        XCTAssertTrue(state.isInterrupting)
        XCTAssertEqual(interruptResult.effects, [ProjectSessionEffect.postInterruptSession(sessionId: "sess-42")])

        let duplicateInterrupt = reducer.reduce(state: state, intent: .interruptSession)
        XCTAssertTrue(duplicateInterrupt.effects.isEmpty)

        let doneResult = reducer.reduce(state: state, intent: .sessionInterrupted(sessionId: "sess-42"))
        state = doneResult.state
        XCTAssertFalse(state.isInterrupting)
        XCTAssertFalse(state.isAwaitingReply)
        XCTAssertNil(state.liveProgressLabel)
        XCTAssertEqual(doneResult.effects, [ProjectSessionEffect.fetchSession(sessionId: "sess-42", generation: state.loadGeneration)])

        let retryInterrupt = reducer.reduce(state: state, intent: .interruptSession)
        let failedResult = reducer.reduce(
            state: retryInterrupt.state,
            intent: .interruptFailed(sessionId: "sess-42", message: "중단 실패")
        )
        XCTAssertFalse(failedResult.state.isInterrupting)
        XCTAssertEqual(failedResult.state.errorMessage, "중단 실패")

        let repo = try await makeRepo(scope: .standard)
        RoomReplyMockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            let response = HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!
            return (response, Data(#"{"ok":true,"status":"interrupted"}"#.utf8))
        }
        let status = try await repo.interruptSession(sessionId: "sess-42")
        XCTAssertEqual(status, "interrupted")
        let recorded = RoomReplyMockURLProtocol.requests()
        XCTAssertEqual(recorded.count, 1)
        XCTAssertEqual(recorded[0].httpMethod, "POST")
        XCTAssertEqual(recorded[0].url?.path, "/api/sessions/sess-42/interrupt")

        let readonlyRepo = try await makeRepo(scope: .readonly)
        do {
            _ = try await readonlyRepo.interruptSession(sessionId: "sess-42")
            XCTFail("Expected readonly interruptSession to throw")
        } catch let DomainError.serverRefused(code, _) {
            XCTAssertEqual(code, "mobile_readonly")
        }
    }

    @MainActor
    func testNarrowComposerStopModeAndRunningRoomLayoutSizeThatFits() {
        let candidates = [
            RoomMentionParser.MentionCandidate(botId: "bot-a", slug: "planner", displayName: "기획자"),
            RoomMentionParser.MentionCandidate(botId: "bot-b", slug: "reviewer", displayName: "리뷰어")
        ]
        let runningRoom = RoomSummary(
            id: "room-running-stop",
            name: "실행 중 그룹방",
            mode: "debate",
            state: "active",
            memberCount: 2,
            maxHops: 8,
            turnOwner: "bot-a",
            turnSeq: 2,
            hopCount: 2,
            members: ["bot-a", "bot-b"],
            memberDetails: [
                RoomMemberDetail(botId: "bot-a", ordinal: 0, displayName: "기획자", slug: "planner"),
                RoomMemberDetail(botId: "bot-b", ordinal: 1, displayName: "리뷰어", slug: "reviewer")
            ],
            workspacePath: "/tmp/desk-workspaces/rooms/room-running-stop",
            workspaceLabel: "room-running-stop"
        )
        let runningStore = RoomDetailStore(
            initialState: RoomDetailState(
                roomId: runningRoom.id,
                room: runningRoom,
                replyTarget: .auto,
                liveProgress: RoomProgressEvent(
                    roomId: runningRoom.id,
                    botId: "bot-a",
                    displayName: "기획자",
                    label: "요구사항 정리 중"
                ),
                progressStartedAt: Date().addingTimeInterval(-4),
                lastProgressAt: Date()
            ),
            reducer: RoomDetailReducer()
        ) { _, _ in }

        let awaitingIdleRoom = RoomSummary(
            id: "room-awaiting-stop",
            name: "응답 대기 그룹방",
            mode: "debate",
            state: "idle",
            memberCount: 2,
            maxHops: 8,
            members: ["bot-a", "bot-b"],
            memberDetails: [
                RoomMemberDetail(botId: "bot-a", ordinal: 0, displayName: "기획자", slug: "planner"),
                RoomMemberDetail(botId: "bot-b", ordinal: 1, displayName: "리뷰어", slug: "reviewer")
            ],
            workspacePath: "/tmp/desk-workspaces/rooms/room-awaiting-stop",
            workspaceLabel: "room-awaiting-stop"
        )
        let awaitingStore = RoomDetailStore(
            initialState: RoomDetailState(
                roomId: awaitingIdleRoom.id,
                room: awaitingIdleRoom,
                replyTarget: .auto,
                awaitingReplySince: Date().addingTimeInterval(-5)
            ),
            reducer: RoomDetailReducer()
        ) { _, _ in }
        XCTAssertFalse(awaitingStore.state.isRunning)
        XCTAssertNotNil(awaitingStore.state.awaitingReplySince)

        let runningProjectStore = ProjectSessionStore(
            initialState: ProjectSessionState(
                sessionId: "sess-running",
                projectName: "agentflow-desk",
                session: ProjectSessionSummary(id: "sess-running", projectId: "proj-1", title: "실행 중 프로젝트 세션", status: "running")
            ),
            reducer: ProjectSessionReducer()
        ) { _, _ in }

        let interruptingProjectStore = ProjectSessionStore(
            initialState: ProjectSessionState(
                sessionId: "sess-stopping",
                projectName: "agentflow-desk",
                session: ProjectSessionSummary(id: "sess-stopping", projectId: "proj-1", title: "중단 중 프로젝트 세션", status: "running"),
                isInterrupting: true
            ),
            reducer: ProjectSessionReducer()
        ) { _, _ in }

        #if os(macOS)
        for scheme in [ColorScheme.light, ColorScheme.dark] {
            let stopComposerView = NarrowRoomComposerHarness(
                initialText: "",
                isRunning: true,
                onStop: {},
                candidates: candidates,
                replyTarget: .auto,
                footerLabel: "room-running-stop"
            )
            .environment(\.colorScheme, scheme)
            let stopComposerController = NSHostingController(rootView: stopComposerView)
            let stopSize = stopComposerController.sizeThatFits(
                in: CGSize(width: 375, height: CGFloat.greatestFiniteMagnitude)
            )
            XCTAssertGreaterThan(stopSize.height, 44)
            XCTAssertLessThan(stopSize.height, 260)
            XCTAssertLessThanOrEqual(stopSize.width, 375.5)

            let stopRendered = Self.inspectHostedActionFrames(
                rootView: stopComposerView,
                size: CGSize(width: 375, height: stopSize.height)
            )
            let stopButtonRect = try? XCTUnwrap(stopRendered.framesById["composer-stop-button"])
            XCTAssertNotNil(stopButtonRect)
            if let rect = stopButtonRect {
                Self.assertUnclippedActionFrame(rect, within: stopRendered.hostRect)
            }
            XCTAssertNil(stopRendered.framesById["composer-send"])
            XCTAssertNil(stopRendered.framesById["composer-stopping-indicator"])

            let steerComposerView = NarrowRoomComposerHarness(
                initialText: "방향 수정 요청",
                isRunning: true,
                onStop: {},
                candidates: candidates,
                replyTarget: .auto,
                footerLabel: "room-running-stop"
            )
            .environment(\.colorScheme, scheme)
            let steerComposerController = NSHostingController(rootView: steerComposerView)
            let steerSize = steerComposerController.sizeThatFits(
                in: CGSize(width: 375, height: CGFloat.greatestFiniteMagnitude)
            )
            XCTAssertGreaterThan(steerSize.height, 44)
            XCTAssertLessThan(steerSize.height, 260)
            XCTAssertLessThanOrEqual(steerSize.width, 375.5)
            XCTAssertEqual(stopSize.height, steerSize.height, accuracy: 1.0)

            let steerRendered = Self.inspectHostedActionFrames(
                rootView: steerComposerView,
                size: CGSize(width: 375, height: steerSize.height)
            )
            XCTAssertNil(steerRendered.framesById["composer-stop-button"])
            let sendRect = steerRendered.framesById["composer-send"]
            XCTAssertNotNil(sendRect)
            if let rect = sendRect {
                Self.assertUnclippedActionFrame(rect, within: steerRendered.hostRect)
            }

            let stoppingComposerView = NarrowRoomComposerHarness(
                initialText: "",
                isRunning: true,
                isStopping: true,
                onStop: nil,
                candidates: candidates,
                replyTarget: .auto,
                footerLabel: "room-running-stop"
            )
            .environment(\.colorScheme, scheme)
            let stoppingComposerController = NSHostingController(rootView: stoppingComposerView)
            let stoppingSize = stoppingComposerController.sizeThatFits(
                in: CGSize(width: 375, height: CGFloat.greatestFiniteMagnitude)
            )
            XCTAssertEqual(stoppingSize.height, stopSize.height, accuracy: 1.0)
            let stoppingRendered = Self.inspectHostedActionFrames(
                rootView: stoppingComposerView,
                size: CGSize(width: 375, height: stoppingSize.height)
            )
            if let rect = stoppingRendered.framesById["composer-stopping-indicator"] {
                Self.assertUnclippedActionFrame(rect, within: stoppingRendered.hostRect)
            } else {
                XCTFail("Expected composer-stopping-indicator frame")
            }
            XCTAssertNil(stoppingRendered.framesById["composer-stop-button"])
            XCTAssertNil(stoppingRendered.framesById["composer-send"])

            let botStopComposerView = NarrowBotComposerStopHarness(isRunning: true, onStop: {})
                .environment(\.colorScheme, scheme)
            let botStopComposerController = NSHostingController(rootView: botStopComposerView)
            let botStopSize = botStopComposerController.sizeThatFits(
                in: CGSize(width: 375, height: CGFloat.greatestFiniteMagnitude)
            )
            XCTAssertGreaterThan(botStopSize.height, 44)
            XCTAssertLessThan(botStopSize.height, 220)
            XCTAssertLessThanOrEqual(botStopSize.width, 375.5)
            let botStopRendered = Self.inspectHostedActionFrames(
                rootView: botStopComposerView,
                size: CGSize(width: 375, height: botStopSize.height)
            )
            if let rect = botStopRendered.framesById["composer-stop-button"] {
                Self.assertUnclippedActionFrame(rect, within: botStopRendered.hostRect)
            } else {
                XCTFail("Expected bot composer-stop-button frame")
            }
            XCTAssertNil(botStopRendered.framesById["bot-composer-send"])

            let runningRoomView = RoomDetailView(
                roomId: runningRoom.id,
                initialRoomName: runningRoom.name,
                store: runningStore,
                allBots: [],
                realtimeClient: NoopRoomRealtimeClient()
            )
            .environment(\.colorScheme, scheme)
            let roomController = NSHostingController(rootView: runningRoomView)
            let roomSize = roomController.sizeThatFits(in: CGSize(width: 375, height: 700))
            XCTAssertGreaterThan(roomSize.height, 0)
            XCTAssertLessThanOrEqual(roomSize.width, 375.5)
            let roomRendered = Self.inspectHostedActionFrames(
                rootView: runningRoomView,
                size: CGSize(width: 375, height: 700)
            )
            if let rect = roomRendered.framesById["composer-stop-button"] {
                Self.assertUnclippedActionFrame(rect, within: roomRendered.hostRect)
            } else {
                XCTFail("Expected running RoomDetailView composer-stop-button frame")
            }
            XCTAssertNil(roomRendered.framesById["room-composer-send"])

            let awaitingRoomView = RoomDetailView(
                roomId: awaitingIdleRoom.id,
                initialRoomName: awaitingIdleRoom.name,
                store: awaitingStore,
                allBots: [],
                realtimeClient: NoopRoomRealtimeClient()
            )
            .environment(\.colorScheme, scheme)
            let awaitingRendered = Self.inspectHostedActionFrames(
                rootView: awaitingRoomView,
                size: CGSize(width: 375, height: 700)
            )
            if let rect = awaitingRendered.framesById["composer-stop-button"] {
                Self.assertUnclippedActionFrame(rect, within: awaitingRendered.hostRect)
            } else {
                XCTFail("Expected awaitingReplySince RoomDetailView composer-stop-button frame")
            }
            XCTAssertNil(awaitingRendered.framesById["room-composer-send"])

            let runningProjectView = ProjectSessionView(
                sessionId: "sess-running",
                projectName: "agentflow-desk",
                initialTitle: "실행 중 프로젝트 세션",
                store: runningProjectStore
            )
            .environment(\.colorScheme, scheme)
            let projectRunningRendered = Self.inspectHostedActionFrames(
                rootView: runningProjectView,
                size: CGSize(width: 375, height: 700)
            )
            if let rect = projectRunningRendered.framesById["composer-stop-button"] {
                Self.assertUnclippedActionFrame(rect, within: projectRunningRendered.hostRect)
            } else {
                XCTFail("Expected running ProjectSessionView composer-stop-button frame")
            }
            XCTAssertNil(projectRunningRendered.framesById["project-composer-send"])

            let interruptingProjectView = ProjectSessionView(
                sessionId: "sess-stopping",
                projectName: "agentflow-desk",
                initialTitle: "중단 중 프로젝트 세션",
                store: interruptingProjectStore
            )
            .environment(\.colorScheme, scheme)
            let projectStoppingRendered = Self.inspectHostedActionFrames(
                rootView: interruptingProjectView,
                size: CGSize(width: 375, height: 700)
            )
            if let rect = projectStoppingRendered.framesById["composer-stopping-indicator"] {
                Self.assertUnclippedActionFrame(rect, within: projectStoppingRendered.hostRect)
            } else {
                XCTFail("Expected interrupting ProjectSessionView composer-stopping-indicator frame")
            }
            XCTAssertNil(projectStoppingRendered.framesById["composer-stop-button"])

            let botThreadController = NSHostingController(
                rootView: BotLiveRunView(
                    botId: "bot-a",
                    botName: "기획자",
                    runId: "run-1",
                    hasPendingApproval: false,
                    onToggleBotState: { _ in },
                    onSendPrompt: { _, _, _, _ in },
                    onSubmitForm: { _, _ in },
                    onOpenApproval: { _ in },
                    onOpenApprovals: {}
                )
                .environment(\.colorScheme, scheme)
            )
            let botThreadSize = botThreadController.sizeThatFits(in: CGSize(width: 375, height: 700))
            XCTAssertGreaterThan(botThreadSize.height, 0)
            XCTAssertLessThanOrEqual(botThreadSize.width, 375.5)

            let schemeName = scheme == .dark ? "dark" : "light"
            let stopBtnDesc = stopButtonRect.map { "\(Int($0.width.rounded()))x\(Int($0.height.rounded()))" } ?? "nil"
            print(
                "IOS_LAYOUT_MEASURE scheme=\(schemeName)"
                    + " stopComposer=\(stopSize.width)x\(stopSize.height)"
                    + " steerComposer=\(steerSize.width)x\(steerSize.height)"
                    + " stoppingComposer=\(stoppingSize.width)x\(stoppingSize.height)"
                    + " stopBtn=\(stopBtnDesc)"
                    + " botStopComposer=\(botStopSize.width)x\(botStopSize.height)"
                    + " runningRoom=\(roomSize.width)x\(roomSize.height)"
                    + " botThread=\(botThreadSize.width)x\(botThreadSize.height)"
            )
        }
        #endif
    }

    #if os(macOS)
    @MainActor
    private static func inspectHostedActionFrames<Content: View>(
        rootView: Content,
        size: CGSize
    ) -> (hostRect: CGRect, framesById: [String: CGRect]) {
        let box = HostedFramesBox()
        let wrapped = rootView
            .frame(width: size.width, height: size.height)
            .onPreferenceChange(ComposerActionFramePreferenceKey.self) { next in
                box.frames = next
            }
        let hostingView = NSHostingView(rootView: wrapped)
        hostingView.frame = CGRect(origin: .zero, size: size)
        hostingView.layoutSubtreeIfNeeded()
        RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.01))
        hostingView.layoutSubtreeIfNeeded()
        return (CGRect(origin: .zero, size: size), box.frames)
    }

    private static func assertUnclippedActionFrame(
        _ rect: CGRect,
        within hostRect: CGRect,
        file: StaticString = #filePath,
        line: UInt = #line
    ) {
        XCTAssertGreaterThanOrEqual(rect.width, 44, file: file, line: line)
        XCTAssertGreaterThanOrEqual(rect.height, 44, file: file, line: line)
        XCTAssertGreaterThanOrEqual(rect.minX, hostRect.minX - 0.5, file: file, line: line)
        XCTAssertLessThanOrEqual(rect.maxX, hostRect.maxX + 0.5, file: file, line: line)
        XCTAssertGreaterThanOrEqual(rect.minY, hostRect.minY - 0.5, file: file, line: line)
        XCTAssertLessThanOrEqual(rect.maxY, hostRect.maxY + 0.5, file: file, line: line)
    }
    #endif
}

private final class HostedFramesBox: @unchecked Sendable {
    var frames: [String: CGRect] = [:]
}

private struct NarrowRoomComposerHarness: View {
    @State private var text: String
    @State private var attachments: [ChatAttachmentDraft] = []
    @FocusState private var isFocused: Bool
    let isRunning: Bool
    let isStopping: Bool
    let onStop: (() -> Void)?
    let candidates: [RoomMentionParser.MentionCandidate]
    let replyTarget: RoomReplyTarget
    let footerLabel: String

    init(
        initialText: String = "테스트 메시지",
        isRunning: Bool = false,
        isStopping: Bool = false,
        onStop: (() -> Void)? = nil,
        candidates: [RoomMentionParser.MentionCandidate],
        replyTarget: RoomReplyTarget,
        footerLabel: String
    ) {
        _text = State(initialValue: initialText)
        self.isRunning = isRunning
        self.isStopping = isStopping
        self.onStop = onStop
        self.candidates = candidates
        self.replyTarget = replyTarget
        self.footerLabel = footerLabel
    }

    var body: some View {
        UnifiedChatComposer(
            text: $text,
            placeholder: "그룹에 메시지 보내기, @로 봇 멘션",
            isSending: false,
            canSend: !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
            isRunning: isRunning,
            isStopping: isStopping,
            onStop: onStop,
            isFocused: $isFocused,
            attachments: $attachments,
            replyTargetConfig: UnifiedComposerReplyTargetConfig(
                selection: replyTarget,
                candidates: candidates,
                onSelect: { _ in }
            ),
            footerLabel: footerLabel,
            onSubmit: {}
        )
    }
}

private struct NarrowBotComposerStopHarness: View {
    @State private var text = ""
    @State private var attachments: [ChatAttachmentDraft] = []
    @FocusState private var isFocused: Bool
    let isRunning: Bool
    let onStop: (() -> Void)?

    var body: some View {
        UnifiedChatComposer(
            text: $text,
            placeholder: "기획자에게 말하기",
            isSending: false,
            canSend: false,
            isRunning: isRunning,
            onStop: onStop,
            isFocused: $isFocused,
            attachments: $attachments,
            textFieldIdentifier: "bot-composer-field",
            sendButtonIdentifier: "bot-composer-send",
            onSubmit: {}
        )
    }
}

private struct NoopRoomRealtimeClient: RoomRealtimeClient {
    func streamRoomEvents(roomId: String) -> AsyncStream<DeskRoomEvent> {
        AsyncStream { $0.finish() }
    }
}
