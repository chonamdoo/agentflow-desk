import AgentFlowDomain
import CryptoKit
import Foundation

struct RoomDeliveryKey: Sendable {
    let context: RoomDeliveryContext
    let secret: SymmetricKey
    let owner: String

    static func owner(profile: RemoteHostProfile, token: String) -> String {
        let mac = HMAC<SHA256>.authenticationCode(for: Data(profile.id.utf8), using: SymmetricKey(data: Data(token.utf8)))
        return mac.map { String(format: "%02x", $0) }.joined()
    }

    init(profile: RemoteHostProfile, token: String?, roomId: String, scope: String) throws {
        guard let token, !token.isEmpty else { throw DomainError.unauthorized }
        guard scope.utf8.count == 64, scope.allSatisfy(\.isHexDigit) else {
            throw DomainError.invalidInput("그룹 전송 정보를 확인할 수 없어요. 서버 버전을 확인해 주세요.")
        }
        owner = Self.owner(profile: profile, token: token)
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

struct RoomRequestRefused: Error {
    let cause: DomainError
}

public struct RoomRetryRejected: Error {
    public let cause: DomainError
    public let draft: RoomComposerDraft
}

public struct RoomDeliveryConfirmed: Error {
    public let room: RoomSummary
    public let record: PendingRoomDelivery
}

actor RoomOutbox {
    private var busy: [String: [CheckedContinuation<Void, Never>]] = [:]
    private func confirmation(_ key: RoomDeliveryKey) -> String {
        "pending-room-confirmed.\(key.owner).\(key.context.slot)"
    }
    private let directory: URL

    init(directory: URL = URL.applicationSupportDirectory.appending(path: "PendingRooms")) {
        self.directory = directory
    }

    private func url(_ key: RoomDeliveryKey) -> URL {
        directory.appending(path: key.owner).appending(path: key.context.slot)
    }

    func clear(owner: String) throws {
        let prefix = "pending-room-confirmed.\(owner)."
        for name in UserDefaults.standard.dictionaryRepresentation().keys where name.hasPrefix(prefix) {
            UserDefaults.standard.removeObject(forKey: name)
        }
        do {
            try FileManager.default.removeItem(at: directory.appending(path: owner))
        } catch CocoaError.fileNoSuchFile {
            return
        }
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
            let delivered = UserDefaults.standard.string(forKey: confirmation(key)) == header.clientMessageId
            return (PendingRoomDelivery(id: header.clientMessageId, damaged: false, confirmed: delivered), body)
        } catch {
            let digest = Data(SHA256.hash(data: encrypted)).base64EncodedString()
            return (PendingRoomDelivery(id: digest, damaged: true), nil)
        }
    }

    private struct Header: Decodable {
        let clientMessageId: String
        let roomSendScope: String
    }

    func pending(_ key: RoomDeliveryKey) async throws -> PendingRoomDelivery? {
        let slot = key.context.slot
        while busy[slot] != nil {
            await withCheckedContinuation { busy[slot]?.append($0) }
        }
        return try read(key)?.record
    }

    func discard(_ key: RoomDeliveryKey, record: PendingRoomDelivery) throws {
        guard busy[key.context.slot] == nil, try read(key)?.record == record else {
            throw DomainError.invalidInput("전송 기록이 바뀌었어요. 다시 확인해 주세요.")
        }
        try FileManager.default.removeItem(at: url(key))
        UserDefaults.standard.removeObject(forKey: confirmation(key))
    }

    private func restoredDraft(_ data: Data) throws -> RoomComposerDraft {
        let sent = try JSONDecoder().decode(SendRoomMessageRequestDTO.self, from: data)
        let attachments = (sent.attachments ?? []).map { item in
            let padding = item.dataBase64.suffix(2).filter { $0 == "=" }.count
            return ChatAttachmentDraft(name: item.name, mimeType: item.mimeType, dataBase64: item.dataBase64,
                                       sizeBytes: item.dataBase64.utf8.count / 4 * 3 - padding)
        }
        var target: RoomReplyTarget = .auto
        if let botId = sent.replyTarget?.botId {
            target = .bot(botId: botId, displayName: botId)
        } else if sent.replyTarget?.mode == "all" {
            target = .all
        }
        return RoomComposerDraft(composerText: sent.content, replyTarget: target, attachments: attachments)
    }

    func deliver(_ key: RoomDeliveryKey, request: SendRoomMessageRequestDTO?, retry: PendingRoomDelivery?,
                 send: @Sendable (Data) async throws -> RoomSummary) async throws -> RoomSummary {
        let slot = key.context.slot
        guard busy[slot] == nil else { throw DomainError.invalidInput("이미 전송 중이에요.") }
        busy[slot] = []
        defer {
            for waiter in busy.removeValue(forKey: slot) ?? [] { waiter.resume() }
        }
        let body: Data
        let record: PendingRoomDelivery
        let existing = try read(key)
        if let retry, !retry.confirmed, request == nil, let existing, existing.record == retry, let original = existing.body {
            body = original
            record = retry
        } else if let request, existing == nil, retry == nil {
            record = PendingRoomDelivery(id: request.clientMessageId, damaged: false)
            body = try JSONEncoder().encode(request)
            let sealed = try AES.GCM.seal(body, using: key.secret)
            guard let combined = sealed.combined else { throw DomainError.invalidInput("전송 기록을 보호하지 못했어요.") }
            var folder = url(key).deletingLastPathComponent()
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
            var attributes = URLResourceValues()
            attributes.isExcludedFromBackup = true
            try folder.setResourceValues(attributes)
            try combined.write(to: url(key), options: [.atomic, .completeFileProtection])
        } else {
            throw DomainError.invalidInput("보류한 요청을 먼저 확인해 주세요.")
        }
        let room: RoomSummary
        do {
            room = try await send(body)
        } catch {
            let refusal: DomainError
            switch error {
            case let rejected as RoomRequestRefused:
                refusal = rejected.cause
            case DomainError.noActiveProfile where retry == nil:
                refusal = .noActiveProfile
            case DomainError.serverRefused(let code, let message) where code == "mobile_readonly" && retry == nil:
                refusal = .serverRefused(code: code, message: message)
            default:
                throw RoomDeliveryDeferred(cause: error, record: record)
            }
            if retry != nil {
                if case .serverRefused(let code, _) = refusal, ["turn_seq_conflict", "room_not_active"].contains(code) {
                    throw RoomRetryRejected(cause: refusal, draft: try restoredDraft(body))
                }
                throw RoomDeliveryDeferred(cause: refusal, record: record)
            }
            do {
                try FileManager.default.removeItem(at: url(key))
            } catch {
                throw RoomDeliveryDeferred(cause: error, record: record)
            }
            throw refusal
        }
        do {
            try FileManager.default.removeItem(at: url(key))
        } catch CocoaError.fileNoSuchFile {
            return room
        } catch {
            UserDefaults.standard.set(record.id, forKey: confirmation(key))
            throw RoomDeliveryConfirmed(room: room, record: PendingRoomDelivery(id: record.id, damaged: false, confirmed: true))
        }
        return room
    }
}
