import AgentFlowDomain
import Foundation
import XCTest
@testable import AgentFlowData
@testable import AgentFlowFeatures

final class WorkspaceNavigationTests: XCTestCase {
    @MainActor
    func testProjectDrawerSwitchAndBackStayOnTheOriginatingTab() {
        let router = AppRouter()
        router.push(.projectWork(projectId: "one"))
        router.selectedTab = .projects
        router.push(.projectWork(projectId: "one"))
        router.changeWorkProject(from: "one", to: "two")
        XCTAssertEqual(router.projectsPath, [.projectWork(projectId: "two")])
        router.changeWorkProject(from: "two", to: nil)
        XCTAssertEqual(router.selectedTab, .projects)
        XCTAssertEqual(router.shellDepth, .root)
        XCTAssertEqual(router.homePath, [.projectWork(projectId: "one")])
    }

    @MainActor
    func testNotesSurviveTabChangesButRejectPreviousConnectionWrites() throws {
        let connection = ConnectionStore(initialState: ConnectionState(), reducer: ConnectionReducer()) { _, _ in }
        let profile = RemoteHostProfile(id: "local", label: "Desk", baseURL: try XCTUnwrap(URL(string: "http://127.0.0.1:4317")))
        let disconnected = DirectoryScope(connection.state)
        connection.send(.pairingSucceeded(profile, attemptId: 0))
        let current = DirectoryScope(connection.state)
        let notes = ProjectNotes()
        notes.select(current)
        notes.save("Plan", for: "atlas", in: current)
        notes.select(current)
        XCTAssertEqual(notes.value(for: "atlas", in: current), "Plan")
        XCTAssertEqual(notes.value(for: "other", in: current), "")
        let oldEditor = notes.editor(for: "atlas", in: current)
        notes.select(disconnected)
        notes.save("late", for: "atlas", in: current)
        notes.select(current)
        let newEditor = notes.editor(for: "atlas", in: current)
        XCTAssertNotEqual(oldEditor, newEditor)
        notes.save("stale", from: oldEditor)
        XCTAssertEqual(notes.value(for: "atlas", in: current), "")
        notes.save("new", from: newEditor)
        XCTAssertEqual(notes.value(for: "atlas", in: current), "new")
        notes.save("Plan", for: "atlas", in: current)
        notes.save("", for: "atlas", in: current)
        XCTAssertEqual(notes.value(for: "atlas", in: current), "")
    }

    private func project(_ index: Int, name: String? = nil) -> ProjectSummary {
        ProjectSummary(id: "p\(index)", name: name ?? "workspace-\(index)", path: "/project/\(index)", activeSessions: 0, needsYouCount: 0, cardState: .idle)
    }

    func testDeviceMenuRoutesKeepDistinctDestinations() {
        XCTAssertEqual(AppRoute.deviceSettings.initialPreference, .device)
        XCTAssertEqual(AppRoute.connectionSettings.initialPreference, .connectors)
        XCTAssertEqual(AppRoute.workflowSettings.initialPreference, .flow)
        XCTAssertNil(AppRoute.settings.initialPreference)
        XCTAssertNil(AppRoute.appUpdates.initialPreference)
    }

    @MainActor
    func testRepeatedSettingsFromAccountAlertsCloseBackToThePresentingRoute() {
        let router = AppRouter()
        router.selectedTab = .projects
        router.push(.notifications)
        router.push(.connectionSettings)
        router.push(.settings)
        router.push(.settings)
        router.closeSettings()
        XCTAssertEqual(router.projectsPath, [.notifications])
        XCTAssertEqual(router.selectedTab, .projects)
    }

