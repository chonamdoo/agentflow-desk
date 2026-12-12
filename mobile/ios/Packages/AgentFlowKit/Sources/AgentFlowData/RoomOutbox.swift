import AgentFlowDomain
import CryptoKit
import Foundation

struct RoomDeliveryKey: Sendable {
    let context: RoomDeliveryContext
    let secret: SymmetricKey

    init(profile: RemoteHostProfile, token: String?, roomId: String, scope: String) throws {
        guard let token, !token.isEmpty else { throw DomainError.unauthorized }
        guard scope.utf8.count == 64, scope.allSatisfy(\.isHexDigit) else {
            throw DomainError.invalidInput("그룹 전송 정보를 확인할 수 없어요. 서버 버전을 확인해 주세요.")
        }
        let identity = try JSONEncoder().encode(["room-v1", profile.id, profile.baseURL.absoluteString, roomId, scope])
        let mac = HMAC<SHA256>.authenticationCode(for: identity, using: SymmetricKey(data: Data(token.utf8)))
        secret = SymmetricKey(data: Data(mac))
        let slot = SHA256.hash(data: Data(mac)).map { String(format: "%02x", $0) }.joined()
        context = RoomDeliveryContext(roomId: roomId, scope: scope, slot: slot)
    }
}

public struct RoomDeliveryDeferred: Error {
    public let cause: Error
    public let record: PendingRoomDelivery
}

actor RoomOutbox {
    static let shared = RoomOutbox()
    private var busy: Set<String> = []
    private let directory: URL

    init(directory: URL = URL.applicationSupportDirectory.appending(path: "PendingRooms")) {
        self.directory = directory
    }

    private func url(_ key: RoomDeliveryKey) -> URL {
        directory.appending(path: key.context.slot)
    }

    private func read(_ key: RoomDeliveryKey) throws -> (record: PendingRoomDelivery, body: Data?)? {
        let encrypted: Data
        do {
            encrypted = try Data(contentsOf: url(key))
        } catch CocoaError.fileReadNoSuchFile {
            return nil
        }
        do {
            let body = try AES.GCM.open(AES.GCM.SealedBox(combined: encrypted), using: key.secret)
            let header = try JSONDecoder().decode(Header.self, from: body)
            guard header.roomSendScope == key.context.scope else { throw DomainError.noActiveProfile }
            return (PendingRoomDelivery(id: header.clientMessageId, damaged: false), body)
        } catch {
            let digest = Data(SHA256.hash(data: encrypted)).base64EncodedString()
            return (PendingRoomDelivery(id: digest, damaged: true), nil)
        }
    }

    private struct Header: Decodable {
        let clientMessageId: String
        let roomSendScope: String
    }

    func pending(_ key: RoomDeliveryKey) throws -> PendingRoomDelivery? {
        try read(key)?.record
    }

    func discard(_ key: RoomDeliveryKey, record: PendingRoomDelivery) throws {
        guard !busy.contains(key.context.slot), try pending(key) == record else {
            throw DomainError.invalidInput("전송 기록이 바뀌었어요. 다시 확인해 주세요.")
        }
        try FileManager.default.removeItem(at: url(key))
    }

    func deliver(_ key: RoomDeliveryKey, request: SendRoomMessageRequestDTO?, retry: PendingRoomDelivery?,
                 send: @Sendable (Data) async throws -> RoomSummary) async throws -> RoomSummary {
        let slot = key.context.slot
        guard busy.insert(slot).inserted else { throw DomainError.invalidInput("이미 전송 중이에요.") }
        defer { busy.remove(slot) }
        let body: Data
        let record: PendingRoomDelivery
        let existing = try read(key)
        if let retry, request == nil, let existing, existing.record == retry, let original = existing.body {
            body = original
            record = retry
        } else if let request, existing == nil, retry == nil {
            record = PendingRoomDelivery(id: request.clientMessageId, damaged: false)
            body = try JSONEncoder().encode(request)
            let sealed = try AES.GCM.seal(body, using: key.secret)
            guard let combined = sealed.combined else { throw DomainError.invalidInput("전송 기록을 보호하지 못했어요.") }
            try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
            var folder = directory
            var attributes = URLResourceValues()
            attributes.isExcludedFromBackup = true
            try folder.setResourceValues(attributes)
            try combined.write(to: url(key), options: [.atomic, .completeFileProtection])
        } else {
            throw DomainError.invalidInput("보류한 요청을 먼저 확인해 주세요.")
        }
        do {
            let room = try await send(body)
            try FileManager.default.removeItem(at: url(key))
            return room
        } catch {
            if retry == nil, case DomainError.serverRefused(let code, _) = error,
               ["room_not_active", "turn_seq_conflict", "mobile_readonly", "mobile_forbidden", "mobile_scope_denied"].contains(code) {
                do {
                    try FileManager.default.removeItem(at: url(key))
                } catch {
                    throw RoomDeliveryDeferred(cause: error, record: record)
                }
                throw error
            }
            throw RoomDeliveryDeferred(cause: error, record: record)
        }
    }
}
