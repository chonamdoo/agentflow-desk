import ApplicationServices
import CoreGraphics
import Darwin
import Foundation

public final class RPCDispatcher: Sendable {
    private let driver: AccessibilityDriver
    private let eventPoster: any HIDEventPosting
    private let frontmostPidProvider: (@Sendable () -> pid_t?)?
    private let frontmostWindowProvider: (@Sendable () -> CGWindowID?)?
    private let frontmostBundleIdProvider: (@Sendable (pid_t) -> String?)?
    private let doubleClickInterval: TimeInterval

    public init(
        driver: AccessibilityDriver = AccessibilityDriver(),
        eventPoster: any HIDEventPosting = CGHIDEventPoster.shared,
        frontmostPidProvider: (@Sendable () -> pid_t?)? = nil,
        frontmostWindowProvider: (@Sendable () -> CGWindowID?)? = nil,
        frontmostBundleIdProvider: (@Sendable (pid_t) -> String?)? = nil,
        doubleClickInterval: TimeInterval = InputDriver.defaultDoubleClickInterval
    ) {
        self.driver = driver
        self.eventPoster = eventPoster
        self.frontmostPidProvider = frontmostPidProvider
        self.frontmostWindowProvider = frontmostWindowProvider
        self.frontmostBundleIdProvider = frontmostBundleIdProvider
        self.doubleClickInterval = doubleClickInterval
    }

    public func dispatch(_ request: RPCRequest) async -> RPCResponse {
        do {
            let result = try await handleMethod(request.method, params: request.params)
            return .success(id: request.id, result: result)
        } catch let error as HelperError {
            return .failure(id: request.id, error: error)
        } catch {
            return .failure(
                id: request.id,
                code: .internalError,
                message: error.localizedDescription
            )
        }
    }

    private func handleMethod(_ method: String, params: JSONValue) async throws -> JSONValue {
        switch method {
        case "ping":
            return try JSONValue.fromEncodable(PingResult())
        case "permissions_status":
            return try JSONValue.fromEncodable(driver.permissionsStatus())
        case "open_permissions":
            return try handleOpenPermissions(params)
        case "list_apps":
            return try JSONValue.fromEncodable(ListAppsResult(apps: driver.listApps()))
        case "list_windows":
            let bundleId = params.string(forKey: "bundleId")
            let windows = try driver.listWindows(bundleId: bundleId)
            return try JSONValue.fromEncodable(ListWindowsResult(windows: windows))
        case "get_app_state":
            return try await handleGetAppState(params)
        case "click":
            return try handleClick(params)
        case "set_value":
            return try handleSetValue(params)
        case "type_text":
            return try handleTypeText(params)
        case "press_key":
            return try handlePressKey(params)
        case "scroll":
            return try handleScroll(params)
        case "activate_app":
            let bundleId = try requiredString(params, key: "bundleId")
            let result = try driver.activateApp(bundleId: bundleId)
            return try JSONValue.fromEncodable(result)
        case "launch_app":
            let bundleId = try requiredString(params, key: "bundleId")
            let result = try await driver.launchApp(bundleId: bundleId)
            return try JSONValue.fromEncodable(result)
        default:
            throw HelperError(code: .notFound, message: "unknown method '\(method)'")
        }
    }

    private func handleOpenPermissions(_ params: JSONValue) throws -> JSONValue {
        let paneRaw = try requiredString(params, key: "pane")
        guard let pane = PermissionPane(rawValue: paneRaw) else {
            throw HelperError(code: .invalidParams, message: "invalid pane '\(paneRaw)'")
        }
        let opened = driver.openPermissions(pane: pane)
        guard opened else {
            throw HelperError(code: .internalError, message: "failed to open System Settings pane")
        }
        return try JSONValue.fromEncodable(OpenPermissionsResult(opened: true))
    }

    private func handleGetAppState(_ params: JSONValue) async throws -> JSONValue {
        let bundleId = try requiredString(params, key: "bundleId")
        let maxDepth = params.int(forKey: "maxDepth")
        let includeScreenshot = params.bool(forKey: "includeScreenshot") ?? false
        let windowId = try optionalWindowId(params)
        let state = try await driver.getAppState(
            bundleId: bundleId,
            maxDepth: maxDepth,
            includeScreenshot: includeScreenshot,
            windowId: windowId
        )
        return try JSONValue.fromEncodable(state)
    }

