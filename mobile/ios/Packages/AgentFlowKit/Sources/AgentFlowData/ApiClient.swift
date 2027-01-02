import AgentFlowDomain
import Foundation

public struct ApiErrorEnvelope: Codable, Sendable {
    public struct Detail: Codable, Sendable {
        public let code: String?
        public let message: String?
        public let capability: String?
        public let reason: String?

        public init(
            code: String? = nil,
            message: String? = nil,
            capability: String? = nil,
            reason: String? = nil
        ) {
            self.code = code
            self.message = message
            self.capability = capability
            self.reason = reason
        }
    }
    public let error: Detail?
}

public final class RealtimeConnectionIdStore: @unchecked Sendable {
    private struct Entry {
        let owner: UUID
        let origin: String
        let connectionId: String
        let onInvalidate: (@Sendable () -> Void)?
    }

    private let lock = NSLock()
    private var entries: [Entry] = []

    public init() {}

    public static func sanitize(_ raw: String?) -> String? {
        guard let raw,
              !raw.isEmpty,
              raw.trimmingCharacters(in: .whitespacesAndNewlines) == raw,
              raw.utf8.allSatisfy({ (0x21...0x7E).contains($0) }) else {
            return nil
        }
        return raw
    }

    private static func normalizedOrigin(for url: URL) -> String? {
        guard let components = URLComponents(url: url, resolvingAgainstBaseURL: true),
              let rawScheme = components.scheme?.lowercased(),
              let host = components.host?.lowercased(),
              !rawScheme.isEmpty,
              !host.isEmpty else {
            return nil
        }
        let scheme: String
        switch rawScheme {
        case "ws":
            scheme = "http"
        case "wss":
            scheme = "https"
        default:
            scheme = rawScheme
        }
        let port = components.port ?? (scheme == "https" ? 443 : (scheme == "http" ? 80 : nil))
        return "\(scheme)://\(host):\(port ?? 0)"
    }

    @discardableResult
    public func set(
        _ rawConnectionId: String?,
        baseURL: URL,
        owner: UUID,
        onInvalidate: (@Sendable () -> Void)? = nil
    ) -> String? {
        let clean = Self.sanitize(rawConnectionId)
        let origin = Self.normalizedOrigin(for: baseURL)
        return lock.withLock {
            entries.removeAll { $0.owner == owner }
            guard let clean, let origin else {
                return nil
            }
            entries.append(Entry(owner: owner, origin: origin, connectionId: clean, onInvalidate: onInvalidate))
            return clean
        }
    }

    public func connectionId(for baseURL: URL) -> String? {
        guard let origin = Self.normalizedOrigin(for: baseURL) else {
            return nil
        }
        return lock.withLock {
            entries.last(where: { $0.origin == origin })?.connectionId
        }
    }

    public var currentConnectionId: String? {
        lock.withLock { entries.last?.connectionId }
    }

    public func clear(owner: UUID) {
        lock.withLock {
            entries.removeAll { $0.owner == owner }
        }
    }

    public func clear(for baseURL: URL) {
        guard let origin = Self.normalizedOrigin(for: baseURL) else {
            return
        }
        let handlers: [@Sendable () -> Void] = lock.withLock {
            let matching = entries.filter { $0.origin == origin }
            entries.removeAll { $0.origin == origin }
            return matching.compactMap(\.onInvalidate)
        }
        for handler in handlers {
            handler()
        }
    }

    public func clearAll() {
        let handlers: [@Sendable () -> Void] = lock.withLock {
            let current = entries
            entries.removeAll()
            return current.compactMap(\.onInvalidate)
        }
        for handler in handlers {
            handler()
        }
    }
}

public struct SnapshotCacheStats: Sendable, Equatable {
    public let networkRequests: Int
    public let coalescedHits: Int
    public let notModifiedHits: Int
    public let decodeCount: Int
    public let decodedCacheHits: Int

    public init(
        networkRequests: Int = 0,
        coalescedHits: Int = 0,
        notModifiedHits: Int = 0,
        decodeCount: Int = 0,
        decodedCacheHits: Int = 0
    ) {
        self.networkRequests = networkRequests
        self.coalescedHits = coalescedHits
        self.notModifiedHits = notModifiedHits
        self.decodeCount = decodeCount
        self.decodedCacheHits = decodedCacheHits
    }
}

private final class SnapshotRequestCoordinator: @unchecked Sendable {
    struct Key: Hashable, Sendable {
        let origin: String
        let path: String
        let query: String
        let authToken: String
    }

    struct RawResult: Sendable {
        let data: Data
        let response: HTTPURLResponse
        let version: UInt64
        let fromNotModified: Bool
        let missingCacheFor304: Bool
    }