    @MainActor
    func testClosingSettingsRestoresOnlyItsPresentingTabAndPath() {
        for tab in AppTab.allCases {
            for route in [AppRoute.settings, .connectionSettings, .workflowSettings, .deviceSettings] {
                let router = AppRouter()
                router.selectedTab = tab
                router.push(.notifications)
                router.push(route)
                XCTAssertTrue(router.isShowingSettings)
                let other: AppTab = tab == .home ? .projects : .home
                router.selectedTab = other
                XCTAssertFalse(router.isShowingSettings)
                router.closeSettings()
                router.selectedTab = tab
                XCTAssertTrue(router.isShowingSettings)
                router.closeSettings()
                XCTAssertEqual(router.selectedTab, tab)
                XCTAssertFalse(router.isShowingSettings)
                router.closeSettings()
                XCTAssertEqual(router.homePath, tab == .home ? [.notifications] : [])
                XCTAssertEqual(router.projectsPath, tab == .projects ? [.notifications] : [])
                XCTAssertEqual(router.botsPath, tab == .bots ? [.notifications] : [])
                XCTAssertEqual(router.confirmationsPath, tab == .confirmations ? [.notifications] : [])
            }
        }
    }

    @MainActor
    func testSettingsListAndDetailShareOneRequestAndRejectLateFailureAfterRetry() async throws {
        let url = try XCTUnwrap(URL(string: "http://127.0.0.1:4317"))
        let host = RemoteHostProfile(id: url.absoluteString, label: "Desk", baseURL: url)
        let connection = ConnectionStore(initialState: ConnectionState(), reducer: ConnectionReducer()) { _, _ in }
        connection.send(.pairingSucceeded(host, attemptId: 0))
        let loader = SettingsModelLoader()
        let original = SettingsModelLoader.Request(connection.state, background: false, retry: 0)
        let retry = SettingsModelLoader.Request(connection.state, background: false, retry: 1)
        let value = try JSONDecoder().decode(WorkspaceClient.ModelSettings.self, from: Data(#"{"settings":{}}"#.utf8))
        let began = expectation(description: "목록 조회 시작")
        var release: CheckedContinuation<Void, Never>?
        let list = loader.start(original, connection: connection) {
            await withCheckedContinuation { continuation in
                release = continuation
                began.fulfill()
            }
            throw DomainError.unauthorized
        }
        await fulfillment(of: [began], timeout: 2)
        guard let release else { list.cancel(); return XCTFail("목록 조회가 시작되지 않았습니다.") }
        let detail = loader.start(original, connection: connection) {
            XCTFail("목록과 상세가 한 번씩 조회했습니다.")
            return value
        }
        XCTAssertEqual(list, detail)
        await loader.start(retry, connection: connection) { value }.value
        release.resume()
        await list.value
        XCTAssertTrue(list.isCancelled)
        XCTAssertFalse(connection.state.requiresRepair)
        XCTAssertNil(loader.result(for: original))
        guard case .loaded = loader.result(for: retry) else { return XCTFail("재시도 성공이 이전 실패로 덮였습니다.") }
        let background = SettingsModelLoader.Request(connection.state, background: true, retry: 1)
        await loader.start(background, connection: connection) {
            XCTFail("백그라운드에서 요청을 전송했습니다.")
            return value
        }.value
        XCTAssertNil(loader.result(for: retry))
        guard case .failed = loader.result(for: background) else { return XCTFail("이전 계정 정보가 남았습니다.") }
    }

    @MainActor
    func testDelayedWorkspaceReplyCannotExpireSameHostAfterPairingAgain() throws {
        let url = try XCTUnwrap(URL(string: "http://127.0.0.1:4317"))
        let host = RemoteHostProfile(id: url.absoluteString, label: "Desk", baseURL: url)
        let connection = ConnectionStore(initialState: ConnectionState(), reducer: ConnectionReducer()) { _, _ in }
        connection.send(.pairingSucceeded(host, attemptId: 0))
        let old = WorkspaceRequest(connection.state)
        connection.send(.sessionUnauthorized)
        connection.send(.pairingSucceeded(host, attemptId: connection.state.pairingAttemptId))
        XCTAssertFalse(old.accepts(connection))
        XCTAssertFalse(old.accepts(connection, error: DomainError.unauthorized))
        XCTAssertFalse(connection.state.requiresRepair)
        let current = WorkspaceRequest(connection.state)
        XCTAssertTrue(current.accepts(connection))
        XCTAssertTrue(current.accepts(connection, error: DomainError.unauthorized))
        XCTAssertTrue(connection.state.requiresRepair)
    }

    func testLastProjectAndLongKoreanNamesRemainDistinctAfterSearchAndClear() {
        let common = "atlas-commerce-결제시스템-모바일-프로덕션-작업공간"
        var projects = (1...98).map { project($0) }
        projects.append(project(99, name: common + "-web"))
        projects.append(project(100, name: common + "-api"))
        XCTAssertEqual(ProjectDirectory.matches(projects, query: "  결제시스템  ").map(\.id), ["p99", "p100"])
        XCTAssertEqual(ProjectDirectory.matches(projects, query: "API").first?.id, "p100")
        XCTAssertTrue(ProjectDirectory.matches(projects, query: "없는 대상").isEmpty)
        XCTAssertEqual(ProjectDirectory.matches(projects, query: "").last?.id, "p100")
    }

    func testMatchingEmptyProjectFindsDefaultAndCustomLocationsWithoutCrossingPaths() {
        let defaultProject = ProjectSummary(id: "d1", name: "우리 동네 지도", path: "/Users/me/AgentFlow/우리 동네 지도/", activeSessions: 0, needsYouCount: 0, cardState: .idle)
        let unrelatedProject = ProjectSummary(id: "u1", name: "우리 동네 지도", path: "/Users/other/work/우리 동네 지도", activeSessions: 0, needsYouCount: 0, cardState: .idle)
        let customProject = ProjectSummary(id: "c1", name: "alpha", path: "/tmp/custom/alpha", activeSessions: 0, needsYouCount: 0, cardState: .idle)
        let directory = [unrelatedProject, defaultProject, customProject]

        XCTAssertEqual(ProjectDirectory.matchingEmptyProject(directory, name: "우리 동네 지도", parentDir: nil)?.id, "d1")
        XCTAssertNil(ProjectDirectory.matchingEmptyProject([unrelatedProject], name: "우리 동네 지도", parentDir: nil))
        XCTAssertEqual(ProjectDirectory.matchingEmptyProject(directory, name: "alpha", parentDir: "/tmp/custom/")?.id, "c1")
        XCTAssertNil(ProjectDirectory.matchingEmptyProject(directory, name: "alpha", parentDir: "/tmp/other"))
    }

    func testProjectSearchMatchesTermsInProjectAndConversationWithoutCrossingOwners() {
        let first = ProjectSummary(
            id: "a", name: "결제 API", path: "/a", activeSessions: 0, needsYouCount: 0, cardState: .idle,
            sessions: [
                ProjectSessionSummary(id: "same", projectId: "a", title: "정산 점검", status: "done"),
                ProjectSessionSummary(id: "old", projectId: "a", title: "정산", status: "archived"),
                ProjectSessionSummary(id: "stale", projectId: "b", title: "정산", status: "done")
            ]
        )
        let second = ProjectSummary(
            id: "b", name: "배포", path: "/b", activeSessions: 0, needsYouCount: 0, cardState: .idle,
            sessions: [ProjectSessionSummary(id: "same", projectId: "b", title: "정산", status: "done")]
        )
        let directory = [first, second]
        let recent = WorkspaceMatches.recentConversations(directory)
        XCTAssertEqual(Set(recent.map(\.id)), [
            WorkspaceMatches.Conversation.ID(project: "a", session: "same"),
            WorkspaceMatches.Conversation.ID(project: "b", session: "same")
        ])
        let combined = WorkspaceMatches(directory, query: "  정산  api ")
        XCTAssertTrue(combined.projects.isEmpty)
        XCTAssertEqual(combined.conversations.map(\.project.id), ["a"])
        let exact = WorkspaceMatches(directory, query: "정산")
        XCTAssertEqual(exact.conversations.map(\.project.id), ["b"])
        XCTAssertEqual(Set(WorkspaceMatches(directory, query: "정").conversations.map(\.id)).count, 2)
        XCTAssertEqual(WorkspaceMatches(directory, query: "api 결제").projects.map(\.id), ["a"])
        XCTAssertTrue(WorkspaceMatches(directory, query: "   ").conversations.isEmpty)
    }

    func testAssignedBotRequiresActivePmOnThisProjectAndKeepsAllManagementRoutes() {
        let target = project(1)
        let pm = ProjectSessionSummary(id: "manager", projectId: target.id, title: "담당", status: "done", role: "pm")
        XCTAssertEqual(target.visibleManager(fallback: pm), pm)
        XCTAssertNil(project(2).visibleManager(fallback: pm))
        XCTAssertNil(target.visibleManager(fallback: ProjectSessionSummary(id: "a", projectId: target.id, title: "PM", status: "done")))
        XCTAssertNil(target.visibleManager(fallback: ProjectSessionSummary(id: "b", projectId: target.id, title: "보관", status: "archived", role: "pm")))
        XCTAssertEqual(ProjectPage.tabs, [.overview, .tasks, .pm])
        XCTAssertEqual(Set(ProjectPage.tabs + ProjectPage.tools), Set(ProjectPage.allCases))
        XCTAssertTrue(ProjectPage.tools.allSatisfy { $0.tab == .overview })
    }

    func testAssignedBotIsTheNewestCreatedPmAsTheServerOrdersThem() throws {
        let data = Data(#"""
        {"projects":[{"id":"a","name":"A","path":"/a"},{"id":"t","name":"T","path":"/t"},{"id":"u","name":"U","path":"/u"}],"sessions":[
        {"id":"old","projectId":"a","role":"pm","createdAt":"2026-12-01T00:00:00+00:00","updatedAt":"2026-12-23T00:00:00+00:00"},
        {"id":"new","projectId":"a","role":"pm","provider":"unlisted-local-model","createdAt":"2026-12-02T00:00:00+00:00","updatedAt":"2026-12-02T00:00:00+00:00"},
        {"id":"archived","projectId":"a","role":"pm","createdAt":"2026-12-03T00:00:00+00:00","archivedAt":"2026-12-04T00:00:00+00:00"},
        {"id":"tie-1","projectId":"t","role":"pm","createdAt":"2026-12-01T00:00:00+00:00","updatedAt":"2026-12-23T00:00:00+00:00"},
        {"id":"tie-2","projectId":"t","role":"pm","createdAt":"2026-12-01T00:00:00+00:00","updatedAt":"2026-12-02T00:00:00+00:00"},
        {"id":"z-first","projectId":"u","role":"pm","createdAt":"2026-12-01T00:00:00.000001+00:00","updatedAt":"2026-12-23T00:00:00+00:00"},
        {"id":"a-second","projectId":"u","role":"pm","createdAt":"2026-12-01T00:00:00.000002+00:00","updatedAt":"2026-12-02T00:00:00+00:00"}
        ]}
        """#.utf8)
        let projects = DtoMapper.mapRegisteredProjects(try JSONDecoder().decode(SnapshotResponseDTO.self, from: data))
        let chosen = Dictionary(uniqueKeysWithValues: projects.map { ($0.id, $0.visibleManager(fallback: nil)?.id) })
        XCTAssertEqual(chosen, ["a": "new", "t": "tie-2", "u": "a-second"])
    }

    func testPinnedRecentAndArchivedFromServerDoNotOverlap() throws {
        let data = Data(#"""
        {"projects":[{"id":"x","name":"보관","path":"/x","archivedAt":"2026-12-12"},{"id":"a","name":"고정","path":"/a","pinned":true},{"id":"b","name":"일반","path":"/b"},{"id":"c","name":"최근","path":"/c"}],"sessions":[{"id":"s0","projectId":"b","title":"삭제됨","archivedAt":"2026-12-12"},{"id":"s1","projectId":"c","title":"결제","updatedAt":"2026-12-12T00:00:00Z"}]}
        """#.utf8)
        let projects = DtoMapper.mapRegisteredProjects(try JSONDecoder().decode(SnapshotResponseDTO.self, from: data))
        let groups = ProjectDirectory(projects)
        XCTAssertEqual(groups.pinned.map(\.id), ["a"])
        XCTAssertEqual(groups.recent.map(\.id), ["c"])
        XCTAssertEqual(groups.other.map(\.id), ["b"])
        XCTAssertNil(groups.activeSessions["s0"])
        XCTAssertEqual(groups.activeSessions["s1"]?.projectId, "c")
    }

    func testSnapshotDecodesProvidersWithNewDescriptorFieldsAndUnknownFields() throws {
        let data = Data(#"""
        {
          "seq": 42,
          "serverVersion": "0.2.0",
          "generatedAt": "2026-12-22T00:00:00Z",
          "capabilities": {
            "schema": 1,
            "items": {
              "providers.agy_read_only": { "state": "unavailable", "reason": "disabled" }
            }
          },
          "providers": [
            {
              "id": "claude",
              "displayName": "Claude",
              "aliases": ["claude-code"],
              "enabled": true,
              "limitScope": "account_and_model",
              "usageMode": "per_turn_delta",
              "usageTokens": {
                "inputIncludesCacheWrites": false,
                "reasoningOutsideOutput": false
              },
              "minUsageIntervalSecs": 60,
              "capabilities": {
                "interactiveQuestion": true,
                "subagentStop": true,
                "historyHide": false,
                "hooks": true,
                "skillSwitches": true,
                "visualDecision": "every_model"
              },
              "futureDescriptorFlag": true
            },
            {
              "id": "never-seen-provider",
              "displayName": "Never Seen",
              "aliases": [],
              "enabled": true,
              "limitScope": "account",
              "usageMode": "per_turn_delta",
              "usageTokens": {
                "inputIncludesCacheWrites": false,
                "reasoningOutsideOutput": false
              },
              "minUsageIntervalSecs": 60,
              "capabilities": {
                "interactiveQuestion": false,
                "subagentStop": false,
                "historyHide": false,
                "hooks": false,
                "skillSwitches": false,
                "visualDecision": "unsupported"
              }
            }
          ],
          "runner": {
            "state": "connected",
            "providers": [
              {
                "id": "never-seen-provider",
                "models": [
                  {
                    "id": "m-1",
                    "label": "M1",
                    "contextWindow": 1000000,
                    "family": "custom",
                    "visualDecision": false,
                    "futureModelTrait": "ignored"
                  }
                ]
              }
            ]
          },
          "projects": [
            { "id": "p-1", "name": "알파", "path": "/tmp/alpha" }
          ]
        }
        """#.utf8)
        let snapshot = try JSONDecoder().decode(SnapshotResponseDTO.self, from: data)
        XCTAssertEqual(snapshot.capabilities?.schema, 1)
        XCTAssertEqual(snapshot.projects?.map(\.id), ["p-1"])
    }

    func testSwitchingTargetDuringSendCannotRedirectOrDuplicateFirstTurn() {
        let reducer = OrchestratorReducer()
        var state = OrchestratorState()
        for (attempt, index) in [1, 100, 1].enumerated() {
            let target = project(index)
            let token = attempt + 1
            let selected = reducer.reduce(state: state, intent: .selectProjectTarget(id: target.id, name: target.name))
            let draft = reducer.reduce(state: selected.state, intent: .updateComposer("첫 요청"))
            let first = reducer.reduce(state: draft.state, intent: .submitPrompt)
            XCTAssertEqual(first.effects, [.sendHomeProjectRequest(input: HomeProjectRequestInput(content: "첫 요청", targetProjectId: target.id), rawInput: "첫 요청", fallbackTargetName: target.name, sendToken: token)])
            let switched = reducer.reduce(state: first.state, intent: .selectProjectTarget(id: "other", name: "다른 프로젝트"))
            XCTAssertEqual(switched.state.selectedProjectId, target.id)
            let duplicate = reducer.reduce(state: switched.state, intent: .updateComposer("중복"))
            XCTAssertTrue(reducer.reduce(state: duplicate.state, intent: .submitPrompt).effects.isEmpty)
            let receipt = HomeProjectRequestResult.delivered(bindingId: "b\(token)", homeMessageId: "m\(token)", projectId: target.id, sessionId: "s\(index)")
            state = reducer.reduce(state: first.state, intent: .projectRequestResolved(receipt, content: "첫 요청", fallbackTargetName: target.name, sendToken: token)).state
            XCTAssertFalse(state.isSending)
        }
    }

    func testRemovedSelectionAndLateIssuesCannotLeakAcrossProjects() {
        let projects = [project(1), project(2)]
        let reducer = ProjectsReducer()
        let initial = reducer.reduce(state: ProjectsState(), intent: .loaded(projects)).state
        let issue = IssueSummary(id: "p1#4", projectId: "p1", number: 4, title: "늦은 응답", cardState: .idle, assignee: nil)
        let loaded = reducer.reduce(state: initial, intent: .issuesLoaded([issue])).state
        XCTAssertEqual(loaded.issues.map(\.id), ["p1#4"])
        let switched = reducer.reduce(state: loaded, intent: .selectProject("p2")).state
        XCTAssertTrue(switched.issues.isEmpty)
        XCTAssertTrue(reducer.reduce(state: switched, intent: .issuesLoaded([issue])).state.issues.isEmpty)
        let removed = reducer.reduce(state: switched, intent: .loaded([projects[0]]))
        XCTAssertEqual(removed.state.selectedProjectId, "p1")
        XCTAssertEqual(removed.effects, [.fetchIssues(projectId: "p1")])
        XCTAssertNil(reducer.reduce(state: removed.state, intent: .loaded([])).state.selectedProjectId)
    }

    func testSettingsSearchIncludesActionAliasesAndClears() {
        XCTAssertEqual(DeskPreference.matches(" 색상 "), [.bots])
        XCTAssertEqual(DeskPreference.matches("조용한 시간"), [.notifications])
        XCTAssertEqual(DeskPreference.matches(""), DeskPreference.allCases.filter { $0 != .codeReview })
        XCTAssertEqual(DeskPreference.matches("", parallelReviewAvailable: true), DeskPreference.allCases)
    }

    func testUtilityModelSearchAndTitleRequireExplicitSnapshotSupport() throws {
        let cases: [(String, Bool)] = [
            ("", false),
            (#""capabilities":{"schema":1,"items":{}},"#, false),
            (#""capabilities":{"schema":2,"items":{"settings.utility_model":{"state":"available"}}},"#, false),
            (#""capabilities":{"schema":1,"items":{"settings.utility_model":{"state":"unavailable","reason":"disabled"}}},"#, false),
            (#""capabilities":{"schema":1,"items":{"settings.utility_model":{"state":"available"}}},"#, true)
        ]
        for (capabilities, expected) in cases {
            let body = #"{\#(capabilities)"settings":{"imageGeneration":{"engine":"auto"},"utilityModel":{"provider":"auto","model":"configured"}}}"#
            let settings = try JSONDecoder().decode(WorkspaceClient.ModelSettings.self, from: Data(body.utf8))
            let available = settings.utilityModelAvailable
            XCTAssertEqual(settings.imageGeneration?.engine, "auto")
            XCTAssertEqual(settings.utilityModel?.provider, expected ? "auto" : nil)
            XCTAssertEqual(DeskPreference.matches("보조 모델", utilityModelAvailable: available), expected ? [.images] : [])
            XCTAssertEqual(DeskPreference.matches("이미지", utilityModelAvailable: available), [.images])
            XCTAssertEqual(DeskPreference.images.title(utilityModelAvailable: available).contains("보조 모델"), expected)
        }
    }

    func testUnpricedTurnsAreNotZeroCost() throws {
        func overview(_ unpriced: Int) throws -> UsageOverview {
            let decoder = JSONDecoder()
            return try SurfaceMapper.usage(
                report: decoder.decode(UsageReportDTO.self, from: Data("{\"days\":[],\"totals\":{\"costUsd\":0,\"unpricedTurns\":\(unpriced)}}".utf8)),
                limits: decoder.decode(UsageLimitsDTO.self, from: Data(#"{"windows":[]}"#.utf8)),
                budgets: decoder.decode(UsageBudgetsDTO.self, from: Data(#"{"budgets":[]}"#.utf8)),
                projectNames: [:]
            )
        }
        XCTAssertEqual(try overview(0).costLabel, UsageFormat.usd(0))
        XCTAssertEqual(try overview(2).costLabel, "비용 미상 · 미산정 2턴")
    }
}
