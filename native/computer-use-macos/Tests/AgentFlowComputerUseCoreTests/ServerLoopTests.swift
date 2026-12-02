import ApplicationServices
import CoreGraphics
import Darwin
import Foundation
import XCTest
@testable import AgentFlowComputerUseCore

final class ServerLoopTests: XCTestCase {
    private func makePrivateSocketDirectory() throws -> URL {
        let shortId = String(UUID().uuidString.prefix(8))
        let dir = URL(fileURLWithPath: "/tmp/afcu-\(shortId)")
        try FileManager.default.createDirectory(
            at: dir,
            withIntermediateDirectories: true,
            attributes: [.posixPermissions: 0o700]
        )
        return dir
    }

    private func connectUnixSocket(path: String) throws -> Int32 {
        let fd = socket(AF_UNIX, SOCK_STREAM, 0)
        XCTAssertGreaterThanOrEqual(fd, 0)

        var address = sockaddr_un()
        address.sun_family = sa_family_t(AF_UNIX)
        let bytes = Array(path.utf8)
        withUnsafeMutablePointer(to: &address.sun_path) { pointer in
            pointer.withMemoryRebound(to: UInt8.self, capacity: bytes.count + 1) { dest in
                for index in 0..<bytes.count {
                    dest[index] = bytes[index]
                }
                dest[bytes.count] = 0
            }
        }

        let result = withUnsafePointer(to: &address) { pointer in
            pointer.withMemoryRebound(to: sockaddr.self, capacity: 1) { sockPtr in
                Darwin.connect(fd, sockPtr, socklen_t(MemoryLayout<sockaddr_un>.size))
            }
        }
        guard result == 0 else {
            let err = errno
            close(fd)
            throw NSError(domain: NSPOSIXErrorDomain, code: Int(err))
        }
        return fd
    }

    private func sendLine(_ line: String, fd: Int32) throws {
        let data = Data((line + "\n").utf8)
        let ok = data.withUnsafeBytes { rawBuffer -> Bool in
            guard let base = rawBuffer.baseAddress else { return true }
            var writtenTotal = 0
            while writtenTotal < rawBuffer.count {
                let written = Darwin.write(
                    fd,
                    base.advanced(by: writtenTotal),
                    rawBuffer.count - writtenTotal
                )
                if written <= 0 {
                    return false
                }
                writtenTotal += written
            }
            return true
        }
        XCTAssertTrue(ok)
    }

    private func readLine(fd: Int32) -> Data? {
        var collected = Data()
        var byte: UInt8 = 0
        while true {
            let count = Darwin.read(fd, &byte, 1)
            if count <= 0 {
                return collected.isEmpty ? nil : collected
            }
            if byte == 0x0A {
                return collected
            }
            collected.append(byte)
        }
    }