    private func handleClick(_ params: JSONValue) throws -> JSONValue {
        let bundleId = try requiredString(params, key: "bundleId")
        try SafetyGuards.ensureAppAllowed(bundleId: bundleId)

        if params.objectValue?["backgroundButton"] != nil {
            let request = try BackgroundButton(params)
            return try JSONValue.fromEncodable(driver.pressBackgroundButton(bundleId: bundleId, request: request))
        }

        let rawRefId = params.string(forKey: "refId")?.trimmingCharacters(in: .whitespacesAndNewlines)
        let refId = (rawRefId?.isEmpty ?? true) ? nil : rawRefId
        let xValue = params.double(forKey: "x")
        let yValue = params.double(forKey: "y")
        let hasPoint = xValue != nil && yValue != nil
        guard refId != nil || hasPoint else {
            throw HelperError(code: .invalidParams, message: "click requires refId or x and y")
        }

        let button = try MouseButtonKind.parse(params.string(forKey: "button"))
        let doubleClick = params.bool(forKey: "doubleClick") ?? false
        let restorePreviousApp = params.bool(forKey: "restorePreviousApp") ?? false
        let explicitWindowId = try optionalWindowId(params)

        try driver.ensureSessionUnlocked()
        try driver.ensureAccessibilityPermission()

        let previousBundleId = restorePreviousApp ? driver.frontmostBundleId() : nil
        defer {
            if restorePreviousApp {
                driver.restoreAppIfNeeded(previousBundleId: previousBundleId, currentBundleId: bundleId)
            }
        }

        var usedMethod = "cgevent"
        let targetElement: AXUIElement?
        let baseline: VerificationSnapshot

        if let refId {
            guard let element = driver.resolveElement(bundleId: bundleId, refId: refId) else {
                throw HelperError(
                    code: .notFound,
                    message: "element '\(refId)' not found in '\(bundleId)'"
                )
            }
            let pinnedWindowId = try resolvePinnedWindowId(
                explicitWindowId: explicitWindowId,
                bundleId: bundleId,
                refId: refId
            )
            try driver.verifyElementWindowScope(
                bundleId: bundleId,
                element: element,
                windowId: pinnedWindowId
            )
            targetElement = element
            baseline = driver.captureVerificationSnapshot(
                bundleId: bundleId,
                targetElement: element
            )

            if button == .left, !doubleClick, driver.pressElement(element) {
                usedMethod = "ax"
            } else {
                guard let point = driver.elementCenter(element) else {
                    throw HelperError(
                        code: .notFound,
                        message: "could not determine click coordinates for element '\(refId)'"
                    )
                }
                _ = try driver.activateApp(bundleId: bundleId)
                let focusGuard = try makeFocusGuard(
                    bundleId: bundleId,
                    pinnedWindowId: pinnedWindowId,
                    verifyCoordinates: true
                )
                try driver.verifyCoordinateScope(
                    bundleId: bundleId,
                    point: point,
                    windowId: pinnedWindowId
                )
                try InputDriver.click(
                    at: point,
                    button: button,
                    doubleClick: doubleClick,
                    doubleClickInterval: doubleClickInterval,
                    eventPoster: eventPoster,
                    focusGuard: focusGuard
                )
            }
        } else {
            guard let xValue, let yValue, xValue.isFinite, yValue.isFinite else {
                throw HelperError(
                    code: .invalidParams,
                    message: "click coordinates x and y must be finite numbers"
                )
            }
            let pinnedWindowId = try resolvePinnedWindowId(
                explicitWindowId: explicitWindowId,
                bundleId: bundleId
            )
            let point = CGPoint(x: xValue, y: yValue)
            targetElement = nil
            baseline = driver.captureVerificationSnapshot(
                bundleId: bundleId,
                targetElement: nil
            )
            _ = try driver.activateApp(bundleId: bundleId)
            let focusGuard = try makeFocusGuard(
                bundleId: bundleId,
                pinnedWindowId: pinnedWindowId,
                verifyCoordinates: true
            )
            try driver.verifyCoordinateScope(
                bundleId: bundleId,
                point: point,
                windowId: pinnedWindowId
            )
            try InputDriver.click(
                at: point,
                button: button,
                doubleClick: doubleClick,
                doubleClickInterval: doubleClickInterval,
                eventPoster: eventPoster,
                focusGuard: focusGuard
            )
        }

        let verified = PostActionVerifier.waitForChange(baseline: baseline) {
            driver.captureVerificationSnapshot(bundleId: bundleId, targetElement: targetElement)
        }

        let summary = "clicked \(refId ?? "coordinates") in \(bundleId) via \(usedMethod)"
        return try JSONValue.fromEncodable(
            ClickResult(performed: true, method: usedMethod, verified: verified, summary: summary)
        )
    }

