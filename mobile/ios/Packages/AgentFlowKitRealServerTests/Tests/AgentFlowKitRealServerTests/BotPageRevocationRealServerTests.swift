@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import AppKit
import Foundation
import SwiftUI
import XCTest

#if os(macOS)
@MainActor
final class BotPageRevocationRealServerTests: XCTestCase {
    private struct Phone {
        let token: String
        let client: LiveBotDashboardMemoryClient
        let hostId: String
    }

    private struct OpenPage {
        let viewModel: BotDashboardMemoryViewModel
        let window: NSWindow
    }

    private func repoRootFromTestFile() -> URL {
        URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
    }

    private static func requestJSON(
        method: String,
        url: URL,
        token: String?,
        body: [String: Any]?
    ) async throws -> (Int, [String: Any]) {
        var req = URLRequest(url: url)
        req.httpMethod = method
        if let token {
            req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        }
        if let body {
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
            req.httpBody = try JSONSerialization.data(withJSONObject: body)
        }
        let (data, response) = try await URLSession.shared.data(for: req)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        let obj = (try? JSONSerialization.jsonObject(with: data) as? [String: Any]) ?? [:]
        return (status, obj)
    }

    private struct Desk: Sendable {
        let baseURL: URL
        let token: String

        init(_ server: RealAfDeskServerHandle) {
            baseURL = server.baseURL
            token = server.token
        }
    }

    private func phone(_ server: Desk, scope: MobileScope) async throws -> Phone {
        let (pairStatus, pairBody) = try await Self.requestJSON(
            method: "POST",
            url: server.baseURL.appendingPathComponent("/api/network/mobile-pair"),
            token: server.token,
            body: ["allowLoopback": true, "scope": scope.rawValue]
        )
        XCTAssertEqual(pairStatus, 200)
        let code = try XCTUnwrap(pairBody["code"] as? String)
        let (exchangeStatus, exchangeBody) = try await Self.requestJSON(
            method: "POST",
            url: server.baseURL.appendingPathComponent("/api/auth/pair/exchange"),
            token: nil,
            body: ["code": code, "scope": scope.rawValue, "deviceName": "iOS RealServer Page", "platform": "ios"]
        )
        XCTAssertEqual(exchangeStatus, 200)
        let token = try XCTUnwrap(exchangeBody["sessionToken"] as? String)
        let profiles = RemoteProfileStore(tokenStore: RealServerTokenStore())
        let profile = RemoteHostProfile(
            id: server.baseURL.absoluteString,
            label: "RealServerBotPage",
            baseURL: server.baseURL,
            scope: scope
        )
        try await profiles.saveProfile(profile, bearerToken: token)
        _ = try await profiles.selectProfile(id: profile.id)
        let client = LiveBotDashboardMemoryClient(
            api: AgentFlowAPIClient(), profileStore: profiles, boundHost: profile
        )
        return Phone(token: token, client: client, hostId: profile.id)
    }

    private func createPage(
        _ server: Desk,
        botId: String,
        pageId: String,
        text: String,
        ttlSeconds: Int? = nil
    ) async throws {
        var body: [String: Any] = ["pageId": pageId, "title": "소식 \(pageId)", "content": text]
        if let ttlSeconds { body["ttlSeconds"] = ttlSeconds }
        let (status, reply) = try await Self.requestJSON(
            method: "POST",
            url: server.baseURL.appendingPathComponent("/api/bots/\(botId)/pages"),
            token: server.token,
            body: body
        )
        XCTAssertEqual(status, 201, "\(reply)")
    }

