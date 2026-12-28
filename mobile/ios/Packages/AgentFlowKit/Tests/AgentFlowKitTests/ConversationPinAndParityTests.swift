import Foundation
import SwiftUI
import XCTest
@testable import AgentFlowData
@testable import AgentFlowDesignSystem
@testable import AgentFlowDomain
@testable import AgentFlowFeatures

final class ConversationPinAndParityTests: XCTestCase {
    func testSessionPinnedAtDecodesFromSnapshotDTO() throws {
        let json = """
        {
          "sessions": [
            {"id": "s-pinned", "projectId": "p-1", "title": "Pinned", "status": "idle", "pinnedAt": "2026-12-28T10:00:00.500Z"},
            {"id": "s-null", "projectId": "p-1", "title": "Unpinned", "status": "idle", "pinnedAt": null},
            {"id": "s-missing", "projectId": "p-1", "title": "Missing", "status": "idle"}
          ]
        }
        """
        let snapshot = try JSONDecoder().decode(SnapshotResponseDTO.self, from: Data(json.utf8))
        let sessions = try XCTUnwrap(snapshot.sessions).map { DtoMapper.mapProjectSession($0) }
        XCTAssertEqual(sessions[0].pinnedAt, "2026-12-28T10:00:00.500Z")
        XCTAssertTrue(sessions[0].isPinned)
        XCTAssertNil(sessions[1].pinnedAt)
        XCTAssertFalse(sessions[1].isPinned)
        XCTAssertNil(sessions[2].pinnedAt)
        XCTAssertFalse(sessions[2].isPinned)
    }

    func testConversationPinOrderingSortsDescTieBreaksIdAndDeduplicates() {
        let older = ProjectSessionSummary(id: "s-1", projectId: "p-1", title: "Older", status: "idle", pinnedAt: "2026-12-28T08:00:00Z")
        let tieB = ProjectSessionSummary(id: "s-b", projectId: "p-1", title: "Tie B", status: "idle", pinnedAt: "2026-12-28T09:00:00Z")
        let tieA = ProjectSessionSummary(id: "s-a", projectId: "p-2", title: "Tie A", status: "idle", pinnedAt: "2026-12-28T09:00:00Z")
        let archivedPinned = ProjectSessionSummary(id: "s-arch", projectId: "p-1", title: "Archived", status: "idle", archivedAt: "2026-12-28T10:00:00Z", pinnedAt: "2026-12-28T10:00:00Z")
        let dup = ProjectSessionSummary(id: "s-a", projectId: "p-2", title: "Tie A Dup", status: "idle", pinnedAt: "2026-12-28T09:00:00Z")
        let generalPinned = ProjectSessionSummary(id: "s-gen", projectId: "", title: "General", status: "idle", pinnedAt: "2026-12-28T11:00:00Z")
        let unpinned = ProjectSessionSummary(id: "s-u", projectId: "p-1", title: "Unpinned", status: "idle")

        let p1 = ProjectSummary(id: "p-1", name: "Alpha", path: "/alpha", activeSessions: 1, needsYouCount: 0, cardState: .idle, sessions: [older, tieB, archivedPinned, unpinned])
        let p2 = ProjectSummary(id: "p-2", name: "Beta", path: "/beta", activeSessions: 1, needsYouCount: 0, cardState: .idle, sessions: [tieA, dup])

        let allPinned = ConversationPinOrdering.collectPinned(projects: [p1, p2], projectlessSessions: [generalPinned], includeProjectless: true)
        XCTAssertEqual(allPinned.map(\.id), ["s-gen", "s-a", "s-b", "s-1"])
        XCTAssertNil(allPinned[0].project)
        XCTAssertEqual(allPinned[1].project?.name, "Beta")

        let projectOnly = ConversationPinOrdering.collectPinned(projects: [p1, p2], projectlessSessions: [generalPinned], includeProjectless: false)
        XCTAssertEqual(projectOnly.map(\.id), ["s-a", "s-b", "s-1"])

        let detailOrder = ConversationPinOrdering.sortedForProjectDetail([unpinned, older, tieB, archivedPinned])
        XCTAssertEqual(detailOrder.map(\.id), ["s-b", "s-1", "s-u", "s-arch"])
        XCTAssertFalse(archivedPinned.isPinned)
        XCTAssertNil(archivedPinned.withPinnedAt("2026-12-28T12:00:00Z").pinnedAt)
        XCTAssertEqual(older.withModel("m-1").withAutonomy(SessionAutonomy(requested: "auto")).withLinkedCardState(.working).pinnedAt, "2026-12-28T08:00:00Z")
    }

