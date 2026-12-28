import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct AttachedMaterialBar: View {
    @Environment(\.colorScheme) private var colorScheme
    let material: AttachedMaterialDraft
    let refusal: MaterialSendRefusalKind?
    let onRefreshMaterial: (() -> Void)?
    let onSwitchTarget: (() -> Void)?
    let onUnlink: () -> Void

    static let deliveryLimitNotice = "자료 내용은 아직 모델에 전달되지 않습니다. 필요한 부분은 메시지에 적어 주세요."

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)

        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            HStack(spacing: AgentFlowSpace.u2) {
                Image(systemName: "doc.text")
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .foregroundStyle(palette.accent)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                    Text(material.title)
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg)
                        .lineLimit(1)
                    Text("\(material.ref.kind.labelKo) · \(material.relPath)")
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.fg3)
                        .lineLimit(1)
                        .truncationMode(.middle)
                }
                .padding(.vertical, AgentFlowSpace.u1_5)
                Spacer(minLength: AgentFlowSpace.u1)
                Button(action: onUnlink) {
                    Image(systemName: "xmark")
                        .font(AgentFlowFont.xxxs.weight(.bold))
                        .foregroundStyle(palette.fg3)
                        .frame(minWidth: 44, minHeight: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("자료 연결 해제")
                .accessibilityIdentifier("attached-material-unlink")
            }
            .padding(.leading, AgentFlowSpace.u3)
            .padding(.trailing, AgentFlowSpace.u1)
            .background(shape.fill(palette.hov))

            Text(Self.deliveryLimitNotice)
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg2)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityIdentifier("attached-material-delivery-limit")

            if let refusal {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    Text(refusal.userFacingMessageKo)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.failed)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityIdentifier("material-refusal-reason")

                    HStack(spacing: AgentFlowSpace.u2) {
                        if refusal.suggestsRefreshMaterial, let onRefreshMaterial {
                            Button(action: onRefreshMaterial) {
                                Text("자료 새로고침")
                                    .font(AgentFlowFont.xxs.weight(.semibold))
                                    .foregroundStyle(palette.fg)
                                    .padding(.horizontal, AgentFlowSpace.u3)
                                    .frame(minHeight: 44)
                                    .background(
                                        RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                            .fill(palette.s2)
                                    )
                                    .overlay(
                                        RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                            .strokeBorder(palette.line2, lineWidth: AgentFlowBorder.hairline)
                                    )
                                    .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .accessibilityIdentifier("material-refusal-refresh")
                        }

                        if refusal.suggestsSwitchTarget, let onSwitchTarget {
                            Button(action: onSwitchTarget) {
                                Text("대상 전환")
                                    .font(AgentFlowFont.xxs.weight(.semibold))
                                    .foregroundStyle(palette.fg)
                                    .padding(.horizontal, AgentFlowSpace.u3)
                                    .frame(minHeight: 44)
                                    .background(
                                        RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                            .fill(palette.s2)
                                    )
                                    .overlay(
                                        RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                            .strokeBorder(palette.line2, lineWidth: AgentFlowBorder.hairline)
                                    )
                                    .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .accessibilityIdentifier("material-refusal-switch-target")
                        }

                        Button(action: onUnlink) {
                            Text("연결 해제")
                                .font(AgentFlowFont.xxs.weight(.semibold))
                                .foregroundStyle(palette.fg2)
                                .padding(.horizontal, AgentFlowSpace.u3)
                                .frame(minHeight: 44)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("material-refusal-unlink")
                    }
                }
                .padding(AgentFlowSpace.u3)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(shape.fill(palette.hov))
                .accessibilityElement(children: .contain)
                .accessibilityIdentifier("material-refusal-banner")
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("attached-material-bar")
    }
}