    private func open(_ phone: Phone, botId: String, pageId: String, canMutate: Bool) async throws -> OpenPage {
        let viewModel = BotDashboardMemoryViewModel()
        await viewModel.loadAll(
            botId: botId,
            hostId: phone.hostId,
            canMutate: canMutate,
            mutationDisabledReason: canMutate ? nil : "보기 전용 연결이에요.",
            client: phone.client
        )
        let isOpen = await viewModel.openPageBundle(pageId: pageId, client: phone.client)
        XCTAssertTrue(isOpen, viewModel.pageBundleError ?? "")
        let sheet = BotPageBundleViewerSheet(
            botName: "소식 봇",
            pageSummary: BotPageSummary(pageId: pageId, botId: botId, title: "소식 \(pageId)"),
            canMutate: canMutate,
            mutationDisabledReason: canMutate ? nil : "보기 전용 연결이에요.",
            viewModel: viewModel,
            client: phone.client
        )
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 360, height: 800),
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        window.isReleasedWhenClosed = false
        window.contentView = NSHostingView(rootView: sheet.environment(\.scenePhase, .active))
        window.contentView?.layoutSubtreeIfNeeded()
        return OpenPage(viewModel: viewModel, window: window)
    }

    private func waitUntilClosed(_ page: OpenPage, seconds: TimeInterval) async throws {
        let limit = Date().addingTimeInterval(seconds)
        while page.viewModel.selectedPageBundle != nil, Date() < limit {
            page.window.contentView?.layoutSubtreeIfNeeded()
            try await Task.sleep(for: .milliseconds(50))
        }
        XCTAssertNil(page.viewModel.selectedPageBundle)
    }

    func testRevokedAndExpiredPagesCloseOnThePhoneWhileOtherPagesStayOpen() async throws {
        guard let rawServerBin = ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"]?
            .trimmingCharacters(in: .whitespacesAndNewlines),
              !rawServerBin.isEmpty,
              FileManager.default.isExecutableFile(atPath: rawServerBin) else {
            return XCTFail("AFDESK_SERVER_BIN must point to an executable af-desk-server binary")
        }
        let server = try RealAfDeskServerHandle.start(
            serverBinPath: rawServerBin,
            migrationsDir: repoRootFromTestFile()
                .appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true)
        )
        do {
            let (setupStatus, _) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/setup/complete"),
                token: server.token,
                body: [:]
            )
            XCTAssertLessThan(setupStatus, 300)
            let (botStatus, botBody) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/bots"),
                token: server.token,
                body: ["displayName": "소식 봇", "role": "News", "kind": "assistant", "autonomyLevel": 1]
            )
            XCTAssertLessThan(botStatus, 300)
            let botId = try XCTUnwrap(
                ((botBody["bot"] as? [String: Any])?["botId"] as? String) ?? (botBody["botId"] as? String)
            )
            try await createPage(Desk(server), botId: botId, pageId: "page-kept", text: "남는 글")
            try await createPage(Desk(server), botId: botId, pageId: "page-revoked", text: "회수할 글")

            let standard = try await phone(Desk(server), scope: .standard)
            let readonly = try await phone(Desk(server), scope: .readonly)

            let kept = try await open(standard, botId: botId, pageId: "page-kept", canMutate: true)
            let revoked = try await open(standard, botId: botId, pageId: "page-revoked", canMutate: true)
            let viewer = try await open(readonly, botId: botId, pageId: "page-revoked", canMutate: false)
            defer {
                kept.window.close()
                revoked.window.close()
                viewer.window.close()
            }
            XCTAssertEqual(revoked.viewModel.selectedPageBundle?.bundle.bodyText, "회수할 글")

            let (deniedStatus, _) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/bots/\(botId)/pages/page-revoked/revoke"),
                token: readonly.token,
                body: [:]
            )
            XCTAssertEqual(deniedStatus, 403)

            let (revokeStatus, revokeBody) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/bots/\(botId)/pages/page-revoked/revoke"),
                token: server.token,
                body: [:]
            )
            XCTAssertEqual(revokeStatus, 200, "\(revokeBody)")

            try await waitUntilClosed(revoked, seconds: 10)
            try await waitUntilClosed(viewer, seconds: 10)
            XCTAssertEqual(revoked.viewModel.pageBundleError, "철회된 문서입니다. 재접근이 거절되었습니다.")
            XCTAssertEqual(viewer.viewModel.pageBundleError, "철회된 문서입니다. 재접근이 거절되었습니다.")
            XCTAssertEqual(kept.viewModel.selectedPageBundle?.bundle.bodyText, "남는 글")

            try await createPage(Desk(server), botId: botId, pageId: "page-short", text: "곧 닫힐 글", ttlSeconds: 8)
            let short = try await open(standard, botId: botId, pageId: "page-short", canMutate: true)
            defer { short.window.close() }
            XCTAssertNotNil(short.viewModel.selectedPageBundle?.deadline)
            try await waitUntilClosed(short, seconds: 20)
            XCTAssertEqual(short.viewModel.pageBundleError, "만료된 문서입니다. 더 이상 열 수 없습니다.")
            XCTAssertEqual(kept.viewModel.selectedPageBundle?.bundle.bodyText, "남는 글")

            await server.stop()
        } catch {
            await server.stop()
            throw error
        }
    }
}
#endif
