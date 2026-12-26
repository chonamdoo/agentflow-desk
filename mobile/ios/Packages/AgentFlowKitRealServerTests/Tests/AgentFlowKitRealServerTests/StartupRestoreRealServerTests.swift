#if os(macOS)
@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import AppKit
import Factory
import Foundation
import SwiftUI
import XCTest

final class StartupRestoreRealServerTests: XCTestCase {
    private func repoRoot() -> URL {
        (0..<7).reduce(URL(fileURLWithPath: #filePath)) { url, _ in url.deletingLastPathComponent() }
    }

    private func startServer() throws -> RealAfDeskServerHandle {
        guard let bin = ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"]?
            .trimmingCharacters(in: .whitespacesAndNewlines),
              FileManager.default.isExecutableFile(atPath: bin) else {
            throw NSError(domain: "StartupRestoreRealServerTests", code: 1, userInfo: [
                NSLocalizedDescriptionKey: "AFDESK_SERVER_BIN must point to an executable af-desk-server binary"
            ])
        }
        return try RealAfDeskServerHandle.start(
            serverBinPath: bin,
            migrationsDir: repoRoot().appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true)
        )
    }

    private func owner(
        _ server: RealAfDeskServerHandle,
        _ method: String,
        _ path: String,
        _ body: [String: Any]
    ) async throws -> [String: Any] {
        var request = URLRequest(url: server.baseURL.appendingPathComponent(path))
        request.httpMethod = method
        request.setValue("Bearer \(server.token)", forHTTPHeaderField: "Authorization")
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        if method != "GET" {
            request.httpBody = try JSONSerialization.data(withJSONObject: body)
        }
        let (data, response) = try await URLSession.shared.data(for: request)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard (200..<300).contains(status) else {
            throw DomainError.serverRefused(code: "\(status)", message: String(decoding: data, as: UTF8.self))
        }
        return try JSONSerialization.jsonObject(with: data) as? [String: Any] ?? [:]
    }

    private func pair(
        _ server: RealAfDeskServerHandle,
        profileId: String,
        label: String,
        profiles: RemoteProfileStore
    ) async throws -> RemoteHostProfile {
        let issued = try await owner(server, "POST", "/api/network/mobile-pair", [
            "allowLoopback": true,
            "scope": MobileScope.standard.rawValue
        ])
        let exchanged = try await owner(server, "POST", "/api/auth/pair/exchange", [
            "code": try XCTUnwrap(issued["code"] as? String),
            "scope": MobileScope.standard.rawValue,
            "deviceName": "iOS Startup",
            "platform": "ios"
        ])
        let profile = RemoteHostProfile(
            id: profileId,
            label: label,
            baseURL: server.baseURL,
            scope: .standard
        )
        try await profiles.saveProfile(profile, bearerToken: try XCTUnwrap(exchanged["sessionToken"] as? String))
        return profile
    }

    private func makeProjectAndSession(
        _ server: RealAfDeskServerHandle,
        folder: URL,
        projectName: String,
        sessionTitle: String
    ) async throws -> (projectId: String, sessionId: String) {
        let project = try await owner(server, "POST", "/api/projects", [
            "name": projectName,
            "path": folder.path
        ])
        let projectId = try XCTUnwrap((project["project"] as? [String: Any])?["id"] as? String ?? project["id"] as? String)
        let session = try await owner(server, "POST", "/api/sessions", [
            "projectId": projectId,
            "cwd": folder.path,
            "title": sessionTitle,
            "provider": "claude",
            "role": "agent",
            "autonomy": "supervised"
        ])
        let sessionId = try XCTUnwrap((session["session"] as? [String: Any])?["id"] as? String ?? session["id"] as? String)
        return (projectId, sessionId)
    }

    private func workFolder() throws -> URL {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("af-ios-startup-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        return url
    }

    @MainActor
    private static func openApp(
        api: AgentFlowAPIClient,
        profiles: RemoteProfileStore,
        suiteName: String
    ) -> (AppStores, AppRouter, NSWindow) {
        PushTokenCenter.shared.update(deviceToken: Data([0xab, 0xcd]))
        Container.shared.manager.reset()
        Scope.singleton.reset()
        Container.shared.apiClient.register { api }
        Container.shared.remoteProfileStore.register { profiles }
        Container.shared.biometricSigner.register { RealServerStubSigner() }
        let stores = AppStores(receivesSystemNotifications: false)
        let router = AppRouter(lastSessionDefaults: UserDefaults(suiteName: suiteName)!)
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 390, height: 844),
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        window.isReleasedWhenClosed = false
        window.contentView = NSHostingView(rootView: RootView(router: router, stores: stores))
        window.contentView?.layoutSubtreeIfNeeded()
        return (stores, router, window)
    }

    @MainActor
    private static func closeApp(_ window: NSWindow) {
        window.contentView = nil
        window.close()
        Container.shared.manager.reset()
        Scope.singleton.reset()
    }

    private func wait(_ message: String, _ condition: @MainActor () async throws -> Bool) async throws {
        for _ in 0..<200 {
            if try await condition() { return }
            try await Task.sleep(for: .milliseconds(50))
        }
        XCTFail("기다렸지만 바뀌지 않았습니다: \(message)")
    }

    func testStartupRestoreSwitchHostFromConfirmationsTabAndEmptyFirstLoadAndColdStartDeepLink() async throws {
        let folderA = try workFolder()
        let folderB = try workFolder()
        let folderEmpty = try workFolder()
        let suiteName = "nara.realserver.startup.\(UUID().uuidString)"
        defer {
            UserDefaults(suiteName: suiteName)?.removePersistentDomain(forName: suiteName)
            try? FileManager.default.removeItem(at: folderA)
            try? FileManager.default.removeItem(at: folderB)
            try? FileManager.default.removeItem(at: folderEmpty)
        }

        let serverA = try startServer()
        let serverB = try startServer()
        let serverEmpty = try startServer()
        do {
            _ = try await owner(serverA, "POST", "/api/setup/complete", [:])
            _ = try await owner(serverB, "POST", "/api/setup/complete", [:])
            _ = try await owner(serverEmpty, "POST", "/api/setup/complete", [:])
            _ = try await makeProjectAndSession(serverA, folder: folderA, projectName: "호스트A", sessionTitle: "A 대화")
            let hostBTarget = try await makeProjectAndSession(serverB, folder: folderB, projectName: "호스트B", sessionTitle: "B 대화")

            let api = AgentFlowAPIClient()
            let profiles = RemoteProfileStore(tokenStore: RealServerTokenStore(), apiClient: api)
            let profileA = try await pair(serverA, profileId: "host-a", label: "Host A", profiles: profiles)
            let profileB = try await pair(serverB, profileId: "host-b", label: "Host B", profiles: profiles)
            _ = try await profiles.selectProfile(id: profileA.id)

            let (stores, router, window) = await Self.openApp(api: api, profiles: profiles, suiteName: suiteName)
            try await wait("호스트 A 로드") {
                stores.connection.state.activeProfile?.id == profileA.id && stores.projects.state.loadedRevision > 0
            }
            await MainActor.run {
                router.selectedTab = .confirmations
                router.push(.settings)
                stores.connection.send(.selectProfile(profileB.id))
            }
            try await wait("호스트 B 프로젝트 로드") {
                stores.connection.state.activeProfile?.id == profileB.id && stores.projects.state.loadedRevision > 0
            }
            await MainActor.run {
                router.closeSettings()
                router.selectedTab = .home
            }
            try await wait("대화 탭 복귀 시 호스트 B 마지막 대화 복원") {
                router.homePath.last == .projectSession(
                    projectId: hostBTarget.projectId,
                    sessionId: hostBTarget.sessionId,
                    projectName: "호스트B",
                    initialTitle: "B 대화"
                )
            }
            await Self.closeApp(window)

            let emptyApi = AgentFlowAPIClient()
            let emptyProfiles = RemoteProfileStore(tokenStore: RealServerTokenStore(), apiClient: emptyApi)
            let emptyProfile = try await pair(serverEmpty, profileId: "host-empty", label: "Empty", profiles: emptyProfiles)
            _ = try await emptyProfiles.selectProfile(id: emptyProfile.id)
            let (emptyStores, emptyRouter, emptyWindow) = await Self.openApp(api: emptyApi, profiles: emptyProfiles, suiteName: suiteName)
            try await wait("빈 호스트 첫 로드 완료") {
                emptyStores.connection.state.activeProfile?.id == emptyProfile.id
                    && emptyStores.projects.state.loadedRevision > 0
                    && emptyRouter.startupRestoreState(for: emptyProfile.id) == .completed
            }
            try await Task.sleep(for: .seconds(1))
            _ = try await makeProjectAndSession(serverEmpty, folder: folderEmpty, projectName: "뒤늦은 프로젝트", sessionTitle: "새 대화")
            await MainActor.run {
                emptyStores.projects.send(.load)
            }
            try await wait("새 대화 목록 반영") {
                emptyStores.projects.state.projects.contains { $0.name == "뒤늦은 프로젝트" }
            }
            let emptyPath = await MainActor.run { emptyRouter.homePath }
            XCTAssertTrue(emptyPath.isEmpty)
            await Self.closeApp(emptyWindow)

            let coldApi = AgentFlowAPIClient()
            let coldProfiles = RemoteProfileStore(tokenStore: RealServerTokenStore(), apiClient: coldApi)
            let coldProfile = try await pair(serverB, profileId: "host-cold", label: "Cold", profiles: coldProfiles)
            _ = try await coldProfiles.selectProfile(id: coldProfile.id)
            let (coldStores, coldRouter, coldWindow) = await Self.openApp(api: coldApi, profiles: coldProfiles, suiteName: suiteName)
            let deepLink = try XCTUnwrap(URL(string: "agentflow://session?sessionId=\(hostBTarget.sessionId)"))
            await MainActor.run {
                coldRouter.handleDeepLink(deepLink)
            }
            try await wait("콜드 스타트 딥링크 projectId 보완 저장") {
                coldStores.projects.state.loadedRevision > 0
                    && coldRouter.lastProjectSession(hostId: coldProfile.id)?.projectId == hostBTarget.projectId
                    && coldRouter.lastProjectSession(hostId: coldProfile.id)?.sessionId == hostBTarget.sessionId
            }
            await Self.closeApp(coldWindow)
        } catch {
            await serverA.stop()
            await serverB.stop()
            await serverEmpty.stop()
            throw error
        }
        await serverA.stop()
        await serverB.stop()
        await serverEmpty.stop()
    }
}
#endif
