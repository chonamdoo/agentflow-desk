import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

public struct OrchestratorView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let store: MviStore<OrchestratorState, OrchestratorIntent, OrchestratorEffect>
    private let needsYouCount: Int
    private let activeBotCount: Int
    private let isTailscaleConnected: Bool
    private let estopActive: Bool
    private let onOpenInbox: () -> Void
    private let onOpenHalt: () -> Void

    public init(
        store: MviStore<OrchestratorState, OrchestratorIntent, OrchestratorEffect>,
        needsYouCount: Int,
        activeBotCount: Int,
        isTailscaleConnected: Bool,
        estopActive: Bool,
        onOpenInbox: @escaping () -> Void,
        onOpenHalt: @escaping () -> Void
    ) {
        self.store = store
        self.needsYouCount = needsYouCount
        self.activeBotCount = activeBotCount
        self.isTailscaleConnected = isTailscaleConnected
        self.estopActive = estopActive
        self.onOpenInbox = onOpenInbox
        self.onOpenHalt = onOpenHalt
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(spacing: 0) {
            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u4) {
                    header(palette: palette)
                    statusStrip(palette: palette)

                    if store.state.messages.isEmpty {
                        emptyPrompt(palette: palette)
                    } else {
                        ForEach(store.state.messages) { message in
                            messageRow(message, palette: palette)
                        }
                    }

                    if let error = store.state.errorMessage {
                        RefusalNoticeBanner(title: "Orchestrator Notice", detail: error)
                    }
                }
                .padding(AgentFlowSpace.u4)
            }

            composer(palette: palette)
        }
        .background(palette.bg.ignoresSafeArea())
        .navigationTitle("AgentFlow")
        #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        #endif
        .toolbar {
            ToolbarItem(placement: .automatic) {
                Button(action: onOpenHalt) {
                    HStack(spacing: 4) {
                        Image(systemName: "octagon.fill")
                        Text(estopActive ? "STOPPED" : "E-Stop")
                    }
                    .font(AgentFlowFont.xxs.weight(.bold))
                    .foregroundStyle(estopActive ? .white : palette.failed)
                    .padding(.horizontal, 10)
                    .padding(.vertical, 5)
                    .background(
                        Capsule(style: .continuous)
                            .fill(estopActive ? palette.failed : palette.failed.opacity(0.14))
                    )
                }
                .buttonStyle(.plain)
            }
        }
    }

    private func header(palette: AgentFlowPalette) -> some View {
        HStack(spacing: AgentFlowSpace.u3) {
            BrandLogoView(size: 36, showTile: true)
            VStack(alignment: .leading, spacing: 2) {
                Text("Orchestrator")
                    .font(AgentFlowFont.h2)
                    .foregroundStyle(palette.fg)
                HStack(spacing: 6) {
                    Text("Read-only coordinator")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                    Text("·")
                        .foregroundStyle(palette.fg4)
                    Text(isTailscaleConnected ? "Tailscale VPN" : "Remote Client")
                        .font(AgentFlowFont.monoSmall)
                        .foregroundStyle(isTailscaleConnected ? palette.done : palette.fg3)
                }
            }
            Spacer(minLength: 0)
        }
    }

    private func statusStrip(palette: AgentFlowPalette) -> some View {
        HStack(spacing: AgentFlowSpace.u3) {
            Button(action: onOpenInbox) {
                VStack(alignment: .leading, spacing: 4) {
                    Text("NEEDS YOU")
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(needsYouCount > 0 ? palette.needs : palette.fg3)
                    Text("\(needsYouCount)")
                        .font(AgentFlowFont.display)
                        .foregroundStyle(palette.fg)
                    Text("Pending decisions")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(AgentFlowSpace.u3)
                .agentFlowCard()
            }
            .buttonStyle(.plain)

            VStack(alignment: .leading, spacing: 4) {
                Text("ACTIVE BOTS")
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.running)
                Text("\(activeBotCount)")
                    .font(AgentFlowFont.display)
                    .foregroundStyle(palette.fg)
                Text("Live Desk workers")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(AgentFlowSpace.u3)
            .agentFlowCard()
        }
    }

    private func emptyPrompt(palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            Text("What should we build?")
                .font(AgentFlowFont.h2)
                .foregroundStyle(palette.fg)
            Text("Delegate planning or check active bots across your Tailscale-linked Desk server. Mobile stays a pure client of af.")
                .font(AgentFlowFont.body)
                .foregroundStyle(palette.fg2)
            HStack(spacing: AgentFlowSpace.u2) {
                quickSuggestion("Summarize blocked runs", palette: palette)
                quickSuggestion("Check approval queue", palette: palette)
            }
        }
        .padding(AgentFlowSpace.u4)
        .agentFlowCard()
    }

    private func quickSuggestion(_ text: String, palette: AgentFlowPalette) -> some View {
        Button {
            store.send(.updateComposer(text))
            store.send(.submitPrompt)
        } label: {
            Text(text)
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg2)
                .padding(.horizontal, 10)
                .padding(.vertical, 6)
                .background(
                    Capsule(style: .continuous)
                        .fill(palette.s2)
                )
                .overlay(
                    Capsule(style: .continuous)
                        .strokeBorder(palette.line2, lineWidth: 1)
                )
        }
        .buttonStyle(.plain)
    }

    private func messageRow(_ message: OrchestratorMessage, palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(message.role == .user ? "You" : "Orchestrator")
                .font(AgentFlowFont.xxxs)
                .foregroundStyle(palette.fg3)
            Text(message.text)
                .font(AgentFlowFont.body)
                .foregroundStyle(palette.fg)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(AgentFlowSpace.u3)
        .background(
            RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                .fill(message.role == .user ? palette.s2 : palette.s1)
        )
        .overlay(
            RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                .strokeBorder(palette.line2, lineWidth: 1)
        )
    }

    private func composer(palette: AgentFlowPalette) -> some View {
        HStack(spacing: AgentFlowSpace.u2) {
            TextField(
                "Message Orchestrator...",
                text: Binding(
                    get: { store.state.composerText },
                    set: { store.send(.updateComposer($0)) }
                )
            )
            .textFieldStyle(.plain)
            .font(AgentFlowFont.body)
            .foregroundStyle(palette.fg)
            .padding(.horizontal, AgentFlowSpace.u3)
            .padding(.vertical, 10)
            .background(
                RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                    .fill(palette.s2)
            )

            Button {
                store.send(.submitPrompt)
            } label: {
                Image(systemName: "arrow.up")
            }
            .buttonStyle(AchromaticPrimaryButtonStyle())
            .disabled(store.state.isSending || store.state.composerText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
        }
        .padding(AgentFlowSpace.u3)
        .background(palette.s1)
        .overlay(alignment: .top) {
            Rectangle().fill(palette.line2).frame(height: 1)
        }
    }
}
