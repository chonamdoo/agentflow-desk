import AgentFlowAGUI
import AgentFlowDomain
import Foundation

public struct FlexibleTimestamp: Decodable, Sendable {
    public let date: Date?
    public let text: String?

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        if let text = try? container.decode(String.self) {
            self.text = text
            self.date = ConversationPinOrdering.parseTimestamp(text)
            return
        }
        if let millis = try? container.decode(Double.self) {
            self.date = Date(timeIntervalSince1970: millis / 1000.0)
            self.text = nil
            return
        }
        self.date = nil
        self.text = nil
    }
}

public struct PairExchangeRequestDTO: Encodable, Sendable {
    public let code: String
    public let deviceLabel: String
    public let env: String
    /// Base64 X.509 SPKI of this phone's biometric key; omitted when no key exists yet.
    public let biometricPublicKey: String?
}

public struct PairExchangeResponseDTO: Decodable, Sendable {
    public let sessionId: String
    public let sessionToken: String
    public let scope: String
    public let boundHost: String
    public let expiresAt: String
    public let hostId: String
    public let serverVersion: String
}

public struct BotsListResponseDTO: Decodable, Sendable {
    public struct BotItemDTO: Decodable, Sendable {
        public let avatarSeed: String?
        public let botId: String
        public let slug: String
        public let displayName: String
        public let role: String?
        public let state: String?
        public let autonomyLevel: Int?
        public let policyEpoch: Int?
        public let pendingApprovals: Int?
        public let activeRunId: String?
        public let executionMode: String?
        public let writeMode: String?
    }
    public let bots: [BotItemDTO]
}

public struct BotDetailResponseDTO: Decodable, Sendable {
    public struct DeliverableDTO: Decodable, Sendable {
        public let deliverableId: String
        public let runId: String
        public let type: String
        public let artifactSha256: String
        public let sealedSha256: String?
        public let sealedAt: FlexibleTimestamp?
    }

    public struct VerifiedScopeEntryDTO: Decodable, Sendable {
        public let check: String
        public let gitSha: String?
        public let environment: String?
        public let result: String?
    }

    public struct UnverifiedScopeEntryDTO: Decodable, Sendable {
        public let check: String
        public let reason: String?
    }

    public struct ReviewReceiptDTO: Decodable, Sendable {
        public let verifiedScope: [VerifiedScopeEntryDTO]?
        public let unverifiedScope: [UnverifiedScopeEntryDTO]?
    }

    public struct CapabilityDTO: Decodable, Sendable {
        public let botId: String?
        public let capability: String
        public let scopeJson: String?
    }

    enum FlexibleWeekdayToken {
        private struct IgnoredElement: Decodable {
            init(from decoder: Decoder) throws {
                if var unkeyed = try? decoder.unkeyedContainer() {
                    while !unkeyed.isAtEnd {
                        _ = try? unkeyed.decode(IgnoredElement.self)
                    }
                    return
                }
                if let keyed = try? decoder.container(keyedBy: AnyKey.self) {
                    for key in keyed.allKeys {
                        _ = try? keyed.decode(IgnoredElement.self, forKey: key)
                    }
                    return
                }
                let single = try decoder.singleValueContainer()
                if single.decodeNil() { return }
                if (try? single.decode(Bool.self)) != nil { return }
                if (try? single.decode(Double.self)) != nil { return }
                if (try? single.decode(String.self)) != nil { return }
            }

            private struct AnyKey: CodingKey {
                let stringValue: String
                let intValue: Int?
                init?(stringValue: String) { self.stringValue = stringValue; self.intValue = nil }
                init?(intValue: Int) { self.stringValue = String(intValue); self.intValue = intValue }
            }
        }

        static func decode(from container: inout UnkeyedDecodingContainer) -> Int? {
            if let value = try? container.decode(Int.self) {
                guard (0...7).contains(value) else { return nil }
                return value == 7 ? 0 : value
            }
            if let raw = try? container.decode(String.self) {
                let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
                let upper = trimmed.uppercased()
                switch upper {
                case "SUN", "SUNDAY", "일": return 0
                case "MON", "MONDAY", "월": return 1
                case "TUE", "TUESDAY", "화": return 2
                case "WED", "WEDNESDAY", "수": return 3
                case "THU", "THURSDAY", "목": return 4
                case "FRI", "FRIDAY", "금": return 5
                case "SAT", "SATURDAY", "토": return 6
                default:
                    guard let value = Int(trimmed), (0...7).contains(value) else { return nil }
                    return value == 7 ? 0 : value
                }
            }
            _ = try? container.decode(IgnoredElement.self)
            return nil
        }

        static func decodeArray<K: CodingKey>(
            from container: KeyedDecodingContainer<K>,
            forKey key: K
        ) -> [Int]? {
            guard container.contains(key) else { return nil }
            if (try? container.decodeNil(forKey: key)) == true {
                return nil
            }
            guard var array = try? container.nestedUnkeyedContainer(forKey: key) else {
                return nil
            }
            var result: [Int] = []
            while !array.isAtEnd {
                if let dow = decode(from: &array), !result.contains(dow) {
                    result.append(dow)
                }
            }
            return result.sorted()
        }
    }

    public struct RoutineMetaDTO: Decodable, Sendable {
        public let title: String?
        public let name: String?
        public let promptMd: String?
        public let cron: String?
        public let scheduleExpr: String?
        public let scheduleMode: String?
        public let scheduleKind: String?
        public let timeOfDay: String?
        public let daysOfWeek: [Int]?
        public let dayOfMonth: Int?
        public let intervalMinutes: Int?
        public let intervalHours: Int?
        public let timezone: String?
        public let timezoneRule: String?
        public let deepDrill: Bool?
        public let executionMode: String?

        private enum CodingKeys: String, CodingKey {
            case title, name, promptMd, cron, scheduleExpr, scheduleMode, scheduleKind
            case timeOfDay, daysOfWeek, dayOfMonth, intervalMinutes, intervalHours
            case timezone, timezoneRule, deepDrill, executionMode
        }

        public init(from decoder: Decoder) throws {
            let container = try decoder.container(keyedBy: CodingKeys.self)
            title = try container.decodeIfPresent(String.self, forKey: .title)
            name = try container.decodeIfPresent(String.self, forKey: .name)
            promptMd = try container.decodeIfPresent(String.self, forKey: .promptMd)
            cron = try container.decodeIfPresent(String.self, forKey: .cron)
            scheduleExpr = try container.decodeIfPresent(String.self, forKey: .scheduleExpr)
            scheduleMode = try container.decodeIfPresent(String.self, forKey: .scheduleMode)
            scheduleKind = try container.decodeIfPresent(String.self, forKey: .scheduleKind)
            timeOfDay = try container.decodeIfPresent(String.self, forKey: .timeOfDay)
            daysOfWeek = FlexibleWeekdayToken.decodeArray(from: container, forKey: .daysOfWeek)
            dayOfMonth = try container.decodeIfPresent(Int.self, forKey: .dayOfMonth)
            intervalMinutes = try container.decodeIfPresent(Int.self, forKey: .intervalMinutes)
            intervalHours = try container.decodeIfPresent(Int.self, forKey: .intervalHours)
            timezone = try container.decodeIfPresent(String.self, forKey: .timezone)
            timezoneRule = try container.decodeIfPresent(String.self, forKey: .timezoneRule)
            deepDrill = try container.decodeIfPresent(Bool.self, forKey: .deepDrill)
            executionMode = try container.decodeIfPresent(String.self, forKey: .executionMode)
        }
    }

    public struct RoutineDTO: Decodable, Sendable {
        public let routineId: String
        public let botId: String?
        public let botName: String?
        public let title: String?
        public let promptMd: String?
        public let triggerKind: String?
        public let state: String?
        public let paused: Bool?
        public let watchDisabled: Bool?
        public let cron: String?
        public let timeOfDay: String?
        public let daysOfWeek: [Int]?
        public let dayOfMonth: Int?
        public let intervalMinutes: Int?
        public let intervalHours: Int?
        public let timezone: String?
        public let timezoneRule: String?
        public let scheduleMode: String?
        public let scheduleSummary: String?
        public let deepDrill: Bool?
        public let botExecutionMode: String?
        public let nextRunAtMs: Int64?
        public let consecutiveErrors: Int?
        public let needsYouCardId: String?
        public let meta: RoutineMetaDTO?

        private enum CodingKeys: String, CodingKey {
            case routineId, botId, botName, title, promptMd, triggerKind, state, paused
            case watchDisabled, cron, timeOfDay, daysOfWeek, dayOfMonth
            case intervalMinutes, intervalHours, timezone, timezoneRule
            case scheduleMode, scheduleSummary, deepDrill, botExecutionMode
            case nextRunAtMs, consecutiveErrors, needsYouCardId, meta
        }

        public init(from decoder: Decoder) throws {
            let container = try decoder.container(keyedBy: CodingKeys.self)
            routineId = try container.decode(String.self, forKey: .routineId)
            botId = try container.decodeIfPresent(String.self, forKey: .botId)
            botName = try container.decodeIfPresent(String.self, forKey: .botName)
            title = try container.decodeIfPresent(String.self, forKey: .title)
            promptMd = try container.decodeIfPresent(String.self, forKey: .promptMd)
            triggerKind = try container.decodeIfPresent(String.self, forKey: .triggerKind)
            state = try container.decodeIfPresent(String.self, forKey: .state)
            paused = try container.decodeIfPresent(Bool.self, forKey: .paused)
            watchDisabled = try container.decodeIfPresent(Bool.self, forKey: .watchDisabled)
            cron = try container.decodeIfPresent(String.self, forKey: .cron)
            timeOfDay = try container.decodeIfPresent(String.self, forKey: .timeOfDay)
            daysOfWeek = FlexibleWeekdayToken.decodeArray(from: container, forKey: .daysOfWeek)
            dayOfMonth = try container.decodeIfPresent(Int.self, forKey: .dayOfMonth)
            intervalMinutes = try container.decodeIfPresent(Int.self, forKey: .intervalMinutes)
            intervalHours = try container.decodeIfPresent(Int.self, forKey: .intervalHours)
            timezone = try container.decodeIfPresent(String.self, forKey: .timezone)
            timezoneRule = try container.decodeIfPresent(String.self, forKey: .timezoneRule)
            scheduleMode = try container.decodeIfPresent(String.self, forKey: .scheduleMode)
            scheduleSummary = try container.decodeIfPresent(String.self, forKey: .scheduleSummary)
            deepDrill = try container.decodeIfPresent(Bool.self, forKey: .deepDrill)
            botExecutionMode = try container.decodeIfPresent(String.self, forKey: .botExecutionMode)
            nextRunAtMs = try container.decodeIfPresent(Int64.self, forKey: .nextRunAtMs)
            consecutiveErrors = try container.decodeIfPresent(Int.self, forKey: .consecutiveErrors)
            needsYouCardId = try container.decodeIfPresent(String.self, forKey: .needsYouCardId)
            meta = try container.decodeIfPresent(RoutineMetaDTO.self, forKey: .meta)
        }
    }

    public struct ProviderPreference: Decodable, Sendable {
        public let model: String?
    }

    public let providerPreference: ProviderPreference?
    public let bot: BotsListResponseDTO.BotItemDTO?
    public let executionMode: String?
    public let writeMode: String?
    public let capabilities: [CapabilityDTO]?
    public let routines: [RoutineDTO]?
    public let deliverables: [DeliverableDTO]?
    public let reviewReceipt: ReviewReceiptDTO?
}

public struct OutboundSendPreviewDTO: Decodable, Sendable {
    public let connectorId: String
    public let kind: String
    public let accountLabel: String
    public let recipientsOrTarget: [String]
    public let subject: String?
    public let bodyPreview: String
    public let attachmentCount: Int?
    public let attachmentSha256s: [String]?
    public let threadId: String?
    public let payloadSha256: String
}

public struct ApprovalSummaryDTO: Decodable, Sendable {
    public struct AmountDTO: Decodable, Sendable {
        public let minor: Int
        public let currency: String
        public let display: String
    }

    public let tool: String?
    public let target: String?
    public let amount: AmountDTO?
    public let actionClass: String?
    public let sha256: String?
    public let epoch: Int?
    public let botName: String?
    public let createdAt: FlexibleTimestamp?
}

public struct SkillScriptFileDTO: Decodable, Sendable {
    public let relPath: String
    public let sha256: String
    public let bytes: Int64
}

public struct SkillScriptApprovalDTO: Decodable, Sendable {
    public let skillId: String
    public let skillName: String
    public let treeSha256: String
    public let files: [SkillScriptFileDTO]
    public let keptUntil: String?
}

public struct ApprovalsListResponseDTO: Decodable, Sendable {
    public struct ApprovalItemDTO: Decodable, Sendable {
        public let approvalId: String
        public let cardId: String?
        public let botId: String
        public let botName: String?
        public let runId: String
        public let actionId: String?
        public let actionClass: String
        public let title: String?
        public let tool: String?
        public let target: String?
        public let payloadSha256: String?
        public let explanation: String?
        public let reversible: Bool?
        public let tainted: Bool?
        public let policyEpoch: Int?
        public let createdAt: FlexibleTimestamp?
        public let expiresAt: FlexibleTimestamp?
        public let summary: ApprovalSummaryDTO?
        public let sendPreview: OutboundSendPreviewDTO?
        public let skillScript: SkillScriptApprovalDTO?
        public let securityWarning: String?
    }

    public struct NeedsYouCardDTO: Decodable, Sendable {
        public struct DescriptorDTO: Decodable, Sendable {
            public let tool: String?
            public let actionClass: String?
            public let target: String?
        }
        public let cardId: String
        public let approvalId: String
        public let descriptor: DescriptorDTO?
        public let summary: ApprovalSummaryDTO?
        public let sendPreview: OutboundSendPreviewDTO?
        public let source: String?
        public let skillScript: SkillScriptApprovalDTO?
        public let status: String?
        public let botId: String?
        public let botName: String?
        public let runId: String?
        public let actionId: String?
        public let actionClass: String?
        public let payloadSha256: String?
        public let botExplanation: String?
        public let reversible: Bool?
        public let tainted: Bool?
        public let policyEpoch: Int?
        public let createdAt: FlexibleTimestamp?
        public let expiresAt: FlexibleTimestamp?
        public let securityWarning: String?
    }

    public let approvals: [ApprovalItemDTO]
    public let cards: [NeedsYouCardDTO]?
}

public struct IssueTicketRequestDTO: Encodable, Sendable {
    public let approvalId: String
    public let cardId: String?
    public let action: String
    public let payloadSha256: String
    public let policyEpoch: Int
    public let biometricVerified: Bool

    public init(
        approvalId: String,
        cardId: String?,
        action: String,
        payloadSha256: String,
        policyEpoch: Int,
        biometricVerified: Bool
    ) {
        self.approvalId = approvalId
        self.cardId = cardId
        self.action = action
        self.payloadSha256 = payloadSha256
        self.policyEpoch = policyEpoch
        self.biometricVerified = biometricVerified
    }
}

public struct IssueTicketResponseDTO: Decodable, Sendable {
    public let ticket: JsonValue
}

public struct DispatchTicketRequestDTO: Encodable, Sendable {
    public let kind: String
    public let ticket: JsonValue
    /// Owner's denial note; the server only honours it for a `deny` ticket.
    public let reason: String?
    public let biometricChallengeId: String?
    /// Base64 DER ECDSA signature over the challenge's `signingPayload`, made by the hardware key.
    public let biometricSignature: String?

    public init(
        kind: String,
        ticket: JsonValue,
        reason: String? = nil,
        biometricChallengeId: String? = nil,
        biometricSignature: String? = nil
    ) {
        self.kind = kind
        self.ticket = ticket
        self.reason = reason
        self.biometricChallengeId = biometricChallengeId
        self.biometricSignature = biometricSignature
    }
}

public struct BiometricChallengeRequestDTO: Encodable, Sendable {
    public let ticketId: String
}

public struct BiometricChallengeResponseDTO: Decodable, Sendable {
    public let biometricChallengeId: String
    public let signingPayload: String
}

/// The 200 body of biometric-key registration; its content is not used.
public struct BiometricKeyResponseDTO: Decodable, Sendable {}

public struct BiometricKeyRequestDTO: Encodable, Sendable {
    public let publicKey: String
}

public struct GenUiSubmitRequestDTO: Encodable, Sendable {
    public let values: [String: String]
}

public struct GenUiSubmitResponseDTO: Decodable, Sendable {
    public let blockId: String
    public let approvalId: String
    public let cardId: String?
}

public struct MobileDevicesDTO: Decodable, Sendable {
    public struct Device: Decodable, Sendable {
        public let id: String
        public let label: String
        public let scope: String?
        public let lastSeenAt: FlexibleTimestamp?
        public let isCurrent: Bool
        public let biometricKeyRegistered: Bool?
        public let projectIds: [String]?

        enum CodingKeys: String, CodingKey {
            case id, label, scope, biometricKeyRegistered, projectIds
            case lastSeenAt = "last_seen_at"
            case isCurrent = "is_current"
        }
    }

    public struct Push: Decodable, Sendable {
        public let apns: Bool
        public let fcm: Bool
    }

    public let devices: [Device]
    public let push: Push?
}

public struct QuietHoursPayloadDTO: Encodable, Sendable, Equatable {
    public let enabled: Bool
    public let start: String
    public let end: String
    public let timezone: String

    public init(_ schedule: QuietHoursSchedule) {
        self.enabled = schedule.enabled
        self.start = schedule.start
        self.end = schedule.end
        self.timezone = schedule.timezone
    }
}

public struct PushTokenRequestDTO: Encodable, Sendable {
    public let platform: String
    public let token: String
    public let quietHours: QuietHoursPayloadDTO?

    public init(platform: String, token: String, quietHours: QuietHoursSchedule? = nil) {
        self.platform = platform
        self.token = token
        self.quietHours = quietHours.map(QuietHoursPayloadDTO.init)
    }
}

public struct PushTokenResponseDTO: Decodable, Sendable {
    public let registered: Bool
}

public struct HostEnvironmentDTO: Decodable, Sendable {
    public let environmentId: String?
    public let serverVersion: String?
    public let afVersion: String?
}

public struct DispatchTicketResponseDTO: Decodable, Sendable {
    public let dispatched: Bool
    public let kind: String?
    public let ticketId: String?
    public let cardId: String?
    public let approvalId: String?
    public let action: String?
    public let domainEffect: String?
    /// True when the denial note was stored as a rework instruction for the bot run.
    public let reworkInstructionRecorded: Bool?
}

public struct InboxItemDTO: Decodable, Sendable {
    public let id: String
    public let kind: String
    public let status: String
    public let title: String
    public let body: String?
    public let projectId: String?
    public let sessionId: String?
    public let requestId: String?
    public let createdAt: FlexibleTimestamp?
    public let securityWarning: String?
    let data: JsonValue?
    let resolution: JsonValue?

    var runAction: RunActionTarget? {
        let af = resolution?.objectValue?["af"]?.objectValue
        return RunActionMapper.target(af?["body"]?.objectValue, action: af?["action"]?.objectValue)
    }

    var isRunApproval: Bool { resolution?.objectValue?["af"]?.objectValue != nil }
}

public struct RuntimeApprovalResponseDTO: Encodable, Sendable {
    public let kind: String
    public let decision: String
    public let decidedBy: String
    /// Forwarded to the agent with a denial (`RuntimeResponse.message`); nil omits the key.
    public let message: String?
}

public struct ResolveInboxRequestDTO: Encodable, Sendable {
    public let response: RuntimeApprovalResponseDTO
    public let status: String
}

public struct ResolveInboxResponseDTO: Decodable, Sendable {
    public let id: String?
    public let status: String?
}

public struct SessionDiffScopeRequestDTO: Encodable, Sendable {
    public let kind: String
}

