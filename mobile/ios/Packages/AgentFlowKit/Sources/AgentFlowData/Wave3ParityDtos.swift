import AgentFlowDomain
import Foundation

public struct ChannelPairingsDTO: Decodable, Sendable {
    public let pairings: [PairedChannelDTO]
    public let pending: [PendingChannelDTO]
}

public struct ChannelActionTicketDTO: Decodable, Sendable {
    public let actionId: String
    public let recordId: String
    public let provider: String
    public let channelId: String
    public let project: String
    public let run: String
    public let actionKey: String
    public let op: String
    public let choiceIndex: Int?
    public let choiceKey: String?
    public let createdAt: String
    public let expiresAt: String
    public let consumedAt: String?
}

public struct ChannelTicketsResponseDTO: Decodable, Sendable {
    public let tickets: [ChannelActionTicketDTO]
}

public struct PairedChannelDTO: Decodable, Sendable {
    public let id: String
    public let provider: String
    public let senderId: String
    public let displayName: String
    public let provenance: String
    public let scopes: [String]
    public let allowedProjects: [String]?
    public let isOwner: Bool
    public let createdAt: String
    public let expiresAt: String
    public let revokedAt: String?
}

public struct PendingChannelDTO: Decodable, Sendable {
    public let id: String
    public let pairingId: String
    public let status: String
    public let provider: String
    public let senderId: String
    public let displayName: String
    public let requestedScopes: [String]
    public let allowedProjects: [String]?
    public let createdAt: String
    public let expiresAt: String
}

public struct ImageEnginesDTO: Decodable, Sendable {
    public struct Engine: Decodable, Sendable {
        public let id: String
        public let label: String
        public let available: Bool
        public let reason: String?
        public let requiresApiKey: Bool
        public let referenceImages: Bool
        public let exactSize: Bool
        public let defaultModel: String
    }

    public struct Active: Decodable, Sendable {
        public let engine: String?
        public let reason: String?
    }

    public struct Usage: Decodable, Sendable {
        public let date: String
        public let total: UInt64
        public let byProject: [String: UInt64]
    }

    public let engines: [Engine]
    public let active: Active
    public let usage: Usage
    public let dailyCap: UInt64
}

public struct UsageBudgetDTO: Codable, Sendable, Equatable {
    public let id: String
    public let projectId: String?
    public let period: String
    public let limitUsd: Double
    public let warnAtPercent: Int?
    public let enabled: Bool?
    public let extraFields: [String: LosslessJSONValue]

    private static let knownKeys: Set<String> = [
        "id", "projectId", "period", "limitUsd", "warnAtPercent", "enabled"
    ]

    public init(from domain: UsageBudgetPreference) {
        self.id = domain.id
        self.projectId = domain.projectId
        self.period = domain.period
        self.limitUsd = domain.limitUsd
        self.warnAtPercent = domain.warnAtPercent
        self.enabled = domain.enabled
        self.extraFields = domain.extraFields
    }

    public init(from decoder: Decoder) throws {
        let raw = try decoder.singleValueContainer().decode([String: LosslessJSONValue].self)
        let data = try JSONEncoder().encode(raw)
        let keyed = try JSONDecoder().decode(StrictBudgetFields.self, from: data)
        self.id = keyed.id
        self.projectId = keyed.projectId
        self.period = keyed.period
        self.limitUsd = keyed.limitUsd
        self.warnAtPercent = keyed.warnAtPercent
        self.enabled = keyed.enabled
        self.extraFields = raw.filter { !Self.knownKeys.contains($0.key) }
    }

    public func encode(to encoder: Encoder) throws {
        var out = extraFields
        out["id"] = .string(id)
        if let projectId {
            out["projectId"] = .string(projectId)
        } else {
            out["projectId"] = .null
        }
        out["period"] = .string(period)
        out["limitUsd"] = .number(limitUsd)
        if let warnAtPercent {
            out["warnAtPercent"] = .integer(Int64(warnAtPercent))
        }
        if let enabled {
            out["enabled"] = .bool(enabled)
        }
        var container = encoder.singleValueContainer()
        try container.encode(out)
    }

    private struct StrictBudgetFields: Decodable {
        let id: String
        let projectId: String?
        let period: String
        let limitUsd: Double
        let warnAtPercent: Int?
        let enabled: Bool?
    }
}

public struct UsagePriceDTO: Codable, Sendable, Equatable {
    public let provider: String
    public let model: String
    public let inputPerMTok: Double?
    public let outputPerMTok: Double?
    public let cacheReadPerMTok: Double?
    public let cacheWritePerMTok: Double?
    public let extraFields: [String: LosslessJSONValue]

