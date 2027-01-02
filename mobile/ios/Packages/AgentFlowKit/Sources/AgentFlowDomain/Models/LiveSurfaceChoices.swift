import Foundation

public struct LiveSurfaceDevice: Decodable, Sendable, Equatable, Hashable {
    public let platform: LiveSurfaceKind
    public let deviceId: String
    public let name: String
    public let state: String
    public let canBoot: Bool?
    public let bootBlockedReason: String?

    public init(
        platform: LiveSurfaceKind,
        deviceId: String,
        name: String,
        state: String,
        canBoot: Bool? = nil,
        bootBlockedReason: String? = nil
    ) {
        self.platform = platform
        self.deviceId = deviceId
        self.name = name
        self.state = state
        self.canBoot = canBoot
        self.bootBlockedReason = bootBlockedReason
    }

    public var isRunning: Bool {
        ["device", "booted", "ready"].contains(state.lowercased())
    }

    public var isAvdTarget: Bool {
        platform == .android && Self.isAndroidAvdId(deviceId)
    }

    public var isVirtual: Bool {
        Self.isVirtual(kind: platform, deviceId: deviceId)
    }

    public static func androidAvdName(_ raw: String?) -> String? {
        guard let raw, raw.hasPrefix("avd:") else { return nil }
        let name = String(raw.dropFirst(4))
        guard !name.isEmpty, name.utf8.count <= 128,
              let first = name.utf8.first,
              (first >= 0x30 && first <= 0x39) || (first >= 0x41 && first <= 0x5A) || (first >= 0x61 && first <= 0x7A) else {
            return nil
        }
        let valid = name.utf8.allSatisfy { byte in
            (byte >= 0x30 && byte <= 0x39)
                || (byte >= 0x41 && byte <= 0x5A)
                || (byte >= 0x61 && byte <= 0x7A)
                || byte == 0x2D || byte == 0x5F || byte == 0x2E
        }
        return valid ? name : nil
    }

    public static func isAndroidAvdId(_ raw: String?) -> Bool {
        androidAvdName(raw) != nil
    }