public struct SessionDiffResponseDTO: Decodable, Sendable {
    public struct FileDTO: Decodable, Sendable {
        public let path: String
        public let additions: Int
        public let deletions: Int
        public let patch: String?
    }
    public let files: [FileDTO]
    public let riskBriefing: JsonValue?
}

public struct GithubIssuesResponseDTO: Decodable, Sendable {
    public struct IssueDTO: Decodable, Sendable {
        public let projectId: String
        public let number: Int
        public let title: String
        public let state: String
        public let author: String?
        public let sessionIds: [String]?
    }
    public let issues: [IssueDTO]
}

public struct EstopResponseDTO: Decodable, Sendable {
    public let estop: Bool?
    public let active: Bool?
    public let estopEpoch: Int?
    public let reason: String?

    public var isEstopActive: Bool {
        estop ?? active ?? false
    }
}

public struct EstopEngageRequestDTO: Encodable, Sendable {
    public let active: Bool
    public let reason: String
}

public struct EstopReleaseRequestDTO: Encodable, Sendable {
    public let active: Bool
    public let reason: String?
    public let biometricChallengeId: String
    public let biometricSignature: String
}

public struct SnapshotResponseDTO: Decodable, Sendable {
    public struct ProjectDTO: Decodable, Sendable {
        public let id: String
        public let name: String
        public let path: String
        public let defaultProvider: String?
        public let defaultModel: String?
        public let archivedAt: String?
        let pinned: Bool?
        let isGitRepo: Bool?
        let defaultBranch: String?
        let defaultEffort: String?
        let autonomy: String?
        let github: JsonValue?
        let projectMode: String?
        let codeScopeGlobs: [String]?
    }

    public struct SessionDTO: Decodable, Sendable {
        public let id: String
        public let projectId: String?
        public let title: String?
        public let purpose: String?
        public let status: String?
        public let role: String?
        public let provider: String?
        public let accountId: String?
        public let model: String?
        public let effort: String?
        public let serviceTier: String?
        public let archivedAt: String?
        public let pinnedAt: String?
        public let updatedAt: FlexibleTimestamp?
        public let createdAt: FlexibleTimestamp?
        public let afRun: String?
        public let afRunSnake: String?
        public let forkedFrom: JsonValue?
        public let parentSessionId: String?
        public let autonomy: String?
        public let effectiveAutonomy: String?
        public let limitResume: JsonValue?
        public let sessionMode: String?
        public let hostLoginInUse: Bool?
        public let contextHandoff: SessionContextHandoff?

        public var forkKind: String? {
            let raw = forkedFrom?.objectValue?["kind"]?.stringValue?
                .trimmingCharacters(in: .whitespacesAndNewlines)
            return (raw?.isEmpty == false) ? raw : nil
        }

        public var isSideChat: Bool {
            forkKind == "side_chat"
        }

        public var isWorkTask: Bool {
            PmWorkTasksContract.isWorkTaskPurpose(purpose)
        }

        public var sideChatParentSessionId: String? {
            guard isSideChat else { return nil }
            let raw = (forkedFrom?.objectValue?["sessionId"]?.stringValue
                ?? forkedFrom?.objectValue?["session_id"]?.stringValue)?
                .trimmingCharacters(in: .whitespacesAndNewlines)
            return (raw?.isEmpty == false) ? raw : nil
        }

        public init(
            id: String,
            projectId: String?,
            title: String?,
            purpose: String?,
            status: String?,
            role: String?,
            provider: String?,
            accountId: String? = nil,
            model: String?,
            effort: String? = nil,
            serviceTier: String? = nil,
            archivedAt: String?,
            pinnedAt: String? = nil,
            updatedAt: FlexibleTimestamp?,
            createdAt: FlexibleTimestamp?,
            afRun: String?,
            afRunSnake: String?,
            forkedFrom: JsonValue? = nil,
            parentSessionId: String? = nil,
            autonomy: String? = nil,
            effectiveAutonomy: String? = nil,
            limitResume: JsonValue? = nil,
            sessionMode: String? = nil,
            hostLoginInUse: Bool? = nil,
            contextHandoff: SessionContextHandoff? = nil
        ) {
            self.autonomy = autonomy
            self.effectiveAutonomy = effectiveAutonomy
            self.limitResume = limitResume
            self.sessionMode = sessionMode
            self.hostLoginInUse = hostLoginInUse == true ? true : nil
            self.contextHandoff = contextHandoff
            self.parentSessionId = parentSessionId
            self.id = id
            self.projectId = projectId
            self.title = title
            self.purpose = purpose
            self.status = status
            self.role = role
            self.provider = provider
            self.accountId = accountId
            self.model = model
            self.effort = effort
            self.serviceTier = serviceTier
            self.archivedAt = archivedAt
            self.pinnedAt = pinnedAt
            self.updatedAt = updatedAt
            self.createdAt = createdAt
            self.afRun = afRun
            self.afRunSnake = afRunSnake
            self.forkedFrom = forkedFrom
        }

        private enum CodingKeys: String, CodingKey {
            case id, projectId, title, purpose, status, role, provider, accountId, model, effort, serviceTier, archivedAt, pinnedAt, updatedAt, createdAt
            case afRun
            case afRunSnake = "af_run"
            case forkedFrom, parentSessionId
            case autonomy, effectiveAutonomy, limitResume, sessionMode
            case hostLoginInUse, contextHandoff
        }

        public init(from decoder: Decoder) throws {
            let container = try decoder.container(keyedBy: CodingKeys.self)
            let rawHostLogin = try? container.decode(Bool.self, forKey: .hostLoginInUse)
            let rawContextHandoff = try? container.decodeIfPresent(SessionContextHandoff.self, forKey: .contextHandoff)
            self.init(
                id: try container.decode(String.self, forKey: .id),
                projectId: try container.decodeIfPresent(String.self, forKey: .projectId),
                title: try container.decodeIfPresent(String.self, forKey: .title),
                purpose: try container.decodeIfPresent(String.self, forKey: .purpose),
                status: try container.decodeIfPresent(String.self, forKey: .status),
                role: try container.decodeIfPresent(String.self, forKey: .role),
                provider: try container.decodeIfPresent(String.self, forKey: .provider),
                accountId: try container.decodeIfPresent(String.self, forKey: .accountId),
                model: try container.decodeIfPresent(String.self, forKey: .model),
                effort: try container.decodeIfPresent(String.self, forKey: .effort),
                serviceTier: try container.decodeIfPresent(String.self, forKey: .serviceTier),
                archivedAt: try container.decodeIfPresent(String.self, forKey: .archivedAt),
                pinnedAt: try container.decodeIfPresent(String.self, forKey: .pinnedAt),
                updatedAt: try container.decodeIfPresent(FlexibleTimestamp.self, forKey: .updatedAt),
                createdAt: try container.decodeIfPresent(FlexibleTimestamp.self, forKey: .createdAt),
                afRun: try container.decodeIfPresent(String.self, forKey: .afRun),
                afRunSnake: try container.decodeIfPresent(String.self, forKey: .afRunSnake),
                forkedFrom: try container.decodeIfPresent(JsonValue.self, forKey: .forkedFrom),
                parentSessionId: try container.decodeIfPresent(String.self, forKey: .parentSessionId),
                autonomy: try container.decodeIfPresent(String.self, forKey: .autonomy),
                effectiveAutonomy: try container.decodeIfPresent(String.self, forKey: .effectiveAutonomy),
                limitResume: try container.decodeIfPresent(JsonValue.self, forKey: .limitResume),
                sessionMode: try container.decodeIfPresent(String.self, forKey: .sessionMode),
                hostLoginInUse: rawHostLogin == true ? true : nil,
                contextHandoff: rawContextHandoff
            )
        }
    }

    public struct CapabilitiesEnvelopeDTO: Decodable, Sendable {
        public struct ItemDTO: Decodable, Sendable {
            public let state: String?
            public let reason: String?
        }

        public let schema: Int?
        public let items: [String: ItemDTO]?
    }

    public let projects: [ProjectDTO]?
    public let sessions: [SessionDTO]?
    public let af: AfStateDTO?
    public let settings: DeskSettingsDTO?
    public let capabilities: CapabilitiesEnvelopeDTO?
    public let providers: [ProviderDescriptorDTO]?
}

public struct SessionItemDTO: Decodable, Sendable {
    public let sessionId: String?
    public let threadId: String?
    public let turnId: String?
    public let position: Int?
    public let item: JsonValue?
    public let createdAt: FlexibleTimestamp?
    public let updatedAt: FlexibleTimestamp?
    var genuiSource = GenuiBlocksSource.decoded

    enum GenuiBlocksSource: Sendable {
        case decoded
        case response(String?)
    }

    private enum CodingKeys: String, CodingKey {
        case sessionId, threadId, turnId, position, item, createdAt, updatedAt
    }
}

public struct SessionTurnDTO: Decodable, Sendable {
    public let id: String?
    public let status: String?
    public let kind: String?
    public let stopReason: String?
    public let threadId: String?
    public let startedAt: FlexibleTimestamp?
    public let completedAt: FlexibleTimestamp?
    public let error: JsonValue?

    public init(
        id: String? = nil,
        status: String? = nil,
        kind: String? = nil,
        stopReason: String? = nil,
        threadId: String? = nil,
        startedAt: FlexibleTimestamp? = nil,
        completedAt: FlexibleTimestamp? = nil,
        error: JsonValue? = nil
    ) {
        self.error = error
        self.id = id
        self.status = status
        self.kind = kind
        self.stopReason = stopReason
        self.threadId = threadId
        self.startedAt = startedAt
        self.completedAt = completedAt
    }

    private var normalizedStatus: String {
        status?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
    }

    static func activeTurnId(in turns: [SessionTurnDTO]) -> String? {
        turns.last { ["running", "starting"].contains($0.normalizedStatus) }?.id
    }

    static func activeStart(in turns: [SessionTurnDTO]) -> Date? {
        let indexed = Array(turns.enumerated())
        return indexed.filter { ["running", "starting"].contains($0.element.normalizedStatus) }.compactMap { runningIndex, running -> Date? in
            guard let started = running.startedAt?.date else { return nil }
            let previousEnds = indexed.filter { candidateIndex, candidate in
                guard candidate.threadId == running.threadId,
                      !["running", "starting", "queued", "cancelled", "canceled"].contains(candidate.normalizedStatus),
                      candidateIndex < runningIndex else {
                    return false
                }
                if let candidateStart = candidate.startedAt?.date, candidateStart > started {
                    return false
                }
                return true
            }.compactMap { $0.element.completedAt?.date }
            return previousEnds.reduce(started, max)
        }.min()
    }
}

public struct QueuedMessageDTO: Decodable, Sendable {
    public let id: String
    public let sessionId: String?
    public let turnId: String?
    public let input: JsonValue?
    public let sender: String?
    public let createdAt: FlexibleTimestamp?
    public let editable: Bool?
    public let state: String?

    public init(
        id: String,
        sessionId: String?,
        turnId: String? = nil,
        input: JsonValue?,
        sender: String?,
        createdAt: FlexibleTimestamp?,
        editable: Bool?,
        state: String? = nil
    ) {
        self.id = id
        self.sessionId = sessionId
        self.turnId = turnId
        self.input = input
        self.sender = sender
        self.createdAt = createdAt
        self.editable = editable
        self.state = state
    }
}

public struct QueueMutationResponseDTO: Decodable, Sendable {
    public let ok: Bool?
    public let messages: [QueuedMessageDTO]?
}
public struct SessionDetailResponseDTO: Decodable, Sendable {
    public let session: SnapshotResponseDTO.SessionDTO?
    public let items: [SessionItemDTO]?
    public let turns: [SessionTurnDTO]?
    public let queuedMessages: [QueuedMessageDTO]?
    public let activeTodoPlan: ActiveTodoPlan?
    public let turnTiming: JsonValue?
    public let workTasks: PmWorkTasksView?
    public let hasMoreTurns: Bool?
    public let earlierTurns: Int?

    private enum CodingKeys: String, CodingKey {
        case session
        case items
        case turns
        case queuedMessages
        case activeTodoPlan
        case turnTiming
        case workTasks
        case hasMoreTurns
        case earlierTurns
    }

    public init(
        session: SnapshotResponseDTO.SessionDTO?,
        items: [SessionItemDTO]?,
        turns: [SessionTurnDTO]? = nil,
        queuedMessages: [QueuedMessageDTO]?,
        activeTodoPlan: ActiveTodoPlan? = nil,
        turnTiming: JsonValue? = nil,
        workTasks: PmWorkTasksView? = nil,
        hasMoreTurns: Bool? = nil,
        earlierTurns: Int? = nil
    ) {
        self.turnTiming = turnTiming
        self.session = session
        self.items = items
        self.turns = turns
        self.queuedMessages = queuedMessages
        self.activeTodoPlan = activeTodoPlan
        self.workTasks = workTasks
        self.hasMoreTurns = hasMoreTurns
        self.earlierTurns = earlierTurns
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.session = try container.decodeIfPresent(SnapshotResponseDTO.SessionDTO.self, forKey: .session)
        self.items = try container.decodeIfPresent([SessionItemDTO].self, forKey: .items)
        self.turns = try container.decodeIfPresent([SessionTurnDTO].self, forKey: .turns)
        self.queuedMessages = try container.decodeIfPresent([QueuedMessageDTO].self, forKey: .queuedMessages)
        do {
            self.activeTodoPlan = try container.decodeIfPresent(ActiveTodoPlan.self, forKey: .activeTodoPlan)
        } catch {
            self.activeTodoPlan = nil
        }
        self.turnTiming = try container.decodeIfPresent(JsonValue.self, forKey: .turnTiming)
        do {
            self.workTasks = try container.decodeIfPresent(PmWorkTasksView.self, forKey: .workTasks)
        } catch {
            self.workTasks = nil
        }
        self.hasMoreTurns = try container.decodeIfPresent(Bool.self, forKey: .hasMoreTurns)
        self.earlierTurns = try container.decodeIfPresent(Int.self, forKey: .earlierTurns)
    }

    static func isolatingGenuiBlocks(
        in data: Data, decode: (Data) throws -> SessionDetailResponseDTO
    ) rethrows -> SessionDetailResponseDTO {
        let stored = GenUiActivityMapper.storedBlocks(inSessionDetail: data)
        return try decode(stored?.envelope ?? data).keepingGenuiSources(stored?.sources ?? [])
    }

    func keepingGenuiSources(_ sources: [String?]) -> SessionDetailResponseDTO {
        guard var items, items.contains(where: { $0.item?.objectValue?["genuiBlocks"] != nil }) else { return self }
        let isAligned = sources.count == items.count
        for index in items.indices { items[index].genuiSource = .response(isAligned ? sources[index] : nil) }
        return SessionDetailResponseDTO(
            session: session,
            items: items,
            turns: turns,
            queuedMessages: queuedMessages,
            activeTodoPlan: activeTodoPlan,
            turnTiming: turnTiming,
            workTasks: workTasks,
            hasMoreTurns: hasMoreTurns,
            earlierTurns: earlierTurns
        )
    }
}

public struct ChatAttachmentUploadDTO: Codable, Sendable {
    public let name: String
    public let mimeType: String
    public let dataBase64: String

    public init(_ draft: ChatAttachmentDraft) {
        self.name = draft.name
        self.mimeType = draft.mimeType
        self.dataBase64 = draft.dataBase64
    }
}

public struct SendSessionMessageRequestDTO: Encodable, Sendable {
    public struct InputDTO: Encodable, Sendable {
        public let text: String
        public let attachments: [ChatAttachmentUploadDTO]?
    }
    public let input: InputDTO
    public let whenBusy: String

    let modelSelection: ComposerSelectionDTO?
    public let materialRef: MaterialRef?
    public let quoteRefs: [QuoteRef]?
    public let excludeMemoryIds: [String]?
    public let clientMessageId: String?

    public init(
        text: String,
        whenBusy: String = "queue",
        model: ComposerModel? = nil,
        attachments: [ChatAttachmentDraft] = [],
        materialRef: MaterialRef? = nil,
        quoteRefs: [QuoteRef]? = nil,
        excludeMemoryIds: [String]? = nil,
        clientMessageId: String? = nil
    ) {
        self.modelSelection = model.flatMap(ComposerSelectionDTO.init)
        let encodedAttachments = attachments.isEmpty ? nil : attachments.map(ChatAttachmentUploadDTO.init)
        self.input = InputDTO(text: text, attachments: encodedAttachments)
        self.whenBusy = whenBusy
        self.materialRef = materialRef
        self.quoteRefs = quoteRefs?.isEmpty == false ? quoteRefs : nil
        self.excludeMemoryIds = excludeMemoryIds?.isEmpty == false ? excludeMemoryIds : nil
        let trimmedClientMessageId = clientMessageId?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.clientMessageId = trimmedClientMessageId?.isEmpty == false ? trimmedClientMessageId : nil
    }
}

public struct CreateSessionRequestDTO: Encodable, Sendable {
    public let projectId: String?
    public let input: SendSessionMessageRequestDTO.InputDTO?
    public let title: String?
    public let role: String?
    let modelSelection: ComposerSelectionDTO?
    public let materialRef: MaterialRef?
    public let issue: SessionIssueLink?
    public let workKey: String?

    public init(input: CreateSessionInput) {
        self.projectId = input.projectId
        self.title = input.title
        self.role = input.role
        self.modelSelection = input.model.flatMap { $0.isDefaultReset ? nil : ComposerSelectionDTO($0) }
        self.materialRef = input.materialRef
        self.issue = input.issue.flatMap { ($0.number > 0 && !$0.repo.isEmpty) ? $0 : nil }
        let trimmedWorkKey = input.workKey?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.workKey = trimmedWorkKey?.isEmpty == false ? trimmedWorkKey : nil
        let hasText = input.text?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false
        if hasText || !input.attachments.isEmpty {
            let encodedAttachments = input.attachments.isEmpty ? nil : input.attachments.map(ChatAttachmentUploadDTO.init)
            self.input = SendSessionMessageRequestDTO.InputDTO(
                text: input.text ?? "",
                attachments: encodedAttachments
            )
        } else {
            self.input = nil
        }
    }
}

public struct CreateSessionResponseDTO: Decodable, Sendable {
    public let status: String?
    public let sessionId: String?
    public let session: SnapshotResponseDTO.SessionDTO?
}

public struct SendSessionMessageResponseDTO: Decodable, Sendable {
    public let ok: Bool?
    public let sessionId: String?
    public let status: String?
    public let turnId: String?
    public let plannedMemoryIds: [String]?
    public let duplicate: Bool?
}

private struct ResilientComposerModelElement: Decodable {
    enum Parsed {
        case valid(ComposerModel)
        case dropped(accountId: String?, provider: String?, model: String?)
    }

    let parsed: Parsed

    private enum FallbackKeys: String, CodingKey {
        case accountId
        case provider
        case model
    }

    init(from decoder: Decoder) throws {
        if let decoded = try? ComposerModel(from: decoder),
           !decoded.accountId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
           !decoded.provider.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
           !decoded.model.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
           !decoded.label.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            self.parsed = .valid(decoded)
            return
        }
        if let container = try? decoder.container(keyedBy: FallbackKeys.self) {
            let accountId = (try? container.decodeIfPresent(String.self, forKey: .accountId))?
                .trimmingCharacters(in: .whitespacesAndNewlines)
            let provider = (try? container.decodeIfPresent(String.self, forKey: .provider))?
                .trimmingCharacters(in: .whitespacesAndNewlines)
            let model = (try? container.decodeIfPresent(String.self, forKey: .model))?
                .trimmingCharacters(in: .whitespacesAndNewlines)
            self.parsed = .dropped(
                accountId: accountId?.isEmpty == false ? accountId : nil,
                provider: provider?.isEmpty == false ? provider : nil,
                model: model?.isEmpty == false ? model : nil
            )
            return
        }
        _ = try? decoder.singleValueContainer()
        self.parsed = .dropped(accountId: nil, provider: nil, model: nil)
    }
}

