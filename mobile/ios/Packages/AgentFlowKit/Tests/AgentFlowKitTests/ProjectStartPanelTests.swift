import AgentFlowDomain
@testable import AgentFlowFeatures
import XCTest

final class ProjectStartPanelTests: XCTestCase {
    private func material(_ project: String, title: String, kind: ProjectMaterialKind) -> ProjectMaterialItem {
        ProjectMaterialItem(
            materialId: "test-\(project)",
            projectId: project,
            relPath: "proposal.md",
            title: title,
            kind: kind,
            sizeBytes: 54,
            mtime: "2026-01-01T10:00:00Z",
            sha256: String(repeating: "a", count: 64),
            excerpt: "초안에 자동으로 들어가면 안 되는 자료"
        )
    }

    private func state(_ items: [ProjectMaterialItem]) -> ProjectsState {
        ProjectsState(
            projects: [.init(id: "a", name: "원고", path: "/a", activeSessions: 0, needsYouCount: 0, cardState: .idle)],
            serverCapabilities: .init(schema: PhaseBCapabilityContract.schemaVersion, projectsMaterials: .available),
            materialsByProjectId: ["a": items]
        )
    }

    @MainActor
    func testWritingSuggestionOnlyFillsAnEmptyDraftWithoutMaterialContents() {
        let draft = material("a", title: "이번 주 원고", kind: .document)
        let other = material("b", title: "다른 프로젝트", kind: .code)
        let panel = ProjectStartContent(projectId: "a", state: state([other, draft]))
        XCTAssertEqual(panel.material, draft)
        XCTAssertEqual(panel.suggestions.map(\.title), ["첫 문단 다듬기", "제목 제안받기", "다음 할 일 정리"])
        let session = NewProjectSessionViewModel()
        XCTAssertTrue(session.selectUsagePreset(panel.suggestions[0]))
        XCTAssertEqual(session.draftText, "원고 첫 문단을 내 말투를 살려 다듬어 줘.")
        XCTAssertFalse(session.draftText.contains(draft.excerpt))
        session.draftText = "기존 초안"
        XCTAssertFalse(session.selectUsagePreset(panel.suggestions[1]))
        XCTAssertEqual(session.draftText, "기존 초안")
        XCTAssertEqual(session.draftNotice, NewProjectSessionCopy.draftProtectedNotice)
    }

    func testNoStaleCardAfterProjectSwitchOrWhenMaterialsUnavailable() {
        var current = state([material("a", title: "변경 기록", kind: .code)])
        XCTAssertEqual(ProjectStartContent(projectId: "a", state: current).suggestions.first?.title, "변경 내용 검토")
        XCTAssertNil(ProjectStartContent(projectId: "b", state: current).material)
        current.materialsLoadingProjectIds.insert("a")
        XCTAssertNil(ProjectStartContent(projectId: "a", state: current).material)
        current.materialsLoadingProjectIds.remove("a")
        current.materialsErrorByProjectId["a"] = "자료 오류"
        XCTAssertNil(ProjectStartContent(projectId: "a", state: current).material)
        current.materialsErrorByProjectId.removeAll()
        current.serverCapabilities = .unavailable
        XCTAssertNil(ProjectStartContent(projectId: "a", state: current).material)
    }

    func testEventAndEmptyProjectsOfferDistinctSuggestions() {
        let current = state([material("a", title: "책방 행사 일정", kind: .notes)])
        let event = ProjectStartContent(projectId: "a", state: current)
        XCTAssertEqual(event.suggestions.map(\.title), ["빠진 준비 확인", "초대 문구 쓰기", "다음 할 일 정리"])
        let empty = ProjectStartContent(projectId: "a", state: state([]))
        XCTAssertNil(empty.material)
        XCTAssertEqual(empty.suggestions.map(\.title), ["첫 문장 써 보기", "순서 정하기", "아이디어 모으기"])
        XCTAssertNotEqual(empty.suggestions, event.suggestions)
    }

    func testUnavailableGitMaterialsCannotSuggestCodeReview() {
        var current = state([material("a", title: "최근 변경", kind: .code)])
        current.projects[0].isGitRepo = true
        current.serverCapabilities = .unavailable
        let panel = ProjectStartContent(projectId: "a", state: current)
        XCTAssertNil(panel.material)
        XCTAssertEqual(panel.suggestions, ProjectStartContent(projectId: "a", state: state([])).suggestions)
    }

    func testDataTitleCannotSwitchToEventActions() {
        let current = state([material("a", title: "행사 통계", kind: .data)])
        let panel = ProjectStartContent(projectId: "a", state: current)
        XCTAssertEqual(panel.suggestions.map(\.title), ["자료 요약하기", "순서 정하기", "다음 할 일 정리"])
    }
}
