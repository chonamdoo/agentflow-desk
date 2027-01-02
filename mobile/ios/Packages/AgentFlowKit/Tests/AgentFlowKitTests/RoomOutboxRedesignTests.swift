@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

private final class LockedBox<Value>: @unchecked Sendable {
    private let lock = NSLock()
    private var value: Value

    init(_ value: Value) {
        self.value = value
    }

    func withLock<R>(_ body: (inout Value) -> R) -> R {
        lock.lock()
        defer { lock.unlock() }
        return body(&value)
    }
}

final class InMemoryRoomConfirmationStore: RoomConfirmationStore, @unchecked Sendable {
    private let keys = LockedBox<Set<String>>([])

    func isConfirmed(_ key: RoomConfirmationKey) -> Bool {
        keys.withLock { $0.contains(key.storageKey) }
    }

    func markConfirmed(_ key: RoomConfirmationKey) {
        keys.withLock { _ = $0.insert(key.storageKey) }
    }

    func clearConfirmation(_ key: RoomConfirmationKey) {
        keys.withLock { _ = $0.remove(key.storageKey) }
    }

    func clearConfirmations(storageScope: String, owner: String, slot: String) {
        let prefix = "af.room.confirmed.v2.\(storageScope).\(owner).\(slot)."
        keys.withLock { set in
            set = set.filter { !$0.hasPrefix(prefix) }
        }
    }

    func clearAllConfirmations(storageScope: String, owner: String) {
        let prefix = "af.room.confirmed.v2.\(storageScope).\(owner)."
        keys.withLock { set in
            set = set.filter { !$0.hasPrefix(prefix) }
        }
    }

    func count() -> Int {
        keys.withLock { $0.count }
    }
}

private final class FaultInjectingRoomOutboxFileSystem: RoomOutboxFileSystem, @unchecked Sendable {
    private let inner = LiveRoomOutboxFileSystem()
    private let blockedRemovalPaths = LockedBox<Set<String>>([])
    private let blockAllRemovals = LockedBox<Bool>(false)

    func setBlockAllRemovals(_ blocked: Bool) {
        blockAllRemovals.withLock { $0 = blocked }
    }

    func blockRemoval(of url: URL) {
        blockedRemovalPaths.withLock { _ = $0.insert(url.standardizedFileURL.path) }
    }

    func unblockRemoval(of url: URL) {
        blockedRemovalPaths.withLock { _ = $0.remove(url.standardizedFileURL.path) }
    }

    func readFile(at url: URL) throws -> Data {
        try inner.readFile(at: url)
    }

    func writeEncryptedFile(_ data: Data, to url: URL) throws {
        try inner.writeEncryptedFile(data, to: url)
    }

    func removeFile(at url: URL) throws {
        let path = url.standardizedFileURL.path
        let shouldFail = blockAllRemovals.withLock { $0 }
            || blockedRemovalPaths.withLock { $0.contains(path) }
        if shouldFail {
            throw CocoaError(.fileWriteNoPermission)
        }
        try inner.removeFile(at: url)
    }

    func removeDirectory(at url: URL) throws {
        let path = url.standardizedFileURL.path
        let shouldFail = blockAllRemovals.withLock { $0 }
            || blockedRemovalPaths.withLock { $0.contains(path) }
        if shouldFail {
            throw CocoaError(.fileWriteNoPermission)
        }
        try inner.removeDirectory(at: url)
    }

    func fileExists(at url: URL) -> Bool {
        inner.fileExists(at: url)
    }

    func listFiles(in directory: URL) throws -> [URL] {
        try inner.listFiles(in: directory)
    }
}

private final class OutboxRedesignMockURLProtocol: URLProtocol {
    private static let handlerBox = LockedBox<(@Sendable (URLRequest) throws -> (HTTPURLResponse, Data))?>(nil)

    static func configure(_ handler: @escaping @Sendable (URLRequest) throws -> (HTTPURLResponse, Data)) {
        handlerBox.withLock { $0 = handler }
    }

    static func reset() {
        handlerBox.withLock { $0 = nil }
    }

    override class func canInit(with request: URLRequest) -> Bool {
        true
    }

    override class func canonicalRequest(for request: URLRequest) -> URLRequest {
        request
    }

    override func startLoading() {
        let current = Self.handlerBox.withLock { $0 }
        guard let current else {
            client?.urlProtocol(self, didFailWithError: URLError(.badServerResponse))
            return
        }
        do {
            let (response, data) = try current(request)
            client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
            client?.urlProtocol(self, didLoad: data)
            client?.urlProtocolDidFinishLoading(self)
        } catch {
            client?.urlProtocol(self, didFailWithError: error)
        }
    }

    override func stopLoading() {}
}

private final class OutboxMemoryTokenStore: SecureTokenStore, @unchecked Sendable {
    private let tokens = LockedBox<[String: String]>([:])

    func saveToken(_ token: String, forKey key: String) throws {
        tokens.withLock { $0[key] = token }
    }

    func loadToken(forKey key: String) -> String? {
        tokens.withLock { $0[key] }
    }

    func deleteToken(forKey key: String) {
        tokens.withLock { _ = $0.removeValue(forKey: key) }
    }
}

private final class OutboxStubSigner: BiometricSigner, @unchecked Sendable {
    func existingPublicKey() -> String? { "pub" }
    func createKeyIfNeeded() throws -> String { "pub" }
    func sign(payload: String, reason: String) async -> Result<String, DomainError> { .success("sig") }
}

final class RoomOutboxRedesignTests: XCTestCase {
    override func tearDown() {
        OutboxRedesignMockURLProtocol.reset()
        super.tearDown()
    }

    private func makeProfile(id: String = "host-1", url: String = "https://desk-a.ts.net") throws -> RemoteHostProfile {
        RemoteHostProfile(
            id: id,
            label: id,
            baseURL: try XCTUnwrap(URL(string: url)),
            scope: .standard
        )
    }

    private func makeMockSession() -> URLSession {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [OutboxRedesignMockURLProtocol.self]
        return URLSession(configuration: config)
    }

    private static func readBody(_ request: URLRequest) -> Data {
        if let body = request.httpBody {
            return body
        }
        guard let stream = request.httpBodyStream else {
            return Data()
        }
        stream.open()
        defer { stream.close() }
        var data = Data()
        var buffer = [UInt8](repeating: 0, count: 4096)
        while stream.hasBytesAvailable {
            let count = stream.read(&buffer, maxLength: buffer.count)
            if count > 0 {
                data.append(buffer, count: count)
            } else {
                break
            }
        }
        return data
    }