struct ComposerCatalogDTO: Decodable {
    let models: [ComposerModel]
    let omitted: ComposerOmittedModelsInfo?

    private enum CodingKeys: String, CodingKey {
        case models
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        var arrayContainer = try container.nestedUnkeyedContainer(forKey: .models)
        var decodedModels: [ComposerModel] = []
        var byProvider: [String: Int] = [:]
        var unattributedCount = 0
        var seenDroppedKeys: Set<String> = []
        var index = 0
        while !arrayContainer.isAtEnd {
            let element = try arrayContainer.decode(ResilientComposerModelElement.self)
            switch element.parsed {
            case .valid(let model):
                decodedModels.append(model)
            case .dropped(let accountId, let provider, let model):
                let cleanAccount = accountId?.lowercased() ?? ""
                let cleanProvider = provider?.lowercased() ?? ""
                let cleanModel = model?.lowercased() ?? ""
                let dedupKey = (cleanAccount.isEmpty && cleanProvider.isEmpty && cleanModel.isEmpty)
                    ? "#\(index)"
                    : "\(cleanAccount):\(cleanProvider):\(cleanModel)"
                if seenDroppedKeys.insert(dedupKey).inserted {
                    if cleanProvider.isEmpty {
                        unattributedCount += 1
                    } else {
                        byProvider[cleanProvider, default: 0] += 1
                    }
                }
            }
            index += 1
        }
        self.models = decodedModels
        let totalDropped = byProvider.values.reduce(0, +) + unattributedCount
        if totalDropped > 0 {
            self.omitted = ComposerOmittedModelsInfo(
                count: totalDropped,
                byProvider: byProvider,
                unattributedCount: unattributedCount,
                reason: ComposerOmittedModelsInfo.unreadableReasonKo
            )
        } else {
            self.omitted = nil
        }
    }

    var catalog: ComposerModelCatalog {
        ComposerModelCatalog(models: models, omitted: omitted)
    }
}

public struct ComposerSelectionDTO: Encodable, Sendable {
    let accountId: String?
    let provider: String?
    let model: String
    let effort: String?
    let clearEffort: Bool
    let serviceTier: String?
    let clearServiceTier: Bool

    private enum CodingKeys: String, CodingKey {
        case accountId
        case provider
        case model
        case effort
        case serviceTier
    }

    init?(_ selected: ComposerModel) {
        if selected.isDefaultReset {
            let trimmedProvider = selected.provider.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !trimmedProvider.isEmpty else { return nil }
            accountId = nil
            provider = trimmedProvider
            model = ComposerModel.defaultModelId
            effort = nil
            clearEffort = false
            serviceTier = nil
            clearServiceTier = false
            return
        }
        accountId = selected.accountId
        provider = nil
        model = selected.model
        let normalized = selected.effort?
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        effort = (normalized?.isEmpty == false) ? normalized : nil
        clearEffort = selected.clearEffort
        let normalizedTier = ModelServiceTier.normalizedSelectedId(selected.serviceTier)
        serviceTier = normalizedTier.flatMap { candidate in
            selected.serviceTiers.contains(where: { $0.matchesId(candidate) }) ? candidate : nil
        }
        clearServiceTier = selected.clearServiceTier && serviceTier == nil
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        if let accountId {
            try container.encode(accountId, forKey: .accountId)
        }
        if let provider {
            try container.encode(provider, forKey: .provider)
        }
        try container.encode(model, forKey: .model)
        if let effort {
            try container.encode(effort, forKey: .effort)
        } else if clearEffort {
            try container.encodeNil(forKey: .effort)
        }
        if let serviceTier {
            try container.encode(serviceTier, forKey: .serviceTier)
        } else if clearServiceTier {
            try container.encodeNil(forKey: .serviceTier)
        }
    }
}

struct BotChatRequest: Encodable {
    let content: String
    let conversationId: String?
    let clientMessageId: String
    let modelSelection: ComposerSelectionDTO?
    let attachments: [ChatAttachmentUploadDTO]?
    let deepDrill: Bool?
    let materialRef: MaterialRef?
}

struct BotChatReceipt: Decodable {
    let conversationId: String?
    let userMessage: BotChatMessageDTO?
    let assistantMessage: BotChatMessageDTO?
}

enum DtoMapper {
    static func mapBot(
        _ dto: BotsListResponseDTO.BotItemDTO,
        fallbackExecutionMode: String? = nil,
        fallbackWriteMode: String? = nil
    ) -> BotSummary {
        let rawState = (dto.state ?? "IDLE").uppercased()
        let characterState = BotCharacterState(rawValue: rawState) ?? (rawState == "RUNNING" ? .working : .idle)
        let cardState = CardState(rawValue: rawState) ?? (rawState == "RUNNING" ? .working : .idle)
        let rawWriteMode = (dto.writeMode ?? fallbackWriteMode)?.trimmingCharacters(in: .whitespacesAndNewlines)
        let resolvedWriteMode = (rawWriteMode?.isEmpty == false) ? rawWriteMode : nil
        return BotSummary(
            id: dto.botId,
            slug: dto.slug,
            displayName: dto.displayName,
            role: dto.role ?? "general",
            state: characterState,
            serverState: dto.state,
            cardState: cardState,
            autonomyLevel: dto.autonomyLevel ?? 1,
            policyEpoch: dto.policyEpoch ?? 1,
            pendingApprovals: dto.pendingApprovals ?? 0,
            activeRunId: dto.activeRunId,
            avatarPreset: BotProfilePreset(seed: dto.avatarSeed),
            executionMode: BotExecutionMode(rawOptional: dto.executionMode ?? fallbackExecutionMode),
            writeMode: resolvedWriteMode
        )
    }

    static func mapApproval(
        _ dto: ApprovalsListResponseDTO.ApprovalItemDTO,
        card: ApprovalsListResponseDTO.NeedsYouCardDTO? = nil,
        previewWire: String? = nil,
        awaitingSend: Bool = false
    ) -> ApprovalRequest {
        let createdAt = dto.createdAt?.date ?? Date()
        let expiresAt = dto.expiresAt?.date ?? createdAt.addingTimeInterval(300)
        let actionClass = ActionClass(rawValue: dto.actionClass) ?? .writeExternal
        let skillScript = (dto.skillScript ?? card?.skillScript).map(mapSkillScript)
        let authorityTool = dto.tool ?? dto.summary?.tool ?? card?.descriptor?.tool ?? card?.summary?.tool ?? actionClass.rawValue
        let rawExplanation = dto.explanation
        let explanation = rawExplanation ?? "Pending human review."
        let isPlanApproval = PlanApprovalValidator.isPlanTool(authorityTool) || PlanApprovalValidator.isPlanTitle(dto.title)
        let isEmptyPlan = !PlanApprovalValidator.canApprovePlan(isPlanApproval: isPlanApproval, rawToolInput: rawExplanation)
        return ApprovalRequest(
            id: dto.approvalId,
            cardId: dto.cardId ?? card?.cardId,
            source: .botApproval,
            botId: dto.botId,
            botName: dto.botName ?? dto.botId,
            runId: dto.runId,
            actionId: dto.actionId ?? dto.approvalId,
            actionClass: actionClass,
            title: dto.title ?? (skillScript != nil ? "스크립트가 든 스킬을 쓸까요?" : "Approve \(actionClass.rawValue)"),
            authorityTool: authorityTool,
            authorityTarget: dto.target ?? dto.summary?.target ?? card?.descriptor?.target ?? card?.summary?.target ?? dto.runId,
            payloadSha256: dto.payloadSha256 ?? "unverified",
            botExplanation: explanation,
            reversible: dto.reversible ?? false,
            tainted: dto.tainted ?? false,
            policyEpoch: dto.policyEpoch ?? 1,
            createdAt: createdAt,
            expiresAt: expiresAt,
            summary: mapSummary(dto.summary ?? card?.summary),
            sendPreview: (dto.sendPreview ?? card?.sendPreview).map { mapSendPreview($0, wireJson: previewWire) },
            skillScript: skillScript,
            awaitingSend: awaitingSend,
            securityWarning: dto.securityWarning ?? card?.securityWarning,
            isPlanApproval: isPlanApproval,
            isEmptyPlanApproval: isEmptyPlan
        )
    }

    static func mapSkillScript(_ dto: SkillScriptApprovalDTO) -> SkillScriptApproval {
        SkillScriptApproval(
            skillId: dto.skillId,
            skillName: dto.skillName,
            treeSha256: dto.treeSha256,
            files: dto.files.map { SkillScriptFile(relPath: $0.relPath, sha256: $0.sha256, bytes: $0.bytes) },
            keptUntil: dto.keptUntil
        )
    }

    static func mapSendPreview(_ dto: OutboundSendPreviewDTO, wireJson: String? = nil) -> OutboundSendPreview {
        OutboundSendPreview(
            connectorId: dto.connectorId,
            kind: dto.kind,
            accountLabel: dto.accountLabel,
            recipientsOrTarget: dto.recipientsOrTarget,
            subject: dto.subject,
            bodyPreview: dto.bodyPreview,
            attachmentCount: dto.attachmentCount ?? (dto.attachmentSha256s?.count ?? 0),
            attachmentSha256s: dto.attachmentSha256s ?? [],
            threadId: dto.threadId,
            payloadSha256: dto.payloadSha256,
            wireJson: wireJson
        )
    }

    /// A summary the server sent incompletely is dropped, not completed with guesses.
    static func mapSummary(_ dto: ApprovalSummaryDTO?) -> ApprovalSummary? {
        guard let dto,
              let rawClass = dto.actionClass, let actionClass = ActionClass(rawValue: rawClass),
              let sha = dto.sha256, let epoch = dto.epoch,
              let botName = dto.botName, let createdAt = dto.createdAt?.date else { return nil }
        return ApprovalSummary(
            tool: dto.tool,
            target: dto.target,
            amount: dto.amount.map { ApprovalAmount(minor: $0.minor, currency: $0.currency, display: $0.display) },
            actionClass: actionClass,
            sha256: sha,
            epoch: epoch,
            botName: botName,
            createdAt: createdAt
        )
    }

    static func mapInboxApproval(_ dto: InboxItemDTO) -> ApprovalRequest {
        let createdAt = dto.createdAt?.date ?? Date()
        let rawSessionId = dto.sessionId?.trimmingCharacters(in: .whitespacesAndNewlines)
        let inboxSessionId = (rawSessionId?.isEmpty == false) ? rawSessionId : nil
        let rawRequestId = dto.requestId?.trimmingCharacters(in: .whitespacesAndNewlines)
        let inboxRequestId = (rawRequestId?.isEmpty == false) ? rawRequestId : nil
        let dataObj = dto.data?.objectValue
        let dataWarning = dataObj?["securityWarning"]?.stringValue
        let dataToolName = dataObj?["toolName"]?.stringValue ?? dataObj?["tool_name"]?.stringValue
        let dataAction = dataObj?["action"]?.stringValue
        let isPlanApproval = PlanApprovalValidator.isPlanTool(dataToolName)
            || dataAction?.caseInsensitiveCompare("plan") == .orderedSame
            || PlanApprovalValidator.isPlanTitle(dto.title)
        let planInputCandidate: String? = {
            if let toolInput = dataObj?["toolInput"] ?? dataObj?["tool_input"],
               let encoded = try? JSONEncoder().encode(toolInput) {
                return String(decoding: encoded, as: UTF8.self)
            }
            return dto.body
        }()
        let isEmptyPlan = !PlanApprovalValidator.canApprovePlan(isPlanApproval: isPlanApproval, rawToolInput: planInputCandidate)
        return ApprovalRequest(
            id: dto.id,
            cardId: nil,
            source: .decisionInbox,
            botId: dto.projectId ?? "desk",
            botName: "Nara Inbox",
            runId: inboxSessionId ?? dto.id,
            actionId: inboxRequestId ?? dto.id,
            actionClass: .writeLocal,
            title: dto.title,
            authorityTool: dataToolName ?? "inbox.approval",
            authorityTarget: inboxSessionId ?? dto.projectId ?? dto.id,
            payloadSha256: inboxRequestId ?? dto.id,
            botExplanation: dto.body ?? dto.title,
            reversible: true,
            tainted: false,
            policyEpoch: 1,
            createdAt: createdAt,
            expiresAt: createdAt.addingTimeInterval(3600),
            runAction: dto.runAction,
            needsRunScreen: dto.isRunApproval && dto.runAction == nil,
            inboxSessionId: inboxSessionId,
            inboxRequestId: inboxRequestId,
            inboxKind: dto.kind,
            securityWarning: dto.securityWarning ?? dataWarning,
            isPlanApproval: isPlanApproval,
            isEmptyPlanApproval: isEmptyPlan
        )
    }

    static func mapDeliverables(_ dto: BotDetailResponseDTO) -> [DeliverableReceipt] {
        let verifiedEntries = dto.reviewReceipt?.verifiedScope ?? []
        let unverifiedEntries = dto.reviewReceipt?.unverifiedScope ?? []

        return (dto.deliverables ?? []).map { item in
            let deliverableCheck = "deliverable:\(item.deliverableId)"
            let matchingGitSha = verifiedEntries.first {
                $0.check == deliverableCheck
            }?.gitSha
            let verifiedChecks = verifiedEntries
                .filter { !$0.check.hasPrefix("deliverable:") || $0.check == deliverableCheck }
                .map { entry in
                    if let result = entry.result {
                        return "\(entry.check): \(result)"
                    }
                    return entry.check
                }
            let unverifiedChecks = unverifiedEntries
                .filter { !$0.check.hasPrefix("deliverable:") || $0.check == deliverableCheck }
                .map { entry in
                    if let reason = entry.reason {
                        return "\(entry.check): \(reason)"
                    }
                    return entry.check
                }

            return DeliverableReceipt(
                id: item.deliverableId,
                runId: item.runId,
                type: item.type,
                artifactSha256: item.artifactSha256,
                sealedSha256: item.sealedSha256,
                gitSha: matchingGitSha,
                verifiedChecks: verifiedChecks,
                unverifiedChecks: unverifiedChecks,
                sealedAt: item.sealedAt?.date
            )
        }
    }

    static func mapDiffFiles(_ dto: SessionDiffResponseDTO) -> [DiffFile] {
        dto.files.map { file in
            DiffFile(
                path: file.path,
                additions: file.additions,
                deletions: file.deletions,
                lines: parseUnifiedPatch(file.patch ?? "", path: file.path)
            )
        }
    }

    static func mapIssues(_ dto: GithubIssuesResponseDTO) -> [IssueSummary] {
        dto.issues.map { item in
            let state: CardState
            if item.state.lowercased() == "closed" {
                state = .merged
            } else if let sessions = item.sessionIds, !sessions.isEmpty {
                state = .working
            } else {
                state = .idle
            }
            return IssueSummary(
                id: "\(item.projectId)#\(item.number)",
                projectId: item.projectId,
                number: item.number,
                title: item.title,
                cardState: state,
                assignee: item.author
            )
        }
    }

    static func parseUnifiedPatch(_ patch: String, path: String) -> [DiffHunkLine] {
        guard !patch.isEmpty else { return [] }
        var lines: [DiffHunkLine] = []
        var oldLine = 0
        var newLine = 0
        var lineIndex = 0

        for rawLine in patch.split(separator: "\n", omittingEmptySubsequences: false) {
            let line = String(rawLine)
            if line.hasPrefix("diff --git") || line.hasPrefix("index ")
                || line.hasPrefix("--- ") || line.hasPrefix("+++ ") {
                continue
            }
            if line.hasPrefix("@@ ") {
                if let parsed = parseHunkHeader(line) {
                    oldLine = parsed.oldStart
                    newLine = parsed.newStart
                }
                continue
            }
            lineIndex += 1
            if line.hasPrefix("+") {
                lines.append(
                    DiffHunkLine(
                        id: "\(path):\(lineIndex)",
                        oldLine: nil,
                        newLine: newLine,
                        kind: .addition,
                        text: String(line.dropFirst())
                    )
                )
                newLine += 1
            } else if line.hasPrefix("-") {
                lines.append(
                    DiffHunkLine(
                        id: "\(path):\(lineIndex)",
                        oldLine: oldLine,
                        newLine: nil,
                        kind: .deletion,
                        text: String(line.dropFirst())
                    )
                )
                oldLine += 1
            } else {
                let text = line.hasPrefix(" ") ? String(line.dropFirst()) : line
                lines.append(
                    DiffHunkLine(
                        id: "\(path):\(lineIndex)",
                        oldLine: oldLine,
                        newLine: newLine,
                        kind: .context,
                        text: text
                    )
                )
                oldLine += 1
                newLine += 1
            }
        }
        return lines
    }

    private static func parseHunkHeader(_ header: String) -> (oldStart: Int, newStart: Int)? {
        let parts = header.split(separator: " ")
        guard parts.count >= 3,
              parts[1].hasPrefix("-"),
              parts[2].hasPrefix("+") else {
            return nil
        }
        let oldToken = parts[1].dropFirst().split(separator: ",").first.flatMap { Int($0) }
        let newToken = parts[2].dropFirst().split(separator: ",").first.flatMap { Int($0) }
        guard let oldStart = oldToken, let newStart = newToken else {
            return nil
        }
        return (oldStart, newStart)
    }
}

public struct McpInstallItemDTO: Decodable, Sendable {
    public let installId: String
    public let titleKo: String?
    public let name: String?
    public let transport: String?
    public let riskTier: String?
    public let pinnedVersion: String?
    public let enabled: Bool?
    public let targetBotIds: [String]?
    public let lastTestOk: Bool?
    public let lastToolCount: Int?
    public let authKind: String?
}

public struct McpInstallsResponseDTO: Decodable, Sendable {
    public let installs: [McpInstallItemDTO]
}

public struct McpInstallEnvelopeDTO: Decodable, Sendable {
    public let install: McpInstallItemDTO
}

public struct McpInstallToggleRequestDTO: Encodable, Sendable {
    public let enabled: Bool
    public let botId: String
}

extension DtoMapper {
    static func mapMcpInstall(_ dto: McpInstallItemDTO) -> McpInstallSummary {
        McpInstallSummary(
            installId: dto.installId,
            titleKo: dto.titleKo ?? dto.name ?? dto.installId,
            transport: dto.transport ?? "stdio",
            riskTier: dto.riskTier ?? "read_only",
            pinnedVersion: dto.pinnedVersion ?? "",
            enabled: dto.enabled ?? false,
            targetBotIds: dto.targetBotIds ?? [],
            lastTestOk: dto.lastTestOk,
            lastToolCount: dto.lastToolCount,
            authKind: dto.authKind.map { IntegrationAuthKind(rawOptional: $0) }
        )
    }

    static func mapBotDetail(_ dto: BotDetailResponseDTO) -> BotDetailSnapshot {
        let caps = dto.capabilities ?? []
        let browserCaps = BotBrowserCapabilities(
            readEnabled: caps.contains { $0.capability == "browser.read" },
            interactEnabled: caps.contains { $0.capability == "browser.interact" }
        )
        let routines = (dto.routines ?? []).map { mapRoutine($0, fallbackBotId: dto.bot?.botId ?? "") }
        return BotDetailSnapshot(
            bot: dto.bot.map { mapBot($0, fallbackExecutionMode: dto.executionMode, fallbackWriteMode: dto.writeMode) },
            model: dto.providerPreference?.model,
            deliverables: mapDeliverables(dto),
            routines: routines,
            browserCapabilities: browserCaps
        )
    }