    private static let knownKeys: Set<String> = [
        "provider", "model", "inputPerMTok", "outputPerMTok", "cacheReadPerMTok", "cacheWritePerMTok"
    ]

    public init(from domain: UsagePricePreference) {
        self.provider = domain.provider
        self.model = domain.model
        self.inputPerMTok = domain.inputPerMTok
        self.outputPerMTok = domain.outputPerMTok
        self.cacheReadPerMTok = domain.cacheReadPerMTok
        self.cacheWritePerMTok = domain.cacheWritePerMTok
        self.extraFields = domain.extraFields
    }

    public init(from decoder: Decoder) throws {
        let raw = try decoder.singleValueContainer().decode([String: LosslessJSONValue].self)
        let data = try JSONEncoder().encode(raw)
        let keyed = try JSONDecoder().decode(StrictPriceFields.self, from: data)
        self.provider = keyed.provider
        self.model = keyed.model
        self.inputPerMTok = keyed.inputPerMTok
        self.outputPerMTok = keyed.outputPerMTok
        self.cacheReadPerMTok = keyed.cacheReadPerMTok
        self.cacheWritePerMTok = keyed.cacheWritePerMTok
        self.extraFields = raw.filter { !Self.knownKeys.contains($0.key) }
    }

    public func encode(to encoder: Encoder) throws {
        var out = extraFields
        out["provider"] = .string(provider)
        out["model"] = .string(model)
        if let inputPerMTok { out["inputPerMTok"] = .number(inputPerMTok) }
        if let outputPerMTok { out["outputPerMTok"] = .number(outputPerMTok) }
        if let cacheReadPerMTok { out["cacheReadPerMTok"] = .number(cacheReadPerMTok) }
        if let cacheWritePerMTok { out["cacheWritePerMTok"] = .number(cacheWritePerMTok) }
        var container = encoder.singleValueContainer()
        try container.encode(out)
    }

    private struct StrictPriceFields: Decodable {
        let provider: String
        let model: String
        let inputPerMTok: Double?
        let outputPerMTok: Double?
        let cacheReadPerMTok: Double?
        let cacheWritePerMTok: Double?
    }
}

public struct UsageSettingsBodyDTO: Codable, Sendable, Equatable {
    public let timezone: String?
    public let rateLimitWarnPercent: Int?
    public let budgets: [UsageBudgetDTO]?
    public let prices: [UsagePriceDTO]?
    public let extraFields: [String: LosslessJSONValue]

    private static let knownKeys: Set<String> = [
        "timezone", "rateLimitWarnPercent", "budgets", "prices"
    ]

    public init(from domain: UsagePreferencesPayload) {
        self.timezone = domain.timezone
        self.rateLimitWarnPercent = domain.rateLimitWarnPercent
        self.budgets = domain.budgets?.map(UsageBudgetDTO.init(from:))
        self.prices = domain.prices?.map(UsagePriceDTO.init(from:))
        self.extraFields = domain.extraFields
    }

    public init(from decoder: Decoder) throws {
        let raw = try decoder.singleValueContainer().decode([String: LosslessJSONValue].self)
        let data = try JSONEncoder().encode(raw)
        let keyed = try JSONDecoder().decode(StrictBodyFields.self, from: data)
        self.timezone = keyed.timezone
        self.rateLimitWarnPercent = keyed.rateLimitWarnPercent
        self.budgets = keyed.budgets
        self.prices = keyed.prices
        self.extraFields = raw.filter { !Self.knownKeys.contains($0.key) }
    }

    public func encode(to encoder: Encoder) throws {
        var out = extraFields
        if let timezone {
            out["timezone"] = .string(timezone)
        } else if extraFields["timezone"] == nil {
            out.removeValue(forKey: "timezone")
        }
        if let rateLimitWarnPercent {
            out["rateLimitWarnPercent"] = .integer(Int64(rateLimitWarnPercent))
        }
        if let budgets {
            let encoded = try JSONEncoder().encode(budgets)
            out["budgets"] = try JSONDecoder().decode(LosslessJSONValue.self, from: encoded)
        }
        if let prices {
            let encoded = try JSONEncoder().encode(prices)
            out["prices"] = try JSONDecoder().decode(LosslessJSONValue.self, from: encoded)
        }
        var container = encoder.singleValueContainer()
        try container.encode(out)
    }

