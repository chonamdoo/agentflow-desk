import AppKit
import ApplicationServices
import CoreGraphics
import Foundation

public struct AppHandle: Sendable, Equatable {
    public let bundleId: String
    public let processIdentifier: pid_t

    public init(bundleId: String, processIdentifier: pid_t) {
        self.bundleId = bundleId
        self.processIdentifier = processIdentifier
    }
}

public struct WindowBoundsEntry: Sendable, Equatable {
    public let windowId: CGWindowID
    public let ownerPid: pid_t
    public let bounds: CGRect
    public let title: String

    public init(
        windowId: CGWindowID,
        ownerPid: pid_t,
        bounds: CGRect,
        title: String = ""
    ) {
        self.windowId = windowId
        self.ownerPid = ownerPid
        self.bounds = bounds
        self.title = title
    }
}

public struct AXWindowDescriptor: Sendable, Equatable {
    public let frame: CGRect?
    public let title: String

    public init(frame: CGRect?, title: String) {
        self.frame = frame
        self.title = title
    }
}

public final class AccessibilityDriver: @unchecked Sendable {
    private static let defaultMaxDepth = 6
    private static let maxDepthLimit = 12
    private static let maxNodesPerSnapshot = 400
    private static let maxValueLength = 4096
    public static let activationTimeout: TimeInterval = 0.5
    public static let activationPollInterval: TimeInterval = 0.025

    private let lock = NSLock()
    private var elementRefsByBundleId: [String: [String: AXUIElement]] = [:]
    private var pinnedWindowIdByBundleId: [String: CGWindowID] = [:]
    private let isTrustedProvider: @Sendable () -> Bool
    private let isSessionLockedProvider: @Sendable () -> Bool
    private let runningAppProvider: (@Sendable (String) -> AppHandle?)?
    private let activateAppProvider: (@Sendable (pid_t) -> Bool)?
    private let frontmostPidProvider: @Sendable () -> pid_t?
    private let hitTestPidProvider: (@Sendable (CGPoint) -> pid_t?)?
    private let windowBoundsProvider: (@Sendable (pid_t) -> [CGRect])?
    private let focusedWindowCenterProvider: (@Sendable (String) -> CGPoint?)?
    private let elementCenterProvider: (@Sendable (AXUIElement) -> CGPoint?)?
    private let pressElementProvider: (@Sendable (AXUIElement) -> Bool)?
    private let frontmostWindowProvider: (@Sendable () -> CGWindowID?)?
    private let bundleIdForPidProvider: (@Sendable (pid_t) -> String?)?
    private let windowEntriesProvider: (@Sendable () -> [WindowBoundsEntry])?
    private let hitWindowIdProvider: (@Sendable (CGPoint) -> CGWindowID?)?
    private let elementWindowIdProvider: (@Sendable (AXUIElement) -> CGWindowID?)?
    private let setElementValueProvider: (@Sendable (AXUIElement, String) throws -> Void)?
    private let signingProvider: @Sendable () -> HelperSigning
    private let configuredActivationTimeout: TimeInterval
    private let configuredActivationPollInterval: TimeInterval

    public init(
        isTrustedProvider: @escaping @Sendable () -> Bool = { AXIsProcessTrusted() },
        isSessionLockedProvider: @escaping @Sendable () -> Bool = { SessionLockProbe.isSessionLocked() },
        runningAppProvider: (@Sendable (String) -> AppHandle?)? = nil,
        activateAppProvider: (@Sendable (pid_t) -> Bool)? = nil,
        frontmostPidProvider: @escaping @Sendable () -> pid_t? = {
            NSWorkspace.shared.frontmostApplication?.processIdentifier
        },
        hitTestPidProvider: (@Sendable (CGPoint) -> pid_t?)? = nil,
        windowBoundsProvider: (@Sendable (pid_t) -> [CGRect])? = nil,
        focusedWindowCenterProvider: (@Sendable (String) -> CGPoint?)? = nil,
        elementCenterProvider: (@Sendable (AXUIElement) -> CGPoint?)? = nil,
        pressElementProvider: (@Sendable (AXUIElement) -> Bool)? = nil,
        activationTimeout: TimeInterval = AccessibilityDriver.activationTimeout,
        activationPollInterval: TimeInterval = AccessibilityDriver.activationPollInterval,
        frontmostWindowProvider: (@Sendable () -> CGWindowID?)? = nil,
        bundleIdForPidProvider: (@Sendable (pid_t) -> String?)? = nil,
        windowEntriesProvider: (@Sendable () -> [WindowBoundsEntry])? = nil,
        hitWindowIdProvider: (@Sendable (CGPoint) -> CGWindowID?)? = nil,
        elementWindowIdProvider: (@Sendable (AXUIElement) -> CGWindowID?)? = nil,
        setElementValueProvider: (@Sendable (AXUIElement, String) throws -> Void)? = nil,
        signingProvider: @escaping @Sendable () -> HelperSigning = { CodeSigningInspector.currentProcessSigning() }
    ) {
        self.isTrustedProvider = isTrustedProvider
        self.isSessionLockedProvider = isSessionLockedProvider
        self.runningAppProvider = runningAppProvider
        self.activateAppProvider = activateAppProvider
        self.frontmostPidProvider = frontmostPidProvider
        self.hitTestPidProvider = hitTestPidProvider
        self.windowBoundsProvider = windowBoundsProvider
        self.focusedWindowCenterProvider = focusedWindowCenterProvider
        self.elementCenterProvider = elementCenterProvider
        self.pressElementProvider = pressElementProvider
        self.frontmostWindowProvider = frontmostWindowProvider
        self.bundleIdForPidProvider = bundleIdForPidProvider
        self.windowEntriesProvider = windowEntriesProvider
        self.hitWindowIdProvider = hitWindowIdProvider
        self.elementWindowIdProvider = elementWindowIdProvider
        self.setElementValueProvider = setElementValueProvider
        self.signingProvider = signingProvider
        self.configuredActivationTimeout = activationTimeout
        self.configuredActivationPollInterval = activationPollInterval
    }

