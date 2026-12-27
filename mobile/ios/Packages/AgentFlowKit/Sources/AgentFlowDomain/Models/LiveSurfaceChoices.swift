import Foundation

public struct LiveSurfaceDevice: Decodable, Sendable, Equatable, Hashable {
    public let platform: LiveSurfaceKind
    public let deviceId: String
    public let name: String
    public let state: String

    public init(platform: LiveSurfaceKind, deviceId: String, name: String, state: String) {
        self.platform = platform
        self.deviceId = deviceId
        self.name = name
        self.state = state
    }

    public var isRunning: Bool {
        ["device", "booted", "ready"].contains(state.lowercased())
    }

    public var isVirtual: Bool {
        Self.isVirtual(kind: platform, deviceId: deviceId)
    }

    public static func isVirtual(kind: LiveSurfaceKind, deviceId: String?) -> Bool {
        kind != .android || deviceId?.hasPrefix("emulator-") == true
    }
}

public enum LiveSurfaceDeviceList: Sendable, Equatable {
    case loading
    case failed
    case loaded([LiveSurfaceDevice])

    public var devices: [LiveSurfaceDevice] {
        if case .loaded(let devices) = self { return devices }
        return []
    }

    public func device(for surface: LiveSurfaceSummary) -> LiveSurfaceDevice? {
        devices.first {
            $0.platform == surface.kind
                && $0.deviceId.caseInsensitiveCompare(surface.displayName) == .orderedSame
        }
    }

    public func name(of surface: LiveSurfaceSummary) -> String {
        if let device = device(for: surface) { return device.name }
        if surface.kind == .ios, UUID(uuidString: surface.displayName) != nil { return surface.kind.labelKo }
        return surface.displayName
    }
}

public struct LiveSurfaceChoice: Identifiable, Sendable, Equatable {
    public enum Availability: Sendable, Equatable {
        case open
        case closed
        case unavailable(reason: String)
    }

    public let kind: LiveSurfaceKind
    public let surfaceId: String?
    public let targetId: String?
    public let name: String
    public let availability: Availability

    public init(
        kind: LiveSurfaceKind,
        surfaceId: String? = nil,
        targetId: String? = nil,
        name: String,
        availability: Availability
    ) {
        self.kind = kind
        self.surfaceId = surfaceId
        self.targetId = targetId
        self.name = name
        self.availability = availability
    }

    public var id: String {
        [kind.rawValue, targetId ?? surfaceId].compactMap(\.self).joined(separator: "-")
    }

    public var isOpen: Bool { availability == .open }

    public var unavailableReason: String? {
        if case .unavailable(let reason) = availability { return reason }
        return nil
    }

    public func matches(_ surface: LiveSurfaceSummary) -> Bool {
        guard surface.kind == kind, !surface.state.isTerminal else { return false }
        if surface.surfaceId == surfaceId { return true }
        guard kind != .chrome else { return true }
        guard let targetId else { return false }
        return surface.displayName.caseInsensitiveCompare(targetId) == .orderedSame
    }