    private struct StrictBodyFields: Decodable {
        let timezone: String?
        let rateLimitWarnPercent: Int?
        let budgets: [UsageBudgetDTO]?
        let prices: [UsagePriceDTO]?
    }
}

public struct UsageSettingsDTO: Decodable, Sendable {
    public let settings: UsageSettingsBodyDTO
    public let bundledPrices: [UsagePriceDTO]
}

public struct SetupStatusDTO: Decodable, Sendable {
    public struct Fix: Decodable, Sendable {
        public let kind: String
        public let command: String
        public let url: String?
    }

    public struct Broken: Decodable, Sendable {
        public let path: String
        public let code: String
        public let reason: String
        public let target: String?
    }

    public struct Check: Decodable, Sendable {
        public let id: String
        public let label: String
        public let state: String
        public let installed: Bool
        public let version: String?
        public let executablePath: String?
        public let loggedIn: Bool?
        public let authMethod: String?
        public let account: String?
        public let loginExpiresAt: String?
        public let loginDeferredToSession: Bool
        public let message: String
        public let detail: String?
        public let fix: Fix?
        public let durationMs: UInt64
        public let broken: [Broken]?
    }

    public struct Warning: Decodable, Sendable {
        public let id: String
        public let message: String
    }

    public let checkedAt: String
    public let setupCompleted: Bool
    public let ready: Bool
    public let checks: [Check]
    public let warnings: [Warning]
}

public struct SignOutReceiptDTO: Decodable, Sendable {
    public let ok: Bool
}

public struct ArchiveReceiptDTO: Decodable, Sendable {
    public struct Worktree: Decodable, Sendable {
        public let status: String
        public let reason: String?
        public let message: String?
    }

    public let session: SnapshotResponseDTO.SessionDTO
    public let worktree: Worktree
    public let seq: Int64
}

public struct HarnessRunDTO: Decodable, Sendable {
    public let schema: Int
    public let runId: String
    public let projectId: String
    public let provider: String
    public let state: String
    public let connected: Bool
    public let readOnly: Bool
    public let lastObservedAt: FlexibleTimestamp?
    public let sessionId: String?
    public let botId: String?
    public let domain: String?
    public let model: String?
    public let cardKey: String?
    public let origin: String?
    public let desired: String?
}

public struct HarnessProgressDTO: Decodable, Sendable {
    public struct Summary: Decodable, Sendable {
        public let managedRunCount: Int
    }

    public let schema: Int
    public let generatedAt: String
    public let runs: [HarnessRunDTO]
    public let summary: Summary
    public let ok: Bool
}

public enum Wave3ParityMapper {
    public static func mapChannelTickets(_ dto: ChannelTicketsResponseDTO) -> [ChannelActionTicketSummary] {
        dto.tickets.map { item in
            ChannelActionTicketSummary(
                actionId: item.actionId,
                recordId: item.recordId,
                provider: item.provider,
                channelId: item.channelId,
                project: item.project,
                run: item.run,
                actionKey: item.actionKey,
                op: item.op,
                choiceIndex: item.choiceIndex,
                choiceKey: item.choiceKey,
                createdAt: item.createdAt,
                expiresAt: item.expiresAt,
                consumedAt: item.consumedAt
            )
        }
    }

    public static func mapChannelPairings(_ dto: ChannelPairingsDTO) -> ChannelPairingsOverview {
        ChannelPairingsOverview(
            pairings: dto.pairings.map { item in
                PairedChannelSummary(
                    id: item.id,
                    provider: item.provider,
                    senderId: item.senderId,
                    displayName: item.displayName,
                    provenance: item.provenance,
                    scopes: item.scopes,
                    allowedProjects: item.allowedProjects,
                    isOwner: item.isOwner,
                    createdAt: item.createdAt,
                    expiresAt: item.expiresAt,
                    revokedAt: item.revokedAt
                )
            },
            pending: dto.pending.map { item in
                PendingChannelPairingSummary(
                    id: item.id,
                    pairingId: item.pairingId,
                    rawStatus: item.status,
                    provider: item.provider,
                    senderId: item.senderId,
                    displayName: item.displayName,
                    requestedScopes: item.requestedScopes,
                    allowedProjects: item.allowedProjects,
                    createdAt: item.createdAt,
                    expiresAt: item.expiresAt
                )
            }
        )
    }

