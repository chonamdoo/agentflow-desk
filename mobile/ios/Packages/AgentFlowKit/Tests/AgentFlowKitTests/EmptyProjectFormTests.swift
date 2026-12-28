#if os(macOS)
@testable import AgentFlowData
import AgentFlowDesignSystem
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import AppKit
import SwiftUI
import XCTest

@MainActor
final class EmptyProjectFormTests: XCTestCase {
    func testEmptyProjectErrorMessagesMapEveryServerCodeAndFallback() {
        let folderExists = DomainError.serverRefused(code: " PROJECT_FOLDER_EXISTS ", message: "exists")
        XCTAssertTrue(WorkspaceClient.isProjectFolderExists(folderExists))
        XCTAssertFalse(WorkspaceClient.isProjectFolderExists(DomainError.serverRefused(code: "invalid_project_name", message: "bad")))

        XCTAssertTrue(WorkspaceClient.emptyProjectErrorMessage(for: DomainError.serverRefused(code: "invalid_request", message: "")).contains("요청 형식"))
        XCTAssertTrue(WorkspaceClient.emptyProjectErrorMessage(for: DomainError.serverRefused(code: "invalid_project_name", message: "")).contains("프로젝트 이름"))
        XCTAssertTrue(WorkspaceClient.emptyProjectErrorMessage(for: DomainError.serverRefused(code: "project_folder_unavailable", message: "")).contains("폴더를 만들 수 없어요"))
        XCTAssertTrue(WorkspaceClient.emptyProjectErrorMessage(for: folderExists).contains("이미 있어요"))
        XCTAssertTrue(WorkspaceClient.emptyProjectErrorMessage(for: DomainError.serverRefused(code: "git_not_found", message: "")).contains("Git이 없어"))
        XCTAssertTrue(WorkspaceClient.emptyProjectErrorMessage(for: DomainError.serverRefused(code: "git_init_failed", message: "")).contains("Git 저장소를 준비하지 못했어요"))
        XCTAssertTrue(WorkspaceClient.emptyProjectErrorMessage(for: DomainError.serverRefused(code: "project_add_restricted", message: "")).contains("정해진 프로젝트"))
        XCTAssertTrue(WorkspaceClient.emptyProjectErrorMessage(for: DomainError.serverRefused(code: "mobile_readonly", message: "")).contains("보기 전용"))
        XCTAssertTrue(WorkspaceClient.emptyProjectErrorMessage(for: DomainError.serverRefused(code: "readonly_forbidden", message: "")).contains("보기 전용"))
        XCTAssertTrue(WorkspaceClient.emptyProjectErrorMessage(for: DomainError.serverRefused(code: "forbidden", message: "")).contains("권한"))
        XCTAssertTrue(WorkspaceClient.emptyProjectErrorMessage(for: DomainError.serverRefused(code: "owner_approval_required", message: "")).contains("권한"))
        XCTAssertEqual(
            WorkspaceClient.emptyProjectErrorMessage(for: DomainError.serverRefused(code: "project_add_failed", message: "등록 실패")),
            "등록 실패"
        )
        XCTAssertEqual(
            WorkspaceClient.emptyProjectErrorMessage(for: DomainError.serverRefused(code: "kit_upgrade_blocked", message: "  ")),
            WorkspaceClient.emptyProjectFallbackMessage
        )
        XCTAssertEqual(
            WorkspaceClient.emptyProjectErrorMessage(for: DomainError.serverRefused(code: "unknown_code", message: "raw")),
            WorkspaceClient.emptyProjectFallbackMessage
        )
        XCTAssertTrue(WorkspaceClient.emptyProjectErrorMessage(for: DomainError.transportFailure(.connectionLost, "lost")).contains("연결이 끊어져"))
        XCTAssertTrue(WorkspaceClient.emptyProjectErrorMessage(for: DomainError.unauthorized).contains("만료"))
        XCTAssertTrue(WorkspaceClient.emptyProjectErrorMessage(for: DomainError.noActiveProfile).contains("연결된"))
    }