    static func mapRoutine(_ dto: BotDetailResponseDTO.RoutineDTO, fallbackBotId: String = "") -> BotRoutineSummary {
        let disabled = (dto.paused == true) || (dto.watchDisabled == true) || (dto.state?.lowercased() == "paused")
        let resolvedTitle = [dto.title, dto.meta?.title, dto.meta?.name]
            .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
            .first(where: { !$0.isEmpty })
        let resolvedPrompt = [dto.promptMd, dto.meta?.promptMd]
            .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
            .first(where: { !$0.isEmpty })
        let resolvedCron = [dto.cron, dto.meta?.cron, dto.meta?.scheduleExpr]
            .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
            .first(where: { !$0.isEmpty })
        let resolvedTimeOfDay = [dto.timeOfDay, dto.meta?.timeOfDay]
            .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
            .first(where: { !$0.isEmpty })
        let resolvedTimezone = [dto.timezone, dto.meta?.timezone]
            .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
            .first(where: { !$0.isEmpty })
        let resolvedTimezoneRule = [dto.timezoneRule, dto.meta?.timezoneRule]
            .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() }
            .first(where: { $0 == "local" || $0 == "legacy" })
        let resolvedScheduleMode = [dto.scheduleMode, dto.meta?.scheduleMode, dto.meta?.scheduleKind]
            .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
            .first(where: { !$0.isEmpty })
        let resolvedDays = dto.daysOfWeek ?? dto.meta?.daysOfWeek ?? []
        let resolvedDom = dto.dayOfMonth ?? dto.meta?.dayOfMonth
        let resolvedIntervalMinutes = dto.intervalMinutes ?? dto.meta?.intervalMinutes
        let resolvedIntervalHours = dto.intervalHours ?? dto.meta?.intervalHours
        let resolvedDeepDrill = dto.deepDrill
            ?? dto.meta?.deepDrill
            ?? dto.meta?.executionMode.map { $0.lowercased() == "rewrite_and_execute" }
            ?? (dto.botExecutionMode?.lowercased() == "rewrite_and_execute")
        return BotRoutineSummary(
            routineId: dto.routineId,
            botId: dto.botId ?? fallbackBotId,
            botName: dto.botName ?? "",
            title: resolvedTitle,
            promptMd: resolvedPrompt,
            triggerKind: dto.triggerKind ?? "schedule",
            state: dto.state ?? (disabled ? "paused" : "enabled"),
            watchDisabled: disabled,
            cron: resolvedCron,
            timeOfDay: resolvedTimeOfDay,
            timezone: resolvedTimezone,
            timezoneRule: resolvedTimezoneRule,
            scheduleMode: resolvedScheduleMode,
            scheduleSummary: dto.scheduleSummary,
            daysOfWeek: resolvedDays,
            dayOfMonth: resolvedDom,
            intervalMinutes: resolvedIntervalMinutes,
            intervalHours: resolvedIntervalHours,
            deepDrill: resolvedDeepDrill,
            nextRunAtMs: dto.nextRunAtMs,
            consecutiveErrors: dto.consecutiveErrors ?? 0,
            needsYouCardId: dto.needsYouCardId
        )
    }

    static func mapScheduleCalendar(_ dto: ScheduleCalendarResponseDTO) -> ScheduleCalendarSnapshot {
        ScheduleCalendarSnapshot(
            timezone: dto.timezone ?? "Asia/Seoul",
            routines: (dto.routines ?? []).map { mapRoutine($0, fallbackBotId: $0.botId ?? "") },
            upcoming: (dto.upcoming ?? []).map { item in
                ScheduleUpcomingItem(
                    routineId: item.routineId,
                    botId: item.botId,
                    botName: item.botName ?? item.botId,
                    title: item.title ?? item.routineId,
                    scheduledAtMs: item.scheduledAtMs ?? 0,
                    status: item.status ?? "upcoming",
                    scheduleSummary: item.scheduleSummary ?? ""
                )
            },
            occurrences: dto.occurrences?.map { item in
                let scheduledAtMs = item.scheduledAtMs ?? 0
                return ScheduleCalendarOccurrence(
                    id: item.id ?? "occ:\(item.routineId):\(scheduledAtMs)",
                    routineId: item.routineId,
                    botId: item.botId,
                    botName: item.botName ?? item.botId,
                    title: item.title ?? item.routineId,
                    scheduledAtMs: scheduledAtMs,
                    status: item.status ?? "upcoming",
                    runId: item.runId,
                    scheduleSummary: item.scheduleSummary ?? ""
                )
            }
        )
    }

    static func mapParsedSchedule(_ dto: ParseScheduleResponseDTO) -> ParsedScheduleDraft {
        ParsedScheduleDraft(
            title: dto.title ?? "",
            promptMd: dto.promptMd ?? "",
            scheduleMode: dto.scheduleMode ?? "daily",
            timeOfDay: dto.timeOfDay,
            daysOfWeek: dto.daysOfWeek ?? [],
            dayOfMonth: dto.dayOfMonth,
            cron: dto.cron,
            timezone: dto.timezone,
            deepDrill: dto.deepDrill ?? false,
            scheduleSummary: dto.scheduleSummary ?? ""
        )
    }

    static func mapSchedulePreview(
        _ dto: SchedulePreviewResponseDTO,
        expectedTimezone: String
    ) throws -> SchedulePreviewResponse {
        let mapped = SchedulePreviewResponse(
            timezoneRule: dto.timezoneRule,
            timezone: dto.timezone,
            nextRunsMs: dto.nextRunsMs
        )
        guard mapped.isValid(for: expectedTimezone) else {
            throw DomainError.serverRefused(
                code: "invalid_preview_response",
                message: "서버의 다음 실행 미리보기 응답 형식이 올바르지 않습니다."
            )
        }
        return mapped
    }

    static func mapWorkflowRun(_ dto: WorkflowRunDTO) -> WorkflowRunSummary {
        WorkflowRunSummary(
            workflowRunId: dto.workflowRunId,
            workflowId: dto.workflowId,
            botId: dto.botId,
            status: WorkflowRunStatus(rawValue: dto.status.uppercased()) ?? .pending,
            stepCount: dto.stepCount,
            completedSteps: dto.completedSteps,
            currentStepIndex: dto.currentStepIndex,
            taint: dto.taint ?? 0,
            authorityCeiling: dto.authorityCeiling ?? 3,
            policyEpoch: dto.policyEpoch ?? 1,
            createdAt: dto.createdAt ?? 0,
            updatedAt: dto.updatedAt ?? 0,
            delegation: dto.delegation.map {
                WorkflowDelegationProgress(
                    stepIndex: $0.stepIndex,
                    generation: $0.generation,
                    delegationStatus: $0.delegationStatus,
                    afRunId: $0.afRunId,
                    verificationPending: $0.verificationPending ?? false,
                    reason: $0.reason
                )
            },
            verifiedStepIndexes: dto.verifiedStepIndexes,
            runNumber: dto.runNumber,
            definitionVersion: dto.definitionVersion,
            definitionSha256: dto.definitionSha256
        )
    }

    static func mapWorkflowRunReplay(_ dto: WorkflowRunStepsResponseDTO) -> WorkflowRunReplayDetail {
        let snapshot: WorkflowRunSnapshot? = dto.snapshot.map { snap in
            WorkflowRunSnapshot(
                version: snap.version,
                definitionSha256: snap.definitionSha256,
                behaviorSha256: snap.behaviorSha256,
                nodes: (snap.nodes ?? []).map { node in
                    WorkflowRunSnapshotNode(
                        nodeId: node.nodeId ?? "step-\(node.stepIndex)",
                        stepIndex: node.stepIndex,
                        stepName: node.stepName ?? "단계 \(node.stepIndex + 1)",
                        kind: node.kind ?? "",
                        outputKey: node.outputKey,
                        branchCount: node.branchCount,
                        displayState: WorkflowReplayNodeState(wire: node.displayState),
                        thenNextIndex: node.thenNextIndex,
                        elseNextIndex: node.elseNextIndex
                    )
                }
            )
        }
        let steps: [WorkflowRunStepRecord] = (dto.steps ?? []).map { step in
            WorkflowRunStepRecord(
                nodeId: step.nodeId ?? "step-\(step.stepIndex)",
                stepIndex: step.stepIndex,
                attempt: step.attempt ?? 1,
                stepName: step.stepName ?? "단계 \(step.stepIndex + 1)",
                kind: step.kind ?? "",
                status: step.status ?? "",
                displayState: WorkflowReplayNodeState(wire: step.displayState ?? step.status),
                outputKey: step.outputKey,
                inputSummary: step.inputSummary,
                outputSummary: step.outputSummary,
                reasonCode: step.reasonCode,
                startedAt: step.startedAt,
                endedAt: step.endedAt
            )
        }
        return WorkflowRunReplayDetail(
            workflowRun: dto.workflowRun.map(mapWorkflowRun),
            snapshot: snapshot,
            steps: steps
        )
    }

    static func mapWorkflowTrial(_ dto: WorkflowTrialResponseDTO.TrialDTO) -> WorkflowTrialDetail {
        let usage = WorkflowTrialUsage(
            modelCalls: dto.usage?.modelCalls ?? 0,
            tokens: dto.usage?.tokens ?? 0,
            elapsedMs: dto.usage?.elapsedMs ?? 0
        )
        let steps = (dto.steps ?? []).enumerated().map { idx, step in
            WorkflowTrialStepSummary(
                stepIndex: step.stepIndex ?? idx,
                stepName: step.stepName,
                kind: step.kind,
                status: step.status ?? "",
                displayState: WorkflowReplayNodeState(wire: step.displayState ?? step.status),
                reasonCode: step.reasonCode
            )
        }
        let receipt = dto.verifiedTrialReceipt.map { r in
            let renderedPins: [String: String]? = r.botPolicyPins.map { pins in
                pins.mapValues { value in
                    if let text = value.stringValue { return text }
                    if let data = try? JSONEncoder().encode(value) {
                        return String(decoding: data, as: UTF8.self)
                    }
                    return String(describing: value)
                }
            }
            return WorkflowTrialReceiptSummary(
                behaviorSha256: r.behaviorSha256,
                policyEpoch: r.policyEpoch,
                toolsSha256: r.toolsSha256,
                adoptionExpiresAt: r.adoptionExpiresAt,
                badgeExpiresAt: r.badgeExpiresAt,
                botPolicyPins: renderedPins
            )
        }
        return WorkflowTrialDetail(
            trialId: dto.trialId,
            botId: dto.botId,
            projectId: dto.projectId,
            sourceWorkflowId: dto.sourceWorkflowId,
            status: dto.status,
            reasonCode: dto.reasonCode,
            revision: dto.revision ?? 0,
            generation: dto.generation ?? 0,
            attempt: dto.attempt ?? 0,
            triggerProfile: dto.triggerProfile,
            usage: usage,
            steps: steps,
            verifiedTrialReceipt: receipt,
            nextAction: dto.nextAction,
            isRunDoneTruth: dto.isRunDoneTruth ?? false
        )
    }

    static func mapProjectSkillTrust(_ dto: ProjectSkillListResponseDTO) -> ProjectSkillTrustSnapshot? {
        guard let trust = dto.projectTrust else { return nil }
        return ProjectSkillTrustSnapshot(
            version: trust.version,
            limit: trust.limit ?? 0,
            saved: (trust.saved ?? []).map {
                ProjectSkillApprovalEntry(source: $0.source, slug: $0.slug, sha256: $0.sha256)
            },
            candidates: (trust.candidates ?? []).map {
                ProjectSkillCandidateEntry(
                    approval: ProjectSkillApprovalEntry(
                        source: $0.approval.source,
                        slug: $0.approval.slug,
                        sha256: $0.approval.sha256
                    ),
                    name: $0.name,
                    description: $0.description,
                    approved: $0.approved
                )
            },
            issues: (trust.issues ?? []).map {
                ProjectSkillTrustIssueEntry(code: $0.code, source: $0.source, limit: $0.limit)
            }
        )
    }

    static func mapWorkflowHandoff(_ dto: WorkflowHandoffDTO) -> WorkflowHandoffSummary {
        var goalText: String?
        if let raw = dto.goalJson, let data = raw.data(using: .utf8),
           let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
            for key in ["question", "goalPrompt", "taskSummary", "approvalLabel", "prompt"] {
                if let val = obj[key] as? String, !val.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                    goalText = val
                    break
                }
            }
        }
        return WorkflowHandoffSummary(
            handoffId: dto.handoffId,
            workflowRunId: dto.workflowRunId,
            stepIndex: dto.stepIndex,
            generation: dto.generation ?? 1,
            kind: dto.kind,
            goalText: goalText,
            state: dto.state,
            escalationCardId: dto.escalationCardId
        )
    }

    static func mapTemplatesCatalog(_ dto: BotTemplatesResponseDTO) -> BotTemplatesCatalog {
        let categories = (dto.categories ?? []).map {
            BotTemplateCategoryInfo(id: $0.id, labelKo: $0.labelKo)
        }
        let templates = dto.templates.map { item in
            BotTemplateSummary(
                templateId: item.templateId,
                packId: item.packId,
                packVersion: item.packVersion ?? 1,
                galleryCategory: item.galleryCategory,
                titleKo: item.titleKo,
                summaryKo: item.summaryKo,
                source: item.source ?? "builtin",
                firstStepsKo: item.firstStepsKo ?? [],
                bundledSkillNamesKo: (item.bundledSkills ?? []).map(\.nameKo),
                defaultTriggerWhenKo: item.defaultTriggers?.first?.whenKo,
                integrations: (item.integrations ?? []).map {
                    BotTemplateIntegrationSummary(
                        slot: $0.slot,
                        displayName: $0.displayName,
                        requirement: $0.requirement,
                        state: $0.state
                    )
                },
                needsSetup: item.needsSetup ?? false,
                executionMode: BotExecutionMode(rawOptional: item.executionMode)
            )
        }
        return BotTemplatesCatalog(categories: categories, templates: templates)
    }

    static func mapConnector(_ dto: ExternalConnectorStatusDTO) -> ConnectorHealthSummary {
        ConnectorHealthSummary(
            id: dto.id,
            kind: dto.kind,
            label: dto.label,
            transportMode: dto.transportMode,
            state: dto.state,
            hasCredentials: dto.hasCredentials ?? false,
            accountLabel: dto.accountLabel,
            scopes: dto.scopes ?? [],
            boundBotCount: dto.boundBotCount ?? 0,
            lastInboundAt: dto.lastInboundAt,
            lastOutboundAt: dto.lastOutboundAt,
            lastError: dto.lastError
        )
    }
}

public struct PatchBotRequestDTO: Encodable, Sendable {
    public let state: String
}

public struct PatchBotResponseDTO: Decodable, Sendable {
    public let bot: BotsListResponseDTO.BotItemDTO
}

public struct CreateRoutineRequestDTO: Encodable, Sendable {
    public let title: String
    public let promptMd: String
    public let scheduleMode: String
    public let timeOfDay: String?
    public let daysOfWeek: [Int]?
    public let dayOfMonth: Int?
    public let intervalMinutes: Int?
    public let intervalHours: Int?
    public let cron: String?
    public let timezone: String
    public let timezoneRule: String
    public let deepDrill: Bool
    public let paused: Bool
}

public struct CreateRoutineResponseDTO: Decodable, Sendable {
    public let routine: BotDetailResponseDTO.RoutineDTO?
    public let routineId: String?
    public let botId: String?
}

public struct PatchRoutineRequestDTO: Encodable, Sendable {
    public let paused: Bool?
    public let title: String?
    public let promptMd: String?
    public let scheduleMode: String?
    public let timeOfDay: String?
    public let daysOfWeek: [Int]?
    public let dayOfMonth: Int?
    public let intervalMinutes: Int?
    public let intervalHours: Int?
    public let cron: String?
    public let timezone: String?
    public let timezoneRule: String?
    public let deepDrill: Bool?

    public init(
        paused: Bool? = nil,
        title: String? = nil,
        promptMd: String? = nil,
        scheduleMode: String? = nil,
        timeOfDay: String? = nil,
        daysOfWeek: [Int]? = nil,
        dayOfMonth: Int? = nil,
        intervalMinutes: Int? = nil,
        intervalHours: Int? = nil,
        cron: String? = nil,
        timezone: String? = nil,
        timezoneRule: String? = nil,
        deepDrill: Bool? = nil
    ) {
        self.paused = paused
        self.title = title
        self.promptMd = promptMd
        self.scheduleMode = scheduleMode
        self.timeOfDay = timeOfDay
        self.daysOfWeek = daysOfWeek
        self.dayOfMonth = dayOfMonth
        self.intervalMinutes = intervalMinutes
        self.intervalHours = intervalHours
        self.cron = cron
        self.timezone = timezone
        self.timezoneRule = timezoneRule
        self.deepDrill = deepDrill
    }
}

public struct PatchRoutineResponseDTO: Decodable, Sendable {
    public let routine: BotDetailResponseDTO.RoutineDTO?
    public let routineId: String?
    public let state: String?
    public let paused: Bool?
}

public struct RunRoutineRequestDTO: Encodable, Sendable {
    public let prompt: String?
    public init(prompt: String? = nil) {
        self.prompt = prompt
    }
}

public struct RunRoutineResponseDTO: Decodable, Sendable {
    public let runId: String?
    public let state: String?
}

public struct ScheduleUpcomingDTO: Decodable, Sendable {
    public let routineId: String
    public let botId: String
    public let botName: String?
    public let title: String?
    public let scheduledAtMs: Int64?
    public let status: String?
    public let scheduleSummary: String?
}

public struct ScheduleOccurrenceDTO: Decodable, Sendable {
    public let id: String?
    public let routineId: String
    public let botId: String
    public let botName: String?
    public let title: String?
    public let scheduledAtMs: Int64?
    public let status: String?
    public let runId: String?
    public let scheduleSummary: String?
}

public struct ScheduleCalendarResponseDTO: Decodable, Sendable {
    public let timezone: String?
    public let routines: [BotDetailResponseDTO.RoutineDTO]?
    public let upcoming: [ScheduleUpcomingDTO]?
    public let occurrences: [ScheduleOccurrenceDTO]?
}

public struct ParseScheduleRequestDTO: Encodable, Sendable {
    public let text: String
    public let tzOffsetMinutes: Int
}

public struct SchedulePreviewRequestDTO: Encodable, Sendable {
    public let timezoneRule: String
    public let timezone: String
    public let scheduleMode: String
    public let timeOfDay: String?
    public let daysOfWeek: [String]?
    public let dayOfMonth: Int?
    public let intervalMinutes: Int?
    public let intervalHours: Int?
    public let cron: String?

    public init(_ request: SchedulePreviewRequest) {
        self.timezoneRule = request.timezoneRule
        self.timezone = request.timezone
        self.scheduleMode = request.scheduleMode
        self.timeOfDay = request.timeOfDay
        self.daysOfWeek = request.daysOfWeek
        self.dayOfMonth = request.dayOfMonth
        self.intervalMinutes = request.intervalMinutes
        self.intervalHours = request.intervalHours
        self.cron = request.cron
    }
}

public struct SchedulePreviewResponseDTO: Decodable, Sendable {
    public let timezoneRule: String
    public let timezone: String
    public let nextRunsMs: [Int64]
}

public struct ParseScheduleResponseDTO: Decodable, Sendable {
    public let title: String?
    public let promptMd: String?
    public let scheduleMode: String?
    public let timeOfDay: String?
    public let daysOfWeek: [Int]?
    public let dayOfMonth: Int?
    public let cron: String?
    public let timezone: String?
    public let deepDrill: Bool?
    public let scheduleSummary: String?

    private enum CodingKeys: String, CodingKey {
        case title, promptMd, scheduleMode, timeOfDay, daysOfWeek, dayOfMonth
        case cron, timezone, deepDrill, scheduleSummary
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        title = try container.decodeIfPresent(String.self, forKey: .title)
        promptMd = try container.decodeIfPresent(String.self, forKey: .promptMd)
        scheduleMode = try container.decodeIfPresent(String.self, forKey: .scheduleMode)
        timeOfDay = try container.decodeIfPresent(String.self, forKey: .timeOfDay)
        daysOfWeek = BotDetailResponseDTO.FlexibleWeekdayToken.decodeArray(from: container, forKey: .daysOfWeek)
        dayOfMonth = try container.decodeIfPresent(Int.self, forKey: .dayOfMonth)
        cron = try container.decodeIfPresent(String.self, forKey: .cron)
        timezone = try container.decodeIfPresent(String.self, forKey: .timezone)
        deepDrill = try container.decodeIfPresent(Bool.self, forKey: .deepDrill)
        scheduleSummary = try container.decodeIfPresent(String.self, forKey: .scheduleSummary)
    }
}

