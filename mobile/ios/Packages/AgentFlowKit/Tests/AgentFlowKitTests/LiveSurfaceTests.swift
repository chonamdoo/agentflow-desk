@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

final class LiveSurfaceTests: XCTestCase {
    private func fixturesDir() -> URL {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 {
            url.deleteLastPathComponent()
        }
        return url.appendingPathComponent("design/fixtures/live-surface/v1", isDirectory: true)
    }

    private func loadData(_ filename: String) throws -> Data {
        try Data(contentsOf: fixturesDir().appendingPathComponent(filename))
    }

    private func loadObject(_ filename: String) throws -> [String: Any] {
        let data = try loadData(filename)
        return try XCTUnwrap(try JSONSerialization.jsonObject(with: data) as? [String: Any])
    }

    private func hexToData(_ hex: String) throws -> Data {
        var data = Data()
        var index = hex.startIndex
        while index < hex.endIndex {
            let next = hex.index(index, offsetBy: 2)
            let byte = try XCTUnwrap(UInt8(hex[index..<next], radix: 16))
            data.append(byte)
            index = next
        }
        return data
    }

    func testFixture05BinaryFrameHeaderAndPayloadBounds() throws {
        let root = try loadObject("05-binary-frame-header.json")
        XCTAssertEqual(root["headerLengthBytes"] as? Int, LiveSurfaceContract.frameHeaderLength)
        XCTAssertEqual(root["maxFrameBytes"] as? Int, LiveSurfaceContract.maxFrameBytes)

        let validHeaders = try XCTUnwrap(root["validHeaders"] as? [[String: Any]])
        for item in validHeaders {
            let name = try XCTUnwrap(item["name"] as? String)
            let hex = try XCTUnwrap(item["hex"] as? String)
            let expected = try XCTUnwrap(item["header"] as? [String: Any])
            let headerData = try hexToData(hex)
            guard case .success(let decoded) = LiveSurfaceFrameDecoder.decodeHeader(from: headerData) else {
                return XCTFail("expected valid header for \(name)")
            }
            XCTAssertEqual(Int(decoded.version), expected["version"] as? Int, name)
            XCTAssertEqual(decoded.codec.name, expected["codec"] as? String, name)
            XCTAssertEqual(Int(decoded.rotationDeg), expected["rotationDeg"] as? Int, name)
            XCTAssertEqual(decoded.generation, (expected["generation"] as? NSNumber)?.uint64Value, name)
            XCTAssertEqual(decoded.frameSeq, (expected["frameSeq"] as? NSNumber)?.uint64Value, name)
            XCTAssertEqual(decoded.timestampMs, (expected["timestampMs"] as? NSNumber)?.uint64Value, name)
            XCTAssertEqual(Int(decoded.width), expected["width"] as? Int, name)
            XCTAssertEqual(Int(decoded.height), expected["height"] as? Int, name)

            XCTAssertEqual(LiveSurfaceFrameDecoder.decodeFrame(from: headerData), .failure(.emptyPayload), name)
            var withPayload = headerData
            withPayload.append(contentsOf: [0xFF, 0xD8, 0xFF])
            guard case .success(let frame) = LiveSurfaceFrameDecoder.decodeFrame(from: withPayload) else {
                return XCTFail("expected valid frame for \(name)")
            }
            XCTAssertEqual(frame.payload, Data([0xFF, 0xD8, 0xFF]))
        }

        let invalidHeaders = try XCTUnwrap(root["invalidHeaders"] as? [[String: Any]])
        for item in invalidHeaders {
            let name = try XCTUnwrap(item["name"] as? String)
            let hex = try XCTUnwrap(item["hex"] as? String)
            guard case .failure = LiveSurfaceFrameDecoder.decodeHeader(from: try hexToData(hex)) else {
                return XCTFail("expected failure for \(name)")
            }
        }
    }

