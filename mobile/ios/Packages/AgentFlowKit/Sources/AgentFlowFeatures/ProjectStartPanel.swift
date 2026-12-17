import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct ProjectStartContent {
    let material: ProjectMaterialItem?
    let suggestions: [StarterUsagePreset]

    private static let prioritize = StarterUsagePreset(
        id: "prioritize", title: "순서 정하기", draftText: "우선순위를 정할 수 있도록 핵심 기준을 정리해 주세요."
    )

    init(projectId: String, state: ProjectsState) {
        let project = state.projects.first { $0.id == projectId }
        let available = project != nil && state.serverCapabilities.supportsProjectsMaterials
            && state.materialsErrorByProjectId[projectId] == nil
            && !state.materialsLoadingProjectIds.contains(projectId)
        let recent = available ? state.materialsByProjectId[projectId]?.first { $0.projectId == projectId } : nil
        material = recent
        let next = StarterUsagePreset(id: "next-plan", title: "다음 할 일 정리", draftText: "다음에 할 일을 순서대로 정리해 줘.")
        if recent?.kind == .code {
            suggestions = [
                StarterUsagePreset(id: "review", title: "변경 내용 검토", draftText: "최근 변경 내용에서 확인할 부분과 테스트를 정리해 줘."),
                StarterUsagePreset(id: "summary", title: "팀에 공유할 요약", draftText: "최근 작업 내용을 팀 공지로 요약해 줘."),
                next
            ]
        } else if let recent, recent.kind == .notes || recent.kind == .document,
                  ["행사", "일정", "초대", "모임", "낭독회"].contains(where: { recent.title.contains($0) }) {
            suggestions = [
                StarterUsagePreset(id: "checklist", title: "빠진 준비 확인", draftText: "행사 준비 목록에서 빠진 항목을 찾아 줘."),
                StarterUsagePreset(id: "invitation", title: "초대 문구 쓰기", draftText: "행사 안내를 짧은 초대 문구로 작성해 줘."),
                next
            ]
        } else if recent?.kind == .document || recent?.kind == .notes {
            suggestions = [
                StarterUsagePreset(id: "paragraph", title: "첫 문단 다듬기", draftText: "원고 첫 문단을 내 말투를 살려 다듬어 줘."),
                StarterUsagePreset(id: "headline", title: "제목 제안받기", draftText: "이 글의 분위기에 어울리는 제목을 제안해 줘."),
                next
            ]
        } else if recent?.kind == .data {
            suggestions = [
                StarterUsagePreset(id: "summary", title: "자료 요약하기", draftText: "자료에서 확인할 수 있는 주요 특징을 정리해 주세요."),
                Self.prioritize,
                next
            ]
        } else {
            suggestions = [
                StarterUsagePreset(id: "first-line", title: "첫 문장 써 보기", draftText: "어떤 내용부터 시작하면 좋을지 질문해 주세요."),
                Self.prioritize,
                StarterUsagePreset(id: "ideas", title: "아이디어 모으기", draftText: "다양한 관점에서 아이디어를 제안해 주세요.")
            ]
        }
    }
}

