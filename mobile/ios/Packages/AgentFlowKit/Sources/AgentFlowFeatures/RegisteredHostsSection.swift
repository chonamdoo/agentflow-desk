import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct RegisteredHostsSection: View {
    @Environment(\.colorScheme) private var colorScheme
    let connection: ConnectionStore
    @State private var pendingDeletion: RemoteHostProfile?

    var body: some View {
        let state = connection.state
        if !state.profiles.isEmpty {
            let palette = AgentFlowPalette.resolved(for: colorScheme)
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                SectionHeading(text: "등록된 컴퓨터")
                if let error = state.profileActionError {
                    NaraNote(message: "컴퓨터 목록을 바꾸지 못했습니다", reason: error, tone: .failed)
                }
                VStack(spacing: 0) {
                    ForEach(state.profiles) { profile in
                        row(profile, state: state, palette: palette)
                        if profile.id != state.profiles.last?.id {
                            Rectangle().fill(palette.line).frame(height: 1)
                        }
                    }
                }
                .agentFlowCard()
                Text("삭제하면 이 휴대폰에 저장된 연결만 지웁니다. 컴퓨터의 기기 목록에는 이 휴대폰이 남습니다.")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("registered-hosts-section")
            .onChange(of: Self.canStillDelete(pendingDeletion, in: state)) { _, canDelete in
                if !canDelete { pendingDeletion = nil }
            }
            .naraManagedAlert(
                model: Self.canStillDelete(pendingDeletion, in: state) ? pendingDeletion.map { profile in
                    NaraAlertModel(
                        id: "registered-host-delete-\(profile.id)",
                        title: "이 컴퓨터를 삭제할까요?",
                        message: "'\(profile.label)'에 다시 연결하려면 새 QR 코드가 필요합니다.",
                        primaryLabel: "삭제",
                        secondaryLabel: "취소"
                    )
                } : nil,
                onPrimary: {
                    guard let profile = pendingDeletion else { return }
                    pendingDeletion = nil
                    connection.send(.deleteProfile(profile.id))
                },
                onSecondary: {
                    pendingDeletion = nil
                }
            )
        }
    }

    static func canStillDelete(_ profile: RemoteHostProfile?, in state: ConnectionState) -> Bool {
        guard let profile else { return false }
        return state.canChangeProfiles && state.profiles.contains { $0.id == profile.id }
    }

    static func address(_ url: URL) -> String {
        guard let host = url.host else { return url.absoluteString }
        return url.port.map { "\(host):\($0)" } ?? host
    }

    static func secondaryAddress(_ profile: RemoteHostProfile) -> String? {
        let address = address(profile.baseURL)
        return address == profile.label ? nil : address
    }

    private func row(_ profile: RemoteHostProfile, state: ConnectionState, palette: AgentFlowPalette) -> some View {
        let isActive = state.activeProfile?.id == profile.id
        let displayLabel = RemoteEnvironmentFormatters.disambiguatedName(
            label: profile.label,
            hostId: profile.environmentId ?? profile.id,
            allLabels: state.profiles.map(\.label)
        )
        return VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            Text(displayLabel)
                .font(AgentFlowFont.ui.weight(.semibold))
                .foregroundStyle(palette.fg)
                .fixedSize(horizontal: false, vertical: true)
            if let address = Self.secondaryAddress(profile) {
                Text(address)
                    .font(AgentFlowFont.monoXxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if isActive { StatusPill(text: "사용 중", tone: .done) }
            AgentFlowWrapLayout(spacing: AgentFlowSpace.u2) {
                if !isActive {
                    Button(state.profileAction == .select(profile.id) ? "전환 중…" : "이 컴퓨터로 전환") {
                        connection.send(.selectProfile(profile.id))
                    }
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    .accessibilityIdentifier("registered-host-select-\(profile.id)")
                }
                Button(state.profileAction == .delete(profile.id) ? "삭제 중…" : "삭제") {
                    pendingDeletion = profile
                }
                .buttonStyle(SurfaceSecondaryButtonStyle())
                .accessibilityIdentifier("registered-host-delete-\(profile.id)")
            }
            .disabled(!state.canChangeProfiles)
        }
        .padding(AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("registered-host-\(profile.id)")
    }
}
