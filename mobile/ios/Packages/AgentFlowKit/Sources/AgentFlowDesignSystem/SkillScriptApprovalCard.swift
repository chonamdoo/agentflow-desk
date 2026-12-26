import AgentFlowDomain
import SwiftUI

public struct SkillScriptApprovalCard: View {
    @Environment(\.colorScheme) private var colorScheme
    private let script: SkillScriptApproval
    private let runId: String
    private let policyEpoch: Int
    private let approvalId: String
    @State private var diagnosticsExpanded = false

    public init(
        script: SkillScriptApproval,
        runId: String,
        policyEpoch: Int,
        approvalId: String
    ) {
        self.script = script
        self.runId = runId
        self.policyEpoch = policyEpoch
        self.approvalId = approvalId
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
        let listShape = RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
        let displayName = script.skillName.isEmpty ? script.skillId : script.skillName

        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            HStack(spacing: AgentFlowSpace.u1_5) {
                Image(systemName: "doc.text")
                    .foregroundStyle(palette.fg2)
                    .font(.system(size: AgentFlowTypeSize.xxs, weight: .semibold))
                Text(displayName)
                    .font(AgentFlowFont.xxs.weight(.bold))
                    .foregroundStyle(palette.fg2)
                    .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 0)
            }

            if !script.files.isEmpty {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                    ForEach(Array(script.files.enumerated()), id: \.offset) { index, file in
                        if index > 0 {
                            Divider().overlay(palette.line)
                        }
                        fileRow(file, palette: palette)
                    }
                }
                .padding(AgentFlowSpace.u3)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(listShape.fill(palette.sunk))
                .overlay(listShape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
            }

            Text("내용이 바뀌면 다시 물어봐요")
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg2)
                .fixedSize(horizontal: false, vertical: true)

            Divider().overlay(palette.line)
            DisclosureGroup(isExpanded: $diagnosticsExpanded) {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                    diagnosticRow("스킬 ID", value: script.skillId, palette: palette)
                    if !script.treeSha256.isEmpty {
                        diagnosticRow("트리 해시", value: String(script.treeSha256.prefix(16)), palette: palette)
                    }
                    diagnosticRow("작업 ID", value: runId, palette: palette)
                    diagnosticRow("정책 세대", value: "\(policyEpoch)", palette: palette)
                    diagnosticRow("요청 ID", value: approvalId, palette: palette)
                }
                .padding(.top, AgentFlowSpace.u1)
            } label: {
                Text(UserFacingCopy.diagnosticsSectionTitle)
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .foregroundStyle(palette.fg3)
            }
            .tint(palette.fg3)
        }
        .padding(AgentFlowSpace.u3)
        .background(shape.fill(palette.s2))
        .overlay(TopHighlightOverlay(cornerRadius: AgentFlowRadius.lg, color: palette.hl))
        .overlay(shape.strokeBorder(palette.fg.opacity(0.20), lineWidth: AgentFlowBorder.hairline))
        .accessibilityIdentifier("skill-script-approval-card")
    }

    private func fileRow(_ file: SkillScriptFile, palette: AgentFlowPalette) -> some View {
        ViewThatFits(in: .horizontal) {
            HStack(alignment: .firstTextBaseline, spacing: AgentFlowSpace.u2) {
                Text(verbatim: file.relPath)
                    .font(AgentFlowFont.monoSmall)
                    .foregroundStyle(palette.fg)
                    .fixedSize(horizontal: false, vertical: true)
                    .textSelection(.enabled)
                Spacer(minLength: AgentFlowSpace.u2)
                Text(file.formattedBytes)
                    .font(AgentFlowFont.monoSmall)
                    .monospacedDigit()
                    .foregroundStyle(palette.fg3)
                    .fixedSize()
            }
            VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                Text(verbatim: file.relPath)
                    .font(AgentFlowFont.monoSmall)
                    .foregroundStyle(palette.fg)
                    .fixedSize(horizontal: false, vertical: true)
                    .textSelection(.enabled)
                Text(file.formattedBytes)
                    .font(AgentFlowFont.monoSmall)
                    .monospacedDigit()
                    .foregroundStyle(palette.fg3)
            }
        }
    }

    private func diagnosticRow(_ label: String, value: String, palette: AgentFlowPalette) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: AgentFlowSpace.u3) {
            Text(label)
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg3)
            Text(verbatim: value)
                .font(AgentFlowFont.monoSmall)
                .foregroundStyle(palette.fg2)
                .frame(maxWidth: .infinity, alignment: .leading)
                .textSelection(.enabled)
        }
    }
}
