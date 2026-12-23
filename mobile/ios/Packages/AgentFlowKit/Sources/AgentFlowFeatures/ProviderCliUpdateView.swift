import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

public struct ProviderCliUpdateReadOnlySection: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.providerDirectory) private var providers
    let connection: ConnectionStore
    @State private var result: MobileCliUpdateSummaryResult?
    @State private var isLoading = false
    @State private var loadedHostId: String?

    public init(connection: ConnectionStore) {
        self.connection = connection
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            SectionHeading(text: "제공자 CLI 업데이트 (읽기 전용)")
            InlineNotice(
                tone: .idle,
                icon: "desktopcomputer",
                title: "컴퓨터에서 관리합니다",
                detail: ProviderCliUpdateCopy.readOnlyNoticeKo
            )
            .accessibilityIdentifier("ios-cli-update-readonly-notice")

            if connection.state.activeProfile == nil {
                EmptyStateCard(
                    title: "컴퓨터에서 확인",
                    detail: "연결된 컴퓨터가 없습니다. 데스크톱 호스트를 연결하면 저장된 CLI 버전 요약을 확인할 수 있습니다."
                )
                .accessibilityIdentifier("ios-cli-update-check-on-host")
            } else if isLoading && result == nil {
                ProgressView("CLI 업데이트 요약 읽는 중")
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(AgentFlowSpace.u3)
                    .agentFlowCard()
            } else {
                switch result {
                case .available(let items):
                    if items.isEmpty {
                        EmptyStateCard(title: "컴퓨터에서 확인", detail: ProviderCliUpdateCopy.emptySummaryKo)
                            .accessibilityIdentifier("ios-cli-update-empty")
                    }
                    ForEach(items) { item in
                        ProviderCliUpdateReadOnlyCard(item: item)
                    }
                case .failed(let message):
                    InlineNotice(
                        tone: .needs,
                        icon: "exclamationmark.triangle",
                        title: "컴퓨터에서 확인",
                        detail: message
                    )
                    .accessibilityIdentifier("ios-cli-update-check-on-host")
                case .unsupportedCheckOnHost, nil:
                    EmptyStateCard(
                        title: "컴퓨터에서 확인",
                        detail: "이 서버에서는 모바일용 CLI 업데이트 요약을 아직 제공하지 않습니다. 연결된 컴퓨터의 설정 → 모델·계정 → CLI 업데이트에서 확인하세요."
                    )
                    .accessibilityIdentifier("ios-cli-update-check-on-host")
                }
            }
        }
        .task(id: SummaryRequest(hostId: connection.state.activeProfile?.id, providers: providers)) {
            await loadSummary()
        }
        .onChange(of: connection.state.activeProfile?.id) { _, nextId in
            if nextId != loadedHostId {
                result = nil
                isLoading = nextId != nil
            }
        }
        .foregroundStyle(palette.fg)
    }

    private struct SummaryRequest: Equatable {
        let hostId: String?
        let providers: ProviderDirectory
    }

    @MainActor
    private func loadSummary() async {
        guard let activeId = connection.state.activeProfile?.id,
              let client = connection.state.workspace else {
            result = nil
            loadedHostId = nil
            isLoading = false
            return
        }
        isLoading = true
        let fetched = await client.cachedCliUpdateSummary(providers: providers)
        guard !Task.isCancelled, connection.state.activeProfile?.id == activeId else {
            return
        }
        result = fetched
        loadedHostId = activeId
        isLoading = false
    }
}

public struct ProviderCliUpdateReadOnlyCard: View {
    @Environment(\.colorScheme) private var colorScheme
    let item: ProviderCliUpdateStatusSummary

    public init(item: ProviderCliUpdateStatusSummary) {
        self.item = item
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            HStack(spacing: AgentFlowSpace.u2) {
                Text(item.displayName)
                    .font(AgentFlowFont.ui.weight(.semibold))
                    .foregroundStyle(palette.fg)
                Spacer(minLength: AgentFlowSpace.u2)
                if item.phase == .updating {
                    StatusPill(text: "업데이트 중", tone: .needs)
                } else {
                    StatusPill(text: item.checkStatus.labelKo, tone: item.checkStatus.tone)
                }
            }

            if let reason = item.loadError {
                Text(reason)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
            } else {
                KeyValueCard(rows: statusRows)
            }
        }
        .padding(AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard()
        .accessibilityIdentifier("ios-cli-update-card-\(item.provider)")
    }

    private var statusRows: [(String, String)] {
        var rows: [(String, String)] = [
            ("현재 버전", item.currentVersion ?? "컴퓨터에서 확인"),
            ("공식 최신 버전", item.latestVersion ?? "새 판 확인 불가")
        ]
        if let checked = item.checkedAt, !checked.isEmpty {
            rows.append(("확인 시각", checked))
        }
        return rows
    }
}
