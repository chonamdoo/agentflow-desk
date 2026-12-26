@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import AppKit
import Foundation
import SwiftUI
import XCTest

#if os(macOS)
@MainActor
final class SearchJumpRealServerTests: XCTestCase {
    private static let turns = 23
    private static let oldTurn = 2
    private static let recentTurn = 12

    private struct Phone {
        let token: String
        let repository: LiveAgentFlowRepository
        let profile: RemoteHostProfile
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

    private static func text(turn: Int) -> String {
        switch turn {
        case oldTurn: "SEARCHMARK_OLD 봄 모집 명단을 정해요"
        case recentTurn: "SEARCHMARK_RECENT 낭독회 순서를 정해요"
        default: "기록 \(turn)번째 지시"
        }
    }

    private struct Desk: Sendable {
        let baseURL: URL
        let token: String
        let rootDir: URL

        init(_ server: RealAfDeskServerHandle) {
            baseURL = server.baseURL
            token = server.token
            rootDir = server.rootDir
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
            body: ["code": code, "scope": scope.rawValue, "deviceName": "iOS RealServer Search", "platform": "ios"]
        )
        XCTAssertEqual(exchangeStatus, 200)
        let token = try XCTUnwrap(exchangeBody["sessionToken"] as? String)
        let profiles = RemoteProfileStore(tokenStore: RealServerTokenStore())
        let profile = RemoteHostProfile(
            id: server.baseURL.absoluteString,
            label: "RealServerSearch",
            baseURL: server.baseURL,
            scope: scope
        )
        try await profiles.saveProfile(profile, bearerToken: token)
        _ = try await profiles.selectProfile(id: profile.id)
        let repository = LiveAgentFlowRepository(
            apiClient: AgentFlowAPIClient(), profileStore: profiles, signer: RealServerStubSigner()
        )
        return Phone(token: token, repository: repository, profile: profile)
    }

    private func waitForTurns(_ server: Desk, sessionId: String, count: Int) async throws {
        let limit = Date().addingTimeInterval(30)
        while Date() < limit {
            let (_, body) = try await Self.requestJSON(
                method: "GET",
                url: server.baseURL.appendingPathComponent("/api/sessions/\(sessionId)"),
                token: server.token,
                body: nil
            )
            let done = (body["turns"] as? [[String: Any]] ?? []).filter { $0["completedAt"] is String }
            if done.count >= count { return }
            try await Task.sleep(for: .milliseconds(50))
        }
        XCTFail("턴 \(count)개가 끝나지 않았습니다")
    }

    private func seed(_ server: Desk) async throws -> (projectId: String, sessionId: String) {
        let (setupStatus, _) = try await Self.requestJSON(
            method: "POST",
            url: server.baseURL.appendingPathComponent("/api/setup/complete"),
            token: server.token,
            body: [:]
        )
        XCTAssertLessThan(setupStatus, 300)
        let projectDir = server.rootDir.appendingPathComponent("search-project", isDirectory: true)
        try FileManager.default.createDirectory(at: projectDir, withIntermediateDirectories: true)
        try "# search\n".write(to: projectDir.appendingPathComponent("README.md"), atomically: true, encoding: .utf8)
        let (_, projectBody) = try await Self.requestJSON(
            method: "POST",
            url: server.baseURL.appendingPathComponent("/api/projects"),
            token: server.token,
            body: ["source": ["type": "local", "path": projectDir.path]]
        )
        let projectId = try XCTUnwrap((projectBody["project"] as? [String: Any])?["id"] as? String)
        let (_, started) = try await Self.requestJSON(
            method: "POST",
            url: server.baseURL.appendingPathComponent("/api/sessions"),
            token: server.token,
            body: [
                "projectId": projectId,
                "provider": "codex",
                "purpose": "Search jump ios e2e",
                "input": ["text": Self.text(turn: 1)]
            ]
        )
        let sessionId = try XCTUnwrap(started["sessionId"] as? String)
        try await waitForTurns(server, sessionId: sessionId, count: 1)
        for turn in 2...Self.turns {
            let (status, reply) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/sessions/\(sessionId)/messages"),
                token: server.token,
                body: ["input": ["text": Self.text(turn: turn)], "whenBusy": "queue"]
            )
            XCTAssertLessThan(status, 300, "\(reply)")
            try await waitForTurns(server, sessionId: sessionId, count: turn)
        }
        return (projectId, sessionId)
    }

    private static func elements(in window: NSWindow) -> [NSAccessibilityElementProtocol] {
        var found: [NSAccessibilityElementProtocol] = []
        var queue: [Any] = [window]
        while !queue.isEmpty {
            let next = queue.removeFirst()
            if let element = next as? NSAccessibilityElementProtocol { found.append(element) }
            queue += (next as AnyObject).accessibilityChildren?() ?? []
            if let table = next as? NSTableView {
                queue += (0..<table.numberOfRows).compactMap { table.rowView(atRow: $0, makeIfNecessary: true) }
            }
        }
        return found
    }

