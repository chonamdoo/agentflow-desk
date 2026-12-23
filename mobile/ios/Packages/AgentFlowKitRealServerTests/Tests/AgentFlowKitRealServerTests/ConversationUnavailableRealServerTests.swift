@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import AppKit
import Foundation
import SwiftUI
import XCTest

#if os(macOS)
@MainActor
final class ConversationUnavailableRealServerTests: XCTestCase {
    override func setUp() async throws { Self.clearSavedComputers() }
    override func tearDown() async throws { Self.clearSavedComputers() }

    private static func clearSavedComputers() {
        for key in ["agentflow.remote.profiles.v1", "agentflow.remote.activeProfileId.v1"] {
            UserDefaults.standard.removeObject(forKey: key)
        }
    }

    func testRealRefusalsShowTheNoticeAndTryingAgainOpensTheConversation() async throws {
        let binary = try XCTUnwrap(
            ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"],
            "AFDESK_SERVER_BIN must point to an executable af-desk-server binary"
        )
        var root = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 { root.deleteLastPathComponent() }
        let migrations = root.appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true)
        let folder = FileManager.default.temporaryDirectory
            .appendingPathComponent("af-ios-unavailable-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let desk = try RealAfDeskServerHandle.start(serverBinPath: binary, migrationsDir: migrations)
        do {
            let other = try RealAfDeskServerHandle.start(serverBinPath: binary, migrationsDir: migrations)
            do {
                try await refuseAndRecover(
                    desk: (desk.baseURL, desk.token), other: (other.baseURL, other.token), folder: folder
                )
            } catch {
                await other.stop()
                throw error
            }
            await other.stop()
        } catch {
            await desk.stop()
            throw error
        }
        await desk.stop()
    }

    private func refuseAndRecover(desk: (URL, String), other: (URL, String), folder: URL) async throws {
        _ = try await owner(desk, "/api/setup/complete", [:])
        _ = try await owner(other, "/api/setup/complete", [:])
        let project = try await owner(desk, "/api/projects", ["name": "거절 시험", "path": folder.path])
        let projectId = try XCTUnwrap((project["project"] as? [String: Any])?["id"] as? String ?? project["id"] as? String)
        let created = try await owner(desk, "/api/sessions", [
            "projectId": projectId, "cwd": folder.path, "title": "거절 대화",
            "provider": "claude", "role": "agent", "autonomy": "supervised"
        ])
        let sessionId = try XCTUnwrap((created["session"] as? [String: Any])?["id"] as? String ?? created["id"] as? String)

        let phoneToken = try await SubagentStopRealServerTests.pairMobileToken(
            baseURL: desk.0, ownerToken: desk.1, scope: "mobile:standard", deviceName: "iOS unavailable"
        )
        let otherToken = try await SubagentStopRealServerTests.pairMobileToken(
            baseURL: other.0, ownerToken: other.1, scope: "mobile:standard", deviceName: "iOS unavailable"
        )
        let nodeToken = try await pairNode(desk, projectId: projectId)

        let api = AgentFlowAPIClient(connectionIdStore: RealtimeConnectionIdStore())
        let profiles = RemoteProfileStore(tokenStore: RealServerTokenStore(), apiClient: api)
        for leftover in await profiles.loadProfiles() { try await profiles.deleteProfile(id: leftover.id) }
        func point(_ baseURL: URL, _ token: String) async throws {
            try await profiles.saveProfile(
                RemoteHostProfile(id: "unavailable-phone", label: "phone", baseURL: baseURL, scope: .standard),
                bearerToken: token
            )
            _ = try await profiles.selectProfile(id: "unavailable-phone")
        }
        try await point(desk.0, phoneToken)
        let store = AppStores.makeProjectSessionStore(
            projectRepo: LiveAgentFlowRepository(apiClient: api, profileStore: profiles, signer: RealServerStubSigner())
        )

        NSApplication.shared.perform(
            NSSelectorFromString("accessibilitySetValue:forAttribute:"),
            with: NSNumber(value: true), with: "AXEnhancedUserInterface" as NSString
        )
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 390, height: 1600), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = NSHostingView(rootView: ProjectSessionView(
            sessionId: sessionId, projectName: "거절 시험", initialTitle: "대화", store: store,
            realtimeClient: nil, sessionScope: .standard, hostId: "unavailable-phone"
        ))
        defer {
            window.contentView = nil
            window.close()
        }
        try await wait("대화") { store.state.session?.title == "거절 대화" }
        store.send(.updateComposer("쓰던 글"))

        for (name, refusing) in [("403", (desk.0, nodeToken)), ("404", (other.0, otherToken))] {
            try await point(refusing.0, refusing.1)
            store.send(.forceRefresh)
            try await wait("\(name) 안내") { element("conversation-unavailable-retry", in: window) != nil }
            XCTAssertTrue(store.state.isUnavailable, name)
            XCTAssertEqual(store.state.session?.title, "거절 대화", name)
            XCTAssertEqual(store.state.composerText, "쓰던 글", name)

            try await point(desk.0, phoneToken)
            let found = try XCTUnwrap(element("conversation-unavailable-retry", in: window), name)
            _ = (found as AnyObject).accessibilityPerformPress?()
            try await wait("\(name) 다시 확인") {
                element("conversation-unavailable", in: window) == nil && !store.state.isUnavailable
            }
            XCTAssertEqual(store.state.session?.title, "거절 대화", name)
            XCTAssertEqual(store.state.composerText, "쓰던 글", name)
        }
    }

    private func owner(_ server: (URL, String), _ path: String, _ body: sending [String: Any]) async throws -> [String: Any] {
        let (status, reply) = try await SubagentStopRealServerTests.requestJSON(
            method: "POST", url: server.0.appendingPathComponent(path), token: server.1, body: body
        )
        XCTAssertTrue((200..<300).contains(status), "\(path) \(status) \(reply)")
        return reply
    }

    private func pairNode(_ server: (URL, String), projectId: String) async throws -> String {
        let issued = try await owner(server, "/api/network/mobile-pair", [
            "scope": "qa:node", "nodeId": "node-ios-unavailable", "projectIds": [projectId],
            "platforms": ["ios"], "allowLoopback": true
        ])
        let code = try XCTUnwrap(issued["code"] as? String)
        let (status, exchanged) = try await SubagentStopRealServerTests.requestJSON(
            method: "POST", url: server.0.appendingPathComponent("/api/auth/pair/exchange"), token: nil,
            body: ["code": code, "deviceName": "node-ios-unavailable", "scope": "qa:node"]
        )
        XCTAssertEqual(status, 200, "\(exchanged)")
        return try XCTUnwrap(exchanged["sessionToken"] as? String)
    }

    private func element(_ id: String, in window: NSWindow) -> Any? {
        window.contentView?.layoutSubtreeIfNeeded()
        var queue: [Any] = [window]
        while !queue.isEmpty {
            let next = queue.removeFirst()
            let object = next as AnyObject
            if object.accessibilityIdentifier?() == id { return next }
            queue += object.accessibilityChildren?() ?? []
        }
        return nil
    }

    private func wait(_ message: String, _ condition: () -> Bool) async throws {
        let deadline = Date().addingTimeInterval(15)
        while Date() < deadline {
            if condition() { return }
            try await Task.sleep(for: .milliseconds(50))
        }
        XCTFail("기다렸지만 바뀌지 않았습니다: \(message)")
    }
}
#endif
