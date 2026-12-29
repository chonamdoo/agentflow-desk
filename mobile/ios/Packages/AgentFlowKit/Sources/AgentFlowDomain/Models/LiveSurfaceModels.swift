import Foundation

public enum LiveSurfaceContract {
    public static let schema = 1
    public static let frameMagic: [UInt8] = [0x41, 0x46, 0x4C, 0x53]
    public static let frameVersion: UInt8 = 1
    public static let frameHeaderLength = 36
    public static let maxFrameBytes = 8 * 1024 * 1024
    public static let maxIdLength = 128
    public static let maxTextBytes = 4_096
    public static let maxURLLength = 2_048
    public static let minFPS = 1
    public static let maxFPS = 30
    public static let idleCaptureStopMs: UInt64 = 2_000
    public static let defaultTicketTTLSecs = 30
    public static let maxInFlightFramesPerViewer = 1
    public static let mobileMaxOpenDevices = 1

    public static let wsPath = "/ws/live-surface"
    public static let legacyBrowserWsPath = "/ws/browser"
    public static let ticketScope = "live_surface"

    public static let capLiveSurface = "live.surface"
    public static let capLiveAndroid = "live.android"
    public static let capLiveIOS = "live.ios"
    public static let capLiveChrome = "live.chrome"
    public static let capLiveRemoteControl = "live.remote_control"

    public static let errorForbidden = "forbidden"
    public static let errorStaleControlEpoch = "stale_control_epoch"
    public static let errorControlNotHeld = "control_not_held"
    public static let errorDeviceLocked = "device_locked"
    public static let errorTicketInvalid = "invalid_live_surface_ticket"
    public static let errorInvalidInput = "invalid_input"
    public static let errorViewerLimit = "mobile_single_surface_limit"
    public static let errorSensitiveScreen = "sensitive_screen_redacted"
    public static let errorNotFound = "live_surface_not_found"
    public static let errorClosed = "live_surface_closed"
    public static let errorSessionNotFound = "session_not_found"
    public static let errorMobileReadonly = "mobile_readonly"
    public static let errorUnauthorized = "unauthorized"
    public static let errorForbiddenOrigin = "forbidden_origin"
    public static let errorInUse = "in_use"
    public static let errorCapabilityUnavailable = "capability_unavailable"
    public static let errorDeviceNotFound = "device_not_found"
    public static let errorBootTimeout = "boot_timeout"
    public static let errorBootFailed = "boot_failed"
    public static let errorDeviceBooting = "device_booting"
    public static let errorInvalidTargetId = "invalid_target_id"
    public static let errorAmbiguousDevice = "ambiguous_device"
    public static let errorDeviceIdentityUnknown = "device_identity_unknown"
    public static let errorDeviceShuttingDown = "device_shutting_down"
}

public enum LiveSurfaceKind: String, Codable, Sendable, Equatable, Hashable {
    case android
    case ios
    case chrome
    case unknown

    public init(from decoder: Decoder) throws {
        let raw = try? decoder.singleValueContainer().decode(String.self)
        let cleaned = raw?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        self = LiveSurfaceKind(rawValue: cleaned) ?? .unknown
    }

    public var capabilityKey: String? {
        switch self {
        case .android: return LiveSurfaceContract.capLiveAndroid
        case .ios: return LiveSurfaceContract.capLiveIOS
        case .chrome: return LiveSurfaceContract.capLiveChrome
        case .unknown: return nil
        }
    }

    public static let phoneOrder: [LiveSurfaceKind] = [.android, .ios, .chrome]

    public var supportsBackButton: Bool {
        self == .android || self == .chrome
    }

    public var labelKo: String {
        switch self {
        case .android: return "Android 에뮬레이터"
        case .ios: return "iOS 시뮬레이터"
        case .chrome: return "Chrome"
        case .unknown: return "실행 화면"
        }
    }

    public var categoryKo: String {
        self == .chrome ? "브라우저" : labelKo
    }

    public var platformKo: String {
        switch self {
        case .android: return "Android"
        case .ios: return "iOS"
        case .chrome, .unknown: return categoryKo
        }
    }