    struct CacheEntry {
        let etag: String
        let data: Data
        let response: HTTPURLResponse
        let version: UInt64
        var decodedByType: [ObjectIdentifier: any Sendable]
    }

    private struct InFlightEntry {
        let id: UUID
        let key: Key
        let epoch: UInt64
        let task: Task<Void, Never>
        var waiters: [UUID: CheckedContinuation<RawResult, Error>]
    }

    private let lock = NSLock()
    private let decodeLock = NSLock()
    private var entries: [Key: CacheEntry] = [:]
    private var inFlightById: [UUID: InFlightEntry] = [:]
    private var activeCoalesceId: [Key: UUID] = [:]
    private var epochByOrigin: [String: UInt64] = [:]
    private var nextVersion: UInt64 = 1
    private var networkRequests = 0
    private var coalescedHits = 0
    private var notModifiedHits = 0
    private var decodeCount = 0
    private var decodedCacheHits = 0

    private final class WaiterSlot: @unchecked Sendable {
        let lock = NSLock()
        var entryId: UUID?
        var cancelled = false
    }

    func fetch(
        key: Key,
        request: URLRequest,
        perform: @escaping @Sendable (URLRequest) async throws -> (data: Data, response: HTTPURLResponse)
    ) async throws -> RawResult {
        try Task.checkCancellation()
        let waiterId = UUID()
        let slot = WaiterSlot()
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in
                let shouldCancelImmediately = lock.withLock { () -> Bool in
                    evictMismatchedAuthLocked(for: key)
                    let currentEpoch = epochByOrigin[key.origin, default: 0]
                    if let existingId = activeCoalesceId[key],
                       var existing = inFlightById[existingId],
                       existing.epoch == currentEpoch {
                        let attached = slot.lock.withLock { () -> Bool in
                            if slot.cancelled || Task.isCancelled {
                                return false
                            }
                            slot.entryId = existingId
                            return true
                        }
                        guard attached else {
                            return true
                        }
                        coalescedHits += 1
                        existing.waiters[waiterId] = continuation
                        inFlightById[existingId] = existing
                        return false
                    }
                    let token = UUID()
                    let attached = slot.lock.withLock { () -> Bool in
                        if slot.cancelled || Task.isCancelled {
                            return false
                        }
                        slot.entryId = token
                        return true
                    }
                    guard attached else {
                        return true
                    }
                    let cachedEtag = entries[key]?.etag
                    var conditionalRequest = request
                    if let cachedEtag, !cachedEtag.isEmpty {
                        conditionalRequest.setValue(cachedEtag, forHTTPHeaderField: "If-None-Match")
                    }
                    networkRequests += 1
                    let task = Task<Void, Never> { [weak self] in
                        guard let self else { return }
                        do {
                            let raw = try await perform(conditionalRequest)
                            let stored = self.storeResult(key: key, requestEpoch: currentEpoch, result: raw)
                            if stored.missingCacheFor304 {
                                var retryRequest = request
                                retryRequest.setValue(nil, forHTTPHeaderField: "If-None-Match")
                                let retryEpoch = self.lock.withLock { () -> UInt64 in
                                    self.networkRequests += 1
                                    return self.epochByOrigin[key.origin, default: 0]
                                }
                                let retriedRaw = try await perform(retryRequest)
                                let retriedStored = self.storeResult(key: key, requestEpoch: retryEpoch, result: retriedRaw)
                                self.finishInFlightSuccess(key: key, entryId: token, rawResult: retriedStored)
                            } else {
                                self.finishInFlightSuccess(key: key, entryId: token, rawResult: stored)
                            }
                        } catch {
                            self.finishInFlightFailure(key: key, entryId: token, error: error)
                        }
                    }
                    inFlightById[token] = InFlightEntry(
                        id: token,
                        key: key,
                        epoch: currentEpoch,
                        task: task,
                        waiters: [waiterId: continuation]
                    )
                    activeCoalesceId[key] = token
                    return false
                }
                if shouldCancelImmediately {
                    continuation.resume(throwing: CancellationError())
                }
            }
        } onCancel: {
            let entryId: UUID? = slot.lock.withLock {
                slot.cancelled = true
                return slot.entryId
            }
            if let entryId {
                self.cancelWaiter(entryId: entryId, waiterId: waiterId)
            }
        }
    }

    private func finishInFlightSuccess(
        key: Key,
        entryId: UUID,
        rawResult: RawResult
    ) {
        let continuations: [CheckedContinuation<RawResult, Error>] = lock.withLock {
            if activeCoalesceId[key] == entryId {
                activeCoalesceId.removeValue(forKey: key)
            }
            guard let existing = inFlightById.removeValue(forKey: entryId) else {
                return []
            }
            return Array(existing.waiters.values)
        }
        for continuation in continuations {
            continuation.resume(returning: rawResult)
        }
    }

    private func finishInFlightFailure(
        key: Key,
        entryId: UUID,
        error: Error
    ) {
        let continuations: [CheckedContinuation<RawResult, Error>] = lock.withLock {
            if activeCoalesceId[key] == entryId {
                activeCoalesceId.removeValue(forKey: key)
            }
            guard let existing = inFlightById.removeValue(forKey: entryId) else {
                return []
            }
            return Array(existing.waiters.values)
        }
        for continuation in continuations {
            continuation.resume(throwing: error)
        }
    }

    private func cancelWaiter(entryId: UUID, waiterId: UUID) {
        let (waiterContinuation, taskToCancel): (CheckedContinuation<RawResult, Error>?, Task<Void, Never>?) = lock.withLock {
            guard var existing = inFlightById[entryId] else {
                return (nil, nil)
            }
            let cont = existing.waiters.removeValue(forKey: waiterId)
            if existing.waiters.isEmpty {
                inFlightById.removeValue(forKey: entryId)
                if activeCoalesceId[existing.key] == entryId {
                    activeCoalesceId.removeValue(forKey: existing.key)
                }
                return (cont, existing.task)
            }
            inFlightById[entryId] = existing
            return (cont, nil)
        }
        waiterContinuation?.resume(throwing: CancellationError())
        taskToCancel?.cancel()
    }

    func decodeCachedOrParse<Response: Decodable & Sendable>(
        _ type: Response.Type,
        key: Key,
        result: RawResult,
        parse: (Data) throws -> Response
    ) throws -> Response {
        let typeId = ObjectIdentifier(type)
        return try decodeLock.withLock {
            if let cached = lock.withLock({ () -> Response? in
                guard let entry = entries[key],
                      entry.version == result.version,
                      let hit = entry.decodedByType[typeId] as? Response else {
                    return nil
                }
                decodedCacheHits += 1
                return hit
            }) {
                return cached
            }
            let parsed = try parse(result.data)
            lock.withLock {
                decodeCount += 1
                if var entry = entries[key], entry.version == result.version {
                    entry.decodedByType[typeId] = parsed
                    entries[key] = entry
                }
            }
            return parsed
        }
    }

    func clear(origin: String? = nil) {
        lock.withLock {
            if let origin {
                epochByOrigin[origin, default: 0] &+= 1
                entries = entries.filter { $0.key.origin != origin }
                activeCoalesceId = activeCoalesceId.filter { $0.key.origin != origin }
            } else {
                let allOrigins = Set(entries.keys.map(\.origin))
                    .union(activeCoalesceId.keys.map(\.origin))
                    .union(inFlightById.values.map(\.key.origin))
                    .union(epochByOrigin.keys)
                for item in allOrigins {
                    epochByOrigin[item, default: 0] &+= 1
                }
                entries.removeAll()
                activeCoalesceId.removeAll()
            }
        }
    }

    func bumpEpoch(origin: String) {
        lock.withLock {
            epochByOrigin[origin, default: 0] &+= 1
            entries = entries.filter { $0.key.origin != origin }
            activeCoalesceId = activeCoalesceId.filter { $0.key.origin != origin }
        }
    }

    func stats() -> SnapshotCacheStats {
        lock.withLock {
            SnapshotCacheStats(
                networkRequests: networkRequests,
                coalescedHits: coalescedHits,
                notModifiedHits: notModifiedHits,
                decodeCount: decodeCount,
                decodedCacheHits: decodedCacheHits
            )
        }
    }

    private func evictMismatchedAuthLocked(for key: Key) {
        entries = entries.filter { existingKey, _ in
            !(existingKey.origin == key.origin && existingKey.path == key.path && existingKey.authToken != key.authToken)
        }
    }

    private func storeResult(
        key: Key,
        requestEpoch: UInt64,
        result: (data: Data, response: HTTPURLResponse)
    ) -> RawResult {
        lock.withLock {
            let currentEpoch = epochByOrigin[key.origin, default: 0]
            if result.response.statusCode == 304 {
                if let existing = entries[key], currentEpoch == requestEpoch {
                    notModifiedHits += 1
                    return RawResult(
                        data: existing.data,
                        response: existing.response,
                        version: existing.version,
                        fromNotModified: true,
                        missingCacheFor304: false
                    )
                }
                return RawResult(
                    data: Data(),
                    response: result.response,
                    version: 0,
                    fromNotModified: true,
                    missingCacheFor304: true
                )
            }
            let version = nextVersion
            nextVersion &+= 1
            if currentEpoch == requestEpoch {
                if let rawEtag = result.response.value(forHTTPHeaderField: "ETag")?.trimmingCharacters(in: .whitespacesAndNewlines),
                   !rawEtag.isEmpty,
                   (200..<300).contains(result.response.statusCode) {
                    entries[key] = CacheEntry(
                        etag: rawEtag,
                        data: result.data,
                        response: result.response,
                        version: version,
                        decodedByType: [:]
                    )
                } else if (200..<300).contains(result.response.statusCode) {
                    entries.removeValue(forKey: key)
                }
            }
            return RawResult(
                data: result.data,
                response: result.response,
                version: version,
                fromNotModified: false,
                missingCacheFor304: false
            )
        }
    }
}

