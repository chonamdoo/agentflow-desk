import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct ComposerModelChipLabel: View {
    @Environment(\.colorScheme) private var colorScheme
    let title: String
    let isDisabled: Bool

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let isDark = colorScheme == .dark
        let fill = isDark ? palette.s3 : palette.s2

        HStack(spacing: 5) {
            Text(title)
                .font(AgentFlowFont.xxs.weight(.semibold))
                .foregroundStyle(palette.fg2)
                .lineLimit(1)
                .truncationMode(.tail)
            Image(systemName: "chevron.down")
                .font(.system(size: 9, weight: .semibold))
                .foregroundStyle(palette.fg3)
        }
        .padding(.horizontal, 11)
        .padding(.vertical, 7)
        .background(Capsule(style: .continuous).fill(fill))
        .overlay(Capsule(style: .continuous).strokeBorder(palette.line, lineWidth: 1))
        .opacity(isDisabled ? 0.55 : 1.0)
    }
}

struct ComposerModelPicker: View {
    let repository: any ComposerModelRepository
    let target: ComposerModelTarget
    let currentModel: String?
    @Binding var selection: ComposerModel?

    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.isEnabled) private var isEnabled
    @State private var presented = false
    @State private var models: [ComposerModel]?
    @State private var error: String?

    var body: some View {
        let chipTitle = selection?.label ?? currentModel ?? "기본 모델"
        Button {
            models = nil
            error = nil
            presented = true
        } label: {
            ComposerModelChipLabel(title: chipTitle, isDisabled: !isEnabled)
                .frame(minHeight: 44)
                .contentShape(Capsule(style: .continuous))
        }
        .buttonStyle(TactilePillButtonStyle())
        .accessibilityLabel("대화 모델")
        .accessibilityValue(chipTitle)
        .accessibilityIdentifier("composer-model-chip")
        .sheet(isPresented: $presented) {
            ComposerModelSheet(
                currentModel: currentModel,
                selection: $selection,
                models: models,
                error: error,
                onClose: { presented = false }
            )
            .presentationDetents([.medium, .large])
            .presentationDragIndicator(.visible)
            .presentationCornerRadius(AgentFlowRadius.xl2)
            .task {
                do {
                    models = try await repository.fetchComposerModels(for: target)
                } catch DomainError.serverRefused(let code, _) where code == "http_404" {
                    models = []
                } catch {
                    if !Task.isCancelled {
                        self.error = (error as? DomainError)?.userFacingMessageKo ?? error.localizedDescription
                    }
                }
            }
        }
    }
}

private struct ComposerModelSheet: View {
    @Environment(\.colorScheme) private var colorScheme
    let currentModel: String?
    @Binding var selection: ComposerModel?
    let models: [ComposerModel]?
    let error: String?
    let onClose: () -> Void

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)

        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    if let error {
                        RefusalNoticeBanner(title: "모델 목록을 불러오지 못했습니다", detail: error)
                    }

                    optionCard(
                        title: "기본 모델",
                        subtitle: currentModel.map { "호스트 기본 설정 · \($0)" } ?? "호스트 기본 설정",
                        isSelected: selection == nil,
                        palette: palette
                    ) {
                        selection = nil
                        onClose()
                    }

                    if let models {
                        if models.isEmpty && error == nil {
                            Text("호스트에 사용 가능한 구독 모델이 없습니다.")
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.fg3)
                                .padding(AgentFlowSpace.u3)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .agentFlowCard(cornerRadius: AgentFlowRadius.lg)
                        }
                        ForEach(models, id: \.self) { model in
                            optionCard(
                                title: model.label,
                                subtitle: model.provider,
                                isSelected: selection == model,
                                palette: palette
                            ) {
                                selection = model
                                onClose()
                            }
                        }
                    } else if error == nil {
                        ProgressView()
                            .frame(maxWidth: .infinity)
                            .padding(.vertical, AgentFlowSpace.u5)
                    }
                }
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.top, AgentFlowSpace.u3)
                .padding(.bottom, AgentFlowLayout.sheetBottomClearance)
            }
            .screenBackground(palette)
            .navigationTitle("모델 선택")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(action: onClose) {
                        Image(systemName: "xmark")
                            .font(.system(size: 13, weight: .semibold))
                            .foregroundStyle(palette.fg2)
                    }
                    .accessibilityLabel("닫기")
                }
            }
        }
    }

    private func optionCard(
        title: String,
        subtitle: String,
        isSelected: Bool,
        palette: AgentFlowPalette,
        action: @escaping () -> Void
    ) -> some View {
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
        return Button(action: action) {
            HStack(spacing: AgentFlowSpace.u3) {
                VStack(alignment: .leading, spacing: 3) {
                    Text(title)
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.fg)
                        .lineLimit(1)
                    Text(subtitle)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                        .lineLimit(1)
                }
                Spacer(minLength: 0)
                if isSelected {
                    Image(systemName: "checkmark")
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundStyle(palette.action)
                }
            }
            .padding(.horizontal, AgentFlowSpace.u3)
            .padding(.vertical, 12)
            .frame(maxWidth: .infinity, minHeight: 54, alignment: .leading)
            .background(shape.fill(palette.s1))
            .overlay(
                shape.strokeBorder(isSelected ? palette.action : palette.line2, lineWidth: isSelected ? 1.5 : 1)
            )
            .contentShape(shape)
        }
        .buttonStyle(TactileCardButtonStyle())
    }
}