    public var systemIconName: String {
        switch self {
        case .chrome: return "globe"
        case .android, .ios: return "iphone"
        case .unknown: return "display"
        }
    }
}

public enum LiveSurfaceState: String, Codable, Sendable, Equatable, Hashable {
    case starting
    case live
    case paused
    case reconnecting
    case ended
    case error
    case unknown

    public init(from decoder: Decoder) throws {
        let raw = try? decoder.singleValueContainer().decode(String.self)
        let cleaned = raw?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        self = LiveSurfaceState(rawValue: cleaned) ?? .unknown
    }

    public var isTerminal: Bool {
        self == .ended || self == .error
    }

    public var isDisconnected: Bool {
        isTerminal || self == .reconnecting
    }
}

public enum LiveSurfaceViewerMode: String, Codable, Sendable, Equatable, Hashable {
    case pip
    case docked
    case expanded
    case mobileSingle = "mobile_single"
    case unknown

    public init(from decoder: Decoder) throws {
        let raw = try? decoder.singleValueContainer().decode(String.self)
        let cleaned = raw?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        self = LiveSurfaceViewerMode(rawValue: cleaned) ?? .unknown
    }
}

public enum LiveSurfaceControlOwnerKind: String, Codable, Sendable, Equatable, Hashable {
    case none
    case agent
    case user
    case unknown

    public init(from decoder: Decoder) throws {
        let raw = try? decoder.singleValueContainer().decode(String.self)
        let cleaned = raw?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        self = LiveSurfaceControlOwnerKind(rawValue: cleaned) ?? .unknown
    }
}

public enum LiveSurfacePauseReason: String, Codable, Sendable, Equatable, Hashable {
    case clientRequested = "client_requested"
    case backgrounded
    case collapsed
    case sensitiveScreen = "sensitive_screen"
    case deviceLocked = "device_locked"
    case noActiveViewers = "no_active_viewers"
    case unknown

    public init(from decoder: Decoder) throws {
        let raw = try? decoder.singleValueContainer().decode(String.self)
        let cleaned = raw?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        self = LiveSurfacePauseReason(rawValue: cleaned) ?? .unknown
    }
}

public enum LiveSurfaceFrameCodec: UInt8, Codable, Sendable, Equatable, Hashable {
    case jpeg = 1
    case png = 2

    public var name: String {
        switch self {
        case .jpeg: return "jpeg"
        case .png: return "png"
        }
    }
}

public enum LiveSurfaceKey: String, Codable, Sendable, Equatable, Hashable {
    case home
    case back
    case enter
}

public struct LiveSurfaceActionCapabilities: Codable, Sendable, Equatable, Hashable {
    public let tap: Bool
    public let swipe: Bool
    public let unicodeText: Bool
    public let home: Bool
    public let back: Bool
    public let enter: Bool

    public init(
        tap: Bool = false,
        swipe: Bool = false,
        unicodeText: Bool = false,
        home: Bool = false,
        back: Bool = false,
        enter: Bool = false
    ) {
        self.tap = tap
        self.swipe = swipe
        self.unicodeText = unicodeText
        self.home = home
        self.back = back
        self.enter = enter
    }
}

public struct LiveSurfaceGeometry: Codable, Sendable, Equatable, Hashable {
    public let width: Int
    public let height: Int
    public let rotationDeg: Int

    public init(width: Int, height: Int, rotationDeg: Int = 0) {
        self.width = width
        self.height = height
        self.rotationDeg = rotationDeg
    }

    public var isValid: Bool {
        width > 0 && height > 0 && (rotationDeg == 0 || rotationDeg == 90 || rotationDeg == 180 || rotationDeg == 270)
    }

    public var aspectRatio: Double {
        guard isValid else { return 9.0 / 19.5 }
        return Double(width) / Double(height)
    }
}

public struct LiveSurfaceNormalizedPoint: Codable, Sendable, Equatable, Hashable {
    public let x: Double
    public let y: Double

