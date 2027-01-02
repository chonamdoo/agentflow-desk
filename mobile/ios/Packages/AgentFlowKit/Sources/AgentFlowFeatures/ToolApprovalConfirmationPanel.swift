import AgentFlowDesignSystem
import AgentFlowDomain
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
    var securityWarning: String? = nil
    let onApprove: () -> Void
    let onCancel: () -> Void
    @AccessibilityFocusState private var focus: ConfirmationFocus?
    @State private var initialFocusApplied = false

    enum ConfirmationFocus: Hashable {
        case approve
        case cancel
    }

    var body: some View {
        GeometryReader { geometry in
            let bottomPadding = max(0, AgentFlowSpace.u5 - geometry.safeAreaInsets.bottom)
            ZStack(alignment: .bottom) {
                palette.scrim
                    .ignoresSafeArea()
                    .onTapGesture(perform: onCancel)
                    .accessibilityHidden(true)
                ConfirmationCardLayout {
                    ScrollView { details }
                        .scrollBounceBehavior(.basedOnSize)
                    actions(landscape: geometry.size.width > geometry.size.height)
                        .padding(.horizontal, AgentFlowSpace.u5)
                        .padding(.top, AgentFlowSpace.u3)
                        .padding(.bottom, bottomPadding)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .frame(maxWidth: 480, maxHeight: geometry.size.height * 0.92)
                .background(palette.sheetBg)
                .clipShape(UnevenRoundedRectangle(topLeadingRadius: AgentFlowRadius.xl2, topTrailingRadius: AgentFlowRadius.xl2))
                .padding(.top, AgentFlowSpace.u3)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottom)
            .overlay(alignment: .bottom) {
                palette.sheetBg.frame(maxWidth: 480).frame(height: geometry.safeAreaInsets.bottom).offset(y: geometry.safeAreaInsets.bottom)
                    .allowsHitTesting(false)
            }
            .transformPreference(ToolApprovalConfirmationFrameKey.self) { frames in
                frames[Self.safeAreaFrameId] = geometry.frame(in: .global)
            }
        }
        .tint(palette.ring)
        .accessibilityAddTraits(.isModal)
        .accessibilityAction(.escape, onCancel)
    }

    private func applyInitialFocus() {
        guard !initialFocusApplied else { return }
        initialFocusApplied = true
        focus = .cancel
    }

    private var details: some View {
        let scannedInput = NaraInvisibleCharacterScanner.scan(input)
        let dangerModel = NaraConfirmDangerModel(
            id: "tool-approval",
            title: english ? "Allow this tool request?" : "이 도구 요청을 승인할까요?",
            summary: summary,
            facts: [
                NaraConfirmDangerFact(
                    id: "command",
                    label: english ? "Command / Input" : "실행 내용",
                    value: scannedInput.hasHiddenCharacters ? scannedInput.annotatedText : input,
                    isMonospaced: true
                )
            ],
            warningSummary: securityWarning ?? (scannedInput.hasHiddenCharacters ? "숨은 제어·방향 문자 \(scannedInput.count)개가 포함돼 있어요." : nil),
            confirmLabel: english ? "Allow once" : "이번 한 번 승인",
            cancelLabel: english ? "Cancel" : "취소",
            canConfirm: canConfirm,
            confirmIdentifier: Self.approveId,
            cancelIdentifier: Self.cancelId
        )
        return VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            Text(verbatim: dangerModel.title)
                .font(AgentFlowFont.h2)
                .foregroundStyle(palette.fg)
                .accessibilityAddTraits(.isHeader)
            if let summaryText = dangerModel.summary {
                Text(verbatim: summaryText)
                    .font(AgentFlowFont.ui)
                    .foregroundStyle(palette.fg3)
            }
            if let warningSummary = dangerModel.warningSummary {
                NaraNote(message: warningSummary, tone: .warning)
            }
            ForEach(dangerModel.facts) { fact in
                Text(verbatim: fact.value)
                    .font(fact.isMonospaced ? AgentFlowFont.ui.monospaced() : AgentFlowFont.ui)
                    .foregroundStyle(palette.fg)
                    .textSelection(.enabled)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, AgentFlowSpace.u5)
        .padding(.top, AgentFlowSpace.u5)
    }

    private func actions(landscape: Bool) -> some View {
        ConfirmationActionsLayout(landscape: landscape, spacing: AgentFlowSpace.u3) {
            approveButton
            cancelButton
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
        .accessibilityIdentifier(Self.approveId)
        .background(frameReporter(Self.approveId))
    }

    private var cancelButton: some View {
        Button(action: onCancel) {
            label(english ? "Cancel" : "취소")
                .foregroundStyle(palette.fg)
                .background(palette.sheetBg)
                .overlay(Rectangle().strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
        }
        .buttonStyle(.plain)
        .keyboardShortcut(.cancelAction)
        .accessibilityFocused($focus, equals: .cancel)
        .onAppear(perform: applyInitialFocus)
        .accessibilityIdentifier(Self.cancelId)
        .background(frameReporter(Self.cancelId))
    }

    private func label(_ title: String) -> some View {
        Text(title)
            .font(AgentFlowFont.ui.weight(.semibold))
            .padding(.horizontal, AgentFlowSpace.u3)
            .padding(.vertical, AgentFlowSpace.u2_5)
            .frame(maxWidth: .infinity, minHeight: AgentFlowLayout.confirmationHeight, maxHeight: .infinity)
    }

    private func frameReporter(_ id: String) -> some View {
        GeometryReader { proxy in
            Color.clear.preference(key: ToolApprovalConfirmationFrameKey.self, value: [id: proxy.frame(in: .global)])
        }
    }
}

struct ConfirmationCardLayout: Layout {
    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let heights = split(proposal: proposal, subviews: subviews)
        let idealWidth = subviews.map { $0.sizeThatFits(ProposedViewSize(width: proposal.width, height: nil)).width }.max() ?? 0
        return CGSize(width: proposal.width ?? idealWidth, height: heights.details + heights.actions)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        guard subviews.count == 2 else { return }
        let heights = split(proposal: ProposedViewSize(width: bounds.width, height: bounds.height), subviews: subviews)
        subviews[0].place(at: CGPoint(x: bounds.minX, y: bounds.minY), anchor: .topLeading, proposal: ProposedViewSize(width: bounds.width, height: heights.details))
        subviews[1].place(at: CGPoint(x: bounds.minX, y: bounds.maxY), anchor: .bottomLeading, proposal: ProposedViewSize(width: bounds.width, height: heights.actions))
    }

    private func split(proposal: ProposedViewSize, subviews: Subviews) -> (details: CGFloat, actions: CGFloat) {
        guard subviews.count == 2 else { return (0, 0) }
        let actions = subviews[1].sizeThatFits(ProposedViewSize(width: proposal.width, height: nil)).height
        let content = subviews[0].sizeThatFits(ProposedViewSize(width: proposal.width, height: nil)).height
        let available = (proposal.height ?? .infinity) - actions
        return (max(0, min(content, available)), actions)
    }
}

struct ConfirmationActionsLayout: Layout {
    let landscape: Bool
    let spacing: CGFloat

    private struct Arrangement {
        let horizontal: Bool
        let itemWidth: CGFloat
        let itemHeight: CGFloat
        let size: CGSize
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        arrange(width: proposal.width, subviews: subviews).size
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let arrangement = arrange(width: bounds.width, subviews: subviews)
        for (index, subview) in subviews.enumerated() {
            let step = CGFloat(index)
            let origin = arrangement.horizontal
                ? CGPoint(x: bounds.minX + step * (arrangement.itemWidth + spacing), y: bounds.minY)
                : CGPoint(x: bounds.minX, y: bounds.minY + step * (arrangement.itemHeight + spacing))
            subview.place(at: origin, anchor: .topLeading, proposal: ProposedViewSize(width: arrangement.itemWidth, height: arrangement.itemHeight))
        }
    }

    private func arrange(width: CGFloat?, subviews: Subviews) -> Arrangement {
        let count = CGFloat(subviews.count)
        guard count > 0 else { return Arrangement(horizontal: false, itemWidth: 0, itemHeight: 0, size: .zero) }
        let gaps = spacing * (count - 1)
        let idealWidth = subviews.map { $0.sizeThatFits(.unspecified).width }.max() ?? 0
        let total = width ?? idealWidth * count + gaps
        let columnWidth = max(0, (total - gaps) / count)
        let horizontal = landscape && idealWidth <= columnWidth
        let itemWidth = horizontal ? columnWidth : total
        let itemHeight = subviews.map { $0.sizeThatFits(ProposedViewSize(width: itemWidth, height: nil)).height }.max() ?? 0
        let height = horizontal ? itemHeight : itemHeight * count + gaps
        return Arrangement(horizontal: horizontal, itemWidth: itemWidth, itemHeight: itemHeight, size: CGSize(width: total, height: height))
    }
}