    public func isAccessibilityTrusted() -> Bool {
        isTrustedProvider()
    }

    public func isSessionLocked() -> Bool {
        isSessionLockedProvider()
    }

    public func ensureSessionUnlocked() throws {
        if isSessionLocked() {
            throw HelperError(
                code: .screenLocked,
                message: "macOS user session is locked"
            )
        }
    }

    public func permissionsStatus() -> PermissionsStatusResult {
        PermissionsStatusResult(
            accessibility: isAccessibilityTrusted(),
            screenRecording: WindowCapture.hasScreenRecordingPermission(),
            sessionLocked: isSessionLocked(),
            platform: HelperConstants.platform,
            signing: signingProvider()
        )
    }

    public func openPermissions(pane: PermissionPane) -> Bool {
        guard let url = URL(string: pane.systemSettingsURLString) else {
            return false
        }
        return NSWorkspace.shared.open(url)
    }

    public func listApps() -> [RunningAppInfo] {
        NSWorkspace.shared.runningApplications
            .filter { $0.activationPolicy == .regular }
            .compactMap { app -> RunningAppInfo? in
                guard let bundleId = app.bundleIdentifier, !bundleId.isEmpty else {
                    return nil
                }
                let name = app.localizedName ?? bundleId
                return RunningAppInfo(
                    bundleId: bundleId,
                    name: name,
                    pid: Int(app.processIdentifier),
                    active: app.isActive,
                    blocked: SafetyGuards.isBlockedApp(bundleId: bundleId)
                )
            }
            .sorted { lhs, rhs in
                if lhs.active != rhs.active {
                    return lhs.active && !rhs.active
                }
                return lhs.name.localizedCaseInsensitiveCompare(rhs.name) == .orderedAscending
            }
    }

    public func listWindows(bundleId filterBundleId: String?) throws -> [WindowInfo] {
        if let filterBundleId, !filterBundleId.isEmpty {
            try SafetyGuards.ensureAppAllowed(bundleId: filterBundleId)
        }
        try ensureSessionUnlocked()

        guard let rawList = CGWindowListCopyWindowInfo(
            [.optionOnScreenOnly, .excludeDesktopElements],
            kCGNullWindowID
        ) as? [[String: Any]] else {
            return []
        }

        let normalizedFilter = filterBundleId?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        var focusedAssignedForActiveApp = false
        var windows: [WindowInfo] = []

        for entry in rawList {
            let layer = (entry[kCGWindowLayer as String] as? NSNumber)?.intValue ?? 0
            guard layer == 0 else {
                continue
            }
            guard let pidValue = (entry[kCGWindowOwnerPID as String] as? NSNumber)?.int32Value,
                  let windowNumber = (entry[kCGWindowNumber as String] as? NSNumber)?.uint32Value else {
                continue
            }
            let app = NSRunningApplication(processIdentifier: pidValue)
            let bundleId = app?.bundleIdentifier ?? ""
            if !bundleId.isEmpty && SafetyGuards.isBlockedApp(bundleId: bundleId) {
                continue
            }
            if let normalizedFilter, !normalizedFilter.isEmpty {
                guard bundleId.lowercased() == normalizedFilter else {
                    continue
                }
            }
            guard let boundsDict = entry[kCGWindowBounds as String] as? NSDictionary,
                  let bounds = CGRect(dictionaryRepresentation: boundsDict),
                  bounds.width > 1,
                  bounds.height > 1 else {
                continue
            }

            let appName = app?.localizedName
                ?? (entry[kCGWindowOwnerName as String] as? String)
                ?? bundleId
            let title = (entry[kCGWindowName as String] as? String) ?? ""
            let isActiveApp = app?.isActive ?? false
            let isFocused = isActiveApp && !focusedAssignedForActiveApp
            if isFocused {
                focusedAssignedForActiveApp = true
            }

            windows.append(
                WindowInfo(
                    windowId: windowNumber,
                    bundleId: bundleId,
                    appName: appName,
                    title: title,
                    x: Double(bounds.origin.x),
                    y: Double(bounds.origin.y),
                    width: Double(bounds.size.width),
                    height: Double(bounds.size.height),
                    focused: isFocused
                )
            )
        }
        return windows
    }

    public func runningApplication(bundleId: String) -> NSRunningApplication? {
        let normalized = bundleId.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return NSWorkspace.shared.runningApplications.first {
            $0.bundleIdentifier?.lowercased() == normalized
        }
    }

    public func frontmostBundleId() -> String? {
        if let activePid = currentFrontmostPid(), let resolved = resolveBundleId(for: activePid) {
            return resolved
        }
        return NSWorkspace.shared.frontmostApplication?.bundleIdentifier
    }

    public func currentFrontmostPid() -> pid_t? {
        frontmostPidProvider()
    }

    public func resolveBundleId(for pid: pid_t) -> String? {
        if let bundleIdForPidProvider {
            return bundleIdForPidProvider(pid)
        }
        return NSRunningApplication(processIdentifier: pid)?.bundleIdentifier
    }

    public func currentFrontmostWindowId() -> CGWindowID? {
        if let frontmostWindowProvider {
            return frontmostWindowProvider()
        }
        guard let activePid = frontmostPidProvider() else {
            return nil
        }
        return onScreenLayerZeroWindows().first(where: { $0.ownerPid == activePid })?.windowId
    }

