#if os(macOS)
@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Factory
import SwiftUI
import XCTest

private final class ArchiveDeskProtocol: URLProtocol, @unchecked Sendable {
    typealias Reply = (status: Int, json: String)
    private static let lock = NSLock()
    nonisolated(unsafe) private static var replies: [String: Reply] = [:]
    nonisolated(unsafe) private static var received: [String] = []

    static func reset() { lock.withLock { replies = [:]; received = [] } }
    static func reply(_ route: String, status: Int = 200, _ json: String) { lock.withLock { replies[route] = (status, json) } }
    static func count(_ route: String) -> Int { lock.withLock { received.count { $0 == route } } }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func stopLoading() {}

    override func startLoading() {
        let route = "\(request.httpMethod ?? "GET") \(request.url?.path ?? "")"
        let reply = Self.lock.withLock {
            Self.received.append(route)
            return Self.replies[route] ?? (404, #"{"error":{"code":"not_found","message":"없는 경로"}}"#)
        }
        let response = HTTPURLResponse(
            url: request.url!, statusCode: reply.status, httpVersion: "HTTP/1.1",
            headerFields: ["Content-Type": "application/json"]
        )!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data(reply.json.utf8))
        client?.urlProtocolDidFinishLoading(self)
    }
}

private final class ArchiveTokenStore: SecureTokenStore, @unchecked Sendable {
    private let lock = NSLock()
    private var tokens: [String: String] = [:]

    func saveToken(_ token: String, forKey key: String) throws { lock.withLock { tokens[key] = token } }
    func loadToken(forKey key: String) -> String? { lock.withLock { tokens[key] } }
    func deleteToken(forKey key: String) { lock.withLock { tokens[key] = nil } }
}

@MainActor
final class ArchivedConversationTests: XCTestCase {
    private let openPm = #"{"id":"s-pm","projectId":"p","title":"봄 모집 준비","status":"idle","role":"pm","updatedAt":"2026-12-02T00:00:00.000Z"}"#
    private let archivedPm = #"{"id":"s-pm","projectId":"p","title":"봄 모집 준비","status":"archived","role":"pm","archivedAt":"2026-12-23T00:00:00Z"}"#
    private let restoreRoute = "POST /api/sessions/s-pm/unarchive"
    private let project = ProjectSummary(
        id: "p", name: "독서 모임", path: "/p", activeSessions: 0, needsYouCount: 0, cardState: .idle, sessions: []
    )

    override func setUp() async throws {
        resetDependencies()
        ArchiveDeskProtocol.reset()
    }

    override func tearDown() async throws {
        resetDependencies()
    }

    private func resetDependencies() {
        Container.shared.manager.reset()
        Scope.singleton.reset()
    }

    private func connect(scope: MobileScope = .standard) async throws -> ConnectionStore {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [ArchiveDeskProtocol.self]
        let api = AgentFlowAPIClient(session: URLSession(configuration: configuration))
        let profiles = RemoteProfileStore(tokenStore: ArchiveTokenStore(), apiClient: api)
        for saved in await profiles.loadProfiles() { try await profiles.deleteProfile(id: saved.id) }
        let profile = RemoteHostProfile(
            id: "https://desk.tail.ts.net", label: "desk",
            baseURL: try XCTUnwrap(URL(string: "https://desk.tail.ts.net")), environmentId: "env-desk", scope: scope
        )
        try await profiles.saveProfile(profile, bearerToken: "desk-token")
        _ = try await profiles.selectProfile(id: profile.id)
        Container.shared.apiClient.register { api }
        Container.shared.remoteProfileStore.register { profiles }
        return ConnectionStore(
            initialState: ConnectionState(profiles: [profile], activeProfileId: profile.id), reducer: ConnectionReducer()
        ) { _, _ in }
    }

    private func archive(_ connection: ConnectionStore, open: @escaping (String) -> Void = { _ in }) -> RenderedScreen {
        let projects = ProjectsStore(initialState: ProjectsState(projects: [project]), reducer: ProjectsReducer()) { _, _ in }
        return RenderedScreen(
            ArchivedSessions(project: project, store: projects, connection: connection) { session, _ in open(session.id) },
            width: 320
        )
    }