    private func handleSetValue(_ params: JSONValue) throws -> JSONValue {
        let bundleId = try requiredString(params, key: "bundleId")
        try SafetyGuards.ensureAppAllowed(bundleId: bundleId)

        let refId = try requiredString(params, key: "refId")
        guard let value = params.string(forKey: "value") else {
            throw HelperError(code: .invalidParams, message: "value is required")
        }
        let explicitWindowId = try optionalWindowId(params)

        try driver.ensureSessionUnlocked()
        try driver.ensureAccessibilityPermission()

        guard let element = driver.resolveElement(bundleId: bundleId, refId: refId) else {
            throw HelperError(code: .notFound, message: "element '\(refId)' not found in '\(bundleId)'")
        }
        let pinnedWindowId = try resolvePinnedWindowId(
            explicitWindowId: explicitWindowId,
            bundleId: bundleId,
            refId: refId
        )
        try driver.verifyElementWindowScope(
            bundleId: bundleId,
            element: element,
            windowId: pinnedWindowId
        )

        let isRedactedField = driver.elementIsRedacted(element)
        let baseline = driver.captureVerificationSnapshot(bundleId: bundleId, targetElement: element)
        try driver.setElementValue(element, value: value)

        let verified: Bool
        if isRedactedField {
            verified = PostActionVerifier.waitForChange(
                baseline: baseline,
                expectedTargetCharCount: value.utf16.count
            ) {
                driver.captureVerificationSnapshot(bundleId: bundleId, targetElement: element)
            }
        } else {
            verified = PostActionVerifier.waitForChange(
                baseline: baseline,
                expectedTargetValue: value
            ) {
                driver.captureVerificationSnapshot(bundleId: bundleId, targetElement: element)
            }
        }

        let summary = "updated value for \(refId) in \(bundleId)"
        return try JSONValue.fromEncodable(
            ActionResult(performed: true, verified: verified, summary: summary)
        )
    }

    private func handleTypeText(_ params: JSONValue) throws -> JSONValue {
        let bundleId = try requiredString(params, key: "bundleId")
        try SafetyGuards.ensureAppAllowed(bundleId: bundleId)

        guard let text = params.string(forKey: "text") else {
            throw HelperError(code: .invalidParams, message: "text is required")
        }
        let restorePreviousApp = params.bool(forKey: "restorePreviousApp") ?? false
        let explicitWindowId = try optionalWindowId(params)

        try driver.ensureSessionUnlocked()
        try driver.ensureAccessibilityPermission()

        let previousBundleId = restorePreviousApp ? driver.frontmostBundleId() : nil
        defer {
            if restorePreviousApp {
                driver.restoreAppIfNeeded(previousBundleId: previousBundleId, currentBundleId: bundleId)
            }
        }

        let pinnedWindowId = try resolvePinnedWindowId(
            explicitWindowId: explicitWindowId,
            bundleId: bundleId
        )
        _ = try driver.activateApp(bundleId: bundleId)
        let focusGuard = try makeFocusGuard(
            bundleId: bundleId,
            pinnedWindowId: pinnedWindowId
        )
        let baseline = driver.captureVerificationSnapshot(bundleId: bundleId, targetElement: nil)
        try InputDriver.typeText(
            text,
            eventPoster: eventPoster,
            focusGuard: focusGuard
        )

        let verified = PostActionVerifier.waitForChange(baseline: baseline) {
            driver.captureVerificationSnapshot(bundleId: bundleId, targetElement: nil)
        }

        let summary = "typed \(text.count) characters in \(bundleId)"
        return try JSONValue.fromEncodable(
            ActionResult(performed: true, verified: verified, summary: summary)
        )
    }