    public func onScreenLayerZeroWindows() -> [WindowBoundsEntry] {
        if let windowEntriesProvider {
            return windowEntriesProvider().filter { entry in
                entry.bounds.width > 1 && entry.bounds.height > 1
            }
        }
        guard let rawList = CGWindowListCopyWindowInfo(
            [.optionOnScreenOnly, .excludeDesktopElements],
            kCGNullWindowID
        ) as? [[String: Any]] else {
            return []
        }
        var entries: [WindowBoundsEntry] = []
        for entry in rawList {
            let layer = (entry[kCGWindowLayer as String] as? NSNumber)?.intValue ?? 0
            guard layer == 0 else {
                continue
            }
            guard let pidValue = (entry[kCGWindowOwnerPID as String] as? NSNumber)?.int32Value,
                  let windowNumber = (entry[kCGWindowNumber as String] as? NSNumber)?.uint32Value else {
                continue
            }
            guard let boundsDict = entry[kCGWindowBounds as String] as? NSDictionary,
                  let bounds = CGRect(dictionaryRepresentation: boundsDict),
                  bounds.width > 1,
                  bounds.height > 1 else {
                continue
            }
            let title = (entry[kCGWindowName as String] as? String) ?? ""
            entries.append(
                WindowBoundsEntry(
                    windowId: windowNumber,
                    ownerPid: pidValue,
                    bounds: bounds,
                    title: title
                )
            )
        }
        return entries
    }

    public static func waitUntilFrontmost(
        targetPid: pid_t,
        timeout: TimeInterval = activationTimeout,
        pollInterval: TimeInterval = activationPollInterval,
        frontmostPidProvider: () -> pid_t?
    ) -> Bool {
        let clampedTimeout = max(0, timeout)
        let clampedInterval = max(0.005, min(pollInterval, max(0.005, clampedTimeout)))
        let deadline = Date().addingTimeInterval(clampedTimeout)

        while true {
            if frontmostPidProvider() == targetPid {
                return true
            }
            let remaining = deadline.timeIntervalSinceNow
            if remaining <= 0 {
                return false
            }
            Thread.sleep(forTimeInterval: min(clampedInterval, remaining))
        }
    }

    public func resolveAppHandle(bundleId: String) -> AppHandle? {
        if let runningAppProvider {
            return runningAppProvider(bundleId)
        }
        guard let app = runningApplication(bundleId: bundleId) else {
            return nil
        }
        return AppHandle(
            bundleId: app.bundleIdentifier ?? bundleId,
            processIdentifier: app.processIdentifier
        )
    }

    public func activateApp(bundleId: String) throws -> ActivateAppResult {
        try SafetyGuards.ensureAppAllowed(bundleId: bundleId)
        try ensureSessionUnlocked()
        guard let appHandle = resolveAppHandle(bundleId: bundleId) else {
            throw HelperError(
                code: .notFound,
                message: "running application not found for bundleId '\(bundleId)'"
            )
        }
        let targetPid = appHandle.processIdentifier
        if frontmostPidProvider() != targetPid {
            let accepted: Bool
            if let activateAppProvider {
                accepted = activateAppProvider(targetPid)
            } else {
                accepted = NSRunningApplication(processIdentifier: targetPid)?.activate() ?? false
            }
            guard accepted else {
                throw HelperError(
                    code: .activationFailed,
                    message: "failed to activate application '\(bundleId)'"
                )
            }
            let becameFrontmost = Self.waitUntilFrontmost(
                targetPid: targetPid,
                timeout: configuredActivationTimeout,
                pollInterval: configuredActivationPollInterval,
                frontmostPidProvider: frontmostPidProvider
            )
            guard becameFrontmost else {
                throw HelperError(
                    code: .activationFailed,
                    message: "application '\(bundleId)' did not become frontmost before timeout"
                )
            }
        }
        return ActivateAppResult(activated: true, bundleId: appHandle.bundleId)
    }

    public func verifyCoordinateScope(
        bundleId: String,
        point: CGPoint,
        windowId: CGWindowID? = nil
    ) throws {
        try SafetyGuards.ensureAppAllowed(bundleId: bundleId)
        guard let targetApp = resolveAppHandle(bundleId: bundleId) else {
            throw HelperError(
                code: .notFound,
                message: "running application not found for bundleId '\(bundleId)'"
            )
        }
        let targetPid = targetApp.processIdentifier

        guard let hitPid = hitTestPid(at: point) else {
            throw HelperError(
                code: .outOfScope,
                message: "coordinate (\(point.x), \(point.y)) did not resolve inside '\(bundleId)'"
            )
        }

        guard hitPid == targetPid else {
            throw HelperError(
                code: .outOfScope,
                message: "coordinate (\(point.x), \(point.y)) belongs to a different application"
            )
        }

        guard isPointWithinAppWindowBounds(point: point, targetPid: targetPid, windowId: windowId) else {
            if let windowId {
                throw HelperError(
                    code: .outOfScope,
                    message: "coordinate (\(point.x), \(point.y)) is outside pinned windowId \(windowId) of '\(bundleId)'"
                )
            }
            throw HelperError(
                code: .outOfScope,
                message: "coordinate (\(point.x), \(point.y)) is outside '\(bundleId)' window bounds"
            )
        }
    }

    public func launchApp(bundleId: String) async throws -> LaunchAppResult {
        try SafetyGuards.ensureAppAllowed(bundleId: bundleId)
        try ensureSessionUnlocked()
        guard let appURL = NSWorkspace.shared.urlForApplication(withBundleIdentifier: bundleId) else {
            throw HelperError(
                code: .notFound,
                message: "installed application not found for bundleId '\(bundleId)'"
            )
        }
        let configuration = NSWorkspace.OpenConfiguration()
        configuration.activates = true
        do {
            _ = try await NSWorkspace.shared.openApplication(at: appURL, configuration: configuration)
        } catch {
            throw HelperError(
                code: .internalError,
                message: "failed to launch '\(bundleId)': \(error.localizedDescription)"
            )
        }
        return LaunchAppResult(launched: true, bundleId: bundleId)
    }

    public func restoreAppIfNeeded(previousBundleId: String?, currentBundleId: String) {
        guard let previousBundleId,
              !previousBundleId.isEmpty,
              previousBundleId.lowercased() != currentBundleId.lowercased(),
              !SafetyGuards.isBlockedApp(bundleId: previousBundleId),
              let previousApp = runningApplication(bundleId: previousBundleId) else {
            return
        }
        previousApp.activate()
    }