    private func appeared(_ id: String, on screen: RenderedScreen) async {
        await waitUntilShown(id) {
            screen.settle()
            return screen.element(id) != nil
        }
    }

    func testAnArchivedConversationLeavesTheListOnlyAfterTheServerAccepts() async throws {
        let connection = try await connect()
        ArchiveDeskProtocol.reply("GET /api/sessions", "[\(archivedPm)]")
        var opened: [String] = []
        let screen = archive(connection) { opened.append($0) }
        defer { screen.close() }
        await appeared("archived-restore-s-pm", on: screen)
        screen.press("archived-open-s-pm")
        XCTAssertEqual(opened, ["s-pm"])

        ArchiveDeskProtocol.reply(restoreRoute, status: 409, #"{"error":{"code":"worktree_identity_mismatch","message":"replaced"}}"#)
        screen.press("archived-restore-s-pm")
        await waitUntilShown("거절") {
            screen.settle()
            return ArchiveDeskProtocol.count(restoreRoute) == 1 && screen.isEnabled("archived-restore-s-pm")
        }
        XCTAssertNotNil(screen.element("archived-open-s-pm"))
        XCTAssertNil(screen.element("archived-restored"))
        XCTAssertTrue(screen.shows("작업 폴더가 다른 것으로 바뀌어서 되돌릴 수 없어요."))

        ArchiveDeskProtocol.reply(restoreRoute, #"{"session":\#(openPm),"worktree":{"status":"none","message":null},"seq":4}"#)
        ArchiveDeskProtocol.reply("GET /api/sessions", "[]")
        screen.press("archived-restore-s-pm")
        await appeared("archived-restored", on: screen)
        await waitUntilShown("목록에서 빠짐") {
            screen.settle()
            return screen.element("archived-open-s-pm") == nil
        }
        XCTAssertEqual(ArchiveDeskProtocol.count(restoreRoute), 2)
    }

    func testAReplacedWorkFolderIsExplainedOnlyWhenRestoring() async throws {
        let connection = try await connect()
        let client = try XCTUnwrap(connection.state.workspace)
        let session = ProjectSessionSummary(id: "s-pm", projectId: "p", title: "봄 모집 준비", status: "archived")
        for (code, explained) in [("worktree_identity_mismatch", true), ("worktree_retiring", false)] {
            ArchiveDeskProtocol.reply(restoreRoute, status: 409, #"{"error":{"code":"\#(code)","message":"refused"}}"#)
            do {
                _ = try await client.setArchivedOutcome(false, session: session)
                XCTFail("거절을 숨겼습니다")
            } catch let error as DomainError {
                XCTAssertEqual(error.userFacingMessageKo == "작업 폴더가 다른 것으로 바뀌어서 되돌릴 수 없어요.", explained, code)
            }
        }
    }

    func testAConversationOpenedFromTheArchiveNeverShowsAComposerEvenWhenItCannotBeRead() async throws {
        let connection = try await connect()
        ArchiveDeskProtocol.reply("GET /api/sessions", "[\(archivedPm)]")
        ArchiveDeskProtocol.reply("GET /api/sessions/s-pm", status: 500, #"{"error":{"code":"internal","message":"실패"}}"#)
        let client = try XCTUnwrap(connection.state.workspace)
        let archived = try await client.archivedSessions(projectId: "p")
        let router = AppRouter()
        router.selectedTab = .projects
        router.openConversation(try XCTUnwrap(archived.first), in: project)
        XCTAssertEqual(router.projectsPath, [
            .projectSession(projectId: "p", sessionId: "s-pm", projectName: "독서 모임", initialTitle: "봄 모집 준비")
        ])
        let known = router.knownConversation("s-pm", projectId: "p", projects: [project])
        let store = AppStores.makeProjectSessionStore(projectRepo: Container.shared.liveRepository())
        let screen = RenderedScreen(
            ProjectSessionView(
                sessionId: "s-pm", projectName: "독서 모임", initialTitle: "대화", store: store, realtimeClient: nil,
                cachedSession: known, sessionScope: .standard, hostId: "desk"
            ),
            width: 320
        )
        defer { screen.close() }
        XCTAssertNotNil(screen.element("project-composer-notice"))
        XCTAssertNil(screen.element("project-composer-field"))
        await waitUntilShown("읽기 실패") {
            screen.settle()
            return store.state.errorMessage != nil
        }
        XCTAssertNotNil(screen.element("project-composer-notice"))
        XCTAssertNil(screen.element("project-composer-field"))
    }

    func testAnOpenConversationIsTakenFromTheListAgainAfterItIsRestored() {
        let router = AppRouter()
        let archived = ProjectSessionSummary(id: "s-pm", projectId: "p", title: "봄 모집 준비", status: "archived")
        let open = ProjectSessionSummary(id: "s-pm", projectId: "p", title: "봄 모집 준비", status: "idle")
        let listed = ProjectSummary(
            id: "p", name: "독서 모임", path: "/p", activeSessions: 0, needsYouCount: 0, cardState: .idle, sessions: [open]
        )
        router.openConversation(archived, in: project)
        XCTAssertEqual(router.knownConversation("s-pm", projectId: "p", projects: [listed]), open)
        router.openConversation(open, in: project)
        XCTAssertNil(router.knownConversation("s-pm", projectId: "p", projects: [project]))
        router.openConversation(archived, in: project)
        router.reconcileProjects([])
        XCTAssertNil(router.knownConversation("s-pm", projectId: "p", projects: [project]))
    }

    func testAnArchivedConversationIsReadWithoutAComposer() async throws {
        _ = try await connect()
        ArchiveDeskProtocol.reply("GET /api/sessions/s-pm", #"{"session":\#(openPm),"items":[]}"#)
        let store = AppStores.makeProjectSessionStore(projectRepo: Container.shared.liveRepository())
        let screen = RenderedScreen(
            ProjectSessionView(
                sessionId: "s-pm", projectName: "독서 모임", initialTitle: "대화", store: store,
                realtimeClient: nil, sessionScope: .standard, hostId: "desk"
            ),
            width: 320
        )
        defer { screen.close() }
        await appeared("project-composer-field", on: screen)
        ArchiveDeskProtocol.reply("GET /api/sessions/s-pm", #"{"session":\#(archivedPm),"items":[]}"#)
        store.send(.forceRefresh)
        await appeared("project-composer-notice", on: screen)
        XCTAssertNil(screen.element("project-composer-field"))
    }

    func testEveryProvidersArchivedConversationOpensEvenWhenTheProviderIsNewOrMissing() async throws {
        let connection = try await connect()
        let providers = [#""claude""#, #""codex""#, #""agy""#, #""never-seen-provider""#, "null"]
        let rows = providers.enumerated().map { index, provider in
            #"{"id":"s-\#(index)","projectId":"p","title":"대화 \#(index)","status":"archived","role":"pm","provider":\#(provider),"archivedAt":"2026-12-23T00:00:00Z"}"#
        }
        ArchiveDeskProtocol.reply("GET /api/sessions", "[\(rows.joined(separator: ","))]")
        var opened: [String] = []
        let screen = archive(connection) { opened.append($0) }
        defer { screen.close() }
        await appeared("archived-open-s-0", on: screen)
        for index in providers.indices {
            screen.press("archived-open-s-\(index)")
            XCTAssertTrue(screen.isEnabled("archived-restore-s-\(index)"), providers[index])
        }
        XCTAssertEqual(opened, providers.indices.map { "s-\($0)" })
    }

    func testAReadonlyPhoneCanOnlyReadAnArchivedConversation() async throws {
        let connection = try await connect(scope: .readonly)
        ArchiveDeskProtocol.reply("GET /api/sessions", "[\(archivedPm)]")
        let screen = archive(connection)
        defer { screen.close() }
        await appeared("archived-open-s-pm", on: screen)
        XCTAssertNil(screen.element("archived-restore-s-pm"))
    }
}
#endif