    private func handlePressKey(_ params: JSONValue) throws -> JSONValue {
        let bundleId = try requiredString(params, key: "bundleId")
        try SafetyGuards.ensureAppAllowed(bundleId: bundleId)

        let key = try requiredString(params, key: "key")
        let modifiers = params.stringArray(forKey: "modifiers") ?? []
        let allowSystemShortcut = params.bool(forKey: "allowSystemShortcut") ?? false
        let restorePreviousApp = params.bool(forKey: "restorePreviousApp") ?? false
        let explicitWindowId = try optionalWindowId(params)

        try SafetyGuards.ensureShortcutAllowed(
            key: key,
            modifiers: modifiers,
            allowSystemShortcut: allowSystemShortcut
        )
        try driver.ensureSessionUnlocked()
        try driver.ensureAccessibilityPermission()

        let previousBundleId = restorePreviousApp ? driver.frontmostBundleId() : nil
        defer {
            if restorePreviousApp {
                driver.restoreAppIfNeeded(previousBundleId: previousBundleId, currentBundleId: bundleId)
            }
        }

        let pinnedWindowId = try resolvePinnedWindowId(
            explicitWindowId: explicitWindowId,
            bundleId: bundleId
        )
        _ = try driver.activateApp(bundleId: bundleId)
        let focusGuard = try makeFocusGuard(
            bundleId: bundleId,
            pinnedWindowId: pinnedWindowId
        )
        let baseline = driver.captureVerificationSnapshot(bundleId: bundleId, targetElement: nil)
        try InputDriver.pressKey(
            key: key,
            modifiers: modifiers,
            eventPoster: eventPoster,
            focusGuard: focusGuard
        )

        let verified = PostActionVerifier.waitForChange(baseline: baseline) {
            driver.captureVerificationSnapshot(bundleId: bundleId, targetElement: nil)
        }

        let shortcutLabel = (modifiers + [key]).joined(separator: "+")
        let summary = "pressed \(shortcutLabel) in \(bundleId)"
        return try JSONValue.fromEncodable(
            ActionResult(performed: true, verified: verified, summary: summary)
        )
    }

    private func handleScroll(_ params: JSONValue) throws -> JSONValue {
        let bundleId = try requiredString(params, key: "bundleId")
        try SafetyGuards.ensureAppAllowed(bundleId: bundleId)

        guard let deltaX = params.double(forKey: "deltaX"),
              let deltaY = params.double(forKey: "deltaY"),
              deltaX.isFinite,
              deltaY.isFinite else {
            throw HelperError(code: .invalidParams, message: "deltaX and deltaY are required")
        }

        let rawRefId = params.string(forKey: "refId")?.trimmingCharacters(in: .whitespacesAndNewlines)
        let refId = (rawRefId?.isEmpty ?? true) ? nil : rawRefId
        let xValue = params.double(forKey: "x")
        let yValue = params.double(forKey: "y")
        let restorePreviousApp = params.bool(forKey: "restorePreviousApp") ?? false
        let explicitWindowId = try optionalWindowId(params)

        try driver.ensureSessionUnlocked()
        try driver.ensureAccessibilityPermission()

        let previousBundleId = restorePreviousApp ? driver.frontmostBundleId() : nil
        defer {
            if restorePreviousApp {
                driver.restoreAppIfNeeded(previousBundleId: previousBundleId, currentBundleId: bundleId)
            }
        }

        let pinnedWindowId = try resolvePinnedWindowId(
            explicitWindowId: explicitWindowId,
            bundleId: bundleId,
            refId: refId
        )
        let targetElement: AXUIElement?
        let point: CGPoint

        if let refId {
            guard let element = driver.resolveElement(bundleId: bundleId, refId: refId) else {
                throw HelperError(
                    code: .notFound,
                    message: "element '\(refId)' not found in '\(bundleId)'"
                )
            }
            try driver.verifyElementWindowScope(
                bundleId: bundleId,
                element: element,
                windowId: pinnedWindowId
            )
            guard let elementPoint = driver.elementCenter(element) else {
                throw HelperError(
                    code: .notFound,
                    message: "could not determine scroll coordinates for element '\(refId)'"
                )
            }
            targetElement = element
            point = elementPoint
            _ = try driver.activateApp(bundleId: bundleId)
            try driver.verifyCoordinateScope(
                bundleId: bundleId,
                point: elementPoint,
                windowId: pinnedWindowId
            )
        } else {
            targetElement = nil
            _ = try driver.activateApp(bundleId: bundleId)
            if let xValue, let yValue, xValue.isFinite, yValue.isFinite {
                let explicitPoint = CGPoint(x: xValue, y: yValue)
                try driver.verifyCoordinateScope(
                    bundleId: bundleId,
                    point: explicitPoint,
                    windowId: pinnedWindowId
                )
                point = explicitPoint
            } else if let centerPoint = driver.focusedWindowCenter(bundleId: bundleId) {
                try driver.verifyCoordinateScope(
                    bundleId: bundleId,
                    point: centerPoint,
                    windowId: pinnedWindowId
                )
                point = centerPoint
            } else {
                throw HelperError(
                    code: .outOfScope,
                    message: "could not determine in-scope scroll coordinates for '\(bundleId)'"
                )
            }
        }

        let focusGuard = try makeFocusGuard(
            bundleId: bundleId,
            pinnedWindowId: pinnedWindowId,
            verifyCoordinates: true
        )
        let baseline = driver.captureVerificationSnapshot(
            bundleId: bundleId,
            targetElement: targetElement
        )
        try InputDriver.scroll(
            at: point,
            deltaX: deltaX,
            deltaY: deltaY,
            eventPoster: eventPoster,
            focusGuard: focusGuard
        )

        let verified = PostActionVerifier.waitForChange(baseline: baseline) {
            driver.captureVerificationSnapshot(bundleId: bundleId, targetElement: targetElement)
        }

        let summary = "scrolled (\(Int(deltaX.rounded())), \(Int(deltaY.rounded()))) in \(bundleId)"
        return try JSONValue.fromEncodable(
            ActionResult(performed: true, verified: verified, summary: summary)
        )
    }

