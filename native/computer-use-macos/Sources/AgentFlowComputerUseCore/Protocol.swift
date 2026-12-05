import Foundation

public enum HelperConstants {
    public static let version = "0.1.0"
    public static let platform = "macos"
}

public enum RPCErrorCode: String, Codable, Sendable, Equatable {
    case unauthorized
    case permissionDenied = "permission_denied"
    case screenLocked = "screen_locked"
    case blockedApp = "blocked_app"
    case blockedShortcut = "blocked_shortcut"
    case outOfScope = "out_of_scope"
    case activationFailed = "activation_failed"
    case notFound = "not_found"
    case invalidParams = "invalid_params"
    case timeout
    case internalError = "internal_error"
}

public struct RPCErrorBody: Codable, Sendable, Equatable {
    public let code: RPCErrorCode
    public let message: String

    public init(code: RPCErrorCode, message: String) {
        self.code = code
        self.message = message
    }
}

public struct HelperError: Error, Sendable, Equatable {
    public let code: RPCErrorCode
    public let message: String

    public init(code: RPCErrorCode, message: String) {
        self.code = code
        self.message = message
    }

    public var errorBody: RPCErrorBody {
        RPCErrorBody(code: code, message: message)
    }
}

public enum JSONValue: Codable, Sendable, Equatable {
    case null
    case bool(Bool)
    case int(Int)
    case double(Double)
    case string(String)
    case array([JSONValue])
    case object([String: JSONValue])

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        if container.decodeNil() {
            self = .null
        } else if let boolValue = try? container.decode(Bool.self) {
            self = .bool(boolValue)
        } else if let intValue = try? container.decode(Int.self) {
            self = .int(intValue)
        } else if let doubleValue = try? container.decode(Double.self) {
            self = .double(doubleValue)
        } else if let stringValue = try? container.decode(String.self) {
            self = .string(stringValue)
        } else if let arrayValue = try? container.decode([JSONValue].self) {
            self = .array(arrayValue)
        } else if let objectValue = try? container.decode([String: JSONValue].self) {
            self = .object(objectValue)
        } else {
            throw DecodingError.dataCorruptedError(
                in: container,
                debugDescription: "Unsupported JSON value"
            )
        }
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.singleValueContainer()
        switch self {
        case .null:
            try container.encodeNil()
        case .bool(let value):
            try container.encode(value)
        case .int(let value):
            try container.encode(value)
        case .double(let value):
            try container.encode(value)
        case .string(let value):
            try container.encode(value)
        case .array(let value):
            try container.encode(value)
        case .object(let value):
            try container.encode(value)
        }
    }

    public var objectValue: [String: JSONValue]? {
        if case .object(let dictionary) = self {
            return dictionary
        }
        return nil
    }

    public func string(forKey key: String) -> String? {
        guard case .object(let dictionary) = self,
              case .string(let value) = dictionary[key] else {
            return nil
        }
        return value
    }

    public func bool(forKey key: String) -> Bool? {
        guard case .object(let dictionary) = self,
              case .bool(let value) = dictionary[key] else {
            return nil
        }
        return value
    }

    public func int(forKey key: String) -> Int? {
        guard case .object(let dictionary) = self else {
            return nil
        }
        switch dictionary[key] {
        case .int(let value):
            return value
        case .double(let value) where value.rounded() == value:
            return Int(value)
        default:
            return nil
        }
    }

    public func double(forKey key: String) -> Double? {
        guard case .object(let dictionary) = self else {
            return nil
        }
        switch dictionary[key] {
        case .double(let value):
            return value
        case .int(let value):
            return Double(value)
        default:
            return nil
        }
    }

    public func stringArray(forKey key: String) -> [String]? {
        guard case .object(let dictionary) = self,
              case .array(let items) = dictionary[key] else {
            return nil
        }
        var result: [String] = []
        result.reserveCapacity(items.count)
        for item in items {
            guard case .string(let text) = item else {
                return nil
            }
            result.append(text)
        }
        return result
    }

    public static func fromEncodable<T: Encodable>(_ value: T) throws -> JSONValue {
        let data = try WireCodec.encode(value)
        return try WireCodec.decode(JSONValue.self, from: data)
    }
}