public final class AgentFlowAPIClient: Sendable {
    public let connectionIdStore: RealtimeConnectionIdStore
    private let session: URLSession
    private let decoder: JSONDecoder
    private let encoder: JSONEncoder
    private let snapshotCoordinator = SnapshotRequestCoordinator()

    public init(
        session: URLSession = .shared,
        connectionIdStore: RealtimeConnectionIdStore = RealtimeConnectionIdStore()
    ) {
        self.connectionIdStore = connectionIdStore
        self.session = session
        let decoder = JSONDecoder()
        decoder.dateDecodingStrategy = .iso8601
        self.decoder = decoder
        let encoder = JSONEncoder()
        encoder.dateEncodingStrategy = .iso8601
        self.encoder = encoder
    }

    public func clearSnapshotCache(for baseURL: URL? = nil) {
        let origin = baseURL.flatMap { Self.snapshotOrigin(for: $0) }
        snapshotCoordinator.clear(origin: origin)
    }

    public func snapshotCacheStats() async -> SnapshotCacheStats {
        snapshotCoordinator.stats()
    }

    private static func snapshotOrigin(for url: URL) -> String? {
        guard let components = URLComponents(url: url, resolvingAgainstBaseURL: true),
              let scheme = components.scheme?.lowercased(),
              let host = components.host?.lowercased(),
              !scheme.isEmpty,
              !host.isEmpty else {
            return nil
        }
        let port = components.port ?? (scheme == "https" ? 443 : (scheme == "http" ? 80 : 0))
        return "\(scheme)://\(host):\(port)"
    }

