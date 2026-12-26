#if os(macOS)
@testable import AgentFlowData
import AgentFlowDomain
import Foundation
import XCTest

@MainActor
final class LiveSurfaceRealServerTests: XCTestCase {
    private func makeSession(on desk: LiveDesk, suffix: String) async throws -> String {
        let dir = desk.homeDir.appendingPathComponent("proj-\(suffix)", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let project = try await desk.call("POST", "/api/projects", [
            "name": "라이브 화면 \(suffix)",
            "path": dir.path
        ])
        let projectId = try XCTUnwrap(
            (project["project"] as? [String: Any])?["id"] as? String ?? project["id"] as? String
        )
        let session = try await desk.call("POST", "/api/sessions", [
            "projectId": projectId,
            "cwd": dir.path,
            "title": "라이브 대화 \(suffix)",
            "provider": "claude",
            "role": "agent",
            "autonomy": "supervised"
        ])
        return try XCTUnwrap(
            (session["session"] as? [String: Any])?["id"] as? String ?? session["id"] as? String
        )
    }

    func testSnapshotCapabilitiesListCreateTicketWebSocketAndDeleteAgainstRealServer() async throws {
        try await LiveDesk.run { desk in
            let sessionId = try await makeSession(on: desk, suffix: "main")
            let standardPhone = try await desk.pair(.standard)
            let client = LiveSurfaceClient(
                api: standardPhone.api,
                profileStore: standardPhone.profiles,
                boundHost: standardPhone.profile
            )

            let caps = try await client.fetchCapabilities()
            XCTAssertFalse(caps.surface)
            XCTAssertFalse(caps.allowsRemoteControl(kind: .android, scope: .standard))

            let empty = try await client.listSurfaces(sessionId: sessionId)
            XCTAssertTrue(empty.surfaces.isEmpty)
            XCTAssertTrue(empty.mobileSingleSurfaceEnforced)

            let created = try await client.createSurface(
                sessionId: sessionId,
                request: LiveSurfaceCreateRequest(
                    kind: .android,
                    targetId: "emu-test-1",
                    viewerMode: .mobileSingle,
                    maxFps: 15
                )
            )
            XCTAssertEqual(created.sessionId, sessionId)
            XCTAssertEqual(created.kind, .android)
            XCTAssertTrue(created.canControl)

            let fetched = try await client.fetchSurface(surfaceId: created.surfaceId)
            XCTAssertEqual(fetched.surfaceId, created.surfaceId)
            XCTAssertEqual(fetched.kind, .android)

            let listed = try await client.listSurfaces(sessionId: sessionId)
            XCTAssertEqual(listed.surfaces.map(\.surfaceId), [created.surfaceId])

            let ticket = try await client.issueTicket(surfaceId: created.surfaceId)
            XCTAssertTrue(ticket.isValidScope)
            XCTAssertTrue(ticket.canControl)

            let wsURL = await client.webSocketURL(surfaceId: created.surfaceId, ticket: ticket.ticket)
            let resolvedURL = try XCTUnwrap(wsURL)
            XCTAssertEqual(resolvedURL.scheme, "ws")
            XCTAssertEqual(resolvedURL.path, LiveSurfaceContract.wsPath)

            let ws = client.makeWebSocket(url: resolvedURL)
            ws.resume()
            defer { ws.cancel(with: .normalClosure, reason: nil) }

            let hello = try XCTUnwrap(LiveSurfaceClientMessageEncoder.hello(surfaceId: created.surfaceId))
            try await ws.send(.string(hello))
            let watch = try XCTUnwrap(LiveSurfaceClientMessageEncoder.watch(surfaceId: created.surfaceId))
            try await ws.send(.string(watch))

            var receivedReady = false
            for _ in 0..<5 {
                let message = try await ws.receive()
                if case .string(let text) = message {
                    let event = LiveSurfaceEventDecoder.decode(from: Data(text.utf8))
                    if case .ready(let readyId, let kind, _, _, _, _, let canControl, _, _) = event {
                        XCTAssertEqual(readyId, created.surfaceId)
                        XCTAssertEqual(kind, .android)
                        XCTAssertTrue(canControl)
                        receivedReady = true
                        break
                    }
                }
            }
            XCTAssertTrue(receivedReady)

            try await client.deleteSurface(surfaceId: created.surfaceId)
            let afterDelete = try await client.listSurfaces(sessionId: sessionId)
            XCTAssertTrue(afterDelete.surfaces.isEmpty)
        }
    }

    func testReadonlyPhoneAndMissingSessionBoundariesAgainstRealServer() async throws {
        try await LiveDesk.run { desk in
            let sessionId = try await makeSession(on: desk, suffix: "readonly")
            let standardPhone = try await desk.pair(.standard)
            let readonlyPhone = try await desk.pair(.readonly)
            let standardClient = LiveSurfaceClient(
                api: standardPhone.api,
                profileStore: standardPhone.profiles,
                boundHost: standardPhone.profile
            )
            let readonlyClient = LiveSurfaceClient(
                api: readonlyPhone.api,
                profileStore: readonlyPhone.profiles,
                boundHost: readonlyPhone.profile
            )

            let created = try await standardClient.createSurface(
                sessionId: sessionId,
                request: LiveSurfaceCreateRequest(
                    kind: .chrome,
                    targetId: "tab-1",
                    viewerMode: .mobileSingle,
                    maxFps: 10
                )
            )

            let readonlyList = try await readonlyClient.listSurfaces(sessionId: sessionId)
            XCTAssertEqual(readonlyList.surfaces.count, 1)
            XCTAssertFalse(readonlyList.surfaces[0].canControl)

            let readonlyTicket = try await readonlyClient.issueTicket(surfaceId: created.surfaceId)
            XCTAssertTrue(readonlyTicket.isValidScope)
            XCTAssertFalse(readonlyTicket.canControl)

            await assertRefused("readonly create live surface") {
                _ = try await readonlyClient.createSurface(
                    sessionId: sessionId,
                    request: LiveSurfaceCreateRequest(kind: .ios, targetId: "sim-1")
                )
            }
            await assertRefused("readonly delete live surface") {
                try await readonlyClient.deleteSurface(surfaceId: created.surfaceId)
            }
            await assertRefused("missing session live surfaces", codes: ["session_not_found"]) {
                _ = try await standardClient.listSurfaces(sessionId: "missing-session-id")
            }
        }
    }
}
#endif