public struct AuthHandshakeRequest: Codable, Sendable, Equatable {
    public let auth: String

    public init(auth: String) {
        self.auth = auth
    }
}

public struct AuthHandshakeResponse: Codable, Sendable, Equatable {
    public let ok: Bool
    public let ready: Bool?
    public let error: RPCErrorBody?

    public static func readyResponse() -> AuthHandshakeResponse {
        AuthHandshakeResponse(ok: true, ready: true, error: nil)
    }

    public static func unauthorized(message: String = "invalid auth token") -> AuthHandshakeResponse {
        AuthHandshakeResponse(
            ok: false,
            ready: nil,
            error: RPCErrorBody(code: .unauthorized, message: message)
        )
    }
}

public struct RPCRequest: Codable, Sendable, Equatable {
    public let id: String
    public let method: String
    public let params: JSONValue

    public init(id: String, method: String, params: JSONValue = .object([:])) {
        self.id = id
        self.method = method
        self.params = params
    }

    private enum CodingKeys: String, CodingKey {
        case id
        case method
        case params
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.id = try container.decode(String.self, forKey: .id)
        self.method = try container.decode(String.self, forKey: .method)
        self.params = try container.decodeIfPresent(JSONValue.self, forKey: .params) ?? .object([:])
    }
}

public struct RPCResponse: Codable, Sendable, Equatable {
    public let id: String
    public let ok: Bool
    public let result: JSONValue?
    public let error: RPCErrorBody?

    public static func success(id: String, result: JSONValue) -> RPCResponse {
        RPCResponse(id: id, ok: true, result: result, error: nil)
    }

    public static func failure(id: String, code: RPCErrorCode, message: String) -> RPCResponse {
        RPCResponse(
            id: id,
            ok: false,
            result: nil,
            error: RPCErrorBody(code: code, message: message)
        )
    }

    public static func failure(id: String, error: HelperError) -> RPCResponse {
        failure(id: id, code: error.code, message: error.message)
    }
}

public struct PermissionsStatusResult: Codable, Sendable, Equatable {
    public let accessibility: Bool
    public let screenRecording: Bool
    public let sessionLocked: Bool
    public let platform: String
    public let signing: HelperSigning

    public init(
        accessibility: Bool,
        screenRecording: Bool,
        sessionLocked: Bool,
        platform: String = HelperConstants.platform,
        signing: HelperSigning = .unknown
    ) {
        self.accessibility = accessibility
        self.screenRecording = screenRecording
        self.sessionLocked = sessionLocked
        self.platform = platform
        self.signing = signing
    }
}

public struct PingResult: Codable, Sendable, Equatable {
    public let pong: Bool
    public let version: String

    public init(pong: Bool = true, version: String = HelperConstants.version) {
        self.pong = pong
        self.version = version
    }
}

public struct OpenPermissionsResult: Codable, Sendable, Equatable {
    public let opened: Bool

    public init(opened: Bool) {
        self.opened = opened
    }
}

public struct RunningAppInfo: Codable, Sendable, Equatable {
    public let bundleId: String
    public let name: String
    public let pid: Int
    public let active: Bool
    public let blocked: Bool

    public init(bundleId: String, name: String, pid: Int, active: Bool, blocked: Bool) {
        self.bundleId = bundleId
        self.name = name
        self.pid = pid
        self.active = active
        self.blocked = blocked
    }
}

public struct ListAppsResult: Codable, Sendable, Equatable {
    public let apps: [RunningAppInfo]

    public init(apps: [RunningAppInfo]) {
        self.apps = apps
    }
}

public struct WindowInfo: Codable, Sendable, Equatable {
    public let windowId: UInt32
    public let bundleId: String
    public let appName: String
    public let title: String
    public let x: Double
    public let y: Double
    public let width: Double
    public let height: Double
    public let focused: Bool

    public init(
        windowId: UInt32,
        bundleId: String,
        appName: String,
        title: String,
        x: Double,
        y: Double,
        width: Double,
        height: Double,
        focused: Bool
    ) {
        self.windowId = windowId
        self.bundleId = bundleId
        self.appName = appName
        self.title = title
        self.x = x
        self.y = y
        self.width = width
        self.height = height
        self.focused = focused
    }
}

