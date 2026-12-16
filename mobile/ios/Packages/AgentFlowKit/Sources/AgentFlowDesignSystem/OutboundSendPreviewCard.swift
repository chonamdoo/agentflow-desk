import AgentFlowDomain
import SwiftUI

/// Server-authored Authority block presenting an outbound send (`CH-6`) prior to owner confirmation.
public struct OutboundSendPreviewCard: View {
    @Environment(\.colorScheme) private var colorScheme
    private let preview: OutboundSendPreview

    public init(preview: OutboundSendPreview) {
        self.preview = preview
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
        let bodyShape = RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)

        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            HStack(spacing: AgentFlowSpace.u1_5) {
                Image(systemName: "paperplane")
                    .foregroundStyle(palette.fg2)
                    .font(.system(size: AgentFlowTypeSize.xxs, weight: .semibold))
                Text("외부 전송 미리보기 (내용 보고 승인하기)")
                    .font(AgentFlowFont.xxs.weight(.bold))
                    .foregroundStyle(palette.fg2)
                Spacer(minLength: 0)
            }

            VStack(spacing: AgentFlowSpace.u1) {
                factRow("전송 대상", value: preview.formattedRecipientsTarget, mono: true, palette: palette)
                factRow("계정", value: preview.accountLabel, mono: true, palette: palette)
                if let subject = preview.subject, !subject.isEmpty {
                    factRow("제목", value: subject, mono: false, palette: palette)
                }
                factRow("첨부", value: preview.formattedAttachmentsKo, mono: true, palette: palette)
            }

            Text(verbatim: preview.bodyPreview)
                .font(AgentFlowFont.ui)
                .foregroundStyle(palette.fg)
                .lineSpacing(4)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(AgentFlowSpace.u3)
                .background(bodyShape.fill(palette.sunk))
                .overlay(bodyShape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
                .accessibilityIdentifier("outbound-send-body-preview")
        }
        .padding(AgentFlowSpace.u3)
        .background(shape.fill(palette.s2))
        .overlay(TopHighlightOverlay(cornerRadius: AgentFlowRadius.lg, color: palette.hl))
        .overlay(shape.strokeBorder(palette.fg.opacity(0.20), lineWidth: AgentFlowBorder.hairline))
        .accessibilityIdentifier("outbound-send-preview-card")
    }

    private func factRow(_ label: String, value: String, mono: Bool, palette: AgentFlowPalette) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: AgentFlowSpace.u3) {
            Text(label)
                .font(AgentFlowFont.xxs.weight(.semibold))
                .foregroundStyle(palette.fg3)
                .frame(minWidth: 72, alignment: .leading)
            Text(value)
                .font(mono ? AgentFlowFont.monoSmall : AgentFlowFont.ui)
                .foregroundStyle(palette.fg)
                .multilineTextAlignment(.leading)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}
