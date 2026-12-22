import AgentFlowDomain
import CryptoKit
import Foundation

struct RoomDeliveryKey: Sendable {
    let context: RoomDeliveryContext
    let secret: SymmetricKey
    let owner: String
    let route: String

    static func routeDigest(profile: RemoteHostProfile) -> String {
        let payload = (try? JSONEncoder().encode(["route-v2", profile.id, profile.baseURL.absoluteString]))
            ?? Data("\(profile.id)\0\(profile.baseURL.absoluteString)".utf8)
        return SHA256.hash(data: payload).map { String(format: "%02x", $0) }.joined()
    }

    static func owner(profile: RemoteHostProfile, token: String) -> String {
        let payload = (try? JSONEncoder().encode(["owner-v2", profile.id, profile.baseURL.absoluteString]))
            ?? Data("\(profile.id)\0\(profile.baseURL.absoluteString)".utf8)
        let mac = HMAC<SHA256>.authenticationCode(for: payload, using: SymmetricKey(data: Data(token.utf8)))
        return mac.map { String(format: "%02x", $0) }.joined()
    }

    init(profile: RemoteHostProfile, token: String?, roomId: String, scope: String) throws {
        guard let token, !token.isEmpty else { throw DomainError.unauthorized }
        guard scope.utf8.count == 64, scope.allSatisfy(\.isHexDigit) else {
            throw DomainError.invalidInput("그룹 전송 정보를 확인할 수 없어요. 서버 버전을 확인해 주세요.")
        }
        owner = Self.owner(profile: profile, token: token)
        route = Self.routeDigest(profile: profile)
        let identity = try JSONEncoder().encode(["room-v2", profile.id, profile.baseURL.absoluteString, roomId, scope])
        let mac = HMAC<SHA256>.authenticationCode(for: identity, using: SymmetricKey(data: Data(token.utf8)))
        secret = SymmetricKey(data: Data(mac))
        let slot = SHA256.hash(data: Data(mac)).map { String(format: "%02x", $0) }.joined()
        context = RoomDeliveryContext(roomId: roomId, scope: scope, slot: slot)
    }
}

struct RoomConfirmationKey: Sendable, Hashable {
    let storageScope: String
    let owner: String
    let slot: String
    let route: String
    let requestId: String

    var storageKey: String {
        "af.room.confirmed.v2.\(storageScope).\(owner).\(slot).\(route).\(requestId)"
    }
}

protocol RoomConfirmationStore: Sendable {
    func isConfirmed(_ key: RoomConfirmationKey) -> Bool
    func markConfirmed(_ key: RoomConfirmationKey)
    func clearConfirmation(_ key: RoomConfirmationKey)
    func clearConfirmations(storageScope: String, owner: String, slot: String)
    func clearAllConfirmations(storageScope: String, owner: String)
}

struct UserDefaultsRoomConfirmationStore: RoomConfirmationStore {
    private let suiteName: String?

    init(suiteName: String? = nil) {
        self.suiteName = suiteName
    }

    private func defaults() -> UserDefaults {
        if let suiteName, let suite = UserDefaults(suiteName: suiteName) {
            return suite
        }
        return .standard
    }

    func isConfirmed(_ key: RoomConfirmationKey) -> Bool {
        defaults().bool(forKey: key.storageKey)
    }

    func markConfirmed(_ key: RoomConfirmationKey) {
        defaults().set(true, forKey: key.storageKey)
    }

    func clearConfirmation(_ key: RoomConfirmationKey) {
        defaults().removeObject(forKey: key.storageKey)
    }

    func clearConfirmations(storageScope: String, owner: String, slot: String) {
        let store = defaults()
        let prefix = "af.room.confirmed.v2.\(storageScope).\(owner).\(slot)."
        for name in store.dictionaryRepresentation().keys where name.hasPrefix(prefix) {
            store.removeObject(forKey: name)
        }
    }

    func clearAllConfirmations(storageScope: String, owner: String) {
        let store = defaults()
        let prefix = "af.room.confirmed.v2.\(storageScope).\(owner)."
        for name in store.dictionaryRepresentation().keys where name.hasPrefix(prefix) {
            store.removeObject(forKey: name)
        }
    }
}