    public init(x: Double, y: Double) {
        self.x = x
        self.y = y
    }

    public var isValid: Bool {
        x.isFinite && y.isFinite && (0.0...1.0).contains(x) && (0.0...1.0).contains(y)
    }

    public static func clamped(x: Double, y: Double) -> LiveSurfaceNormalizedPoint {
        LiveSurfaceNormalizedPoint(
            x: x.isFinite ? min(1.0, max(0.0, x)) : 0.0,
            y: y.isFinite ? min(1.0, max(0.0, y)) : 0.0
        )
    }
}

public struct LiveSurfaceSummary: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let surfaceId: String
    public let sessionId: String
    public let kind: LiveSurfaceKind
    public let state: LiveSurfaceState
    public let displayName: String
    public let subtitle: String?
    public let actions: LiveSurfaceActionCapabilities
    public let controlEpoch: UInt64
    public let controlOwner: LiveSurfaceControlOwnerKind
    public let controlOwnerLabel: String?
    public let canControl: Bool
    public let geometry: LiveSurfaceGeometry?
    public let lastFrameAt: String?
    public let activeViewers: Int
    public let generation: UInt64
    public let reasonCode: String?
    public let message: String?

    public var id: String { surfaceId }

    public var isSensitivePaused: Bool {
        state == .paused && reasonCode == LiveSurfaceContract.errorSensitiveScreen
    }

    public var isDeviceLockedPaused: Bool {
        state == .paused && reasonCode == LiveSurfaceContract.errorDeviceLocked
    }

    public var isForcedPaused: Bool {
        isSensitivePaused || isDeviceLockedPaused
    }

    public var isTerminalBootFailure: Bool {
        guard state == .error, let code = reasonCode?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() else {
            return false
        }
        return code == LiveSurfaceContract.errorBootTimeout
            || code == LiveSurfaceContract.errorBootFailed
            || code == LiveSurfaceContract.errorDeviceNotFound
            || code == LiveSurfaceContract.errorInvalidTargetId
    }

    public func renamed(_ name: String) -> LiveSurfaceSummary {
        LiveSurfaceSummary(
            surfaceId: surfaceId,
            sessionId: sessionId,
            kind: kind,
            state: state,
            displayName: name,
            subtitle: subtitle,
            actions: actions,
            controlEpoch: controlEpoch,
            controlOwner: controlOwner,
            controlOwnerLabel: controlOwnerLabel,
            canControl: canControl,
            geometry: geometry,
            lastFrameAt: lastFrameAt,
            activeViewers: activeViewers,
            generation: generation,
            reasonCode: reasonCode,
            message: message
        )
    }

    public init(
        surfaceId: String,
        sessionId: String,
        kind: LiveSurfaceKind,
        state: LiveSurfaceState,
        displayName: String,
        subtitle: String? = nil,
        actions: LiveSurfaceActionCapabilities = LiveSurfaceActionCapabilities(),
        controlEpoch: UInt64 = 0,
        controlOwner: LiveSurfaceControlOwnerKind = .none,
        controlOwnerLabel: String? = nil,
        canControl: Bool = false,
        geometry: LiveSurfaceGeometry? = nil,
        lastFrameAt: String? = nil,
        activeViewers: Int = 0,
        generation: UInt64 = 0,
        reasonCode: String? = nil,
        message: String? = nil
    ) {
        self.surfaceId = surfaceId
        self.sessionId = sessionId
        self.kind = kind
        self.state = state
        self.displayName = displayName
        self.subtitle = subtitle
        self.actions = actions
        self.controlEpoch = controlEpoch
        self.controlOwner = controlOwner
        self.controlOwnerLabel = controlOwnerLabel
        self.canControl = canControl
        self.geometry = geometry
        self.lastFrameAt = lastFrameAt
        self.activeViewers = activeViewers
        self.generation = generation
        self.reasonCode = reasonCode
        self.message = message
    }
}

public struct LiveSurfaceListResponse: Codable, Sendable, Equatable {
    public let surfaces: [LiveSurfaceSummary]
    public let mobileSingleSurfaceEnforced: Bool

