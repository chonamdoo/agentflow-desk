import Foundation
import XCTest
@testable import AgentFlowComputerUseCore

final class ProtocolTests: XCTestCase {
    func testAuthHandshakeRoundtrip() throws {
        let request = AuthHandshakeRequest(auth: "token-123")
        let requestLine = try WireCodec.encodeLine(request)
        XCTAssertEqual(requestLine.last, 0x0A)
        let decodedRequest = try WireCodec.decode(
            AuthHandshakeRequest.self,
            from: requestLine.dropLast()
        )
        XCTAssertEqual(decodedRequest, request)

        let ready = AuthHandshakeResponse.readyResponse()
        let readyData = try WireCodec.encode(ready)
        let decodedReady = try WireCodec.decode(AuthHandshakeResponse.self, from: readyData)
        XCTAssertTrue(decodedReady.ok)
        XCTAssertEqual(decodedReady.ready, true)
        XCTAssertNil(decodedReady.error)

        let denied = AuthHandshakeResponse.unauthorized()
        let deniedData = try WireCodec.encode(denied)
        let decodedDenied = try WireCodec.decode(AuthHandshakeResponse.self, from: deniedData)
        XCTAssertFalse(decodedDenied.ok)
        XCTAssertNil(decodedDenied.ready)
        XCTAssertEqual(decodedDenied.error?.code, .unauthorized)
        XCTAssertEqual(decodedDenied.error?.message, "invalid auth token")
    }

    func testRPCRequestAndResponseRoundtrip() throws {
        let request = RPCRequest(
            id: "req-1",
            method: "click",
            params: .object([
                "bundleId": .string("com.apple.TextEdit"),
                "refId": .string("n4"),
                "doubleClick": .bool(true),
                "x": .double(120.5),
                "y": .int(88)
            ])
        )
        let encodedLine = try WireCodec.encodeLine(request)
        let body = Data(encodedLine.dropLast())
        XCTAssertFalse(body.contains(0x0A))
        let decoded = try WireCodec.decode(RPCRequest.self, from: body)
        XCTAssertEqual(decoded, request)
        XCTAssertEqual(decoded.params.double(forKey: "x"), 120.5)
        XCTAssertEqual(decoded.params.double(forKey: "y"), 88.0)

        let omittedParamsJSON = Data(#"{"id":"req-2","method":"ping"}"#.utf8)
        let decodedNoParams = try WireCodec.decode(RPCRequest.self, from: omittedParamsJSON)
        XCTAssertEqual(decodedNoParams.id, "req-2")
        XCTAssertEqual(decodedNoParams.method, "ping")
        XCTAssertEqual(decodedNoParams.params, .object([:]))

        let resultValue = try JSONValue.fromEncodable(PingResult())
        let response = RPCResponse.success(id: "req-2", result: resultValue)
        let encodedResp = try WireCodec.encode(response)
        let decodedResp = try WireCodec.decode(RPCResponse.self, from: encodedResp)
        XCTAssertEqual(decodedResp, response)
        XCTAssertEqual(decodedResp.result?.bool(forKey: "pong"), true)
        XCTAssertEqual(decodedResp.result?.string(forKey: "version"), "0.1.0")
    }

    func testAllRPCErrorCodesSerializeExactWireStrings() throws {
        let expectedCodes: [(RPCErrorCode, String)] = [
            (.unauthorized, "unauthorized"),
            (.permissionDenied, "permission_denied"),
            (.screenLocked, "screen_locked"),
            (.blockedApp, "blocked_app"),
            (.blockedShortcut, "blocked_shortcut"),
            (.outOfScope, "out_of_scope"),
            (.activationFailed, "activation_failed"),
            (.notFound, "not_found"),
            (.invalidParams, "invalid_params"),
            (.timeout, "timeout"),
            (.internalError, "internal_error")
        ]

        for (code, wireString) in expectedCodes {
            let response = RPCResponse.failure(id: "err", code: code, message: "failure")
            let data = try WireCodec.encode(response)
            let json = try XCTUnwrap(String(data: data, encoding: .utf8))
            XCTAssertTrue(json.contains("\"\(wireString)\""), json)
            let decoded = try WireCodec.decode(RPCResponse.self, from: data)
            XCTAssertEqual(decoded.error?.code, code)
        }
    }

    func testAppStateResultWireShape() throws {
        let node = AccessibilityNode(
            refId: "n1",
            role: "AXSecureTextField",
            title: "Password",
            value: "[redacted]",
            x: 10,
            y: 20,
            width: 200,
            height: 28,
            enabled: true,
            focused: true,
            redacted: true,
            depth: 2
        )
        let state = AppStateResult(
            bundleId: "com.apple.TextEdit",
            appName: "TextEdit",
            windowTitle: "Doc",
            sessionLocked: false,
            nodes: [node],
            screenshotPngBase64: "iVBORw0KGgo=",
            windowId: 101
        )
        let data = try WireCodec.encode(state)
        let decoded = try WireCodec.decode(AppStateResult.self, from: data)
        XCTAssertEqual(decoded, state)
        XCTAssertEqual(decoded.windowId, 101)
    }

    func testPermissionPaneURLs() {
        XCTAssertTrue(
            PermissionPane.accessibility.systemSettingsURLString.contains("Privacy_Accessibility")
        )
        XCTAssertTrue(
            PermissionPane.screenRecording.systemSettingsURLString.contains("Privacy_ScreenCapture")
        )
    }
}
