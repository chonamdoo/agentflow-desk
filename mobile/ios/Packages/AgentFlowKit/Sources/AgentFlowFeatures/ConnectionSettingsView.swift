import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

public struct ConnectionSettingsView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let store: MviStore<ConnectionState, ConnectionIntent, ConnectionEffect>

    public init(store: MviStore<ConnectionState, ConnectionIntent, ConnectionEffect>) {
        self.store = store
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u4) {
                vpnCard(palette: palette)
                pairingCard(palette: palette)
                profilesCard(palette: palette)
                mobileBoundaryCard(palette: palette)
            }
            .padding(AgentFlowSpace.u4)
        }
        .background(palette.bg.ignoresSafeArea())
        .navigationTitle("Tailscale & Desk")
        .refreshable {
            store.send(.load)
        }
        .sheet(
            item: Binding(
                get: { store.state.pendingConfirmation },
                set: { updated in
                    if updated == nil {
                        store.send(.cancelPendingPairing)
                    }
                }
            )
        ) { confirmation in
            pairingConfirmationSheet(confirmation: confirmation, palette: palette)
        }
    }

    private func pairingConfirmationSheet(
        confirmation: PendingPairingConfirmation,
        palette: AgentFlowPalette
    ) -> some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u4) {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                        Text("Confirm Desk Pairing")
                            .font(AgentFlowFont.h2)
                            .foregroundStyle(palette.fg)
                        Text("Verify the destination host and transport before saving credentials or connecting.")
                            .font(AgentFlowFont.body)
                            .foregroundStyle(palette.fg2)
                    }

                    VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                        confirmationRow(label: "Target Host", value: confirmation.targetHost, palette: palette)
                        confirmationRow(label: "Transport", value: confirmation.transport.displayLabel, palette: palette)
                        confirmationRow(label: "Scope", value: confirmation.payload.scope.rawValue, palette: palette)
                        confirmationRow(
                            label: "Auth Mode",
                            value: confirmation.payload.pairingCode != nil ? "One-time Pairing Code" : "Direct Bearer Token",
                            palette: palette
                        )
                    }
                    .padding(AgentFlowSpace.u4)
                    .agentFlowCard()

                    if let existing = confirmation.existingProfile {
                        RefusalNoticeBanner(
                            title: "Existing Profile Will Be Overwritten",
                            detail: "A saved Desk profile (\(existing.label) · \(existing.baseURL.absoluteString)) already exists for this host. Confirming will replace its stored Keychain token and switch the active host."
                        )
                    }

                    HStack(spacing: AgentFlowSpace.u2) {
                        Button("Cancel") {
                            store.send(.cancelPendingPairing)
                        }
                        .buttonStyle(SurfaceSecondaryButtonStyle())

                        Button(confirmation.willOverwriteExistingProfile ? "Overwrite & Pair" : "Confirm & Pair") {
                            store.send(.confirmPendingPairing)
                        }
                        .buttonStyle(AchromaticPrimaryButtonStyle())
                    }
                }
                .padding(AgentFlowSpace.u4)
            }
            .background(palette.bg.ignoresSafeArea())
            .navigationTitle("Verify Pairing Link")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
        }
    }

    private func confirmationRow(label: String, value: String, palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(label)
                .font(AgentFlowFont.xxs.weight(.semibold))
                .foregroundStyle(palette.fg3)
            Text(value)
                .font(AgentFlowFont.monoSmall)
                .foregroundStyle(palette.fg)
        }
    }

    private func vpnCard(palette: AgentFlowPalette) -> some View {
        let vpn = store.state.vpnStatus
        return VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            HStack {
                Image(systemName: vpn.isConnected ? "lock.shield.fill" : "network.slash")
                    .foregroundStyle(vpn.isConnected ? palette.done : palette.idle)
                Text("Tailscale VPN Transport")
                    .font(AgentFlowFont.title)
                    .foregroundStyle(palette.fg)
                Spacer(minLength: 0)
                Text(vpn.isConnected ? "Active" : "Inactive")
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .foregroundStyle(vpn.isConnected ? palette.done : palette.fg3)
            }

            if let tsIp = vpn.tailscaleIPv4 {
                Text("CGNAT IPv4: \(tsIp)")
                    .font(AgentFlowFont.monoSmall)
                    .foregroundStyle(palette.fg2)
            } else {
                Text("utun detected: \(vpn.hasUtunInterface ? "Yes" : "No") · Tailscale 100.64.0.0/10 ready when VPN is on.")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
            }

            if let health = store.state.health {
                HStack(spacing: 6) {
                    Image(systemName: "checkmark.circle.fill")
                        .foregroundStyle(palette.done)
                    Text("Desk v\(health.version) reachable (\(Int(health.uptimeSec))s uptime)")
                        .font(AgentFlowFont.monoSmall)
                        .foregroundStyle(palette.fg2)
                }
            }

            if let error = store.state.errorMessage {
                RefusalNoticeBanner(title: "Connection Status", detail: error)
            }
        }
        .padding(AgentFlowSpace.u4)
        .agentFlowCard()
    }

    private func pairingCard(palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            Text("Pair Desk Server")
                .font(AgentFlowFont.title)
                .foregroundStyle(palette.fg)
            Text("Paste an agentflow://pair or afdesk-pair://v1 QR URI from Desk Settings → Network Access.")
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg3)

            TextField(
                "agentflow://pair?tailscaleHost=desk.tail.ts.net&code=afp_...",
                text: Binding(
                    get: { store.state.pairingInput },
                    set: { store.send(.updatePairingInput($0)) }
                )
            )
            .textFieldStyle(.plain)
            .font(AgentFlowFont.monoSmall)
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
                Button(store.state.isPairing ? "Pairing..." : "Connect & Save") {
                    store.send(.submitPairingURI(store.state.pairingInput))
                }
                .buttonStyle(AchromaticPrimaryButtonStyle())
                .disabled(store.state.isPairing)

                Button(store.state.isCheckingHealth ? "Checking..." : "Test /api/health") {
                    store.send(.checkHealth)
                }
                .buttonStyle(SurfaceSecondaryButtonStyle())
                .disabled(store.state.isCheckingHealth || store.state.activeProfile == nil)
            }
        }
        .padding(AgentFlowSpace.u4)
        .agentFlowCard()
    }

    private func profilesCard(palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            Text("Saved Desk Hosts")
                .font(AgentFlowFont.title)
                .foregroundStyle(palette.fg)

            if store.state.profiles.isEmpty {
                Text("No remote Desk profiles paired yet.")
                    .font(AgentFlowFont.body)
                    .foregroundStyle(palette.fg3)
            } else {
                ForEach(store.state.profiles) { profile in
                    let isActive = profile.id == store.state.activeProfile?.id
                    HStack(spacing: AgentFlowSpace.u3) {
                        Button {
                            store.send(.selectProfile(profile.id))
                        } label: {
                            HStack(spacing: AgentFlowSpace.u2) {
                                Image(systemName: isActive ? "checkmark.circle.fill" : "circle")
                                    .foregroundStyle(isActive ? palette.done : palette.fg4)
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(profile.label)
                                        .font(AgentFlowFont.ui.weight(.semibold))
                                        .foregroundStyle(palette.fg)
                                    Text("\(profile.transport.displayLabel) · \(profile.baseURL.absoluteString)")
                                        .font(AgentFlowFont.monoSmall)
                                        .foregroundStyle(palette.fg3)
                                }
                            }
                        }
                        .buttonStyle(.plain)
                        Spacer(minLength: 0)
                        Button {
                            store.send(.deleteProfile(profile.id))
                        } label: {
                            Image(systemName: "trash")
                                .foregroundStyle(palette.fg3)
                        }
                        .buttonStyle(.plain)
                    }
                    .padding(AgentFlowSpace.u2)
                    .background(
                        RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                            .fill(isActive ? palette.s2 : .clear)
                    )
                }
            }
        }
        .padding(AgentFlowSpace.u4)
        .agentFlowCard()
    }

    private func mobileBoundaryCard(palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            Text("Mobile Capability Boundary")
                .font(AgentFlowFont.title)
                .foregroundStyle(palette.fg)
            Text("Allowed with Face ID / Touch ID: financial & destructive approvals, 2-step E-Stop release, Diff & evidence review.")
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg2)
            Text("Desktop-only (permanently blocked on mobile): guard/grade edits, vault plaintext, raw backups, handover, and voice approvals.")
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.refusal)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(AgentFlowSpace.u4)
        .agentFlowCard()
    }
}