    func testRealtimeAndReducersPropagatePinnedAt() {
        let setFrame = #"{"type":"events","events":[{"seq":1,"type":"session.updated","payload":{"session":{"id":"s-1","status":"idle","pinnedAt":"2026-12-28T10:15:00Z"}}}]}"#
        let clearFrame = #"{"type":"events","events":[{"seq":2,"type":"session.updated","payload":{"session":{"id":"s-1","status":"idle","pinnedAt":null}}}]}"#
        let setEvents = DeskRealtimeFrameParser.parseSessionEvents(from: Data(setFrame.utf8), sessionId: "s-1")
        XCTAssertTrue(setEvents.contains(.pinnedUpdated(sessionId: "s-1", pinnedAt: "2026-12-28T10:15:00Z")))
        let clearEvents = DeskRealtimeFrameParser.parseSessionEvents(from: Data(clearFrame.utf8), sessionId: "s-1")
        XCTAssertTrue(clearEvents.contains(.pinnedUpdated(sessionId: "s-1", pinnedAt: nil)))

        let session = ProjectSessionSummary(id: "s-1", projectId: "p-1", title: "One", status: "idle")
        let project = ProjectSummary(id: "p-1", name: "Alpha", path: "/a", activeSessions: 1, needsYouCount: 0, cardState: .idle, sessions: [session])
        let general = ProjectSessionSummary(id: "s-g", projectId: "", title: "Gen", status: "idle")
        var projectsState = ProjectsState(projects: [project], projectlessSessions: [general])
        projectsState = ProjectsReducer().reduce(state: projectsState, intent: .sessionPinUpdated(sessionId: "s-1", pinnedAt: "2026-12-28T10:15:00Z")).state
        projectsState = ProjectsReducer().reduce(state: projectsState, intent: .sessionPinUpdated(sessionId: "s-g", pinnedAt: "2026-12-28T10:20:00Z")).state
        XCTAssertEqual(projectsState.projects.first?.sessions.first?.pinnedAt, "2026-12-28T10:15:00Z")
        XCTAssertEqual(projectsState.projectlessSessions.first?.pinnedAt, "2026-12-28T10:20:00Z")

        var sessionState = ProjectSessionState(sessionId: "s-1", session: session)
        sessionState = ProjectSessionReducer().reduce(state: sessionState, intent: .realtimePinnedUpdated(sessionId: "s-1", pinnedAt: "2026-12-28T10:15:00Z")).state
        XCTAssertEqual(sessionState.session?.pinnedAt, "2026-12-28T10:15:00Z")
        sessionState = ProjectSessionReducer().reduce(state: sessionState, intent: .realtimePinnedUpdated(sessionId: "s-1", pinnedAt: nil)).state
        XCTAssertNil(sessionState.session?.pinnedAt)
    }