    func testFixture01RestAndTicketDecoding() throws {
        let root = try loadObject("01-rest-and-ticket.json")
        let listData = try JSONSerialization.data(withJSONObject: try XCTUnwrap(root["listResponse"]))
        let list = try JSONDecoder().decode(LiveSurfaceListResponse.self, from: listData)
        XCTAssertTrue(list.mobileSingleSurfaceEnforced)
        XCTAssertEqual(list.surfaces.count, 3)
        XCTAssertEqual(list.surfaces[0].kind, .android)
        XCTAssertTrue(list.surfaces[0].kind.supportsBackButton)
        XCTAssertEqual(list.surfaces[1].kind, .ios)
        XCTAssertFalse(list.surfaces[1].kind.supportsBackButton)
        XCTAssertEqual(list.surfaces[2].kind, .chrome)
        XCTAssertTrue(list.surfaces[2].kind.supportsBackButton)

        let ticketData = try JSONSerialization.data(withJSONObject: try XCTUnwrap(root["ticketResponse"]))
        let ticket = try JSONDecoder().decode(LiveSurfaceTicketResponse.self, from: ticketData)
        XCTAssertTrue(ticket.isValidScope)
        XCTAssertEqual(ticket.ttlSecs, LiveSurfaceContract.defaultTicketTTLSecs)

        let url = LiveSurfaceClient.makeWebSocketURL(
            baseURL: try XCTUnwrap(URL(string: "https://desk.tail.ts.net")),
            surfaceId: "surf-and-001",
            ticket: "lst_example"
        )
        XCTAssertEqual(url?.absoluteString, "wss://desk.tail.ts.net/ws/live-surface?surfaceId=surf-and-001&ticket=lst_example")
    }

    func testFixture02EventsAndInputValidation() throws {
        let root = try loadObject("02-ws-control-and-input.json")
        let serverEvents = try XCTUnwrap(root["serverEvents"] as? [[String: Any]])
        XCTAssertEqual(serverEvents.count, 7)
        for item in serverEvents {
            let name = try XCTUnwrap(item["name"] as? String)
            let data = try JSONSerialization.data(withJSONObject: try XCTUnwrap(item["event"]))
            let decoded = LiveSurfaceEventDecoder.decode(from: data)
            if case .unknown = decoded {
                XCTFail("failed to decode server event \(name)")
            }
        }

        XCTAssertNotNil(LiveSurfaceInputValidator.validateTap(point: .init(x: 1.2, y: 0.5), controlEpoch: 3, canControl: true))
        XCTAssertNotNil(LiveSurfaceInputValidator.validateTap(point: .init(x: 0.5, y: -0.05), controlEpoch: 3, canControl: true))
        XCTAssertEqual(
            LiveSurfaceInputValidator.validateTap(point: .init(x: 0.5, y: 0.5), controlEpoch: nil, canControl: true),
            .missingControlEpoch
        )
        XCTAssertEqual(
            LiveSurfaceInputValidator.validateText("한", isComposing: true, actionComposing: false, controlEpoch: 3, canControl: true),
            .composingRejected
        )
        XCTAssertEqual(
            LiveSurfaceInputValidator.validateText("한", isComposing: false, actionComposing: true, controlEpoch: 3, canControl: true),
            .composingRejected
        )
        let tooLong = String(repeating: "a", count: LiveSurfaceContract.maxTextBytes + 1)
        XCTAssertEqual(
            LiveSurfaceInputValidator.validateText(tooLong, isComposing: false, actionComposing: false, controlEpoch: 3, canControl: true),
            .textTooLarge
        )
        XCTAssertEqual(
            LiveSurfaceInputValidator.validateKey(.back, kind: .ios, controlEpoch: 3, canControl: true),
            .backUnsupported
        )
        XCTAssertNil(LiveSurfaceInputValidator.validateKey(.back, kind: .android, controlEpoch: 3, canControl: true))
        XCTAssertEqual(
            LiveSurfaceInputValidator.validateKey(.home, kind: .android, controlEpoch: 3, canControl: false),
            .readOnlyForbidden
        )
    }

