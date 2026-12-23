#if os(macOS)
@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import SwiftUI
import XCTest

@MainActor
final class ComposerMaterialPickerTests: XCTestCase {
    private let sha = String(repeating: "a", count: 64)
    private var item: ProjectMaterialItem {
        ProjectMaterialItem(
            materialId: "mat-1", projectId: "p1", relPath: "docs/plan.md", title: "기획서", kind: .document,
            sizeBytes: 10, mtime: "2026-12-01T00:00:00Z", sha256: sha, excerpt: "요약", truncated: false
        )
    }
    private var draft: AttachedMaterialDraft { AttachedMaterialDraft(item: item) }

    private func project(_ id: String) -> ProjectSummary {
        ProjectSummary(id: id, name: "프로젝트 \(id)", path: "/\(id)", activeSessions: 0, needsYouCount: 0, cardState: .idle)
    }

    private func projects(
        _ ids: [String] = ["p1", "p2"],
        capabilities: PhaseBServerCapabilities = .allAvailable
    ) -> ProjectsStore {
        let item = item
        return ProjectsStore(
            initialState: ProjectsState(projects: ids.map(project), serverCapabilities: capabilities),
            reducer: ProjectsReducer()
        ) { effect, dispatch in
            switch effect {
            case .fetchMaterials(let projectId, _):
                dispatch(.materialsLoaded(projectId: projectId, result: ProjectMaterialListResult(projectId: projectId, items: [item])))
            case .fetchMaterialPreview:
                dispatch(.materialPreviewLoaded(ProjectMaterialPreview(item: item, content: "내용", previewAvailable: true, truncated: false)))
            default:
                break
            }
        }
    }

    private func connection(scope: MobileScope = .standard) throws -> ConnectionState {
        let profile = try ScreenActionDesk.host("desk", scope: scope)
        return ConnectionState(profiles: [profile], activeProfileId: profile.id)
    }

    func testChosenProjectMaterialIsAttachedOnce() throws {
        var attached: [AttachedMaterialDraft] = []
        let access = ComposerMaterialAccess(projects: projects(), connection: try connection(), estopActive: false) {
            attached.append($0)
        }
        let screen = HostedScreen(ComposerMaterialPicker(access: access, fixedProjectId: nil))
        defer { screen.close() }
        XCTAssertNil(screen.element("project-material-row-mat-1"))
        XCTAssertTrue(screen.press("composer-material-project-p1"))
        XCTAssertTrue(screen.press("project-material-row-mat-1"))
        XCTAssertTrue(screen.press("project-material-attach"))
        XCTAssertEqual(attached, [draft])
    }

    func testSessionPickerStaysInItsOwnProject() throws {
        let access = ComposerMaterialAccess(projects: projects(), connection: try connection(), estopActive: false) { _ in }
        let screen = HostedScreen(ComposerMaterialPicker(access: access, fixedProjectId: "p1"))
        defer { screen.close() }
        XCTAssertNil(screen.element("composer-material-project-p2"))
        XCTAssertNotNil(screen.element("project-material-row-mat-1"))
    }

    func testMaterialsAreOfferedOnlyWhenThePhoneMaySendThem() throws {
        var attached = 0
        func access(
            _ connection: ConnectionState,
            capabilities: PhaseBServerCapabilities = .allAvailable,
            estop: Bool = false
        ) -> ComposerMaterialAccess {
            ComposerMaterialAccess(projects: projects(capabilities: capabilities), connection: connection, estopActive: estop) { _ in
                attached += 1
            }
        }
        let allowed = access(try connection())
        XCTAssertEqual(ComposerMaterialAccess.quickActions(for: allowed, canCompose: true).map(\.destination), [.openMaterials])
        XCTAssertEqual(ComposerMaterialAccess.quickActions(for: allowed, canCompose: false), [])
        allowed.attach(draft)
        XCTAssertEqual(attached, 1)

        var repair = try connection()
        repair.requiresRepair = true
        let refused = [
            access(ConnectionState()),
            access(try connection(scope: .readonly)),
            access(repair),
            access(try connection(), estop: true),
            access(try connection(), capabilities: PhaseBServerCapabilities()),
            access(try connection(), capabilities: PhaseBServerCapabilities(
                schema: PhaseBCapabilityContract.schemaVersion, projectsMaterials: .available
            ))
        ]
        for (index, item) in refused.enumerated() {
            XCTAssertEqual(ComposerMaterialAccess.quickActions(for: item, canCompose: true), [], "\(index)")
            item.attach(draft)
        }
        XCTAssertEqual(ComposerMaterialAccess.quickActions(for: nil, canCompose: true), [])
        XCTAssertEqual(attached, 1)
    }