    public init(surfaces: [LiveSurfaceSummary], mobileSingleSurfaceEnforced: Bool = true) {
        self.surfaces = surfaces
        self.mobileSingleSurfaceEnforced = mobileSingleSurfaceEnforced
    }
}

public struct LiveSurfaceCreateRequest: Encodable, Sendable, Equatable {
    public let kind: LiveSurfaceKind
    public let targetId: String?
    public let viewerMode: LiveSurfaceViewerMode?
    public let maxFps: Int?
    public let url: String?

    public init(
        kind: LiveSurfaceKind,
        targetId: String? = nil,
        viewerMode: LiveSurfaceViewerMode? = .mobileSingle,
        maxFps: Int? = 15,
        url: String? = nil
    ) {
        self.kind = kind
        self.targetId = targetId
        self.viewerMode = viewerMode
        self.maxFps = maxFps
        self.url = url
    }
}

public struct LiveSurfaceTicketResponse: Codable, Sendable, Equatable {
    public let surfaceId: String
    public let ticket: String
    public let wsPath: String
    public let expiresAt: String
    public let ttlSecs: Int
    public let ticketScope: String
    public let canControl: Bool

    public var isValidScope: Bool {
        ticketScope == LiveSurfaceContract.ticketScope && !ticket.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    public init(
        surfaceId: String,
        ticket: String,
        wsPath: String,
        expiresAt: String,
        ttlSecs: Int,
        ticketScope: String,
        canControl: Bool
    ) {
        self.surfaceId = surfaceId
        self.ticket = ticket
        self.wsPath = wsPath
        self.expiresAt = expiresAt
        self.ttlSecs = ttlSecs
        self.ticketScope = ticketScope
        self.canControl = canControl
    }
}

public struct LiveSurfaceFrameHeader: Sendable, Equatable {
    public let version: UInt8
    public let codec: LiveSurfaceFrameCodec
    public let rotationDeg: UInt16
    public let generation: UInt64
    public let frameSeq: UInt64
    public let timestampMs: UInt64
    public let width: UInt16
    public let height: UInt16

    public init(
        version: UInt8,
        codec: LiveSurfaceFrameCodec,
        rotationDeg: UInt16,
        generation: UInt64,
        frameSeq: UInt64,
        timestampMs: UInt64,
        width: UInt16,
        height: UInt16
    ) {
        self.version = version
        self.codec = codec
        self.rotationDeg = rotationDeg
        self.generation = generation
        self.frameSeq = frameSeq
        self.timestampMs = timestampMs
        self.width = width
        self.height = height
    }
}

public struct LiveSurfaceFrame: Sendable, Equatable {
    public let header: LiveSurfaceFrameHeader
    public let payload: Data

    public init(header: LiveSurfaceFrameHeader, payload: Data) {
        self.header = header
        self.payload = payload
    }
}

public struct LiveSurfaceCapabilities: Sendable, Equatable, Hashable {
    public let surface: Bool
    public let android: Bool
    public let ios: Bool
    public let chrome: Bool
    public let remoteControl: Bool
    public let isReported: Bool
    public let unavailableReasons: [String: String]

    public init(
        surface: Bool = false,
        android: Bool = false,
        ios: Bool = false,
        chrome: Bool = false,
        remoteControl: Bool = false,
        isReported: Bool? = nil,
        unavailableReasons: [String: String] = [:]
    ) {
        self.surface = surface
        self.android = android
        self.ios = ios
        self.chrome = chrome
        self.remoteControl = remoteControl
        self.isReported = isReported ?? surface
        self.unavailableReasons = unavailableReasons
    }

    public func unavailableReason(kind: LiveSurfaceKind) -> String? {
        guard !supports(kind: kind) else { return nil }
        if let key = kind.capabilityKey, let reason = unavailableReasons[key] {
            return reason
        }
        return unavailableReasons[LiveSurfaceContract.capLiveSurface]
    }