    func testAddProjectFormRendersAt320InLightAndDark() async throws {
        let stdDesk = try await ScreenActionDesk(scope: .standard)
        let roDesk = try await ScreenActionDesk(scope: .readonly)
        let projects = ProjectsStore(initialState: ProjectsState(), reducer: ProjectsReducer()) { _, _ in }
        let stdConn = ConnectionStore(
            initialState: ConnectionState(profiles: [stdDesk.profile], activeProfileId: stdDesk.profile.id),
            reducer: ConnectionReducer()
        ) { _, _ in }
        let roConn = ConnectionStore(
            initialState: ConnectionState(profiles: [roDesk.profile], activeProfileId: roDesk.profile.id),
            reducer: ConnectionReducer()
        ) { _, _ in }

        let emptyStdScreen = HostedScreen(
            AddProjectForm(store: projects, connection: stdConn, onRefresh: {}, onOpen: { _ in }),
            width: 320,
            height: 680
        )
        emptyStdScreen.settle()
        XCTAssertNotNil(emptyStdScreen.element("empty-project-name-input"))
        XCTAssertFalse(emptyStdScreen.isEnabled("empty-project-create-button"))
        emptyStdScreen.close()

        let stdScreen = HostedScreen(
            AddProjectForm(
                store: projects,
                connection: stdConn,
                onRefresh: {},
                onOpen: { _ in },
                initialName: "우리 동네 지도"
            ),
            width: 320,
            height: 680
        )
        defer { stdScreen.close() }
        stdScreen.settle()
        XCTAssertNotNil(stdScreen.element("empty-project-create-button"))
        XCTAssertTrue(stdScreen.isEnabled("empty-project-create-button"))
        XCTAssertFalse(stdScreen.texts().contains { $0.contains("보기 전용으로 연결된 기기에서는") })

        let roScreen = HostedScreen(
            AddProjectForm(
                store: projects,
                connection: roConn,
                onRefresh: {},
                onOpen: { _ in },
                initialName: "우리 동네 지도"
            ),
            width: 320,
            height: 680
        )
        defer { roScreen.close() }
        roScreen.settle()
        XCTAssertNotNil(roScreen.element("empty-project-create-button"))
        XCTAssertFalse(roScreen.isEnabled("empty-project-create-button"))
        XCTAssertTrue(roScreen.texts().contains { $0.contains("보기 전용으로 연결된 기기에서는 프로젝트를 추가할 수 없어요.") })

        guard let outDir = ProcessInfo.processInfo.environment["AF_CAPTURE_EMPTY_PROJECT_DIR"],
              !outDir.isEmpty else {
            return
        }
        try FileManager.default.createDirectory(atPath: outDir, withIntermediateDirectories: true)

        func capture(name: String, connection: ConnectionStore, scheme: ColorScheme) throws {
            let palette = AgentFlowPalette.resolved(for: scheme)
            let root = AddProjectForm(
                store: projects,
                connection: connection,
                onRefresh: {},
                onOpen: { _ in },
                initialName: "우리 동네 지도"
            )
                .formStyle(.grouped)
                .environment(\.colorScheme, scheme)
                .background(palette.bg)
            let hosting = NSHostingView(rootView: root)
            let frame = NSRect(x: 0, y: 0, width: 320, height: 680)
            hosting.frame = frame
            let window = NSWindow(
                contentRect: frame,
                styleMask: [.borderless],
                backing: .buffered,
                defer: false
            )
            window.appearance = NSAppearance(named: scheme == .dark ? .darkAqua : .aqua)
            window.contentView = hosting
            window.orderFrontRegardless()
            hosting.layoutSubtreeIfNeeded()
            RunLoop.main.run(until: Date().addingTimeInterval(0.15))
            guard let rep = hosting.bitmapImageRepForCachingDisplay(in: hosting.bounds) else {
                window.orderOut(nil)
                XCTFail("Failed to allocate bitmap rep for \(name)")
                return
            }
            hosting.cacheDisplay(in: hosting.bounds, to: rep)
            window.orderOut(nil)
            let png = try XCTUnwrap(rep.representation(using: .png, properties: [:]))
            try png.write(to: URL(fileURLWithPath: outDir).appendingPathComponent(name))
            XCTAssertGreaterThan(png.count, 1000)
        }

        try capture(name: "empty-project-light-320.png", connection: stdConn, scheme: .light)
        try capture(name: "empty-project-dark-320.png", connection: stdConn, scheme: .dark)
        try capture(name: "empty-project-readonly-light-320.png", connection: roConn, scheme: .light)
        try capture(name: "empty-project-readonly-dark-320.png", connection: roConn, scheme: .dark)
    }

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