    public func ensureAccessibilityPermission() throws {
        guard isAccessibilityTrusted() else {
            throw HelperError(
                code: .permissionDenied,
                message: "macOS Accessibility permission is required"
            )
        }
    }

    public func getAppState(
        bundleId: String,
        maxDepth: Int?,
        includeScreenshot: Bool,
        windowId requestedWindowId: CGWindowID? = nil
    ) async throws -> AppStateResult {
        try SafetyGuards.ensureAppAllowed(bundleId: bundleId)
        try ensureSessionUnlocked()
        try ensureAccessibilityPermission()

        guard let app = runningApplication(bundleId: bundleId) else {
            throw HelperError(
                code: .notFound,
                message: "running application not found for bundleId '\(bundleId)'"
            )
        }

        let effectiveDepth = max(
            1,
            min(maxDepth ?? Self.defaultMaxDepth, Self.maxDepthLimit)
        )
        let targetPid = app.processIdentifier
        let appElement = AXUIElementCreateApplication(targetPid)
        let rootWindow: AXUIElement?
        let resolvedWindowId: CGWindowID?

        if let requestedWindowId {
            let matchingEntry = try resolveRequestedWindowEntry(
                windowId: requestedWindowId,
                targetPid: targetPid,
                bundleId: bundleId
            )
            guard let matchedWindow = matchingAXWindow(for: appElement, entry: matchingEntry) else {
                throw HelperError(
                    code: .outOfScope,
                    message: "AX window for windowId \(requestedWindowId) could not be matched for '\(bundleId)'"
                )
            }
            rootWindow = matchedWindow
            resolvedWindowId = matchingEntry.windowId
        } else {
            rootWindow = focusedOrPrimaryWindow(for: appElement)
            let initialTitle = rootWindow.flatMap { copyStringAttribute($0, kAXTitleAttribute) } ?? ""
            resolvedWindowId = resolveWindowId(
                for: rootWindow,
                pid: targetPid,
                windowTitle: initialTitle
            )
        }

        let windowTitle = rootWindow.flatMap { copyStringAttribute($0, kAXTitleAttribute) } ?? ""

        var nodes: [AccessibilityNode] = []
        var refMap: [String: AXUIElement] = [:]
        var counter = 0

        if let rootWindow {
            collectNodes(
                from: rootWindow,
                depth: 0,
                maxDepth: effectiveDepth,
                nodes: &nodes,
                refMap: &refMap,
                counter: &counter
            )
        }

        storeElementRefs(refMap, for: bundleId, windowId: resolvedWindowId)

        let screenshotBase64: String?
        if includeScreenshot {
            screenshotBase64 = await WindowCapture.captureWindowPNGBase64(
                pid: targetPid,
                windowId: resolvedWindowId,
                windowTitle: windowTitle
            )
        } else {
            screenshotBase64 = nil
        }

        return AppStateResult(
            bundleId: app.bundleIdentifier ?? bundleId,
            appName: app.localizedName ?? bundleId,
            windowTitle: windowTitle,
            sessionLocked: false,
            nodes: nodes,
            screenshotPngBase64: screenshotBase64,
            windowId: resolvedWindowId
        )
    }

    public func resolveElement(bundleId: String, refId: String) -> AXUIElement? {
        let cacheKey = bundleId.lowercased()
        return lock.withLock {
            elementRefsByBundleId[cacheKey]?[refId]
        }
    }

    public func pinnedWindowId(for bundleId: String) -> CGWindowID? {
        let cacheKey = bundleId.lowercased()
        return lock.withLock {
            pinnedWindowIdByBundleId[cacheKey]
        }
    }

    func storeElementRefs(
        _ refMap: [String: AXUIElement],
        for bundleId: String,
        windowId: CGWindowID? = nil
    ) {
        let cacheKey = bundleId.lowercased()
        lock.withLock {
            elementRefsByBundleId[cacheKey] = refMap
            pinnedWindowIdByBundleId[cacheKey] = windowId
        }
    }

    public func elementFrame(_ element: AXUIElement) -> CGRect? {
        guard let origin = copyPointAttribute(element, kAXPositionAttribute),
              let size = copySizeAttribute(element, kAXSizeAttribute) else {
            return nil
        }
        return CGRect(origin: origin, size: size)
    }

    public func elementCenter(_ element: AXUIElement) -> CGPoint? {
        if let elementCenterProvider {
            return elementCenterProvider(element)
        }
        guard let frame = elementFrame(element), frame.width > 0, frame.height > 0 else {
            return nil
        }
        return CGPoint(x: frame.midX, y: frame.midY)
    }

    public func elementIsRedacted(_ element: AXUIElement) -> Bool {
        let role = copyStringAttribute(element, kAXRoleAttribute) ?? ""
        let subrole = copyStringAttribute(element, kAXSubroleAttribute)
        let title = copyStringAttribute(element, kAXTitleAttribute) ?? ""
        let description = copyStringAttribute(element, kAXDescriptionAttribute) ?? ""
        let identifier = copyStringAttribute(element, kAXIdentifierAttribute) ?? ""
        let placeholder = copyStringAttribute(element, kAXPlaceholderValueAttribute) ?? ""
        return SafetyGuards.shouldRedact(
            role: role,
            subrole: subrole,
            title: title,
            description: description,
            identifier: identifier,
            placeholder: placeholder
        )
    }

    public func pressElement(_ element: AXUIElement) -> Bool {
        if let pressElementProvider {
            return pressElementProvider(element)
        }
        return AXUIElementPerformAction(element, kAXPressAction as CFString) == .success
    }