    public func supports(kind: LiveSurfaceKind) -> Bool {
        guard surface else { return false }
        switch kind {
        case .android: return android
        case .ios: return ios
        case .chrome: return chrome
        case .unknown: return false
        }
    }

    public func allowsRemoteControl(kind: LiveSurfaceKind, scope: MobileScope?) -> Bool {
        guard scope == .standard, remoteControl else { return false }
        return supports(kind: kind)
    }

    public static func from(
        schema: Int?,
        items: [String: ServerCapabilityAvailability]?
    ) -> LiveSurfaceCapabilities {
        guard schema == PhaseBCapabilityContract.schemaVersion, let items else {
            return LiveSurfaceCapabilities()
        }
        func isOpen(_ key: String) -> Bool {
            items[key]?.isAvailable == true
        }
        let keys = [
            LiveSurfaceContract.capLiveSurface,
            LiveSurfaceContract.capLiveAndroid,
            LiveSurfaceContract.capLiveIOS,
            LiveSurfaceContract.capLiveChrome,
            LiveSurfaceContract.capLiveRemoteControl
        ]
        var reasons: [String: String] = [:]
        for key in keys {
            if case .unavailable(let reason?) = items[key] {
                reasons[key] = reason
            }
        }
        return LiveSurfaceCapabilities(
            surface: isOpen(LiveSurfaceContract.capLiveSurface),
            android: isOpen(LiveSurfaceContract.capLiveAndroid),
            ios: isOpen(LiveSurfaceContract.capLiveIOS),
            chrome: isOpen(LiveSurfaceContract.capLiveChrome),
            remoteControl: isOpen(LiveSurfaceContract.capLiveRemoteControl),
            isReported: items[LiveSurfaceContract.capLiveSurface] != nil,
            unavailableReasons: reasons
        )
    }
}

public struct LiveSurfaceFrameAckState: Sendable, Equatable {
    public private(set) var currentGeneration: UInt64 = 0
    public private(set) var inFlightSeq: UInt64?
    public private(set) var pendingSeq: UInt64?
    public private(set) var droppedTotal: UInt64 = 0

    public init() {}

    public mutating func receiveFrame(generation: UInt64, seq: UInt64) -> Bool {
        if generation > currentGeneration {
            currentGeneration = generation
            inFlightSeq = seq
            pendingSeq = nil
            return true
        }
        if generation < currentGeneration {
            return false
        }
        if inFlightSeq == nil {
            inFlightSeq = seq
            return true
        }
        if pendingSeq != nil {
            droppedTotal += 1
        }
        pendingSeq = seq
        return false
    }

    public mutating func receiveAck(generation: UInt64, seq: UInt64) -> UInt64? {
        guard generation == currentGeneration, inFlightSeq == seq else {
            return nil
        }
        if let next = pendingSeq {
            inFlightSeq = next
            pendingSeq = nil
            return next
        }
        inFlightSeq = nil
        return nil
    }
}

public enum LiveSurfaceInputValidationError: String, Error, Sendable, Equatable {
    case missingControlEpoch = "missing_control_epoch"
    case outOfBoundsCoordinate = "out_of_bounds_coordinate"
    case composingRejected = "composing_rejected"
    case textTooLarge = "text_too_large"
    case backUnsupported = "back_unsupported"
    case readOnlyForbidden = "forbidden"
}

public enum LiveSurfaceInputValidator {
    public static func validateTap(
        point: LiveSurfaceNormalizedPoint,
        controlEpoch: UInt64?,
        canControl: Bool
    ) -> LiveSurfaceInputValidationError? {
        guard canControl else { return .readOnlyForbidden }
        guard controlEpoch != nil else { return .missingControlEpoch }
        guard point.isValid else { return .outOfBoundsCoordinate }
        return nil
    }

    public static func validateSwipe(
        start: LiveSurfaceNormalizedPoint,
        end: LiveSurfaceNormalizedPoint,
        controlEpoch: UInt64?,
        canControl: Bool
    ) -> LiveSurfaceInputValidationError? {
        guard canControl else { return .readOnlyForbidden }
        guard controlEpoch != nil else { return .missingControlEpoch }
        guard start.isValid && end.isValid else { return .outOfBoundsCoordinate }
        return nil
    }