protocol RoomOutboxFileSystem: Sendable {
    func readFile(at url: URL) throws -> Data
    func writeEncryptedFile(_ data: Data, to url: URL) throws
    func removeFile(at url: URL) throws
    func removeDirectory(at url: URL) throws
    func fileExists(at url: URL) -> Bool
    func listFiles(in directory: URL) throws -> [URL]
}

struct LiveRoomOutboxFileSystem: RoomOutboxFileSystem {
    func readFile(at url: URL) throws -> Data {
        try Data(contentsOf: url)
    }

    func writeEncryptedFile(_ data: Data, to url: URL) throws {
        var folder = url.deletingLastPathComponent()
        try FileManager.default.createDirectory(
            at: folder,
            withIntermediateDirectories: true,
            attributes: [.posixPermissions: 0o700]
        )
        var attributes = URLResourceValues()
        attributes.isExcludedFromBackup = true
        try folder.setResourceValues(attributes)
        try data.write(to: url, options: [.atomic, .completeFileProtection])
    }

    func removeFile(at url: URL) throws {
        try FileManager.default.removeItem(at: url)
    }

    func removeDirectory(at url: URL) throws {
        try FileManager.default.removeItem(at: url)
    }

    func fileExists(at url: URL) -> Bool {
        FileManager.default.fileExists(atPath: url.path)
    }

