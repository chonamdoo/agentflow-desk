import AgentFlowDesignSystem
import SwiftUI

struct ToolApprovalConfirmationFrameKey: PreferenceKey {
    static let defaultValue: [String: CGRect] = [:]

    static func reduce(value: inout [String: CGRect], nextValue: () -> [String: CGRect]) {
        value.merge(nextValue(), uniquingKeysWith: { _, latest in latest })
    }
}

struct ToolApprovalConfirmationPanel: View {
    static let safeAreaFrameId = "tool-approval-safe-area"
    static let approveId = "tool-approval-confirm"
    static let cancelId = "tool-approval-cancel"

    let palette: AgentFlowPalette
    let english: Bool
    let summary: String
    let input: String
    let canConfirm: Bool
    let onApprove: () -> Void
    let onCancel: () -> Void
    @AccessibilityFocusState private var focus: ConfirmationFocus?
    @State private var lastFocus = ConfirmationFocus.cancel

    enum ConfirmationFocus: Hashable {
        case approve
        case cancel
    }

    var body: some View {
        GeometryReader { geometry in
            let bottomPadding = max(0, AgentFlowSpace.u5 - geometry.safeAreaInsets.bottom)
            ZStack(alignment: .bottom) {
                Color.black.opacity(0.56)
                    .ignoresSafeArea()
                    .onTapGesture(perform: onCancel)
                    .accessibilityHidden(true)
                VStack(spacing: 0) {
                    ViewThatFits(in: .vertical) {
                        details
                        ScrollView { details }
                            .scrollBounceBehavior(.basedOnSize)
                    }
                    actions(landscape: geometry.size.width > geometry.size.height)
                        .padding(.horizontal, AgentFlowSpace.u5)
                        .padding(.top, AgentFlowSpace.u3)
                        .padding(.bottom, bottomPadding)
                        .fixedSize(horizontal: false, vertical: true)
                        .layoutPriority(1)
                }
                .frame(maxWidth: 480)
                .background(palette.s1)
                .clipShape(UnevenRoundedRectangle(topLeadingRadius: 26, topTrailingRadius: 26))
                .padding(.top, AgentFlowSpace.u3)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottom)
            .overlay(alignment: .bottom) {
                palette.s1.frame(maxWidth: 480).frame(height: geometry.safeAreaInsets.bottom).offset(y: geometry.safeAreaInsets.bottom)
                    .allowsHitTesting(false)
            }
            .transformPreference(ToolApprovalConfirmationFrameKey.self) { frames in
                frames[Self.safeAreaFrameId] = geometry.frame(in: .global)
            }
        }
        .tint(palette.ring)
        .accessibilityAddTraits(.isModal)
        .accessibilityAction(.escape, onCancel)
        .onChange(of: focus) {
            if let focus { lastFocus = focus }
        }
    }

    private func restoreFocus(_ target: ConfirmationFocus) {
        if lastFocus == target { focus = target }
    }

    private var details: some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            Text(english ? "Allow this tool request?" : "이 도구 요청을 승인할까요?")
                .font(AgentFlowFont.h2)
                .foregroundStyle(palette.fg)
                .accessibilityAddTraits(.isHeader)
            Text(verbatim: summary)
                .font(AgentFlowFont.ui)
                .foregroundStyle(palette.fg3)
            Text(verbatim: input)
                .font(AgentFlowFont.ui.monospaced())
                .foregroundStyle(palette.fg)
                .textSelection(.enabled)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, AgentFlowSpace.u5)
        .padding(.top, AgentFlowSpace.u5)
    }

    @ViewBuilder
    private func actions(landscape: Bool) -> some View {
        if landscape {
            ViewThatFits(in: .horizontal) {
                HStack(spacing: AgentFlowSpace.u3) { approveButton; cancelButton }
                VStack(spacing: AgentFlowSpace.u3) { approveButton; cancelButton }
            }
        } else {
            VStack(spacing: AgentFlowSpace.u3) { approveButton; cancelButton }
        }
    }

    private var approveButton: some View {
        Button(action: onApprove) {
            label(english ? "Allow once" : "이번 한 번 승인")
                .foregroundStyle(palette.actionInk)
                .background(palette.action)
        }
        .buttonStyle(.plain)
        .disabled(!canConfirm)
        .accessibilityFocused($focus, equals: .approve)
        .onAppear { restoreFocus(.approve) }
        .accessibilityIdentifier(Self.approveId)
        .background(frameReporter(Self.approveId))
    }

    private var cancelButton: some View {
        Button(action: onCancel) {
            label(english ? "Cancel" : "취소")
                .foregroundStyle(palette.fg)
                .background(palette.s1)
                .overlay(Rectangle().strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
        }
        .buttonStyle(.plain)
        .keyboardShortcut(.cancelAction)
        .accessibilityFocused($focus, equals: .cancel)
        .onAppear { restoreFocus(.cancel) }
        .accessibilityIdentifier(Self.cancelId)
        .background(frameReporter(Self.cancelId))
    }

    private func label(_ title: String) -> some View {
        Text(title)
            .font(AgentFlowFont.ui.weight(.semibold))
            .padding(.horizontal, AgentFlowSpace.u3)
            .padding(.vertical, AgentFlowSpace.u2_5)
            .frame(maxWidth: .infinity, minHeight: AgentFlowLayout.confirmationHeight)
    }

    private func frameReporter(_ id: String) -> some View {
        GeometryReader { proxy in
            Color.clear.preference(key: ToolApprovalConfirmationFrameKey.self, value: [id: proxy.frame(in: .global)])
        }
    }
}