    public static func validateText(
        _ text: String,
        isComposing: Bool,
        actionComposing: Bool,
        controlEpoch: UInt64?,
        canControl: Bool
    ) -> LiveSurfaceInputValidationError? {
        guard canControl else { return .readOnlyForbidden }
        guard controlEpoch != nil else { return .missingControlEpoch }
        guard !isComposing && !actionComposing else { return .composingRejected }
        guard text.utf8.count <= LiveSurfaceContract.maxTextBytes else { return .textTooLarge }
        return nil
    }

    public static func validateKey(
        _ key: LiveSurfaceKey,
        kind: LiveSurfaceKind,
        controlEpoch: UInt64?,
        canControl: Bool
    ) -> LiveSurfaceInputValidationError? {
        guard canControl else { return .readOnlyForbidden }
        guard controlEpoch != nil else { return .missingControlEpoch }
        if key == .back && !kind.supportsBackButton {
            return .backUnsupported
        }
        return nil
    }
}

public enum LiveSurfaceServerEvent: Sendable, Equatable {
    case ready(
        surfaceId: String,
        kind: LiveSurfaceKind,
        state: LiveSurfaceState,
        generation: UInt64,
        controlEpoch: UInt64,
        controlOwner: LiveSurfaceControlOwnerKind,
        canControl: Bool,
        actions: LiveSurfaceActionCapabilities,
        geometry: LiveSurfaceGeometry?
    )
    case state(
        surfaceId: String,
        state: LiveSurfaceState,
        generation: UInt64,
        lastFrameAt: String?,
        pauseReason: LiveSurfacePauseReason?,
        reasonCode: String?,
        message: String?
    )
    case controlChanged(
        surfaceId: String,
        controlEpoch: UInt64,
        controlOwner: LiveSurfaceControlOwnerKind,
        controlOwnerLabel: String?,
        canControl: Bool,
        previousEpoch: UInt64?
    )
    case geometry(surfaceId: String, generation: UInt64, geometry: LiveSurfaceGeometry)
    case inputAck(inputId: String, controlEpoch: UInt64, accepted: Bool)
    case error(code: String, message: String, retryable: Bool, controlEpoch: UInt64?, inputId: String?)
    case ended(surfaceId: String, generation: UInt64, reasonCode: String?, message: String?)
    case unknown
}

public enum LiveSurfaceMirrorCopy {
    public static func formatLastFrameTime(_ raw: String?) -> String? {
        guard let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines),
              !trimmed.isEmpty else {
            return nil
        }
        let isoWithFractional = ISO8601DateFormatter()
        isoWithFractional.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        let isoPlain = ISO8601DateFormatter()
        isoPlain.formatOptions = [.withInternetDateTime]
        guard let date = isoWithFractional.date(from: trimmed) ?? isoPlain.date(from: trimmed) else {
            return trimmed.count == 8 && trimmed.filter({ $0 == ":" }).count == 2 ? trimmed : nil
        }
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.timeZone = .current
        formatter.dateFormat = "HH:mm:ss"
        return formatter.string(from: date)
    }

    public static func chipText(surfaces: [LiveSurfaceSummary], active: LiveSurfaceSummary?) -> String {
        let target = active ?? surfaces.first
        let name = target?.displayName ?? "실행 화면"
        if target?.state == .reconnecting {
            return "다시 연결하는 중 · \(name)"
        }
        if target?.state == .error || target?.state == .ended {
            return "실행 화면 끊김 · \(name)"
        }
        if surfaces.count > 1 {
            return "실행 화면 \(surfaces.count)개 열림"
        }
        return "실행 화면 열림 · \(name)"
    }