    public func verifyElementWindowScope(
        bundleId: String,
        element: AXUIElement,
        windowId: CGWindowID?
    ) throws {
        try SafetyGuards.ensureAppAllowed(bundleId: bundleId)
        guard let pinnedWindowId = windowId else {
            return
        }
        guard let targetApp = resolveAppHandle(bundleId: bundleId) else {
            throw HelperError(
                code: .notFound,
                message: "running application not found for bundleId '\(bundleId)'"
            )
        }
        let targetPid = targetApp.processIdentifier

        if let elementWindowIdProvider {
            guard let elementWindowId = elementWindowIdProvider(element),
                  elementWindowId == pinnedWindowId else {
                throw HelperError(
                    code: .outOfScope,
                    message: "AX element does not belong to pinned windowId \(pinnedWindowId) of '\(bundleId)'"
                )
            }
            if let windowEntriesProvider {
                let activePinned = windowEntriesProvider().contains { entry in
                    entry.windowId == pinnedWindowId
                        && entry.ownerPid == targetPid
                        && entry.bounds.width > 1
                        && entry.bounds.height > 1
                }
                guard activePinned else {
                    throw HelperError(
                        code: .outOfScope,
                        message: "pinned windowId \(pinnedWindowId) is not active for '\(bundleId)'"
                    )
                }
            }
            return
        }

        if let windowEntriesProvider {
            let validEntries = windowEntriesProvider().filter {
                $0.bounds.width > 1 && $0.bounds.height > 1
            }
            guard let pinnedEntry = validEntries.first(where: {
                $0.windowId == pinnedWindowId && $0.ownerPid == targetPid
            }) else {
                throw HelperError(
                    code: .outOfScope,
                    message: "pinned windowId \(pinnedWindowId) is not active for '\(bundleId)'"
                )
            }
            guard let center = elementCenter(element),
                  pinnedEntry.bounds.contains(center),
                  let topmost = validEntries.first(where: { $0.bounds.contains(center) }),
                  topmost.ownerPid == targetPid,
                  topmost.windowId == pinnedWindowId else {
                throw HelperError(
                    code: .outOfScope,
                    message: "AX element is outside pinned windowId \(pinnedWindowId) of '\(bundleId)'"
                )
            }
            return
        }

        var elementPid: pid_t = 0
        guard AXUIElementGetPid(element, &elementPid) == .success,
              elementPid == targetPid else {
            throw HelperError(
                code: .outOfScope,
                message: "AX element does not belong to '\(bundleId)'"
            )
        }

        let enclosingWindow = enclosingAXWindow(for: element)
        let enclosingTitle = enclosingWindow.flatMap { copyStringAttribute($0, kAXTitleAttribute) } ?? ""
        guard let resolvedId = resolveWindowId(
            for: enclosingWindow,
            pid: targetPid,
            windowTitle: enclosingTitle
        ),
        resolvedId == pinnedWindowId else {
            throw HelperError(
                code: .outOfScope,
                message: "AX element does not belong to pinned windowId \(pinnedWindowId) of '\(bundleId)'"
            )
        }
    }

    public func setElementValue(_ element: AXUIElement, value: String) throws {
        if let setElementValueProvider {
            try setElementValueProvider(element, value)
            return
        }
        _ = AXUIElementSetAttributeValue(element, kAXFocusedAttribute as CFString, kCFBooleanTrue)
        let status = AXUIElementSetAttributeValue(
            element,
            kAXValueAttribute as CFString,
            value as CFTypeRef
        )
        guard status == .success else {
            throw HelperError(
                code: .internalError,
                message: "failed to set AXValue (status \(status.rawValue))"
            )
        }
    }

    public func focusedWindowCenter(bundleId: String) -> CGPoint? {
        if let focusedWindowCenterProvider {
            return focusedWindowCenterProvider(bundleId)
        }
        guard let app = runningApplication(bundleId: bundleId) else {
            return nil
        }
        let appElement = AXUIElementCreateApplication(app.processIdentifier)
        guard let window = focusedOrPrimaryWindow(for: appElement) else {
            return nil
        }
        return elementCenter(window)
    }

    public func captureVerificationSnapshot(
        bundleId: String,
        targetElement: AXUIElement?
    ) -> VerificationSnapshot {
        guard let app = runningApplication(bundleId: bundleId) else {
            return VerificationSnapshot()
        }
        let appElement = AXUIElementCreateApplication(app.processIdentifier)
        let window = focusedOrPrimaryWindow(for: appElement)
        let windowTitle = window.flatMap { copyStringAttribute($0, kAXTitleAttribute) } ?? ""

        let focusedElement = copyElementAttribute(appElement, kAXFocusedUIElementAttribute)
        let focusedRole = focusedElement.flatMap { copyStringAttribute($0, kAXRoleAttribute) } ?? ""
        let focusedTitle = focusedElement.flatMap { copyStringAttribute($0, kAXTitleAttribute) } ?? ""
        let focusedValue = focusedElement.map { readSanitizedValue($0).value } ?? ""
        let focusedCharCount = focusedElement.flatMap {
            copyIntAttribute($0, kAXNumberOfCharactersAttribute)
        }

        let targetValue = targetElement.map { readSanitizedValue($0).value }
        let targetCharCount = targetElement.flatMap {
            copyIntAttribute($0, kAXNumberOfCharactersAttribute)
        }
        let targetFocused = targetElement.flatMap { copyBoolAttribute($0, kAXFocusedAttribute) }

        return VerificationSnapshot(
            windowTitle: windowTitle,
            focusedRole: focusedRole,
            focusedTitle: focusedTitle,
            focusedValue: focusedValue,
            focusedCharCount: focusedCharCount,
            targetValue: targetValue,
            targetCharCount: targetCharCount,
            targetFocused: targetFocused
        )
    }