    func testClearOwnerRetainsConfirmationWhenDeletionFailsAndReleasesOnlyAfterConfirmedDeletion() async throws {
        let folder = FileManager.default.temporaryDirectory.appending(path: "af-room-redesign-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: folder) }

        let confirmations = InMemoryRoomConfirmationStore()
        let fs = FaultInjectingRoomOutboxFileSystem()
        let outbox = RoomOutbox(directory: folder, confirmations: confirmations, fileSystem: fs)

        let profile = try makeProfile()
        let scopeA = String(repeating: "a", count: 64)
        let scopeB = String(repeating: "b", count: 64)
        let keyA = try RoomDeliveryKey(profile: profile, token: "tok-1", roomId: "room-a", scope: scopeA)
        let keyB = try RoomDeliveryKey(profile: profile, token: "tok-1", roomId: "room-b", scope: scopeB)
        let reqA = SendRoomMessageRequestDTO(content: "delivered-a", roomSendScope: scopeA, clientMessageId: "req-a")
        let reqB = SendRoomMessageRequestDTO(content: "delivered-b", roomSendScope: scopeB, clientMessageId: "req-b")
        let roomA = RoomSummary(id: "room-a", name: "A", mode: "coordinator", state: "COMPLETED", memberCount: 2, maxHops: 4)
        let roomB = RoomSummary(id: "room-b", name: "B", mode: "coordinator", state: "COMPLETED", memberCount: 2, maxHops: 4)

        fs.setBlockAllRemovals(true)
        do {
            _ = try await outbox.deliver(keyA, request: reqA, retry: nil) { _ in roomA }
            XCTFail("Expected RoomDeliveryConfirmed when file deletion fails")
        } catch let confirmed as RoomDeliveryConfirmed {
            XCTAssertEqual(confirmed.record, PendingRoomDelivery(id: "req-a", damaged: false, confirmed: true))
        }
        do {
            _ = try await outbox.deliver(keyB, request: reqB, retry: nil) { _ in roomB }
            XCTFail("Expected RoomDeliveryConfirmed when file deletion fails")
        } catch let confirmed as RoomDeliveryConfirmed {
            XCTAssertEqual(confirmed.record, PendingRoomDelivery(id: "req-b", damaged: false, confirmed: true))
        }

        let sendAttempts = LockedBox<Int>(0)
        do {
            _ = try await outbox.deliver(
                keyA,
                request: nil,
                retry: PendingRoomDelivery(id: "req-a", damaged: false, confirmed: true)
            ) { _ in
                sendAttempts.withLock { $0 += 1 }
                return roomA
            }
            XCTFail("Confirmed record must block retry")
        } catch {
            XCTAssertEqual(sendAttempts.withLock { $0 }, 0)
        }

        do {
            try await outbox.clear(owner: keyA.owner)
            XCTFail("Expected clear(owner:) to fail while deletion is blocked")
        } catch {
        }

        let afterFailedClear = RoomOutbox(directory: folder, confirmations: confirmations, fileSystem: fs)
        let pendingA1 = try await afterFailedClear.pending(keyA)
        let pendingB1 = try await afterFailedClear.pending(keyB)
        XCTAssertEqual(pendingA1, PendingRoomDelivery(id: "req-a", damaged: false, confirmed: true))
        XCTAssertEqual(pendingB1, PendingRoomDelivery(id: "req-b", damaged: false, confirmed: true))
        XCTAssertEqual(confirmations.count(), 2)

        do {
            try await afterFailedClear.discard(keyA, record: try XCTUnwrap(pendingA1))
            XCTFail("Expected discard to fail while deletion is blocked")
        } catch {
        }
        let pendingAAfterFailedDiscard = try await afterFailedClear.pending(keyA)
        XCTAssertEqual(pendingAAfterFailedDiscard, PendingRoomDelivery(id: "req-a", damaged: false, confirmed: true))

        fs.setBlockAllRemovals(false)
        let fileB = folder.appending(path: keyB.owner).appending(path: keyB.context.slot)
        fs.blockRemoval(of: fileB)
        do {
            try await afterFailedClear.clear(owner: keyA.owner)
            XCTFail("Expected partial clear failure when room B file cannot be deleted")
        } catch {
        }
        let pendingAAfterPartial = try await afterFailedClear.pending(keyA)
        let pendingBAfterPartial = try await afterFailedClear.pending(keyB)
        XCTAssertNil(pendingAAfterPartial)
        XCTAssertEqual(pendingBAfterPartial, PendingRoomDelivery(id: "req-b", damaged: false, confirmed: true))
        XCTAssertEqual(confirmations.count(), 1)

        fs.unblockRemoval(of: fileB)
        try await afterFailedClear.clear(owner: keyA.owner)
        let pendingBAfterFinalClear = try await afterFailedClear.pending(keyB)
        XCTAssertNil(pendingBAfterFinalClear)
        XCTAssertEqual(confirmations.count(), 0)
    }

    func testConfirmationKeysAreScopedByStorageDirectoryRouteAccountAndRequestId() async throws {
        let dir1 = FileManager.default.temporaryDirectory.appending(path: "af-room-dir1-\(UUID().uuidString)")
        let dir2 = FileManager.default.temporaryDirectory.appending(path: "af-room-dir2-\(UUID().uuidString)")
        defer {
            try? FileManager.default.removeItem(at: dir1)
            try? FileManager.default.removeItem(at: dir2)
        }

        let suiteName = "af.room.test.\(UUID().uuidString)"
        let sharedDefaults = UserDefaultsRoomConfirmationStore(suiteName: suiteName)
        defer { UserDefaults.standard.removePersistentDomain(forName: suiteName) }

        let fs = FaultInjectingRoomOutboxFileSystem()
        let outbox1 = RoomOutbox(directory: dir1, confirmations: sharedDefaults, fileSystem: fs)
        let outbox2 = RoomOutbox(directory: dir2, confirmations: sharedDefaults, fileSystem: fs)

        let profileRoute1 = try makeProfile(id: "same-id", url: "https://route-1.ts.net")
        let profileRoute2 = try makeProfile(id: "same-id", url: "https://route-2.ts.net")
        let scope = String(repeating: "c", count: 64)
        let key1 = try RoomDeliveryKey(profile: profileRoute1, token: "same-token", roomId: "room-1", scope: scope)
        let keyRoute2 = try RoomDeliveryKey(profile: profileRoute2, token: "same-token", roomId: "room-1", scope: scope)
        let keyAccount2 = try RoomDeliveryKey(profile: profileRoute1, token: "other-token", roomId: "room-1", scope: scope)

        XCTAssertNotEqual(key1.owner, keyRoute2.owner)
        XCTAssertNotEqual(key1.route, keyRoute2.route)
        XCTAssertNotEqual(key1.context.slot, keyRoute2.context.slot)
        XCTAssertNotEqual(key1.owner, keyAccount2.owner)
        XCTAssertNotEqual(key1.context.slot, keyAccount2.context.slot)

        let room = RoomSummary(id: "room-1", name: "R1", mode: "coordinator", state: "COMPLETED", memberCount: 2, maxHops: 4)
        let req = SendRoomMessageRequestDTO(content: "hello", roomSendScope: scope, clientMessageId: "same-req-id")

        fs.setBlockAllRemovals(true)
        do {
            _ = try await outbox1.deliver(key1, request: req, retry: nil) { _ in room }
            XCTFail("Expected RoomDeliveryConfirmed")
        } catch is RoomDeliveryConfirmed {
        }

        fs.setBlockAllRemovals(false)
        do {
            _ = try await outbox2.deliver(key1, request: req, retry: nil) { _ in
                throw URLError(.networkConnectionLost)
            }
            XCTFail("Expected RoomDeliveryDeferred")
        } catch is RoomDeliveryDeferred {
        }

        let p1 = try await outbox1.pending(key1)
        let p2 = try await outbox2.pending(key1)
        XCTAssertEqual(p1, PendingRoomDelivery(id: "same-req-id", damaged: false, confirmed: true))
        XCTAssertEqual(p2, PendingRoomDelivery(id: "same-req-id", damaged: false, confirmed: false))
    }

    func testReplyProgressRequiresAnAuthorizedReadOfTheSameChain() async throws {
        let folder = FileManager.default.temporaryDirectory.appending(path: "af-room-reply-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: folder) }

        let confirmations = InMemoryRoomConfirmationStore()
        let outbox = RoomOutbox(directory: folder, confirmations: confirmations)
        let tokenStore = OutboxMemoryTokenStore()
        let client = AgentFlowAPIClient(session: makeMockSession())
        let profileStore = RemoteProfileStore(tokenStore: tokenStore, apiClient: client, roomOutbox: outbox)
        let repo = LiveAgentFlowRepository(apiClient: client, profileStore: profileStore, signer: OutboxStubSigner())

        let profile = try makeProfile(id: "desk-1", url: "https://desk-1.ts.net")
        try await profileStore.saveProfile(profile, bearerToken: "tok-main")
        _ = try await profileStore.selectProfile(id: profile.id)
        let evidence = #"{"chainId":"c","complete":true,"pairs":[{"originMessageId":"q","recipientId":"b","executed":true,"handedOff":false,"replyMessageId":"a"}]}"#
        let observed = LockedBox<String?>(nil)
        OutboxRedesignMockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            XCTAssertEqual(request.httpMethod, "GET")
            let parts = url.pathComponents
            let room = parts[4]
            var status = 200
            let body: String
            if parts.count == 5 {
                body = #"{"roomId":"\#(room)","name":"readable","activeChainId":"c","replyProgress":\#(evidence)}"#
            } else {
                XCTAssertEqual(url.path, "/api/bots/rooms/\(room)/chains/c/reply-progress")
                switch room {
                case "offline":
                    XCTAssertEqual(observed.withLock { $0 }, room)
                    throw URLError(.timedOut)
                case "cancel": throw CancellationError()
                case "expired":
                    status = 401
                    body = "{}"
                case "denied":
                    status = 404
                    body = "{}"
                case "other": body = #"{"chainId":"other","replyProgress":\#(evidence)}"#
                case "missing": body = #"{"chainId":"c"}"#
                default: body = #"{"chainId":"c","replyProgress":\#(evidence)}"#
                }
            }
            return (try XCTUnwrap(HTTPURLResponse(url: url, statusCode: status, httpVersion: nil, headerFields: nil)), Data(body.utf8))
        }
        do {
            _ = try await repo.loadRoom(roomId: "offline", isCompletionRefresh: true) { summary in
                observed.withLock { $0 = summary.id }
            }
            XCTFail("An interrupted refresh cannot invalidate previously verified evidence")
        } catch DomainError.transportFailure {}
        do {
            _ = try await repo.loadRoom(roomId: "cancel", isCompletionRefresh: true)
            XCTFail("Cancelled refresh must not be treated as a successful empty snapshot")
        } catch is CancellationError {}
        for id in ["ok", "denied", "other", "missing", "offline"] {
            let room = try await repo.loadRoom(roomId: id).room
            XCTAssertEqual(room.name, "readable")
            XCTAssertEqual(room.replyProgress?.label, id == "ok" ? "답장 완료 1/1" : nil)
        }
        do {
            _ = try await repo.loadRoom(roomId: "expired")
            XCTFail("Session expiry must propagate")
        } catch let error as DomainError {
            XCTAssertEqual(error, .unauthorized)
        }
    }

    func testCrossRoom409RejectedWithoutDroppingOriginalRoomPendingRecord() async throws {
        let folder = FileManager.default.temporaryDirectory.appending(path: "af-room-409-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: folder) }

        let confirmations = InMemoryRoomConfirmationStore()
        let outbox = RoomOutbox(directory: folder, confirmations: confirmations)
        let tokenStore = OutboxMemoryTokenStore()
        let client = AgentFlowAPIClient(session: makeMockSession())
        let profileStore = RemoteProfileStore(tokenStore: tokenStore, apiClient: client, roomOutbox: outbox)
        let repo = LiveAgentFlowRepository(apiClient: client, profileStore: profileStore, signer: OutboxStubSigner())

        let profile = try makeProfile(id: "desk-1", url: "https://desk-1.ts.net")
        try await profileStore.saveProfile(profile, bearerToken: "tok-main")
        _ = try await profileStore.selectProfile(id: profile.id)
        let scopeA = String(repeating: "1", count: 64)
        let scopeB = String(repeating: "2", count: 64)

        OutboxRedesignMockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            let path = url.path
            if request.httpMethod == "GET" && path == "/api/bots/rooms/room-a" {
                let json = "{\"roomId\":\"room-a\",\"roomSendScope\":\"\(scopeA)\",\"maxHops\":6}"
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            }
            if request.httpMethod == "GET" && path == "/api/bots/rooms/room-b" {
                let json = "{\"roomId\":\"room-b\",\"roomSendScope\":\"\(scopeB)\",\"maxHops\":6}"
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            }
            if request.httpMethod == "POST" && path == "/api/bots/rooms/room-a/messages" {
                throw URLError(.networkConnectionLost)
            }
            if request.httpMethod == "POST" && path == "/api/bots/rooms/room-b/messages" {
                let body = try XCTUnwrap(try JSONSerialization.jsonObject(with: Self.readBody(request)) as? [String: Any])
                let code = (body["content"] as? String) ?? "room_message_id_conflict"
                let json = "{\"error\":{\"code\":\"\(code)\",\"message\":\"conflict \(code)\"}}"
                return (HTTPURLResponse(url: url, statusCode: 409, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            }
            throw URLError(.badURL)
        }

        let loadedRoomA = try await repo.loadRoom(roomId: "room-a")
        let loadedRoomB = try await repo.loadRoom(roomId: "room-b")
        let contextA = try XCTUnwrap(loadedRoomA.delivery)
        let contextB = try XCTUnwrap(loadedRoomB.delivery)
        let attachmentA = ChatAttachmentDraft(name: "spec.txt", mimeType: "text/plain", dataBase64: "c3BlYw==", sizeBytes: 4)
        let requestA = SendRoomMessageRequestDTO(
            content: "original room-a payload",
            roomSendScope: scopeA,
            clientMessageId: "req-room-a-001",
            turnSeq: 9,
            attachments: [attachmentA],
            sendMode: RoomSendMode.queue.rawValue,
            replyTarget: .bot(botId: "bot-a", displayName: "Bot A")
        )

        do {
            _ = try await repo.deliverRoomMessage(contextA, request: requestA)
            XCTFail("Expected response loss for room-a")
        } catch let deferred as RoomDeliveryDeferred {
            XCTAssertEqual(deferred.record, PendingRoomDelivery(id: "req-room-a-001", damaged: false, confirmed: false))
        }

        let failClosed409Codes = ["room_message_id_conflict", "unknown", "reserved"]
        for code in failClosed409Codes {
            let reqB = SendRoomMessageRequestDTO(
                content: code,
                roomSendScope: scopeB,
                clientMessageId: "req-room-b-\(code)"
            )
            do {
                _ = try await repo.deliverRoomMessage(contextB, request: reqB)
                XCTFail("Expected deferred 409 for \(code)")
            } catch let deferred as RoomDeliveryDeferred {
                XCTAssertEqual(deferred.record.id, "req-room-b-\(code)")
            }
            let pendingB = try await repo.pendingRoomMessage(contextB)
            XCTAssertEqual(pendingB?.id, "req-room-b-\(code)")
            try await repo.discardRoomMessage(contextB, record: try XCTUnwrap(pendingB))

            let stillPendingA = try await repo.pendingRoomMessage(contextA)
            XCTAssertEqual(stillPendingA, PendingRoomDelivery(id: "req-room-a-001", damaged: false, confirmed: false))
        }

        for refusedCode in ["turn_seq_conflict", "material_version_mismatch", "material_recipient_mismatch", "material_request_mismatch"] {
            let preExec409 = SendRoomMessageRequestDTO(
                content: refusedCode,
                roomSendScope: scopeB,
                clientMessageId: "req-room-b-\(refusedCode)"
            )
            do {
                _ = try await repo.deliverRoomMessage(contextB, request: preExec409)
                XCTFail("Expected pre-execution 409 refusal for \(refusedCode)")
            } catch let DomainError.serverRefused(code, _) {
                XCTAssertEqual(code, refusedCode)
            }
            let pendingBAfterPreExec = try await repo.pendingRoomMessage(contextB)
            XCTAssertNil(pendingBAfterPreExec)
        }
        let preservedPendingA = try await repo.pendingRoomMessage(contextA)
        XCTAssertEqual(preservedPendingA, PendingRoomDelivery(id: "req-room-a-001", damaged: false, confirmed: false))

        let mismatchedScopeReq = SendRoomMessageRequestDTO(
            content: "cross-room-scope-attempt",
            roomSendScope: scopeA,
            clientMessageId: "req-room-a-001"
        )
        do {
            _ = try await repo.deliverRoomMessage(contextB, request: mismatchedScopeReq)
            XCTFail("Expected mismatched scope rejection")
        } catch DomainError.invalidInput {
        }
        let stillIntactA = try await repo.pendingRoomMessage(contextA)
        XCTAssertEqual(stillIntactA, PendingRoomDelivery(id: "req-room-a-001", damaged: false, confirmed: false))

        let reducer = RoomDetailReducer()
        let roomASummary = RoomSummary(id: "room-a", name: "Room A", mode: "coordinator", state: "IDLE", memberCount: 2, maxHops: 6)
        let roomBSummary = RoomSummary(id: "room-b", name: "Room B", mode: "coordinator", state: "IDLE", memberCount: 2, maxHops: 6)
        let recordA = PendingRoomDelivery(id: "req-room-a-001", damaged: false, confirmed: false)
        let recordB = PendingRoomDelivery(id: "req-room-b-other", damaged: false, confirmed: false)
        let restoredDraftA = RoomComposerDraft(
            composerText: "original room-a payload",
            replyTarget: .bot(botId: "bot-a", displayName: "bot-a"),
            attachments: [attachmentA]
        )

        var state = RoomDetailState()
        state = reducer.reduce(state: state, intent: .open(roomId: "room-a")).state
        state = reducer.reduce(state: state, intent: .loaded(roomASummary)).state
        state = reducer.reduce(state: state, intent: .deliveryLoaded(roomId: "room-a", context: contextA, pending: recordA)).state
        XCTAssertEqual(state.pending, recordA)

        state = reducer.reduce(state: state, intent: .sendFailed("409 conflict", roomId: "room-b", code: "turn_seq_conflict")).state
        XCTAssertEqual(state.pending, recordA)
        XCTAssertEqual(state.delivery, contextA)
        XCTAssertNil(state.errorMessage)

        state = reducer.reduce(state: state, intent: .deliveryDeferred(contextB, recordB, message: "room-b 409")).state
        XCTAssertEqual(state.pending, recordA)
        XCTAssertEqual(state.delivery, contextA)
        XCTAssertNil(state.errorMessage)

        state = reducer.reduce(state: state, intent: .retryDelivery(recordA)).state
        XCTAssertTrue(state.isSending)

        state = reducer.reduce(state: state, intent: .open(roomId: "room-b")).state
        state = reducer.reduce(state: state, intent: .loaded(roomBSummary)).state
        state = reducer.reduce(state: state, intent: .deliveryLoaded(roomId: "room-b", context: contextB, pending: nil)).state
        state = reducer.reduce(state: state, intent: .updateComposer("draft in room-b")).state

        let crossRoomRejected = reducer.reduce(
            state: state,
            intent: .retryRejected(contextA, recordA, restoredDraftA, message: "turn_seq_conflict")
        )
        state = crossRoomRejected.state
        XCTAssertEqual(state.roomId, "room-b")
        XCTAssertEqual(state.composerText, "draft in room-b")
        XCTAssertNil(state.pending)
        XCTAssertEqual(state.pendingByRoomId["room-a"], recordA)
        XCTAssertEqual(state.draftsByRoomId["room-a"], restoredDraftA)

        state = reducer.reduce(state: state, intent: .open(roomId: "room-a")).state
        XCTAssertEqual(state.composerText, "original room-a payload")
        XCTAssertEqual(state.attachments, [attachmentA])
        XCTAssertEqual(state.replyTarget, .bot(botId: "bot-a", displayName: "bot-a"))

        state = reducer.reduce(state: state, intent: .updateComposer("")).state
        state = reducer.reduce(state: state, intent: .updateAttachments([])).state
        state = reducer.reduce(state: state, intent: .deliveryLoaded(roomId: "room-a", context: contextA, pending: recordA)).state
        let sameRoomRejected = reducer.reduce(
            state: state,
            intent: .retryRejected(contextA, recordA, restoredDraftA, message: "turn_seq_conflict")
        )
        XCTAssertEqual(sameRoomRejected.state.pending, recordA)
        XCTAssertEqual(sameRoomRejected.state.composerText, "original room-a payload")
        XCTAssertEqual(sameRoomRejected.state.attachments, [attachmentA])
        XCTAssertEqual(sameRoomRejected.effects, [RoomDetailEffect.fetchRoom(roomId: "room-a")])
    }

    func testRebootRestoresPendingSendOnlyForOriginalRouteAccountRoomWithOriginalRequestIdAndPayload() async throws {
        let folder = FileManager.default.temporaryDirectory.appending(path: "af-room-reboot-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: folder) }

        let suiteName = "af.room.reboot.\(UUID().uuidString)"
        let confirmations = UserDefaultsRoomConfirmationStore(suiteName: suiteName)
        defer { UserDefaults.standard.removePersistentDomain(forName: suiteName) }

        let routeA = try makeProfile(id: "host-a", url: "https://route-a.ts.net")
        let routeB = try makeProfile(id: "host-a", url: "https://route-b.ts.net")
        let scope = String(repeating: "d", count: 64)
        let otherScope = String(repeating: "e", count: 64)

        let originalKey = try RoomDeliveryKey(profile: routeA, token: "acct-alpha", roomId: "room-origin", scope: scope)
        let wrongRouteKey = try RoomDeliveryKey(profile: routeB, token: "acct-alpha", roomId: "room-origin", scope: scope)
        let wrongAccountKey = try RoomDeliveryKey(profile: routeA, token: "acct-beta", roomId: "room-origin", scope: scope)
        let wrongRoomKey = try RoomDeliveryKey(profile: routeA, token: "acct-alpha", roomId: "room-other", scope: scope)
        let wrongScopeKey = try RoomDeliveryKey(profile: routeA, token: "acct-alpha", roomId: "room-origin", scope: otherScope)

        let attachment = ChatAttachmentDraft(name: "photo.png", mimeType: "image/png", dataBase64: "iVBORw0K", sizeBytes: 6)

        for mode in RoomSendMode.allCases {
            let fixedId = "req-fixed-\(mode.rawValue)"
            let request = SendRoomMessageRequestDTO(
                content: "secret-payload-\(mode.rawValue)",
                roomSendScope: scope,
                clientMessageId: fixedId,
                turnSeq: 42,
                attachments: [attachment],
                sendMode: mode.rawValue,
                deepDrill: true,
                replyTarget: .bot(botId: "reviewer", displayName: "Reviewer")
            )

            let firstLaunch = RoomOutbox(directory: folder, confirmations: confirmations)
            let capturedOriginalBytes = LockedBox<Data?>(nil)
            do {
                _ = try await firstLaunch.deliver(originalKey, request: request, retry: nil) { data in
                    capturedOriginalBytes.withLock { $0 = data }
                    throw URLError(.networkConnectionLost)
                }
                XCTFail("Expected response loss")
            } catch let deferred as RoomDeliveryDeferred {
                XCTAssertEqual(deferred.record, PendingRoomDelivery(id: fixedId, damaged: false, confirmed: false))
            }

            let originalBytes = try XCTUnwrap(capturedOriginalBytes.withLock { $0 })
            let onDisk = try Data(contentsOf: folder.appending(path: originalKey.owner).appending(path: originalKey.context.slot))
            XCTAssertNil(onDisk.range(of: Data(request.content.utf8)))

            let rebooted = RoomOutbox(directory: folder, confirmations: confirmations)
            let pWrongRoute = try await rebooted.pending(wrongRouteKey)
            let pWrongAccount = try await rebooted.pending(wrongAccountKey)
            let pWrongRoom = try await rebooted.pending(wrongRoomKey)
            let pWrongScope = try await rebooted.pending(wrongScopeKey)
            XCTAssertNil(pWrongRoute)
            XCTAssertNil(pWrongAccount)
            XCTAssertNil(pWrongRoom)
            XCTAssertNil(pWrongScope)

            let restored = try await rebooted.pending(originalKey)
            XCTAssertEqual(restored, PendingRoomDelivery(id: fixedId, damaged: false, confirmed: false))

            let replayedBytes = LockedBox<Data?>(nil)
            _ = try await rebooted.deliver(originalKey, request: nil, retry: restored) { data in
                replayedBytes.withLock { $0 = data }
                return RoomSummary(id: "room-origin", name: "Origin", mode: "coordinator", state: "COMPLETED", memberCount: 2, maxHops: 4)
            }
            let sentOnRetry = try XCTUnwrap(replayedBytes.withLock { $0 })
            XCTAssertEqual(sentOnRetry, originalBytes)

            let decoded = try JSONDecoder().decode(SendRoomMessageRequestDTO.self, from: sentOnRetry)
            XCTAssertEqual(decoded.clientMessageId, fixedId)
            XCTAssertEqual(decoded.roomSendScope, scope)
            XCTAssertEqual(decoded.content, request.content)
            XCTAssertEqual(decoded.turnSeq, 42)
            XCTAssertEqual(decoded.sendMode, mode.rawValue)
            XCTAssertEqual(decoded.deepDrill, true)
            XCTAssertEqual(decoded.replyTarget?.mode, "bot")
            XCTAssertEqual(decoded.replyTarget?.botId, "reviewer")
            XCTAssertEqual(decoded.attachments?.first?.dataBase64, attachment.dataBase64)

            let cleared = try await rebooted.pending(originalKey)
            XCTAssertNil(cleared)
        }
    }

    func testPriorR1R2R3CounterexamplesZeroDuplicateSendsAndZeroLeaks() async throws {
        let folder = FileManager.default.temporaryDirectory.appending(path: "af-room-r123-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: folder) }

        let confirmations = InMemoryRoomConfirmationStore()
        let outbox = RoomOutbox(directory: folder, confirmations: confirmations)
        let profile = try makeProfile(id: "host-1", url: "https://desk.ts.net")
        let scope = String(repeating: "f", count: 64)
        let key = try RoomDeliveryKey(profile: profile, token: "tok-1", roomId: "r-1", scope: scope)

        let reqReadonly = SendRoomMessageRequestDTO(content: "blocked", roomSendScope: scope, clientMessageId: "req-ro")
        do {
            _ = try await outbox.deliver(key, request: reqReadonly, retry: nil) { _ in
                throw DomainError.serverRefused(code: "mobile_readonly", message: "readonly")
            }
            XCTFail("Expected readonly refusal")
        } catch let DomainError.serverRefused(code, _) {
            XCTAssertEqual(code, "mobile_readonly")
        }
        let noGhostPending = try await outbox.pending(key)
        XCTAssertNil(noGhostPending)

        let reqRetryKeep = SendRoomMessageRequestDTO(content: "keep-on-403", roomSendScope: scope, clientMessageId: "req-403")
        do {
            _ = try await outbox.deliver(key, request: reqRetryKeep, retry: nil) { _ in
                throw URLError(.timedOut)
            }
            XCTFail("Expected deferred")
        } catch is RoomDeliveryDeferred {
        }
        let loadedPending403 = try await outbox.pending(key)
        let pending403 = try XCTUnwrap(loadedPending403)
        do {
            _ = try await outbox.deliver(key, request: nil, retry: pending403) { _ in
                throw RoomRequestRefused(cause: .serverRefused(code: "mobile_readonly", message: "readonly"))
            }
            XCTFail("Expected deferred on retry 403")
        } catch let deferred as RoomDeliveryDeferred {
            XCTAssertEqual(deferred.record, pending403)
        }
        let keptAfter403 = try await outbox.pending(key)
        XCTAssertEqual(keptAfter403, pending403)

        do {
            _ = try await outbox.deliver(key, request: nil, retry: pending403) { _ in
                throw RoomRequestRefused(cause: .serverRefused(code: "room_sender_changed", message: "sender"))
            }
            XCTFail("Expected deferred on sender change")
        } catch let deferred as RoomDeliveryDeferred {
            XCTAssertEqual(deferred.record, pending403)
        }

        for refusedCode in ["turn_seq_conflict", "room_not_active", "material_version_mismatch", "material_recipient_mismatch", "material_request_mismatch"] {
            do {
                _ = try await outbox.deliver(key, request: nil, retry: pending403) { _ in
                    throw RoomRequestRefused(cause: .serverRefused(code: refusedCode, message: "conflict"))
                }
                XCTFail("Expected RoomRetryRejected for \(refusedCode)")
            } catch let rejected as RoomRetryRejected {
                XCTAssertEqual(rejected.draft.composerText, "keep-on-403")
            }
        }
        let keptAfterTurnSeq = try await outbox.pending(key)
        XCTAssertEqual(keptAfterTurnSeq, pending403)
        try await outbox.discard(key, record: pending403)
        let afterDiscard = try await outbox.pending(key)
        XCTAssertNil(afterDiscard)

        let tokenStore = OutboxMemoryTokenStore()
        let client = AgentFlowAPIClient(session: makeMockSession())
        let profileStore = RemoteProfileStore(tokenStore: tokenStore, apiClient: client, roomOutbox: outbox)
        try await profileStore.saveProfile(profile, bearerToken: "tok-1")
        _ = try await profileStore.selectProfile(id: profile.id)
        let reqBeforeRepair = SendRoomMessageRequestDTO(content: "before-repair", roomSendScope: scope, clientMessageId: "req-rep")
        do {
            _ = try await outbox.deliver(key, request: reqBeforeRepair, retry: nil) { _ in
                throw URLError(.networkConnectionLost)
            }
            XCTFail("Expected deferred")
        } catch is RoomDeliveryDeferred {
        }
        let updatedRouteProfile = try makeProfile(id: "host-1", url: "https://desk-repaired.ts.net")
        try await profileStore.saveProfile(updatedRouteProfile, bearerToken: "tok-2")
        let oldOwnerPending = try await outbox.pending(key)
        XCTAssertNil(oldOwnerPending)

        let reducer = RoomDetailReducer()
        let roomA = RoomSummary(id: "a", name: "A", mode: "coordinator", state: "IDLE", memberCount: 2, maxHops: 6)
        let slot1 = RoomDeliveryContext(roomId: roomA.id, scope: "first", slot: "1")
        let slot2 = RoomDeliveryContext(roomId: roomA.id, scope: "second", slot: "2")
        let rec = PendingRoomDelivery(id: "record", damaged: false)
        var state = RoomDetailState()
        func apply(_ intent: RoomDetailIntent) {
            state = reducer.reduce(state: state, intent: intent).state
        }
        apply(.open(roomId: roomA.id))
        apply(.loaded(roomA))
        apply(.deliveryLoaded(roomId: roomA.id, context: slot1, pending: nil))
        apply(.updateComposer("first"))
        apply(.sendMessage(now: Date(timeIntervalSince1970: 0)))
        apply(.open(roomId: "b"))
        apply(.open(roomId: roomA.id))
        apply(.loaded(roomA))
        apply(.deliveryLoaded(roomId: roomA.id, context: slot1, pending: rec))
        XCTAssertFalse(state.canStartDelivery)
        XCTAssertNil(state.pending)
        apply(.messageSent(roomA, roomId: roomA.id))
        XCTAssertTrue(state.canStartDelivery)

        apply(.updateComposer("private"))
        apply(.deliveryLoaded(roomId: roomA.id, context: nil, pending: nil))
        XCTAssertEqual(state.composerText, "private")
        XCTAssertFalse(state.canStartDelivery)

        apply(.deliveryLoaded(roomId: roomA.id, context: slot1, pending: nil))
        XCTAssertEqual(state.composerText, "private")

        apply(.open(roomId: "b"))
        apply(.open(roomId: roomA.id))
        apply(.loaded(roomA))
        apply(.deliveryLoaded(roomId: roomA.id, context: slot2, pending: nil))
        apply(.deliveryDeferred(slot1, rec, message: "stale"))
        XCTAssertNil(state.pending)
        XCTAssertEqual(state.delivery?.slot, "2")
        XCTAssertEqual(state.composerText, "")
        XCTAssertTrue(state.canStartDelivery)

        let confirmedRecord = PendingRoomDelivery(id: "rec-confirmed", damaged: false, confirmed: true)
        apply(.deliveryConfirmed(slot2, roomA, confirmedRecord))
        XCTAssertEqual(state.pending, confirmedRecord)
        XCTAssertFalse(state.canStartDelivery)
        let retryConfirmed = reducer.reduce(state: state, intent: .retryDelivery(confirmedRecord))
        XCTAssertTrue(retryConfirmed.effects.isEmpty)

        apply(.resetForConnectionChange)
        XCTAssertNil(state.roomId)
        XCTAssertNil(state.delivery)
        XCTAssertNil(state.pending)
        XCTAssertTrue(state.pendingByRoomId.isEmpty)
        XCTAssertTrue(state.draftsByRoomId.isEmpty)

        let freshReq1 = SendRoomMessageRequestDTO(content: "same text", roomSendScope: scope)
        let freshReq2 = SendRoomMessageRequestDTO(content: "same text", roomSendScope: scope)
        XCTAssertNotEqual(freshReq1.clientMessageId, freshReq2.clientMessageId)

        let concurrentCalls = LockedBox<Int>(0)
        let (enteredStream, enteredContinuation) = AsyncStream<Void>.makeStream()
        let (releaseStream, releaseContinuation) = AsyncStream<Void>.makeStream()
        let keyConcurrent = try RoomDeliveryKey(profile: profile, token: "tok-concurrent", roomId: "r-conc", scope: scope)
        let reqConc = SendRoomMessageRequestDTO(content: "once", roomSendScope: scope, clientMessageId: "req-conc-1")
        let firstTask = Task {
            try await outbox.deliver(keyConcurrent, request: reqConc, retry: nil) { _ in
                concurrentCalls.withLock { $0 += 1 }
                enteredContinuation.yield(())
                var iterator = releaseStream.makeAsyncIterator()
                _ = await iterator.next()
                return RoomSummary(id: "r-conc", name: "C", mode: "coordinator", state: "COMPLETED", memberCount: 2, maxHops: 4)
            }
        }
        var enteredIter = enteredStream.makeAsyncIterator()
        _ = await enteredIter.next()
        do {
            _ = try await outbox.deliver(keyConcurrent, request: reqConc, retry: nil) { _ in
                concurrentCalls.withLock { $0 += 1 }
                return RoomSummary(id: "r-conc", name: "C", mode: "coordinator", state: "COMPLETED", memberCount: 2, maxHops: 4)
            }
            XCTFail("Expected concurrent send rejection")
        } catch DomainError.invalidInput {
        }
        releaseContinuation.yield(())
        releaseContinuation.finish()
        enteredContinuation.finish()
        _ = try await firstTask.value
        XCTAssertEqual(concurrentCalls.withLock { $0 }, 1)

        let keyDamaged = try RoomDeliveryKey(profile: profile, token: "tok-damaged", roomId: "r-dmg", scope: scope)
        let dmgFile = folder.appending(path: keyDamaged.owner).appending(path: keyDamaged.context.slot)
        try FileManager.default.createDirectory(at: dmgFile.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Data("corrupted-ciphertext".utf8).write(to: dmgFile)
        let loadedDamaged = try await outbox.pending(keyDamaged)
        let damagedPending = try XCTUnwrap(loadedDamaged)
        XCTAssertTrue(damagedPending.damaged)
        let dmgCalls = LockedBox<Int>(0)
        do {
            _ = try await outbox.deliver(keyDamaged, request: nil, retry: damagedPending) { _ in
                dmgCalls.withLock { $0 += 1 }
                return RoomSummary(id: "r-dmg", name: "D", mode: "coordinator", state: "COMPLETED", memberCount: 2, maxHops: 4)
            }
            XCTFail("Damaged record must not be retried")
        } catch {
            XCTAssertEqual(dmgCalls.withLock { $0 }, 0)
        }
        try await outbox.discard(keyDamaged, record: damagedPending)
        let dmgAfterDiscard = try await outbox.pending(keyDamaged)
        XCTAssertNil(dmgAfterDiscard)
    }

    func testR2BlockingRetryRejectedRestoresDraftAfterTargetSendAndABAReturn() {
        let reducer = RoomDetailReducer()
        let roomA = RoomSummary(id: "room-a", name: "A", mode: "coordinator", state: "IDLE", memberCount: 2, maxHops: 6, members: ["bot-a", "bot-b"])
        let roomB = RoomSummary(id: "room-b", name: "B", mode: "coordinator", state: "IDLE", memberCount: 2, maxHops: 6, members: ["bot-a", "bot-b"])
        let contextA = RoomDeliveryContext(roomId: "room-a", scope: String(repeating: "a", count: 64), slot: "slot-a")
        let contextB = RoomDeliveryContext(roomId: "room-b", scope: String(repeating: "b", count: 64), slot: "slot-b")
        let recordA = PendingRoomDelivery(id: "req-a-r2", damaged: false, confirmed: false)
        let attachment = ChatAttachmentDraft(name: "doc.txt", mimeType: "text/plain", dataBase64: "ZG9j", sizeBytes: 3)
        let draftA = RoomComposerDraft(
            composerText: "targeted-message",
            replyTarget: .bot(botId: "bot-a", displayName: "bot-a"),
            attachments: [attachment]
        )

        var state = RoomDetailState()
        state = reducer.reduce(state: state, intent: .open(roomId: "room-a")).state
        state = reducer.reduce(state: state, intent: .loaded(roomA)).state
        state = reducer.reduce(state: state, intent: .deliveryLoaded(roomId: "room-a", context: contextA, pending: nil)).state
        state = reducer.reduce(state: state, intent: .selectReplyTarget(.bot(botId: "bot-a", displayName: "Bot A"))).state
        state = reducer.reduce(state: state, intent: .updateComposer("targeted-message")).state
        state = reducer.reduce(state: state, intent: .updateAttachments([attachment])).state
        state = reducer.reduce(state: state, intent: .sendMessage(now: Date(timeIntervalSince1970: 10))).state
        state = reducer.reduce(state: state, intent: .deliveryDeferred(contextA, recordA, message: "lost")).state
        XCTAssertEqual(state.draftsByRoomId["room-a"]?.composerText, "")
        XCTAssertEqual(state.draftsByRoomId["room-a"]?.replyTarget, .bot(botId: "bot-a", displayName: "Bot A"))
        XCTAssertFalse(state.draftsByRoomId["room-a"]?.isEmpty ?? true)

        state = reducer.reduce(state: state, intent: .retryDelivery(recordA)).state
        state = reducer.reduce(state: state, intent: .open(roomId: "room-b")).state
        state = reducer.reduce(state: state, intent: .loaded(roomB)).state
        state = reducer.reduce(state: state, intent: .deliveryLoaded(roomId: "room-b", context: contextB, pending: nil)).state

        let awayRejected = reducer.reduce(
            state: state,
            intent: .retryRejected(contextA, recordA, draftA, message: "turn_seq_conflict")
        )
        XCTAssertEqual(awayRejected.state.draftsByRoomId["room-a"], draftA)
        XCTAssertEqual(awayRejected.state.pendingByRoomId["room-a"], recordA)
        XCTAssertEqual(awayRejected.state.roomId, "room-b")

        var abaState = RoomDetailState()
        abaState = reducer.reduce(state: abaState, intent: .open(roomId: "room-a")).state
        abaState = reducer.reduce(state: abaState, intent: .loaded(roomA)).state
        abaState = reducer.reduce(state: abaState, intent: .deliveryLoaded(roomId: "room-a", context: contextA, pending: recordA)).state
        abaState = reducer.reduce(state: abaState, intent: .retryDelivery(recordA)).state
        abaState = reducer.reduce(state: abaState, intent: .open(roomId: "room-b")).state
        abaState = reducer.reduce(state: abaState, intent: .open(roomId: "room-a")).state
        XCTAssertNil(abaState.pending)
        XCTAssertEqual(abaState.pendingByRoomId["room-a"], recordA)

        let abaRejected = reducer.reduce(
            state: abaState,
            intent: .retryRejected(contextA, recordA, draftA, message: "turn_seq_conflict")
        )
        XCTAssertEqual(abaRejected.state.composerText, "targeted-message")
        XCTAssertEqual(abaRejected.state.attachments, [attachment])
        XCTAssertEqual(abaRejected.state.replyTarget, .bot(botId: "bot-a", displayName: "bot-a"))
        XCTAssertEqual(abaRejected.state.draftsByRoomId["room-a"], draftA)
        XCTAssertEqual(abaRejected.state.pending, recordA)
        XCTAssertEqual(abaRejected.effects, [RoomDetailEffect.fetchRoom(roomId: "room-a")])

        let senderChanged = reducer.reduce(
            state: abaRejected.state,
            intent: .sendFailed("sender changed", roomId: "room-a", code: "room_sender_changed")
        )
        XCTAssertTrue(senderChanged.state.isLoading)
        XCTAssertEqual(senderChanged.effects, [RoomDetailEffect.fetchRoom(roomId: "room-a")])
    }

    func testR2ContainerRelocationPreservesConfirmedStateAndProfileCleanupIsNonFatal() async throws {
        let baseTemp = FileManager.default.temporaryDirectory.appending(path: "af-room-r2-reloc-\(UUID().uuidString)")
        let container1 = baseTemp.appending(path: "container-uuid-1").appending(path: "PendingRooms")
        let container2 = baseTemp.appending(path: "container-uuid-2").appending(path: "PendingRooms")
        defer { try? FileManager.default.removeItem(at: baseTemp) }

        let suiteName = "af.room.r2.reloc.\(UUID().uuidString)"
        let sharedDefaults = UserDefaultsRoomConfirmationStore(suiteName: suiteName)
        defer { UserDefaults.standard.removePersistentDomain(forName: suiteName) }

        let fs = FaultInjectingRoomOutboxFileSystem()
        let outbox1 = RoomOutbox(
            directory: container1,
            storageScope: RoomOutbox.defaultStorageScope,
            confirmations: sharedDefaults,
            fileSystem: fs
        )
        let profile = try makeProfile(id: "reloc-host", url: "https://reloc-a.ts.net")
        let scope = String(repeating: "7", count: 64)
        let key = try RoomDeliveryKey(profile: profile, token: "tok-reloc", roomId: "room-reloc", scope: scope)
        let req = SendRoomMessageRequestDTO(content: "confirmed-before-update", roomSendScope: scope, clientMessageId: "req-reloc-1")
        let summary = RoomSummary(id: "room-reloc", name: "R", mode: "coordinator", state: "COMPLETED", memberCount: 2, maxHops: 4)

        fs.setBlockAllRemovals(true)
        do {
            _ = try await outbox1.deliver(key, request: req, retry: nil) { _ in summary }
            XCTFail("Expected RoomDeliveryConfirmed")
        } catch let confirmed as RoomDeliveryConfirmed {
            XCTAssertTrue(confirmed.record.confirmed)
        }

        try FileManager.default.createDirectory(at: container2.deletingLastPathComponent(), withIntermediateDirectories: true)
        try FileManager.default.moveItem(at: container1, to: container2)

        let outbox2 = RoomOutbox(
            directory: container2,
            storageScope: RoomOutbox.defaultStorageScope,
            confirmations: sharedDefaults,
            fileSystem: fs
        )
        let relocatedPending = try await outbox2.pending(key)
        XCTAssertEqual(relocatedPending, PendingRoomDelivery(id: "req-reloc-1", damaged: false, confirmed: true))

        let retryCalls = LockedBox<Int>(0)
        do {
            _ = try await outbox2.deliver(key, request: nil, retry: relocatedPending) { _ in
                retryCalls.withLock { $0 += 1 }
                return summary
            }
            XCTFail("Confirmed record after container relocation must block retry")
        } catch {
            XCTAssertEqual(retryCalls.withLock { $0 }, 0)
        }

        let tokenStore = OutboxMemoryTokenStore()
        let client = AgentFlowAPIClient(session: makeMockSession())
        let profileStore = RemoteProfileStore(tokenStore: tokenStore, apiClient: client, roomOutbox: outbox2)
        try await profileStore.saveProfile(profile, bearerToken: "tok-reloc")
        _ = try await profileStore.selectProfile(id: profile.id)

        let rotatedProfile = try makeProfile(id: "reloc-host", url: "https://reloc-b.ts.net")
        try await profileStore.saveProfile(rotatedProfile, bearerToken: "tok-reloc-2")
        let stillConfirmedAfterBlockedSave = try await outbox2.pending(key)
        XCTAssertEqual(stillConfirmedAfterBlockedSave, PendingRoomDelivery(id: "req-reloc-1", damaged: false, confirmed: true))

        try await profileStore.deleteProfile(id: rotatedProfile.id)

        fs.setBlockAllRemovals(false)
        let routeOnlyProfileA = try makeProfile(id: "route-only-host", url: "https://route-old.ts.net")
        let routeOnlyProfileB = try makeProfile(id: "route-only-host", url: "https://route-new.ts.net")
        let keyRouteOld = try RoomDeliveryKey(profile: routeOnlyProfileA, token: "tok-same", roomId: "room-r", scope: scope)
        try await profileStore.saveProfile(routeOnlyProfileA, bearerToken: "tok-same")
        let reqRoute = SendRoomMessageRequestDTO(content: "route-change", roomSendScope: scope, clientMessageId: "req-route-1")
        do {
            _ = try await outbox2.deliver(keyRouteOld, request: reqRoute, retry: nil) { _ in
                throw URLError(.networkConnectionLost)
            }
            XCTFail("Expected deferred")
        } catch is RoomDeliveryDeferred {
        }
        let pendingBeforeRouteChange = try await outbox2.pending(keyRouteOld)
        XCTAssertNotNil(pendingBeforeRouteChange)

        try await profileStore.saveProfile(routeOnlyProfileB, bearerToken: nil)
        let pendingAfterRouteOnlyChange = try await outbox2.pending(keyRouteOld)
        XCTAssertNil(pendingAfterRouteOnlyChange)
        try await profileStore.deleteProfile(id: routeOnlyProfileB.id)
    }

    func testR3RetryReconcilesReadOnlyBeforePostAndFailsClosedOnUnknownReservedOrGetFailure() async throws {
        let folder = FileManager.default.temporaryDirectory.appending(path: "af-room-r3-reconcile-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: folder) }

        let confirmations = InMemoryRoomConfirmationStore()
        let outbox = RoomOutbox(directory: folder, confirmations: confirmations)
        let tokenStore = OutboxMemoryTokenStore()
        let client = AgentFlowAPIClient(session: makeMockSession())
        let profileStore = RemoteProfileStore(tokenStore: tokenStore, apiClient: client, roomOutbox: outbox)
        let repo = LiveAgentFlowRepository(apiClient: client, profileStore: profileStore, signer: OutboxStubSigner())

        let profile = try makeProfile(id: "reconcile-host", url: "https://reconcile.ts.net")
        try await profileStore.saveProfile(profile, bearerToken: "tok-rec")
        _ = try await profileStore.selectProfile(id: profile.id)
        defer { Task { try? await profileStore.deleteProfile(id: profile.id) } }

        let scope = String(repeating: "9", count: 64)
        let otherScope = String(repeating: "8", count: 64)
        let getMode = LockedBox<String>("clean")
        let postCalls = LockedBox<Int>(0)
        let getCalls = LockedBox<Int>(0)
        let capturedRetryIds = LockedBox<[String]>([])

        OutboxRedesignMockURLProtocol.configure { request in
            let url = try XCTUnwrap(request.url)
            let path = url.path
            if request.httpMethod == "GET" && path == "/api/bots/rooms/room-rec" {
                getCalls.withLock { $0 += 1 }
                let mode = getMode.withLock { $0 }
                switch mode {
                case "fail":
                    throw URLError(.timedOut)
                case "scope_changed":
                    let json = "{\"roomId\":\"room-rec\",\"roomSendScope\":\"\(otherScope)\",\"maxHops\":6}"
                    return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
                case "unknown":
                    let json = "{\"roomId\":\"room-rec\",\"roomSendScope\":\"\(scope)\",\"maxHops\":6,\"activeQueueLaunch\":{\"clientMessageId\":\"req-rec-1\",\"state\":\"unknown\"}}"
                    return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
                case "reserved":
                    let json = "{\"roomId\":\"room-rec\",\"roomSendScope\":\"\(scope)\",\"maxHops\":6,\"queuedMessages\":[{\"queueId\":\"q1\",\"clientMessageId\":\"req-rec-1\",\"state\":\"reserved\"}]}"
                    return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
                case "queued_accepted":
                    let json = "{\"roomId\":\"room-rec\",\"roomSendScope\":\"\(scope)\",\"maxHops\":6,\"queuedMessages\":[{\"queueId\":\"q2\",\"clientMessageId\":\"req-rec-2\",\"status\":\"queued\"}]}"
                    return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
                case "in_messages":
                    let json = "{\"roomId\":\"room-rec\",\"roomSendScope\":\"\(scope)\",\"maxHops\":6,\"messages\":[{\"messageId\":\"m1\",\"senderRole\":\"user\",\"content\":\"delivered\",\"clientMessageId\":\"req-rec-1\"}]}"
                    return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
                default:
                    let json = "{\"roomId\":\"room-rec\",\"roomSendScope\":\"\(scope)\",\"maxHops\":6,\"messages\":[],\"queuedMessages\":[]}"
                    return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
                }
            }
            if request.httpMethod == "POST" && path == "/api/bots/rooms/room-rec/messages" {
                let count = postCalls.withLock { c -> Int in
                    c += 1
                    return c
                }
                let body = try XCTUnwrap(try JSONSerialization.jsonObject(with: Self.readBody(request)) as? [String: Any])
                if let cid = body["clientMessageId"] as? String {
                    capturedRetryIds.withLock { $0.append(cid) }
                }
                if count <= 2 {
                    throw URLError(.networkConnectionLost)
                }
                let json = "{\"roomId\":\"room-rec\",\"roomSendScope\":\"\(scope)\",\"state\":\"COMPLETED\",\"maxHops\":6}"
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            }
            throw URLError(.badURL)
        }

        let loaded = try await repo.loadRoom(roomId: "room-rec")
        let context = try XCTUnwrap(loaded.delivery)

        let req1 = SendRoomMessageRequestDTO(content: "first-reconcile", roomSendScope: scope, clientMessageId: "req-rec-1")
        do {
            _ = try await repo.deliverRoomMessage(context, request: req1)
            XCTFail("Expected response loss")
        } catch is RoomDeliveryDeferred {
        }
        let loadedPending1 = try await repo.pendingRoomMessage(context)
        let pending1 = try XCTUnwrap(loadedPending1)
        XCTAssertEqual(postCalls.withLock { $0 }, 1)

        for blockedMode in ["fail", "scope_changed", "unknown", "reserved"] {
            getMode.withLock { $0 = blockedMode }
            let read = LockedBox<String?>(nil)
            do {
                _ = try await repo.deliverRoomMessage(context, retry: pending1) { room in
                    read.withLock { $0 = room.id }
                }
                XCTFail("Expected fail-closed defer for \(blockedMode)")
            } catch let deferred as RoomDeliveryDeferred {
                XCTAssertEqual(deferred.record, pending1)
            }
            XCTAssertEqual(postCalls.withLock { $0 }, 1)
            let valid = blockedMode == "unknown" || blockedMode == "reserved"
            XCTAssertEqual(read.withLock { $0 }, valid ? "room-rec" : nil)
            let stillPending = try await repo.pendingRoomMessage(context)
            XCTAssertEqual(stillPending, pending1)
        }

        getMode.withLock { $0 = "in_messages" }
        let confirmedViaMessages = try await repo.deliverRoomMessage(context, retry: pending1)
        XCTAssertEqual(confirmedViaMessages.id, "room-rec")
        XCTAssertEqual(postCalls.withLock { $0 }, 1)
        let clearedAfterMessages = try await repo.pendingRoomMessage(context)
        XCTAssertNil(clearedAfterMessages)

        let req2 = SendRoomMessageRequestDTO(content: "second-reconcile", roomSendScope: scope, clientMessageId: "req-rec-2")
        do {
            _ = try await repo.deliverRoomMessage(context, request: req2)
            XCTFail("Expected response loss")
        } catch is RoomDeliveryDeferred {
        }
        let loadedPending2 = try await repo.pendingRoomMessage(context)
        let pending2 = try XCTUnwrap(loadedPending2)
        XCTAssertEqual(postCalls.withLock { $0 }, 2)

        getMode.withLock { $0 = "queued_accepted" }
        let confirmedViaQueue = try await repo.deliverRoomMessage(context, retry: pending2)
        XCTAssertEqual(confirmedViaQueue.id, "room-rec")
        XCTAssertEqual(postCalls.withLock { $0 }, 2)
        let clearedAfterQueue = try await repo.pendingRoomMessage(context)
        XCTAssertNil(clearedAfterQueue)

        let req3 = SendRoomMessageRequestDTO(content: "third-not-observed", roomSendScope: scope, clientMessageId: "req-rec-3")
        let key3 = try RoomDeliveryKey(profile: profile, token: "tok-rec", roomId: "room-rec", scope: scope)
        do {
            _ = try await outbox.deliver(key3, request: req3, retry: nil) { _ in
                throw URLError(.networkConnectionLost)
            }
            XCTFail("Expected deferred")
        } catch is RoomDeliveryDeferred {
        }
        let loadedPending3 = try await repo.pendingRoomMessage(context)
        let pending3 = try XCTUnwrap(loadedPending3)
        let getsBeforeRetry = getCalls.withLock { $0 }
        getMode.withLock { $0 = "clean" }
        let retriedRoom = try await repo.deliverRoomMessage(context, retry: pending3)
        XCTAssertEqual(retriedRoom.id, "room-rec")
        XCTAssertEqual(getCalls.withLock { $0 }, getsBeforeRetry + 1)
        XCTAssertEqual(postCalls.withLock { $0 }, 3)
        XCTAssertEqual(capturedRetryIds.withLock { $0.last }, "req-rec-3")
        let clearedAfterRetry = try await repo.pendingRoomMessage(context)
        XCTAssertNil(clearedAfterRetry)
    }
}