    private func optionalWindowId(_ params: JSONValue) throws -> CGWindowID? {
        guard let dictionary = params.objectValue, let rawValue = dictionary["windowId"] else {
            return nil
        }
        if case .null = rawValue {
            return nil
        }
        guard let intValue = params.int(forKey: "windowId"),
              intValue > 0,
              let windowId = UInt32(exactly: intValue) else {
            throw HelperError(
                code: .invalidParams,
                message: "windowId must be a positive 32-bit unsigned integer"
            )
        }
        return CGWindowID(windowId)
    }

    private func resolvePinnedWindowId(
        explicitWindowId: CGWindowID?,
        bundleId: String,
        refId: String? = nil
    ) throws -> CGWindowID? {
        let cachedWindowId = driver.pinnedWindowId(for: bundleId)
        if refId != nil,
           let explicitWindowId,
           let cachedWindowId,
           explicitWindowId != cachedWindowId {
            throw HelperError(
                code: .outOfScope,
                message: "windowId \(explicitWindowId) does not match captured windowId \(cachedWindowId) for '\(bundleId)'"
            )
        }
        return explicitWindowId ?? cachedWindowId
    }

    private func makeFocusGuard(
        bundleId: String,
        pinnedWindowId: CGWindowID?,
        verifyCoordinates: Bool = false
    ) throws -> InputFocusGuard {
        guard let targetApp = driver.resolveAppHandle(bundleId: bundleId) else {
            throw HelperError(
                code: .notFound,
                message: "running application not found for bundleId '\(bundleId)'"
            )
        }
        let pidProvider: @Sendable () -> pid_t? = frontmostPidProvider ?? { [driver] in
            driver.currentFrontmostPid()
        }
        let windowProvider: @Sendable () -> CGWindowID? = frontmostWindowProvider ?? { [driver] in
            driver.currentFrontmostWindowId()
        }
        let bundleProvider: @Sendable (pid_t) -> String? = frontmostBundleIdProvider ?? { [driver] pid in
            driver.resolveBundleId(for: pid)
        }
        let coordinateVerifier: (@Sendable (CGPoint) throws -> Void)?
        if verifyCoordinates {
            coordinateVerifier = { [driver] point in
                try driver.verifyCoordinateScope(
                    bundleId: bundleId,
                    point: point,
                    windowId: pinnedWindowId
                )
            }
        } else {
            coordinateVerifier = nil
        }
        return InputFocusGuard(
            targetBundleId: targetApp.bundleId,
            targetPid: targetApp.processIdentifier,
            pinnedWindowId: pinnedWindowId,
            frontmostPidProvider: pidProvider,
            frontmostWindowProvider: windowProvider,
            bundleIdForPidProvider: bundleProvider,
            coordinateScopeVerifier: coordinateVerifier
        )
    }

