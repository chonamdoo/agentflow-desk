import AgentFlowDomain
import SwiftUI

public struct GlobalHaltSheet: View {
    @Environment(\.colorScheme) private var colorScheme
    private let state: GlobalHaltState
    private let onIntent: (GlobalHaltIntent) -> Void
    private let onClose: () -> Void

    @State private var engageReason: String = ""

    public init(
        state: GlobalHaltState,
        onIntent: @escaping (GlobalHaltIntent) -> Void,
        onClose: @escaping () -> Void
    ) {
        self.state = state
        self.onIntent = onIntent
        self.onClose = onClose
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u4) {
                    statusBanner(palette: palette)

                    if let error = state.errorMessage {
                        RefusalNoticeBanner(title: "Safety Gate", detail: error)
                    }

                    if state.estop.active {
                        releaseSection(palette: palette)
                    } else {
                        engageSection(palette: palette)
                    }
                }
                .padding(AgentFlowSpace.u4)
            }
            .background(palette.bg.ignoresSafeArea())
            .navigationTitle("Emergency Stop")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Close", action: onClose)
                        .foregroundStyle(palette.fg2)
                }
            }
        }
    }

    private func statusBanner(palette: AgentFlowPalette) -> some View {
        HStack(spacing: AgentFlowSpace.u3) {
            Image(systemName: state.estop.active ? "octagon.fill" : "shield.checkered")
                .font(.system(size: 24, weight: .bold))
                .foregroundStyle(state.estop.active ? palette.failed : palette.done)
            VStack(alignment: .leading, spacing: 4) {
                Text(state.estop.active ? "GLOBAL E-STOP LATCHED" : "All Runners Clear")
                    .font(AgentFlowFont.title)
                    .foregroundStyle(palette.fg)
                Text(
                    state.estop.active
                        ? "Epoch \(state.estop.estopEpoch) · \(state.estop.reason ?? "All bot executions halted")"
                        : "Engaging E-Stop immediately halts active bot runs and requires 2-step biometric release."
                )
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg2)
            }
            Spacer(minLength: 0)
        }
        .padding(AgentFlowSpace.u4)
        .agentFlowCard()
    }

    private func engageSection(palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            Text("Reason (recorded in ledger)")
                .font(AgentFlowFont.ui)
                .foregroundStyle(palette.fg2)
            TextField("Optional halt reason", text: $engageReason)
                .textFieldStyle(.plain)
                .padding(10)
                .background(
                    RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                        .fill(palette.s2)
                )
                .overlay(
                    RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                        .strokeBorder(palette.line2, lineWidth: 1)
                )
                .foregroundStyle(palette.fg)

            Button {
                onIntent(.engage(reason: engageReason))
            } label: {
                HStack {
                    Image(systemName: "octagon.fill")
                    Text(state.isSubmitting ? "Engaging..." : "Engage Global E-Stop")
                }
                .font(AgentFlowFont.ui.weight(.bold))
                .foregroundStyle(.white)
                .frame(maxWidth: .infinity)
                .padding(.vertical, 12)
                .background(
                    RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                        .fill(palette.failed)
                )
            }
            .buttonStyle(.plain)
            .disabled(state.isSubmitting)
        }
        .padding(AgentFlowSpace.u4)
        .agentFlowCard()
    }

    @ViewBuilder
    private func releaseSection(palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            Text("2-Step Release Protocol")
                .font(AgentFlowFont.title)
                .foregroundStyle(palette.fg)

            switch state.releaseStep {
            case .idle:
                Text("Releasing E-Stop requires reviewing active state (Step 1) and typing RELEASE with Face ID / Touch ID (Step 2).")
                    .font(AgentFlowFont.body)
                    .foregroundStyle(palette.fg2)
                Button("Step 1: Begin Release Review") {
                    onIntent(.beginReleaseStep1)
                }
                .buttonStyle(AchromaticPrimaryButtonStyle())

            case .step1Review:
                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    Text("Step 1 of 2 — Confirm Safe State")
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.needs)
                    Text("Verify no unintended external side effects are queued on Desk before resuming bot execution.")
                        .font(AgentFlowFont.body)
                        .foregroundStyle(palette.fg2)
                    HStack(spacing: AgentFlowSpace.u2) {
                        Button("Cancel") {
                            onIntent(.cancelRelease)
                        }
                        .buttonStyle(SurfaceSecondaryButtonStyle())
                        Button("Proceed to Step 2") {
                            onIntent(.advanceReleaseStep2)
                        }
                        .buttonStyle(AchromaticPrimaryButtonStyle())
                    }
                }

            case .step2ConfirmPhrase:
                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    Text("Step 2 of 2 — Biometric & Phrase Gate")
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.needs)
                    Text("Type RELEASE below. Biometric verification will be requested before Desk releases E-Stop.")
                        .font(AgentFlowFont.body)
                        .foregroundStyle(palette.fg2)
                    TextField(
                        "Type RELEASE",
                        text: Binding(
                            get: { state.confirmationInput },
                            set: { onIntent(.updateConfirmationInput($0)) }
                        )
                    )
                    .textFieldStyle(.plain)
                    .font(AgentFlowFont.mono)
                    .padding(10)
                    .background(
                        RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                            .fill(palette.s2)
                    )
                    .overlay(
                        RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                            .strokeBorder(palette.line2, lineWidth: 1)
                    )
                    .foregroundStyle(palette.fg)

                    HStack(spacing: AgentFlowSpace.u2) {
                        Button("Cancel") {
                            onIntent(.cancelRelease)
                        }
                        .buttonStyle(SurfaceSecondaryButtonStyle())
                        Button(state.isSubmitting ? "Verifying..." : "Authenticate & Release") {
                            onIntent(.confirmRelease)
                        }
                        .buttonStyle(AchromaticPrimaryButtonStyle())
                        .disabled(state.isSubmitting)
                    }
                }
            }
        }
        .padding(AgentFlowSpace.u4)
        .agentFlowCard()
    }
}