    private func collectNodes(
        from element: AXUIElement,
        depth: Int,
        maxDepth: Int,
        nodes: inout [AccessibilityNode],
        refMap: inout [String: AXUIElement],
        counter: inout Int
    ) {
        guard nodes.count < Self.maxNodesPerSnapshot else {
            return
        }

        counter += 1
        let refId = "n\(counter)"
        let role = copyStringAttribute(element, kAXRoleAttribute) ?? "AXUnknown"
        let title = copyStringAttribute(element, kAXTitleAttribute)
            ?? copyStringAttribute(element, kAXDescriptionAttribute)
            ?? ""
        let sanitized = readSanitizedValue(element)
        let frame = elementFrame(element) ?? .zero
        let enabled = copyBoolAttribute(element, kAXEnabledAttribute) ?? true
        let focused = copyBoolAttribute(element, kAXFocusedAttribute) ?? false

        nodes.append(
            AccessibilityNode(
                refId: refId,
                role: role,
                title: title,
                value: sanitized.value,
                x: Double(frame.origin.x),
                y: Double(frame.origin.y),
                width: Double(frame.size.width),
                height: Double(frame.size.height),
                enabled: enabled,
                focused: focused,
                redacted: sanitized.redacted,
                depth: depth
            )
        )
        refMap[refId] = element

        guard depth < maxDepth else {
            return
        }
        let children = copyChildren(element)
        for child in children {
            if nodes.count >= Self.maxNodesPerSnapshot {
                break
            }
            collectNodes(
                from: child,
                depth: depth + 1,
                maxDepth: maxDepth,
                nodes: &nodes,
                refMap: &refMap,
                counter: &counter
            )
        }
    }

    private func readSanitizedValue(_ element: AXUIElement) -> (value: String, redacted: Bool) {
        let role = copyStringAttribute(element, kAXRoleAttribute) ?? ""
        let subrole = copyStringAttribute(element, kAXSubroleAttribute)
        let title = copyStringAttribute(element, kAXTitleAttribute) ?? ""
        let description = copyStringAttribute(element, kAXDescriptionAttribute) ?? ""
        let identifier = copyStringAttribute(element, kAXIdentifierAttribute) ?? ""
        let placeholder = copyStringAttribute(element, kAXPlaceholderValueAttribute) ?? ""

        if SafetyGuards.shouldRedact(
            role: role,
            subrole: subrole,
            title: title,
            description: description,
            identifier: identifier,
            placeholder: placeholder
        ) {
            return (SafetyGuards.redactedPlaceholder, true)
        }
        let rawValue = copyValueString(element)
        return (rawValue, false)
    }

    private func focusedOrPrimaryWindow(for appElement: AXUIElement) -> AXUIElement? {
        if let focused = copyElementAttribute(appElement, kAXFocusedWindowAttribute) {
            return focused
        }
        if let main = copyElementAttribute(appElement, kAXMainWindowAttribute) {
            return main
        }
        let windows = copyElementArrayAttribute(appElement, kAXWindowsAttribute)
        return windows.first
    }

    private func copyChildren(_ element: AXUIElement) -> [AXUIElement] {
        let visible = copyElementArrayAttribute(element, kAXVisibleChildrenAttribute)
        if !visible.isEmpty {
            return visible
        }
        return copyElementArrayAttribute(element, kAXChildrenAttribute)
    }

    private func copyAttributeValue(_ element: AXUIElement, _ attribute: String) -> CFTypeRef? {
        var value: CFTypeRef?
        let status = AXUIElementCopyAttributeValue(element, attribute as CFString, &value)
        guard status == .success else {
            return nil
        }
        return value
    }

    private func copyStringAttribute(_ element: AXUIElement, _ attribute: String) -> String? {
        guard let value = copyAttributeValue(element, attribute) else {
            return nil
        }
        return value as? String
    }

    private func hitTestPid(at point: CGPoint) -> pid_t? {
        if let hitTestPidProvider {
            return hitTestPidProvider(point)
        }
        var hitElement: AXUIElement?
        let hitStatus = AXUIElementCopyElementAtPosition(
            AXUIElementCreateSystemWide(),
            Float(point.x),
            Float(point.y),
            &hitElement
        )
        guard hitStatus == .success, let resolvedElement = hitElement else {
            return nil
        }
        var hitPid: pid_t = 0
        guard AXUIElementGetPid(resolvedElement, &hitPid) == .success else {
            return nil
        }
        return hitPid
    }

    private func isPointWithinAppWindowBounds(
        point: CGPoint,
        targetPid: pid_t,
        windowId: CGWindowID? = nil
    ) -> Bool {
        if let windowId {
            if let hitWindowIdProvider {
                guard hitWindowIdProvider(point) == windowId else {
                    return false
                }
                if let windowEntriesProvider {
                    return windowEntriesProvider().contains { entry in
                        entry.windowId == windowId
                            && entry.ownerPid == targetPid
                            && entry.bounds.width > 1
                            && entry.bounds.height > 1
                            && entry.bounds.contains(point)
                    }
                }
                if let windowBoundsProvider {
                    return windowBoundsProvider(targetPid).contains { bounds in
                        bounds.width > 1 && bounds.height > 1 && bounds.contains(point)
                    }
                }
                return true
            }
            if windowEntriesProvider == nil && windowBoundsProvider != nil {
                return false
            }
            let entries = onScreenLayerZeroWindows()
            guard let topmost = entries.first(where: { $0.bounds.contains(point) }) else {
                return false
            }
            return topmost.ownerPid == targetPid && topmost.windowId == windowId
        }

        if let windowEntriesProvider {
            let entries = windowEntriesProvider().filter {
                $0.bounds.width > 1 && $0.bounds.height > 1
            }
            guard let topmost = entries.first(where: { $0.bounds.contains(point) }) else {
                return false
            }
            return topmost.ownerPid == targetPid
        }

        if let windowBoundsProvider {
            return windowBoundsProvider(targetPid).contains { bounds in
                bounds.width > 1 && bounds.height > 1 && bounds.contains(point)
            }
        }

        let entries = onScreenLayerZeroWindows()
        guard let topmost = entries.first(where: { $0.bounds.contains(point) }) else {
            return false
        }
        return topmost.ownerPid == targetPid
    }