    private func requiredString(_ params: JSONValue, key: String) throws -> String {
        guard let raw = params.string(forKey: key) else {
            throw HelperError(code: .invalidParams, message: "\(key) is required")
        }
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            throw HelperError(code: .invalidParams, message: "\(key) must not be empty")
        }
        return trimmed
    }
}

public final class ParentWatchdog: @unchecked Sendable {
    private let lock = NSLock()
    private var source: DispatchSourceProcess?
    private var triggered = false

    private init(source: DispatchSourceProcess) {
        self.source = source
    }

    @discardableResult
    public static func start(
        parentPidProvider: @escaping @Sendable () -> pid_t = { getppid() },
        queue: DispatchQueue = DispatchQueue.global(),
        onParentExit: @escaping @Sendable () -> Void
    ) -> ParentWatchdog? {
        let initialPid = parentPidProvider()
        if initialPid <= 1 {
            onParentExit()
            return nil
        }

        let source = DispatchSource.makeProcessSource(
            identifier: initialPid,
            eventMask: .exit,
            queue: queue
        )
        let watchdog = ParentWatchdog(source: source)
        source.setEventHandler {
            watchdog.fireOnce(onParentExit)
        }
        source.resume()

        if parentPidProvider() <= 1 {
            watchdog.cancel()
            watchdog.fireOnce(onParentExit)
            return nil
        }
        return watchdog
    }

    public func cancel() {
        lock.lock()
        let activeSource = source
        source = nil
        lock.unlock()
        activeSource?.cancel()
    }

    private func fireOnce(_ callback: @Sendable () -> Void) {
        lock.lock()
        let shouldFire = !triggered
        triggered = true
        let activeSource = source
        source = nil
        lock.unlock()
        activeSource?.cancel()
        if shouldFire {
            callback()
        }
    }
}

public final class UnixSocketServer: @unchecked Sendable {
    public typealias RequestHandler = @Sendable (RPCRequest) async -> RPCResponse

    private static let maxLineBytes = 8 * 1024 * 1024

    public let socketPath: String
    private let expectedToken: String
    private let allowUnsignedPeer: Bool
    private let handler: RequestHandler
    private let onAuthenticatedClientDisconnect: (@Sendable () -> Void)?

    private let stateLock = NSLock()
    private var listenFD: Int32 = -1
    private var isStopped = false

    private let acceptQueue = DispatchQueue(label: "com.agentflow.desk.computer-use.accept")
    private let connectionQueue = DispatchQueue(
        label: "com.agentflow.desk.computer-use.connections",
        attributes: .concurrent
    )

    public init(
        socketPath: String,
        expectedToken: String,
        allowUnsignedPeer: Bool,
        onAuthenticatedClientDisconnect: (@Sendable () -> Void)? = nil,
        handler: @escaping RequestHandler
    ) {
        self.socketPath = socketPath
        self.expectedToken = expectedToken
        self.allowUnsignedPeer = allowUnsignedPeer
        self.onAuthenticatedClientDisconnect = onAuthenticatedClientDisconnect
        self.handler = handler
    }

    public convenience init(
        socketPath: String,
        expectedToken: String,
        allowUnsignedPeer: Bool,
        dispatcher: RPCDispatcher = RPCDispatcher(),
        onAuthenticatedClientDisconnect: (@Sendable () -> Void)? = nil
    ) {
        self.init(
            socketPath: socketPath,
            expectedToken: expectedToken,
            allowUnsignedPeer: allowUnsignedPeer,
            onAuthenticatedClientDisconnect: onAuthenticatedClientDisconnect
        ) { request in
            await dispatcher.dispatch(request)
        }
    }

