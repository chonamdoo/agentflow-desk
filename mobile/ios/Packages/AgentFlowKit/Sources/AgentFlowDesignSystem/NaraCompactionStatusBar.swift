import SwiftUI

public enum NaraCompactionPhase: Equatable, Sendable {
    case idle
    case busy
    case done
    case failed(message: String?)
    case interrupted(message: String?)
}

public struct NaraCompactionStatusBar: View {
    public static let identifier = "compaction-status-bar"
    public static let explainToggleIdentifier = "compaction-status-explain-toggle"
    public static let explainTextIdentifier = "compaction-status-explain"
    public static let retryIdentifier = "compaction-status-retry"
    public static let errorTextIdentifier = "compaction-status-error"

    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var isExpanded = false

    private let phase: NaraCompactionPhase
    private let canRetry: Bool
    private let retryBlockedReason: String?
    private let onRetry: (() -> Void)?

    public init(
        phase: NaraCompactionPhase,
        canRetry: Bool = false,
        retryBlockedReason: String? = nil,
        onRetry: (() -> Void)? = nil
    ) {
        self.phase = phase
        self.canRetry = canRetry
        self.retryBlockedReason = retryBlockedReason
        self.onRetry = onRetry
    }

    public var body: some View {
        if phase != .idle {
            let palette = AgentFlowPalette.resolved(for: colorScheme)
            let showRetry = isRetryPhase
            let retryDisabled = !canRetry || onRetry == nil
            VStack(spacing: AgentFlowSpace.u1) {
                HStack(spacing: AgentFlowSpace.u2) {
                    statusIcon(palette: palette)
                    Text(statusLabel)
                        .font(AgentFlowFont.ui)
                        .fontWeight(.medium)
                        .foregroundStyle(palette.fg2)
                        .lineLimit(2)
                        .multilineTextAlignment(.center)
                    if showRetry {
                        Button("다시 시도") {
                            guard !retryDisabled else { return }
                            onRetry?()
                        }
                        .font(AgentFlowFont.xxs)
                        .fontWeight(.medium)
                        .foregroundStyle(retryDisabled ? palette.fg3 : palette.fg)
                        .padding(.horizontal, AgentFlowSpace.u2_5)
                        .frame(minHeight: AgentFlowLayout.controlMinHeight)
                        .background(Capsule().fill(palette.hov))
                        .opacity(retryDisabled ? 0.45 : 1)
                        .disabled(retryDisabled)
                        .accessibilityIdentifier(Self.retryIdentifier)
                    } else {
                        Button {
                            withAnimation(reduceMotion ? nil : .easeOut(duration: AgentFlowDuration.d2)) {
                                isExpanded.toggle()
                            }
                        } label: {
                            Image(systemName: isExpanded ? "chevron.up" : "chevron.down")
                                .font(.system(size: AgentFlowComponentSize.iconSm, weight: .semibold))
                                .foregroundStyle(palette.fg3)
                                .frame(
                                    minWidth: AgentFlowLayout.controlMinHeight,
                                    minHeight: AgentFlowLayout.controlMinHeight
                                )
                                .contentShape(Capsule())
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel("압축 설명")
                        .accessibilityValue(isExpanded ? "펼쳐짐" : "접힘")
                        .accessibilityIdentifier(Self.explainToggleIdentifier)
                    }
                }
                .accessibilityElement(children: .contain)
                if showRetry, let detail = retryDetailText(disabled: retryDisabled) {
                    Text(detail)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                        .multilineTextAlignment(.center)
                        .padding(.horizontal, AgentFlowSpace.u2)
                        .accessibilityIdentifier(Self.errorTextIdentifier)
                } else if !showRetry, isExpanded {
                    Text("이전 대화를 요약해 다음 답변부터 사용해요. 대화 기록과 작성 중인 글은 그대로 남아요.")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                        .multilineTextAlignment(.center)
                        .padding(.horizontal, AgentFlowSpace.u2)
                        .accessibilityIdentifier(Self.explainTextIdentifier)
                }
            }
            .frame(maxWidth: 480)
            .frame(maxWidth: .infinity)
            .padding(.horizontal, AgentFlowSpace.u3)
            .padding(.bottom, AgentFlowSpace.u1)
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier(Self.identifier)
        }
    }

    private var isRetryPhase: Bool {
        switch phase {
        case .failed, .interrupted: return true
        case .idle, .busy, .done: return false
        }
    }

    private var statusLabel: String {
        switch phase {
        case .idle: return ""
        case .busy: return "대화 압축 요청 중"
        case .done: return "압축 준비됨 · 다음 답변부터 적용"
        case .failed: return "대화를 압축하지 못했어요"
        case .interrupted: return "대화 압축이 중단됐어요"
        }
    }

    private func retryDetailText(disabled: Bool) -> String? {
        switch phase {
        case .failed(let message):
            let trimmed = message?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            if !trimmed.isEmpty { return trimmed }
            return disabled ? retryBlockedReason : nil
        case .interrupted(let message):
            let trimmed = message?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            if !trimmed.isEmpty { return trimmed }
            return disabled ? retryBlockedReason : nil
        case .idle, .busy, .done:
            return nil
        }
    }

    @ViewBuilder
    private func statusIcon(palette: AgentFlowPalette) -> some View {
        switch phase {
        case .idle:
            EmptyView()
        case .busy:
            if reduceMotion {
                Image(systemName: "arrow.triangle.2.circlepath")
                    .font(.system(size: AgentFlowComponentSize.iconSm, weight: .semibold))
                    .foregroundStyle(palette.fg2)
                    .accessibilityHidden(true)
            } else {
                ProgressView()
                    .controlSize(.small)
                    .accessibilityHidden(true)
            }
        case .done:
            Image(systemName: "checkmark.circle")
                .font(.system(size: AgentFlowComponentSize.iconSm, weight: .semibold))
                .foregroundStyle(palette.done)
                .accessibilityHidden(true)
        case .failed:
            Image(systemName: "exclamationmark.circle")
                .font(.system(size: AgentFlowComponentSize.iconSm, weight: .semibold))
                .foregroundStyle(palette.failed)
                .accessibilityHidden(true)
        case .interrupted:
            Image(systemName: "nosign")
                .font(.system(size: AgentFlowComponentSize.iconSm, weight: .semibold))
                .foregroundStyle(palette.fg3)
                .accessibilityHidden(true)
        }
    }
}
