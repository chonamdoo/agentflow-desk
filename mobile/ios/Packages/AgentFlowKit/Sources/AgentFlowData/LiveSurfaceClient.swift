import AgentFlowDomain
import Foundation

public enum LiveSurfaceEventDecoder {
    private struct RawEvent: Decodable {
        let type: String?
        let surfaceId: String?
        let kind: LiveSurfaceKind?
        let state: LiveSurfaceState?
        let generation: UInt64?
        let controlEpoch: UInt64?
        let previousEpoch: UInt64?
        let controlOwner: LiveSurfaceControlOwnerKind?
        let controlOwnerLabel: String?
        let canControl: Bool?
        let actions: LiveSurfaceActionCapabilities?
        let geometry: LiveSurfaceGeometry?
        let lastFrameAt: String?
        let pauseReason: LiveSurfacePauseReason?
        let reasonCode: String?
        let message: String?
        let inputId: String?
        let accepted: Bool?
        let code: String?
        let retryable: Bool?
    }

    public static func decode(from data: Data) -> LiveSurfaceServerEvent {
        guard let raw = try? JSONDecoder().decode(RawEvent.self, from: data),
              let type = raw.type else {
            return .unknown
        }
        switch type {
        case "ready":
            return .ready(
                surfaceId: raw.surfaceId ?? "",
                kind: raw.kind ?? .unknown,
                state: raw.state ?? .unknown,
                generation: raw.generation ?? 0,
                controlEpoch: raw.controlEpoch ?? 0,
                controlOwner: raw.controlOwner ?? .none,
                canControl: raw.canControl ?? false,
                actions: raw.actions ?? LiveSurfaceActionCapabilities(),
                geometry: raw.geometry
            )
        case "state":
            return .state(
                surfaceId: raw.surfaceId ?? "",
                state: raw.state ?? .unknown,
                generation: raw.generation ?? 0,
                lastFrameAt: raw.lastFrameAt,
                pauseReason: raw.pauseReason,
                reasonCode: raw.reasonCode,
                message: raw.message
            )
        case "control.changed":
            return .controlChanged(
                surfaceId: raw.surfaceId ?? "",
                controlEpoch: raw.controlEpoch ?? 0,
                controlOwner: raw.controlOwner ?? .none,
                controlOwnerLabel: raw.controlOwnerLabel,
                canControl: raw.canControl ?? false,
                previousEpoch: raw.previousEpoch
            )
        case "geometry":
            guard let geometry = raw.geometry else { return .unknown }
            return .geometry(
                surfaceId: raw.surfaceId ?? "",
                generation: raw.generation ?? 0,
                geometry: geometry
            )
        case "input.ack":
            return .inputAck(
                inputId: raw.inputId ?? "",
                controlEpoch: raw.controlEpoch ?? 0,
                accepted: raw.accepted ?? false
            )
        case "error":
            return .error(
                code: raw.code ?? "unknown",
                message: raw.message ?? "",
                retryable: raw.retryable ?? false,
                controlEpoch: raw.controlEpoch,
                inputId: raw.inputId
            )
        case "ended":
            return .ended(
                surfaceId: raw.surfaceId ?? "",
                generation: raw.generation ?? 0,
                reasonCode: raw.reasonCode,
                message: raw.message
            )
        default:
            return .unknown
        }
    }
}

public enum LiveSurfaceClientMessageEncoder {
    public static func jsonString(_ object: [String: Any]) -> String? {
        guard JSONSerialization.isValidJSONObject(object),
              let data = try? JSONSerialization.data(withJSONObject: object) else {
            return nil
        }
        return String(data: data, encoding: .utf8)
    }

    public static func hello(surfaceId: String, maxFps: Int = 15) -> String? {
        jsonString([
            "type": "hello",
            "surfaceId": surfaceId,
            "viewerMode": LiveSurfaceViewerMode.mobileSingle.rawValue,
            "maxFps": max(LiveSurfaceContract.minFPS, min(LiveSurfaceContract.maxFPS, maxFps))
        ])
    }

    public static func watch(surfaceId: String) -> String? {
        jsonString(["type": "watch", "surfaceId": surfaceId])
    }

    public static func pause(reason: LiveSurfacePauseReason) -> String? {
        jsonString(["type": "pause", "reason": reason.rawValue])
    }

    public static func resume() -> String? {
        jsonString(["type": "resume"])
    }

    public static func frameAck(generation: UInt64, frameSeq: UInt64, droppedSinceLast: UInt64) -> String? {
        jsonString([
            "type": "frame.ack",
            "generation": generation,
            "frameSeq": frameSeq,
            "droppedSinceLast": droppedSinceLast
        ])
    }

    public static func controlClaim(requestId: String, expectedEpoch: UInt64) -> String? {
        jsonString([
            "type": "control.claim",
            "requestId": requestId,
            "expectedEpoch": expectedEpoch
        ])
    }