    public static func validateSocketParentDirectory(for socketPath: String) throws {
        let address = sockaddr_un()
        let maxPathLen = MemoryLayout.size(ofValue: address.sun_path)
        guard socketPath.utf8.count > 0 && socketPath.utf8.count < maxPathLen else {
            throw HelperError(
                code: .invalidParams,
                message: "socket path length must be between 1 and \(maxPathLen - 1) bytes"
            )
        }

        let parentPath = (socketPath as NSString).deletingLastPathComponent
        guard !parentPath.isEmpty else {
            throw HelperError(code: .invalidParams, message: "socket path has no parent directory")
        }

        let fileManager = FileManager.default
        if !fileManager.fileExists(atPath: parentPath) {
            do {
                try fileManager.createDirectory(
                    atPath: parentPath,
                    withIntermediateDirectories: true,
                    attributes: [.posixPermissions: 0o700]
                )
            } catch {
                throw HelperError(
                    code: .internalError,
                    message: "failed to create socket parent directory: \(error.localizedDescription)"
                )
            }
        }

        var fileStat = stat()
        guard stat(parentPath, &fileStat) == 0 else {
            throw HelperError(code: .internalError, message: "failed to stat socket parent directory")
        }
        guard (fileStat.st_mode & S_IFMT) == S_IFDIR else {
            throw HelperError(code: .invalidParams, message: "socket parent path is not a directory")
        }
        guard fileStat.st_uid == getuid() else {
            throw HelperError(
                code: .permissionDenied,
                message: "socket parent directory must be owned by the current user"
            )
        }
        guard (fileStat.st_mode & 0o077) == 0 else {
            throw HelperError(
                code: .permissionDenied,
                message: "socket parent directory must have 0700 owner-only permissions"
            )
        }
    }

    public func start() throws {
        try Self.validateSocketParentDirectory(for: socketPath)

        _ = unlink(socketPath)

        let fd = socket(AF_UNIX, SOCK_STREAM, 0)
        guard fd >= 0 else {
            throw HelperError(code: .internalError, message: "socket() failed with errno \(errno)")
        }

        Self.configureNoSigPipe(fd)

        var address = sockaddr_un()
        address.sun_family = sa_family_t(AF_UNIX)
        let pathBytes = Array(socketPath.utf8)
        withUnsafeMutablePointer(to: &address.sun_path) { pointer in
            pointer.withMemoryRebound(to: UInt8.self, capacity: pathBytes.count + 1) { dest in
                for index in 0..<pathBytes.count {
                    dest[index] = pathBytes[index]
                }
                dest[pathBytes.count] = 0
            }
        }

        let bindResult = withUnsafePointer(to: &address) { pointer in
            pointer.withMemoryRebound(to: sockaddr.self, capacity: 1) { sockPtr in
                Darwin.bind(fd, sockPtr, socklen_t(MemoryLayout<sockaddr_un>.size))
            }
        }
        guard bindResult == 0 else {
            let bindErrno = errno
            close(fd)
            throw HelperError(code: .internalError, message: "bind() failed with errno \(bindErrno)")
        }

        guard chmod(socketPath, 0o600) == 0 else {
            let chmodErrno = errno
            close(fd)
            _ = unlink(socketPath)
            throw HelperError(code: .internalError, message: "chmod() failed with errno \(chmodErrno)")
        }

        guard listen(fd, 16) == 0 else {
            let listenErrno = errno
            close(fd)
            _ = unlink(socketPath)
            throw HelperError(code: .internalError, message: "listen() failed with errno \(listenErrno)")
        }

        stateLock.lock()
        listenFD = fd
        isStopped = false
        stateLock.unlock()

        acceptQueue.async { [weak self] in
            self?.runAcceptLoop(listenFD: fd)
        }
    }

    public func stop() {
        stateLock.lock()
        let fd = listenFD
        listenFD = -1
        let alreadyStopped = isStopped
        isStopped = true
        stateLock.unlock()

        if fd >= 0 {
            _ = Darwin.shutdown(fd, SHUT_RDWR)
            close(fd)
        }
        if !alreadyStopped {
            _ = unlink(socketPath)
        }
    }

    private func runAcceptLoop(listenFD: Int32) {
        while true {
            stateLock.lock()
            let stopped = isStopped
            stateLock.unlock()
            if stopped {
                break
            }

            let clientFD = accept(listenFD, nil, nil)
            if clientFD < 0 {
                if errno == EINTR {
                    continue
                }
                break
            }

            Self.configureNoSigPipe(clientFD)
            connectionQueue.async { [weak self] in
                self?.handleConnection(clientFD: clientFD)
            }
        }
    }