    @MainActor
    func testWorkspaceClientPinPatchAndSearchIncludeArchived() async throws {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [PinParityURLProtocol.self]
        let api = AgentFlowAPIClient(session: URLSession(configuration: config))
        let profiles = RemoteProfileStore(tokenStore: PinParityTokenStore(), apiClient: api)
        let baseURL = try XCTUnwrap(URL(string: "https://desk.tail.ts.net"))
        let profile = RemoteHostProfile(id: baseURL.absoluteString, label: "Desk", baseURL: baseURL, scope: .standard)
        try await profiles.saveProfile(profile, bearerToken: "tok_test")
        _ = try await profiles.selectProfile(id: profile.id)
        let workspace = WorkspaceClient(api: api, profiles: profiles, host: profile)

        PinParityURLProtocol.configure([
            (200, #"{"id":"s-1","projectId":"p-1","title":"One","status":"idle","pinnedAt":"2026-12-28T12:00:00Z"}"#),
            (200, #"{"id":"s-1","projectId":"p-1","title":"One","status":"idle","pinnedAt":null}"#),
            (200, #"{"hits":[],"nextCursor":null}"#),
            (200, #"{"hits":[],"nextCursor":null}"#)
        ])

        let pinned = try await workspace.setSessionPinned(sessionId: "s-1", pinned: true)
        XCTAssertEqual(pinned.pinnedAt, "2026-12-28T12:00:00Z")
        let unpinned = try await workspace.setSessionPinned(sessionId: "s-1", pinned: false)
        XCTAssertNil(unpinned.pinnedAt)
        _ = try await workspace.search("hello", projectId: "p-1", cursor: nil, includeArchived: true)
        _ = try await workspace.search("hello", projectId: nil, cursor: nil, includeArchived: false)

        let requests = PinParityURLProtocol.capturedRequests()
        XCTAssertEqual(requests.count, 4)
        XCTAssertEqual(requests[0].method, "PATCH")
        XCTAssertEqual(requests[0].path, "/api/sessions/s-1")
        XCTAssertEqual(requests[0].bodyJSON?["pinned"] as? Bool, true)
        XCTAssertEqual(requests[1].method, "PATCH")
        XCTAssertEqual(requests[1].bodyJSON?["pinned"] as? Bool, false)
        XCTAssertEqual(requests[2].queryItems["includeArchived"], "true")
        XCTAssertEqual(requests[2].queryItems["projectId"], "p-1")
        XCTAssertEqual(requests[3].queryItems["includeArchived"], "false")
    }

    func testCrossPlatformParityTokensAndLabels() {
        XCTAssertEqual(NaraUsageTab.allCases, [.limits, .cost, .tokens])
        XCTAssertEqual(NaraUsageTab.allCases.map(\.labelKo), ["한도", "비용", "토큰"])

        XCTAssertEqual(ComposerModelFormatters.localizedModelLabel("Default (recommended)"), "기본 (권장)")
        XCTAssertEqual(ComposerModelFormatters.localizedModelLabel("default (recommended)"), "기본 (권장)")
        XCTAssertEqual(ComposerModelFormatters.localizedModelLabel("Model X"), "Model X")
        XCTAssertEqual(ComposerModelFormatters.defaultOptionSubtitle(currentModel: nil), "기본 (권장)")
        XCTAssertEqual(ComposerModelFormatters.defaultOptionSubtitle(currentModel: "Default (recommended)"), "기본 (권장)")
        XCTAssertEqual(ComposerModelFormatters.defaultOptionSubtitle(currentModel: "Model X"), "기본 (권장) · Model X")
        XCTAssertEqual(ComposerModelFormatters.chipTitle(selection: nil, current: "Default (recommended)"), "기본 (권장)")

        XCTAssertEqual(DeskPreference.accounts.rawValue, "모델 · 계정")
        XCTAssertEqual(DeskPreference.permissions.rawValue, "권한 · 프로젝트")
        XCTAssertEqual(DeskPreference.connectors.rawValue, "연결 · 채널")

        for palette in [AgentFlowPalette.dark, .light] {
            XCTAssertEqual(palette.selectionMark(selected: true), palette.fg)
            XCTAssertEqual(palette.selectionMark(selected: false), palette.fg4)
            XCTAssertNotEqual(palette.selectionMark(selected: true), palette.accent)
        }

        let agentsOnly = NaraLiveActivityState.resolve(deviceCount: 0, activeDeviceName: nil, activeAgentCount: 3, totalAgentCount: 5)
        if case .agentsOnly(_, _, let label, _) = agentsOnly {
            XCTAssertEqual(label, "3/5 실행 중")
        } else {
            XCTFail("Expected agentsOnly state")
        }
        let multiDevices = NaraLiveActivityState.resolve(deviceCount: 2, activeDeviceName: "Pixel 10", activeAgentCount: 0, totalAgentCount: 0)
        if case .devicesOnly(_, let label, _, _, _) = multiDevices {
            XCTAssertEqual(label, "기기 2대 열림")
        } else {
            XCTFail("Expected devicesOnly state")
        }
    }
}

private final class PinParityTokenStore: SecureTokenStore, @unchecked Sendable {
    private let lock = NSLock()
    private var tokens: [String: String] = [:]
    func saveToken(_ token: String, forKey key: String) { lock.withLock { tokens[key] = token } }
    func loadToken(forKey key: String) -> String? { lock.withLock { tokens[key] } }
    func deleteToken(forKey key: String) { lock.withLock { tokens[key] = nil } }
}

private final class PinParityURLProtocol: URLProtocol, @unchecked Sendable {
    struct Captured {
        let method: String
        let path: String
        let queryItems: [String: String]
        let bodyJSON: [String: Any]?
    }

    private static let lock = NSLock()
    nonisolated(unsafe) private static var queue: [(Int, String)] = []
    nonisolated(unsafe) private static var captured: [Captured] = []

    static func configure(_ responses: [(Int, String)]) {
        lock.lock()
        queue = responses
        captured = []
        lock.unlock()
    }

    static func capturedRequests() -> [Captured] {
        lock.lock()
        defer { lock.unlock() }
        return captured
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        let bodyData: Data? = {
            if let httpBody = request.httpBody { return httpBody }
            guard let stream = request.httpBodyStream else { return nil }
            stream.open()
            defer { stream.close() }
            var data = Data()
            var buffer = [UInt8](repeating: 0, count: 1024)
            while stream.hasBytesAvailable {
                let count = stream.read(&buffer, maxLength: buffer.count)
                if count <= 0 { break }
                data.append(buffer, count: count)
            }
            return data.isEmpty ? nil : data
        }()
        let components = request.url.flatMap { URLComponents(url: $0, resolvingAgainstBaseURL: false) }
        let query = Dictionary(uniqueKeysWithValues: (components?.queryItems ?? []).map { ($0.name, $0.value ?? "") })
        let json = bodyData.flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] }

        Self.lock.lock()
        Self.captured.append(Captured(
            method: request.httpMethod ?? "",
            path: components?.path ?? "",
            queryItems: query,
            bodyJSON: json
        ))
        let next = Self.queue.isEmpty ? (500, "{}") : Self.queue.removeFirst()
        Self.lock.unlock()

        let response = HTTPURLResponse(
            url: request.url ?? URL(string: "https://desk.tail.ts.net")!,
            statusCode: next.0,
            httpVersion: nil,
            headerFields: ["Content-Type": "application/json"]
        )!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data(next.1.utf8))
        client?.urlProtocolDidFinishLoading(self)
    }

    override func stopLoading() {}
}