public struct ListWindowsResult: Codable, Sendable, Equatable {
    public let windows: [WindowInfo]

    public init(windows: [WindowInfo]) {
        self.windows = windows
    }
}

public struct AccessibilityNode: Codable, Sendable, Equatable {
    public let refId: String
    public let role: String
    public let title: String
    public let value: String
    public let x: Double
    public let y: Double
    public let width: Double
    public let height: Double
    public let enabled: Bool
    public let focused: Bool
    public let redacted: Bool
    public let depth: Int

    public init(
        refId: String,
        role: String,
        title: String,
        value: String,
        x: Double,
        y: Double,
        width: Double,
        height: Double,
        enabled: Bool,
        focused: Bool,
        redacted: Bool,
        depth: Int
    ) {
        self.refId = refId
        self.role = role
        self.title = title
        self.value = value
        self.x = x
        self.y = y
        self.width = width
        self.height = height
        self.enabled = enabled
        self.focused = focused
        self.redacted = redacted
        self.depth = depth
    }
}

public struct AppStateResult: Codable, Sendable, Equatable {
    public let bundleId: String
    public let appName: String
    public let windowTitle: String
    public let windowId: UInt32?
    public let sessionLocked: Bool
    public let nodes: [AccessibilityNode]
    public let screenshotPngBase64: String?

    public init(
        bundleId: String,
        appName: String,
        windowTitle: String,
        sessionLocked: Bool,
        nodes: [AccessibilityNode],
        screenshotPngBase64: String? = nil,
        windowId: UInt32? = nil
    ) {
        self.bundleId = bundleId
        self.appName = appName
        self.windowTitle = windowTitle
        self.windowId = windowId
        self.sessionLocked = sessionLocked
        self.nodes = nodes
        self.screenshotPngBase64 = screenshotPngBase64
    }
}

public struct ClickResult: Codable, Sendable, Equatable {
    public let performed: Bool
    public let method: String
    public let verified: Bool
    public let summary: String

    public init(performed: Bool, method: String, verified: Bool, summary: String) {
        self.performed = performed
        self.method = method
        self.verified = verified
        self.summary = summary
    }
}

public struct ActionResult: Codable, Sendable, Equatable {
    public let performed: Bool
    public let verified: Bool
    public let summary: String

    public init(performed: Bool, verified: Bool, summary: String) {
        self.performed = performed
        self.verified = verified
        self.summary = summary
    }
}

public struct ActivateAppResult: Codable, Sendable, Equatable {
    public let activated: Bool
    public let bundleId: String

    public init(activated: Bool, bundleId: String) {
        self.activated = activated
        self.bundleId = bundleId
    }
}

public struct LaunchAppResult: Codable, Sendable, Equatable {
    public let launched: Bool
    public let bundleId: String

    public init(launched: Bool, bundleId: String) {
        self.launched = launched
        self.bundleId = bundleId
    }
}

public enum PermissionPane: String, Codable, Sendable {
    case accessibility
    case screenRecording = "screen_recording"

    public var systemSettingsURLString: String {
        switch self {
        case .accessibility:
            return "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
        case .screenRecording:
            return "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"
        }
    }
}

public enum WireCodec {
    public static func encode<T: Encodable>(_ value: T) throws -> Data {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys, .withoutEscapingSlashes]
        return try encoder.encode(value)
    }

    public static func encodeLine<T: Encodable>(_ value: T) throws -> Data {
        var data = try encode(value)
        data.append(0x0A)
        return data
    }

    public static func encodeString<T: Encodable>(_ value: T) throws -> String {
        let data = try encode(value)
        guard let text = String(data: data, encoding: .utf8) else {
            throw HelperError(code: .internalError, message: "failed to encode UTF-8 JSON")
        }
        return text
    }

    public static func decode<T: Decodable>(_ type: T.Type, from data: Data) throws -> T {
        let decoder = JSONDecoder()
        return try decoder.decode(type, from: data)
    }
}
