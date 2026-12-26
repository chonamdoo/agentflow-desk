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
}
#endif