        let uppercaseJSON = """
        {
          "capabilities": {
            "schema": 1,
            "items": {
              "projects.modes": { "state": "AVAILABLE" }
            }
          }
        }
        """
        let uppercase = try JSONDecoder().decode(SnapshotResponseDTO.self, from: Data(uppercaseJSON.utf8))
        XCTAssertFalse(DtoMapper.mapPhaseBCapabilities(uppercase.capabilities).supportsProjectsModes)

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

    func testProjectModeTabFilteringAndGeneralProjectIssueGuards() {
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

        let reducer = ProjectsReducer()
        let initialLoaded = reducer.reduce(state: ProjectsState(), intent: .loaded([general, coding]))
        XCTAssertEqual(initialLoaded.state.selectedProjectId, "p-g")
        XCTAssertTrue(initialLoaded.effects.isEmpty)

        let staleIssue = IssueSummary(id: "i-1", projectId: "p-g", number: 1, title: "Old", cardState: .idle)
        let selectedGeneral = reducer.reduce(
            state: ProjectsState(projects: [general, coding], selectedProjectId: "p-c", issues: [staleIssue]),
            intent: .selectProject("p-g")
        )
        XCTAssertEqual(selectedGeneral.state.selectedProjectId, "p-g")
        XCTAssertTrue(selectedGeneral.state.issues.isEmpty)
        XCTAssertTrue(selectedGeneral.effects.isEmpty)

        let selectedCoding = reducer.reduce(state: selectedGeneral.state, intent: .selectProject("p-c"))
        XCTAssertEqual(selectedCoding.effects, [.fetchIssues(projectId: "p-c")])
    }

    func testProjectModeUiHidesGitControlsAndSupportsStatefulRedirect() async throws {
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
            )
            .environment(ProjectNotes()),
            width: 390,
            height: 700
        )
        wsScreen.settle()
        XCTAssertNil(wsScreen.element("project-tasks"))
        XCTAssertNotNil(wsScreen.element("project-general-tab-redirect-notice"))
        XCTAssertEqual(page, .overview)
        wsScreen.press("project-manage")
        XCTAssertNotNil(wsScreen.element("project-local-note"))
        XCTAssertNil(wsScreen.element("project-session-inspection"))
        XCTAssertFalse(wsScreen.texts().contains("기본 브랜치"))
        wsScreen.close()

        let redirectScreen = HostedScreen(
            GeneralProjectRedirectWorkspace(
                project: general,
                store: modesProjects,
                connection: conn,
                open: { _, _ in },
                onNewSession: { _ in }
            )
            .environment(ProjectNotes()),
            width: 390,
            height: 700
        )
        redirectScreen.settle()
        XCTAssertNotNil(redirectScreen.element("project-diff-general-redirect-notice"))
        XCTAssertNotNil(redirectScreen.element("project-pm"))
        XCTAssertNil(redirectScreen.element("project-tasks"))
        redirectScreen.close()
    }
}
#endif