public struct BrowserWallResolveRequestDTO: Encodable, Sendable {
    public let action: String
    public let runId: String?
}

public struct BrowserWallResolveResponseDTO: Decodable, Sendable {
    public let ok: Bool
    public let botId: String
    public let action: String
    public let runId: String?
    public let runState: String?
}

public struct WorkflowDelegationProgressDTO: Decodable, Sendable {
    public let stepIndex: Int
    public let generation: Int
    public let delegationStatus: String
    public let afRunId: String?
    public let verificationPending: Bool?
    public let reason: String?
}

public struct WorkflowRunDTO: Decodable, Sendable {
    public let workflowRunId: String
    public let workflowId: String
    public let botId: String
    public let status: String
    public let stepCount: Int
    public let completedSteps: Int
    public let currentStepIndex: Int
    public let taint: Int?
    public let authorityCeiling: Int?
    public let policyEpoch: Int?
    public let createdAt: Int64?
    public let updatedAt: Int64?
    public let delegation: WorkflowDelegationProgressDTO?
    public let verifiedStepIndexes: [Int]?
    public let runNumber: Int?
    public let definitionVersion: Int?
    public let definitionSha256: String?
}

public struct WorkflowRunSnapshotNodeDTO: Decodable, Sendable {
    public let nodeId: String?
    public let stepIndex: Int
    public let stepName: String?
    public let kind: String?
    public let outputKey: String?
    public let branchCount: Int?
    public let displayState: String?
    public let thenNextIndex: Int?
    public let elseNextIndex: Int?
}

public struct WorkflowRunSnapshotDTO: Decodable, Sendable {
    public let version: Int?
    public let definitionSha256: String?
    public let behaviorSha256: String?
    public let nodes: [WorkflowRunSnapshotNodeDTO]?
}

public struct WorkflowRunStepRecordDTO: Decodable, Sendable {
    public let nodeId: String?
    public let stepIndex: Int
    public let attempt: Int?
    public let stepName: String?
    public let kind: String?
    public let status: String?
    public let displayState: String?
    public let outputKey: String?
    public let inputSummary: String?
    public let outputSummary: String?
    public let reasonCode: String?
    public let startedAt: Int64?
    public let endedAt: Int64?
}

public struct WorkflowTrialResponseDTO: Decodable, Sendable {
    public struct UsageDTO: Decodable, Sendable {
        public let modelCalls: Int?
        public let tokens: Int?
        public let elapsedMs: Int64?
    }

    public struct StepDTO: Decodable, Sendable {
        public let stepIndex: Int?
        public let stepName: String?
        public let kind: String?
        public let status: String?
        public let displayState: String?
        public let reasonCode: String?

        private enum CodingKeys: String, CodingKey {
            case index
            case stepIndex
            case name
            case stepName
            case kind
            case state
            case status
            case displayState
            case errorCode
            case reasonCode
        }

        public init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            self.stepIndex = try c.decodeIfPresent(Int.self, forKey: .index)
                ?? c.decodeIfPresent(Int.self, forKey: .stepIndex)
            self.stepName = try c.decodeIfPresent(String.self, forKey: .name)
                ?? c.decodeIfPresent(String.self, forKey: .stepName)
            self.kind = try c.decodeIfPresent(String.self, forKey: .kind)
            self.status = try c.decodeIfPresent(String.self, forKey: .state)
                ?? c.decodeIfPresent(String.self, forKey: .status)
            self.displayState = try c.decodeIfPresent(String.self, forKey: .displayState)
            self.reasonCode = try c.decodeIfPresent(String.self, forKey: .errorCode)
                ?? c.decodeIfPresent(String.self, forKey: .reasonCode)
        }
    }

    public struct ReceiptDTO: Decodable, Sendable {
        public let behaviorSha256: String?
        public let policyEpoch: Int?
        public let toolsSha256: String?
        public let adoptionExpiresAt: Int64?
        public let badgeExpiresAt: Int64?
        public let botPolicyPins: [String: JsonValue]?
    }

    public struct TrialDTO: Decodable, Sendable {
        public let trialId: String
        public let botId: String
        public let projectId: String?
        public let sourceWorkflowId: String?
        public let status: String
        public let reasonCode: String?
        public let revision: Int?
        public let generation: Int?
        public let attempt: Int?
        public let triggerProfile: String?
        public let usage: UsageDTO?
        public let steps: [StepDTO]?
        public let verifiedTrialReceipt: ReceiptDTO?
        public let nextAction: String?
        public let isRunDoneTruth: Bool?
    }

    public let trial: TrialDTO
}

public struct ProjectSkillListResponseDTO: Decodable, Sendable {
    public struct ApprovalDTO: Decodable, Sendable {
        public let source: String
        public let slug: String
        public let sha256: String
    }

    public struct CandidateDTO: Decodable, Sendable {
        public let approval: ApprovalDTO
        public let name: String?
        public let description: String?
        public let approved: Bool
    }

    public struct IssueDTO: Decodable, Sendable {
        public let code: String
        public let source: String?
        public let limit: Int?
    }

    public struct TrustDTO: Decodable, Sendable {
        public let version: Int?
        public let limit: Int?
        public let saved: [ApprovalDTO]?
        public let candidates: [CandidateDTO]?
        public let issues: [IssueDTO]?
    }

    public let projectTrust: TrustDTO?
}

public struct WorkflowRunsResponseDTO: Decodable, Sendable {
    public let workflows: [WorkflowRunDTO]
}

public struct WorkflowHandoffDTO: Decodable, Sendable {
    public let handoffId: String
    public let workflowRunId: String
    public let stepIndex: Int
    public let generation: Int?
    public let kind: String
    public let goalJson: String?
    public let state: String
    public let escalationCardId: String?
}

public struct WorkflowRunStepsResponseDTO: Decodable, Sendable {
    public let workflowRun: WorkflowRunDTO?
    public let snapshot: WorkflowRunSnapshotDTO?
    public let steps: [WorkflowRunStepRecordDTO]?
    public let handoffs: [WorkflowHandoffDTO]?
}

public struct CompleteHandoffRequestDTO: Encodable, Sendable {
    public let output: [String: JsonValue]
}

public struct CompleteHandoffResponseDTO: Decodable, Sendable {
    public let workflowRun: WorkflowRunDTO
}

public struct BotTemplatesResponseDTO: Decodable, Sendable {
    public struct CategoryDTO: Decodable, Sendable {
        public let id: String
        public let labelKo: String
    }

    public struct BundledSkillDTO: Decodable, Sendable {
        public let skillId: String
        public let nameKo: String
    }

    public struct DefaultTriggerDTO: Decodable, Sendable {
        public let label: String
        public let whenKo: String
        public let routineId: String?
    }

    public struct IntegrationDTO: Decodable, Sendable {
        public let slot: String
        public let displayName: String
        public let requirement: String
        public let state: String?
    }

    public struct TemplateDTO: Decodable, Sendable {
        public let templateId: String
        public let packId: String
        public let packVersion: Int?
        public let galleryCategory: String
        public let titleKo: String
        public let summaryKo: String
        public let source: String?
        public let firstStepsKo: [String]?
        public let bundledSkills: [BundledSkillDTO]?
        public let defaultTriggers: [DefaultTriggerDTO]?
        public let integrations: [IntegrationDTO]?
        public let needsSetup: Bool?
        public let executionMode: String?
    }

    public let asOf: Int64?
    public let categories: [CategoryDTO]?
    public let templates: [TemplateDTO]
}

public struct ExternalConnectorStatusDTO: Decodable, Sendable {
    public let id: String
    public let kind: String
    public let label: String
    public let transportMode: String
    public let state: String
    public let hasCredentials: Bool?
    public let accountLabel: String?
    public let scopes: [String]?
    public let boundBotCount: Int?
    public let lastInboundAt: String?
    public let lastOutboundAt: String?
    public let lastError: String?
}

public struct ConnectorsListResponseDTO: Decodable, Sendable {
    public let connectors: [ExternalConnectorStatusDTO]
}

public struct ResumableSessionDTO: Decodable, Sendable {
    public let id: String
    public let projectId: String?
    public let title: String?
    public let role: String?
    public let status: String?
    public let provider: String?
    public let accountId: String?
    public let updatedAt: FlexibleTimestamp?
    public let reason: String?
}

public struct ResumableSessionsResponseDTO: Decodable, Sendable {
    public let sessions: [ResumableSessionDTO]?
}

public struct ResumeRecoveryResponseDTO: Decodable, Sendable {
    public let ok: Bool?
    public let sessionId: String?
    public let alreadyQueued: Bool?
    public let turnId: String?
}

public struct BotConversationStopResponseDTO: Decodable, Sendable {
    public let ok: Bool
    public let botId: String
    public let conversationId: String
}

public struct McpPreviewServerDTO: Decodable, Sendable {
    public let id: String
    public let name: String?
    public let transport: String?
    public let status: String?
    public let scope: String?
}

public struct McpPreviewResponseDTO: Decodable, Sendable {
    public let servers: [McpPreviewServerDTO]?
}

public struct BotIntegrationItemDTO: Decodable, Sendable {
    public let id: String?
    public let installId: String?
    public let connectorId: String?
    public let slot: String?
    public let name: String?
    public let titleKo: String?
    public let label: String?
    public let displayName: String?
    public let kind: String?
    public let transport: String?
    public let authKind: String?
    public let state: String?
    public let status: String?
    public let enabled: Bool?
    public let headerNames: [String]?
}

public struct BotIntegrationsResponseDTO: Decodable, Sendable {
    public let integrations: [BotIntegrationItemDTO]

    private enum CodingKeys: String, CodingKey {
        case integrations
        case items
        case mcpServers
        case connectors
    }

    public init(from decoder: Decoder) throws {
        if let singleArray = try? decoder.singleValueContainer().decode([BotIntegrationItemDTO].self) {
            self.integrations = Self.deduplicate(singleArray)
            return
        }
        let container = try decoder.container(keyedBy: CodingKeys.self)
        var combined: [BotIntegrationItemDTO] = []
        if let list = try container.decodeIfPresent([BotIntegrationItemDTO].self, forKey: .integrations) {
            combined.append(contentsOf: list)
        }
        if let items = try container.decodeIfPresent([BotIntegrationItemDTO].self, forKey: .items) {
            combined.append(contentsOf: items)
        }
        if let mcpServers = try container.decodeIfPresent([BotIntegrationItemDTO].self, forKey: .mcpServers) {
            combined.append(contentsOf: mcpServers)
        }
        if let connectors = try container.decodeIfPresent([BotIntegrationItemDTO].self, forKey: .connectors) {
            combined.append(contentsOf: connectors)
        }
        self.integrations = Self.deduplicate(combined)
    }

    private static func deduplicate(_ items: [BotIntegrationItemDTO]) -> [BotIntegrationItemDTO] {
        var seenKeys = Set<String>()
        var result: [BotIntegrationItemDTO] = []
        result.reserveCapacity(items.count)
        for item in items {
            let keys = deduplicationKeys(for: item)
            if !keys.isEmpty, keys.contains(where: { seenKeys.contains($0) }) {
                continue
            }
            for key in keys {
                seenKeys.insert(key)
            }
            result.append(item)
        }
        return result
    }

    private static func deduplicationKeys(for item: BotIntegrationItemDTO) -> [String] {
        let primary = [item.id, item.installId, item.connectorId, item.slot]
            .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() }
            .filter { !$0.isEmpty }
        if !primary.isEmpty {
            return primary
        }
        return [item.name, item.displayName, item.label, item.titleKo]
            .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() }
            .filter { !$0.isEmpty }
            .map { "name:\($0)" }
    }
}

public struct AutomationRecordDTO: Decodable, Sendable {
    public let id: String
    public let name: String?
    public let description: String?
    public let enabled: Bool?
    public let source: String?
    public let botId: String?
    public let target: JsonValue?
}

public struct AutomationsListResponseDTO: Decodable, Sendable {
    public let automations: [AutomationRecordDTO]

    private enum CodingKeys: String, CodingKey {
        case automations
    }

    public init(from decoder: Decoder) throws {
        if let array = try? decoder.singleValueContainer().decode([AutomationRecordDTO].self) {
            self.automations = array
            return
        }
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.automations = try container.decodeIfPresent([AutomationRecordDTO].self, forKey: .automations) ?? []
    }
}

extension DtoMapper {
    static func mapResumableSession(_ dto: ResumableSessionDTO) -> ResumableSessionSummary {
        ResumableSessionSummary(
            id: dto.id,
            projectId: dto.projectId,
            title: dto.title,
            role: dto.role,
            status: dto.status,
            provider: dto.provider,
            accountId: dto.accountId,
            updatedAt: dto.updatedAt?.date,
            reason: dto.reason
        )
    }

    static func mapResumeRecoveryOutcome(_ dto: ResumeRecoveryResponseDTO, fallbackSessionId: String) -> ResumeRecoveryOutcome {
        ResumeRecoveryOutcome(
            ok: dto.ok ?? false,
            sessionId: dto.sessionId ?? fallbackSessionId,
            alreadyQueued: dto.alreadyQueued ?? false,
            turnId: dto.turnId
        )
    }

    static func mapMcpPreviewServer(_ dto: McpPreviewServerDTO) -> McpPreviewServer {
        McpPreviewServer(
            id: dto.id,
            name: (dto.name?.isEmpty == false ? dto.name : nil) ?? dto.id,
            transport: dto.transport ?? "stdio",
            status: McpPreviewStatus(rawOptional: dto.status),
            scope: dto.scope
        )
    }

    static func mapBotIntegration(_ dto: BotIntegrationItemDTO, fallbackIndex: Int) -> BotIntegrationItem {
        let resolvedId = dto.id ?? dto.installId ?? dto.connectorId ?? dto.slot ?? "integration-\(fallbackIndex)"
        let resolvedName = dto.titleKo ?? dto.displayName ?? dto.label ?? dto.name ?? resolvedId
        let resolvedState: String
        if let state = dto.state, !state.isEmpty {
            resolvedState = state
        } else if let status = dto.status, !status.isEmpty {
            resolvedState = status
        } else if let enabled = dto.enabled {
            resolvedState = enabled ? "enabled" : "disabled"
        } else {
            resolvedState = "connected"
        }
        let inferredAuth: IntegrationAuthKind
        if let authKind = dto.authKind, !authKind.isEmpty {
            inferredAuth = IntegrationAuthKind(rawOptional: authKind)
        } else if let headers = dto.headerNames, !headers.isEmpty {
            inferredAuth = .headerOrKey
        } else {
            inferredAuth = .unknown
        }
        return BotIntegrationItem(
            id: resolvedId,
            name: resolvedName,
            kind: dto.kind ?? (dto.transport != nil ? "mcp" : "connector"),
            transport: dto.transport,
            authKind: inferredAuth,
            state: resolvedState,
            headerNames: dto.headerNames ?? []
        )
    }

    static func mapAutomation(_ dto: AutomationRecordDTO) -> BotAutomationSummary {
        let targetBotId = dto.botId ?? dto.target?.objectValue?["botId"]?.stringValue
        return BotAutomationSummary(
            id: dto.id,
            name: (dto.name?.isEmpty == false ? dto.name : nil) ?? dto.id,
            description: dto.description,
            enabled: dto.enabled ?? false,
            source: dto.source,
            botId: targetBotId
        )
    }

    static func decodeLossyToolEvents<K: CodingKey>(
        from container: KeyedDecodingContainer<K>,
        forKey key: K
    ) -> [BotToolEventDTO] {
        guard container.contains(key),
              var unkeyed = try? container.nestedUnkeyedContainer(forKey: key) else {
            return []
        }
        var result: [BotToolEventDTO] = []
        while !unkeyed.isAtEnd {
            if let item = try? unkeyed.decode(BotToolEventDTO.self) {
                result.append(item)
            } else {
                _ = try? unkeyed.decode(JsonValue.self)
            }
        }
        return result
    }

    static func mapToolActivities(
        toolEvents: [BotToolEventDTO]?,
        toolCalls: [BotToolEventDTO]? = nil
    ) -> [BotToolActivity] {
        let combined = (toolEvents ?? []) + (toolCalls ?? [])
        var seenKeys = Set<String>()
        var activities: [BotToolActivity] = []
        activities.reserveCapacity(combined.count)
        for dto in combined {
            guard let activity = normalizeToolEvent(dto) else { continue }
            let dedupKey = "\(activity.kind.rawValue)|\(activity.name.lowercased())|\((activity.detail ?? "").lowercased())"
            if seenKeys.insert(dedupKey).inserted {
                activities.append(activity)
            }
        }
        return activities
    }