    public static func controlStatusTitle(
        surface: LiveSurfaceSummary,
        isReadonly: Bool,
        holdsLocalControlLease: Bool = false
    ) -> String {
        if surface.isSensitivePaused {
            return "인증 화면이 있어 일시 정지됐어요"
        }
        if surface.isDeviceLockedPaused {
            return "기기가 잠겨 있어요"
        }
        if surface.state == .starting {
            return surface.kind == .android ? "기기를 켜는 중" : "화면을 여는 중"
        }
        if surface.state == .reconnecting {
            return "다시 연결하는 중"
        }
        if surface.state == .error || surface.state == .ended {
            switch surface.reasonCode?.lowercased() {
            case LiveSurfaceContract.errorBootTimeout:
                return "부팅 시간이 초과됐어요"
            case LiveSurfaceContract.errorBootFailed:
                return "에뮬레이터를 켜지 못했어요"
            default:
                return "연결이 끊겼어요"
            }
        }
        if surface.state == .paused {
            return "화면을 잠시 멈췄어요"
        }
        if isReadonly || !surface.canControl {
            return "보기만 할 수 있어요"
        }
        switch surface.controlOwner {
        case .user:
            return holdsLocalControlLease ? "내가 다루는 중" : "다른 기기에서 다루는 중"
        case .agent:
            let owner = surface.controlOwnerLabel?.trimmingCharacters(in: .whitespacesAndNewlines)
            return "\(owner?.isEmpty == false ? owner! : "에이전트")가 다루는 중"
        case .none, .unknown:
            return "넘겨받으면 직접 다룰 수 있어요"
        }
    }

    public static func controlStatusDetail(
        surface: LiveSurfaceSummary,
        isReadonly: Bool,
        isMissingControlTool: Bool = false
    ) -> String? {
        if surface.isSensitivePaused {
            return "비밀번호·인증 화면은 원격으로 보이지 않아요."
        }
        if surface.isDeviceLockedPaused {
            return "기기의 잠금을 해제하면 다시 보거나 다룰 수 있어요."
        }
        if surface.state == .starting {
            return surface.kind == .android ? "켜지면 자동으로 화면이 보여요." : nil
        }
        if surface.state == .paused {
            return "다시 이어지면 바로 보여요."
        }
        if surface.state == .error, let reasonCode = surface.reasonCode {
            if let mapped = LiveSurfaceOpenCopy.reasonMessage(code: reasonCode) {
                return mapped
            }
        }
        if isMissingControlTool {
            return "이 컴퓨터에는 화면을 다루는 도구가 없어요"
        }
        if isReadonly || !surface.canControl {
            return "조작은 허용한 컴퓨터에서 해요"
        }
        if surface.state == .reconnecting || surface.state == .error || surface.state == .ended {
            if let last = formatLastFrameTime(surface.lastFrameAt) {
                return "마지막 화면: \(last)"
            }
            return "연결 상태를 확인하고 다시 연결하세요."
        }
        return nil
    }
}

public protocol LiveSurfaceClientProtocol: Sendable {
    func fetchCapabilities() async throws -> LiveSurfaceCapabilities
    func listSurfaces(sessionId: String) async throws -> LiveSurfaceListResponse
    func createSurface(sessionId: String, request: LiveSurfaceCreateRequest) async throws -> LiveSurfaceSummary
    func fetchSurface(surfaceId: String) async throws -> LiveSurfaceSummary
    func deleteSurface(surfaceId: String) async throws
    func issueTicket(surfaceId: String) async throws -> LiveSurfaceTicketResponse
    func listDevices() async throws -> [LiveSurfaceDevice]
    func webSocketURL(surfaceId: String, ticket: String) async -> URL?
    func makeWebSocket(url: URL) -> any LiveSurfaceWebSocketTask
}

public protocol LiveSurfaceDevicePowerClientProtocol: Sendable {
    func shutdownDevice(platform: LiveSurfaceKind, deviceId: String) async throws
}

public protocol LiveSurfaceWebSocketTask: Sendable {
    func resume()
    func send(_ message: URLSessionWebSocketTask.Message) async throws
    func receive() async throws -> URLSessionWebSocketTask.Message
    func cancel(with closeCode: URLSessionWebSocketTask.CloseCode, reason: Data?)
}
