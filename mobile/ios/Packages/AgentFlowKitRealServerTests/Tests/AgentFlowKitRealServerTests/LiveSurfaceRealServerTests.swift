#if os(macOS)
@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

private final class CountingLiveSurfaceClient: LiveSurfaceClientProtocol, @unchecked Sendable {
    private let base: LiveSurfaceClient
    private let lock = NSLock()
    private var ticketCalls = 0

    init(base: LiveSurfaceClient) {
        self.base = base
    }

    var ticketCount: Int {
        lock.withLock { ticketCalls }
    }

    func fetchCapabilities() async throws -> LiveSurfaceCapabilities {
        try await base.fetchCapabilities()
    }

    func listSurfaces(sessionId: String) async throws -> LiveSurfaceListResponse {
        try await base.listSurfaces(sessionId: sessionId)
    }

    func createSurface(sessionId: String, request: LiveSurfaceCreateRequest) async throws -> LiveSurfaceSummary {
        try await base.createSurface(sessionId: sessionId, request: request)
    }

    func fetchSurface(surfaceId: String) async throws -> LiveSurfaceSummary {
        try await base.fetchSurface(surfaceId: surfaceId)
    }

    func deleteSurface(surfaceId: String) async throws {
        try await base.deleteSurface(surfaceId: surfaceId)
    }

    func issueTicket(surfaceId: String) async throws -> LiveSurfaceTicketResponse {
        lock.withLock { ticketCalls += 1 }
        return try await base.issueTicket(surfaceId: surfaceId)
    }

    func webSocketURL(surfaceId: String, ticket: String) async -> URL? {
        await base.webSocketURL(surfaceId: surfaceId, ticket: ticket)
    }

    func makeWebSocket(url: URL) -> any LiveSurfaceWebSocketTask {
        base.makeWebSocket(url: url)
    }
}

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

    func testCloseAndReopenAfterThreeSecondsDoesNotLoopForever() async throws {
        try await LiveDesk.run { desk in
            let sessionId = try await makeSession(on: desk, suffix: "reopen")
            let phone = try await desk.pair(.standard)
            let client = LiveSurfaceClient(
                api: phone.api,
                profileStore: phone.profiles,
                boundHost: phone.profile
            )
            let created = try await client.createSurface(
                sessionId: sessionId,
                request: LiveSurfaceCreateRequest(
                    kind: .android,
                    targetId: "emu-reopen",
                    viewerMode: .mobileSingle,
                    maxFps: 15
                )
            )
            let caps = LiveSurfaceCapabilities(surface: true, android: true, ios: true, chrome: true, remoteControl: true)
            let vm = LiveSurfaceMirrorViewModel(reconnectSleep: { _ in })
            await vm.load(sessionId: sessionId, scope: .standard, capabilities: caps, client: client)
            XCTAssertEqual(vm.surfaces.map(\.surfaceId), [created.surfaceId])

            vm.openOverlay(client: client)
            try await desk.wait("server registers active viewer") {
                (try? await client.fetchSurface(surfaceId: created.surfaceId))?.activeViewers == 1
            }
            vm.closeOverlay(client: client)
            try await desk.wait("server removes idle surface after 2s") {
                try await client.listSurfaces(sessionId: sessionId).surfaces.isEmpty
            }

            let countingClient = CountingLiveSurfaceClient(base: client)
            vm.connect(surface: created, client: countingClient)
            try await Task.sleep(for: .milliseconds(450))
            XCTAssertEqual(countingClient.ticketCount, 1)
            XCTAssertFalse(vm.isShowingOverlay)
            XCTAssertFalse(vm.isConnecting)
            XCTAssertTrue(vm.surfaces.isEmpty)
            XCTAssertEqual(vm.errorMessage, "실행 화면이 종료되었어요.")
            vm.disconnect()
        }
    }

    func testTwoViewersDistinguishLocalAndRemoteControlLease() async throws {
        try await LiveDesk.run { desk in
            let sessionId = try await makeSession(on: desk, suffix: "twoviewers")
            let phoneA = try await desk.pair(.standard)
            let phoneB = try await desk.pair(.standard)
            let clientA = LiveSurfaceClient(
                api: phoneA.api,
                profileStore: phoneA.profiles,
                boundHost: phoneA.profile
            )
            let clientB = LiveSurfaceClient(
                api: phoneB.api,
                profileStore: phoneB.profiles,
                boundHost: phoneB.profile
            )
            let created = try await clientA.createSurface(
                sessionId: sessionId,
                request: LiveSurfaceCreateRequest(
                    kind: .android,
                    targetId: "emu-two",
                    viewerMode: .mobileSingle,
                    maxFps: 15
                )
            )
            let caps = LiveSurfaceCapabilities(surface: true, android: true, ios: true, chrome: true, remoteControl: true)
            let vmA = LiveSurfaceMirrorViewModel(reconnectSleep: { _ in })
            let vmB = LiveSurfaceMirrorViewModel(reconnectSleep: { _ in })
            await vmA.load(sessionId: sessionId, scope: .standard, capabilities: caps, client: clientA)
            await vmB.load(sessionId: sessionId, scope: .standard, capabilities: caps, client: clientB)

            vmA.openOverlay(client: clientA)
            try await desk.wait("viewer A opened") { vmA.isShowingOverlay && vmA.activeSurface?.surfaceId == created.surfaceId }
            try await Task.sleep(for: .milliseconds(250))

            vmA.toggleControl()
            try await desk.wait("viewer A holds control") { vmA.holdsLocalControlLease && vmA.activeSurface?.controlOwner == .user }

            vmB.openOverlay(client: clientB)
            try await desk.wait("viewer B sees user owner") { vmB.activeSurface?.controlOwner == .user }
            XCTAssertFalse(vmB.holdsLocalControlLease)
            XCTAssertEqual(
                LiveSurfaceMirrorCopy.controlStatusTitle(
                    surface: try XCTUnwrap(vmB.activeSurface),
                    isReadonly: false,
                    holdsLocalControlLease: vmB.holdsLocalControlLease
                ),
                "다른 기기에서 다루는 중"
            )

            vmB.toggleControl()
            try await desk.wait("viewer B takes over control") { vmB.holdsLocalControlLease && vmB.activeSurface?.controlOwner == .user }
            try await desk.wait("viewer A loses control lease") { !vmA.holdsLocalControlLease }

            vmA.closeOverlay(client: clientA)
            vmB.closeOverlay(client: clientB)
        }
    }
}
#endif