    private static func snapshotCacheKey(
        baseURL: URL,
        path: String,
        queryItems: [URLQueryItem],
        bearerToken: String?
    ) -> SnapshotRequestCoordinator.Key? {
        let normalizedPath = path.hasPrefix("/") ? path : "/\(path)"
        guard normalizedPath == "/api/snapshot",
              let origin = snapshotOrigin(for: baseURL) else {
            return nil
        }
        let query = queryItems
            .sorted { ($0.name, $0.value ?? "") < ($1.name, $1.value ?? "") }
            .map { "\($0.name)=\($0.value ?? "")" }
            .joined(separator: "&")
        return SnapshotRequestCoordinator.Key(
            origin: origin,
            path: normalizedPath,
            query: query,
            authToken: bearerToken ?? ""
        )
    }

    public func get<Response: Decodable & Sendable>(
        baseURL: URL,
        path: String,
        queryItems: [URLQueryItem] = [],
        bearerToken: String? = nil,
        classifyApprovalRead: Bool = false,
        classifyRecall: Bool = false,
        cachePolicy: URLRequest.CachePolicy? = nil,
        classifyReplyStyle: Bool = false,
        classifyPersonalDraft: Bool = false
    ) async throws -> Response {
        let request = try buildRequest(
            baseURL: baseURL,
            path: path,
            method: "GET",
            queryItems: queryItems,
            bearerToken: bearerToken,
            bodyData: nil,
            cachePolicy: cachePolicy
        )
        if cachePolicy != .reloadIgnoringLocalCacheData,
           let snapshotKey = Self.snapshotCacheKey(
               baseURL: baseURL,
               path: path,
               queryItems: queryItems,
               bearerToken: bearerToken
           ) {
            let result = try await snapshotCoordinator.fetch(key: snapshotKey, request: request) { [self] req in
                try await self.performTransport(req)
            }
            if !result.fromNotModified {
                try classifyResponse(
                    request: request,
                    data: result.data,
                    http: result.response,
                    classifyApprovalRead: classifyApprovalRead,
                    classifyRecall: classifyRecall,
                    classifyReplyStyle: classifyReplyStyle,
                    classifyPersonalDraft: classifyPersonalDraft,
                    passthroughStatuses: []
                )
            }
            return try snapshotCoordinator.decodeCachedOrParse(
                Response.self,
                key: snapshotKey,
                result: result
            ) { data in
                try decode(Response.self, from: data)
            }
        }
        let result = try await sendRaw(
            request,
            classifyApprovalRead: classifyApprovalRead,
            classifyRecall: classifyRecall,
            classifyReplyStyle: classifyReplyStyle,
            classifyPersonalDraft: classifyPersonalDraft
        )
        return try decode(Response.self, from: result.data)
    }

