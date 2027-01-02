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

    var body: some View {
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
        GeometryReader { geometry in
            let bottomPadding = max(AgentFlowSpace.u3, geometry.safeAreaInsets.bottom)
            ZStack(alignment: .bottom) {
                palette.scrim
                    .ignoresSafeArea()
                    .onTapGesture(perform: onCancel)
                    .accessibilityHidden(true)
                NaraConfirmDangerView(
                    model: dangerModel,
                    onConfirm: onApprove,
                    onCancel: onCancel
                )
                .frame(maxWidth: 480, maxHeight: geometry.size.height * 0.88)
                .padding(.horizontal, AgentFlowSpace.u3)
                .padding(.bottom, bottomPadding)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottom)
            .transformPreference(ToolApprovalConfirmationFrameKey.self) { frames in
                frames[Self.safeAreaFrameId] = geometry.frame(in: .global)
            }
        }
        .tint(palette.ring)
        .accessibilityAddTraits(.isModal)
        .accessibilityAction(.escape, onCancel)
    }
}
