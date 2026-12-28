@testable import AgentFlowData
import AgentFlowDesignSystem
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import SwiftUI
import XCTest

final class ProjectModeFastModePerfTests: XCTestCase {
    func testProjectModeCapabilitiesAndProjectDecodingFailClosed() throws {
        let availableJSON = """
        {
          "capabilities": {
            "schema": 1,
            "items": {
              "projects.modes": { "state": "available" }
            }
          },
          "projects": [
            {
              "id": "p-gen",
              "name": "기획",
              "path": "/work/plan",
              "isGitRepo": false,
              "projectMode": "general",
              "codeScopeGlobs": null
            },
            {
              "id": "p-mix",
              "name": "혼합",
              "path": "/work/mix",
              "isGitRepo": true,
              "projectMode": "mixed",
              "codeScopeGlobs": ["src/**", "tests/**"]
            },
            {
              "id": "p-code",
              "name": "코드",
              "path": "/work/code",
              "isGitRepo": true,
              "projectMode": "coding",
              "codeScopeGlobs": null
            },
            {
              "id": "p-unknown",
              "name": "미지",
              "path": "/work/unknown",
              "isGitRepo": false,
              "projectMode": "experimental"
            },
            {
              "id": "p-missing",
              "name": "누락",
              "path": "/work/missing",
              "isGitRepo": false
            }
          ]
        }
        """
        let dto = try JSONDecoder().decode(SnapshotResponseDTO.self, from: Data(availableJSON.utf8))
        let caps = DtoMapper.mapPhaseBCapabilities(dto.capabilities)
        XCTAssertTrue(caps.supportsProjectsModes)

        let projects = DtoMapper.mapRegisteredProjects(dto)
        XCTAssertEqual(projects.count, 5)
        XCTAssertEqual(projects[0].projectMode, .general)
        XCTAssertTrue(projects[0].isGeneralProject)
        XCTAssertNil(projects[0].codeScopeGlobs)
        XCTAssertEqual(projects[1].projectMode, .mixed)
        XCTAssertFalse(projects[1].isGeneralProject)
        XCTAssertEqual(projects[1].codeScopeGlobs, ["src/**", "tests/**"])
        XCTAssertEqual(projects[2].projectMode, .coding)
        XCTAssertFalse(projects[2].isGeneralProject)
        XCTAssertNil(projects[3].projectMode)
        XCTAssertFalse(projects[3].isGeneralProject)
        XCTAssertNil(projects[4].projectMode)
        XCTAssertFalse(projects[4].isGeneralProject)

        let wrongSchemaJSON = """
        {
          "capabilities": {
            "schema": 2,
            "items": {
              "projects.modes": { "state": "available" }
            }
          }
        }
        """
        let wrongSchema = try JSONDecoder().decode(SnapshotResponseDTO.self, from: Data(wrongSchemaJSON.utf8))
        XCTAssertFalse(DtoMapper.mapPhaseBCapabilities(wrongSchema.capabilities).supportsProjectsModes)

        let unavailableJSON = """
        {
          "capabilities": {
            "schema": 1,
            "items": {
              "projects.modes": { "state": "unavailable", "reason": "disabled" }
            }
          }
        }
        """
        let unavailable = try JSONDecoder().decode(SnapshotResponseDTO.self, from: Data(unavailableJSON.utf8))
        XCTAssertFalse(DtoMapper.mapPhaseBCapabilities(unavailable.capabilities).supportsProjectsModes)
    }