    /// Fetches raw bytes (for example an image) with the same transport rules as JSON calls.
    /// The response is returned as-is so the caller can check headers.
    public func getData(
        baseURL: URL,
        path: String,
        queryItems: [URLQueryItem] = [],
        bearerToken: String? = nil,
        accept: String,
        method: String = "GET",
        additionalHeaders: [String: String] = [:],
        classifyApprovalRead: Bool = false,
        classifySessionRead: Bool = false,
        cachePolicy: URLRequest.CachePolicy? = nil,
        passthroughStatuses: Set<Int> = []
    ) async throws -> (data: Data, response: HTTPURLResponse) {
        var request = try buildRequest(
            baseURL: baseURL,
            path: path,
            method: method,
            queryItems: queryItems,
            bearerToken: bearerToken,
            bodyData: nil,
            cachePolicy: cachePolicy
        )
        request.setValue(accept, forHTTPHeaderField: "Accept")
        for (header, value) in additionalHeaders {
            request.setValue(value, forHTTPHeaderField: header)
        }
        return try await sendRaw(
            request,
            classifyApprovalRead: classifyApprovalRead,
            classifySessionRead: classifySessionRead,
            passthroughStatuses: passthroughStatuses
        )
    }

    public func post<Body: Encodable & Sendable, Response: Decodable & Sendable>(
        baseURL: URL,
        path: String,
        queryItems: [URLQueryItem] = [],
        body: Body,
        bearerToken: String? = nil,
        classifyRecall: Bool = false,
        classifyRecallSend: Bool = false,
        classifyReplyStyle: Bool = false,
        classifyPersonalDraft: Bool = false
    ) async throws -> Response {
        try await postEncoded(
            baseURL: baseURL,
            path: path,
            queryItems: queryItems,
            data: encoder.encode(body),
            bearerToken: bearerToken,
            classifyRecall: classifyRecall,
            classifyRecallSend: classifyRecallSend,
            classifyReplyStyle: classifyReplyStyle,
            classifyPersonalDraft: classifyPersonalDraft
        )
    }

    func postRawAllowingStatuses<Body: Encodable & Sendable>(
        baseURL: URL,
        path: String,
        body: Body,
        bearerToken: String?,
        acceptedErrorStatuses: Set<Int>
    ) async throws -> (data: Data, statusCode: Int) {
        let request = try buildRequest(
            baseURL: baseURL,
            path: path,
            method: "POST",
            queryItems: [],
            bearerToken: bearerToken,
            bodyData: encoder.encode(body)
        )
        let result = try await sendRaw(
            request,
            passthroughStatuses: acceptedErrorStatuses
        )
        return (result.data, result.response.statusCode)
    }

    func postData(
        baseURL: URL,
        path: String,
        data: Data,
        bearerToken: String?,
        answerTimeout: TimeInterval,
        acceptedErrorStatuses: Set<Int>
    ) async throws -> (data: Data, statusCode: Int) {
        var request = try buildRequest(
            baseURL: baseURL,
            path: path,
            method: "POST",
            queryItems: [],
            bearerToken: bearerToken,
            bodyData: data
        )
        request.timeoutInterval = answerTimeout
        let result = try await sendRaw(request, passthroughStatuses: acceptedErrorStatuses)
        return (result.data, result.response.statusCode)
    }

    func postEncoded<Response: Decodable & Sendable>(
        baseURL: URL,
        path: String,
        queryItems: [URLQueryItem] = [],
        data: Data,
        bearerToken: String?,
        classifyRoomRefusal: Bool = false,
        classifyRecall: Bool = false,
        classifyRecallSend: Bool = false,
        classifyReplyStyle: Bool = false,
        classifyPersonalDraft: Bool = false
    ) async throws -> Response {
        var request = try buildRequest(
            baseURL: baseURL,
            path: path,
            method: "POST",
            queryItems: queryItems,
            bearerToken: bearerToken,
            bodyData: data
        )
        if classifyPersonalDraft { request.timeoutInterval = 600 }
        let result = try await sendRaw(
            request,
            classifyRoomRefusal: classifyRoomRefusal,
            classifyRecall: classifyRecall,
            classifyRecallSend: classifyRecallSend,
            classifyReplyStyle: classifyReplyStyle,
            classifyPersonalDraft: classifyPersonalDraft
        )
        return try decode(Response.self, from: result.data)
    }

