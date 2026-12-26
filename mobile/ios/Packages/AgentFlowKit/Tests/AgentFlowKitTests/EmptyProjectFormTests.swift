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
    private let route = "POST /api/projects/empty"

    func testEmptyProjectErrorMessagesMapEveryServerCodeAndFallback() {
        let folderExists = DomainError.serverRefused(code: " PROJECT_FOLDER_EXISTS ", message: "exists")
        XCTAssertTrue(WorkspaceClient.isProjectFolderExists(folderExists))
        XCTAssertFalse(WorkspaceClient.isProjectFolderExists(DomainError.serverRefused(code: "invalid_project_name", message: "bad")))

        XCTAssertTrue(WorkspaceClient.emptyProjectErrorMessage(for: DomainError.serverRefused(code: "invalid_project_name", message: "")).contains("프로젝트 이름"))
        XCTAssertTrue(WorkspaceClient.emptyProjectErrorMessage(for: DomainError.serverRefused(code: "project_folder_unavailable", message: "")).contains("폴더를 만들 수 없어요"))
        XCTAssertTrue(WorkspaceClient.emptyProjectErrorMessage(for: folderExists).contains("이미 있어요"))
        XCTAssertTrue(WorkspaceClient.emptyProjectErrorMessage(for: DomainError.serverRefused(code: "git_not_found", message: "")).contains("Git"))
        XCTAssertTrue(WorkspaceClient.emptyProjectErrorMessage(for: DomainError.serverRefused(code: "project_add_restricted", message: "")).contains("정해진 프로젝트"))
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

    func testCreateEmptySendsNormalizedParentAndHandlesReceiptFailures() async throws {
        let desk = try await ScreenActionDesk(scope: .standard)
        let workspace = desk.repository.workspace(for: desk.profile)

        desk.server.reply(route, #"{"code":0,"registration":{"project":{"id":"p-1","path":"/tmp/alpha"},"kit":{"action":"ok"}}}"#)
        let created = try await workspace.createEmpty(name: "alpha", parentDir: "   ")
        XCTAssertEqual(created, WorkspaceClient.CreatedEmptyProject(id: "p-1", path: "/tmp/alpha"))
        let firstBody = try XCTUnwrap(
            JSONSerialization.jsonObject(with: Data(try XCTUnwrap(desk.server.requests(route).first).body.utf8)) as? [String: Any]
        )
        XCTAssertEqual(firstBody["name"] as? String, "alpha")
        XCTAssertNil(firstBody["parentDir"])

        _ = try await workspace.createEmpty(name: "beta", parentDir: " /tmp/custom ")
        let secondBody = try XCTUnwrap(
            JSONSerialization.jsonObject(with: Data(try XCTUnwrap(desk.server.requests(route).last).body.utf8)) as? [String: Any]
        )
        XCTAssertEqual(secondBody["parentDir"] as? String, "/tmp/custom")

        desk.server.reply(route, #"{"timedOut":true}"#)
        do {
            _ = try await workspace.createEmpty(name: "timeout")
            XCTFail("Expected timedOut refusal")
        } catch let error as DomainError {
            guard case .serverRefused(let code, _) = error else { return XCTFail("Unexpected error: \(error)") }
            XCTAssertEqual(code, "project_add_failed")
        }

        desk.server.reply(route, #"{"code":1,"error":{"code":"project_folder_exists","message":"already exists"}}"#)
        do {
            _ = try await workspace.createEmpty(name: "dup")
            XCTFail("Expected project_folder_exists")
        } catch {
            XCTAssertTrue(WorkspaceClient.isProjectFolderExists(error))
        }

        desk.server.reply(route, #"{"code":0,"registration":{"project":{"id":"p-2","path":"/tmp/blocked"},"kit":{"action":"blocked"}}}"#)
        do {
            _ = try await workspace.createEmpty(name: "blocked")
            XCTFail("Expected kit_upgrade_blocked")
        } catch let error as DomainError {
            guard case .serverRefused(let code, _) = error else { return XCTFail("Unexpected error: \(error)") }
            XCTAssertEqual(code, "kit_upgrade_blocked")
        }

        let readonlyDesk = try await ScreenActionDesk(scope: .readonly)
        do {
            _ = try await readonlyDesk.repository.workspace(for: readonlyDesk.profile).createEmpty(name: "ro")
            XCTFail("Expected readonly refusal")
        } catch {}
        XCTAssertTrue(readonlyDesk.server.requests(route).isEmpty)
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

        let stdScreen = HostedScreen(
            AddProjectForm(store: projects, connection: stdConn, onRefresh: {}, onOpen: { _ in }),
            width: 320,
            height: 680
        )
        defer { stdScreen.close() }
        stdScreen.settle()
        XCTAssertNotNil(stdScreen.element("empty-project-name-input"))
        XCTAssertNotNil(stdScreen.element("empty-project-create-button"))
        XCTAssertFalse(stdScreen.isEnabled("empty-project-create-button"))

        let roScreen = HostedScreen(
            AddProjectForm(store: projects, connection: roConn, onRefresh: {}, onOpen: { _ in }),
            width: 320,
            height: 680
        )
        defer { roScreen.close() }
        roScreen.settle()
        XCTAssertNotNil(roScreen.element("empty-project-create-button"))
        XCTAssertFalse(roScreen.isEnabled("empty-project-create-button"))

        guard let outDir = ProcessInfo.processInfo.environment["AF_CAPTURE_EMPTY_PROJECT_DIR"],
              !outDir.isEmpty else {
            return
        }
        try FileManager.default.createDirectory(atPath: outDir, withIntermediateDirectories: true)

        func capture(name: String, connection: ConnectionStore, scheme: ColorScheme) throws {
            let palette = AgentFlowPalette.resolved(for: scheme)
            let root = AddProjectForm(store: projects, connection: connection, onRefresh: {}, onOpen: { _ in })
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