struct ProjectStartPanel: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.horizontalSizeClass) private var widthClass
    let projectId: String
    let projectName: String
    let projects: ProjectsStore
    let showSuggestions: Bool
    let onBrowseMaterials: () -> Void
    let onSuggest: (String) -> Void
    var isProjectPM = true
    @State private var opened = Date()

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let state = projects.state
        let content = ProjectStartContent(projectId: projectId, state: state)
        let canBrowse = state.serverCapabilities.supportsProjectsMaterials && state.projects.contains { $0.id == projectId }
        let separator = widthClass == .compact ? "\n" : " "
        VStack(alignment: .leading, spacing: isProjectPM ? AgentFlowSpace.u4 : AgentFlowSpace.u3) {
            Text(isProjectPM ? "안녕하세요! \(projectName) 프로젝트의\(separator)AgentFlow PM이에요." : "\(projectName) 프로젝트에서 새 대화 시작")
                .font(AgentFlowFont.title.weight(.bold))
                .foregroundStyle(palette.fg)
                .accessibilityAddTraits(.isHeader)
                .lineSpacing(AgentFlowSpace.u1_5)
                .padding(.vertical, isProjectPM ? AgentFlowSpace.u1 : 0)
                .accessibilityIdentifier("project-start-title")
            Text("할 일을 말해 주세요. 예를 들면 이런 걸 도와드려요.")
                .frame(minHeight: AgentFlowSpace.u6 + AgentFlowSpace.u0_5, alignment: .leading)
            VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                ForEach(["프로젝트 상태 확인 (QA, 열린 작업, 실행 중인 런)", "새 작업 범위 정하기와 계획 세우기", "작업 진행 확인과 결과 리뷰"], id: \.self) { example in
                    HStack(alignment: .firstTextBaseline, spacing: AgentFlowSpace.u2) {
                        Text("•")
                            .foregroundStyle(palette.fg3)
                            .frame(width: AgentFlowSpace.u3_5, alignment: .trailing)
                            .accessibilityHidden(true)
                        Text(example)
                    }
                    .frame(minHeight: AgentFlowSpace.u6 + AgentFlowSpace.u0_5, alignment: .leading)
                }
            }
            if isProjectPM {
                Text(opened, format: .verbatim("\(hour: .twoDigits(clock: .twentyFourHour, hourCycle: .zeroBased)):\(minute: .twoDigits)", timeZone: .current, calendar: .current))
                    .font(AgentFlowFont.monoSmall)
                    .frame(minHeight: AgentFlowSpace.u4 + AgentFlowSpace.u0_5)
                    .foregroundStyle(palette.fg3)
                    .padding(.bottom, AgentFlowSpace.u1_5)
            }
            if canBrowse {
                if let item = content.material {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                        Text("최근 자료")
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                            .frame(minHeight: AgentFlowSpace.u5)
                            .padding(.leading, AgentFlowSpace.u1)
                        StarterSuggestionCard(
                            title: item.title,
                            systemImage: content.suggestions.first?.id == "checklist" ? "calendar" : "square.and.pencil",
                            trailingSystemImage: "chevron.right",
                            tone: .accent,
                            supportingText: item.excerpt.isEmpty ? item.relPath : item.excerpt,
                            action: onBrowseMaterials
                        )
                        .accessibilityIdentifier("project-start-material")
                    }
                } else if state.materialsLoadingProjectIds.contains(projectId) {
                    ProgressView("최근 자료 불러오는 중")
                } else if state.materialsErrorByProjectId[projectId] != nil {
                    Button(action: reload) {
                        Text("최근 자료 다시 불러오기")
                            .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.composerButton, alignment: .leading)
                            .contentShape(Rectangle())
                    }
                } else {
                    Button(action: onBrowseMaterials) {
                        Text("자료 찾아보기")
                            .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.composerButton, alignment: .leading)
                            .contentShape(Rectangle())
                    }
                }
            }
            if showSuggestions {
                VStack(spacing: AgentFlowSpace.u2) {
                    ForEach(content.suggestions) { suggestion in
                        StarterSuggestionCard(
                            title: suggestion.title,
                            systemImage: icon(suggestion.id),
                            trailingSystemImage: "arrow.up.right",
                            tone: suggestion.id == content.suggestions.first?.id ? .accent :
                                (suggestion.id == content.suggestions.last?.id ? .neutral : .done)
                        ) {
                            onSuggest(suggestion.draftText)
                        }
                        .accessibilityHint("입력창에 초안만 채웁니다. 전송하지 않습니다.")
                        .accessibilityIdentifier("project-start-suggestion-\(suggestion.id)")
                    }
                }
                .padding(.top, isProjectPM ? AgentFlowSpace.u0_5 : 0)
            }
        }
        .font(AgentFlowFont.body)
        .foregroundStyle(palette.fg2)
        .multilineTextAlignment(.leading)
        .fixedSize(horizontal: false, vertical: true)
        .frame(maxWidth: .infinity, alignment: .leading)
        .task(id: canBrowse ? projectId : nil) {
            if canBrowse { reload() }
        }
    }

    private func reload() {
        projects.send(.loadMaterials(projectId: projectId, query: nil))
    }

    private func icon(_ id: String) -> String {
        switch id {
        case "headline": return "bookmark"
        case "review": return "arrow.triangle.branch"
        case "next-plan", "checklist": return "checklist"
        case "prioritize": return "list.number"
        case "ideas": return "lightbulb"
        default: return "pencil.line"
        }
    }
}
