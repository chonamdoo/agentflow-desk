import AgentFlowAGUI
import AgentFlowDesignSystem
import AgentFlowDomain
import Foundation
import SwiftUI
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

    func testPriorityGroupingExcludesClosedAndNotificationOnlyAndCapsAtFive() {
        let base = Date(timeIntervalSince1970: 1_000)
        var sessions: [ProjectSessionSummary] = []
        for idx in 1...7 {
            sessions.append(
                ProjectSessionSummary(
                    id: "need-\(idx)",
                    projectId: "p1",
                    title: "대기 대화 \(idx)",
                    status: "idle",
                    updatedAt: base.addingTimeInterval(Double(idx * 10)),
                    afRun: idx == 7 ? "run-approval-7" : nil
                )
            )
            sessions.append(
                ProjectSessionSummary(
                    id: "run-\(idx)",
                    projectId: "p1",
                    title: "실행 대화 \(idx)",
                    status: "running",
                    updatedAt: base.addingTimeInterval(Double(idx * 10))
                )
            )
        }
        sessions.append(
            ProjectSessionSummary(
                id: "closed-only",
                projectId: "p1",
                title: "닫힌 요청",
                status: "idle",
                updatedAt: base
            )
        )
        sessions.append(
            ProjectSessionSummary(
                id: "info-only",
                projectId: "p1",
                title: "알림 전용",
                status: "idle",
                updatedAt: base
            )
        )

        let project = ProjectSummary(
            id: "p1",
            name: "Nara 앱",
            path: "/repo",
            activeSessions: 7,
            needsYouCount: 7,
            cardState: .needsYou,
            sessions: sessions
        )
        var notifications: [NotificationItem] = (1...6).map { idx in
            NotificationItem(
                id: "n-\(idx)",
                title: "배포 승인 \(idx)",
                kind: .needsYou,
                isError: false,
                createdAt: base.addingTimeInterval(Double(idx * 20)),
                isApproval: true,
                sessionId: "need-\(idx)",
                projectId: "p1",
                isOpen: true
            )
        }
        notifications.append(
            NotificationItem(
                id: "n-closed",
                title: "이미 닫힌 승인",
                kind: .needsYou,
                isError: false,
                createdAt: base.addingTimeInterval(500),
                isApproval: true,
                sessionId: "closed-only",
                projectId: "p1",
                isOpen: false
            )
        )
        notifications.append(
            NotificationItem(
                id: "n-info",
                title: "단순 정보 알림",
                kind: .info,
                isError: false,
                createdAt: base.addingTimeInterval(600),
                sessionId: "info-only",
                projectId: "p1",
                isOpen: true
            )
        )
        let approval = ApprovalRequest(
            id: "ap-7",
            botId: "b1",
            botName: "리뷰 봇",
            runId: "run-approval-7",
            actionId: "act-7",
            actionClass: .writeExternal,
            title: "외부 PR 머지 승인",
            authorityTool: "github.merge",
            authorityTarget: "chonamdoo/agentflow-desk#3564",
            payloadSha256: "sha",
            botExplanation: "머지 확인",
            reversible: false,
            tainted: false,
            policyEpoch: 1,
            createdAt: base.addingTimeInterval(700),
            expiresAt: base.addingTimeInterval(900)
        )

        let full = ProjectSessionProjection.build(
            projects: [project],
            notifications: notifications,
            approvals: [approval]
        )
        XCTAssertEqual(full.needsYou.count, 7)
        XCTAssertFalse(full.needsYou.contains { $0.session.id == "closed-only" })
        XCTAssertFalse(full.needsYou.contains { $0.session.id == "info-only" })
        XCTAssertEqual(full.needsYou.first?.requestTitle, "외부 PR 머지 승인")
        XCTAssertEqual(full.running.count, 7)

        let collapsed = ProjectSessionProjection.visibleSlice(full.needsYou, expanded: false)
        XCTAssertEqual(collapsed.items.count, 5)
        XCTAssertEqual(collapsed.hiddenCount, 2)
        XCTAssertTrue(collapsed.showsToggle)

        let byApprovalTitle = ProjectSessionProjection.build(
            projects: [project],
            notifications: notifications,
            approvals: [approval],
            query: "외부 PR 머지"
        )
        XCTAssertEqual(byApprovalTitle.needsYou.map(\.session.id), ["need-7"])
        let narrowedSlice = ProjectSessionProjection.visibleSlice(byApprovalTitle.needsYou, expanded: true)
        XCTAssertFalse(narrowedSlice.showsToggle)
    }

    func testFilterCapsulesUseRealLastReadTimestampAndSingleReadIsolation() {
        let reducer = NotificationsReducer()
        let t1 = Date(timeIntervalSince1970: 1_000)
        let t2 = Date(timeIntervalSince1970: 2_000)
        let t3 = Date(timeIntervalSince1970: 3_000)
        let items = [
            NotificationItem(id: "n1", title: "오래된 요청", kind: .needsYou, isError: false, createdAt: t1, sessionId: "s1", isOpen: true),
            NotificationItem(id: "n2", title: "중간 요청", kind: .info, isError: false, createdAt: t2, sessionId: "s2", isOpen: true),
            NotificationItem(id: "n3", title: "최신 요청", kind: .needsYou, isError: false, createdAt: t3, sessionId: "s3", isOpen: true)
        ]
        let loaded = reducer.reduce(state: NotificationsState(), intent: .loaded(items))
        let singleRead = reducer.reduce(state: loaded.state, intent: .markRead("n2"))
        XCTAssertNil(singleRead.state.lastReadAt)
        XCTAssertEqual(singleRead.effects, [.persistReadIds(["n2"])])

        let allRead = reducer.reduce(state: singleRead.state, intent: .markAllRead)
        XCTAssertEqual(allRead.state.lastReadAt, t3)
        XCTAssertEqual(allRead.effects, [.persistReadIds(["n1", "n2", "n3"]), .persistLastRead(t3)])

        let sessions = [
            ProjectSessionSummary(id: "s1", projectId: "p1", title: "세션 1", status: "idle"),
            ProjectSessionSummary(id: "s2", projectId: "p1", title: "세션 2", status: "running"),
            ProjectSessionSummary(id: "s3", projectId: "p1", title: "세션 3", status: "idle")
        ]
        let project = ProjectSummary(id: "p1", name: "P1", path: "/p1", activeSessions: 1, needsYouCount: 2, cardState: .needsYou, sessions: sessions)

        let midReadProjection = ProjectSessionProjection.build(
            projects: [project],
            notifications: items,
            readNotificationIds: [],
            lastReadAt: t2
        )
        XCTAssertEqual(midReadProjection.counts.all, 3)
        XCTAssertEqual(midReadProjection.counts.running, 1)
        XCTAssertEqual(midReadProjection.counts.waiting, 2)
        XCTAssertEqual(midReadProjection.counts.unread, 1)

        let unreadOnly = ProjectSessionProjection.build(
            projects: [project],
            notifications: items,
            filter: .unread,
            readNotificationIds: [],
            lastReadAt: t2
        )
        XCTAssertEqual(unreadOnly.items.map(\.session.id), ["s3"])

        let reset = reducer.reduce(state: allRead.state, intent: .resetForConnectionChange)
        XCTAssertNil(reset.state.lastReadAt)
    }

    func testNaraBotFaceMapperResolvesPresetsAndCanonicalIdSeed() {
        XCTAssertEqual(BotProfilePreset.resolve(avatarSeed: "preset:4", fallbackKey: "bot-1role"), .cloud)
        for preset in BotProfilePreset.allCases {
            let resolved = NaraBotFaceMapper.preset(for: "seed-\(preset.rawValue)", preset: preset)
            XCTAssertEqual(resolved, preset)
            XCTAssertEqual(BotProfilePreset.resolve(avatarSeed: "preset:\(preset.rawValue)", fallbackKey: "bot-1role"), preset)
        }
        XCTAssertEqual(BotProfilePreset.resolve(avatarSeed: "preset:16", fallbackKey: "bot-1role"), .drop)
        let fallback = BotProfilePreset.resolve(avatarSeed: nil, fallbackKey: "bot-alpha")
        XCTAssertEqual(fallback, BotProfilePreset.resolve(avatarSeed: "img:../etc/passwd.png", fallbackKey: "bot-alpha"))
        XCTAssertEqual(fallback, BotProfilePreset.resolve(avatarSeed: "preset:bad", fallbackKey: "bot-alpha"))
        XCTAssertEqual(fallback, BotProfilePreset.resolve(avatarSeed: "  ", fallbackKey: "bot-alpha"))
        XCTAssertEqual(fallback, .shield)
        XCTAssertEqual(BotProfilePreset.resolve(avatarSeed: "preset:+8", fallbackKey: "bot-alpha"), .cat)
        XCTAssertEqual(BotProfilePreset(seed: "preset:08"), .cat)
        XCTAssertEqual(BotVisualIdentity(silhouette: .egg, hueIndex: 4).profilePreset, .egg)
        XCTAssertEqual(NaraBotFaceMapper.canonicalSeed(slug: "planner", id: "b-1"), "b-1")
        XCTAssertEqual(NaraBotFaceMapper.canonicalSeed(slug: "  ", id: "b-1"), "b-1")
    }

    func testRoomDisplayResolvesConflictsBeforeHighlightingTheCurrentSpeaker() {
        let bot = BotSummary(
            id: "b1", slug: "writer", displayName: "작성 봇", role: "worker", state: .idle,
            cardState: .idle, autonomyLevel: 1, policyEpoch: 1, pendingApprovals: 0
        )
        func display(_ state: String, installed: BotSummary?, halted: Bool = false) -> RoomBotDisplay {
            let room = RoomSummary(
                id: "room", name: "점검", mode: "pipeline", state: "RUNNING", memberCount: 2, maxHops: 2,
                turnOwner: bot.id, members: [bot.id, "b2"],
                memberDetails: [RoomMemberDetail(botId: bot.id, state: state)]
            )
            return RoomBotDisplay(id: bot.id, bot: installed, room: room, estopActive: halted)
        }
        let stopped = display("estopped", installed: bot)
        XCTAssertEqual(stopped.state, .estopped)
        XCTAssertFalse(stopped.isSpeaking)
        let missing = display("paused", installed: nil)
        XCTAssertEqual(missing.state, .paused)
        XCTAssertFalse(missing.isSpeaking)
        XCTAssertEqual(display("paused", installed: bot, halted: true).state, .estopped)
        let active = display("idle", installed: bot)
        XCTAssertEqual(active.state, .working)
        XCTAssertTrue(active.isSpeaking)
    }

    @MainActor
    func testRoomSheetsKeepSubmitButtonVisibleAndNonZeroHeightWithTwelveBots() {
        #if os(macOS)
        let bots = (1...12).map { idx in
            BotSummary(
                id: "bot-\(idx)",
                slug: "bot-\(idx)",
                displayName: "봇 \(idx)",
                role: "ops",
                state: .idle,
                cardState: .idle,
                autonomyLevel: 1,
                policyEpoch: 1,
                pendingApprovals: 0
            )
        }
        let room = RoomSummary(
            id: "room-12",
            name: "12봇 점검실",
            mode: "coordinator",
            state: "idle",
            memberCount: 2,
            maxHops: 4,
            turnSeq: 0,
            hopCount: 0,
            members: ["bot-1", "bot-2"]
        )
        let createScreen = HostedScreen(
            CreateRoomSheetView(bots: bots, isCreating: false, errorMessage: nil, estopActive: false, scope: .standard) { _, _, _, _ in },
            width: 390,
            height: 640
        )
        defer { createScreen.close() }
        let createFrame = createScreen.frame("create-room-submit")
        XCTAssertNotNil(createFrame)
        XCTAssertGreaterThanOrEqual(createFrame?.height ?? 0, AgentFlowComponentSize.controlMd)

        let editScreen = HostedScreen(
            EditRoomMembersSheetView(room: room, allBots: bots, isUpdating: false, estopActive: false, scope: .standard) { _, _, _ in },
            width: 390,
            height: 640
        )
        defer { editScreen.close() }
        let editFrame = editScreen.frame("edit-room-members-save")
        XCTAssertNotNil(editFrame)
        XCTAssertGreaterThanOrEqual(editFrame?.height ?? 0, AgentFlowComponentSize.controlMd)
        #endif
    }

    @MainActor
    func testRealRouterNavigationDepthStaysWithinThreeSteps() {
        let router = AppRouter()
        router.selectedTab = .projects
        XCTAssertTrue(router.isWithinPhoneDepthLimit)
        router.push(.projectWork(projectId: "p1"))
        XCTAssertEqual(router.projectsPath.count, 1)
        XCTAssertTrue(router.isWithinPhoneDepthLimit)
        router.push(.projectSession(projectId: "p1", sessionId: "s1", projectName: "P1", initialTitle: "S1"))
        XCTAssertEqual(router.projectsPath.count, 2)
        XCTAssertTrue(router.isWithinPhoneDepthLimit)
        router.push(.runEvidence(cardId: "run-1"))
        XCTAssertEqual(router.projectsPath.count, 3)
        XCTAssertTrue(router.isWithinPhoneDepthLimit)
        router.push(.notifications)
        XCTAssertFalse(router.isWithinPhoneDepthLimit)

        router.selectedTab = .bots
        XCTAssertTrue(router.isWithinPhoneDepthLimit)
        router.push(.roomDetail(roomId: "r1", roomName: "R1"))
        router.push(.botThread(botId: "b1", botName: "B1", runId: nil))
        router.push(.approval(approvalId: "a1"))
        XCTAssertEqual(router.botsPath.count, 3)
        XCTAssertTrue(router.isWithinPhoneDepthLimit)
    }

    @MainActor
    func testEstopDisablesPrimaryActionsInThreadsView() {
        #if os(macOS)
        let bots = BotsStore(initialState: BotsState(), reducer: BotsReducer()) { _, _ in }
        let connection = ConnectionStore(initialState: ConnectionState(), reducer: ConnectionReducer()) { _, _ in }
        let profile = RemoteHostProfile(id: "h1", label: "Desk", baseURL: URL(string: "http://127.0.0.1:4317")!)
        connection.send(.pairingSucceeded(profile, attemptId: 0))
        let screen = HostedScreen(
            ThreadsView(
                bots: bots,
                connection: connection,
                estopActive: true,
                onOpenBot: { _ in },
                onPair: {}
            ),
            width: 390,
            height: 760
        )
        defer { screen.close() }
        XCTAssertNotNil(screen.element("threads-estop-note"))
        XCTAssertFalse(screen.isEnabled("threads-create-room-button"))
        XCTAssertEqual(connection.state.roomActionScope, .standard)
        connection.send(.sessionUnauthorized)
        XCTAssertTrue(connection.state.requiresRepair)
        XCTAssertNil(connection.state.roomActionScope)
        #endif
    }

    @MainActor
    func testProjectWorkspaceShowsIdleUnreadSessionWithoutFilterAndHidesCreateHeadForReadonly() {
        #if os(macOS)
        let now = Date(timeIntervalSince1970: 5_000)
        let idleSession = ProjectSessionSummary(id: "idle-unread-1", projectId: "p1", title: "일반 미열람 대화", status: "idle", updatedAt: now)
        let project = ProjectSummary(id: "p1", name: "Nara 앱", path: "/p1", activeSessions: 0, needsYouCount: 0, cardState: .idle, sessions: [idleSession])
        let infoUnread = NotificationItem(id: "n-info-1", title: "일반 알림", kind: .info, isError: false, createdAt: now, sessionId: "idle-unread-1", projectId: "p1", isOpen: true)
        let projects = ProjectsStore(initialState: ProjectsState(), reducer: ProjectsReducer()) { _, _ in }
        let connection = ConnectionStore(initialState: ConnectionState(), reducer: ConnectionReducer()) { _, _ in }
        let readonlyProfile = RemoteHostProfile(id: "h-ro", label: "Desk", baseURL: URL(string: "http://127.0.0.1:4317")!, scope: .readonly)
        connection.send(.pairingSucceeded(readonlyProfile, attemptId: 0))

        let workspaceScreen = HostedScreen(
            ProjectWorkspace(
                project: project,
                store: projects,
                connection: connection,
                open: { _, _ in },
                onNewSession: { _ in },
                page: .constant(.overview),
                contextOverride: ProjectWorkspaceContext(
                    notifications: [infoUnread],
                    readNotificationIds: [],
                    lastReadAt: now.addingTimeInterval(-100)
                )
            ),
            width: 390,
            height: 900
        )
        defer { workspaceScreen.close() }
        XCTAssertNil(workspaceScreen.element("project-filter-unread"))
        XCTAssertTrue(workspaceScreen.texts().contains { $0.contains("안 읽음") }, workspaceScreen.texts().description)
        XCTAssertNotNil(workspaceScreen.element("project-regular-session-idle-unread-1"))

        let bots = BotsStore(initialState: BotsState(), reducer: BotsReducer()) { _, _ in }
        let readonlyThreads = HostedScreen(
            ThreadsView(bots: bots, connection: connection, estopActive: false, onOpenBot: { _ in }, onPair: {}),
            width: 390,
            height: 760
        )
        defer { readonlyThreads.close() }
        XCTAssertNil(readonlyThreads.element("bots-create-room-head"))
        #endif
    }

    @MainActor
    func testEvidenceProjectsRootShowsPriorityGroupsAndFiltersWithoutDuplicates() {
        #if os(macOS)
        let now = Date(timeIntervalSince1970: 8_000)
        let sNeed = ProjectSessionSummary(id: "need-1", projectId: "p1", title: "승인 대기 대화", status: "idle", updatedAt: now)
        let sRun = ProjectSessionSummary(id: "run-1", projectId: "p1", title: "실행 중 대화", status: "running", updatedAt: now.addingTimeInterval(-10))
        let sIdle = ProjectSessionSummary(id: "idle-1", projectId: "p1", title: "쉬는 일반 대화", status: "idle", updatedAt: now.addingTimeInterval(-20))
        let project = ProjectSummary(id: "p1", name: "Nara", path: "/p1", activeSessions: 1, needsYouCount: 1, cardState: .needsYou, sessions: [sNeed, sRun, sIdle])
        let needNote = NotificationItem(id: "n-1", title: "배포 승인", kind: .needsYou, isError: false, createdAt: now, sessionId: "need-1", projectId: "p1", isOpen: true)
        let projects = ProjectsStore(initialState: ProjectsState(projects: [project]), reducer: ProjectsReducer()) { _, _ in }
        let board = BoardStore(initialState: BoardState(), reducer: BoardReducer()) { _, _ in }
        let connection = ConnectionStore(initialState: ConnectionState(), reducer: ConnectionReducer()) { _, _ in }
        let profile = RemoteHostProfile(id: "h1", label: "Desk", baseURL: URL(string: "http://127.0.0.1:4317")!)
        connection.send(.pairingSucceeded(profile, attemptId: 0))

        let rootScreen = HostedScreen(
            EvidenceListView(
                board: board,
                selectedProjectId: .constant(nil),
                projects: projects,
                connection: connection,
                workspaceContextOverride: ProjectWorkspaceContext(notifications: [needNote]),
                onOpen: { _ in },
                onOpenSession: { _, _ in },
                onPair: {}
            ),
            width: 390,
            height: 900
        )
        defer { rootScreen.close() }
        XCTAssertNotNil(rootScreen.element("project-priority-session-need-1"))
        XCTAssertNotNil(rootScreen.element("project-priority-session-run-1"))
        XCTAssertNil(rootScreen.element("project-filter-capsules"))
        XCTAssertNil(rootScreen.element("project-root-regular-session-idle-1"))

        let detailScreen = HostedScreen(
            EvidenceListView(
                board: board,
                selectedProjectId: .constant("p1"),
                projects: projects,
                connection: connection,
                workspaceContextOverride: ProjectWorkspaceContext(notifications: [needNote]),
                onOpen: { _ in },
                onOpenSession: { _, _ in },
                onPair: {}
            ),
            width: 390,
            height: 1200
        )
        defer { detailScreen.close() }
        let ids = detailScreen.identifiers()
        XCTAssertEqual(ids.filter { $0 == "project-priority-session-need-1" }.count, 1)
        XCTAssertEqual(ids.filter { $0 == "project-priority-session-run-1" }.count, 1)
        XCTAssertEqual(ids.filter { $0 == "project-regular-session-idle-1" }.count, 1)
        #endif
    }

    func testLastReadAtIsIsolatedPerHost() throws {
        let suite = "nara.test.lastRead.\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let store = ReadNotificationStore(suiteName: suite)
        let hostATime = Date(timeIntervalSince1970: 10_000)
        store.saveLastRead(hostATime, hostId: "host-a")
        XCTAssertEqual(store.loadLastRead(hostId: "host-a")?.timeIntervalSince1970 ?? 0, 10_000, accuracy: 0.001)
        XCTAssertNil(store.loadLastRead(hostId: "host-b"))

        let sessionB = ProjectSessionSummary(id: "sb-1", projectId: "pb", title: "B 대화", status: "idle")
        let projectB = ProjectSummary(id: "pb", name: "B", path: "/pb", activeSessions: 0, needsYouCount: 1, cardState: .needsYou, sessions: [sessionB])
        let noteB = NotificationItem(id: "nb-1", title: "B 알림", kind: .needsYou, isError: false, createdAt: Date(timeIntervalSince1970: 9_000), sessionId: "sb-1", projectId: "pb", isOpen: true)
        let projectionB = ProjectSessionProjection.build(
            projects: [projectB],
            notifications: [noteB],
            filter: .unread,
            readNotificationIds: [],
            lastReadAt: store.loadLastRead(hostId: "host-b")
        )
        XCTAssertEqual(projectionB.counts.unread, 1)
    }

    @MainActor
    func testThreadsEstopAlertReleasesCoordinatorSlotOnDisappear() {
        #if os(macOS)
        final class VisibilityModel: ObservableObject {
            @Published var visible = true
        }
        struct HostWrapper: View {
            @ObservedObject var visibility: VisibilityModel
            let coordinator: NaraSheetCoordinator
            let bots: BotsStore
            let connection: ConnectionStore
            var body: some View {
                VStack {
                    if visibility.visible {
                        ThreadsView(bots: bots, connection: connection, estopActive: true, onOpenBot: { _ in }, onPair: {})
                    } else {
                        Text("숨김")
                    }
                    Button("숨기기") { visibility.visible = false }
                        .accessibilityIdentifier("test-hide-threads")
                }
                .environment(\.naraSheetCoordinator, coordinator)
            }
        }
        let coordinator = NaraSheetCoordinator()
        let visibility = VisibilityModel()
        let bots = BotsStore(initialState: BotsState(), reducer: BotsReducer()) { _, _ in }
        let connection = ConnectionStore(initialState: ConnectionState(), reducer: ConnectionReducer()) { _, _ in }
        let profile = RemoteHostProfile(id: "h1", label: "Desk", baseURL: URL(string: "http://127.0.0.1:4317")!)
        connection.send(.pairingSucceeded(profile, attemptId: 0))
        let screen = HostedScreen(
            HostWrapper(visibility: visibility, coordinator: coordinator, bots: bots, connection: connection),
            width: 390,
            height: 760
        )
        defer { screen.close() }
        XCTAssertTrue(screen.press("threads-estop-detail-button"))
        XCTAssertEqual(coordinator.activeAlert?.id, "threads-estop-blocked")
        XCTAssertTrue(screen.press("test-hide-threads"))
        screen.settle()
        XCTAssertNil(coordinator.activeAlert)
        XCTAssertTrue(coordinator.presentAlert(NaraAlertModel(id: "next", title: "T", message: "M", primaryLabel: "OK")))
        #endif
    }

    func testWorkingCardMapperPreservesExplicitBotIdentity() {
        var session = AgUiSessionState()
        session.isRunning = true
        let custom = BotVisualIdentity(silhouette: .cloud, hueIndex: 4)
        let model = WorkingCardMapper.from(
            sessionState: session,
            botId: "some-bot-id",
            botName: "도우미",
            botIdentity: custom,
            elapsedSeconds: 3
        )
        XCTAssertEqual(model?.botIdentity, custom)
    }

    @MainActor
    func testProjectWorkspacePriorityRowsExposeSessionActionsAndArchiveNotice() {
        #if os(macOS)
        let now = Date(timeIntervalSince1970: 9_000)
        let sNeed = ProjectSessionSummary(id: "need-1", projectId: "p1", title: "승인 대기 대화", status: "idle", updatedAt: now)
        let sRun = ProjectSessionSummary(id: "run-1", projectId: "p1", title: "실행 중 대화", status: "running", updatedAt: now.addingTimeInterval(-10))
        let sIdle = ProjectSessionSummary(id: "idle-1", projectId: "p1", title: "쉬는 일반 대화", status: "idle", updatedAt: now.addingTimeInterval(-20))
        let project = ProjectSummary(id: "p1", name: "Nara", path: "/p1", activeSessions: 1, needsYouCount: 1, cardState: .needsYou, sessions: [sNeed, sRun, sIdle])
        let needNote = NotificationItem(id: "n-1", title: "배포 승인", kind: .needsYou, isError: false, createdAt: now, sessionId: "need-1", projectId: "p1", isOpen: true)
        let projects = ProjectsStore(initialState: ProjectsState(projects: [project]), reducer: ProjectsReducer()) { _, _ in }

        let standardConn = ConnectionStore(initialState: ConnectionState(), reducer: ConnectionReducer()) { _, _ in }
        let standardProfile = RemoteHostProfile(id: "h1", label: "Desk", baseURL: URL(string: "http://127.0.0.1:4317")!, scope: .standard)
        standardConn.send(.pairingSucceeded(standardProfile, attemptId: 0))

        let standardScreen = HostedScreen(
            ProjectWorkspace(
                project: project,
                store: projects,
                connection: standardConn,
                open: { _, _ in },
                onNewSession: { _ in },
                page: .constant(.overview),
                contextOverride: ProjectWorkspaceContext(notifications: [needNote])
            ),
            width: 390,
            height: 1600
        )
        defer { standardScreen.close() }
        XCTAssertNotNil(standardScreen.element("session-rename-need-1"))
        XCTAssertNotNil(standardScreen.element("session-archive-need-1"))
        XCTAssertTrue(standardScreen.isEnabled("session-archive-need-1"))
        XCTAssertNotNil(standardScreen.element("session-rename-run-1"))
        XCTAssertNotNil(standardScreen.element("session-archive-run-1"))
        XCTAssertTrue(standardScreen.isEnabled("session-archive-run-1"))
        XCTAssertNotNil(standardScreen.element("session-rename-idle-1"))
        XCTAssertNotNil(standardScreen.element("session-archive-idle-1"))
        XCTAssertTrue(standardScreen.isEnabled("session-archive-idle-1"))

        let readonlyConn = ConnectionStore(initialState: ConnectionState(), reducer: ConnectionReducer()) { _, _ in }
        let readonlyProfile = RemoteHostProfile(id: "h1", label: "Desk", baseURL: URL(string: "http://127.0.0.1:4317")!, scope: .readonly)
        readonlyConn.send(.pairingSucceeded(readonlyProfile, attemptId: 0))

        let readonlyScreen = HostedScreen(
            ProjectWorkspace(
                project: project,
                store: projects,
                connection: readonlyConn,
                open: { _, _ in },
                onNewSession: { _ in },
                page: .constant(.overview),
                contextOverride: ProjectWorkspaceContext(notifications: [needNote])
            ),
            width: 390,
            height: 1600
        )
        defer { readonlyScreen.close() }
        XCTAssertNil(readonlyScreen.element("session-rename-need-1"))
        XCTAssertNil(readonlyScreen.element("session-archive-need-1"))
        XCTAssertNil(readonlyScreen.element("session-rename-run-1"))
        XCTAssertNil(readonlyScreen.element("session-archive-run-1"))
        XCTAssertNil(readonlyScreen.element("session-rename-idle-1"))
        XCTAssertNil(readonlyScreen.element("session-archive-idle-1"))

        var notices: [SessionArchiveNotice] = []
        var reloadCount = 0
        SessionArchiveOutcomeHandler.handle(
            SessionArchiveOutcome(
                session: ProjectSessionSummary(id: "need-1", projectId: "p1", title: "승인 대기 대화", status: "archived"),
                worktree: SessionWorktreeOutcome(
                    status: .keptChanges,
                    rawStatus: "kept_changes",
                    reason: "busy",
                    message: "작업 폴더 정리가 보류됐어요."
                ),
                seq: 1
            ),
            onArchiveNotice: { notices.append($0) },
            reload: { reloadCount += 1 }
        )
        XCTAssertEqual(notices.count, 1)
        XCTAssertEqual(notices[0].isFailure, false)
        XCTAssertTrue(notices[0].message.contains("작업 폴더 정리가 보류됐어요."))
        XCTAssertEqual(reloadCount, 1)
        #endif
    }

    @MainActor
    func testEvidenceProjectsRootHidesPriorityGroupsAndEmptyNoteDuringSearch() {
        #if os(macOS)
        let now = Date(timeIntervalSince1970: 9_500)
        let sNeed = ProjectSessionSummary(id: "need-1", projectId: "p1", title: "승인 대기 대화", status: "idle", updatedAt: now)
        let sRun = ProjectSessionSummary(id: "run-1", projectId: "p1", title: "실행 중 대화", status: "running", updatedAt: now.addingTimeInterval(-10))
        let sIdle = ProjectSessionSummary(id: "idle-1", projectId: "p1", title: "쉬는 일반 대화", status: "idle", updatedAt: now.addingTimeInterval(-20))
        let project = ProjectSummary(id: "p1", name: "Nara", path: "/p1", activeSessions: 1, needsYouCount: 1, cardState: .needsYou, sessions: [sNeed, sRun, sIdle])
        let needNote = NotificationItem(id: "n-1", title: "배포 승인", kind: .needsYou, isError: false, createdAt: now, sessionId: "need-1", projectId: "p1", isOpen: true)
        let projects = ProjectsStore(initialState: ProjectsState(projects: [project]), reducer: ProjectsReducer()) { _, _ in }
        let board = BoardStore(initialState: BoardState(), reducer: BoardReducer()) { _, _ in }
        let connection = ConnectionStore(initialState: ConnectionState(), reducer: ConnectionReducer()) { _, _ in }
        let profile = RemoteHostProfile(id: "h1", label: "Desk", baseURL: URL(string: "http://127.0.0.1:4317")!)
        connection.send(.pairingSucceeded(profile, attemptId: 0))

        let emptyQueryScreen = HostedScreen(
            EvidenceListView(
                board: board,
                selectedProjectId: .constant(nil),
                projects: projects,
                connection: connection,
                workspaceContextOverride: ProjectWorkspaceContext(notifications: [needNote]),
                onOpen: { _ in },
                onOpenSession: { _, _ in },
                onPair: {}
            ),
            width: 390,
            height: 1100
        )
        defer { emptyQueryScreen.close() }
        XCTAssertNotNil(emptyQueryScreen.element("project-priority-session-need-1"))

        let titleSearchScreen = HostedScreen(
            EvidenceListView(
                board: board,
                selectedProjectId: .constant(nil),
                projects: projects,
                connection: connection,
                workspaceContextOverride: ProjectWorkspaceContext(notifications: [needNote]),
                initialSearchQuery: "실행 중",
                onOpen: { _ in },
                onOpenSession: { _, _ in },
                onPair: {}
            ),
            width: 390,
            height: 1100
        )
        defer { titleSearchScreen.close() }
        XCTAssertNil(titleSearchScreen.element("project-priority-session-need-1"))
        XCTAssertNil(titleSearchScreen.element("project-priority-session-run-1"))
        XCTAssertFalse(titleSearchScreen.texts().contains("맞는 대화가 없어요."))
        XCTAssertNotNil(titleSearchScreen.element("project-search-session-run-1"))

        let approvalSearchScreen = HostedScreen(
            EvidenceListView(
                board: board,
                selectedProjectId: .constant(nil),
                projects: projects,
                connection: connection,
                workspaceContextOverride: ProjectWorkspaceContext(notifications: [needNote]),
                initialSearchQuery: "배포 승인",
                onOpen: { _ in },
                onOpenSession: { _, _ in },
                onPair: {}
            ),
            width: 390,
            height: 1100
        )
        defer { approvalSearchScreen.close() }
        XCTAssertNil(approvalSearchScreen.element("project-priority-session-need-1"))
        XCTAssertNotNil(approvalSearchScreen.element("project-search-session-need-1"))

        let noMatchScreen = HostedScreen(
            EvidenceListView(
                board: board,
                selectedProjectId: .constant(nil),
                projects: projects,
                connection: connection,
                workspaceContextOverride: ProjectWorkspaceContext(notifications: [needNote]),
                initialSearchQuery: "없는검색어",
                onOpen: { _ in },
                onOpenSession: { _, _ in },
                onPair: {}
            ),
            width: 390,
            height: 1100
        )
        defer { noMatchScreen.close() }
        XCTAssertNil(noMatchScreen.element("project-priority-session-need-1"))
        XCTAssertNil(noMatchScreen.element("project-priority-session-run-1"))
        XCTAssertFalse(noMatchScreen.texts().contains("맞는 대화가 없어요."))
        XCTAssertNil(noMatchScreen.element("project-filter-capsules"))
        #endif
    }

    @MainActor
    func testNarrowWidth320ptProjectsAndBotsLayout() {
        #if os(macOS)
        let now = Date(timeIntervalSince1970: 9_800)
        let sNeed = ProjectSessionSummary(id: "need-1", projectId: "p1", title: "아주 긴 한국어 승인 대기 대화 제목 확인", status: "idle", updatedAt: now)
        let sRun = ProjectSessionSummary(id: "run-1", projectId: "p1", title: "진행 중인 배포 확인 작업", status: "running", updatedAt: now.addingTimeInterval(-10))
        let sIdle = ProjectSessionSummary(id: "idle-1", projectId: "p1", title: "일반 대화", status: "idle", updatedAt: now.addingTimeInterval(-20))
        let project = ProjectSummary(id: "p1", name: "나라 모바일", path: "/p1", activeSessions: 1, needsYouCount: 1, cardState: .needsYou, sessions: [sNeed, sRun, sIdle])
        let needNote = NotificationItem(id: "n-1", title: "배포 승인 요청", kind: .needsYou, isError: false, createdAt: now, sessionId: "need-1", projectId: "p1", isOpen: true)
        let projects = ProjectsStore(initialState: ProjectsState(projects: [project]), reducer: ProjectsReducer()) { _, _ in }
        let board = BoardStore(initialState: BoardState(), reducer: BoardReducer()) { _, _ in }
        let connection = ConnectionStore(initialState: ConnectionState(), reducer: ConnectionReducer()) { _, _ in }
        let profile = RemoteHostProfile(id: "h1", label: "Desk", baseURL: URL(string: "http://127.0.0.1:4317")!, scope: .standard)
        connection.send(.pairingSucceeded(profile, attemptId: 0))

        let rootScreen = HostedScreen(
            EvidenceListView(
                board: board,
                selectedProjectId: .constant(nil),
                projects: projects,
                connection: connection,
                workspaceContextOverride: ProjectWorkspaceContext(notifications: [needNote]),
                onOpen: { _ in },
                onOpenSession: { _, _ in },
                onPair: {}
            ),
            width: 320,
            height: 820
        )
        defer { rootScreen.close() }
        XCTAssertNil(rootScreen.element("project-filter-capsules"))
        XCTAssertGreaterThanOrEqual(rootScreen.frame("workspace-search")?.height ?? 0, AgentFlowComponentSize.controlMd)

        let detailScreen = HostedScreen(
            ProjectWorkspace(
                project: project,
                store: projects,
                connection: connection,
                open: { _, _ in },
                onNewSession: { _ in },
                page: .constant(.overview),
                contextOverride: ProjectWorkspaceContext(notifications: [needNote])
            ),
            width: 320,
            height: 920
        )
        defer { detailScreen.close() }
        XCTAssertGreaterThanOrEqual(detailScreen.frame("project-new-session-button")?.height ?? 0, AgentFlowComponentSize.controlMd)
        XCTAssertNotNil(detailScreen.element("session-rename-need-1"))
        XCTAssertNotNil(detailScreen.element("session-archive-run-1"))

        let bots = BotsStore(initialState: BotsState(), reducer: BotsReducer()) { _, _ in }
        let threadsScreen = HostedScreen(
            ThreadsView(bots: bots, connection: connection, estopActive: false, onOpenBot: { _ in }, onPair: {}),
            width: 320,
            height: 760
        )
        defer { threadsScreen.close() }
        XCTAssertGreaterThanOrEqual(threadsScreen.frame("threads-create-room-button")?.height ?? 0, AgentFlowComponentSize.controlMd)
        #endif
    }

    @MainActor
    func testEvidenceProjectsRootUnifiesSearchAndPreserves52ptHeader() {
        #if os(macOS)
        let now = Date(timeIntervalSince1970: 9_900)
        let session = ProjectSessionSummary(id: "s-1", projectId: "p1", title: "배포 승인 대화", status: "idle", updatedAt: now)
        let project = ProjectSummary(id: "p1", name: "Nara", path: "/p1", activeSessions: 0, needsYouCount: 0, cardState: .idle, sessions: [session])
        let projects = ProjectsStore(initialState: ProjectsState(projects: [project]), reducer: ProjectsReducer()) { _, _ in }
        let board = BoardStore(initialState: BoardState(), reducer: BoardReducer()) { _, _ in }
        let connection = ConnectionStore(initialState: ConnectionState(), reducer: ConnectionReducer()) { _, _ in }
        let profile = RemoteHostProfile(id: "h1", label: "Desk", baseURL: URL(string: "http://127.0.0.1:4317")!)
        connection.send(.pairingSucceeded(profile, attemptId: 0))

        let emptyScreen = HostedScreen(
            EvidenceListView(
                board: board,
                selectedProjectId: .constant(nil),
                projects: projects,
                connection: connection,
                onOpen: { _ in },
                onOpenSession: { _, _ in },
                onOpenDrawer: {},
                onPair: {}
            ),
            width: 390,
            height: 900
        )
        defer { emptyScreen.close() }
        let contentTop = emptyScreen.contentFrame.maxY
        let menuFrame = emptyScreen.frame("home-drawer-button")
        let addFrame = emptyScreen.frame("project-add-button")
        XCTAssertNotNil(menuFrame)
        XCTAssertNotNil(addFrame)
        XCTAssertNil(emptyScreen.element("project-list-switch"))
        if let menuFrame, let addFrame {
            XCTAssertGreaterThanOrEqual(menuFrame.height, AgentFlowComponentSize.composerButton)
            XCTAssertGreaterThanOrEqual(addFrame.height, AgentFlowComponentSize.composerButton)
            XCTAssertEqual(menuFrame.midY, addFrame.midY, accuracy: 1)
            XCTAssertEqual(contentTop - menuFrame.midY, 24, accuracy: 2)
            XCTAssertEqual(contentTop - addFrame.midY, 24, accuracy: 2)
        }
        XCTAssertFalse(emptyScreen.texts().contains("대화 찾기"))
        XCTAssertGreaterThanOrEqual(emptyScreen.frame("workspace-search")?.height ?? 0, AgentFlowComponentSize.controlMd)
        XCTAssertNil(emptyScreen.element("workspace-search-all-transcripts"))

        let coordinator = NaraSheetCoordinator()
        let queryScreen = HostedScreen(
            EvidenceListView(
                board: board,
                selectedProjectId: .constant(nil),
                projects: projects,
                connection: connection,
                initialSearchQuery: "배포 승인",
                onOpen: { _ in },
                onOpenSession: { _, _ in },
                onOpenDrawer: {},
                onPair: {}
            )
            .environment(\.naraSheetCoordinator, coordinator),
            width: 390,
            height: 900
        )
        defer { queryScreen.close() }
        XCTAssertFalse(queryScreen.texts().contains("대화 찾기"))
        XCTAssertGreaterThanOrEqual(queryScreen.frame("workspace-search-all-transcripts")?.height ?? 0, AgentFlowComponentSize.controlMd)
        XCTAssertTrue(queryScreen.press("workspace-search-all-transcripts"))
        queryScreen.settle()
        XCTAssertEqual(coordinator.activeSheetId, "evidence-transcript-search")

        let headerFallbackScreen = HostedScreen(
            EvidenceListView(
                board: board,
                selectedProjectId: .constant(nil),
                projects: projects,
                connection: connection,
                onOpen: { _ in },
                onOpenSession: { _, _ in },
                onPair: {}
            ),
            width: 390,
            height: 900
        )
        defer { headerFallbackScreen.close() }
        XCTAssertFalse(headerFallbackScreen.texts().contains("대화 찾기"))
        XCTAssertGreaterThanOrEqual(headerFallbackScreen.frame("workspace-search")?.height ?? 0, AgentFlowComponentSize.controlMd)
        #endif
    }
}