    private func resolveRequestedWindowEntry(
        windowId: CGWindowID,
        targetPid: pid_t,
        bundleId: String
    ) throws -> WindowBoundsEntry {
        let allEntries = onScreenLayerZeroWindows()
        guard let matched = allEntries.first(where: { $0.windowId == windowId }) else {
            throw HelperError(
                code: .outOfScope,
                message: "windowId \(windowId) was not found for '\(bundleId)'"
            )
        }
        guard matched.ownerPid == targetPid else {
            throw HelperError(
                code: .outOfScope,
                message: "windowId \(windowId) does not belong to '\(bundleId)'"
            )
        }
        return matched
    }

    public static func selectMatchingAXWindowIndex(
        for entry: WindowBoundsEntry,
        among candidates: [AXWindowDescriptor]
    ) -> Int? {
        let frameMatches = candidates.enumerated().filter { _, candidate in
            guard let frame = candidate.frame else {
                return false
            }
            return framesApproximatelyMatch(frame, entry.bounds)
                && !titlesConflict(candidate.title, entry.title)
        }
        if frameMatches.count == 1 {
            return frameMatches[0].offset
        }
        if frameMatches.count > 1, !entry.title.isEmpty {
            let exactMatches = frameMatches.filter { $0.element.title == entry.title }
            if exactMatches.count == 1 {
                return exactMatches[0].offset
            }
            return nil
        }
        if frameMatches.count > 1 {
            return nil
        }
        if !entry.title.isEmpty {
            let titleMatches = candidates.enumerated().filter { _, candidate in
                candidate.frame == nil && candidate.title == entry.title
            }
            if titleMatches.count == 1 {
                return titleMatches[0].offset
            }
        }
        return nil
    }

    public static func selectMatchingWindowId(
        for descriptor: AXWindowDescriptor,
        among appWindows: [WindowBoundsEntry]
    ) -> CGWindowID? {
        guard !appWindows.isEmpty else {
            return nil
        }
        if let frame = descriptor.frame {
            let frameMatches = appWindows.filter { entry in
                framesApproximatelyMatch(frame, entry.bounds)
                    && !titlesConflict(descriptor.title, entry.title)
            }
            if frameMatches.count == 1 {
                return frameMatches[0].windowId
            }
            if frameMatches.count > 1, !descriptor.title.isEmpty {
                let exactMatches = frameMatches.filter { $0.title == descriptor.title }
                if exactMatches.count == 1 {
                    return exactMatches[0].windowId
                }
                return nil
            }
            return nil
        }
        if !descriptor.title.isEmpty {
            let titleMatches = appWindows.filter { $0.title == descriptor.title }
            if titleMatches.count == 1 {
                return titleMatches[0].windowId
            }
        }
        return nil
    }

    private static func titlesConflict(_ lhs: String, _ rhs: String) -> Bool {
        !lhs.isEmpty && !rhs.isEmpty && lhs != rhs
    }

    private func enclosingAXWindow(for element: AXUIElement) -> AXUIElement? {
        if let window = copyElementAttribute(element, kAXWindowAttribute) {
            return window
        }
        if copyStringAttribute(element, kAXRoleAttribute) == kAXWindowRole {
            return element
        }
        return nil
    }

    private func matchingAXWindow(
        for appElement: AXUIElement,
        entry: WindowBoundsEntry
    ) -> AXUIElement? {
        let windows = copyElementArrayAttribute(appElement, kAXWindowsAttribute)
        let descriptors = windows.map { window in
            AXWindowDescriptor(
                frame: elementFrame(window),
                title: copyStringAttribute(window, kAXTitleAttribute) ?? ""
            )
        }
        guard let matchedIndex = Self.selectMatchingAXWindowIndex(
            for: entry,
            among: descriptors
        ) else {
            return nil
        }
        return windows[matchedIndex]
    }

    private func resolveWindowId(
        for window: AXUIElement?,
        pid: pid_t,
        windowTitle: String
    ) -> CGWindowID? {
        guard let window else {
            return nil
        }
        let appWindows = onScreenLayerZeroWindows().filter { $0.ownerPid == pid }
        let descriptor = AXWindowDescriptor(
            frame: elementFrame(window),
            title: windowTitle
        )
        return Self.selectMatchingWindowId(for: descriptor, among: appWindows)
    }

    private static func framesApproximatelyMatch(_ lhs: CGRect, _ rhs: CGRect) -> Bool {
        abs(lhs.origin.x - rhs.origin.x) <= 2
            && abs(lhs.origin.y - rhs.origin.y) <= 2
            && abs(lhs.size.width - rhs.size.width) <= 2
            && abs(lhs.size.height - rhs.size.height) <= 2
    }

    private func copyBoolAttribute(_ element: AXUIElement, _ attribute: String) -> Bool? {
        guard let value = copyAttributeValue(element, attribute) else {
            return nil
        }
        if let flag = value as? Bool {
            return flag
        }
        if let number = value as? NSNumber {
            return number.boolValue
        }
        return nil
    }

    private func copyIntAttribute(_ element: AXUIElement, _ attribute: String) -> Int? {
        guard let value = copyAttributeValue(element, attribute) else {
            return nil
        }
        if let intValue = value as? Int {
            return intValue
        }
        if let number = value as? NSNumber {
            return number.intValue
        }
        return nil
    }

    private func copyValueString(_ element: AXUIElement) -> String {
        guard let value = copyAttributeValue(element, kAXValueAttribute) else {
            return ""
        }
        let text: String
        if let stringValue = value as? String {
            text = stringValue
        } else if let attributed = value as? NSAttributedString {
            text = attributed.string
        } else if let number = value as? NSNumber {
            text = number.stringValue
        } else {
            return ""
        }
        if text.count > Self.maxValueLength {
            return String(text.prefix(Self.maxValueLength))
        }
        return text
    }