    func testRejectsInvalidTokenAndClosesConnection() throws {
        let dir = try makePrivateSocketDirectory()
        defer { try? FileManager.default.removeItem(at: dir) }

        let socketPath = dir.appendingPathComponent("provider.sock").path
        let server = UnixSocketServer(
            socketPath: socketPath,
            expectedToken: "expected-secret-token",
            allowUnsignedPeer: true
        )
        try server.start()
        defer { server.stop() }

        let fd = try connectUnixSocket(path: socketPath)
        defer { close(fd) }

        try sendLine(#"{"auth":"wrong-token"}"#, fd: fd)
        let responseData = try XCTUnwrap(readLine(fd: fd))
        let response = try WireCodec.decode(AuthHandshakeResponse.self, from: responseData)
        XCTAssertFalse(response.ok)
        XCTAssertEqual(response.error?.code, .unauthorized)
        XCTAssertEqual(response.error?.message, "invalid auth token")

        XCTAssertNil(readLine(fd: fd))
    }

    func testEndToEndHandshakePingPermissionsStatusAndSafetyRejections() throws {
        let dir = try makePrivateSocketDirectory()
        defer { try? FileManager.default.removeItem(at: dir) }

        let socketPath = dir.appendingPathComponent("provider.sock").path
        let token = UUID().uuidString
        let server = UnixSocketServer(
            socketPath: socketPath,
            expectedToken: token,
            allowUnsignedPeer: true
        )
        try server.start()

        var sockStat = stat()
        XCTAssertEqual(stat(socketPath, &sockStat), 0)
        XCTAssertEqual(sockStat.st_mode & 0o777, 0o600)

        let fd = try connectUnixSocket(path: socketPath)
        defer { close(fd) }

        let authPayload = try WireCodec.encodeString(AuthHandshakeRequest(auth: token))
        try sendLine(authPayload, fd: fd)
        let authLine = try XCTUnwrap(readLine(fd: fd))
        let authResponse = try WireCodec.decode(AuthHandshakeResponse.self, from: authLine)
        XCTAssertTrue(authResponse.ok)
        XCTAssertEqual(authResponse.ready, true)

        try sendLine(#"{"id":"1","method":"ping","params":{}}"#, fd: fd)
        let pingResp = try WireCodec.decode(
            RPCResponse.self,
            from: try XCTUnwrap(readLine(fd: fd))
        )
        XCTAssertEqual(pingResp.id, "1")
        XCTAssertTrue(pingResp.ok)
        XCTAssertEqual(pingResp.result?.bool(forKey: "pong"), true)
        XCTAssertEqual(pingResp.result?.string(forKey: "version"), "0.1.0")

        try sendLine(#"{"id":"2","method":"permissions_status","params":{}}"#, fd: fd)
        let permResp = try WireCodec.decode(
            RPCResponse.self,
            from: try XCTUnwrap(readLine(fd: fd))
        )
        XCTAssertEqual(permResp.id, "2")
        XCTAssertTrue(permResp.ok)
        XCTAssertEqual(permResp.result?.string(forKey: "platform"), "macos")
        XCTAssertNotNil(permResp.result?.bool(forKey: "accessibility"))
        XCTAssertNotNil(permResp.result?.bool(forKey: "screenRecording"))
        XCTAssertNotNil(permResp.result?.bool(forKey: "sessionLocked"))

        try sendLine(
            #"{"id":"3","method":"get_app_state","params":{"bundleId":"com.1password.1password"}}"#,
            fd: fd
        )
        let blockedReadResp = try WireCodec.decode(
            RPCResponse.self,
            from: try XCTUnwrap(readLine(fd: fd))
        )
        XCTAssertEqual(blockedReadResp.id, "3")
        XCTAssertFalse(blockedReadResp.ok)
        XCTAssertEqual(blockedReadResp.error?.code, .blockedApp)

        try sendLine(
            #"{"id":"4","method":"click","params":{"bundleId":"com.apple.keychainaccess","x":10,"y":10}}"#,
            fd: fd
        )
        let blockedWriteResp = try WireCodec.decode(
            RPCResponse.self,
            from: try XCTUnwrap(readLine(fd: fd))
        )
        XCTAssertEqual(blockedWriteResp.id, "4")
        XCTAssertFalse(blockedWriteResp.ok)
        XCTAssertEqual(blockedWriteResp.error?.code, .blockedApp)

        try sendLine(
            #"{"id":"5","method":"press_key","params":{"bundleId":"com.apple.TextEdit","key":"q","modifiers":["cmd"]}}"#,
            fd: fd
        )
        let blockedShortcutResp = try WireCodec.decode(
            RPCResponse.self,
            from: try XCTUnwrap(readLine(fd: fd))
        )
        XCTAssertEqual(blockedShortcutResp.id, "5")
        XCTAssertFalse(blockedShortcutResp.ok)
        XCTAssertEqual(blockedShortcutResp.error?.code, .blockedShortcut)

        try sendLine(#"{"id":"6","method":"nonexistent_method","params":{}}"#, fd: fd)
        let notFoundResp = try WireCodec.decode(
            RPCResponse.self,
            from: try XCTUnwrap(readLine(fd: fd))
        )
        XCTAssertEqual(notFoundResp.id, "6")
        XCTAssertFalse(notFoundResp.ok)
        XCTAssertEqual(notFoundResp.error?.code, .notFound)

        try sendLine("not-valid-json", fd: fd)
        let malformedResp = try WireCodec.decode(
            RPCResponse.self,
            from: try XCTUnwrap(readLine(fd: fd))
        )
        XCTAssertFalse(malformedResp.ok)
        XCTAssertEqual(malformedResp.error?.code, .invalidParams)

        try sendLine(#"{"id":"7","method":"ping"}"#, fd: fd)
        let recoveryPing = try WireCodec.decode(
            RPCResponse.self,
            from: try XCTUnwrap(readLine(fd: fd))
        )
        XCTAssertEqual(recoveryPing.id, "7")
        XCTAssertTrue(recoveryPing.ok)

        server.stop()
        XCTAssertFalse(FileManager.default.fileExists(atPath: socketPath))
    }

    func testStaleRefIdRejectsInsteadOfFallingBackToCoordinates() throws {
        let dir = try makePrivateSocketDirectory()
        defer { try? FileManager.default.removeItem(at: dir) }

        let socketPath = dir.appendingPathComponent("provider.sock").path
        let token = UUID().uuidString
        let driver = AccessibilityDriver(
            isTrustedProvider: { true },
            isSessionLockedProvider: { false }
        )
        let dispatcher = RPCDispatcher(driver: driver)
        let server = UnixSocketServer(
            socketPath: socketPath,
            expectedToken: token,
            allowUnsignedPeer: true,
            dispatcher: dispatcher
        )
        try server.start()
        defer { server.stop() }

        let fd = try connectUnixSocket(path: socketPath)
        defer { close(fd) }

        let authPayload = try WireCodec.encodeString(AuthHandshakeRequest(auth: token))
        try sendLine(authPayload, fd: fd)
        _ = try XCTUnwrap(readLine(fd: fd))

        try sendLine(
            #"{"id":"c1","method":"click","params":{"bundleId":"com.apple.TextEdit","refId":"stale-n99","x":120,"y":140}}"#,
            fd: fd
        )
        let clickResp = try WireCodec.decode(
            RPCResponse.self,
            from: try XCTUnwrap(readLine(fd: fd))
        )
        XCTAssertEqual(clickResp.id, "c1")
        XCTAssertFalse(clickResp.ok)
        XCTAssertEqual(clickResp.error?.code, .notFound)

        try sendLine(
            #"{"id":"s1","method":"scroll","params":{"bundleId":"com.apple.TextEdit","refId":"stale-n99","x":120,"y":140,"deltaX":0,"deltaY":-20}}"#,
            fd: fd
        )
        let scrollResp = try WireCodec.decode(
            RPCResponse.self,
            from: try XCTUnwrap(readLine(fd: fd))
        )
        XCTAssertEqual(scrollResp.id, "s1")
        XCTAssertFalse(scrollResp.ok)
        XCTAssertEqual(scrollResp.error?.code, .notFound)

        try sendLine(
            #"{"id":"h1","method":"click","params":{"bundleId":"com.apple.Terminal","x":10,"y":10}}"#,
            fd: fd
        )
        let terminalResp = try WireCodec.decode(
            RPCResponse.self,
            from: try XCTUnwrap(readLine(fd: fd))
        )
        XCTAssertFalse(terminalResp.ok)
        XCTAssertEqual(terminalResp.error?.code, .blockedApp)

        try sendLine(
            #"{"id":"h2","method":"press_key","params":{"bundleId":"com.apple.TextEdit","key":"q","modifiers":["cmd","opt","shift"]}}"#,
            fd: fd
        )
        let supersetShortcutResp = try WireCodec.decode(
            RPCResponse.self,
            from: try XCTUnwrap(readLine(fd: fd))
        )
        XCTAssertFalse(supersetShortcutResp.ok)
        XCTAssertEqual(supersetShortcutResp.error?.code, .blockedShortcut)
    }

    func testAuthenticatedClientDisconnectTriggersCleanupCallbackOnlyAfterAuth() throws {
        let dir = try makePrivateSocketDirectory()
        defer { try? FileManager.default.removeItem(at: dir) }

        let socketPath = dir.appendingPathComponent("provider.sock").path
        let token = UUID().uuidString
        let disconnected = expectation(description: "authenticated client disconnect callback")

        let server = UnixSocketServer(
            socketPath: socketPath,
            expectedToken: token,
            allowUnsignedPeer: true,
            onAuthenticatedClientDisconnect: {
                disconnected.fulfill()
            }
        )
        try server.start()
        defer { server.stop() }

        let badFD = try connectUnixSocket(path: socketPath)
        try sendLine(#"{"auth":"bad-token"}"#, fd: badFD)
        _ = readLine(fd: badFD)
        close(badFD)

        let goodFD = try connectUnixSocket(path: socketPath)
        let authPayload = try WireCodec.encodeString(AuthHandshakeRequest(auth: token))
        try sendLine(authPayload, fd: goodFD)
        let authLine = try XCTUnwrap(readLine(fd: goodFD))
        let authResp = try WireCodec.decode(AuthHandshakeResponse.self, from: authLine)
        XCTAssertTrue(authResp.ok)
        close(goodFD)

        wait(for: [disconnected], timeout: 2.0)
    }

    func testCoordinateClickAndScrollRejectOutOfScopeHitTestBoundsAndNilTarget() async {
        let targetPid: pid_t = 4242
        let foreignPid: pid_t = 9999

        let mismatchDriver = AccessibilityDriver(
            isTrustedProvider: { true },
            isSessionLockedProvider: { false },
            runningAppProvider: { bundleId in
                AppHandle(bundleId: bundleId, processIdentifier: targetPid)
            },
            activateAppProvider: { _ in true },
            frontmostPidProvider: { targetPid },
            hitTestPidProvider: { _ in foreignPid },
            windowBoundsProvider: { _ in [CGRect(x: 0, y: 0, width: 800, height: 600)] },
            focusedWindowCenterProvider: { _ in nil }
        )
        let mismatchDispatcher = RPCDispatcher(driver: mismatchDriver)

        let hitMismatchClick = await mismatchDispatcher.dispatch(
            RPCRequest(
                id: "scope-1",
                method: "click",
                params: .object([
                    "bundleId": .string("com.apple.TextEdit"),
                    "x": .double(100),
                    "y": .double(100)
                ])
            )
        )
        XCTAssertFalse(hitMismatchClick.ok)
        XCTAssertEqual(hitMismatchClick.error?.code, .outOfScope)

        let nilTargetScroll = await mismatchDispatcher.dispatch(
            RPCRequest(
                id: "scope-2",
                method: "scroll",
                params: .object([
                    "bundleId": .string("com.apple.TextEdit"),
                    "deltaX": .double(0),
                    "deltaY": .double(-40)
                ])
            )
        )
        XCTAssertFalse(nilTargetScroll.ok)
        XCTAssertEqual(nilTargetScroll.error?.code, .outOfScope)

        let outsideBoundsDriver = AccessibilityDriver(
            isTrustedProvider: { true },
            isSessionLockedProvider: { false },
            runningAppProvider: { bundleId in
                AppHandle(bundleId: bundleId, processIdentifier: targetPid)
            },
            activateAppProvider: { _ in true },
            frontmostPidProvider: { targetPid },
            hitTestPidProvider: { _ in targetPid },
            windowBoundsProvider: { _ in [CGRect(x: 0, y: 0, width: 100, height: 100)] }
        )
        let outsideBoundsDispatcher = RPCDispatcher(driver: outsideBoundsDriver)

        let outOfBoundsClick = await outsideBoundsDispatcher.dispatch(
            RPCRequest(
                id: "scope-3",
                method: "click",
                params: .object([
                    "bundleId": .string("com.apple.TextEdit"),
                    "x": .double(500),
                    "y": .double(500)
                ])
            )
        )
        XCTAssertFalse(outOfBoundsClick.ok)
        XCTAssertEqual(outOfBoundsClick.error?.code, .outOfScope)
    }

    func testObscuredRefIdHIDClickAndScrollRejectOutOfScope() async {
        let targetPid: pid_t = 4242
        let overlappingForeignPid: pid_t = 7777
        let bundleId = "com.apple.TextEdit"

        let driver = AccessibilityDriver(
            isTrustedProvider: { true },
            isSessionLockedProvider: { false },
            runningAppProvider: { id in
                AppHandle(bundleId: id, processIdentifier: targetPid)
            },
            activateAppProvider: { _ in true },
            frontmostPidProvider: { targetPid },
            hitTestPidProvider: { _ in overlappingForeignPid },
            windowBoundsProvider: { _ in [CGRect(x: 0, y: 0, width: 800, height: 600)] },
            elementCenterProvider: { _ in CGPoint(x: 200, y: 200) },
            pressElementProvider: { _ in false }
        )
        let dummyElement = AXUIElementCreateApplication(getpid())
        driver.storeElementRefs(["n1": dummyElement], for: bundleId)
        let dispatcher = RPCDispatcher(driver: driver)

        let fallbackClick = await dispatcher.dispatch(
            RPCRequest(
                id: "ref-1",
                method: "click",
                params: .object([
                    "bundleId": .string(bundleId),
                    "refId": .string("n1")
                ])
            )
        )
        XCTAssertFalse(fallbackClick.ok)
        XCTAssertEqual(fallbackClick.error?.code, .outOfScope)

        let rightClick = await dispatcher.dispatch(
            RPCRequest(
                id: "ref-2",
                method: "click",
                params: .object([
                    "bundleId": .string(bundleId),
                    "refId": .string("n1"),
                    "button": .string("right")
                ])
            )
        )
        XCTAssertFalse(rightClick.ok)
        XCTAssertEqual(rightClick.error?.code, .outOfScope)

        let doubleClick = await dispatcher.dispatch(
            RPCRequest(
                id: "ref-3",
                method: "click",
                params: .object([
                    "bundleId": .string(bundleId),
                    "refId": .string("n1"),
                    "doubleClick": .bool(true)
                ])
            )
        )
        XCTAssertFalse(doubleClick.ok)
        XCTAssertEqual(doubleClick.error?.code, .outOfScope)

        let refScroll = await dispatcher.dispatch(
            RPCRequest(
                id: "ref-4",
                method: "scroll",
                params: .object([
                    "bundleId": .string(bundleId),
                    "refId": .string("n1"),
                    "deltaX": .double(0),
                    "deltaY": .double(-25)
                ])
            )
        )
        XCTAssertFalse(refScroll.ok)
        XCTAssertEqual(refScroll.error?.code, .outOfScope)
    }

    func testActivationFailureRejectsBeforeHIDInput() async {
        let targetPid: pid_t = 4242
        let otherPid: pid_t = 1111

        let activateFalseDriver = AccessibilityDriver(
            isTrustedProvider: { true },
            isSessionLockedProvider: { false },
            runningAppProvider: { bundleId in
                AppHandle(bundleId: bundleId, processIdentifier: targetPid)
            },
            activateAppProvider: { _ in false },
            frontmostPidProvider: { otherPid },
            activationTimeout: 0.05,
            activationPollInterval: 0.01
        )
        let activateFalseDispatcher = RPCDispatcher(driver: activateFalseDriver)

        let activateResp = await activateFalseDispatcher.dispatch(
            RPCRequest(
                id: "act-1",
                method: "activate_app",
                params: .object(["bundleId": .string("com.apple.TextEdit")])
            )
        )
        XCTAssertFalse(activateResp.ok)
        XCTAssertEqual(activateResp.error?.code, .activationFailed)

        let typeResp = await activateFalseDispatcher.dispatch(
            RPCRequest(
                id: "act-2",
                method: "type_text",
                params: .object([
                    "bundleId": .string("com.apple.TextEdit"),
                    "text": .string("hello")
                ])
            )
        )
        XCTAssertFalse(typeResp.ok)
        XCTAssertEqual(typeResp.error?.code, .activationFailed)

        let neverFrontmostDriver = AccessibilityDriver(
            isTrustedProvider: { true },
            isSessionLockedProvider: { false },
            runningAppProvider: { bundleId in
                AppHandle(bundleId: bundleId, processIdentifier: targetPid)
            },
            activateAppProvider: { _ in true },
            frontmostPidProvider: { otherPid },
            activationTimeout: 0.05,
            activationPollInterval: 0.01
        )
        let neverFrontmostDispatcher = RPCDispatcher(driver: neverFrontmostDriver)

        let pressResp = await neverFrontmostDispatcher.dispatch(
            RPCRequest(
                id: "act-3",
                method: "press_key",
                params: .object([
                    "bundleId": .string("com.apple.TextEdit"),
                    "key": .string("return")
                ])
            )
        )
        XCTAssertFalse(pressResp.ok)
        XCTAssertEqual(pressResp.error?.code, .activationFailed)
    }

    func testParentWatchdogHandlesInitPidAndWatchedProcessExit() throws {
        let immediateExit = expectation(description: "immediate exit when ppid is 1")
        let immediateWatchdog = ParentWatchdog.start(parentPidProvider: { 1 }) {
            immediateExit.fulfill()
        }
        XCTAssertNil(immediateWatchdog)
        wait(for: [immediateExit], timeout: 1.0)

        let child = Process()
        child.executableURL = URL(fileURLWithPath: "/bin/sleep")
        child.arguments = ["10"]
        try child.run()
        let childPid = child.processIdentifier

        let exitedExpectation = expectation(description: "watched process exit triggers callback")
        let watchdog = ParentWatchdog.start(parentPidProvider: { childPid }) {
            exitedExpectation.fulfill()
        }
        XCTAssertNotNil(watchdog)

        kill(childPid, SIGKILL)
        child.waitUntilExit()
        wait(for: [exitedExpectation], timeout: 2.0)
        watchdog?.cancel()
    }
}
