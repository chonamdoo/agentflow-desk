import AgentFlowDomain
import Foundation

public struct ChannelCapabilitiesDTO: Decodable, Sendable, Equatable {
    public let id: String
    public let canReceive: Bool
    public let canDraft: Bool
    public let canSendAfterApproval: Bool
    public let supportsSmtp: Bool
    public let readOnlyMode: Bool
    public let requiresDesktopSetup: Bool
    public let supportsAutoIngest: Bool
}

public struct McpConnectionsCapabilitiesDTO: Decodable, Sendable, Equatable {
    public let scopeModes: [String]
    public let desktopOnlyInstall: Bool
}

public struct ExternalBotCatalogEntryDTO: Decodable, Sendable, Equatable {
    public let id: String
    public let status: String
}

public struct ExternalBotsCapabilitiesDTO: Decodable, Sendable, Equatable {
    public let pairingSupported: Bool
    public let optInDefaultOff: Bool
    public let fixedSecurityLocks: [String]
    public let oneClickRevoke: Bool
    public let catalog: [ExternalBotCatalogEntryDTO]
}

public struct ConnectionsCapabilitiesResponseDTO: Decodable, Sendable, Equatable {
    public let channels: [ChannelCapabilitiesDTO]
    public let mcp: McpConnectionsCapabilitiesDTO
    public let externalBots: ExternalBotsCapabilitiesDTO
}

extension DtoMapper {
    public static func mapConnectionsCapabilities(
        _ dto: ConnectionsCapabilitiesResponseDTO
    ) throws -> ConnectionsCapabilities {
        guard !dto.channels.isEmpty else {
            throw DomainError.invalidInput("연결 권한 정보의 채널 목록이 비어 있습니다.")
        }
        var seenChannels = Set<String>()
        var channels: [ServerChannelCapability] = []
        channels.reserveCapacity(dto.channels.count)
        for item in dto.channels {
            let trimmedId = item.id.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !trimmedId.isEmpty else {
                throw DomainError.invalidInput("연결 권한 정보의 채널 식별자가 비어 있습니다.")
            }
            let normalizedId = ServerChannelCapability.normalizeChannelId(trimmedId)
            guard seenChannels.insert(normalizedId).inserted else {
                throw DomainError.invalidInput("연결 권한 정보에 중복된 채널이 있습니다.")
            }
            channels.append(
                ServerChannelCapability(
                    id: trimmedId,
                    canReceive: item.canReceive,
                    canDraft: item.canDraft,
                    canSendAfterApproval: item.canSendAfterApproval,
                    supportsSmtp: item.supportsSmtp,
                    readOnlyMode: item.readOnlyMode,
                    requiresDesktopSetup: item.requiresDesktopSetup,
                    supportsAutoIngest: item.supportsAutoIngest
                )
            )
        }

        guard !dto.mcp.scopeModes.isEmpty else {
            throw DomainError.invalidInput("도구 범위 설정 목록이 비어 있습니다.")
        }
        var seenScopeModes = Set<String>()
        var scopeModes: [String] = []
        scopeModes.reserveCapacity(dto.mcp.scopeModes.count)
        for mode in dto.mcp.scopeModes {
            let trimmed = mode.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !trimmed.isEmpty else {
                throw DomainError.invalidInput("도구 범위 설정 값이 비어 있습니다.")
            }
            guard seenScopeModes.insert(trimmed.lowercased()).inserted else {
                throw DomainError.invalidInput("도구 범위 설정 목록에 중복된 값이 있습니다.")
            }
            scopeModes.append(trimmed)
        }

        guard !dto.externalBots.fixedSecurityLocks.isEmpty else {
            throw DomainError.invalidInput("외부 봇 보안 잠금 목록이 비어 있습니다.")
        }
        var seenLocks = Set<String>()
        var fixedLocks: [String] = []
        fixedLocks.reserveCapacity(dto.externalBots.fixedSecurityLocks.count)
        for lock in dto.externalBots.fixedSecurityLocks {
            let trimmed = lock.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !trimmed.isEmpty else {
                throw DomainError.invalidInput("외부 봇 보안 잠금 값이 비어 있습니다.")
            }
            guard seenLocks.insert(trimmed.lowercased()).inserted else {
                throw DomainError.invalidInput("외부 봇 보안 잠금 목록에 중복된 값이 있습니다.")
            }
            fixedLocks.append(trimmed)
        }

        guard !dto.externalBots.catalog.isEmpty else {
            throw DomainError.invalidInput("외부 봇 목록이 비어 있습니다.")
        }
        var seenCatalog = Set<String>()
        var catalog: [ExternalBotCatalogEntry] = []
        catalog.reserveCapacity(dto.externalBots.catalog.count)
        for entry in dto.externalBots.catalog {
            let trimmedId = entry.id.trimmingCharacters(in: .whitespacesAndNewlines)
            let trimmedStatus = entry.status.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !trimmedId.isEmpty, !trimmedStatus.isEmpty else {
                throw DomainError.invalidInput("외부 봇 목록 항목이 올바르지 않습니다.")
            }
            guard seenCatalog.insert(trimmedId.lowercased()).inserted else {
                throw DomainError.invalidInput("외부 봇 목록에 중복된 항목이 있습니다.")
            }
            catalog.append(ExternalBotCatalogEntry(id: trimmedId, status: trimmedStatus))
        }

        return ConnectionsCapabilities(
            channels: channels,
            mcp: McpConnectionsCapability(
                scopeModes: scopeModes,
                desktopOnlyInstall: dto.mcp.desktopOnlyInstall
            ),
            externalBots: ExternalBotsCapability(
                pairingSupported: dto.externalBots.pairingSupported,
                optInDefaultOff: dto.externalBots.optInDefaultOff,
                fixedSecurityLocks: fixedLocks,
                oneClickRevoke: dto.externalBots.oneClickRevoke,
                catalog: catalog
            )
        )
    }

    public static func decodeConnectionsCapabilities(from data: Data) throws -> ConnectionsCapabilities {
        let dto = try JSONDecoder().decode(ConnectionsCapabilitiesResponseDTO.self, from: data)
        return try mapConnectionsCapabilities(dto)
    }
}

extension WorkspaceClient {
    package func connectionsCapabilities() async throws -> ConnectionsCapabilities {
        try await execute { context in
            let dto: ConnectionsCapabilitiesResponseDTO = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/connections/capabilities",
                bearerToken: context.token
            )
            return try DtoMapper.mapConnectionsCapabilities(dto)
        }
    }
}