    private static func normalizeToolEvent(_ dto: BotToolEventDTO) -> BotToolActivity? {
        let rawTool = (dto.tool ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        let rawNameField = (dto.name ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        let rawName = rawNameField.isEmpty ? rawTool : rawNameField
        guard !rawName.isEmpty else { return nil }
        if isInternalBotCallName(rawTool) || isInternalBotCallName(rawName) {
            return nil
        }
        let rawDetail = [dto.detail, dto.summary, dto.actionClass]
            .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
            .first { !$0.isEmpty }
        if let rawDetail, isInternalBotCallEnvelope(rawDetail) {
            return nil
        }
        let kind = resolveToolActivityKind(rawKind: dto.kind ?? dto.type)
        let normalizedName = kind == .bot && rawName.hasPrefix("@")
            ? String(rawName.dropFirst()).trimmingCharacters(in: .whitespacesAndNewlines)
            : rawName
        guard !normalizedName.isEmpty else { return nil }
        return BotToolActivity(
            kind: kind,
            name: normalizedName,
            detail: rawDetail
        )
    }

    private static func isInternalBotCallName(_ raw: String) -> Bool {
        let lower = raw.lowercased()
        return lower.hasPrefix("bot_call") || lower.hasPrefix("bot_handoff")
    }

    private static func isInternalBotCallEnvelope(_ raw: String) -> Bool {
        guard raw.hasPrefix("{"),
              let data = raw.data(using: .utf8),
              let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let kind = (obj["kind"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() else {
            return false
        }
        return kind == "outgoing" || kind == "incoming" || kind == "reply"
    }

    private static func resolveToolActivityKind(rawKind: String?) -> BotToolActivityKind {
        let normalized = (rawKind ?? "").trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        switch normalized {
        case "skill":
            return .skill
        case "bot", "collaboration", "collab", "handoff", "delegation":
            return .bot
        default:
            return .tool
        }
    }

    static func mapBotChatMessage(
        _ dto: BotChatMessageDTO,
        fallbackBotId: String = "",
        fallbackConversationId: String? = nil
    ) -> BotChatMessage {
        let resolvedConversationId = dto.conversationId ?? fallbackConversationId ?? ""
        return BotChatMessage(
            messageId: dto.messageId,
            conversationId: resolvedConversationId,
            botId: (dto.botId?.isEmpty == false ? dto.botId : nil) ?? fallbackBotId,
            seq: dto.seq ?? 0,
            role: BotChatRole(rawOptional: dto.role),
            content: dto.content,
            linkedRunId: dto.linkedRunId,
            linkedApprovalId: dto.linkedApprovalId,
            statusCode: dto.statusCode,
            reasonCode: dto.reasonCode,
            toolEvents: mapToolActivities(toolEvents: dto.toolEvents, toolCalls: dto.toolCalls),
            createdAt: dto.createdAt?.date,
            contentRevision: dto.contentRevision,
            phase: BotMessagePhase(rawOptional: dto.phase),
            isFinal: dto.isFinal
        )
    }

    static func mapBotChatSendResult(
        _ dto: BotChatReceipt,
        fallbackBotId: String,
        fallbackConversationId: String? = nil
    ) -> BotChatSendResult {
        let resolvedConv = BotMessageMergePolicy.normalizedId(dto.conversationId)
            ?? BotMessageMergePolicy.normalizedId(fallbackConversationId)
        let userMsg = dto.userMessage.map {
            mapBotChatMessage($0, fallbackBotId: fallbackBotId, fallbackConversationId: resolvedConv)
        }
        let assistantMsg = dto.assistantMessage.map {
            mapBotChatMessage($0, fallbackBotId: fallbackBotId, fallbackConversationId: resolvedConv)
        }
        return BotChatSendResult(
            conversationId: resolvedConv,
            linkedRunId: dto.assistantMessage?.linkedRunId,
            userMessage: userMsg,
            assistantMessage: assistantMsg
        )
    }

    static func mapBotChatThread(_ dto: BotChatMessagesResponseDTO, fallbackBotId: String = "") -> BotChatThread {
        let resolvedBotId = (dto.botId?.isEmpty == false ? dto.botId : nil) ?? fallbackBotId
        let explicitConv = BotMessageMergePolicy.normalizedId(dto.conversationId)
        let mapped = dto.messages.map { mapBotChatMessage($0, fallbackBotId: resolvedBotId) }
        let filtered: [BotChatMessage]
        if let explicitConv {
            filtered = BotMessageMergePolicy.filterMessages(mapped, conversationId: explicitConv)
        } else {
            filtered = mapped.filter { BotMessageMergePolicy.normalizedId($0.conversationId) != nil }
        }
        let messages = filtered.sorted { lhs, rhs in
            if lhs.seq != rhs.seq { return lhs.seq < rhs.seq }
            let lDate = lhs.createdAt ?? .distantPast
            let rDate = rhs.createdAt ?? .distantPast
            if lDate != rDate { return lDate < rDate }
            return lhs.messageId < rhs.messageId
        }
        return BotChatThread(conversationId: explicitConv, messages: messages)
    }

    static func mapProjectSession(
        _ dto: SnapshotResponseDTO.SessionDTO,
        projectName: String = "",
        afRunCardStates: [String: CardState] = [:]
    ) -> ProjectSessionSummary {
        let resolvedProjectId = (dto.projectId ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        let fallbackTitle = projectName.isEmpty ? "프로젝트 대화" : "\(projectName) 대화"
        let resolvedTitle = [dto.title, dto.purpose, fallbackTitle]
            .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
            .first { !$0.isEmpty } ?? fallbackTitle
        let status = dto.status ?? "idle"
        let updatedAt = dto.updatedAt?.date ?? dto.createdAt?.date
        let afRun = [dto.afRun, dto.afRunSnake]
            .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
            .first { !$0.isEmpty }
        let linkedCardState = afRun.flatMap { afRunCardStates[$0] }
        let resolvedProvider = dto.provider?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false ? dto.provider : nil
        let resolvedAccountId = dto.accountId?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false ? dto.accountId : nil
        return ProjectSessionSummary(
            id: dto.id,
            projectId: resolvedProjectId,
            title: resolvedTitle,
            status: status,
            role: (dto.role?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false ? dto.role! : "agent"),
            provider: resolvedProvider,
            accountId: resolvedAccountId,
            model: dto.model?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false ? dto.model : nil,
            effort: dto.effort?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false ? dto.effort : nil,
            serviceTier: ModelServiceTier.normalizedSelectedId(dto.serviceTier),
            updatedAt: updatedAt,
            afRun: afRun,
            linkedCardState: linkedCardState,
            archivedAt: dto.archivedAt,
            pinnedAt: dto.pinnedAt,
            createdAt: dto.createdAt?.text,
            isSideChat: dto.isSideChat,
            sideChatParentSessionId: dto.sideChatParentSessionId,
            purpose: dto.purpose?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false ? dto.purpose : nil,
            parentSessionId: dto.parentSessionId?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false ? dto.parentSessionId : nil,
            autonomy: ServerMetaMapper.autonomy(requested: dto.autonomy, effective: dto.effectiveAutonomy),
            sessionMode: dto.sessionMode?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false ? dto.sessionMode : nil,
            hostLoginInUse: dto.hostLoginInUse == true && resolvedAccountId == nil && resolvedProvider != nil,
            forkKind: dto.forkKind,
            contextHandoff: dto.contextHandoff
        )
    }

    static func mapAfRunStates(_ af: AfStateDTO?) -> (byRun: [String: CardState], byProject: [String: [String: CardState]]) {
        var byRun: [String: CardState] = [:]
        var byProject: [String: [String: CardState]] = [:]
        for afProject in af?.projects ?? [] {
            for run in afProject.runs ?? [] {
                let normalized = run.cardState.trimmingCharacters(in: .whitespacesAndNewlines).uppercased()
                if let cardState = CardState(rawValue: normalized) {
                    byRun[run.run] = cardState
                    byProject[afProject.id, default: [:]][run.run] = cardState
                }
            }
        }
        for run in af?.runs ?? [] {
            let normalized = run.cardState.trimmingCharacters(in: .whitespacesAndNewlines).uppercased()
            if let cardState = CardState(rawValue: normalized) {
                byRun[run.run] = cardState
                if let projectId = run.project?.trimmingCharacters(in: .whitespacesAndNewlines), !projectId.isEmpty {
                    byProject[projectId, default: [:]][run.run] = cardState
                }
            }
        }
        return (byRun, byProject)
    }

    static func mapProjectlessSessions(_ snapshot: SnapshotResponseDTO) -> [ProjectSessionSummary] {
        let afRunCardStates = mapAfRunStates(snapshot.af).byRun
        return (snapshot.sessions ?? []).compactMap { dto in
            let archived = (dto.archivedAt ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            let projectId = (dto.projectId ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            let id = dto.id.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !id.isEmpty,
                  archived.isEmpty,
                  dto.status?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() != "archived",
                  projectId.isEmpty,
                  !id.hasPrefix("af:"),
                  !dto.isSideChat,
                  !dto.isWorkTask else {
                return nil
            }
            let role = (dto.role ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            let fallbackName = role.caseInsensitiveCompare("orchestrator") == .orderedSame ? "총괄" : "일반"
            return mapProjectSession(dto, projectName: fallbackName, afRunCardStates: afRunCardStates)
        }.sorted { lhs, rhs in
            let lDate = lhs.updatedAt ?? .distantPast
            let rDate = rhs.updatedAt ?? .distantPast
            if lDate != rDate { return lDate > rDate }
            return lhs.id < rhs.id
        }
    }

    static func mapEverydaySessions(_ snapshot: SnapshotResponseDTO) -> [ProjectSessionSummary] {
        let afRunCardStates = mapAfRunStates(snapshot.af).byRun
        return (snapshot.sessions ?? []).compactMap { dto in
            let archived = (dto.archivedAt ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            let projectId = (dto.projectId ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            guard archived.isEmpty,
                  dto.status?.lowercased() != "archived",
                  projectId.isEmpty,
                  !dto.isSideChat,
                  !dto.isWorkTask else {
                return nil
            }
            let session = mapProjectSession(dto, afRunCardStates: afRunCardStates)
            return session.isEverydayMode ? session : nil
        }.sorted { lhs, rhs in
            let lDate = lhs.updatedAt ?? .distantPast
            let rDate = rhs.updatedAt ?? .distantPast
            if lDate != rDate { return lDate > rDate }
            return lhs.id < rhs.id
        }
    }

    static func mapRegisteredProjects(_ snapshot: SnapshotResponseDTO) -> [ProjectSummary] {
        let afRunStates = mapAfRunStates(snapshot.af)
        let afRunCardStates = afRunStates.byRun
        let afProjectCardStates = afRunStates.byProject
        let activeProjects = (snapshot.projects ?? []).filter {
            ($0.archivedAt ?? "").trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        }
        let activeSessions = (snapshot.sessions ?? []).filter { session in
            let archived = (session.archivedAt ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            let projectId = (session.projectId ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            return archived.isEmpty
                && session.status?.lowercased() != "archived"
                && !projectId.isEmpty
                && !session.isSideChat
                && !session.isWorkTask
        }
        let sessionsByProject = Dictionary(grouping: activeSessions) {
            ($0.projectId ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        }
        return activeProjects.map { project in
            let pathTail = project.path.split(separator: "/").last.map(String.init)
            let displayName = [project.name, pathTail, project.id]
                .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
                .first { !$0.isEmpty } ?? project.id
            let mappedSessions = (sessionsByProject[project.id] ?? [])
                .map { mapProjectSession($0, projectName: displayName, afRunCardStates: afRunCardStates) }
                .sorted { lhs, rhs in
                    let lDate = lhs.updatedAt ?? .distantPast
                    let rDate = rhs.updatedAt ?? .distantPast
                    if lDate != rDate { return lDate > rDate }
                    return lhs.id < rhs.id
                }
            let runStates = afProjectCardStates[project.id].map { Array($0.values) } ?? mappedSessions.compactMap(\.linkedCardState)
            let needsYouCount = runStates.filter { $0 == .needsYou }.count
            let projectState: CardState
            if needsYouCount > 0 {
                projectState = .needsYou
            } else if runStates.contains(.working) {
                projectState = .working
            } else if runStates.contains(.blocked) {
                projectState = .blocked
            } else {
                projectState = .idle
            }
            var summary = ProjectSummary(
                id: project.id,
                name: displayName,
                path: project.path,
                activeSessions: mappedSessions.count,
                needsYouCount: needsYouCount,
                cardState: projectState,
                defaultProvider: project.defaultProvider?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false ? project.defaultProvider : nil,
                defaultModel: project.defaultModel?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false ? project.defaultModel : nil,
                sessions: mappedSessions,
                projectMode: ProjectMode.parse(project.projectMode),
                codeScopeGlobs: project.codeScopeGlobs
            )
            summary.pinned = project.pinned
            summary.isGitRepo = project.isGitRepo
            summary.defaultBranch = project.defaultBranch
            summary.defaultEffort = project.defaultEffort
            summary.autonomy = project.autonomy
            if let github = project.github?.objectValue,
               let owner = github["owner"]?.stringValue,
               let repo = github["repo"]?.stringValue {
                summary.githubRepository = "\(owner)/\(repo)"
            }
            return summary
        }
    }

    static func mapSessionDetail(_ dto: SessionDetailResponseDTO, fallbackSessionId: String) -> ProjectSessionDetail {
        let sessionDto = dto.session ?? SnapshotResponseDTO.SessionDTO(
            id: fallbackSessionId,
            projectId: nil,
            title: nil,
            purpose: nil,
            status: "idle",
            role: nil,
            provider: nil,
            model: nil,
            archivedAt: nil,
            updatedAt: nil,
            createdAt: nil,
            afRun: nil,
            afRunSnake: nil
        )
        let session = mapProjectSession(sessionDto)
        let sortedItems = (dto.items ?? [])
            .sorted { lhs, rhs in
                let lp = lhs.position ?? 0
                let rp = rhs.position ?? 0
                if lp != rp { return lp < rp }
                let ld = lhs.createdAt?.date ?? lhs.updatedAt?.date ?? .distantPast
                let rd = rhs.createdAt?.date ?? rhs.updatedAt?.date ?? .distantPast
                if ld != rd { return ld < rd }
                let lid = lhs.item?.objectValue?["id"]?.stringValue ?? "\(lhs.turnId ?? "")-\(lp)"
                let rid = rhs.item?.objectValue?["id"]?.stringValue ?? "\(rhs.turnId ?? "")-\(rp)"
                return lid < rid
            }
        let turnStatesById: [String: SessionMessageTurnState] = Dictionary(
            (dto.turns ?? []).compactMap { turn -> (String, SessionMessageTurnState)? in
                guard let id = turn.id?.trimmingCharacters(in: .whitespacesAndNewlines), !id.isEmpty else {
                    return nil
                }
                let state: SessionMessageTurnState
                switch turn.status?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
                case "queued":
                    state = .queued
                case "cancelled", "canceled":
                    state = .cancelled
                default:
                    state = .sent
                }
                return (id, state)
            },
            uniquingKeysWith: { _, latest in latest }
        )
        let automaticTurnIds = CompletionCheckMapper.automaticTurnIds(
            items: sortedItems, turns: dto.turns ?? [], sessionId: session.id
        )
        let mappedMessages = sortedItems.map { entry -> ProjectSessionMessage? in
            if CompletionCheckMapper.isAutomaticMessage(entry, automaticTurnIds: automaticTurnIds) {
                return nil
            }
            let cleanTurnId = entry.turnId?.trimmingCharacters(in: .whitespacesAndNewlines)
            let turnState = cleanTurnId.flatMap { turnStatesById[$0] } ?? .sent
            return mapSessionItem(entry, turnState: turnState)
        }
        let rawMessages = mappedMessages.compactMap { $0 }
        let queuedUserMessages = rawMessages.filter { $0.role == .user && $0.turnState == .queued }
        let regularMessages = rawMessages.filter { !($0.role == .user && $0.turnState == .queued) }
        let messages = regularMessages + queuedUserMessages
        let sentMessageIds = mappedMessages.map { ($0?.turnState.isSent == true) ? $0?.id : nil }
        let reportedTodoLists = sortedItems.compactMap(mapSessionTodoList)
        let observedSubagents = SessionObservedSubagent.sanitizedControls(
            sortedItems.compactMap(mapSessionSubagent),
            sessionId: session.id
        )
        let activityCards = sortedItems.compactMap(mapSessionActivityCard)
        let followups = mapSessionFollowups(from: sortedItems, turnStatesById: turnStatesById)
        let queuedMessages = (dto.queuedMessages ?? []).map {
            mapQueuedMessage($0, fallbackSessionId: session.id)
        }
        return ProjectSessionDetail(
            session: session,
            messages: messages,
            reportedTodoLists: reportedTodoLists,
            activeTodoPlan: dto.activeTodoPlan,
            observedSubagents: observedSubagents,
            userQuestions: mapSessionUserQuestions(sortedItems) { entry in
                if CompletionCheckMapper.isAutomaticMessage(entry, automaticTurnIds: automaticTurnIds) {
                    return nil
                }
                let cleanTurnId = entry.turnId?.trimmingCharacters(in: .whitespacesAndNewlines)
                let turnState = cleanTurnId.flatMap { turnStatesById[$0] } ?? .sent
                guard let mapped = mapSessionItem(entry, turnState: turnState), mapped.turnState.isSent else {
                    return nil
                }
                return mapped.id
            },
            followups: followups,
            queuedMessages: queuedMessages,
            completionChecks: CompletionCheckMapper.map(
                sortedItems,
                messageIds: sentMessageIds,
                sessionId: session.id
            ),
            automaticReturns: CompletionCheckMapper.automaticReturns(
                sortedItems,
                messageIds: sentMessageIds,
                automaticTurnIds: automaticTurnIds,
                sessionId: session.id
            ),
            activeTurnStartedAt: SessionTurnDTO.activeStart(in: dto.turns ?? []),
            activeTurnId: SessionTurnDTO.activeTurnId(in: dto.turns ?? []),
            supplements: ServerMetaMapper.supplements(dto),
            activityCards: activityCards,
            workTasks: dto.workTasks,
            hasMoreTurns: dto.hasMoreTurns ?? ((dto.earlierTurns ?? 0) > 0),
            earlierTurns: dto.earlierTurns ?? 0,
            oldestTurnId: dto.turns?.first(where: { $0.id?.isEmpty == false })?.id
                ?? sortedItems.first(where: { $0.turnId?.isEmpty == false })?.turnId,
            pendingToolProgressLabel: extractPendingToolProgressLabel(from: sortedItems)
        )
    }

    private static func extractPendingToolProgressLabel(from sortedItems: [SessionItemDTO]) -> String? {
        let pendingStatuses: Set<String> = ["pending", "running", "in_progress", "waiting", "starting"]
        let toolKinds: Set<String> = ["tool_call", "toolcall", "mcp_tool_call", "mcptoolcall", "command_execution", "commandexecution", "command", "file_change", "filechange"]
        for entry in sortedItems.reversed() {
            guard let obj = entry.item?.objectValue else { continue }
            let kind = (obj["kind"]?.stringValue ?? "").trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            guard toolKinds.contains(kind) else { continue }
            let status = (obj["status"]?.stringValue ?? "").trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            guard pendingStatuses.contains(status) else { continue }
            let candidates = [
                obj["label"]?.stringValue,
                obj["progressLabel"]?.stringValue,
                obj["title"]?.stringValue,
                obj["toolName"]?.stringValue,
                obj["name"]?.stringValue
            ]
            if let label = candidates
                .compactMap({ $0?.trimmingCharacters(in: .whitespacesAndNewlines) })
                .first(where: { !$0.isEmpty }) {
                return label
            }
        }
        return nil
    }

    static func mapQueuedMessage(_ dto: QueuedMessageDTO, fallbackSessionId: String) -> QueuedSessionMessage {
        let text: String
        let attachmentCount: Int
        if let raw = dto.input?.stringValue {
            text = raw
            attachmentCount = 0
        } else if let obj = dto.input?.objectValue {
            text = obj["text"]?.stringValue
                ?? obj["prompt"]?.stringValue
                ?? obj["content"]?.stringValue
                ?? ""
            attachmentCount = obj["attachments"]?.arrayValue?.count ?? 0
        } else {
            text = ""
            attachmentCount = 0
        }
        let cleanTurnId = dto.turnId?.trimmingCharacters(in: .whitespacesAndNewlines)
        let resolvedTurnId: String?
        if let cleanTurnId, !cleanTurnId.isEmpty {
            resolvedTurnId = cleanTurnId
        } else if dto.id.hasPrefix("turn-") {
            let suffix = String(dto.id.dropFirst("turn-".count)).trimmingCharacters(in: .whitespacesAndNewlines)
            resolvedTurnId = suffix.isEmpty ? nil : suffix
        } else {
            resolvedTurnId = nil
        }
        return QueuedSessionMessage(
            id: dto.id,
            sessionId: dto.sessionId ?? fallbackSessionId,
            text: text,
            sender: dto.sender,
            createdAt: dto.createdAt?.date,
            editable: dto.editable,
            attachmentCount: attachmentCount,
            turnId: resolvedTurnId,
            state: dto.state
        )
    }

    static func mapSessionFollowups(itemObj: [String: JsonValue], turnId: String?, fallbackId: String = "followups") -> SessionFollowups? {
        let kind = (itemObj["kind"]?.stringValue ?? "").trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard kind == "followups" else { return nil }
        let rawSuggestions = itemObj["suggestions"]?.arrayValue ?? []
        let parsed: [FollowupSuggestion] = rawSuggestions.compactMap { entry in
            guard let obj = entry.objectValue,
                  let prompt = obj["prompt"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !prompt.isEmpty else {
                return nil
            }
            let label = obj["label"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines)
            return FollowupSuggestion(prompt: prompt, label: (label?.isEmpty == false) ? label : nil)
        }
        guard !parsed.isEmpty else { return nil }
        let rawId = itemObj["id"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines)
        let itemId = (rawId?.isEmpty == false) ? rawId! : fallbackId
        let cleanTurn = turnId?.trimmingCharacters(in: .whitespacesAndNewlines)
        let result = SessionFollowups(
            itemId: itemId,
            turnId: (cleanTurn?.isEmpty == false) ? cleanTurn : nil,
            suggestions: parsed
        )
        return result.suggestions.isEmpty ? nil : result
    }

    static func mapSessionFollowups(
        from sortedItems: [SessionItemDTO],
        turnStatesById: [String: SessionMessageTurnState] = [:]
    ) -> SessionFollowups? {
        var latest: SessionFollowups?
        var latestTurnId: String?
        for entry in sortedItems {
            guard let obj = entry.item?.objectValue else { continue }
            let kind = (obj["kind"]?.stringValue ?? "").trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            let cleanTurn = entry.turnId?.trimmingCharacters(in: .whitespacesAndNewlines)
            let entryTurnId = (cleanTurn?.isEmpty == false) ? cleanTurn : nil
            switch kind {
            case "user_message", "assistant_message", "agent_message":
                let itemStatus = (obj["status"]?.stringValue ?? "")
                    .trimmingCharacters(in: .whitespacesAndNewlines)
                    .lowercased()
                let resolvedState: SessionMessageTurnState
                switch itemStatus {
                case "cancelled", "canceled":
                    resolvedState = .cancelled
                case "queued":
                    resolvedState = .queued
                default:
                    resolvedState = entryTurnId.flatMap { turnStatesById[$0] } ?? .sent
                }
                guard resolvedState.isSent else { continue }
                latest = nil
                if let entryTurnId { latestTurnId = entryTurnId }
            case "followups":
                if let latestTurnId, let entryTurnId, entryTurnId != latestTurnId {
                    continue
                }
                let fallbackId = "\(entryTurnId ?? "turn")-followups-\(entry.position ?? 0)"
                if let mapped = mapSessionFollowups(itemObj: obj, turnId: entryTurnId, fallbackId: fallbackId) {
                    latest = mapped
                }
            default:
                continue
            }
        }
        return latest
    }

    private static func extractAttachmentSummary(_ value: JsonValue?) -> String? {
        guard let attachments = value?.arrayValue, !attachments.isEmpty else { return nil }
        let labels = attachments.compactMap { entry -> String? in
            if let obj = entry.objectValue {
                let direct = [
                    obj["name"]?.stringValue,
                    obj["filename"]?.stringValue,
                    obj["fileName"]?.stringValue,
                    obj["title"]?.stringValue
                ]
                    .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
                    .first { !$0.isEmpty }
                if let direct { return direct }
                let pathLabel = obj["path"]?.stringValue?
                    .trimmingCharacters(in: .whitespacesAndNewlines)
                    .split(separator: "/")
                    .last
                    .map(String.init)?
                    .trimmingCharacters(in: .whitespacesAndNewlines)
                return [pathLabel, obj["url"]?.stringValue, obj["kind"]?.stringValue]
                    .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
                    .first { !$0.isEmpty }
            }
            let trimmed = (entry.stringValue ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            return trimmed.isEmpty ? nil : trimmed
        }
        if labels.isEmpty {
            return "첨부 파일 \(attachments.count)개"
        }
        if labels.count == attachments.count {
            return "첨부 파일: \(labels.joined(separator: ", "))"
        }
        return "첨부 파일 \(attachments.count)개: \(labels.joined(separator: ", "))"
    }

    private static func formatSessionMessageContent(_ text: String?, attachments: JsonValue?) -> String? {
        let trimmedText = (text ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        let attachmentSummary = extractAttachmentSummary(attachments)
        switch (trimmedText.isEmpty, attachmentSummary) {
        case (true, nil):
            return nil
        case (true, let summary?):
            return summary
        case (false, nil):
            return trimmedText
        case (false, let summary?):
            return "\(trimmedText)\n\n\(summary)"
        }
    }

    private static func genuiBlocksJson(of entry: SessionItemDTO, decoded: JsonValue?) -> String? {
        switch entry.genuiSource {
        case .decoded: return encodedJson(decoded)
        case .response(let source): return source
        }
    }

    private static func encodedJson(_ value: JsonValue?) -> String? {
        guard let value, let data = try? JSONEncoder().encode(value) else { return nil }
        return String(data: data, encoding: .utf8)
    }

    private static func extractStructuredAttachments(_ value: JsonValue?) -> [SessionMessageAttachment] {
        guard let attachments = value?.arrayValue, !attachments.isEmpty else { return [] }
        return attachments.map { entry in
            if let obj = entry.objectValue {
                let directName = [
                    obj["name"]?.stringValue,
                    obj["filename"]?.stringValue,
                    obj["fileName"]?.stringValue,
                    obj["title"]?.stringValue
                ]
                    .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
                    .first { !$0.isEmpty }
                let pathName = obj["path"]?.stringValue?
                    .trimmingCharacters(in: .whitespacesAndNewlines)
                    .split(separator: "/")
                    .last
                    .map(String.init)?
                    .trimmingCharacters(in: .whitespacesAndNewlines)
                let resolvedName = directName ?? (pathName?.isEmpty == false ? pathName : nil)
                let mimeType = [
                    obj["mimeType"]?.stringValue,
                    obj["mediaType"]?.stringValue,
                    obj["contentType"]?.stringValue
                ]
                    .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
                    .first { !$0.isEmpty }
                let sizeBytes: Int?
                if let intVal = obj["sizeBytes"]?.intValue {
                    sizeBytes = intVal
                } else if let intVal = obj["size_bytes"]?.intValue {
                    sizeBytes = intVal
                } else {
                    sizeBytes = nil
                }
                let kind = [
                    obj["kind"]?.stringValue,
                    obj["type"]?.stringValue
                ]
                    .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
                    .first { !$0.isEmpty }
                return SessionMessageAttachment(
                    name: resolvedName,
                    mimeType: mimeType,
                    sizeBytes: sizeBytes,
                    kind: kind
                )
            }
            let trimmed = (entry.stringValue ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            return SessionMessageAttachment(name: trimmed.isEmpty ? nil : trimmed)
        }
    }

    private static func mapSessionItem(
        _ entry: SessionItemDTO,
        turnState: SessionMessageTurnState = .sent
    ) -> ProjectSessionMessage? {
        guard let obj = entry.item?.objectValue else { return nil }
        let kind = (obj["kind"]?.stringValue ?? "").trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let id = obj["id"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false
            ? obj["id"]!.stringValue!
            : "\(entry.turnId ?? "turn")-\(entry.position ?? 0)"
        let turnId = entry.turnId?.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanTurnId = (turnId?.isEmpty == false) ? turnId : nil
        let threadId = entry.threadId?.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanThreadId = (threadId?.isEmpty == false) ? threadId : nil
        let rawClientId = obj["clientMessageId"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines)
        let clientMessageId = (rawClientId?.isEmpty == false) ? rawClientId : nil
        let createdAt = entry.createdAt?.date ?? entry.updatedAt?.date
        let itemStatus = (obj["status"]?.stringValue ?? "")
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        let resolvedTurnState: SessionMessageTurnState
        switch itemStatus {
        case "cancelled", "canceled":
            resolvedTurnState = .cancelled
        case "queued":
            resolvedTurnState = .queued
        default:
            resolvedTurnState = turnState
        }
        switch kind {
        case "user_message":
            let text = [
                obj["input"]?.objectValue?["text"]?.stringValue,
                obj["text"]?.stringValue
            ]
                .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
                .first { !$0.isEmpty }
            let attachments = obj["input"]?.objectValue?["attachments"] ?? obj["attachments"]
            let hasAttachments = (attachments?.arrayValue?.isEmpty == false)
            let structuredAttachments = extractStructuredAttachments(attachments)
            guard let content = formatSessionMessageContent(text, attachments: attachments) else { return nil }
            let deliveryOrigin = mapSideChatDeliveryOrigin(obj["sideChatDelivery"], fallbackText: text)
            let deliveryStatus = SideChatDeliveryStatus(wire: obj["deliveryStatus"]?.stringValue)
                ?? SideChatDeliveryStatus(wire: obj["sideChatDelivery"]?.objectValue?["deliveryStatus"]?.stringValue)
            return ProjectSessionMessage(
                id: id,
                turnId: cleanTurnId,
                clientMessageId: clientMessageId,
                role: .user,
                content: content,
                rawText: text ?? "",
                attachments: structuredAttachments,
                createdAt: createdAt,
                turnState: resolvedTurnState,
                hasAttachments: hasAttachments,
                sideChatDelivery: deliveryOrigin,
                sideChatDeliveryStatus: deliveryStatus
            )
        case "assistant_message", "agent_message":
            let text = [
                obj["text"]?.stringValue,
                obj["content"]?.stringValue,
                obj["output"]?.objectValue?["text"]?.stringValue
            ]
                .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
                .first { !$0.isEmpty }
            let attachments = obj["attachments"] ?? obj["output"]?.objectValue?["attachments"]
            let hasAttachments = (attachments?.arrayValue?.isEmpty == false)
            let structuredAttachments = extractStructuredAttachments(attachments)
            guard let content = formatSessionMessageContent(text, attachments: attachments) else { return nil }
            let deliveryStatus = SideChatDeliveryStatus(wire: obj["deliveryStatus"]?.stringValue)
                ?? SideChatDeliveryStatus(wire: obj["sideChatDelivery"]?.objectValue?["deliveryStatus"]?.stringValue)
            return ProjectSessionMessage(
                id: id,
                threadId: cleanThreadId,
                turnId: cleanTurnId,
                clientMessageId: clientMessageId,
                role: .assistant,
                content: content,
                rawText: text ?? "",
                attachments: structuredAttachments,
                createdAt: createdAt,
                genuiBlocksJson: genuiBlocksJson(of: entry, decoded: obj["genuiBlocks"]),
                turnState: resolvedTurnState,
                hasAttachments: hasAttachments,
                sideChatDeliveryStatus: deliveryStatus
            )
        case "notice":
            let text = [
                obj["message"]?.stringValue,
                obj["text"]?.stringValue
            ]
                .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
                .first { !$0.isEmpty }
            let rawCode = obj["code"]?.stringValue?
                .trimmingCharacters(in: .whitespacesAndNewlines)
            let noticeCode = (rawCode?.isEmpty == false) ? rawCode : nil
            let parsedHandoff: SessionContextHandoff? = {
                guard noticeCode?.caseInsensitiveCompare(ContextHandoffContract.noticeCode) == .orderedSame,
                      let dataVal = obj["data"] else {
                    return nil
                }
                let candidate = dataVal.objectValue?["contextHandoff"] ?? dataVal
                guard let encoded = try? JSONEncoder().encode(candidate) else { return nil }
                return try? JSONDecoder().decode(SessionContextHandoff.self, from: encoded)
            }()
            let inlineMediaFallback = noticeCode?.caseInsensitiveCompare("inline_media_omitted") == .orderedSame
                ? "이전 그림 용량이 한도를 넘어, 이번 응답은 이전 그림을 빼고 글 기록만 넘겨 새 대화로 이어갑니다. 원래 그림 파일과 대화 기록은 그대로 남아 있습니다."
                : nil
            let resolvedText = text ?? inlineMediaFallback ?? (parsedHandoff != nil ? "컨텍스트 인계" : nil)
            guard let resolvedText else { return nil }
            let rawLevel = obj["level"]?.stringValue?
                .trimmingCharacters(in: .whitespacesAndNewlines)
                .lowercased()
            let level = (rawLevel?.isEmpty == false) ? rawLevel : nil
            return ProjectSessionMessage(
                id: id,
                threadId: cleanThreadId,
                turnId: cleanTurnId,
                role: .system,
                content: resolvedText,
                createdAt: createdAt,
                turnState: resolvedTurnState,
                isNotice: true,
                noticeLevel: level,
                noticeCode: noticeCode,
                contextHandoff: parsedHandoff
            )
        case "error":
            let text = [
                obj["error"]?.objectValue?["message"]?.stringValue,
                obj["text"]?.stringValue
            ]
                .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
                .first { !$0.isEmpty }
            guard let text else { return nil }
            return ProjectSessionMessage(id: id, role: .system, content: text, createdAt: createdAt, isError: true)
        default:
            return nil
        }
    }

    private static func mapSideChatDeliveryOrigin(
        _ value: JsonValue?,
        fallbackText: String?
    ) -> SideChatDeliveryOrigin? {
        if let obj = value?.objectValue,
           let sessionId = obj["sessionId"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines),
           !sessionId.isEmpty {
            let title = obj["title"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            let turnId = obj["turnId"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines)
            return SideChatDeliveryOrigin(
                sessionId: sessionId,
                title: title,
                turnId: (turnId?.isEmpty == false) ? turnId : nil
            )
        }
        guard let fallbackText else { return nil }
        return SideChatDeliveryOrigin.parseFallbackPrefix(from: fallbackText)
    }

    package static func mapSessionActivityCard(_ entry: SessionItemDTO) -> SessionActivityCard? {
        guard let obj = entry.item?.objectValue else { return nil }
        let rawKind = (obj["kind"]?.stringValue ?? obj["type"]?.stringValue ?? "")
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        let rawToolKind = obj["toolKind"]?.stringValue?
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        let kind: SessionActivityCardKind
        switch rawKind {
        case "command_execution", "commandexecution", "command":
            kind = .command
        case "file_change", "filechange":
            kind = .fileChange
        case "tool_call", "toolcall", "mcp_tool_call", "mcptoolcall":
            if rawToolKind == "command" {
                kind = .command
            } else if rawToolKind == "file_edit" || rawToolKind == "file_change" {
                kind = .fileChange
            } else {
                kind = .toolCall
            }
        default:
            return nil
        }
        let id = obj["id"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false
            ? obj["id"]!.stringValue!
            : "\(entry.turnId ?? "turn")-\(kind.rawValue)-\(entry.position ?? 0)"
        let cleanTurnId = entry.turnId?.trimmingCharacters(in: .whitespacesAndNewlines)
        let status = obj["status"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines)
        let exitCode = obj["exitCode"]?.intValue ?? obj["exit_code"]?.intValue
        let outputText = obj["output"]?.objectValue?["text"]?.stringValue
            ?? obj["output"]?.stringValue
        let rawTitle: String
        let rawDetail: String?
        switch kind {
        case .command:
            rawTitle = [
                obj["command"]?.stringValue,
                obj["title"]?.stringValue,
                obj["toolName"]?.stringValue,
                obj["name"]?.stringValue,
                "명령 실행"
            ]
                .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
                .first { !$0.isEmpty } ?? "명령 실행"
            rawDetail = [
                outputText,
                obj["aggregatedOutput"]?.stringValue,
                obj["stdout"]?.stringValue,
                obj["stderr"]?.stringValue,
                obj["error"]?.objectValue?["message"]?.stringValue
            ]
                .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
                .first { !$0.isEmpty }
        case .fileChange:
            let paths: [String] = (obj["changes"]?.arrayValue ?? []).compactMap {
                $0.objectValue?["path"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines)
            }.filter { !$0.isEmpty }
            let changeDiffs: [String] = (obj["changes"]?.arrayValue ?? []).compactMap {
                $0.objectValue?["diff"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines)
            }.filter { !$0.isEmpty }
            rawTitle = [
                paths.isEmpty ? nil : paths.joined(separator: ", "),
                obj["path"]?.stringValue,
                obj["title"]?.stringValue,
                obj["toolName"]?.stringValue,
                "파일 변경"
            ]
                .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
                .first { !$0.isEmpty } ?? "파일 변경"
            rawDetail = [
                changeDiffs.isEmpty ? nil : changeDiffs.joined(separator: "\n"),
                obj["diff"]?.stringValue,
                outputText,
                obj["summary"]?.stringValue,
                obj["error"]?.objectValue?["message"]?.stringValue
            ]
                .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
                .first { !$0.isEmpty }
        case .toolCall:
            let mcpTool = obj["tool"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines)
            let mcpServer = obj["server"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines)
            let toolName = obj["toolName"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines)
            let combinedMcp: String? = {
                if let mcpServer, !mcpServer.isEmpty, let mcpTool, !mcpTool.isEmpty {
                    return "\(mcpServer).\(mcpTool)"
                }
                return nil
            }()
            rawTitle = [
                obj["title"]?.stringValue,
                combinedMcp,
                mcpTool,
                toolName,
                obj["name"]?.stringValue,
                obj["path"]?.stringValue,
                "도구 호출"
            ]
                .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
                .first { !$0.isEmpty } ?? "도구 호출"
            let deliveryStatus = obj["result"]?.objectValue?["structuredContent"]?.objectValue?["data"]?.objectValue?["deliveryStatus"]?.stringValue
                ?? obj["deliveryStatus"]?.stringValue
                ?? extractDeliveryStatus(fromOutputText: outputText, toolName: mcpTool ?? toolName)
            if let mappedDelivery = SideChatDeliveryStatus(wire: deliveryStatus) {
                rawDetail = "전달 상태: \(mappedDelivery.labelKo)"
            } else {
                rawDetail = [
                    outputText,
                    obj["text"]?.stringValue,
                    obj["summary"]?.stringValue,
                    obj["error"]?.objectValue?["message"]?.stringValue
                ]
                    .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
                    .first { !$0.isEmpty }
            }
        }
        let flaggedRedacted = obj["redacted"]?.boolValue == true
        return SessionActivityCard(
            id: id,
            turnId: (cleanTurnId?.isEmpty == false) ? cleanTurnId : nil,
            position: entry.position,
            kind: kind,
            title: rawTitle,
            detail: rawDetail,
            status: (status?.isEmpty == false) ? status : nil,
            exitCode: exitCode,
            hasRedaction: flaggedRedacted
        )
    }

    private static func extractDeliveryStatus(fromOutputText text: String?, toolName: String?) -> String? {
        guard let toolName, toolName.localizedCaseInsensitiveContains("deliver_to_parent"),
              let text, let data = text.data(using: .utf8),
              let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            return nil
        }
        if let direct = json["deliveryStatus"] as? String {
            return direct
        }
        if let nested = json["data"] as? [String: Any], let status = nested["deliveryStatus"] as? String {
            return status
        }
        return nil
    }

    private static func mapSessionTodoList(_ entry: SessionItemDTO) -> SessionReportedTodoList? {
        guard let obj = entry.item?.objectValue else { return nil }
        let kind = (obj["kind"]?.stringValue ?? "").trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard kind == "todo_list" else { return nil }
        let id = obj["id"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false
            ? obj["id"]!.stringValue!
            : "\(entry.turnId ?? "turn")-todo-\(entry.position ?? 0)"
        let turnId = entry.turnId?.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanTurnId = (turnId?.isEmpty == false) ? turnId : nil
        let status = obj["status"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines) ?? "in_progress"
        let rawTodos = obj["todos"]?.arrayValue ?? []
        let todos: [SessionReportedTodoEntry] = rawTodos.enumerated().compactMap { index, raw in
            guard let itemObj = raw.objectValue else { return nil }
            let text = (itemObj["text"]?.stringValue ?? itemObj["content"]?.stringValue ?? "")
                .trimmingCharacters(in: .whitespacesAndNewlines)
            guard !text.isEmpty else { return nil }
            let todoId = itemObj["id"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false
                ? itemObj["id"]!.stringValue!
                : "\(id)-\(index)"
            let todoStatus = SessionReportedTodoStatus(rawOptional: itemObj["status"]?.stringValue)
            return SessionReportedTodoEntry(id: todoId, text: text, status: todoStatus)
        }
        return SessionReportedTodoList(id: id, turnId: cleanTurnId, status: status, todos: todos)
    }

    private static func mapSessionSubagent(_ entry: SessionItemDTO) -> SessionObservedSubagent? {
        guard let obj = entry.item?.objectValue else { return nil }
        return mapSessionSubagent(itemObj: obj, turnId: entry.turnId, position: entry.position, startedAt: entry.createdAt?.date)
    }

    package static func mapSessionSubagent(
        itemObj obj: [String: JsonValue],
        turnId rawTurnId: String?,
        position: Int?,
        startedAt: Date? = nil
    ) -> SessionObservedSubagent? {
        let kind = (obj["kind"]?.stringValue ?? "").trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard kind == "subagent" else { return nil }
        let id = obj["id"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false
            ? obj["id"]!.stringValue!
            : "\(rawTurnId ?? "turn")-subagent-\(position ?? 0)"
        let turnId = rawTurnId?.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanTurnId = (turnId?.isEmpty == false) ? turnId : nil
        let childThreadId = obj["childThreadId"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines)
            ?? obj["child_thread_id"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines)
            ?? id
        let status = SessionSubagentLifecycleStatus(rawOptional: obj["status"]?.stringValue)
        let agentType = obj["agentType"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines)
        let model = obj["model"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines)
        let waiting: String? = {
            if let raw = obj["waiting"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines), !raw.isEmpty {
                return raw
            }
            if let kind = obj["waiting"]?.objectValue?["kind"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines), !kind.isEmpty {
                return kind
            }
            return nil
        }()
        let unconfirmed = obj["unconfirmed"]?.boolValue == true
        let description = obj["description"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines)
        let summary = obj["summary"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines)
        let statsObj = obj["stats"]?.objectValue
        let stats: SessionSubagentStats?
        if let statsObj {
            let totalTokens = statsObj["totalTokens"]?.intValue
            let toolUses = statsObj["toolUses"]?.intValue
            let durationMs = statsObj["durationMs"]?.intValue
            if totalTokens != nil || toolUses != nil || durationMs != nil {
                stats = SessionSubagentStats(totalTokens: totalTokens, toolUses: toolUses, durationMs: durationMs)
            } else {
                stats = nil
            }
        } else {
            stats = nil
        }
        let rawControllable = obj["controllable"]?.boolValue == true
        let rawControlId = obj["controlId"]?.stringValue
        return SessionObservedSubagent(
            id: id,
            turnId: cleanTurnId,
            childThreadId: childThreadId,
            status: status,
            agentType: (agentType?.isEmpty == false) ? agentType : nil,
            model: (model?.isEmpty == false) ? model : nil,
            waiting: waiting,
            unconfirmed: unconfirmed,
            description: (description?.isEmpty == false) ? description : nil,
            summary: (summary?.isEmpty == false) ? summary : nil,
            stats: stats,
            controllable: rawControllable,
            controlId: rawControlId,
            startedAt: startedAt
        )
    }
}

struct StopSubagentRequestDTO: Encodable, Sendable {
    let itemId: String
    let controlId: String
}

struct StopSubagentResponseDTO: Decodable, Sendable {
    let status: String?
}

public struct BotToolEventDTO: Decodable, Sendable {
    public let kind: String?
    public let type: String?
    public let name: String?
    public let detail: String?
    public let tool: String?
    public let actionClass: String?
    public let summary: String?
    public let status: String?

    private enum CodingKeys: String, CodingKey {
        case kind, type, name, detail, tool, actionClass, summary, status
    }

    public init(
        kind: String? = nil,
        type: String? = nil,
        name: String? = nil,
        detail: String? = nil,
        tool: String? = nil,
        actionClass: String? = nil,
        summary: String? = nil,
        status: String? = nil
    ) {
        self.kind = kind
        self.type = type
        self.name = name
        self.detail = detail
        self.tool = tool
        self.actionClass = actionClass
        self.summary = summary
        self.status = status
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.kind = Self.decodeLossyString(container, forKey: .kind)
        self.type = Self.decodeLossyString(container, forKey: .type)
        self.name = Self.decodeLossyString(container, forKey: .name)
        self.detail = Self.decodeLossyString(container, forKey: .detail)
        self.tool = Self.decodeLossyString(container, forKey: .tool)
        self.actionClass = Self.decodeLossyString(container, forKey: .actionClass)
        self.summary = Self.decodeLossyString(container, forKey: .summary)
        self.status = Self.decodeLossyString(container, forKey: .status)
    }

    private static func decodeLossyString(
        _ container: KeyedDecodingContainer<CodingKeys>,
        forKey key: CodingKeys
    ) -> String? {
        try? container.decodeIfPresent(String.self, forKey: key)
    }
}

public struct BotChatMessageDTO: Decodable, Sendable {
    public let messageId: String
    public let conversationId: String?
    public let botId: String?
    public let seq: Int?
    public let role: String?
    public let content: String
    public let linkedRunId: String?
    public let linkedApprovalId: String?
    public let statusCode: String?
    public let reasonCode: String?
    public let toolEvents: [BotToolEventDTO]
    public let toolCalls: [BotToolEventDTO]
    public let createdAt: FlexibleTimestamp?
    public let contentRevision: Int?
    public let phase: String?
    public let isFinal: Bool?

    private enum CodingKeys: String, CodingKey {
        case messageId, msgId, id
        case conversationId
        case botId
        case seq, seqOrder
        case role
        case content, bodyText, text
        case linkedRunId
        case linkedApprovalId
        case statusCode, status
        case reasonCode
        case toolEvents, toolCalls
        case createdAt
        case contentRevision
        case phase
        case isFinal
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.messageId = (try? container.decodeIfPresent(String.self, forKey: .messageId))
            ?? (try? container.decodeIfPresent(String.self, forKey: .msgId))
            ?? (try? container.decodeIfPresent(String.self, forKey: .id))
            ?? UUID().uuidString
        self.conversationId = try? container.decodeIfPresent(String.self, forKey: .conversationId)
        self.botId = try? container.decodeIfPresent(String.self, forKey: .botId)
        self.seq = (try? container.decodeIfPresent(Int.self, forKey: .seq))
            ?? (try? container.decodeIfPresent(Int.self, forKey: .seqOrder))
        self.role = try? container.decodeIfPresent(String.self, forKey: .role)
        self.content = (try? container.decodeIfPresent(String.self, forKey: .content))
            ?? (try? container.decodeIfPresent(String.self, forKey: .bodyText))
            ?? (try? container.decodeIfPresent(String.self, forKey: .text))
            ?? ""
        self.linkedRunId = try? container.decodeIfPresent(String.self, forKey: .linkedRunId)
        self.linkedApprovalId = try? container.decodeIfPresent(String.self, forKey: .linkedApprovalId)
        self.statusCode = (try? container.decodeIfPresent(String.self, forKey: .statusCode))
            ?? (try? container.decodeIfPresent(String.self, forKey: .status))
        self.reasonCode = try? container.decodeIfPresent(String.self, forKey: .reasonCode)
        self.toolEvents = DtoMapper.decodeLossyToolEvents(from: container, forKey: .toolEvents)
        self.toolCalls = DtoMapper.decodeLossyToolEvents(from: container, forKey: .toolCalls)
        self.createdAt = try? container.decodeIfPresent(FlexibleTimestamp.self, forKey: .createdAt)
        self.contentRevision = try? container.decodeIfPresent(Int.self, forKey: .contentRevision)
        self.phase = try? container.decodeIfPresent(String.self, forKey: .phase)
        self.isFinal = try? container.decodeIfPresent(Bool.self, forKey: .isFinal)
    }
}

public struct BotChatMessagesResponseDTO: Decodable, Sendable {
    public let ok: Bool?
    public let botId: String?
    public let conversationId: String?
    public let messages: [BotChatMessageDTO]

    private enum CodingKeys: String, CodingKey {
        case ok, botId, conversationId, messages, items
    }

    public init(from decoder: Decoder) throws {
        if let directArray = try? decoder.singleValueContainer().decode([BotChatMessageDTO].self) {
            self.ok = true
            self.botId = nil
            self.conversationId = nil
            self.messages = directArray
            return
        }
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.ok = try container.decodeIfPresent(Bool.self, forKey: .ok)
        self.botId = try container.decodeIfPresent(String.self, forKey: .botId)
        self.conversationId = try container.decodeIfPresent(String.self, forKey: .conversationId)
        let primary = try container.decodeIfPresent([BotChatMessageDTO].self, forKey: .messages)
        let fallback = try container.decodeIfPresent([BotChatMessageDTO].self, forKey: .items)
        self.messages = primary ?? fallback ?? []
    }
}

public struct ProviderAccountFailoverPolicyDTO: Codable, Sendable {
    public let autoSwitchOnLimit: Bool?
    public let backupAccountIds: [String]?
    public let ownerAutoRotate: Bool?
    public let proactiveSwitchRemainingPct: Int?

    public init(autoSwitchOnLimit: Bool?, backupAccountIds: [String]?) {
        self.autoSwitchOnLimit = autoSwitchOnLimit
        self.backupAccountIds = backupAccountIds
        self.ownerAutoRotate = nil
        self.proactiveSwitchRemainingPct = nil
    }

    public init(from decoder: Decoder) throws {
        let container = try? decoder.container(keyedBy: CodingKeys.self)
        self.autoSwitchOnLimit = try? container?.decodeIfPresent(Bool.self, forKey: .autoSwitchOnLimit)
        self.backupAccountIds = try? container?.decodeIfPresent([String].self, forKey: .backupAccountIds)
        self.ownerAutoRotate = try? container?.decodeIfPresent(Bool.self, forKey: .ownerAutoRotate)
        self.proactiveSwitchRemainingPct = try? container?.decodeIfPresent(Int.self, forKey: .proactiveSwitchRemainingPct)
    }

    var domain: ProviderFailoverPolicyData {
        ProviderFailoverPolicyData(
            backupAccountIds: backupAccountIds ?? [],
            ownerAutoRotate: ownerAutoRotate ?? false,
            proactiveSwitchRemainingPct: proactiveSwitchRemainingPct
        )
    }
}

public struct ProvidersSettingsDTO: Codable, Sendable {
    public let accountFailover: [String: ProviderAccountFailoverPolicyDTO]?
}

public struct MobileSettingsDTO: Codable, Sendable {
    public let allowConversationAccountSwitch: Bool?
}

public struct CompactionSettingsDTO: Codable, Sendable, Equatable {
    public let autoCompactThresholdPercent: Int?
    public let idleCompactEnabled: Bool?
    public let idleCompactMinUsedPercent: Int?

    public init(
        autoCompactThresholdPercent: Int? = nil,
        idleCompactEnabled: Bool? = nil,
        idleCompactMinUsedPercent: Int? = nil
    ) {
        self.autoCompactThresholdPercent = autoCompactThresholdPercent
        self.idleCompactEnabled = idleCompactEnabled
        self.idleCompactMinUsedPercent = idleCompactMinUsedPercent
    }
}

public struct IdleCompactionPatchRequestDTO: Encodable, Sendable, Equatable {
    public struct Body: Encodable, Sendable, Equatable {
        public let idleCompactEnabled: Bool
        public let idleCompactMinUsedPercent: Int

        public init(idleCompactEnabled: Bool, idleCompactMinUsedPercent: Int) {
            self.idleCompactEnabled = idleCompactEnabled
            self.idleCompactMinUsedPercent = idleCompactMinUsedPercent
        }
    }

    public let compaction: Body

    public init(enabled: Bool, minUsedPercent: Int) {
        self.compaction = Body(idleCompactEnabled: enabled, idleCompactMinUsedPercent: minUsedPercent)
    }
}

public struct FollowupsSettingsDTO: Codable, Sendable {
    public let enabled: Bool?
    public let sendOnClick: Bool?

    public init(enabled: Bool? = nil, sendOnClick: Bool? = nil) {
        self.enabled = enabled
        self.sendOnClick = sendOnClick
    }

    public var domain: FollowupsSettings {
        FollowupsSettings(enabled: enabled ?? true, sendOnClick: sendOnClick ?? false)
    }
}

public struct ModelsSettingsDTO: Codable, Sendable {
    public let hidden: [String: [String]]?

    public init(hidden: [String: [String]]? = nil) {
        self.hidden = hidden
    }

    public var domain: ModelPreferences {
        var cleanHidden: [String: [String]] = [:]
        for (provider, ids) in hidden ?? [:] {
            let key = provider.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            var seen = Set<String>()
            let values = ids.map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
                .filter { !$0.isEmpty && seen.insert($0).inserted }
            if !key.isEmpty && !values.isEmpty {
                cleanHidden[key] = values
            }
        }
        return ModelPreferences(hidden: cleanHidden)
    }
}

public struct AutonomySettingsDTO: Codable, Sendable, Equatable {
    public let ownerCap: String?
    public let unattendedCap: String?
    public let `default`: String?

    public init(ownerCap: String? = nil, unattendedCap: String? = nil, default: String? = nil) {
        self.ownerCap = ownerCap
        self.unattendedCap = unattendedCap
        self.`default` = `default`
    }
}

public struct DeskSettingsDTO: Codable, Sendable {
    public let providers: ProvidersSettingsDTO?
    public let mobile: MobileSettingsDTO?
    public let autonomy: AutonomySettingsDTO?
    public let compaction: CompactionSettingsDTO?
    public let followups: FollowupsSettingsDTO?
    public let models: ModelsSettingsDTO?

    public init(
        providers: ProvidersSettingsDTO? = nil,
        mobile: MobileSettingsDTO? = nil,
        autonomy: AutonomySettingsDTO? = nil,
        compaction: CompactionSettingsDTO? = nil,
        followups: FollowupsSettingsDTO? = nil,
        models: ModelsSettingsDTO? = nil
    ) {
        self.providers = providers
        self.mobile = mobile
        self.autonomy = autonomy
        self.compaction = compaction
        self.followups = followups
        self.models = models
    }
}

public struct ProviderAccountDetailDTO: Decodable, Sendable {
    public let id, providerKind, providerDisplayName, label, authMode, archivedAt, displayAlias: String?
    public let enabled: Bool?
    public let priority, defaultDisplayNumber: Int?
    public let capabilities: ProviderAccountCapabilities?
}

public struct ProviderAccountUsageMetaDTO: Decodable, Sendable {
    public let fetchedAt: String?
    public let validity: String?
    public let unavailableReason: String?
}

public struct ProviderAccountQuotaSnapshotDTO: Decodable, Sendable {
    public let windows: [UsageLimitsDTO.Window]?
    public let worstRemainingPercent: Double?
    public let status: String?
    public let resetsAt: FlexibleTimestamp?
    public let limitingResetsAt: FlexibleTimestamp?
}

public struct ProviderAccountStatusDTO: Decodable, Sendable {
    public let accountId, authState, verificationState, isolationStatus, failureClass, lastCheckedAt: String?
    public let quotaSnapshot: ProviderAccountQuotaSnapshotDTO?
    public let usage: ProviderAccountUsageMetaDTO?
}

public struct ProviderAccountEnvelopeDTO: Decodable, Sendable {
    public let id: String?
    public let account: ProviderAccountDetailDTO?
    public let status: ProviderAccountStatusDTO?
}

public struct ProviderAccountsResponseDTO: Decodable, Sendable {
    public let accounts: [ProviderAccountEnvelopeDTO]?
    public let providerCapabilities: [String: ProviderAccountCapabilities]?
    public let accountCapabilitiesByProvider: [String: ProviderAccountCapabilities]?
    public let providerDisplayNames: [String: String]?
    public let mobileAllowAccountManagement: Bool?
}

public struct ProjectMaterialItemDTO: Decodable, Sendable {
    public let materialId: String
    public let projectId: String
    public let relPath: String
    public let title: String
    public let kind: ProjectMaterialKind
    public let sizeBytes: Int64
    public let mtime: String
    public let sha256: String
    public let excerpt: String?
    public let truncated: Bool?

    func toDomain() -> ProjectMaterialItem {
        ProjectMaterialItem(
            materialId: materialId,
            projectId: projectId,
            relPath: relPath,
            title: title,
            kind: kind,
            sizeBytes: sizeBytes,
            mtime: mtime,
            sha256: sha256,
            excerpt: excerpt ?? "",
            truncated: truncated ?? false
        )
    }
}

public struct ProjectMaterialsListResponseDTO: Decodable, Sendable {
    public let projectId: String?
    public let items: [ProjectMaterialItemDTO]
    public let truncated: Bool

    private enum CodingKeys: String, CodingKey {
        case projectId
        case items
        case materials
        case truncated
    }

    public init(from decoder: Decoder) throws {
        if let single = try? decoder.singleValueContainer(),
           let direct = try? single.decode([ProjectMaterialItemDTO].self) {
            self.projectId = direct.first?.projectId
            self.items = direct
            self.truncated = false
            return
        }
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.projectId = try container.decodeIfPresent(String.self, forKey: .projectId)
        let primary = try container.decodeIfPresent([ProjectMaterialItemDTO].self, forKey: .items)
        let fallback = try container.decodeIfPresent([ProjectMaterialItemDTO].self, forKey: .materials)
        self.items = primary ?? fallback ?? []
        self.truncated = try container.decodeIfPresent(Bool.self, forKey: .truncated) ?? false
    }

    func toDomain(fallbackProjectId: String) -> ProjectMaterialListResult {
        ProjectMaterialListResult(
            projectId: projectId ?? fallbackProjectId,
            items: items.map { $0.toDomain() },
            truncated: truncated
        )
    }
}

public struct ProjectMaterialPreviewResponseDTO: Decodable, Sendable {
    public let item: ProjectMaterialItemDTO
    public let content: String?
    public let previewAvailable: Bool
    public let truncated: Bool

    private enum CodingKeys: String, CodingKey {
        case material
        case item
        case content
        case previewAvailable
        case truncated
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        let decodedItem: ProjectMaterialItemDTO
        if let wrapped = try container.decodeIfPresent(ProjectMaterialItemDTO.self, forKey: .material) {
            decodedItem = wrapped
        } else if let wrappedItem = try container.decodeIfPresent(ProjectMaterialItemDTO.self, forKey: .item) {
            decodedItem = wrappedItem
        } else {
            decodedItem = try ProjectMaterialItemDTO(from: decoder)
        }
        self.item = decodedItem
        let decodedContent = try container.decodeIfPresent(String.self, forKey: .content)
        self.content = decodedContent
        self.previewAvailable = try container.decodeIfPresent(Bool.self, forKey: .previewAvailable) ?? (decodedContent != nil)
        self.truncated = try container.decodeIfPresent(Bool.self, forKey: .truncated) ?? (decodedItem.truncated ?? false)
    }

    func toDomain() -> ProjectMaterialPreview {
        ProjectMaterialPreview(
            item: item.toDomain(),
            content: content,
            previewAvailable: previewAvailable,
            truncated: truncated
        )
    }
}

public struct BotResultChecklistItemDTO: Decodable, Sendable {
    public let itemId: String
    public let checked: Bool
    public let updatedAt: String

    func toDomain() -> BotResultChecklistItemState {
        BotResultChecklistItemState(
            itemId: itemId,
            checked: checked,
            updatedAt: updatedAt
        )
    }
}

public struct BotResultChecklistResponseDTO: Decodable, Sendable {
    public let botId: String
    public let blockId: String
    public let conversationId: String?
    public let items: [BotResultChecklistItemDTO]
    public let isRunDoneTruth: Bool
    public let createsApproval: Bool

    func toDomain(botId expectedBot: String, blockId expectedBlock: String) throws -> BotResultChecklistSnapshot {
        guard botId == expectedBot, blockId == expectedBlock, !isRunDoneTruth, !createsApproval else {
            throw DomainError.serverRefused(
                code: "invalid_checklist_contract",
                message: "요청한 체크리스트와 응답이 일치하지 않아요."
            )
        }
        return BotResultChecklistSnapshot(
            botId: botId,
            blockId: blockId,
            conversationId: conversationId,
            items: items.map { $0.toDomain() },
            isRunDoneTruth: isRunDoneTruth,
            createsApproval: createsApproval
        )
    }
}

public struct ToggleBotResultChecklistItemRequestDTO: Encodable, Sendable {
    public let checked: Bool
    public let conversationId: String?

    public init(checked: Bool, conversationId: String? = nil) {
        self.checked = checked
        self.conversationId = conversationId
    }
}

extension DtoMapper {
    static func mapPhaseBCapabilities(
        _ dto: SnapshotResponseDTO.CapabilitiesEnvelopeDTO?
    ) -> PhaseBServerCapabilities {
        guard let dto, let rawItems = dto.items else {
            return .unavailable
        }
        var mapped: [String: ServerCapabilityAvailability] = [:]
        for (key, value) in rawItems {
            if value.state == "available" {
                mapped[key] = .available
            } else {
                mapped[key] = .unavailable(reason: value.reason)
            }
        }
        return PhaseBServerCapabilities.resolve(schema: dto.schema, items: mapped)
    }
}