    private static func element(_ id: String, in window: NSWindow) -> AnyObject? {
        window.contentView?.layoutSubtreeIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.02))
        return elements(in: window).first { ($0 as AnyObject).accessibilityIdentifier?() == id } as AnyObject?
    }

    private func wait(_ message: String, _ condition: () -> Bool) async throws {
        let limit = Date().addingTimeInterval(15)
        while Date() < limit {
            if condition() { return }
            try await Task.sleep(for: .milliseconds(50))
        }
        XCTFail("기다렸지만 바뀌지 않았습니다: \(message)")
    }

    private func openFromSearch(
        _ phone: Phone,
        seeded: (projectId: String, sessionId: String),
        query: String,
        itemId: String
    ) async throws {
        let session = ProjectSessionSummary(
            id: seeded.sessionId, projectId: seeded.projectId, title: "낭독회 준비", status: "idle", provider: "codex"
        )
        let project = ProjectSummary(
            id: seeded.projectId, name: "search-project", path: "/tmp/search-project", activeSessions: 1,
            needsYouCount: 0, cardState: .working, sessions: [session]
        )
        let projects = ProjectsStore(initialState: ProjectsState(projects: [project]), reducer: ProjectsReducer()) { _, _ in }
        let connection = ConnectionStore(
            initialState: ConnectionState(profiles: [phone.profile], activeProfileId: phone.profile.id),
            reducer: ConnectionReducer()
        ) { _, _ in }
        let repository = phone.repository
        let host = SearchHitHost(
            makeStore: { AppStores.makeProjectSessionStore(projectRepo: repository, fetchDetail: $0) },
            conversation: { target, store in
                ProjectSessionView(
                    sessionId: target.sessionId, projectName: target.projectName,
                    initialTitle: target.title, store: store
                )
            }
        )
        let view = TranscriptSearch(
            store: projects, connection: connection, initialQuery: query,
            workspaceOverride: repository.workspace(for: phone.profile),
            open: { _, _ in XCTFail("검색 창 안에서 열어야 합니다") }
        )
        .environment(\.searchHitHost, host)
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 360, height: 600),
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        window.isReleasedWhenClosed = false
        let hostView = NSHostingView(rootView: view)
        hostView.frame = NSRect(x: 0, y: 0, width: 360, height: 600)
        window.contentView = hostView
        window.orderFrontRegardless()
        hostView.layoutSubtreeIfNeeded()
        defer { window.close() }
        let row = "transcript-search-hit-\(itemId)"
        try await wait("검색 결과") { Self.element(row, in: window) != nil }
        _ = Self.element(row, in: window)?.accessibilityPerformPress?()
        try await wait("찾은 메시지") {
            guard let frame = Self.element("session-search-anchor", in: window)?.accessibilityFrame?() else {
                return false
            }
            return frame.height > 0 && NSRect(x: 0, y: 0, width: 360, height: 600).intersects(frame)
        }
    }

    func testASearchResultOpensAtItsMessageWithoutDownloadingTheWholeConversation() async throws {
        guard let rawServerBin = ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"]?
            .trimmingCharacters(in: .whitespacesAndNewlines),
              !rawServerBin.isEmpty,
              FileManager.default.isExecutableFile(atPath: rawServerBin) else {
            return XCTFail("AFDESK_SERVER_BIN must point to an executable af-desk-server binary")
        }
        let setter = NSSelectorFromString("accessibilitySetValue:forAttribute:")
        NSApplication.shared.perform(setter, with: NSNumber(value: true), with: "AXEnhancedUserInterface" as NSString)
        let server = try RealAfDeskServerHandle.start(
            serverBinPath: rawServerBin,
            migrationsDir: repoRootFromTestFile()
                .appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true)
        )
        do {
            let seeded = try await seed(Desk(server))
            let standard = try await phone(Desk(server), scope: .standard)
            let readonly = try await phone(Desk(server), scope: .readonly)
            let total = try await standard.repository.fetchSessionDetail(sessionId: seeded.sessionId).messages.count

            for (handset, marker) in [(standard, "SEARCHMARK_OLD"), (readonly, "SEARCHMARK_RECENT")] {
                let workspace = handset.repository.workspace(for: handset.profile)
                let page = try await workspace.search(marker, projectId: nil, cursor: nil)
                let hit = try XCTUnwrap(page.hits.first { $0.sessionId == seeded.sessionId })
                let found = try await workspace.sessionWindow(sessionId: seeded.sessionId, itemId: hit.itemId)
                XCTAssertEqual(found.anchor, .message(hit.itemId))
                XCTAssertLessThan(found.detail.messages.count, total)
                XCTAssertTrue(found.hasEarlierTurns)
                try await openFromSearch(handset, seeded: seeded, query: marker, itemId: hit.itemId)
            }

            let gone = try await standard.repository.workspace(for: standard.profile)
                .sessionWindow(sessionId: seeded.sessionId, itemId: "no-such-item")
            XCTAssertEqual(gone.anchor, .missing)
            XCTAssertFalse(gone.detail.messages.isEmpty)

            let (deniedStatus, _) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/sessions/\(seeded.sessionId)/messages"),
                token: readonly.token,
                body: ["input": ["text": "읽기 전용"], "whenBusy": "queue"]
            )
            XCTAssertEqual(deniedStatus, 403)

            await server.stop()
        } catch {
            await server.stop()
            throw error
        }
    }
}
#endif
