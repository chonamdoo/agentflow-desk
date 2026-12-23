import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct CompletionCheckList: View {
    let checks: [CompletionCheck]

    var body: some View {
        ForEach(checks) { check in
            let presentation = CompletionCheckPresentation(check)
            InlineNotice(
                tone: presentation.tone,
                icon: Self.icon(for: presentation.tone),
                title: presentation.title,
                detail: presentation.lines.isEmpty ? nil : presentation.lines.joined(separator: "\n")
            )
            .accessibilityElement(children: .combine)
            .accessibilityIdentifier("completion-check-\(check.id)")
        }
    }

    static func icon(for tone: StatusTone) -> String {
        switch tone {
        case .running: return "hourglass"
        case .done: return "checkmark.circle"
        case .failed: return "exclamationmark.triangle"
        default: return "info.circle"
        }
    }
}
