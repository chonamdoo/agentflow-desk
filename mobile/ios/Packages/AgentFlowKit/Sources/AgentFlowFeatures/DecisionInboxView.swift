import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

public struct DecisionInboxView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let store: MviStore<InboxState, InboxIntent, InboxEffect>

    public init(store: MviStore<InboxState, InboxIntent, InboxEffect>) {
        self.store = store
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u4) {
                if let refusal = store.state.refusalBanner {
                    RefusalNoticeBanner(
                        title: "Desk Refused Action",
                        detail: refusal,
                        onDismiss: { store.send(.dismissNotice) }
                    )
                }

                if let error = store.state.errorMessage {
                    RefusalNoticeBanner(
                        title: "Unable to Reach Desk",
                        detail: error,
                        onDismiss: { store.send(.dismissNotice) }
                    )
                }

                if store.state.approvals.isEmpty && !store.state.isLoading {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                        Text("All Clear")
                            .font(AgentFlowFont.h2)
                            .foregroundStyle(palette.fg)
                        Text("No NEEDS_YOU approvals are waiting. Voice approvals remain disabled across all channels.")
                            .font(AgentFlowFont.body)
                            .foregroundStyle(palette.fg2)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(AgentFlowSpace.u4)
                    .agentFlowCard()
                } else {
                    ForEach(store.state.approvals) { approval in
                        approvalCard(approval, palette: palette)
                    }
                }
            }
            .padding(AgentFlowSpace.u4)
        }
        .background(palette.bg.ignoresSafeArea())
        .navigationTitle("Needs You")
        .refreshable {
            store.send(.load)
        }
    }

    private func approvalCard(_ approval: ApprovalRequest, palette: AgentFlowPalette) -> some View {
        let isSubmitting = store.state.pendingSubmissionIds.contains(approval.id)
        return VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            HStack(spacing: AgentFlowSpace.u3) {
                BotCharacterView(seed: approval.botId, state: .needsYou, size: 32)
                VStack(alignment: .leading, spacing: 2) {
                    Text(approval.botName)
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.fg)
                    HStack(spacing: 6) {
                        Text(approval.actionClass.rawValue)
                            .font(AgentFlowFont.monoSmall)
                            .foregroundStyle(palette.needs)
                        if approval.requiresBiometric {
                            Label("Face ID", systemImage: "faceid")
                                .font(AgentFlowFont.xxxs)
                                .foregroundStyle(palette.fg2)
                        }
                        if approval.tainted {
                            Text("TAINTED")
                                .font(AgentFlowFont.xxxs)
                                .foregroundStyle(palette.taint)
                        }
                    }
                }
                Spacer(minLength: 0)
                CardStateBadge(state: .needsYou)
            }

            AuthoritySummaryCard(
                summary: AuthoritySummary(
                    title: approval.title,
                    runId: approval.runId,
                    cardState: .needsYou,
                    sha256: approval.payloadSha256,
                    facts: [
                        AuthorityFact(label: "Tool", value: approval.authorityTool),
                        AuthorityFact(label: "Target", value: approval.authorityTarget),
                        AuthorityFact(label: "Reversible", value: approval.reversible ? "Yes" : "No"),
                        AuthorityFact(label: "Epoch", value: "\(approval.policyEpoch)")
                    ]
                )
            )

            BotProseCard(agentName: approval.botName, text: approval.botExplanation)

            HStack(spacing: AgentFlowSpace.u2) {
                ForEach(approval.orderedActionButtons, id: \.self) { decision in
                    decisionButton(approval: approval, decision: decision, disabled: isSubmitting)
                }
            }
        }
        .padding(AgentFlowSpace.u4)
        .agentFlowCard()
    }

    @ViewBuilder
    private func decisionButton(
        approval: ApprovalRequest,
        decision: ApprovalResolution,
        disabled: Bool
    ) -> some View {
        switch decision {
        case .deny:
            Button("Deny") {
                store.send(.decide(approvalId: approval.id, decision: .deny))
            }
            .buttonStyle(SurfaceSecondaryButtonStyle())
            .disabled(disabled)
        case .narrowScope:
            Button(approval.narrowerOptionLabel ?? "Allow Narrow") {
                store.send(.decide(approvalId: approval.id, decision: .narrowScope))
            }
            .buttonStyle(SurfaceSecondaryButtonStyle())
            .disabled(disabled)
        case .approve:
            Button {
                store.send(.decide(approvalId: approval.id, decision: .approve))
            } label: {
                HStack(spacing: 5) {
                    if approval.requiresBiometric {
                        Image(systemName: "faceid")
                    }
                    Text(disabled ? "Submitting..." : "Approve")
                }
            }
            .buttonStyle(AchromaticPrimaryButtonStyle())
            .disabled(disabled)
        }
    }
}