    public static func isValidIosSimulatorUdid(_ raw: String?) -> Bool {
        guard let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines), !trimmed.isEmpty else {
            return false
        }
        return UUID(uuidString: trimmed) != nil
    }

    public static func canShutdown(kind: LiveSurfaceKind, deviceId: String?) -> Bool {
        guard let deviceId = deviceId?.trimmingCharacters(in: .whitespacesAndNewlines), !deviceId.isEmpty else {
            return false
        }
        switch kind {
        case .android:
            return deviceId.hasPrefix("emulator-") && !deviceId.contains("/") && !deviceId.contains("..")
        case .ios:
            return isValidIosSimulatorUdid(deviceId)
        case .chrome, .unknown:
            return false
        }
    }

    public static func isVirtual(kind: LiveSurfaceKind, deviceId: String?) -> Bool {
        guard kind == .android else { return true }
        guard let deviceId else { return false }
        return deviceId.hasPrefix("emulator-") || isAndroidAvdId(deviceId)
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

    public func runningDevice(forAvdName avdName: String) -> LiveSurfaceDevice? {
        let matches = devices.filter {
            $0.platform == .android
                && $0.isRunning
                && $0.deviceId.hasPrefix("emulator-")
                && $0.name == avdName
        }
        return matches.count == 1 ? matches[0] : nil
    }

    public func uniqueBootedIosSimulatorUdid() -> String? {
        let booted = devices.filter {
            $0.platform == .ios
                && $0.isRunning
                && LiveSurfaceDevice.isValidIosSimulatorUdid($0.deviceId)
        }
        return booted.count == 1 ? booted[0].deviceId : nil
    }

    public func hasBootedIosSimulator(udid: String) -> Bool {
        devices.contains {
            $0.platform == .ios
                && $0.isRunning
                && $0.deviceId.caseInsensitiveCompare(udid) == .orderedSame
        }
    }

    public func device(for surface: LiveSurfaceSummary) -> LiveSurfaceDevice? {
        if surface.kind == .android, let avdName = LiveSurfaceDevice.androidAvdName(surface.displayName) {
            if let running = runningDevice(forAvdName: avdName) {
                return running
            }
        }
        return devices.first {
            $0.platform == surface.kind
                && $0.deviceId.caseInsensitiveCompare(surface.displayName) == .orderedSame
        }
    }

    public func runningSerial(for surface: LiveSurfaceSummary) -> String? {
        switch surface.kind {
        case .android:
            if surface.displayName.hasPrefix("emulator-") {
                return surface.displayName
            }
            if let device = device(for: surface), device.isRunning, device.deviceId.hasPrefix("emulator-") {
                return device.deviceId
            }
            return nil
        case .ios:
            if UUID(uuidString: surface.displayName) != nil {
                return surface.displayName
            }
            if let device = device(for: surface), device.isRunning, UUID(uuidString: device.deviceId) != nil {
                return device.deviceId
            }
            return nil
        case .chrome, .unknown:
            return nil
        }
    }

    public func name(of surface: LiveSurfaceSummary) -> String {
        if let device = device(for: surface) { return device.name }
        if surface.kind == .android, let avdName = LiveSurfaceDevice.androidAvdName(surface.displayName) {
            return avdName
        }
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
    public let requiresBoot: Bool

    public init(
        kind: LiveSurfaceKind,
        surfaceId: String? = nil,
        targetId: String? = nil,
        name: String,
        availability: Availability,
        requiresBoot: Bool = false
    ) {
        self.kind = kind
        self.surfaceId = surfaceId
        self.targetId = targetId
        self.name = name
        self.availability = availability
        self.requiresBoot = requiresBoot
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
        if surface.displayName.caseInsensitiveCompare(targetId) == .orderedSame {
            return true
        }
        if kind == .android,
           let targetAvd = LiveSurfaceDevice.androidAvdName(targetId),
           let surfaceAvd = LiveSurfaceDevice.androidAvdName(surface.displayName),
           targetAvd == surfaceAvd {
            return true
        }
        return false
    }

    public func matches(_ surface: LiveSurfaceSummary, in devices: LiveSurfaceDeviceList) -> Bool {
        if matches(surface) {
            return true
        }
        guard kind == .android,
              !surface.state.isTerminal,
              surface.kind == .android,
              let targetId,
              !targetId.hasPrefix("avd:"),
              let surfaceAvd = LiveSurfaceDevice.androidAvdName(surface.displayName),
              let unique = devices.runningDevice(forAvdName: surfaceAvd) else {
            return false
        }
        return unique.deviceId.caseInsensitiveCompare(targetId) == .orderedSame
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
                $0.kind == kind
                    && !$0.state.isTerminal
                    && devices.device(for: $0)?.isVirtual != false
                    && (kind != .android || !$0.displayName.hasPrefix("avd:") || LiveSurfaceDevice.isAndroidAvdId($0.displayName))
            }
            let opened = watchable.map { surface in
                let fallbackTarget: String? = switch kind {
                case .android:
                    surface.displayName
                case .ios:
                    LiveSurfaceDevice.isValidIosSimulatorUdid(surface.displayName) ? surface.displayName : nil
                case .chrome, .unknown:
                    nil
                }
                return LiveSurfaceChoice(
                    kind: kind,
                    surfaceId: surface.surfaceId,
                    targetId: devices.device(for: surface)?.deviceId ?? fallbackTarget,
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
            let running = devices.devices
                .filter { $0.platform == kind && $0.isRunning && $0.isVirtual }
                .filter { device in
                    !opened.contains { openChoice in
                        if openChoice.targetId?.caseInsensitiveCompare(device.deviceId) == .orderedSame {
                            return true
                        }
                        if kind == .android,
                           let openSurface = watchable.first(where: { $0.surfaceId == openChoice.surfaceId }),
                           let avdName = LiveSurfaceDevice.androidAvdName(openSurface.displayName),
                           let unique = devices.runningDevice(forAvdName: avdName) {
                            return unique.deviceId.caseInsensitiveCompare(device.deviceId) == .orderedSame
                        }
                        return false
                    }
                }
                .map {
                    LiveSurfaceChoice(kind: kind, targetId: $0.deviceId, name: $0.name, availability: .closed)
                }
            let bootableAvds = kind == .android
                ? devices.devices
                    .filter { $0.platform == .android && !$0.isRunning && $0.isAvdTarget }
                    .filter { device in
                        let avdName = LiveSurfaceDevice.androidAvdName(device.deviceId) ?? device.name
                        let alreadyOpen = opened.contains { openChoice in
                            if openChoice.targetId?.caseInsensitiveCompare(device.deviceId) == .orderedSame {
                                return true
                            }
                            if let openSurface = watchable.first(where: { $0.surfaceId == openChoice.surfaceId }),
                               let openAvd = LiveSurfaceDevice.androidAvdName(openSurface.displayName) {
                                return openAvd == avdName
                            }
                            return false
                        }
                        let alreadyRunning = running.contains { $0.name == avdName }
                        return !alreadyOpen && !alreadyRunning
                    }
                    .map { device -> LiveSurfaceChoice in
                        if device.canBoot == false {
                            return LiveSurfaceChoice(
                                kind: .android,
                                targetId: device.deviceId,
                                name: device.name,
                                availability: .unavailable(
                                    reason: LiveSurfaceOpenCopy.bootBlockedReason(device.bootBlockedReason)
                                )
                            )
                        }
                        return LiveSurfaceChoice(
                            kind: .android,
                            targetId: device.deviceId,
                            name: device.name,
                            availability: .closed,
                            requiresBoot: true
                        )
                    }
                : []
            let known = opened + running + bootableAvds
            guard known.isEmpty else { return known }
            switch devices {
            case .loading:
                return unavailable(LiveSurfaceOpenCopy.checkingDevices)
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
    public static let bootTimeout = "Android 에뮬레이터 부팅 시간이 초과됐어요. 다시 시도해 주세요."
    public static let bootFailed = "Android 에뮬레이터를 켜지 못했어요. 다시 시도해 주세요."
    public static let deviceBooting = "Android 에뮬레이터를 켜는 중이에요. 잠시 후 다시 눌러 주세요."
    public static let deviceNotFound = "Android 가상 기기를 찾지 못했어요. 목록을 새로 고쳐 주세요."
    public static let powerOffFailed = "기기 전원을 끄지 못했어요."
    public static let powerOffSucceeded = "기기의 전원을 껐어요."
    public static let powerOffForbidden = "이 연결에서는 기기 전원을 끌 수 없어요."
    public static let scopedBootForbidden = "이 연결에서는 꺼진 기기를 켤 수 없어요. 이미 켜진 기기만 연결할 수 있어요."
    public static let explicitIosRequired = "이 연결에서는 기기를 직접 지정해야 열 수 있어요. 목록을 새로 고친 뒤 다시 선택해 주세요."
    public static let genericBootBlocked = "이 기기는 지금 켤 수 없어요."
    public static let ambiguousDevice = "이름이 같은 Android 에뮬레이터가 여러 대예요. 목록을 새로 고쳐 기기를 직접 골라 주세요."
    public static let deviceIdentityUnknown = "실행 중인 Android 에뮬레이터를 확인하지 못했어요. 목록을 새로 고쳐 주세요."
    public static let deviceShuttingDown = "Android 에뮬레이터의 전원을 끄는 중이에요. 잠시 후 다시 시도해 주세요."

    public static func bootBlockedReason(_ raw: String?) -> String {
        guard let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines), !trimmed.isEmpty else {
            return genericBootBlocked
        }
        if trimmed.localizedCaseInsensitiveContains("project-scoped mobile sessions cannot boot") {
            return scopedBootForbidden
        }
        let hasHangul = trimmed.unicodeScalars.contains { scalar in
            (0xAC00...0xD7AF).contains(scalar.value)
        }
        return hasHangul ? trimmed : genericBootBlocked
    }

    public static func noRunningDevice(_ kind: LiveSurfaceKind) -> String {
        "켜진 \(kind.labelKo)가 없어요. 컴퓨터에서 먼저 켜 주세요."
    }

    public static func reasonMessage(code: String?) -> String? {
        guard let code = code?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(), !code.isEmpty else {
            return nil
        }
        switch code {
        case LiveSurfaceContract.errorInUse:
            return "다른 대화에서 이 기기를 쓰고 있어요. 그 대화에서 닫으면 열 수 있어요."
        case LiveSurfaceContract.errorDeviceNotFound:
            return deviceNotFound
        case LiveSurfaceContract.errorBootTimeout:
            return bootTimeout
        case LiveSurfaceContract.errorBootFailed:
            return bootFailed
        case LiveSurfaceContract.errorDeviceBooting:
            return deviceBooting
        case LiveSurfaceContract.errorInvalidTargetId:
            return "선택한 기기를 확인할 수 없어요. 목록을 새로 고쳐 주세요."
        case LiveSurfaceContract.errorAmbiguousDevice:
            return ambiguousDevice
        case LiveSurfaceContract.errorDeviceIdentityUnknown:
            return deviceIdentityUnknown
        case LiveSurfaceContract.errorDeviceShuttingDown:
            return deviceShuttingDown
        default:
            return nil
        }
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
            case LiveSurfaceContract.errorDeviceNotFound:
                return deviceNotFound
            case LiveSurfaceContract.errorBootTimeout:
                return bootTimeout
            case LiveSurfaceContract.errorBootFailed:
                return bootFailed
            case LiveSurfaceContract.errorDeviceBooting:
                return deviceBooting
            case "live_surface_limit_exceeded":
                return "열어 둔 화면이 너무 많아요. 하나를 닫고 다시 열어 주세요."
            case "session_archived", "project_archived":
                return "보관한 대화에서는 화면을 열 수 없어요."
            case LiveSurfaceContract.errorSessionNotFound:
                return "대화를 찾지 못해서 화면을 열 수 없어요."
            case LiveSurfaceContract.errorForbidden, LiveSurfaceContract.errorMobileReadonly:
                return readonlyClosed
            case LiveSurfaceContract.errorInvalidTargetId:
                return reasonMessage(code: code) ?? openFailed
            case LiveSurfaceContract.errorAmbiguousDevice:
                return ambiguousDevice
            case LiveSurfaceContract.errorDeviceIdentityUnknown:
                return deviceIdentityUnknown
            case LiveSurfaceContract.errorDeviceShuttingDown:
                return deviceShuttingDown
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