    func listFiles(in directory: URL) throws -> [URL] {
        try FileManager.default.contentsOfDirectory(
            at: directory,
            includingPropertiesForKeys: nil,
            options: []
        )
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
    public let hadMaterial: Bool
}

public struct RoomDeliveryConfirmed: Error {
    public let room: RoomSummary
    public let record: PendingRoomDelivery
}

public enum RoomDeliveryReconciliation: Sendable {
    case confirmedOnServer(RoomSummary)
    case heldOnServer(state: String, room: RoomSummary)
    case notObserved
}

actor RoomOutbox {
    private var busy: [String: [CheckedContinuation<Void, Never>]] = [:]
    private var busySlotsByOwner: [String: Set<String>] = [:]
    private let directory: URL
    private let storageScope: String
    private let confirmations: any RoomConfirmationStore
    private let fileSystem: any RoomOutboxFileSystem

    static let defaultStorageScope = "default"

    init(
        directory: URL? = nil,
        storageScope: String? = nil,
        confirmations: any RoomConfirmationStore = UserDefaultsRoomConfirmationStore(),
        fileSystem: any RoomOutboxFileSystem = LiveRoomOutboxFileSystem()
    ) {
        let resolvedDirectory = directory ?? URL.applicationSupportDirectory.appending(path: "PendingRooms")
        self.directory = resolvedDirectory
        if let storageScope, !storageScope.isEmpty {
            self.storageScope = storageScope
        } else if directory == nil {
            self.storageScope = Self.defaultStorageScope
        } else {
            let canonicalPath = resolvedDirectory.standardizedFileURL.path
            self.storageScope = SHA256.hash(data: Data(canonicalPath.utf8))
                .map { String(format: "%02x", $0) }
                .joined()
        }
        self.confirmations = confirmations
        self.fileSystem = fileSystem
    }

    private func url(_ key: RoomDeliveryKey) -> URL {
        directory.appending(path: key.owner).appending(path: key.context.slot)
    }

    private func busyKey(owner: String, slot: String) -> String {
        "\(owner)/\(slot)"
    }

    private func confirmationKey(_ key: RoomDeliveryKey, requestId: String) -> RoomConfirmationKey {
        RoomConfirmationKey(
            storageScope: storageScope,
            owner: key.owner,
            slot: key.context.slot,
            route: key.route,
            requestId: requestId
        )
    }

    private func waitIfBusy(owner: String, slot: String) async {
        let token = busyKey(owner: owner, slot: slot)
        while busy[token] != nil {
            await withCheckedContinuation { busy[token]?.append($0) }
        }
    }

    func clear(owner: String) async throws {
        while let activeSlot = busySlotsByOwner[owner]?.first {
            await waitIfBusy(owner: owner, slot: activeSlot)
        }
        let ownerDir = directory.appending(path: owner)
        if !fileSystem.fileExists(at: ownerDir) {
            confirmations.clearAllConfirmations(storageScope: storageScope, owner: owner)
            return
        }
        let entries = try fileSystem.listFiles(in: ownerDir)
        var firstError: Error?
        for entry in entries {
            let slot = entry.lastPathComponent
            await waitIfBusy(owner: owner, slot: slot)
            do {
                do {
                    try fileSystem.removeFile(at: entry)
                } catch CocoaError.fileNoSuchFile {
                    ()
                }
                if fileSystem.fileExists(at: entry) {
                    if firstError == nil {
                        firstError = DomainError.networkFailure("보류 기록 파일을 지우지 못했어요.")
                    }
                } else {
                    confirmations.clearConfirmations(storageScope: storageScope, owner: owner, slot: slot)
                }
            } catch {
                if firstError == nil { firstError = error }
            }
        }
        if let firstError {
            throw firstError
        }
        do {
            try fileSystem.removeDirectory(at: ownerDir)
        } catch CocoaError.fileNoSuchFile {
            ()
        }
        if fileSystem.fileExists(at: ownerDir) {
            throw DomainError.networkFailure("보류 기록 디렉터리를 지우지 못했어요.")
        }
        confirmations.clearAllConfirmations(storageScope: storageScope, owner: owner)
    }

    private func read(_ key: RoomDeliveryKey) throws -> (record: PendingRoomDelivery, body: Data?)? {
        let fileURL = url(key)
        let encrypted: Data
        do {
            encrypted = try fileSystem.readFile(at: fileURL)
        } catch CocoaError.fileReadNoSuchFile {
            return nil
        } catch {
            if !fileSystem.fileExists(at: fileURL) {
                return nil
            }
            throw error
        }
        do {
            let body = try AES.GCM.open(AES.GCM.SealedBox(combined: encrypted), using: key.secret)
            let header = try JSONDecoder().decode(Header.self, from: body)
            guard header.roomSendScope == key.context.scope else { throw DomainError.noActiveProfile }
            let delivered = confirmations.isConfirmed(confirmationKey(key, requestId: header.clientMessageId))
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
        await waitIfBusy(owner: key.owner, slot: key.context.slot)
        return try read(key)?.record
    }

    func discard(_ key: RoomDeliveryKey, record: PendingRoomDelivery) throws {
        let token = busyKey(owner: key.owner, slot: key.context.slot)
        guard busy[token] == nil, try read(key)?.record == record else {
            throw DomainError.invalidInput("전송 기록이 바뀌었어요. 다시 확인해 주세요.")
        }
        let fileURL = url(key)
        try fileSystem.removeFile(at: fileURL)
        guard !fileSystem.fileExists(at: fileURL) else {
            throw DomainError.networkFailure("보류 기록 파일을 지우지 못했어요.")
        }
        confirmations.clearConfirmations(storageScope: storageScope, owner: key.owner, slot: key.context.slot)
    }

    private func restoredDraft(_ sent: SendRoomMessageRequestDTO) -> RoomComposerDraft {
        let attachments = (sent.attachments ?? []).map { item in
            let padding = item.dataBase64.suffix(2).filter { $0 == "=" }.count
            return ChatAttachmentDraft(
                name: item.name,
                mimeType: item.mimeType,
                dataBase64: item.dataBase64,
                sizeBytes: max(0, item.dataBase64.utf8.count / 4 * 3 - padding)
            )
        }
        var target: RoomReplyTarget = .auto
        if let botId = sent.replyTarget?.botId {
            target = .bot(botId: botId, displayName: botId)
        } else if sent.replyTarget?.mode == "all" {
            target = .all
        }
        return RoomComposerDraft(composerText: sent.content, replyTarget: target, attachments: attachments)
    }

    private func finalizeConfirmedDelivery(
        _ key: RoomDeliveryKey,
        record: PendingRoomDelivery,
        room: RoomSummary
    ) throws -> RoomSummary {
        let fileURL = url(key)
        let confKey = confirmationKey(key, requestId: record.id)
        confirmations.markConfirmed(confKey)
        do {
            do {
                try fileSystem.removeFile(at: fileURL)
            } catch CocoaError.fileNoSuchFile {
                ()
            }
            guard !fileSystem.fileExists(at: fileURL) else {
                throw RoomDeliveryConfirmed(
                    room: room,
                    record: PendingRoomDelivery(id: record.id, damaged: false, confirmed: true)
                )
            }
        } catch let confirmed as RoomDeliveryConfirmed {
            throw confirmed
        } catch {
            throw RoomDeliveryConfirmed(
                room: room,
                record: PendingRoomDelivery(id: record.id, damaged: false, confirmed: true)
            )
        }
        confirmations.clearConfirmation(confKey)
        return room
    }

    func deliver(
        _ key: RoomDeliveryKey,
        request: SendRoomMessageRequestDTO?,
        retry: PendingRoomDelivery?,
        reconcile: (@Sendable (String) async throws -> RoomDeliveryReconciliation)? = nil,
        send: @Sendable (Data) async throws -> RoomSummary
    ) async throws -> RoomSummary {
        let slot = key.context.slot
        let token = busyKey(owner: key.owner, slot: slot)
        guard busy[token] == nil else { throw DomainError.invalidInput("이미 전송 중이에요.") }
        busy[token] = []
        busySlotsByOwner[key.owner, default: []].insert(slot)
        defer {
            let waiters = busy.removeValue(forKey: token) ?? []
            busySlotsByOwner[key.owner]?.remove(slot)
            if busySlotsByOwner[key.owner]?.isEmpty == true {
                busySlotsByOwner.removeValue(forKey: key.owner)
            }
            for waiter in waiters { waiter.resume() }
        }

        let fileURL = url(key)
        let body: Data
        let record: PendingRoomDelivery
        let existing = try read(key)
        if let retry, !retry.confirmed, request == nil, let existing, existing.record == retry, let original = existing.body {
            body = original
            record = retry
        } else if let request, existing == nil, retry == nil {
            if !fileSystem.fileExists(at: fileURL) {
                confirmations.clearConfirmations(storageScope: storageScope, owner: key.owner, slot: slot)
            }
            record = PendingRoomDelivery(id: request.clientMessageId, damaged: false)
            body = try JSONEncoder().encode(request)
            let sealed = try AES.GCM.seal(body, using: key.secret)
            guard let combined = sealed.combined else { throw DomainError.invalidInput("전송 기록을 보호하지 못했어요.") }
            try fileSystem.writeEncryptedFile(combined, to: fileURL)
        } else {
            throw DomainError.invalidInput("보류한 요청을 먼저 확인해 주세요.")
        }

        if retry != nil, let reconcile {
            let status: RoomDeliveryReconciliation
            do {
                status = try await reconcile(record.id)
            } catch {
                throw RoomDeliveryDeferred(cause: error, record: record)
            }
            switch status {
            case .confirmedOnServer(let reconciledRoom):
                return try finalizeConfirmedDelivery(key, record: record, room: reconciledRoom)
            case .heldOnServer(let serverState, _):
                throw RoomDeliveryDeferred(
                    cause: DomainError.serverRefused(
                        code: serverState,
                        message: "서버에서 이전 전송 상태를 확인하고 있어요. 잠시 뒤 다시 확인해 주세요."
                    ),
                    record: record
                )
            case .notObserved:
                break
            }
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
                if case .serverRefused(let code, _) = refusal, code != "room_sender_changed",
                   AgentFlowAPIClient.roomPreExecutionConflictCodes.contains(code) {
                    let sent = try JSONDecoder().decode(SendRoomMessageRequestDTO.self, from: body)
                    throw RoomRetryRejected(
                        cause: refusal, draft: restoredDraft(sent), hadMaterial: sent.materialRef != nil
                    )
                }
                throw RoomDeliveryDeferred(cause: refusal, record: record)
            }
            do {
                do {
                    try fileSystem.removeFile(at: fileURL)
                } catch CocoaError.fileNoSuchFile {
                    ()
                }
                guard !fileSystem.fileExists(at: fileURL) else {
                    throw DomainError.networkFailure("보류 기록 파일을 지우지 못했어요.")
                }
            } catch {
                throw RoomDeliveryDeferred(cause: error, record: record)
            }
            throw refusal
        }

        return try finalizeConfirmedDelivery(key, record: record, room: room)
    }
}
