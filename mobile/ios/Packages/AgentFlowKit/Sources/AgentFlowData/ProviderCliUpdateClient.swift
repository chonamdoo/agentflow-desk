import AgentFlowDomain
import Foundation

public struct MobileCliUpdateSummaryItemDTO: Decodable, Sendable {
    public let provider: String?
    public let currentVersion: String?
    public let latestVersion: String?
    public let displayState: String?
    public let checkedAt: String?

    public func toDomain(providers: ProviderDirectory = ProviderDirectory()) -> ProviderCliUpdateStatusSummary? {
        guard let rawProvider = provider?.trimmingCharacters(in: .whitespacesAndNewlines),
              !rawProvider.isEmpty else {
            return nil
        }
        let cleanCurrent = currentVersion?.trimmingCharacters(in: .whitespacesAndNewlines)
        let current = cleanCurrent?.isEmpty == false ? cleanCurrent : nil
        let cleanLatest = latestVersion?.trimmingCharacters(in: .whitespacesAndNewlines)
        let latest = cleanLatest?.isEmpty == false ? cleanLatest : nil
        let rawState = displayState
        let isUpdating = rawState?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() == "updating"
        let status = ProviderCliUpdateCheckStatus.fromMobileSummaryDisplayState(
            rawState,
            currentVersion: current,
            latestVersion: latest
        )
        return ProviderCliUpdateStatusSummary(
            provider: rawProvider,
            displayName: ProviderCliUpdateCopy.providerDisplayName(rawProvider, providers: providers),
            installed: current != nil,
            currentVersion: current,
            latestVersion: latest,
            newVersionAvailable: status == .updateAvailable ? true : (status == .upToDate ? false : nil),
            checkStatus: status,
            checkedAt: checkedAt?.trimmingCharacters(in: .whitespacesAndNewlines),
            phase: isUpdating ? .updating : .idle,
            lastUpdate: nil,
            afReinstallNeeded: false,
            autoUpdate: nil,
            postUpdateCheck: nil,
            loadError: nil
        )
    }
}

public struct UpdatesCliUpdateSummaryEnvelopeDTO: Decodable, Sendable {
    public let enabled: Bool?
    public let mode: String?
    public let cliUpdateSummary: [MobileCliUpdateSummaryItemDTO]?
}

public enum MobileCliUpdateSummaryResult: Sendable, Equatable {
    case available([ProviderCliUpdateStatusSummary])
    case unsupportedCheckOnHost
    case unauthorized
    case failed(String)
}

extension WorkspaceClient {
    private static func cliRowsMissing(
        from reported: [ProviderCliUpdateStatusSummary],
        providers: ProviderDirectory
    ) -> [ProviderCliUpdateStatusSummary] {
        let seen = Set(reported.compactMap { providers.id(for: $0.provider) })
        return providers.entries.filter { !seen.contains($0.id) }.map { entry in
            ProviderCliUpdateStatusSummary(
                provider: entry.id.wire,
                displayName: ProviderCliUpdateCopy.providerDisplayName(entry.id.wire, providers: providers),
                installed: false,
                checkStatus: .checkOnHost,
                loadError: ProviderCliUpdateCopy.missingFromHostKo
            )
        }
    }

    package func cachedCliUpdateSummary(
        providers: ProviderDirectory = ProviderDirectory()
    ) async -> MobileCliUpdateSummaryResult {
        do {
            let context = try await profiles.boundRequestContext(for: host, requireWrite: false)
            return try await profiles.executeIsolated(context: context) { bound in
                let envelope: UpdatesCliUpdateSummaryEnvelopeDTO = try await api.get(
                    baseURL: bound.profile.baseURL,
                    path: "/api/updates",
                    bearerToken: bound.token
                )
                guard let items = envelope.cliUpdateSummary else {
                    return .unsupportedCheckOnHost
                }
                let mapped = items.compactMap { $0.toDomain(providers: providers) }
                return .available(mapped + Self.cliRowsMissing(from: mapped, providers: providers))
            }
        } catch DomainError.unauthorized {
            return .unauthorized
        } catch {
            let message = (error as? DomainError)?.userFacingMessageKo ?? "CLI 업데이트 요약을 불러오지 못했습니다."
            return .failed(message)
        }
    }

    package func hasConfirmedCliUpdateForNotice() async -> Bool {
        do {
            let context = try await profiles.boundRequestContext(for: host, requireWrite: false)
            return try await profiles.executeIsolated(context: context) { bound in
                let envelope: UpdatesCliUpdateSummaryEnvelopeDTO = try await api.get(
                    baseURL: bound.profile.baseURL,
                    path: "/api/updates",
                    bearerToken: bound.token
                )
                if envelope.enabled == false || envelope.mode?.lowercased() == "off" {
                    return false
                }
                return envelope.cliUpdateSummary?.contains {
                    $0.displayState == "update_available" &&
                        !($0.latestVersion?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ?? true)
                } ?? false
            }
        } catch {
            return false
        }
    }
}