    public static func controlRelease(controlEpoch: UInt64) -> String? {
        jsonString([
            "type": "control.release",
            "controlEpoch": controlEpoch
        ])
    }

    public static func tap(inputId: String, controlEpoch: UInt64, point: LiveSurfaceNormalizedPoint) -> String? {
        jsonString([
            "type": "input",
            "inputId": inputId,
            "controlEpoch": controlEpoch,
            "action": [
                "kind": "tap",
                "point": ["x": point.x, "y": point.y]
            ]
        ])
    }

    public static func swipe(
        inputId: String,
        controlEpoch: UInt64,
        start: LiveSurfaceNormalizedPoint,
        end: LiveSurfaceNormalizedPoint,
        durationMs: Int = 280
    ) -> String? {
        jsonString([
            "type": "input",
            "inputId": inputId,
            "controlEpoch": controlEpoch,
            "action": [
                "kind": "swipe",
                "start": ["x": start.x, "y": start.y],
                "end": ["x": end.x, "y": end.y],
                "durationMs": max(50, min(2000, durationMs))
            ]
        ])
    }

    public static func text(inputId: String, controlEpoch: UInt64, value: String) -> String? {
        jsonString([
            "type": "input",
            "inputId": inputId,
            "controlEpoch": controlEpoch,
            "isComposing": false,
            "action": [
                "kind": "text",
                "text": value,
                "composing": false
            ]
        ])
    }

    public static func key(inputId: String, controlEpoch: UInt64, key: LiveSurfaceKey) -> String? {
        jsonString([
            "type": "input",
            "inputId": inputId,
            "controlEpoch": controlEpoch,
            "action": [
                "kind": "key",
                "key": key.rawValue
            ]
        ])
    }

    public static func close(reason: String = "user_closed") -> String? {
        jsonString(["type": "close", "reason": reason])
    }
}

private final class URLSessionLiveSurfaceWebSocketTask: LiveSurfaceWebSocketTask, @unchecked Sendable {
    private let task: URLSessionWebSocketTask

    init(task: URLSessionWebSocketTask) {
        self.task = task
    }

    func resume() {
        task.resume()
    }

    func send(_ message: URLSessionWebSocketTask.Message) async throws {
        try await task.send(message)
    }

    func receive() async throws -> URLSessionWebSocketTask.Message {
        try await task.receive()
    }

    func cancel(with closeCode: URLSessionWebSocketTask.CloseCode, reason: Data?) {
        task.cancel(with: closeCode, reason: reason)
    }
}

public final class LiveSurfaceClient: LiveSurfaceClientProtocol, LiveSurfaceDevicePowerClientProtocol, Sendable {
    private let api: AgentFlowAPIClient
    private let profileStore: RemoteProfileStore
    private let boundHost: RemoteHostProfile?
    private let webSocketFactory: @Sendable (URL) -> any LiveSurfaceWebSocketTask

    public init(
        api: AgentFlowAPIClient,
        profileStore: RemoteProfileStore,
        boundHost: RemoteHostProfile? = nil,
        webSocketFactory: (@Sendable (URL) -> any LiveSurfaceWebSocketTask)? = nil
    ) {
        self.api = api
        self.profileStore = profileStore
        self.boundHost = boundHost
        self.webSocketFactory = webSocketFactory ?? { url in
            URLSessionLiveSurfaceWebSocketTask(task: URLSession.shared.webSocketTask(with: url))
        }
    }

    public func makeWebSocket(url: URL) -> any LiveSurfaceWebSocketTask {
        webSocketFactory(url)
    }

    private struct CapabilitiesEnvelope: Decodable {
        struct Capabilities: Decodable {
            struct Item: Decodable {
                let state: String?
                let reason: String?

                var availability: ServerCapabilityAvailability {
                    state == "available" ? .available : .unavailable(reason: reason)
                }
            }
            let schema: Int?
            let items: [String: Item]?
        }
        let capabilities: Capabilities?
    }

    private func execute<T: Sendable>(
        write: Bool,
        operation: (HostRequestContext) async throws -> T
    ) async throws -> T {
        if let boundHost {
            let context = try await profileStore.boundRequestContext(for: boundHost, requireWrite: write)
            return try await profileStore.executeIsolated(context: context, operation: operation)
        }
        let context = try await profileStore.activeRequestContext()
        if write && context.profile.scope != .standard {
            throw DomainError.serverRefused(
                code: LiveSurfaceContract.errorForbidden,
                message: "읽기 전용 연결에서는 실행 화면을 제어할 수 없습니다."
            )
        }
        return try await profileStore.executeIsolated(context: context, operation: operation)
    }