    private func handleConnection(clientFD: Int32) {
        var authenticated = false
        defer {
            close(clientFD)
            if authenticated {
                stateLock.lock()
                let stopped = isStopped
                stateLock.unlock()
                if !stopped {
                    onAuthenticatedClientDisconnect?()
                }
            }
        }

        let reader = SocketLineReader(fd: clientFD, maxLineBytes: Self.maxLineBytes)
        guard let authLine = reader.readLine() else {
            return
        }

        guard PeerAuth.verifyPeer(socketFD: clientFD, allowUnsignedPeer: allowUnsignedPeer) else {
            writeJSONLine(
                AuthHandshakeResponse.unauthorized(message: "unauthorized peer"),
                to: clientFD
            )
            return
        }

        guard let authRequest = try? WireCodec.decode(AuthHandshakeRequest.self, from: authLine) else {
            writeJSONLine(
                AuthHandshakeResponse.unauthorized(message: "invalid auth handshake"),
                to: clientFD
            )
            return
        }

        guard PeerAuth.constantTimeEquals(authRequest.auth, expectedToken) else {
            writeJSONLine(
                AuthHandshakeResponse.unauthorized(message: "invalid auth token"),
                to: clientFD
            )
            return
        }

        guard writeJSONLine(AuthHandshakeResponse.readyResponse(), to: clientFD) else {
            return
        }
        authenticated = true

        while true {
            stateLock.lock()
            let stopped = isStopped
            stateLock.unlock()
            if stopped {
                break
            }

            guard let lineData = reader.readLine() else {
                break
            }
            if lineData.isEmpty {
                continue
            }

            let response: RPCResponse
            do {
                let request = try WireCodec.decode(RPCRequest.self, from: lineData)
                response = executeSynchronously {
                    await self.handler(request)
                }
            } catch {
                response = .failure(
                    id: "",
                    code: .invalidParams,
                    message: "invalid RPC request JSON"
                )
            }

            if !writeJSONLine(response, to: clientFD) {
                break
            }
        }
    }

    private func executeSynchronously<T: Sendable>(
        _ operation: @escaping @Sendable () async -> T
    ) -> T {
        let semaphore = DispatchSemaphore(value: 0)
        let box = ResultBox<T>()
        Task {
            let value = await operation()
            box.store(value)
            semaphore.signal()
        }
        semaphore.wait()
        return box.load()
    }

    @discardableResult
    private func writeJSONLine<T: Encodable>(_ value: T, to fd: Int32) -> Bool {
        guard let data = try? WireCodec.encodeLine(value) else {
            return false
        }
        return Self.writeAll(data, to: fd)
    }

    private static func writeAll(_ data: Data, to fd: Int32) -> Bool {
        data.withUnsafeBytes { rawBuffer in
            guard let baseAddress = rawBuffer.baseAddress else {
                return true
            }
            var totalWritten = 0
            while totalWritten < rawBuffer.count {
                let written = Darwin.write(
                    fd,
                    baseAddress.advanced(by: totalWritten),
                    rawBuffer.count - totalWritten
                )
                if written < 0 {
                    if errno == EINTR {
                        continue
                    }
                    return false
                }
                if written == 0 {
                    return false
                }
                totalWritten += written
            }
            return true
        }
    }

    private static func configureNoSigPipe(_ fd: Int32) {
        var one: Int32 = 1
        _ = setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &one, socklen_t(MemoryLayout<Int32>.size))
    }
}

private final class ResultBox<T: Sendable>: @unchecked Sendable {
    private let lock = NSLock()
    private var value: T?

    func store(_ newValue: T) {
        lock.lock()
        value = newValue
        lock.unlock()
    }

    func load() -> T {
        lock.lock()
        defer { lock.unlock() }
        return value!
    }
}

private final class SocketLineReader {
    private let fd: Int32
    private let maxLineBytes: Int
    private var buffer = Data()

    init(fd: Int32, maxLineBytes: Int) {
        self.fd = fd
        self.maxLineBytes = maxLineBytes
    }

    func readLine() -> Data? {
        while true {
            if let newlineIndex = buffer.firstIndex(of: 0x0A) {
                var line = buffer.prefix(upTo: newlineIndex)
                if line.last == 0x0D {
                    line = line.dropLast()
                }
                let result = Data(line)
                buffer.removeSubrange(buffer.startIndex...newlineIndex)
                return result
            }

            if buffer.count > maxLineBytes {
                return nil
            }

            var chunk = [UInt8](repeating: 0, count: 4096)
            let bytesRead = Darwin.read(fd, &chunk, chunk.count)
            if bytesRead < 0 {
                if errno == EINTR {
                    continue
                }
                return nil
            }
            if bytesRead == 0 {
                if buffer.isEmpty {
                    return nil
                }
                let remainder = buffer
                buffer.removeAll(keepingCapacity: false)
                return remainder
            }
            buffer.append(contentsOf: chunk[0..<bytesRead])
        }
    }
}