    public func patch<Body: Encodable & Sendable, Response: Decodable & Sendable>(
        baseURL: URL,
        path: String,
        body: Body,
        bearerToken: String? = nil
    ) async throws -> Response {
        let data = try encoder.encode(body)
        let request = try buildRequest(
            baseURL: baseURL,
            path: path,
            method: "PATCH",
            queryItems: [],
            bearerToken: bearerToken,
            bodyData: data
        )
        return try await execute(request)
    }

    public func put<Body: Encodable & Sendable, Response: Decodable & Sendable>(
        baseURL: URL, path: String, body: Body, bearerToken: String? = nil
    ) async throws -> Response {
        let request = try buildRequest(
            baseURL: baseURL, path: path, method: "PUT", queryItems: [],
            bearerToken: bearerToken, bodyData: encoder.encode(body)
        )
        return try await execute(request)
    }

    public func delete(
        baseURL: URL,
        path: String,
        queryItems: [URLQueryItem] = [],
        bearerToken: String? = nil
    ) async throws {
        let request = try buildRequest(
            baseURL: baseURL,
            path: path,
            method: "DELETE",
            queryItems: queryItems,
            bearerToken: bearerToken,
            bodyData: nil
        )
        _ = try await send(request)
    }

    public func delete<Response: Decodable & Sendable>(
        baseURL: URL,
        path: String,
        queryItems: [URLQueryItem] = [],
        bearerToken: String? = nil
    ) async throws -> Response {
        let request = try buildRequest(
            baseURL: baseURL,
            path: path,
            method: "DELETE",
            queryItems: queryItems,
            bearerToken: bearerToken,
            bodyData: nil
        )
        return try await execute(request)
    }

    public func delete<Body: Encodable & Sendable, Response: Decodable & Sendable>(
        baseURL: URL,
        path: String,
        body: Body,
        queryItems: [URLQueryItem] = [],
        bearerToken: String? = nil
    ) async throws -> Response {
        let bodyData = try JSONEncoder().encode(body)
        let request = try buildRequest(
            baseURL: baseURL,
            path: path,
            method: "DELETE",
            queryItems: queryItems,
            bearerToken: bearerToken,
            bodyData: bodyData
        )
        return try await execute(request)
    }

    private func buildRequest(
        baseURL: URL,
        path: String,
        method: String,
        queryItems: [URLQueryItem],
        bearerToken: String?,
        bodyData: Data?,
        cachePolicy: URLRequest.CachePolicy? = nil
    ) throws -> URLRequest {
        guard var components = URLComponents(url: baseURL, resolvingAgainstBaseURL: true),
              let host = components.host,
              !host.isEmpty else {
            throw DomainError.invalidInput("Invalid base URL")
        }
        let scheme = (components.scheme ?? "").lowercased()
        let transport = TailscaleAddressClassifier.classify(host: host)
        if transport == .external {
            throw DomainError.invalidInput("External hosts are not permitted.")
        }
        if let bearerToken, !bearerToken.isEmpty, transport != .loopback, scheme != "https" {
            throw DomainError.invalidInput("HTTPS is required for authenticated remote requests.")
        }
        components.percentEncodedPath = path.hasPrefix("/") ? path : "/\(path)"
        if !queryItems.isEmpty {
            components.queryItems = queryItems
        }
        guard let url = components.url else {
            throw DomainError.invalidInput("Unable to build request URL")
        }
        var request = URLRequest(url: url)
        if let cachePolicy {
            request.cachePolicy = cachePolicy
        }
        request.httpMethod = method
        request.timeoutInterval = bodyData != nil ? 90 : 60
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        if let bearerToken, !bearerToken.isEmpty {
            request.setValue("Bearer \(bearerToken)", forHTTPHeaderField: "Authorization")
            if components.percentEncodedPath.hasPrefix("/api/"),
               let connectionId = connectionIdStore.connectionId(for: baseURL) {
                request.setValue(connectionId, forHTTPHeaderField: "X-AF-Connection-Id")
            }
        }
        if let bodyData {
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
            request.httpBody = bodyData
        }
        return request
    }

    private func execute<Response: Decodable & Sendable>(_ request: URLRequest) async throws -> Response {
        let data = try await send(request)
        return try decode(Response.self, from: data)
    }

    func decode<Response: Decodable>(_ type: Response.Type, from data: Data) throws -> Response {
        do {
            return try decoder.decode(Response.self, from: data)
        } catch {
            throw DomainError.networkFailure(UserFacingCopy.errorMessageKo(error))
        }
    }

    private func send(_ request: URLRequest) async throws -> Data {
        try await sendRaw(request).data
    }