    public static func all(
        surfaces: [LiveSurfaceSummary],
        devices: LiveSurfaceDeviceList,
        capabilities: LiveSurfaceCapabilities,
        isReadonly: Bool
    ) -> [LiveSurfaceChoice] {
        LiveSurfaceKind.phoneOrder.flatMap { kind -> [LiveSurfaceChoice] in
            func unavailable(_ reason: String) -> [LiveSurfaceChoice] {
                [LiveSurfaceChoice(kind: kind, name: kind.labelKo, availability: .unavailable(reason: reason))]
            }
            guard capabilities.supports(kind: kind) else {
                return unavailable(LiveSurfaceOpenCopy.unavailable(
                    kind: kind, reason: capabilities.unavailableReason(kind: kind)
                ))
            }
            let watchable = surfaces.filter {
                $0.kind == kind && !$0.state.isTerminal && devices.device(for: $0)?.isVirtual != false
            }
            let opened = watchable.map { surface in
                LiveSurfaceChoice(
                    kind: kind,
                    surfaceId: surface.surfaceId,
                    targetId: devices.device(for: surface)?.deviceId
                        ?? (kind == .android ? surface.displayName : nil),
                    name: devices.name(of: surface),
                    availability: .open
                )
            }
            if isReadonly {
                return opened.isEmpty ? unavailable(LiveSurfaceOpenCopy.readonlyClosed) : opened
            }
            if kind == .chrome {
                return opened.isEmpty
                    ? [LiveSurfaceChoice(kind: kind, name: kind.labelKo, availability: .closed)]
                    : opened
            }
            let closed = devices.devices
                .filter { $0.platform == kind && $0.isRunning && $0.isVirtual }
                .filter { device in !opened.contains { $0.targetId == device.deviceId } }
                .map {
                    LiveSurfaceChoice(kind: kind, targetId: $0.deviceId, name: $0.name, availability: .closed)
                }
            let known = opened + closed
            guard known.isEmpty else { return known }
            switch devices {
            case .loading:
                return unavailable(LiveSurfaceOpenCopy.checkingDevices)
            case .failed where kind == .ios:
                return [LiveSurfaceChoice(kind: kind, name: kind.labelKo, availability: .closed)]
            case .failed:
                return unavailable(LiveSurfaceOpenCopy.devicesFailed)
            case .loaded:
                return unavailable(LiveSurfaceOpenCopy.noRunningDevice(kind))
            }
        }
    }
}

public enum LiveSurfaceOpenCopy {
    public static let readonlyClosed = "이 휴대폰은 열린 화면만 볼 수 있어요."
    public static let checkingDevices = "켜진 기기를 확인하고 있어요."
    public static let devicesFailed = "켜진 기기를 확인하지 못했어요. 새로 고친 뒤 다시 눌러 주세요."
    public static let openFailed = "화면을 열지 못했어요. 다시 눌러 주세요."
    public static let replaced = "다른 실행 화면을 열어서 이 화면은 닫았어요."

    public static func noRunningDevice(_ kind: LiveSurfaceKind) -> String {
        "켜진 \(kind.labelKo)가 없어요. 컴퓨터에서 먼저 켜 주세요."
    }

    public static func unavailable(kind: LiveSurfaceKind, reason: String?) -> String {
        switch (reason, kind) {
        case ("missing_dependency", .android):
            return "컴퓨터에 Android 개발 도구가 없어요. 설치하면 열 수 있어요."
        case ("missing_dependency", .ios):
            return "컴퓨터에 Xcode가 없어요. 설치하면 열 수 있어요."
        case ("missing_dependency", .chrome):
            return "컴퓨터에 Chrome이 없어요. 설치하면 열 수 있어요."
        case ("unsupported_platform", .ios):
            return "Mac에 연결했을 때만 열 수 있어요."
        case ("disabled", _):
            return "컴퓨터에서 이 기능을 꺼 두었어요."
        default:
            return "이 컴퓨터에서는 열 수 없어요."
        }
    }

    public static func failure(
        kind: LiveSurfaceKind,
        error: Error,
        capabilities: LiveSurfaceCapabilities
    ) -> String {
        guard let domain = error as? DomainError else {
            return openFailed
        }
        switch domain {
        case .serverRefused(let code, _):
            switch code.lowercased() {
            case LiveSurfaceContract.errorInUse:
                return "다른 대화에서 이 기기를 쓰고 있어요. 그 대화에서 닫으면 열 수 있어요."
            case LiveSurfaceContract.errorCapabilityUnavailable:
                return unavailable(kind: kind, reason: capabilities.unavailableReason(kind: kind))
            case "live_surface_limit_exceeded":
                return "열어 둔 화면이 너무 많아요. 하나를 닫고 다시 열어 주세요."
            case "session_archived", "project_archived":
                return "보관한 대화에서는 화면을 열 수 없어요."
            case LiveSurfaceContract.errorSessionNotFound:
                return "대화를 찾지 못해서 화면을 열 수 없어요."
            case LiveSurfaceContract.errorForbidden, LiveSurfaceContract.errorMobileReadonly:
                return readonlyClosed
            case LiveSurfaceContract.errorInvalidInput where kind != .chrome:
                return noRunningDevice(kind)
            default:
                return openFailed
            }
        default:
            return domain.userFacingMessageKo
        }
    }
}