    func testFixture03TransitionsFencingAndFrameAckBackpressure() throws {
        let root = try loadObject("03-states-and-fencing.json")
        let transitions = try XCTUnwrap(root["transitions"] as? [String: Any])
        for pair in try XCTUnwrap(transitions["allowed"] as? [[String: String]]) {
            let from = try XCTUnwrap(LiveSurfaceState(rawValue: try XCTUnwrap(pair["from"])))
            let to = try XCTUnwrap(LiveSurfaceState(rawValue: try XCTUnwrap(pair["to"])))
            XCTAssertTrue(from.canTransition(to: to), "\(from) -> \(to)")
        }
        for pair in try XCTUnwrap(transitions["rejected"] as? [[String: String]]) {
            let from = try XCTUnwrap(LiveSurfaceState(rawValue: try XCTUnwrap(pair["from"])))
            let to = try XCTUnwrap(LiveSurfaceState(rawValue: try XCTUnwrap(pair["to"])))
            XCTAssertFalse(from.canTransition(to: to), "\(from) -> \(to)")
        }

        let fencing = try XCTUnwrap(root["controlEpochFencing"] as? [String: Any])
        let activeEpoch = try XCTUnwrap((fencing["activeEpoch"] as? NSNumber)?.uint64Value)
        for item in try XCTUnwrap(fencing["cases"] as? [[String: Any]]) {
            let name = try XCTUnwrap(item["name"] as? String)
            let incoming = (item["controlEpoch"] as? NSNumber)?.uint64Value
            let expected = try XCTUnwrap(item["expectedAccepted"] as? Bool)
            XCTAssertEqual(LiveSurfaceControlFencing.isEpochAccepted(activeEpoch: activeEpoch, incomingEpoch: incoming), expected, name)
        }

        let backpressure = try XCTUnwrap(root["frameAckBackpressure"] as? [String: Any])
        var state = LiveSurfaceFrameAckState()
        for step in try XCTUnwrap(backpressure["sequence"] as? [[String: Any]]) {
            let op = try XCTUnwrap(step["op"] as? String)
            let gen = try XCTUnwrap((step["generation"] as? NSNumber)?.uint64Value)
            let seq = try XCTUnwrap((step["seq"] as? NSNumber)?.uint64Value)
            let expectDropped = try XCTUnwrap((step["expectDroppedTotal"] as? NSNumber)?.uint64Value)
            if op == "frame" {
                let expectSend = try XCTUnwrap(step["expectSend"] as? Bool)
                XCTAssertEqual(state.receiveFrame(generation: gen, seq: seq), expectSend)
            } else {
                let expectFlush = (step["expectFlushSeq"] as? NSNumber)?.uint64Value
                XCTAssertEqual(state.receiveAck(generation: gen, seq: seq), expectFlush)
            }
            XCTAssertEqual(state.droppedTotal, expectDropped)
        }
    }

    func testCapabilitiesFailClosedAndMirrorCopy() {
        let disabled = LiveSurfaceCapabilities.from(schema: 1, items: nil)
        XCTAssertFalse(disabled.surface)
        XCTAssertFalse(disabled.supports(kind: .android))
        XCTAssertFalse(disabled.allowsRemoteControl(kind: .android, scope: .standard))

        let onlySurface = LiveSurfaceCapabilities.from(schema: 1, items: ["live.surface": "available", "live.android": "available"])
        XCTAssertTrue(onlySurface.supports(kind: .android))
        XCTAssertFalse(onlySurface.supports(kind: .ios))
        XCTAssertFalse(onlySurface.allowsRemoteControl(kind: .android, scope: .standard))

        let full = LiveSurfaceCapabilities.from(
            schema: 1,
            items: ["live.surface": "available", "live.android": "available", "live.remote_control": "available"]
        )
        XCTAssertTrue(full.allowsRemoteControl(kind: .android, scope: .standard))
        XCTAssertFalse(full.allowsRemoteControl(kind: .android, scope: .readonly))

        let s1 = LiveSurfaceSummary(surfaceId: "1", sessionId: "s", kind: .android, state: .live, displayName: "Pixel 10")
        let s2 = LiveSurfaceSummary(surfaceId: "2", sessionId: "s", kind: .chrome, state: .live, displayName: "Chrome")
        XCTAssertEqual(LiveSurfaceMirrorCopy.chipText(surfaces: [s1], active: s1), "실행 화면 열림 · Pixel 10")
        XCTAssertEqual(LiveSurfaceMirrorCopy.chipText(surfaces: [s1, s2], active: s1), "실행 화면 2개 열림")

        let reconnecting = LiveSurfaceSummary(surfaceId: "1", sessionId: "s", kind: .android, state: .reconnecting, displayName: "Pixel 10")
        XCTAssertEqual(LiveSurfaceMirrorCopy.chipText(surfaces: [reconnecting], active: reconnecting), "다시 연결하는 중 · Pixel 10")

        let sensitive = LiveSurfaceSummary(
            surfaceId: "1",
            sessionId: "s",
            kind: .android,
            state: .paused,
            displayName: "Pixel 10",
            reasonCode: LiveSurfaceContract.errorSensitiveScreen
        )
        XCTAssertEqual(LiveSurfaceMirrorCopy.controlStatusTitle(surface: sensitive, isReadonly: false), "인증 화면이 있어 일시 정지됐어요")
        XCTAssertEqual(LiveSurfaceMirrorCopy.controlStatusTitle(surface: s1, isReadonly: true), "보기만 할 수 있어요")
    }
}