    private func performTransport(
        _ request: URLRequest
    ) async throws -> (data: Data, response: HTTPURLResponse) {
        let data: Data
        let response: URLResponse
        do {
            (data, response) = try await session.data(for: request)
        } catch {
            let cancellation = CancellationError() as NSError
            let failure = error as NSError
            if failure.domain == cancellation.domain && failure.code == cancellation.code {
                throw CancellationError()
            }
            if let urlError = error as? URLError {
                throw DomainError.transportFailure(Self.transportKind(for: urlError.code), urlError.localizedDescription)
            }
            throw DomainError.networkFailure(error.localizedDescription)
        }
        guard let http = response as? HTTPURLResponse else {
            throw DomainError.networkFailure("Invalid HTTP response")
        }
        handleAuthSideEffects(request: request, data: data, http: http)
        return (data, http)
    }

    private func handleAuthSideEffects(request: URLRequest, data: Data, http: HTTPURLResponse) {
        let envelope = (200..<300).contains(http.statusCode) || http.statusCode == 304
            ? nil
            : try? decoder.decode(ApiErrorEnvelope.self, from: data)
        if let url = request.url,
           request.value(forHTTPHeaderField: "Authorization") != nil,
           url.path.hasPrefix("/api/") {
            let trimmedCode = envelope?.error?.code?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            let cleanCode = (trimmedCode?.isEmpty == false) ? trimmedCode : nil
            if http.statusCode == 401 {
                if cleanCode.map({ Self.sessionAuthErrorCodes.contains($0) }) ?? true {
                    connectionIdStore.clear(for: url)
                    if let origin = Self.snapshotOrigin(for: url) {
                        snapshotCoordinator.clear(origin: origin)
                    }
                }
            } else if http.statusCode == 403 {
                if let cleanCode, Self.authLossForbiddenCodes.contains(cleanCode) {
                    connectionIdStore.clear(for: url)
                    if let origin = Self.snapshotOrigin(for: url) {
                        snapshotCoordinator.clear(origin: origin)
                    }
                }
            }
        }
    }

    private func sendRaw(
        _ request: URLRequest,
        classifyRoomRefusal: Bool = false,
        classifyApprovalRead: Bool = false,
        classifySessionRead: Bool = false,
        classifyRecall: Bool = false,
        classifyRecallSend: Bool = false,
        classifyReplyStyle: Bool = false,
        classifyPersonalDraft: Bool = false,
        passthroughStatuses: Set<Int> = []
    ) async throws -> (data: Data, response: HTTPURLResponse) {
        let method = (request.httpMethod ?? "GET").uppercased()
        let isMutation = method != "GET" && method != "HEAD"
        if isMutation, let url = request.url, let origin = Self.snapshotOrigin(for: url) {
            snapshotCoordinator.bumpEpoch(origin: origin)
        }
        let (data, http) = try await performTransport(request)
        if isMutation,
           ((200..<300).contains(http.statusCode) || passthroughStatuses.contains(http.statusCode)),
           let url = request.url,
           let origin = Self.snapshotOrigin(for: url) {
            snapshotCoordinator.bumpEpoch(origin: origin)
        }
        try classifyResponse(
            request: request,
            data: data,
            http: http,
            classifyRoomRefusal: classifyRoomRefusal,
            classifyApprovalRead: classifyApprovalRead,
            classifySessionRead: classifySessionRead,
            classifyRecall: classifyRecall,
            classifyRecallSend: classifyRecallSend,
            classifyReplyStyle: classifyReplyStyle,
            classifyPersonalDraft: classifyPersonalDraft,
            passthroughStatuses: passthroughStatuses
        )
        return (data, http)
    }

