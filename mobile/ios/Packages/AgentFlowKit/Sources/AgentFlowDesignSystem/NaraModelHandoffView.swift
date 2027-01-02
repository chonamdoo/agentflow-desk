import AgentFlowDomain
import SwiftUI

public struct NaraModelHandoffView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let chain: ModelHandoffChain
    private let onCancel: (() -> Void)?
    private let onRetry: (() -> Void)?

    public init(
        chain: ModelHandoffChain,
        onCancel: (() -> Void)? = nil,
        onRetry: (() -> Void)? = nil
    ) {
        self.chain = chain
        self.onCancel = onCancel
        self.onRetry = onRetry
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        if let failedTarget = chain.failedTarget, !failedTarget.isEmpty {
            let failureHeadline = failedTarget == ModelHandoffChain.noAvailableTargetLabel
                ? "\(failedTarget) · 대화를 전달하지 못했어요."
                : "\(failedTarget)에 대화를 전달하지 못했어요."
            VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                HStack(spacing: AgentFlowSpace.u1_5) {
                    Image(systemName: "exclamationmark.triangle")
                        .font(.system(size: AgentFlowComponentSize.iconSm, weight: .semibold))
                        .foregroundStyle(palette.failed)
                        .accessibilityHidden(true)
                    Text(failureHeadline)
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.fg)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Text(chain.detailText ?? "이전 대화와 작성 중인 글은 그대로 남아 있어요.")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
                if onCancel != nil || onRetry != nil {
                    HStack(spacing: AgentFlowSpace.u3) {
                        if let onCancel {
                            Button("변경 취소", action: onCancel)
                                .buttonStyle(.plain)
                                .font(AgentFlowFont.xxs.weight(.semibold))
                                .foregroundStyle(palette.fg2)
                                .frame(minHeight: AgentFlowComponentSize.controlSm)
                                .accessibilityIdentifier("model-handoff-cancel")
                        }
                        if let onRetry {
                            Button("다시 시도", action: onRetry)
                                .buttonStyle(.plain)
                                .font(AgentFlowFont.xxs.weight(.semibold))
                                .foregroundStyle(palette.running)
                                .frame(minHeight: AgentFlowComponentSize.controlSm)
                                .accessibilityIdentifier("model-handoff-retry")
                        }
                    }
                }
            }
            .padding(AgentFlowSpace.u3)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(
                RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
                    .fill(palette.s1)
            )
            .overlay(
                RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
                    .strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline)
            )
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("model-handoff-failure")
        } else {
            let steps = chain.steps
            let destinationIndex = steps.count > 1 ? steps.count - 1 : -1
            AgentFlowWrapLayout(spacing: AgentFlowSpace.u1_5) {
                HStack(spacing: AgentFlowSpace.u1) {
                    Image(systemName: "arrow.left.arrow.right")
                        .font(.system(size: AgentFlowTypeSize.xxs, weight: .semibold))
                        .foregroundStyle(palette.fg3)
                        .accessibilityHidden(true)
                    Text("컨텍스트 인계")
                        .font(AgentFlowFont.xxs.weight(.medium))
                        .foregroundStyle(palette.fg3)
                }
                ForEach(Array(steps.enumerated()), id: \.element.id) { index, step in
                    HStack(spacing: AgentFlowSpace.u1) {
                        if index == destinationIndex {
                            Text("→")
                                .font(AgentFlowFont.xxs.weight(.medium))
                                .foregroundStyle(palette.fg3)
                        }
                        handoffStepPill(
                            step: step,
                            appendComma: index < destinationIndex - 1,
                            isDestination: index == destinationIndex,
                            palette: palette
                        )
                    }
                }
            }
            .frame(maxWidth: .infinity, minHeight: AgentFlowSpace.u7, alignment: .leading)
            .padding(.vertical, AgentFlowSpace.u1)
            .accessibilityElement(children: .combine)
            .accessibilityLabel(accessibilitySummary)
            .accessibilityIdentifier("session-failover-line")
        }
    }

    @ViewBuilder
    private func handoffStepPill(
        step: ModelHandoffStep,
        appendComma: Bool,
        isDestination: Bool,
        palette: AgentFlowPalette
    ) -> some View {
        HStack(spacing: AgentFlowSpace.u1) {
            if let provider = step.provider, !provider.isEmpty {
                HStack(spacing: AgentFlowSpace.u0_5) {
                    ProviderBrandBadge(
                        providerId: provider,
                        displayName: step.label,
                        size: 16,
                        showTile: false
                    )
                    if let badge = step.accountBadge, !badge.isEmpty {
                        Text(verbatim: badge)
                            .font(.system(size: AgentFlowLegacyTypeSize.v10, weight: .semibold))
                            .foregroundStyle(palette.fg2)
                            .padding(.horizontal, AgentFlowSpace.u1)
                            .padding(.vertical, AgentFlowSpace.u0_5)
                            .background(
                                Capsule(style: .continuous)
                                    .fill(palette.s2)
                            )
                    }
                }
            }
            Text(verbatim: appendComma ? "\(step.label)," : step.label)
                .font(AgentFlowFont.xxs.weight(isDestination ? .semibold : .regular))
                .foregroundStyle(isDestination ? palette.fg2 : palette.fg3)
                .lineLimit(1)
        }
    }

    private var accessibilitySummary: String {
        if chain.steps.count > 1 {
            let head = chain.steps.dropLast().map(\.label).joined(separator: ", ")
            let tail = chain.steps.last?.label ?? ""
            return "컨텍스트 인계 \(head)에서 \(tail)로 전환"
        }
        return chain.detailText ?? "컨텍스트 인계"
    }
}
