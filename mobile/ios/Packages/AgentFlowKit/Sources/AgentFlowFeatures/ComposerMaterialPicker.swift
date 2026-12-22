import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

public struct ComposerMaterialAccess {
    let projects: ProjectsStore
    let canAttach: Bool
    let onAttach: (AttachedMaterialDraft) -> Void

    @MainActor
    init(
        projects: ProjectsStore,
        connection: ConnectionState,
        estopActive: Bool,
        onAttach: @escaping (AttachedMaterialDraft) -> Void
    ) {
        self.projects = projects
        self.onAttach = onAttach
        let capabilities = projects.state.serverCapabilities
        canAttach = connection.activeProfile != nil
            && connection.canEditWorkspace
            && !estopActive
            && capabilities.supportsProjectsMaterials
            && capabilities.supportsMaterialRefGuard
    }

    @MainActor
    func attach(_ material: AttachedMaterialDraft) {
        guard canAttach else { return }
        onAttach(material)
    }

    static func quickActions(for access: ComposerMaterialAccess?, canCompose: Bool) -> [HomeComposerQuickAction] {
        guard let access, access.canAttach, canCompose else { return [] }
        return [
            HomeComposerQuickAction(
                id: "composer-project-materials-button",
                title: "최근 자료",
                systemImage: "doc.text",
                destination: .openMaterials
            )
        ]
    }
}

struct ComposerMaterialPicker: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.dismiss) private var dismiss
    let access: ComposerMaterialAccess
    let fixedProjectId: String?
    @State private var chosenProjectId: String?

    var body: some View {
        let projects = access.projects.state.projects
        if let id = fixedProjectId ?? chosenProjectId ?? (projects.count == 1 ? projects.first?.id : nil) {
            ProjectMaterialsBrowserSheet(
                projectId: id,
                projectName: projects.first { $0.id == id }?.name ?? "프로젝트",
                projects: access.projects,
                canAttachForSend: access.canAttach,
                onAttachMaterial: access.attach
            )
        } else {
            projectList(projects)
        }
    }

    private func projectList(_ projects: [ProjectSummary]) -> some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        return NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    if let error = access.projects.state.errorMessage {
                        RefusalNoticeBanner(title: "프로젝트를 불러오지 못했습니다", detail: error)
                    }
                    if projects.isEmpty {
                        if access.projects.state.isLoading {
                            ProgressView("프로젝트 불러오는 중")
                                .frame(maxWidth: .infinity)
                                .padding(.vertical, AgentFlowSpace.u6)
                        } else {
                            EmptyStateCard(
                                title: "표시할 프로젝트가 없습니다",
                                detail: "데스크톱에서 프로젝트를 추가한 뒤 다시 불러와 주세요.",
                                actionTitle: "다시 불러오기",
                                action: { access.projects.send(.load) }
                            )
                        }
                    }
                    ForEach(projects) { project in
                        Button { chosenProjectId = project.id } label: {
                            Text(project.name)
                                .font(AgentFlowFont.ui.weight(.semibold))
                                .foregroundStyle(palette.fg)
                                .fixedSize(horizontal: false, vertical: true)
                                .frame(maxWidth: .infinity, minHeight: AgentFlowLayout.controlMinHeight, alignment: .leading)
                                .padding(.horizontal, AgentFlowSpace.u3)
                                .agentFlowCard()
                        }
                        .buttonStyle(TactileCardButtonStyle())
                        .accessibilityIdentifier("composer-material-project-\(project.id)")
                    }
                }
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.top, AgentFlowSpace.u3)
                .padding(.bottom, AgentFlowLayout.sheetBottomClearance)
            }
            .screenBackground(palette)
            .navigationTitle("자료를 고를 프로젝트")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button { dismiss() } label: {
                        Text("닫기")
                            .frame(minWidth: 44, minHeight: 44)
                            .contentShape(Rectangle())
                    }
                }
            }
        }
        .presentationDetents([.fraction(0.8), .large])
        .presentationDragIndicator(.visible)
        .presentationCornerRadius(AgentFlowRadius.xl2)
    }
}

extension View {
    func composerMaterialPicker(
        isPresented: Binding<Bool>,
        access: ComposerMaterialAccess?,
        projectId: String? = nil
    ) -> some View {
        sheet(isPresented: isPresented) {
            if let access {
                ComposerMaterialPicker(access: access, fixedProjectId: projectId)
            }
        }
    }
}