struct ProjectMaterialsBrowserSheet: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.dismiss) private var dismiss
    let projectId: String
    let projectName: String
    let projects: ProjectsStore
    let canAttachForSend: Bool
    let onAttachMaterial: ((AttachedMaterialDraft) -> Void)?
    let fileViewerDataSource: (any FileViewerDataSource)?
    @State private var query = ""
    @State private var fullScreenViewer: FileViewerViewModel?

    init(
        projectId: String,
        projectName: String,
        projects: ProjectsStore,
        canAttachForSend: Bool,
        onAttachMaterial: ((AttachedMaterialDraft) -> Void)?,
        fileViewerDataSource: (any FileViewerDataSource)? = nil
    ) {
        self.projectId = projectId
        self.projectName = projectName
        self.projects = projects
        self.canAttachForSend = canAttachForSend
        self.onAttachMaterial = onAttachMaterial
        self.fileViewerDataSource = fileViewerDataSource
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let state = projects.state
        let items = state.materialsByProjectId[projectId] ?? []
        let isLoading = state.materialsLoadingProjectIds.contains(projectId)
        let errorMessage = state.materialsErrorByProjectId[projectId]

        VStack(spacing: 0) {
            HStack(spacing: AgentFlowSpace.u1) {
                Button {
                    projects.send(.dismissMaterialPreview)
                    dismiss()
                } label: {
                    Image(systemName: "chevron.backward")
                        .font(.system(size: AgentFlowComponentSize.iconMd, weight: .semibold))
                        .foregroundStyle(palette.fg)
                        .frame(width: 44, height: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .keyboardShortcut(.cancelAction)
                .accessibilityLabel("뒤로")
                .accessibilityIdentifier("project-materials-back")
                Text("파일")
                    .font(AgentFlowFont.title.weight(.semibold))
                    .foregroundStyle(palette.fg)
                    .lineLimit(1)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .accessibilityLabel("\(projectName) 파일")
                    .accessibilityAddTraits(.isHeader)
            }
            .padding(.horizontal, AgentFlowSpace.u2)
            .frame(minHeight: AgentFlowLayout.phoneHeaderHeight)
            .background(palette.bg)

            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                    Text(projectName)
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg3)
                    WorkspaceSearchField(text: $query, prompt: "자료 이름 또는 경로 검색") {
                        projects.send(.loadMaterials(projectId: projectId, query: query.isEmpty ? nil : query))
                    }

                    if let errorMessage {
                        RefusalNoticeBanner(title: "최근 자료를 불러오지 못했습니다", detail: errorMessage)
                    }

                    if isLoading && items.isEmpty {
                        ProgressView("최근 자료 불러오는 중")
                            .frame(maxWidth: .infinity)
                            .padding(.vertical, AgentFlowSpace.u6)
                    } else if items.isEmpty && errorMessage == nil {
                        EmptyStateCard(
                            title: "표시할 최근 자료가 없습니다",
                            detail: "허용된 프로젝트 폴더의 최근 문서·메모·코드 파일이 여기에 표시됩니다."
                        )
                    } else {
                        VStack(spacing: AgentFlowSpace.u2) {
                            ForEach(items) { item in
                                Button {
                                    projects.send(.previewMaterial(projectId: projectId, materialId: item.materialId, forSend: false))
                                } label: {
                                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                                        HStack(spacing: AgentFlowSpace.u2) {
                                            Text(item.title)
                                                .font(AgentFlowFont.ui.weight(.semibold))
                                                .foregroundStyle(palette.fg)
                                                .lineLimit(1)
                                            Spacer(minLength: 0)
                                            KindTag(item.kind.labelKo)
                                        }
                                        Text(item.relPath)
                                            .font(AgentFlowFont.monoXxs)
                                            .foregroundStyle(palette.fg4)
                                            .lineLimit(1)
                                            .truncationMode(.middle)
                                        if !item.excerpt.isEmpty {
                                            Text(item.excerpt)
                                                .font(AgentFlowFont.xxs)
                                                .foregroundStyle(palette.fg3)
                                                .lineLimit(2)
                                        }
                                    }
                                    .padding(AgentFlowSpace.u3)
                                    .frame(maxWidth: .infinity, minHeight: 56, alignment: .leading)
                                    .agentFlowCard()
                                }
                                .buttonStyle(TactileCardButtonStyle())
                                .accessibilityIdentifier("project-material-row-\(item.materialId)")
                            }
                        }
                    }

                    if let previewError = state.materialPreviewError {
                        RefusalNoticeBanner(title: "자료 미리보기 오류", detail: previewError)
                    }

                    if let preview = state.materialPreview, preview.item.projectId == projectId {
                        materialPreviewCard(preview, palette: palette)
                    }
                }
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.top, AgentFlowSpace.u2)
                .padding(.bottom, AgentFlowLayout.sheetBottomClearance)
            }
            .screenBackground(palette)
            .onAppear {
                projects.send(.loadMaterials(projectId: projectId, query: nil))
            }
            .onDisappear {
                projects.send(.dismissMaterialPreview)
            }
        }
        .background(palette.bg.ignoresSafeArea())
        #if os(iOS)
        .toolbar(.hidden, for: .navigationBar)
        .fullScreenCover(isPresented: Binding(
            get: { fullScreenViewer != nil },
            set: { if !$0 { fullScreenViewer?.close(); fullScreenViewer = nil } }
        )) {
            if let viewer = fullScreenViewer {
                FileViewer(
                    viewModel: viewer,
                    projectId: projectId,
                    allowExport: canAttachForSend && !viewer.isTruncated,
                    onDismiss: {
                        viewer.close()
                        fullScreenViewer = nil
                    }
                )
            }
        }
        #else
        .sheet(isPresented: Binding(
            get: { fullScreenViewer != nil },
            set: { if !$0 { fullScreenViewer?.close(); fullScreenViewer = nil } }
        )) {
            if let viewer = fullScreenViewer {
                FileViewer(
                    viewModel: viewer,
                    projectId: projectId,
                    allowExport: canAttachForSend && !viewer.isTruncated,
                    onDismiss: {
                        viewer.close()
                        fullScreenViewer = nil
                    }
                )
            }
        }
        #endif
    }

    @ViewBuilder
    private func materialPreviewCard(_ preview: ProjectMaterialPreview, palette: AgentFlowPalette) -> some View {
        let viewerKind = ViewerKind.infer(fromFilename: preview.item.relPath)
        let isExecutable = viewerKind == .executable
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            HStack {
                Text("미리보기 · \(preview.item.title)")
                    .font(AgentFlowFont.ui.weight(.semibold))
                    .foregroundStyle(palette.fg)
                Spacer(minLength: 0)
                KindTag(preview.item.kind.labelKo)
            }
            Text(preview.item.relPath)
                .font(AgentFlowFont.monoXxs)
                .foregroundStyle(palette.fg4)

            if preview.previewAvailable, let content = preview.content {
                if isExecutable {
                    Text("실행 파일은 경고 확인 전까지 내용을 표시하지 않습니다.")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.failed)
                        .padding(AgentFlowSpace.u2)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(
                            RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                .fill(palette.s2)
                        )
                        .accessibilityIdentifier("project-material-executable-warning")
                } else {
                    ScrollView {
                        Text(verbatim: content)
                            .font(AgentFlowFont.monoSmall)
                            .foregroundStyle(palette.fg2)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .textSelection(.enabled)
                    }
                    .frame(maxHeight: 220)
                    .padding(AgentFlowSpace.u2)
                    .background(
                        RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                            .fill(palette.s2)
                    )
                }

                Button {
                    let viewer = FileViewerViewModel(dataSource: fileViewerDataSource)
                    viewer.setStaticContent(
                        title: preview.item.title,
                        path: preview.item.relPath,
                        content: content,
                        viewerKind: viewerKind,
                        etag: preview.item.sha256,
                        isExecutable: isExecutable,
                        isTruncated: preview.truncated
                    )
                    fullScreenViewer = viewer
                } label: {
                    Text("전체 화면으로 보기")
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg)
                        .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlMd)
                        .background(
                            RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                .fill(palette.s2)
                        )
                        .overlay(
                            RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                .strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline)
                        )
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("project-material-open-viewer")
            } else {
                Text("이 파일은 텍스트 미리보기를 제공하지 않습니다.")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
            }

            if preview.truncated {
                Text("일부 내용만 미리보기로 표시됩니다.")
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.fg4)
            }

            if canAttachForSend, let onAttachMaterial {
                Button {
                    onAttachMaterial(AttachedMaterialDraft(item: preview.item))
                    projects.send(.dismissMaterialPreview)
                    dismiss()
                } label: {
                    Text("이 자료로 요청 작성")
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.actionInk)
                        .frame(maxWidth: .infinity, minHeight: 44)
                        .background(
                            RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                .fill(palette.action)
                        )
                        .contentShape(Rectangle())
                }
                .buttonStyle(TactilePillButtonStyle())
                .accessibilityIdentifier("project-material-attach")
            }
        }
        .padding(AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard()
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("project-material-preview-card")
    }
}