    private static func encodeSegment(_ raw: String, field: String) throws -> String {
        guard let encoded = RemoteHostProfile.encodePathSegment(raw) else {
            throw DomainError.invalidInput("유효하지 않은 \(field)입니다.")
        }
        return encoded
    }

    public func fetchCapabilities() async throws -> LiveSurfaceCapabilities {
        try await execute(write: false) { context in
            let envelope: CapabilitiesEnvelope = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/snapshot",
                bearerToken: context.token
            )
            let mapped = envelope.capabilities?.items?.mapValues(\.availability)
            return LiveSurfaceCapabilities.from(schema: envelope.capabilities?.schema, items: mapped)
        }
    }

    public func listSurfaces(sessionId: String) async throws -> LiveSurfaceListResponse {
        let encoded = try Self.encodeSegment(sessionId, field: "sessionId")
        return try await execute(write: false) { context in
            try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/sessions/\(encoded)/live-surfaces",
                bearerToken: context.token
            )
        }
    }

    public func createSurface(sessionId: String, request: LiveSurfaceCreateRequest) async throws -> LiveSurfaceSummary {
        let encoded = try Self.encodeSegment(sessionId, field: "sessionId")
        return try await execute(write: true) { context in
            try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/sessions/\(encoded)/live-surfaces",
                body: request,
                bearerToken: context.token
            )
        }
    }

    public func fetchSurface(surfaceId: String) async throws -> LiveSurfaceSummary {
        let encoded = try Self.encodeSegment(surfaceId, field: "surfaceId")
        return try await execute(write: false) { context in
            try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/live-surfaces/\(encoded)",
                bearerToken: context.token
            )
        }
    }

    public func deleteSurface(surfaceId: String) async throws {
        let encoded = try Self.encodeSegment(surfaceId, field: "surfaceId")
        _ = try await execute(write: true) { context in
            try await api.delete(
                baseURL: context.profile.baseURL,
                path: "/api/live-surfaces/\(encoded)",
                bearerToken: context.token
            )
        }
    }

    public func issueTicket(surfaceId: String) async throws -> LiveSurfaceTicketResponse {
        let encoded = try Self.encodeSegment(surfaceId, field: "surfaceId")
        let response: LiveSurfaceTicketResponse = try await execute(write: false) { context in
            struct EmptyBody: Encodable {}
            return try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/live-surfaces/\(encoded)/ticket",
                body: EmptyBody(),
                bearerToken: context.token
            )
        }
        guard response.isValidScope else {
            throw DomainError.serverRefused(
                code: LiveSurfaceContract.errorTicketInvalid,
                message: "실행 화면 전용 티켓을 확인할 수 없습니다."
            )
        }
        return response
    }

    private struct DevicesEnvelope: Decodable {
        let devices: [LiveSurfaceDevice]
    }

    public func listDevices() async throws -> [LiveSurfaceDevice] {
        try await execute(write: false) { context in
            let envelope: DevicesEnvelope = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/qa/mobile/devices",
                bearerToken: context.token
            )
            return envelope.devices
        }
    }

    public func shutdownDevice(platform: LiveSurfaceKind, deviceId: String) async throws {
        guard LiveSurfaceDevice.canShutdown(kind: platform, deviceId: deviceId) else {
            throw DomainError.invalidInput("이 기기는 전원 종료를 지원하지 않아요.")
        }
        let encodedId = try Self.encodeSegment(deviceId, field: "deviceId")
        let _: ShutdownEnvelope = try await execute(write: true) { context in
            struct EmptyBody: Encodable {}
            return try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/qa/mobile/devices/\(platform.rawValue)/\(encodedId)/shutdown",
                body: EmptyBody(),
                bearerToken: context.token
            )
        }
    }

    private struct ShutdownEnvelope: Decodable {
        let ok: Bool?
    }

    public func webSocketURL(surfaceId: String, ticket: String) async -> URL? {
        let profile: RemoteHostProfile?
        if let boundHost {
            profile = boundHost
        } else {
            profile = await profileStore.activeProfile()
        }
        guard let profile else {
            return nil
        }
        return Self.makeWebSocketURL(baseURL: profile.baseURL, surfaceId: surfaceId, ticket: ticket)
    }

    public static func makeWebSocketURL(baseURL: URL, surfaceId: String, ticket: String) -> URL? {
        guard !surfaceId.isEmpty, !ticket.isEmpty,
              var components = URLComponents(url: baseURL, resolvingAgainstBaseURL: false) else {
            return nil
        }
        components.scheme = baseURL.scheme?.lowercased() == "https" ? "wss" : "ws"
        components.path = LiveSurfaceContract.wsPath
        components.queryItems = [
            URLQueryItem(name: "surfaceId", value: surfaceId),
            URLQueryItem(name: "ticket", value: ticket)
        ]
        return components.url
    }
}
