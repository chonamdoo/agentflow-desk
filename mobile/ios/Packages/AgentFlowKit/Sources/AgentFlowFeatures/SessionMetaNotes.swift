import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

protocol TurnTimingRendering {}

extension TurnTimingRendering {
    func turnTimingLine(json: String?, now: Date) -> String? { nil }
}

struct SessionSupplementRenderer: TurnTimingRendering {}

struct SessionMetaNotes: View {
    @Environment(\.colorScheme) private var colorScheme

    let autonomy: SessionAutonomy?
    let subagentNote: String?
    let supplements: SessionDetailSupplements?
    let isArchived: Bool
    let isTurnInFlight: Bool

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        if autonomy?.line != nil || subagentNote != nil || supplements != nil {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                if let autonomyLine = autonomy?.line {
                    line(autonomyLine, id: "session-autonomy", palette: palette)
                }
                if let subagentNote {
                    line(subagentNote, id: "session-subagent-stream-unsupported", palette: palette)
                }
                if isTurnInFlight, let json = supplements?.turnTimingJson {
                    TimelineView(.periodic(from: .now, by: 30)) { context in
                        if let text = SessionSupplementRenderer().turnTimingLine(json: json, now: context.date) {
                            line(text, id: "session-turn-timing", palette: palette)
                        }
                    }
                }
                if !isTurnInFlight, let limit = supplements?.limitResume {
                    TimelineView(.periodic(from: .now, by: 60)) { context in
                        NaraNote(
                            message: limit.title,
                            reason: limit.detail(now: context.date, isArchived: isArchived),
                            tone: .neutral
                        )
                        .accessibilityIdentifier("session-limit-resume")
                    }
                }
            }
        }
    }

    private func line(_ text: String, id: String, palette: AgentFlowPalette) -> some View {
        Text(text)
            .font(AgentFlowFont.xxs)
            .foregroundStyle(palette.fg3)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
            .accessibilityIdentifier(id)
    }
}