    @MainActor
    func testProjectModeCreateEmptyGeneralAccepts201WithoutRegistrationAndOmitsModeWhenNil() async throws {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [ProjectModeURLProtocol.self]
        let api = AgentFlowAPIClient(session: URLSession(configuration: config))
        let profiles = RemoteProfileStore(tokenStore: ProjectModeTokenStore(), apiClient: api)
        let baseURL = try XCTUnwrap(URL(string: "https://desk.tail.ts.net"))
        let profile = RemoteHostProfile(id: baseURL.absoluteString, label: "Desk", baseURL: baseURL, scope: .standard)
        try await profiles.saveProfile(profile, bearerToken: "tok_test")
        _ = try await profiles.selectProfile(id: profile.id)
        let workspace = WorkspaceClient(api: api, profiles: profiles, host: profile)

        ProjectModeURLProtocol.configure([
            (201, #"{"project":{"id":"p-gen-1","path":"/home/owner/AgentFlow/원고","isGitRepo":false,"projectMode":"general","codeScopeGlobs":null},"created":true}"#),
            (200, #"{"code":0,"registration":{"project":{"id":"p-code-1","path":"/home/owner/AgentFlow/앱"},"kit":{"action":"none"}}}"#)
        ])

        let general = try await workspace.createEmpty(name: "원고", projectMode: .general)
        XCTAssertEqual(general.id, "p-gen-1")
        XCTAssertEqual(general.path, "/home/owner/AgentFlow/원고")
        XCTAssertEqual(general.projectMode, .general)
        XCTAssertEqual(general.isGitRepo, false)

        let legacy = try await workspace.createEmpty(name: "앱", projectMode: nil)
        XCTAssertEqual(legacy.id, "p-code-1")
        XCTAssertEqual(legacy.path, "/home/owner/AgentFlow/앱")
        XCTAssertNil(legacy.projectMode)
        XCTAssertNil(legacy.isGitRepo)

        do {
            _ = try await workspace.createEmpty(name: "혼합", projectMode: .mixed)
            XCTFail("Expected mixed mode to be rejected")
        } catch DomainError.serverRefused(let code, _) {
            XCTAssertEqual(code, "invalid_request")
        }

        let requests = ProjectModeURLProtocol.capturedRequests()
        XCTAssertEqual(requests.count, 2)
        XCTAssertEqual(requests[0].path, "/api/projects/empty")
        XCTAssertEqual(requests[0].bodyJSON?["name"] as? String, "원고")
        XCTAssertEqual(requests[0].bodyJSON?["projectMode"] as? String, "general")
        XCTAssertEqual(requests[1].path, "/api/projects/empty")
        XCTAssertEqual(requests[1].bodyJSON?["name"] as? String, "앱")
        XCTAssertNil(requests[1].bodyJSON?["projectMode"])

        XCTAssertTrue(
            WorkspaceClient.emptyProjectErrorMessage(
                for: DomainError.serverRefused(code: "project_create_failed", message: "")
            ).contains("일반 프로젝트")
        )
    }

    func testProjectModeTabFilteringAndDeepLinkRedirect() {
        let general = ProjectSummary(
            id: "p-g",
            name: "기획서",
            path: "/g",
            activeSessions: 0,
            needsYouCount: 0,
            cardState: .idle,
            projectMode: .general
        )
        let coding = ProjectSummary(
            id: "p-c",
            name: "서버",
            path: "/c",
            activeSessions: 0,
            needsYouCount: 0,
            cardState: .idle,
            projectMode: .coding
        )
        let unknown = ProjectSummary(
            id: "p-u",
            name: "기타",
            path: "/u",
            activeSessions: 0,
            needsYouCount: 0,
            cardState: .idle
        )

        XCTAssertEqual(ProjectPage.tabs(for: general), [.overview, .pm])
        XCTAssertEqual(ProjectPage.tools(for: general), [.archive, .environment, .vision])
        XCTAssertEqual(ProjectPage.tabs(for: coding), ProjectPage.tabs)
        XCTAssertEqual(ProjectPage.tools(for: coding), ProjectPage.tools)
        XCTAssertEqual(ProjectPage.tabs(for: unknown), ProjectPage.tabs)

        let redirectedTasks = ProjectPage.sanitizedPage(.tasks, for: general)
        XCTAssertEqual(redirectedTasks.page, .overview)
        XCTAssertEqual(redirectedTasks.redirectedNotice, ProjectPage.generalTabRedirectMessage)

        let redirectedGithub = ProjectPage.sanitizedPage(.github, for: general)
        XCTAssertEqual(redirectedGithub.page, .overview)
        XCTAssertEqual(redirectedGithub.redirectedNotice, ProjectPage.generalTabRedirectMessage)

        let untouchedCoding = ProjectPage.sanitizedPage(.tasks, for: coding)
        XCTAssertEqual(untouchedCoding.page, .tasks)
        XCTAssertNil(untouchedCoding.redirectedNotice)
    }

    func testFastModeServiceTiersDecodeEncodePillAndReset() throws {
        let catalogJSON = """
        {
          "models": [
            {
              "accountId": "acc-1",
              "provider": "vendor-alpha",
              "model": "alpha-one",
              "label": "Alpha One",
              "efforts": ["low", "medium", "high"],
              "defaultEffort": "medium",
              "serviceTiers": [
                { "id": "fast", "label": "Fast", "description": "2배 속도 · 사용량 증가" },
                { "id": "ultrafast", "label": "Ultra", "description": "가장 빠른 응답" }
              ],
              "serviceTier": "ultrafast"
            },
            {
              "accountId": "acc-1",
              "provider": "vendor-alpha",
              "model": "alpha-two",
              "label": "Alpha Two",
              "serviceTiers": ["standard", "fast"],
              "tierNotes": { "fast": "빠른 응답 · 사용량 증가" }
            },
            {
              "accountId": "acc-2",
              "provider": "vendor-beta",
              "model": "beta-custom",
              "label": "Beta Custom",
              "serviceTiers": [
                { "id": "turbo", "label": "터보", "description": "커스텀 속도" }
              ]
            },
            {
              "accountId": "acc-2",
              "provider": "vendor-beta",
              "model": "beta-plain",
              "label": "Beta Plain",
              "serviceTiers": []
            }
          ]
        }
        """
        let catalog = try JSONDecoder().decode(ComposerCatalogDTO.self, from: Data(catalogJSON.utf8))
        let alphaOne = catalog.models[0]
        let alphaTwo = catalog.models[1]
        let betaCustom = catalog.models[2]
        let betaPlain = catalog.models[3]

        XCTAssertEqual(alphaOne.serviceTiers.map(\.id), ["fast", "ultrafast"])
        XCTAssertEqual(alphaOne.serviceTier, "ultrafast")
        XCTAssertEqual(alphaTwo.serviceTiers.map(\.id), ["fast"])
        XCTAssertEqual(alphaTwo.serviceTiers.first?.description, "빠른 응답 · 사용량 증가")
        XCTAssertNil(alphaTwo.serviceTier)
        XCTAssertEqual(betaPlain.serviceTiers, [])

        XCTAssertEqual(ComposerModelFormatters.chipTitle(selection: alphaOne, current: nil), "Alpha One · 초고속")
        XCTAssertEqual(ComposerModelFormatters.chipTitle(selection: alphaOne.withServiceTier("fast"), current: nil), "Alpha One · 빠름")
        XCTAssertEqual(ComposerModelFormatters.chipTitle(selection: alphaOne.withServiceTier(nil), current: nil), "Alpha One")
        XCTAssertEqual(ComposerModelFormatters.chipTitle(selection: betaCustom.withServiceTier("turbo"), current: nil), "Beta Custom · 터보")
        XCTAssertEqual(ComposerModelFormatters.chipTitle(selection: betaPlain, current: nil), "Beta Plain")

        let downgraded = ComposerModelFormatters.resolvedSelection(option: alphaTwo, current: alphaOne)
        XCTAssertNil(downgraded.serviceTier)

        let keptFast = ComposerModelFormatters.resolvedSelection(option: alphaTwo, current: alphaOne.withServiceTier("fast"))
        XCTAssertEqual(keptFast.serviceTier, "fast")

        let clearedOnUnsupported = ComposerModelFormatters.resolvedSelection(option: betaPlain, current: keptFast)
        XCTAssertNil(clearedOnUnsupported.serviceTier)

        let reconciled = ComposerModelFormatters.reconcileSelection(
            ComposerModel(
                accountId: "acc-1",
                provider: "vendor-alpha",
                model: "alpha-two",
                label: "Alpha Two",
                serviceTiers: [ModelServiceTier(id: "ultrafast", label: "Ultra")],
                serviceTier: "ultrafast"
            ),
            catalog: catalog.models
        )
        XCTAssertNotNil(reconciled)
        XCTAssertNil(reconciled?.serviceTier)

        let sendFast = SendSessionMessageRequestDTO(text: "hi", model: keptFast)
        let fastJson = try XCTUnwrap(JSONSerialization.jsonObject(with: try JSONEncoder().encode(sendFast)) as? [String: Any])
        XCTAssertEqual((fastJson["modelSelection"] as? [String: Any])?["serviceTier"] as? String, "fast")

        let sendReset = SendSessionMessageRequestDTO(text: "normal", model: alphaOne.withServiceTier(nil))
        let resetJson = try XCTUnwrap(JSONSerialization.jsonObject(with: try JSONEncoder().encode(sendReset)) as? [String: Any])
        let resetSelection = try XCTUnwrap(resetJson["modelSelection"] as? [String: Any])
        XCTAssertTrue(resetSelection.keys.contains("serviceTier"))
        XCTAssertTrue(resetSelection["serviceTier"] is NSNull)

        let sendUntouched = SendSessionMessageRequestDTO(text: "plain", model: alphaTwo)
        let untouchedJson = try XCTUnwrap(JSONSerialization.jsonObject(with: try JSONEncoder().encode(sendUntouched)) as? [String: Any])
        let untouchedSelection = try XCTUnwrap(untouchedJson["modelSelection"] as? [String: Any])
        XCTAssertNil(untouchedSelection["serviceTier"])

        let snapshotJSON = """
        {
          "sessions": [
            {"id": "s1", "projectId": "p1", "title": "Fast", "status": "idle", "serviceTier": "fast"},
            {"id": "s2", "projectId": "p1", "title": "Std", "status": "idle", "serviceTier": "standard"},
            {"id": "s3", "projectId": "p1", "title": "None", "status": "idle"}
          ]
        }
        """
        let snap = try JSONDecoder().decode(SnapshotResponseDTO.self, from: Data(snapshotJSON.utf8))
        let mapped = try XCTUnwrap(snap.sessions).map { DtoMapper.mapProjectSession($0) }
        XCTAssertEqual(mapped[0].serviceTier, "fast")
        XCTAssertNil(mapped[1].serviceTier)
        XCTAssertNil(mapped[2].serviceTier)
    }

    func testFastModePerConversationIsolationAndRemoteResync() {
        let reducer = ProjectSessionReducer()
        let fastModel = ComposerModel(
            accountId: "acc-1",
            provider: "vendor-x",
            model: "model-x",
            label: "Model X",
            serviceTiers: [ModelServiceTier(id: "fast", label: "Fast", description: "2배 속도")],
            serviceTier: "fast"
        )
        let s1 = ProjectSessionSummary(id: "s1", projectId: "p1", title: "One", status: "idle", provider: "vendor-x", model: "model-x")
        let s2 = ProjectSessionSummary(id: "s2", projectId: "p1", title: "Two", status: "idle", provider: "vendor-x", model: "model-x")

        var state = reducer.reduce(state: ProjectSessionState(), intent: .open(sessionId: "s1", projectName: "P", cachedSession: s1)).state
        state = reducer.reduce(state: state, intent: .selectModel(fastModel)).state
        XCTAssertEqual(state.selectedModel?.serviceTier, "fast")

        state = reducer.reduce(state: state, intent: .open(sessionId: "s2", projectName: "P", cachedSession: s2)).state
        XCTAssertNil(state.selectedModel)

        state = reducer.reduce(state: state, intent: .selectModel(fastModel)).state
        let remoteTierChanged = s2.withServiceTier("fast")
        state = reducer.reduce(state: state, intent: .refresh).state
        state = reducer.reduce(
            state: state,
            intent: .loaded(ProjectSessionDetail(session: remoteTierChanged, messages: []), generation: state.loadGeneration)
        ).state
        XCTAssertNil(state.selectedModel)
        XCTAssertEqual(state.session?.serviceTier, "fast")
    }

    func testPreParsedTimestampsAndDrawerSessionGrouping() throws {
        let pinnedOld = ProjectSessionSummary(
            id: "s-old",
            projectId: "p1",
            title: "Old Pin",
            status: "idle",
            updatedAt: Date(timeIntervalSince1970: 100),
            pinnedAt: "2026-12-28T09:00:00Z",
            createdAt: "2026-12-27T01:00:00.250Z"
        )
        let pinnedNew = ProjectSessionSummary(
            id: "s-new",
            projectId: "p1",
            title: "New Pin",
            status: "idle",
            updatedAt: Date(timeIntervalSince1970: 200),
            pinnedAt: "2026-12-28T10:00:00.500Z"
        )
        XCTAssertNotNil(pinnedOld.pinnedAtDate)
        XCTAssertNotNil(pinnedOld.createdAtDate)
        XCTAssertNotNil(pinnedNew.pinnedAtDate)
        XCTAssertTrue(ConversationPinOrdering.pinnedBefore(pinnedNew, pinnedOld))

        let encoded = try JSONEncoder().encode(pinnedOld)
        let decoded = try JSONDecoder().decode(ProjectSessionSummary.self, from: encoded)
        XCTAssertEqual(decoded.pinnedAtDate, pinnedOld.pinnedAtDate)
        XCTAssertEqual(decoded.createdAtDate, pinnedOld.createdAtDate)

        let running = ProjectSessionSummary(id: "s-run", projectId: "p1", title: "Running", status: "running", updatedAt: Date(timeIntervalSince1970: 300))
        let idle = ProjectSessionSummary(id: "s-idle", projectId: "p2", title: "Idle", status: "idle", updatedAt: Date(timeIntervalSince1970: 150))
        let general = ProjectSessionSummary(id: "s-gen", projectId: "", title: "General", status: "idle", updatedAt: Date(timeIntervalSince1970: 250))

        let p1 = ProjectSummary(id: "p1", name: "Alpha", path: "/a", activeSessions: 3, needsYouCount: 0, cardState: .working, sessions: [pinnedOld, pinnedNew, running])
        let p2 = ProjectSummary(id: "p2", name: "Beta", path: "/b", activeSessions: 1, needsYouCount: 0, cardState: .idle, sessions: [idle])

        let allGroups = HomeDrawerSessionGroups.build(
            for: HomeDrawerGroupingKey(
                projects: [p1, p2],
                projectlessSessions: [general],
                workspaceContext: .empty,
                query: "",
                filter: .all
            )
        )
        XCTAssertEqual(allGroups.pinned.map(\.id), ["s-new", "s-old"])
        XCTAssertEqual(allGroups.generalSessions.map(\.id), ["s-gen"])
        XCTAssertEqual(allGroups.visibleProjects.map(\.id), ["p1", "p2"])
        XCTAssertEqual(allGroups.sessionsByProjectId["p1"]?.map(\.session.id), ["s-run"])
        XCTAssertEqual(allGroups.sessionsByProjectId["p2"]?.map(\.session.id), ["s-idle"])

        let runningGroups = HomeDrawerSessionGroups.build(
            for: HomeDrawerGroupingKey(
                projects: [p1, p2],
                projectlessSessions: [general],
                workspaceContext: .empty,
                query: "",
                filter: .running
            )
        )
        XCTAssertEqual(runningGroups.visibleProjects.map(\.id), ["p1"])
        XCTAssertEqual(runningGroups.generalSessions, [])
        XCTAssertEqual(runningGroups.sessionsByProjectId["p1"]?.map(\.session.id), ["s-run"])
    }

    #if os(macOS)
    @MainActor
    func testProjectModeUiAndFastModePickerSheet() async throws {
        let stdDesk = try await ScreenActionDesk(scope: .standard)
        let conn = ConnectionStore(
            initialState: ConnectionState(profiles: [stdDesk.profile], activeProfileId: stdDesk.profile.id),
            reducer: ConnectionReducer()
        ) { _, _ in }
        let legacyProjects = ProjectsStore(
            initialState: ProjectsState(serverCapabilities: .unavailable),
            reducer: ProjectsReducer()
        ) { _, _ in }
        let legacyScreen = HostedScreen(
            AddProjectForm(store: legacyProjects, connection: conn, onRefresh: {}, onOpen: { _ in }),
            width: 390,
            height: 700
        )
        legacyScreen.settle()
        XCTAssertNil(legacyScreen.element("empty-project-mode-picker"))
        legacyScreen.close()

        let modesProjects = ProjectsStore(
            initialState: ProjectsState(serverCapabilities: PhaseBServerCapabilities(schema: 1, projectsModes: .available)),
            reducer: ProjectsReducer()
        ) { _, _ in }
        let modesScreen = HostedScreen(
            AddProjectForm(store: modesProjects, connection: conn, onRefresh: {}, onOpen: { _ in }),
            width: 390,
            height: 700
        )
        modesScreen.settle()
        XCTAssertNotNil(modesScreen.element("empty-project-mode-picker"))
        modesScreen.close()

        let general = ProjectSummary(
            id: "p-gen",
            name: "문서함",
            path: "/docs",
            activeSessions: 0,
            needsYouCount: 0,
            cardState: .idle,
            projectMode: .general
        )
        var page: ProjectPage = .tasks
        let wsScreen = HostedScreen(
            ProjectWorkspace(
                project: general,
                store: modesProjects,
                connection: conn,
                open: nil,
                onNewSession: nil,
                page: Binding(get: { page }, set: { page = $0 })
            ),
            width: 390,
            height: 700
        )
        wsScreen.settle()
        XCTAssertNil(wsScreen.element("project-tasks"))
        XCTAssertNotNil(wsScreen.element("project-general-tab-redirect-notice"))
        XCTAssertEqual(page, .overview)
        wsScreen.close()

        let fastModel = ComposerModel(
            accountId: "acc-1",
            provider: "vendor-x",
            model: "x-fast",
            label: "X Fast",
            serviceTiers: [
                ModelServiceTier(id: "fast", label: "Fast", description: "2배 속도 · 사용량 증가"),
                ModelServiceTier(id: "ultrafast", label: "Ultra", description: "가장 빠른 응답")
            ]
        )
        let plainModel = ComposerModel(
            accountId: "acc-1",
            provider: "vendor-x",
            model: "x-plain",
            label: "X Plain",
            serviceTiers: []
        )
        var picked: ComposerModel? = fastModel
        let fastSheet = HostedScreen(
            ComposerModelSheet(
                target: .session("s1"),
                currentProvider: "vendor-x",
                currentModel: "x-fast",
                autonomy: nil,
                selection: Binding(get: { picked }, set: { picked = $0 }),
                models: [fastModel, plainModel],
                error: nil,
                onClose: {}
            ),
            width: 390,
            height: 760
        )
        fastSheet.settle()
        XCTAssertNotNil(fastSheet.element("composer-option-speed"))
        fastSheet.close()

        var plainPicked: ComposerModel? = plainModel
        let plainSheet = HostedScreen(
            ComposerModelSheet(
                target: .session("s1"),
                currentProvider: "vendor-x",
                currentModel: "x-plain",
                autonomy: nil,
                selection: Binding(get: { plainPicked }, set: { plainPicked = $0 }),
                models: [fastModel, plainModel],
                error: nil,
                onClose: {}
            ),
            width: 390,
            height: 760
        )
        plainSheet.settle()
        XCTAssertNil(plainSheet.element("composer-option-speed"))
        plainSheet.close()
    }
    #endif
}

private final class ProjectModeTokenStore: SecureTokenStore, @unchecked Sendable {
    private let lock = NSLock()
    private var tokens: [String: String] = [:]

    func saveToken(_ token: String, forKey key: String) { lock.withLock { tokens[key] = token } }
    func loadToken(forKey key: String) -> String? { lock.withLock { tokens[key] } }
    func deleteToken(forKey key: String) { lock.withLock { tokens[key] = nil } }
}

private final class ProjectModeURLProtocol: URLProtocol, @unchecked Sendable {
    struct CapturedRequest {
        let method: String
        let path: String
        let bodyJSON: [String: Any]?
    }

    private static let lock = NSLock()
    nonisolated(unsafe) private static var queue: [(Int, String)] = []
    nonisolated(unsafe) private static var requests: [CapturedRequest] = []

    static func configure(_ responses: [(Int, String)]) {
        lock.lock()
        defer { lock.unlock() }
        queue = responses
        requests = []
    }

    static func capturedRequests() -> [CapturedRequest] {
        lock.lock()
        defer { lock.unlock() }
        return requests
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        let bodyData = readBody(from: request)
        let bodyJSON = bodyData.flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] }
        let path = request.url?.path ?? ""
        let method = request.httpMethod ?? "GET"

        let next: (Int, String)
        Self.lock.lock()
        Self.requests.append(CapturedRequest(method: method, path: path, bodyJSON: bodyJSON))
        next = Self.queue.isEmpty ? (500, "{}") : Self.queue.removeFirst()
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

    private func readBody(from request: URLRequest) -> Data? {
        if let body = request.httpBody { return body }
        guard let stream = request.httpBodyStream else { return nil }
        stream.open()
        defer { stream.close() }
        var data = Data()
        let buffer = UnsafeMutablePointer<UInt8>.allocate(capacity: 1024)
        defer { buffer.deallocate() }
        while stream.hasBytesAvailable {
            let count = stream.read(buffer, maxLength: 1024)
            if count <= 0 { break }
            data.append(buffer, count: count)
        }
        return data
    }
}