    func testAttachedMaterialLeavesWithTheSessionMessage() async throws {
        let desk = try await ScreenActionDesk()
        desk.server.reply("GET /api/sessions/s1", #"{"session":{"id":"s1","projectId":"p1","title":"대화","status":"idle","role":"agent"},"items":[]}"#)
        desk.server.reply("POST /api/sessions/s1/messages", #"{"ok":true,"sessionId":"s1","turnId":"t1","status":"running"}"#)
        let store = AppStores.makeProjectSessionStore(projectRepo: desk.repository)
        store.send(.open(sessionId: "s1", projectName: "앱", cachedSession: nil))
        await waitForScreen("대화") { store.state.session != nil }
        ComposerMaterialAccess(projects: projects(), connection: try connection(), estopActive: false) {
            store.send(.attachMaterial($0))
        }.attach(draft)
        store.send(.updateComposer("이 문서를 검토해 주세요"))
        store.send(.sendMessage)
        await waitForScreen("전송") { desk.server.requests("POST /api/sessions/s1/messages").count == 1 }

        let sent = try XCTUnwrap(desk.server.requests("POST /api/sessions/s1/messages").first)
        let body = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(sent.body.utf8)) as? [String: Any])
        let ref = try XCTUnwrap(body["materialRef"] as? [String: Any])
        XCTAssertEqual(ref["projectId"] as? String, "p1")
        XCTAssertEqual(ref["sha256"] as? String, sha)
        await waitForScreen("첨부 비움") { store.state.attachedMaterial == nil }
    }

    func testAttachedMaterialSurvivesTypingAndLeavesWithTheBotMessage() {
        let bots = BotsReducer()
        let attached = bots.reduce(state: BotsState(), intent: .attachMaterial(botId: "b1", material: draft)).state
        let retyped = bots.reduce(
            state: attached,
            intent: .updateBotDraft(botId: "b1", draft: ComposerDraftSnapshot(text: "검토", attachedMaterial: draft))
        ).state
        XCTAssertEqual(retyped.draftsByBotId["b1"]?.attachedMaterial, draft)
        let botSend = bots.reduce(state: retyped, intent: .sendPrompt(botId: "b1", prompt: "검토", model: nil, attachments: []))
        XCTAssertEqual(botSend.effects.filter { "\($0)".contains("mat-1") }.count, 1)
    }

    func testLongProjectNamesFitThePhoneInBothThemes() throws {
        let long = ProjectSummary(
            id: "long", name: String(repeating: "긴 프로젝트 이름 ", count: 20), path: "/l",
            activeSessions: 0, needsYouCount: 0, cardState: .idle
        )
        let store = ProjectsStore(
            initialState: ProjectsState(projects: [long, project("p2")], serverCapabilities: .allAvailable),
            reducer: ProjectsReducer()
        ) { _, _ in }
        let access = ComposerMaterialAccess(projects: store, connection: try connection(), estopActive: false) { _ in }
        for scheme in [ColorScheme.light, .dark] {
            let screen = HostedScreen(ComposerMaterialPicker(access: access, fixedProjectId: nil), colorScheme: scheme, width: 320)
            let row = try XCTUnwrap(screen.element("composer-material-project-long"))
            XCTAssertLessThanOrEqual(row.accessibilityFrame().width, 320)
            screen.close()
        }
    }
}
#endif