    private func classifyResponse(
        request: URLRequest,
        data: Data,
        http: HTTPURLResponse,
        classifyRoomRefusal: Bool = false,
        classifyApprovalRead: Bool = false,
        classifySessionRead: Bool = false,
        classifyRecall: Bool = false,
        classifyRecallSend: Bool = false,
        classifyReplyStyle: Bool = false,
        classifyPersonalDraft: Bool = false,
        passthroughStatuses: Set<Int> = []
    ) throws {
        let envelope = ((200..<300).contains(http.statusCode) || passthroughStatuses.contains(http.statusCode))
            ? nil
            : try? decoder.decode(ApiErrorEnvelope.self, from: data)

        if classifyReplyStyle, !(200..<300).contains(http.statusCode), !passthroughStatuses.contains(http.statusCode) {
            let saving = request.httpMethod == "POST" && request.url?.path.hasSuffix("/personal-assist/style/examples") == true
            throw ReplyStyleFailure(status: http.statusCode, saving: saving)
        }

        if classifyPersonalDraft, !(200..<300).contains(http.statusCode), !passthroughStatuses.contains(http.statusCode) {
            throw PersonalDraftFailure(status: http.statusCode, code: envelope?.error?.code)
        }

        if classifyRoomRefusal, (400..<500).contains(http.statusCode),
           ![401, 408, 425, 429].contains(http.statusCode), let code = envelope?.error?.code {
            let isPreExecutionRefusal = http.statusCode != 409 || Self.roomPreExecutionConflictCodes.contains(code)
            if isPreExecutionRefusal {
                throw RoomRequestRefused(cause: .serverRefused(code: code, message: envelope?.error?.message ?? code))
            }
        }

        let rawRefusedCode = envelope?.error?.code
        let refusedCode = classifyApprovalRead && rawRefusedCode?.isEmpty == true ? nil : rawRefusedCode
        let sessionAuthFailure = http.statusCode == 401 && (refusedCode.map { Self.sessionAuthErrorCodes.contains($0) } ?? true)
        if classifyApprovalRead, !sessionAuthFailure,
           let refusal = DomainError.approvalReadRefusal(
               status: http.statusCode, code: refusedCode, message: envelope?.error?.message
           ) {
            throw refusal
        }

        if classifySessionRead, !sessionAuthFailure,
           let normalizedCode = refusedCode?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
           normalizedCode.isEmpty || !Self.authLossForbiddenCodes.contains(normalizedCode),
           http.statusCode == 403 || http.statusCode == 404 {
            throw SessionAccessDeniedError(
                statusCode: http.statusCode,
                code: normalizedCode.isEmpty ? nil : normalizedCode,
                message: envelope?.error?.message ?? "HTTP \(http.statusCode)"
            )
        }
        if classifySessionRead, !sessionAuthFailure,
           refusedCode == nil,
           http.statusCode == 403 || http.statusCode == 404 {
            throw SessionAccessDeniedError(
                statusCode: http.statusCode,
                code: nil,
                message: envelope?.error?.message ?? "HTTP \(http.statusCode)"
            )
        }

        if http.statusCode == 401 && !passthroughStatuses.contains(401) {
            guard let code = refusedCode, !Self.sessionAuthErrorCodes.contains(code) else {
                throw DomainError.unauthorized
            }
            throw DomainError.serverRefused(code: code, message: envelope?.error?.message ?? "Server returned status 401")
        }

        guard (200..<300).contains(http.statusCode) || passthroughStatuses.contains(http.statusCode) else {
            let detail = envelope?.error
            let shouldClassifyAsRecall = classifyRecall
                || (classifyRecallSend
                    && ConversationRecallPolicy.isRecallSpecificErrorCode(
                        code: detail?.code,
                        capability: detail?.capability
                    ))
            if shouldClassifyAsRecall {
                throw ConversationRecallApiError(
                    statusCode: http.statusCode,
                    code: detail?.code ?? "http_\(http.statusCode)",
                    message: detail?.message ?? "Server returned status \(http.statusCode)",
                    capability: detail?.capability,
                    reason: detail?.reason
                )
            }
            if let detail {
                throw DomainError.serverRefused(
                    code: detail.code ?? "http_\(http.statusCode)",
                    message: detail.message ?? "Server returned status \(http.statusCode)"
                )
            }
            throw DomainError.networkFailure("HTTP \(http.statusCode)")
        }
    }

    static let sessionAuthErrorCodes: Set<String> = ["unauthorized", "sign_in_required"]
    static let authLossForbiddenCodes: Set<String> = [
        "mobile_readonly",
        "readonly_forbidden",
        "forbidden_origin",
        "token_revoked",
        "unauthorized",
        "sign_in_required"
    ]
    static let roomPreExecutionConflictCodes: Set<String> = [
        "turn_seq_conflict",
        "room_not_active",
        "room_sender_changed",
        "material_version_mismatch",
        "material_recipient_mismatch",
        "material_request_mismatch"
    ]

    static func transportKind(for code: URLError.Code) -> TransportFailureKind {
        switch code {
        case .cannotFindHost, .dnsLookupFailed:
            return .hostNotFound
        case .cannotConnectToHost, .notConnectedToInternet, .internationalRoamingOff, .dataNotAllowed, .callIsActive:
            return .hostUnreachable
        case .secureConnectionFailed, .serverCertificateHasBadDate, .serverCertificateUntrusted,
             .serverCertificateHasUnknownRoot, .serverCertificateNotYetValid, .clientCertificateRejected,
             .clientCertificateRequired, .appTransportSecurityRequiresSecureConnection:
            return .tlsFailed
        case .timedOut:
            return .timedOut
        case .networkConnectionLost:
            return .connectionLost
        default:
            return .other
        }
    }
}