    public static func mapImageEngines(_ dto: ImageEnginesDTO) -> ImageEngineOverview {
        ImageEngineOverview(
            engines: dto.engines.map { item in
                ImageEngineSummary(
                    id: item.id,
                    label: item.label,
                    available: item.available,
                    reason: item.reason,
                    requiresApiKey: item.requiresApiKey,
                    referenceImages: item.referenceImages,
                    exactSize: item.exactSize,
                    defaultModel: item.defaultModel
                )
            },
            active: ImageEngineActive(engine: dto.active.engine, reason: dto.active.reason),
            usage: ImageEngineUsage(
                date: dto.usage.date,
                total: dto.usage.total,
                byProject: dto.usage.byProject
            ),
            dailyCap: dto.dailyCap
        )
    }

    public static func mapUsageSettings(_ dto: UsageSettingsDTO) -> UsagePreferences {
        UsagePreferences(
            settings: UsagePreferencesPayload(
                timezone: dto.settings.timezone,
                rateLimitWarnPercent: dto.settings.rateLimitWarnPercent,
                budgets: dto.settings.budgets?.map { budget in
                    UsageBudgetPreference(
                        id: budget.id,
                        projectId: budget.projectId,
                        period: budget.period,
                        limitUsd: budget.limitUsd,
                        warnAtPercent: budget.warnAtPercent,
                        enabled: budget.enabled,
                        extraFields: budget.extraFields
                    )
                },
                prices: dto.settings.prices?.map(mapPrice),
                extraFields: dto.settings.extraFields
            ),
            bundledPrices: dto.bundledPrices.map(mapPrice)
        )
    }

    private static func mapPrice(_ dto: UsagePriceDTO) -> UsagePricePreference {
        UsagePricePreference(
            provider: dto.provider,
            model: dto.model,
            inputPerMTok: dto.inputPerMTok,
            outputPerMTok: dto.outputPerMTok,
            cacheReadPerMTok: dto.cacheReadPerMTok,
            cacheWritePerMTok: dto.cacheWritePerMTok,
            extraFields: dto.extraFields
        )
    }

    public static func mapSetupStatus(_ dto: SetupStatusDTO) -> HostSetupStatus {
        HostSetupStatus(
            checkedAt: dto.checkedAt,
            setupCompleted: dto.setupCompleted,
            ready: dto.ready,
            checks: dto.checks.map { check in
                HostSetupCheck(
                    id: check.id,
                    label: check.label,
                    state: check.state,
                    installed: check.installed,
                    version: check.version,
                    executablePath: check.executablePath,
                    loggedIn: check.loggedIn,
                    authMethod: check.authMethod,
                    account: check.account,
                    loginExpiresAt: check.loginExpiresAt,
                    loginDeferredToSession: check.loginDeferredToSession,
                    message: check.message,
                    detail: check.detail,
                    fix: check.fix.map { HostSetupFix(kind: $0.kind, command: $0.command, url: $0.url) },
                    durationMs: check.durationMs,
                    broken: (check.broken ?? []).map {
                        HostSetupBrokenExecutable(
                            path: $0.path,
                            code: $0.code,
                            reason: $0.reason,
                            target: $0.target
                        )
                    }
                )
            },
            warnings: dto.warnings.map { HostSetupWarning(id: $0.id, message: $0.message) }
        )
    }

    public static func mapArchiveReceipt(_ dto: ArchiveReceiptDTO) -> SessionArchiveOutcome {
        SessionArchiveOutcome(
            session: DtoMapper.mapProjectSession(dto.session),
            worktree: SessionWorktreeOutcome(
                status: SessionWorktreeStatus(wire: dto.worktree.status),
                rawStatus: dto.worktree.status,
                reason: dto.worktree.reason,
                message: dto.worktree.message
            ),
            seq: dto.seq
        )
    }

    public static func mapHarnessRun(_ dto: HarnessRunDTO) -> HarnessRunSummary {
        HarnessRunSummary(
            schema: dto.schema,
            runId: dto.runId,
            projectId: dto.projectId,
            provider: dto.provider,
            state: dto.state,
            connected: dto.connected,
            readOnly: dto.readOnly,
            lastObservedAt: dto.lastObservedAt?.date,
            sessionId: dto.sessionId,
            botId: dto.botId,
            domain: dto.domain,
            model: dto.model,
            cardKey: dto.cardKey,
            origin: dto.origin,
            desired: dto.desired
        )
    }

    public static func mapHarnessProgress(_ dto: HarnessProgressDTO) -> HarnessProgressOverview {
        HarnessProgressOverview(
            schema: dto.schema,
            generatedAt: dto.generatedAt,
            runs: dto.runs.map(mapHarnessRun),
            managedRunCount: dto.summary.managedRunCount,
            ok: dto.ok
        )
    }
}