    private func copyElementAttribute(_ element: AXUIElement, _ attribute: String) -> AXUIElement? {
        guard let value = copyAttributeValue(element, attribute),
              CFGetTypeID(value) == AXUIElementGetTypeID() else {
            return nil
        }
        return unsafeBitCast(value, to: AXUIElement.self)
    }

    private func copyElementArrayAttribute(_ element: AXUIElement, _ attribute: String) -> [AXUIElement] {
        guard let value = copyAttributeValue(element, attribute),
              let array = value as? [AnyObject] else {
            return []
        }
        var elements: [AXUIElement] = []
        elements.reserveCapacity(array.count)
        for item in array where CFGetTypeID(item) == AXUIElementGetTypeID() {
            elements.append(unsafeBitCast(item, to: AXUIElement.self))
        }
        return elements
    }

    private func copyPointAttribute(_ element: AXUIElement, _ attribute: String) -> CGPoint? {
        guard let value = copyAttributeValue(element, attribute),
              CFGetTypeID(value) == AXValueGetTypeID() else {
            return nil
        }
        let axValue = unsafeBitCast(value, to: AXValue.self)
        var point = CGPoint.zero
        guard AXValueGetValue(axValue, .cgPoint, &point) else {
            return nil
        }
        return point
    }

    private func copySizeAttribute(_ element: AXUIElement, _ attribute: String) -> CGSize? {
        guard let value = copyAttributeValue(element, attribute),
              CFGetTypeID(value) == AXValueGetTypeID() else {
            return nil
        }
        let axValue = unsafeBitCast(value, to: AXValue.self)
        var size = CGSize.zero
        guard AXValueGetValue(axValue, .cgSize, &size) else {
            return nil
        }
        return size
    }
}

extension AccessibilityDriver {
    func pressBackgroundButton(bundleId: String, request: BackgroundButton) throws -> BackgroundClickResult {
        let started = ProcessInfo.processInfo.systemUptime
        try ensureSessionUnlocked()
        try ensureAccessibilityPermission()
        guard let app = runningApplication(bundleId: bundleId) else {
            throw HelperError(code: .notFound, message: "Target application is not running")
        }
        let pid = app.processIdentifier
        func confirmedForeground() -> pid_t? {
            guard let foreground = currentFrontmostPid(), foreground > 0, foreground != pid else { return nil }
            let candidate = AXUIElementCreateApplication(foreground)
            guard AXUIElementSetMessagingTimeout(candidate, 0.15) == .success,
                  copyBoolAttribute(candidate, kAXFrontmostAttribute) == true else { return nil }
            return foreground
        }
        let input = try BackgroundInputGuard(
            target: pid, active: app.isActive, foreground: confirmedForeground(), pointer: CGEvent(source: nil)?.location
        )
        func inputUnchanged() -> Bool {
            input.unchanged(active: app.isActive, foreground: confirmedForeground(), pointer: CGEvent(source: nil)?.location)
        }
        let entry = try resolveRequestedWindowEntry(windowId: request.windowId, targetPid: pid, bundleId: bundleId)
        guard let root = matchingAXWindow(for: AXUIElementCreateApplication(pid), entry: entry) else {
            throw HelperError(code: .outOfScope, message: "Cannot identify the requested window")
        }

        let button = try request.uniqueMatch(in: root, limit: Self.maxNodesPerSnapshot) { node in
            let title = try self.backgroundButtonTitle(node)
            let raw = try self.backgroundAttribute(node, kAXChildrenAttribute)
            guard raw == nil || raw is [AXUIElement] else {
                throw HelperError(code: .outOfScope, message: "Invalid window tree")
            }
            return (title, raw as? [AXUIElement] ?? [])
        }

        try verifyElementWindowScope(bundleId: bundleId, element: button, windowId: request.windowId)
        guard try backgroundButtonTitle(button) == request.title,
              copyBoolAttribute(button, kAXEnabledAttribute) == true else {
            throw HelperError(code: .outOfScope, message: "Button changed or is not enabled")
        }
        try ensureSessionUnlocked()
        guard inputUnchanged() else {
            throw HelperError(code: .outOfScope, message: "Desktop changed before background press")
        }
        let located = ProcessInfo.processInfo.systemUptime
        let performed = pressElement(button)
        let pressed = ProcessInfo.processInfo.systemUptime
        var preserved = inputUnchanged()
        let baseline = VerificationSnapshot(targetValue: request.title)
        let changed = performed && PostActionVerifier.waitForChange(baseline: baseline) {
            if !inputUnchanged() { preserved = false }
            guard let label = try? self.backgroundButtonTitle(button), !label.isEmpty else { return baseline }
            return VerificationSnapshot(targetValue: label)
        }
        let verified = changed && preserved && inputUnchanged()
        return BackgroundClickResult(
            performed: performed,
            verified: verified,
            summary: verified ? "Background button title changed" : "Background press unverified. Inspect the window before any further input.",
            lookupMs: (located - started) * 1000,
            pressMs: (pressed - located) * 1000,
            verificationMs: (ProcessInfo.processInfo.systemUptime - pressed) * 1000
        )
    }

    private func backgroundButtonTitle(_ element: AXUIElement) throws -> String? {
        guard let role = try backgroundAttribute(element, kAXRoleAttribute) as? String else {
            throw HelperError(code: .outOfScope, message: "Cannot determine element role")
        }
        guard role == kAXButtonRole else { return nil }
        let title = try backgroundAttribute(element, kAXTitleAttribute) as? String
        if let title, !title.isEmpty { return title }
        return try backgroundAttribute(element, kAXDescriptionAttribute) as? String
    }

    private func backgroundAttribute(_ element: AXUIElement, _ key: String) throws -> CFTypeRef? {
        var result: CFTypeRef?
        switch AXUIElementCopyAttributeValue(element, key as CFString, &result) {
        case .success: return result
        case .attributeUnsupported, .noValue: return nil
        default: throw HelperError(code: .outOfScope, message: "Cannot inspect the complete window tree")
        }
    }
}
