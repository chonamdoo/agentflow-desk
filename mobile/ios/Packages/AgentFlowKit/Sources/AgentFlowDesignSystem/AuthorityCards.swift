import AgentFlowDomain
import SwiftUI

public struct AuthoritySummaryCard: View {
    @Environment(\.colorScheme) private var colorScheme
    private let summary: AuthoritySummary
    @State private var diagnosticsExpanded = false

    public init(summary: AuthoritySummary) {
        self.summary = summary
    }

    private var diagnosticRows: [AuthorityFact] {
        var rows = summary.diagnosticFacts
        if !summary.runId.isEmpty, !rows.contains(where: { $0.label == "작업 ID" || $0.label == "runId" }) {
            rows.append(AuthorityFact(id: "diag-runId", label: "작업 ID", value: summary.runId))
        }
        if !summary.sha256.isEmpty {
            rows.append(AuthorityFact(id: "diag-sha256", label: "SHA-256", value: String(summary.sha256.prefix(16))))
        }
        if let gitSha = summary.gitSha, !gitSha.isEmpty {
            rows.append(AuthorityFact(id: "diag-gitSha", label: "커밋 SHA", value: String(gitSha.prefix(12))))
        }
        return rows
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
        let diagnostics = diagnosticRows
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            HStack(spacing: AgentFlowSpace.u1_5) {
                Image(systemName: "checkmark.shield")
                    .foregroundStyle(palette.fg2)
                    .font(.system(size: AgentFlowTypeSize.xxs, weight: .semibold))
                Text(summary.title.isEmpty ? "Nara 검증 요약" : summary.title)
                    .font(AgentFlowFont.xxxs.weight(.bold))
                    .tracking(0.6)
                    .foregroundStyle(palette.fg2)
                Spacer(minLength: 0)
            }

            VStack(spacing: AgentFlowSpace.u1) {
                ForEach(summary.facts) { fact in
                    HStack(alignment: .firstTextBaseline, spacing: AgentFlowSpace.u3) {
                        Text(fact.label)
                            .font(AgentFlowFont.xxs.weight(.semibold))
                            .foregroundStyle(palette.fg3)
                            .frame(minWidth: 78, alignment: .leading)
                        Text(fact.value)
                            .font(AgentFlowFont.ui)
                            .foregroundStyle(palette.fg)
                            .multilineTextAlignment(.leading)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
            }

            if !diagnostics.isEmpty || summary.exitCode != nil {
                Divider().overlay(palette.line)
                DisclosureGroup(isExpanded: $diagnosticsExpanded) {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                        ForEach(diagnostics) { fact in
                            HStack(alignment: .firstTextBaseline, spacing: AgentFlowSpace.u3) {
                                Text(fact.label)
                                    .font(AgentFlowFont.xxs)
                                    .foregroundStyle(palette.fg3)
                                    .frame(minWidth: 78, alignment: .leading)
                                Text(fact.value)
                                    .font(AgentFlowFont.monoSmall)
                                    .foregroundStyle(palette.fg2)
                                    .multilineTextAlignment(.leading)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                                    .textSelection(.enabled)
                            }
                        }
                        if let exitCode = summary.exitCode {
                            ExitCodeBadge(exitCode: exitCode)
                                .padding(.top, AgentFlowSpace.u0_5)
                        }
                    }
                    .padding(.top, AgentFlowSpace.u1)
                } label: {
                    Text(UserFacingCopy.diagnosticsSectionTitle)
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg3)
                }
                .tint(palette.fg3)
            }
        }
        .padding(AgentFlowSpace.u3)
        .background(shape.fill(palette.s2))
        .overlay(TopHighlightOverlay(cornerRadius: AgentFlowRadius.lg, color: palette.hl))
        .overlay(shape.strokeBorder(palette.fg.opacity(0.20), lineWidth: AgentFlowBorder.hairline))
    }
}

public struct BotProseCard: View {
    @Environment(\.colorScheme) private var colorScheme
    private let agentName: String
    private let text: String
    private let fallbackNotice: String?
    private let toolEvents: [BotToolActivity]
    private let showsCopyButton: Bool
    private let onQuoteSelection: ((String) -> Void)?
    private let onSelectionChanged: ((String?) -> Void)?

    public init(
        agentName: String,
        text: String,
        fallbackNotice: String? = nil,
        toolEvents: [BotToolActivity] = [],
        showsCopyButton: Bool = true,
        onQuoteSelection: ((String) -> Void)? = nil,
        onSelectionChanged: ((String?) -> Void)? = nil
    ) {
        self.agentName = agentName
        self.text = text
        self.fallbackNotice = fallbackNotice
        self.toolEvents = toolEvents
        self.showsCopyButton = showsCopyButton
        self.onQuoteSelection = onQuoteSelection
        self.onSelectionChanged = onSelectionChanged
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
        VStack(alignment: .leading, spacing: AgentFlowLegacySpace.v7) {
            HStack(spacing: AgentFlowSpace.u2) {
                Text("봇이 쓴 글 (참고용, 판단 근거 아님) · \(agentName)")
                    .font(AgentFlowFont.xxxs.weight(.bold))
                    .tracking(0.6)
                    .foregroundStyle(palette.fg4)
                    .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 0)
                if showsCopyButton, !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                    CopyTextButton(text: text)
                }
            }

            if let fallbackNotice {
                Text(fallbackNotice)
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.refusal)
            }

            if onQuoteSelection != nil || onSelectionChanged != nil {
                NaraSelectableAnswerText(
                    text,
                    font: AgentFlowFont.monoSmall,
                    color: palette.fg3,
                    lineSpacing: 4,
                    onQuoteSelection: onQuoteSelection,
                    onSelectionChanged: onSelectionChanged
                )
            } else {
                bodyMarkdown(palette: palette)
                    .textSelection(.enabled)
            }

            if !toolEvents.isEmpty {
                BotToolActivityStrip(activities: toolEvents)
                    .padding(.top, AgentFlowSpace.u0_5)
            }
        }
        .padding(AgentFlowSpace.u3)
        .background(shape.fill(palette.fg.opacity(0.04)))
        .overlay(
            shape.strokeBorder(
                palette.fg.opacity(0.22),
                style: StrokeStyle(lineWidth: 1, dash: [5, 4])
            )
        )
    }

    func bodyMarkdown(palette: AgentFlowPalette) -> MarkdownText {
        MarkdownText(text, font: AgentFlowFont.monoSmall, color: palette.fg3, lineSpacing: 4)
    }
}

public struct CopyTextButton: View {
    @Environment(\.colorScheme) private var colorScheme
    @State private var copied = false
    private let text: String

    public init(text: String) {
        self.text = text
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
        Button {
            copyToPasteboard(text)
            copied = true
            Task { @MainActor in
                try? await Task.sleep(for: .milliseconds(1800))
                copied = false
            }
        } label: {
            Text(copied ? "복사됨" : "복사")
                .font(AgentFlowFont.xxxs.weight(.semibold))
                .foregroundStyle(copied ? palette.done : palette.fg2)
                .padding(.horizontal, AgentFlowSpace.u2)
                .padding(.vertical, AgentFlowSpace.u1)
                .background(shape.fill(palette.s2))
                .overlay(
                    shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline)
                )
                .frame(minWidth: AgentFlowLayout.controlMinHeight, minHeight: AgentFlowLayout.controlMinHeight)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(copied ? "복사됨" : "복사")
    }

    private func copyToPasteboard(_ value: String) {
        #if canImport(UIKit)
        UIPasteboard.general.string = value
        #elseif canImport(AppKit)
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(value, forType: .string)
        #endif
    }
}
