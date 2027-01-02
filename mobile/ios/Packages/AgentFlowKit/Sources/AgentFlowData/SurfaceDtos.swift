import AgentFlowAGUI
import AgentFlowDomain
import Foundation

// MARK: - GET /api/af/state

public struct AfStateDTO: Decodable, Sendable {
    public struct Waiting: Decodable, Sendable {
        public let kind: String?
        public let since: Double?
        public let retryAt: Double?
        public let retries: Int?

        enum CodingKeys: String, CodingKey {
            case kind, since, retries
            case retryAt = "retry_at"
        }
    }

    public struct Run: Decodable, Sendable {
        public let run: String
        public let project: String?
        public let cardState: String
        public let waiting: Waiting?
        public let actions: [[String: JsonValue]]?

        enum CodingKeys: String, CodingKey {
            case run, project, waiting, actions
            case cardState = "card_state"
        }
    }

    public struct Card: Decodable, Sendable {
        public let key: String
        public let title: String?
        public let run: String?
        public let cardState: String

        enum CodingKeys: String, CodingKey {
            case key, title, run
            case cardState = "card_state"
        }
    }

    public struct PullRequest: Decodable, Sendable {
        public let run: String
        public let sha: String
        public let url: String
        public let merged: Bool
    }

    public struct Project: Decodable, Sendable {
        public let id: String
        public let path: String?
        public let cards: [Card]?
        public let runs: [Run]?
        public let prs: [PullRequest]?
        public let hold: HoldDTO?
    }

    public struct HoldDTO: Decodable, Sendable {
        public let mode: String?
    }

    public let projects: [Project]?
    public let cards: [Card]?
    public let runs: [Run]?
    public let hold: HoldDTO?
}

public struct AfOperationResultDTO: Decodable, Sendable {
    public let code: Int
    public let stdout: String?
    public let stderr: String?
    public let timedOut: Bool?
}

// MARK: - Usage

public struct UsageReportDTO: Decodable, Sendable {
    public struct Totals: Decodable, Sendable {
        public let costUsd: Double
        public let resolvedCostUsd: Double?
        public let costStatus: String?
        public let usageStatus: String?
        public let inputTokens: Int?
        public let outputTokens: Int?
        public let cacheReadTokens: Int?
        public let cacheWriteTokens: Int?
        public let totalTokens: Int?
        let unpricedTurns: Int?
    }

    public struct Series: Decodable, Sendable {
        public let key: String?
        public let label: String?
        public let costUsd: Double?
        public let resolvedCostUsd: Double?
        public let costStatus: String?
        public let unpricedTurns: Int?
        public let tokens: Int?
        public let dailyCostUsd: [Double]
        public let dailyResolvedCostUsd: [Double?]?
        public let dailyTokens: [Int]?
    }

    public struct AccountTotals: Decodable, Sendable {
        public let inputTokens: Int?
        public let outputTokens: Int?
        public let cacheReadTokens: Int?
        public let cacheWriteTokens: Int?
        public let reasoningTokens: Int?
        public let totalTokens: Int?
        public let costUsd: Double?
        public let resolvedCostUsd: Double?
        public let costStatus: String?
        public let unpricedTurns: Int?
        public let turns: Int?
    }

    public struct AccountBucket: Decodable, Sendable {
        public let key: String?
        public let hostId: String?
        public let provider: String
        public let accountId: String
        public let label: String?
        public let accountSource: String?
        public let totals: AccountTotals
    }

    public struct DayBucket: Decodable, Sendable {
        public let key: String
        public let totals: AccountTotals
    }

    public struct DailyAccountRow: Decodable, Sendable {
        public let date: String
        public let hostId: String?
        public let provider: String
        public let accountId: String
        public let label: String?
        public let accountSource: String?
        public let totals: AccountTotals
    }

    public let timezone: String?
    public let days: [String]
    public let totals: Totals
    public let previousTotals: Totals?
    public let series: [String: [Series]]?
    public let billing: [String: String]?
    public let byDay: [DayBucket]?
    public let byAccount: [AccountBucket]?
    public let dailyByAccount: [DailyAccountRow]?
}

public struct UsageLimitsDTO: Decodable, Sendable {
    public struct Window: Decodable, Sendable {
        public let provider: String
        public let accountId: String?
        public let accountLabel: String?
        public let windowId: String
        public let label: String
        public let status: String
        public let usedPercent: Double?
        public let resetsAt: FlexibleTimestamp?
        public let windowMinutes: Int?
        public let stale: Bool?
        public let observedAt: FlexibleTimestamp?
        public let usedPercentAt: FlexibleTimestamp?
    }

    public struct SummaryEntry: Decodable, Sendable {
        public let provider: String
        public let accountId: String?
        public let displayName: String?
        public let accountLabel: String?
        public let state: String?
        public let validity: String?
        public let unavailableReason: String?
        public let nextFetchAllowedAt: FlexibleTimestamp?
        public let manualRefreshAllowed: Bool?
        public let minIntervalSeconds: Int?
    }

    public struct Summary: Decodable, Sendable {
        public let refreshAfterSeconds: Int?
        public let entries: [SummaryEntry]?
    }

    public let windows: [Window]
    public let warnPercent: Int?
    public let billing: [String: String]?
    public let summary: Summary?
}

public struct UsageBudgetsDTO: Decodable, Sendable {
    public struct Budget: Decodable, Sendable {
        public let id: String
        public let projectId: String?
        public let period: String
        public let limitUsd: Double
        public let warnAtPercent: Int?
    }

    public struct Status: Decodable, Sendable {
        public let budget: Budget
        public let spentUsd: Double
        public let state: String
    }

    public let budgets: [Status]
}

// MARK: - Incidents

public struct IncidentsOverviewDTO: Decodable, Sendable {
    public struct Draft: Decodable, Sendable {
        public let draftId: String
        public let contractId: String
        public let reasonCode: String
        public let status: String
        public let ownerRepo: String
        public let uniqueOccurrenceCount: Int
        public let linkedIssue: String?
        public let isPrivateFlag: Bool

        private enum CodingKeys: String, CodingKey {
            case draftId = "draft_id"
            case draftIdCamel = "draftId"
            case id
            case contractId = "contract_id"
            case contractIdCamel = "contractId"
            case reasonCode = "reason_code"
            case reasonCodeCamel = "reasonCode"
            case title
            case summary
            case status
            case action
            case ownerRepo = "owner_repo"
            case ownerRepoCamel = "ownerRepo"
            case uniqueOccurrenceCount = "unique_occurrence_count"
            case uniqueOccurrenceCountCamel = "uniqueOccurrenceCount"
            case linkedIssue = "linked_issue"
            case linkedIssueCamel = "linkedIssue"
            case isPrivate = "is_private"
            case isPrivateCamel = "isPrivate"
            case priv = "private"
            case data
        }

        public init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            let nested = try c.decodeIfPresent([String: JsonValue].self, forKey: .data)
            func nestedStr(_ key: String) -> String? {
                if case .string(let s) = nested?[key] { return s }
                return nil
            }
            func nestedInt(_ key: String) -> Int? {
                switch nested?[key] {
                case .int(let n): return Int(n)
                case .double(let d): return Int(d)
                default: return nil
                }
            }
            func nestedBool(_ key: String) -> Bool? {
                if case .bool(let b) = nested?[key] { return b }
                return nil
            }

            draftId = try c.decodeIfPresent(String.self, forKey: .draftId)
                ?? c.decodeIfPresent(String.self, forKey: .draftIdCamel)
                ?? c.decodeIfPresent(String.self, forKey: .id)
                ?? nestedStr("draft_id")
                ?? nestedStr("draftId")
                ?? ""
            contractId = try c.decodeIfPresent(String.self, forKey: .contractId)
                ?? c.decodeIfPresent(String.self, forKey: .contractIdCamel)
                ?? nestedStr("contract_id")
                ?? nestedStr("contractId")
                ?? "-"
            reasonCode = try c.decodeIfPresent(String.self, forKey: .reasonCode)
                ?? c.decodeIfPresent(String.self, forKey: .reasonCodeCamel)
                ?? c.decodeIfPresent(String.self, forKey: .title)
                ?? c.decodeIfPresent(String.self, forKey: .summary)
                ?? nestedStr("reason_code")
                ?? nestedStr("reasonCode")
                ?? "-"
            status = try c.decodeIfPresent(String.self, forKey: .status)
                ?? c.decodeIfPresent(String.self, forKey: .action)
                ?? nestedStr("status")
                ?? "draft"
            ownerRepo = try c.decodeIfPresent(String.self, forKey: .ownerRepo)
                ?? c.decodeIfPresent(String.self, forKey: .ownerRepoCamel)
                ?? nestedStr("owner_repo")
                ?? nestedStr("ownerRepo")
                ?? ""
            uniqueOccurrenceCount = try c.decodeIfPresent(Int.self, forKey: .uniqueOccurrenceCount)
                ?? c.decodeIfPresent(Int.self, forKey: .uniqueOccurrenceCountCamel)
                ?? nestedInt("unique_occurrence_count")
                ?? nestedInt("uniqueOccurrenceCount")
                ?? 1
            linkedIssue = try c.decodeIfPresent(String.self, forKey: .linkedIssue)
                ?? c.decodeIfPresent(String.self, forKey: .linkedIssueCamel)
                ?? nestedStr("linked_issue")
                ?? nestedStr("linkedIssue")
            isPrivateFlag = try c.decodeIfPresent(Bool.self, forKey: .isPrivate)
                ?? c.decodeIfPresent(Bool.self, forKey: .isPrivateCamel)
                ?? c.decodeIfPresent(Bool.self, forKey: .priv)
                ?? nestedBool("is_private")
                ?? nestedBool("isPrivate")
                ?? nestedBool("private")
                ?? false
        }
    }

    public struct NonDefect: Decodable, Sendable {
        public let occurrenceId: String?

        enum CodingKeys: String, CodingKey {
            case occurrenceId = "occurrence_id"
        }
    }

    public let drafts: [Draft]
    public let privateDrafts: [Draft]
    public let unobserved: [NonDefect]
    public let envOnly: [NonDefect]
    public let publishSupported: Bool

    private enum CodingKeys: String, CodingKey {
        case drafts, privateDrafts, unobserved, envOnly, incidents, publishSupported
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let explicitPrivate = try c.decodeIfPresent([Draft].self, forKey: .privateDrafts) ?? []
        var shared: [Draft] = []
        var priv: [Draft] = explicitPrivate

        if let arr = try? c.decodeIfPresent([Draft].self, forKey: .drafts) {
            shared = arr
        } else if let dict = try? c.decodeIfPresent([String: Draft].self, forKey: .drafts) {
            for (_, item) in dict.sorted(by: { $0.key < $1.key }) {
                if item.isPrivateFlag {
                    priv.append(item)
                } else {
                    shared.append(item)
                }
            }
        }
        if shared.isEmpty && priv.isEmpty,
           let storeIncidents = try? c.decodeIfPresent([Draft].self, forKey: .incidents) {
            for item in storeIncidents {
                if item.isPrivateFlag {
                    priv.append(item)
                } else {
                    shared.append(item)
                }
            }
        }
        drafts = shared
        privateDrafts = priv
        unobserved = try c.decodeIfPresent([NonDefect].self, forKey: .unobserved) ?? []
        envOnly = try c.decodeIfPresent([NonDefect].self, forKey: .envOnly) ?? []
        publishSupported = try c.decodeIfPresent(Bool.self, forKey: .publishSupported) ?? false
    }
}

// MARK: - Rooms, network devices, evidence

public struct RoomMemberDetailDTO: Decodable, Sendable {
    public let botId: String
    public let ordinal: Int?
    public let displayName: String?
    public let slug: String?
    public let role: String?
    public let provider: String?
    public let model: String?
    public let state: String?
    public let avatarSeed: String?
}

public struct RoomMessageDTO: Decodable, Sendable {
    private struct ExecutionHold: Decodable {
        let reason: String
        let clientMessageId: String
    }
    public let heldClientMessageId: String?
    public let messageId: String
    public let roomId: String?
    public let senderRole: String
    public let senderBotId: String?
    public let content: String
    public let hop: Int?
    public let turnSeq: Int?
    public let handoffTo: String?
    public let handoffSummary: String?
    public let inRoomHandoff: Bool?
    public let qaRequestId: String?
    public let provider: String?
    public let model: String?
    public let status: String?
    public let toolEvents: [BotToolEventDTO]
    public let toolCalls: [BotToolEventDTO]
    public let createdAt: FlexibleTimestamp?
    public let contentRevision: Int?
    public let durationMs: Int?
    public let clientMessageId: String?
    public let requestId: String?

    private enum CodingKeys: String, CodingKey {
        case executionHold
        case messageId
        case msgId
        case roomId
        case senderRole
        case originClass
        case senderBotId
        case authorRef
        case content
        case bodyText
        case hop
        case turnSeq
        case seqOrder
        case handoffTo
        case handoffSummary
        case inRoomHandoff
        case qaRequestId
        case provider
        case model
        case status
        case toolEvents
        case toolCalls
        case createdAt
        case contentRevision
        case durationMs
        case elapsedMs
        case clientMessageId
        case requestId
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        let hold = try? container.decode(ExecutionHold.self, forKey: .executionHold)
        self.heldClientMessageId = hold.flatMap {
            $0.reason == "sender_corrected" && !$0.clientMessageId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                ? $0.clientMessageId : nil
        }
        let resolvedId = try container.decodeIfPresent(String.self, forKey: .messageId)
            ?? container.decodeIfPresent(String.self, forKey: .msgId)
            ?? UUID().uuidString
        self.messageId = resolvedId
        self.roomId = try container.decodeIfPresent(String.self, forKey: .roomId)
        let explicitRole = try container.decodeIfPresent(String.self, forKey: .senderRole)
        let legacyOrigin = try container.decodeIfPresent(String.self, forKey: .originClass)
        let resolvedRole: String
        if let explicitRole, !explicitRole.isEmpty {
            resolvedRole = explicitRole
        } else if let legacyOrigin, !legacyOrigin.isEmpty {
            switch legacyOrigin.lowercased() {
            case "owner", "user": resolvedRole = "user"
            case "bot", "assistant": resolvedRole = "assistant"
            case "system": resolvedRole = "system"
            default: resolvedRole = legacyOrigin
            }
        } else {
            resolvedRole = "assistant"
        }
        self.senderRole = resolvedRole
        let explicitBotId = try container.decodeIfPresent(String.self, forKey: .senderBotId)
        let legacyAuthor = try container.decodeIfPresent(String.self, forKey: .authorRef)
        if let explicitBotId, !explicitBotId.isEmpty {
            self.senderBotId = explicitBotId
        } else if let legacyAuthor, !legacyAuthor.isEmpty,
                  legacyAuthor.lowercased() != "owner",
                  legacyAuthor.lowercased() != "user",
                  legacyAuthor.lowercased() != "system" {
            self.senderBotId = legacyAuthor
        } else {
            self.senderBotId = nil
        }
        self.content = try container.decodeIfPresent(String.self, forKey: .content)
            ?? container.decodeIfPresent(String.self, forKey: .bodyText)
            ?? ""
        self.hop = try container.decodeIfPresent(Int.self, forKey: .hop)
        self.turnSeq = try container.decodeIfPresent(Int.self, forKey: .turnSeq)
            ?? container.decodeIfPresent(Int.self, forKey: .seqOrder)
        self.handoffTo = try container.decodeIfPresent(String.self, forKey: .handoffTo)
        self.handoffSummary = try container.decodeIfPresent(String.self, forKey: .handoffSummary)
        self.inRoomHandoff = try container.decodeIfPresent(Bool.self, forKey: .inRoomHandoff)
        self.qaRequestId = try container.decodeIfPresent(String.self, forKey: .qaRequestId)
        self.provider = try container.decodeIfPresent(String.self, forKey: .provider)
        self.model = try container.decodeIfPresent(String.self, forKey: .model)
        self.status = try container.decodeIfPresent(String.self, forKey: .status)
        self.toolEvents = DtoMapper.decodeLossyToolEvents(from: container, forKey: .toolEvents)
        self.toolCalls = DtoMapper.decodeLossyToolEvents(from: container, forKey: .toolCalls)
        self.createdAt = try container.decodeIfPresent(FlexibleTimestamp.self, forKey: .createdAt)
        self.contentRevision = try? container.decodeIfPresent(Int.self, forKey: .contentRevision)
        self.durationMs = (try? container.decodeIfPresent(Int.self, forKey: .durationMs))
            ?? (try? container.decodeIfPresent(Int.self, forKey: .elapsedMs))
        self.clientMessageId = try? container.decodeIfPresent(String.self, forKey: .clientMessageId)
        self.requestId = try? container.decodeIfPresent(String.self, forKey: .requestId)
    }
}

public struct RoomQueuedMessageDTO: Decodable, Sendable {
    public let queueId: String?
    public let clientMessageId: String?
    public let requestId: String?
    public let status: String?
    public let state: String?
}

public struct RoomDeliveryStateDTO: Decodable, Sendable {
    public let clientMessageId: String?
    public let requestId: String?
    public let status: String?
    public let state: String?
}

public struct RoomOwnerCardDTO: Decodable, Sendable {
    public let cardId: String
    public let kind: String?
    public let roomId: String?
    public let chainId: String?
    public let reason: String?
    public let botId: String?
    public let prompt: String?
    public let status: String?
    public let optionsJson: String?
    public let options: [JsonValue]?
    public let evidenceJson: JsonValue?
    public let expiresAt: FlexibleTimestamp?
    public let committedAction: String?
    public let committedRef: String?
    public let createdAt: FlexibleTimestamp?
    public let seqOrder: Int?

    private enum CodingKeys: String, CodingKey {
        case cardId
        case card_id
        case kind
        case roomId
        case room_id
        case chainId
        case chain_id
        case reason
        case botId
        case bot_id
        case prompt
        case status
        case optionsJson
        case options_json
        case options
        case evidenceJson
        case evidence_json
        case expiresAt
        case expires_at
        case committedAction
        case committed_action
        case committedRef
        case committed_ref
        case createdAt
        case created_at
        case seqOrder
        case seq_order
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.cardId = try container.decodeIfPresent(String.self, forKey: .cardId)
            ?? container.decodeIfPresent(String.self, forKey: .card_id)
            ?? ""
        self.kind = try container.decodeIfPresent(String.self, forKey: .kind)
        self.roomId = try container.decodeIfPresent(String.self, forKey: .roomId)
            ?? container.decodeIfPresent(String.self, forKey: .room_id)
        self.chainId = try container.decodeIfPresent(String.self, forKey: .chainId)
            ?? container.decodeIfPresent(String.self, forKey: .chain_id)
        self.reason = try container.decodeIfPresent(String.self, forKey: .reason)
        self.botId = try container.decodeIfPresent(String.self, forKey: .botId)
            ?? container.decodeIfPresent(String.self, forKey: .bot_id)
        self.prompt = try container.decodeIfPresent(String.self, forKey: .prompt)
        self.status = try container.decodeIfPresent(String.self, forKey: .status)
        self.optionsJson = try container.decodeIfPresent(String.self, forKey: .optionsJson)
            ?? container.decodeIfPresent(String.self, forKey: .options_json)
        self.options = try? container.decodeIfPresent([JsonValue].self, forKey: .options)
        self.evidenceJson = (try? container.decodeIfPresent(JsonValue.self, forKey: .evidenceJson))
            ?? (try? container.decodeIfPresent(JsonValue.self, forKey: .evidence_json))
        self.expiresAt = try? container.decodeIfPresent(FlexibleTimestamp.self, forKey: .expiresAt)
            ?? container.decodeIfPresent(FlexibleTimestamp.self, forKey: .expires_at)
        self.committedAction = try container.decodeIfPresent(String.self, forKey: .committedAction)
            ?? container.decodeIfPresent(String.self, forKey: .committed_action)
        self.committedRef = try container.decodeIfPresent(String.self, forKey: .committedRef)
            ?? container.decodeIfPresent(String.self, forKey: .committed_ref)
        self.createdAt = try? container.decodeIfPresent(FlexibleTimestamp.self, forKey: .createdAt)
            ?? container.decodeIfPresent(FlexibleTimestamp.self, forKey: .created_at)
        self.seqOrder = try container.decodeIfPresent(Int.self, forKey: .seqOrder)
            ?? container.decodeIfPresent(Int.self, forKey: .seq_order)
    }
}

public struct RoomsResponseDTO: Decodable, Sendable {
    public struct Room: Decodable, Sendable {
        public let replyProgress: RoomReplyProgress?
        public let roomId: String
        public let roomSendScope: String?
        public let name: String
        public let mode: String
        public let coordinatorBotId: String?
        public let state: String
        public let turnOwner: String?
        public let turnSeq: Int?
        public let hopCount: Int?
        public let hops: Int?
        public let maxHops: Int
        public let standupNextIndex: Int?
        public let policyEpoch: Int?
        public let taint: Int?
        public let starterPrompt: String?
        public let haltReason: String?
        public let haltedReason: String?
        public let activeChainId: String?
        public let activeChainTokensUsed: Int?
        public let activeChainTokenBudget: Int?
        public let chainTokenBudget: Int?
        public let interruptRequested: Bool?
        public let inRoomHandoff: Bool?
        public let memberCount: Int?
        public let members: [String]?
        public let memberDetails: [RoomMemberDetailDTO]?
        public let messages: [RoomMessageDTO]?
        public let queuedMessages: [RoomQueuedMessageDTO]?
        public let activeQueueLaunch: RoomDeliveryStateDTO?
        public let pendingDeliveries: [RoomDeliveryStateDTO]?
        public let ownerCards: [RoomOwnerCardDTO]?
        public let workspacePath: String?
        public let workspaceLabel: String?

        private enum CodingKeys: String, CodingKey {
            case roomId
            case roomSendScope
            case replyProgress
            case name
            case title
            case mode
            case coordinatorBotId
            case state
            case turnOwner
            case turnSeq
            case hopCount
            case hops
            case maxHops
            case standupNextIndex
            case policyEpoch
            case taint
            case starterPrompt
            case haltReason
            case haltedReason
            case activeChainId
            case activeChainTokensUsed
            case activeChainTokenBudget
            case chainTokenBudget
            case interruptRequested
            case inRoomHandoff
            case memberCount
            case members
            case memberDetails
            case messages
            case queuedMessages
            case activeQueueLaunch
            case pendingDeliveries
            case ownerCards
            case workspacePath
            case workspaceLabel
        }

        public init(from decoder: Decoder) throws {
            let container = try decoder.container(keyedBy: CodingKeys.self)
            self.roomId = try container.decode(String.self, forKey: .roomId)
            self.roomSendScope = try container.decodeIfPresent(String.self, forKey: .roomSendScope)
            self.replyProgress = try? container.decode(RoomReplyProgress.self, forKey: .replyProgress)
            self.name = try container.decodeIfPresent(String.self, forKey: .name)
                ?? container.decodeIfPresent(String.self, forKey: .title)
                ?? self.roomId
            self.mode = try container.decodeIfPresent(String.self, forKey: .mode) ?? "coordinator"
            self.coordinatorBotId = try container.decodeIfPresent(String.self, forKey: .coordinatorBotId)
            self.state = try container.decodeIfPresent(String.self, forKey: .state) ?? "IDLE"
            self.turnOwner = try container.decodeIfPresent(String.self, forKey: .turnOwner)
            self.turnSeq = try container.decodeIfPresent(Int.self, forKey: .turnSeq)
            self.hopCount = try container.decodeIfPresent(Int.self, forKey: .hopCount)
            self.hops = try container.decodeIfPresent(Int.self, forKey: .hops)
            self.maxHops = try container.decodeIfPresent(Int.self, forKey: .maxHops) ?? 6
            self.standupNextIndex = try container.decodeIfPresent(Int.self, forKey: .standupNextIndex)
            self.policyEpoch = try container.decodeIfPresent(Int.self, forKey: .policyEpoch)
            self.taint = try container.decodeIfPresent(Int.self, forKey: .taint)
            self.starterPrompt = try container.decodeIfPresent(String.self, forKey: .starterPrompt)
            self.haltReason = try container.decodeIfPresent(String.self, forKey: .haltReason)
            self.haltedReason = try container.decodeIfPresent(String.self, forKey: .haltedReason)
            self.activeChainId = try container.decodeIfPresent(String.self, forKey: .activeChainId)
            self.activeChainTokensUsed = try? container.decodeIfPresent(Int.self, forKey: .activeChainTokensUsed)
            self.activeChainTokenBudget = try? container.decodeIfPresent(Int.self, forKey: .activeChainTokenBudget)
            self.chainTokenBudget = try? container.decodeIfPresent(Int.self, forKey: .chainTokenBudget)
            self.interruptRequested = try container.decodeIfPresent(Bool.self, forKey: .interruptRequested)
            self.inRoomHandoff = try container.decodeIfPresent(Bool.self, forKey: .inRoomHandoff)
            self.memberCount = try container.decodeIfPresent(Int.self, forKey: .memberCount)
            self.members = try container.decodeIfPresent([String].self, forKey: .members)
            self.memberDetails = try container.decodeIfPresent([RoomMemberDetailDTO].self, forKey: .memberDetails)
            self.messages = try container.decodeIfPresent([RoomMessageDTO].self, forKey: .messages)
            self.queuedMessages = try? container.decodeIfPresent([RoomQueuedMessageDTO].self, forKey: .queuedMessages)
            self.activeQueueLaunch = try? container.decodeIfPresent(RoomDeliveryStateDTO.self, forKey: .activeQueueLaunch)
            self.pendingDeliveries = try? container.decodeIfPresent([RoomDeliveryStateDTO].self, forKey: .pendingDeliveries)
            self.ownerCards = try? container.decodeIfPresent([RoomOwnerCardDTO].self, forKey: .ownerCards)
            self.workspacePath = try? container.decodeIfPresent(String.self, forKey: .workspacePath)
            self.workspaceLabel = try? container.decodeIfPresent(String.self, forKey: .workspaceLabel)
        }
    }

    public let rooms: [Room]
}

public struct RoomMessagesPageDTO: Decodable, Sendable {
    public let roomId: String?
    public let messages: [RoomMessageDTO]
    public let hasMore: Bool
    public let nextBeforeSeq: String?
    public let totalCount: Int?

    private enum CodingKeys: String, CodingKey {
        case roomId
        case messages
        case items
        case hasMore
        case nextBeforeSeq
        case totalCount
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.roomId = try container.decodeIfPresent(String.self, forKey: .roomId)
        self.messages = (try? container.decodeIfPresent([RoomMessageDTO].self, forKey: .messages))
            ?? (try? container.decodeIfPresent([RoomMessageDTO].self, forKey: .items))
            ?? []
        self.hasMore = (try? container.decodeIfPresent(Bool.self, forKey: .hasMore)) ?? false
        if let cursorString = try? container.decodeIfPresent(String.self, forKey: .nextBeforeSeq) {
            let trimmed = cursorString.trimmingCharacters(in: .whitespacesAndNewlines)
            self.nextBeforeSeq = trimmed.isEmpty ? nil : trimmed
        } else if let cursorInt = try? container.decodeIfPresent(Int64.self, forKey: .nextBeforeSeq) {
            self.nextBeforeSeq = String(cursorInt)
        } else {
            self.nextBeforeSeq = nil
        }
        self.totalCount = try? container.decodeIfPresent(Int.self, forKey: .totalCount)
    }
}

public struct RoomEnvelopeDTO: Decodable, Sendable {
    public let room: RoomsResponseDTO.Room

    private enum CodingKeys: String, CodingKey {
        case room
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        if let wrapped = try container.decodeIfPresent(RoomsResponseDTO.Room.self, forKey: .room) {
            self.room = wrapped
            return
        }
        self.room = try RoomsResponseDTO.Room(from: decoder)
    }
}

public struct CreateRoomRequestDTO: Encodable, Sendable {
    public let name: String
    public let mode: String
    public let botIds: [String]
    public let memberBotIds: [String]
    public let members: [String]
    public let maxHops: Int?
    public let coordinatorBotId: String?
    public let starterPrompt: String?

    public init(
        name: String,
        mode: String,
        botIds: [String],
        maxHops: Int? = nil,
        coordinatorBotId: String? = nil,
        starterPrompt: String? = nil
    ) {
        self.name = name
        self.mode = mode
        self.botIds = botIds
        self.memberBotIds = botIds
        self.members = botIds
        self.maxHops = maxHops
        self.coordinatorBotId = coordinatorBotId
        self.starterPrompt = starterPrompt
    }
}

public struct PatchRoomRequestDTO: Encodable, Sendable {
    public let name: String?
    public let botIds: [String]?
    public let memberBotIds: [String]?
    public let members: [String]?
    public let mode: String?
    public let maxHops: Int?
    public let coordinatorBotId: String?
    public let turnSeq: Int?

    public init(
        name: String? = nil,
        botIds: [String]? = nil,
        mode: String? = nil,
        maxHops: Int? = nil,
        coordinatorBotId: String? = nil,
        turnSeq: Int? = nil
    ) {
        self.name = name
        self.botIds = botIds
        self.memberBotIds = botIds
        self.members = botIds
        self.mode = mode
        self.maxHops = maxHops
        self.coordinatorBotId = coordinatorBotId
        self.turnSeq = turnSeq
    }
}

public struct RoomReplyTargetDTO: Codable, Sendable, Equatable {
    public let mode: String
    public let botId: String?

    public init?(target: RoomReplyTarget?) {
        guard let target else { return nil }
        switch target {
        case .auto:
            return nil
        case .all:
            self.mode = "all"
            self.botId = nil
        case .bot(let botId, _):
            let trimmed = botId.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !trimmed.isEmpty else { return nil }
            self.mode = "bot"
            self.botId = trimmed
        }
    }
}

public struct SendRoomMessageRequestDTO: Codable, Sendable {
    public let clientMessageId: String
    public let roomSendScope: String
    public let content: String
    public let turnSeq: Int?
    public let toBotId: String?
    public let attachments: [ChatAttachmentUploadDTO]?
    public let sendMode: String?
    public let resume: Bool?
    public let deepDrill: Bool?
    public let replyTarget: RoomReplyTargetDTO?
    public let materialRef: MaterialRef?

    public init(
        content: String,
        roomSendScope: String,
        clientMessageId: String = UUID().uuidString,
        turnSeq: Int? = nil,
        toBotId: String? = nil,
        attachments: [ChatAttachmentDraft] = [],
        sendMode: String? = nil,
        resume: Bool? = nil,
        deepDrill: Bool? = nil,
        replyTarget: RoomReplyTarget? = nil,
        materialRef: MaterialRef? = nil
    ) {
        self.clientMessageId = clientMessageId
        self.roomSendScope = roomSendScope
        self.content = content
        self.turnSeq = turnSeq
        self.toBotId = toBotId
        self.attachments = attachments.isEmpty ? nil : attachments.map(ChatAttachmentUploadDTO.init)
        self.sendMode = sendMode
        self.resume = resume
        self.deepDrill = deepDrill
        self.replyTarget = RoomReplyTargetDTO(target: replyTarget)
        self.materialRef = materialRef
    }
}

public struct StopRoomRequestDTO: Encodable, Sendable {
    public let reason: String?
    public let botId: String?

    public init(reason: String? = nil, botId: String? = nil) {
        self.reason = reason
        self.botId = botId
    }
}

public struct CommitRoomCardRequestDTO: Encodable, Sendable {
    public let actionKind: String
    public let optionId: String?
    public let params: [String: String]?

    public init(
        actionKind: String,
        optionId: String? = nil,
        params: [String: String]? = nil
    ) {
        self.actionKind = actionKind
        self.optionId = optionId
        self.params = params?.isEmpty == false ? params : nil
    }
}

public struct CommitRoomCardPrefillDTO: Decodable, Sendable {
    public let botId: String?
    public let displayName: String?
    public let prompt: String?
    public let projectId: String?
    public let projectName: String?
    public let branchName: String?
    public let task: String?
    public let name: String?
    public let slug: String?
    public let summary: String?
    public let starterPrompt: String?
}

public struct CommitRoomCardExecutionDTO: Decodable, Sendable {
    public let actionKind: String?
    public let targetSurface: String?
    public let requiresHumanConfirmation: Bool?
    public let artifactPath: String?
    public let previewPath: String?
    public let title: String?
    public let prefill: CommitRoomCardPrefillDTO?
    public let delegated: Bool?
    public let afRunId: String?
}

public struct CommitRoomCardResponseDTO: Decodable, Sendable {
    public let room: RoomsResponseDTO.Room?
    public let card: RoomOwnerCardDTO?
    public let execution: CommitRoomCardExecutionDTO?
    public let delegated: Bool?
    public let afRunId: String?
}

public struct QaEvidenceListDTO: Decodable, Sendable {
    public struct Artifact: Decodable, Sendable {
        public let artifactId: String
        public let kind: String
        public let mimeType: String
        public let sha256: String
        public let capturedAt: String
    }

    public struct Record: Decodable, Sendable {
        public let evidenceId: String
        public let artifacts: [Artifact]
    }

    public let records: [Record]
}

public struct SnapshotSessionsDTO: Decodable, Sendable {
    public struct Session: Decodable, Sendable {
        public let id: String
        public let afRun: String?

        enum CodingKeys: String, CodingKey {
            case id
            case afRun = "af_run"
        }
    }

    public let sessions: [Session]?
}

public struct OrchestratorInput: Encodable, Sendable {
    public let text: String
    public let attachments: [ChatAttachmentUploadDTO]?

    public init(text: String, attachments: [ChatAttachmentDraft] = []) {
        self.text = text
        self.attachments = attachments.isEmpty ? nil : attachments.map(ChatAttachmentUploadDTO.init)
    }
}

public struct OrchestratorSessionResponseDTO: Decodable, Sendable {
    public let session: SnapshotResponseDTO.SessionDTO?
    public let seq: Int?
}

public struct OrchestratorMessageRequestDTO: Encodable, Sendable {
    public let input: OrchestratorInput
    public let whenBusy: String
    let modelSelection: ComposerSelectionDTO?

    public init(
        input: OrchestratorInput,
        whenBusy: String = "queue",
        model: ComposerModel? = nil
    ) {
        self.input = input
        self.whenBusy = whenBusy
        self.modelSelection = model.flatMap(ComposerSelectionDTO.init)
    }
}

public struct OrchestratorMessageResponseDTO: Decodable, Sendable {
    public let sessionId: String?
    public let turnId: String?
    public let itemId: String?
    public let clientMessageId: String?
    public let status: String?
}

public struct HomeProjectRequestBodyDTO: Encodable, Sendable {
    public let content: String
    public let targetProjectId: String?
    public let projectName: String?
    public let targetEpoch: String?
    public let homeMessageId: String?
    public let requestId: String?
    public let whenBusy: String?
    public let materialRef: MaterialRef?

    public init(
        content: String,
        targetProjectId: String? = nil,
        projectName: String? = nil,
        targetEpoch: String? = nil,
        homeMessageId: String? = nil,
        requestId: String? = nil,
        whenBusy: String? = nil,
        materialRef: MaterialRef? = nil
    ) {
        self.content = content
        self.targetProjectId = targetProjectId
        self.projectName = projectName
        self.targetEpoch = targetEpoch
        self.homeMessageId = homeMessageId
        self.requestId = requestId
        self.whenBusy = whenBusy
        self.materialRef = materialRef
    }
}

public struct ConfirmHomeProjectRequestBodyDTO: Encodable, Sendable {
    public let content: String
    public let targetProjectId: String
    public let targetEpoch: String

    public init(content: String, targetProjectId: String, targetEpoch: String) {
        self.content = content
        self.targetProjectId = targetProjectId
        self.targetEpoch = targetEpoch
    }
}

public struct HomeProjectCandidateDTO: Decodable, Sendable {
    public let projectId: String?
    public let projectName: String?
    public let name: String?
    public let targetEpoch: String?
}

public struct HomeProjectRequestResponseDTO: Decodable, Sendable {
    public let kind: String?
    public let bindingId: String?
    public let homeMessageId: String?
    public let projectId: String?
    public let sessionId: String?
    public let reason: String?
    public let candidates: [HomeProjectCandidateDTO]?
    public let wakes: Int?
}

// MARK: - Mapping

struct DismissInboxRequestDTO: Encodable, Sendable {
    let ids: [String]
}

struct DismissInboxResponseDTO: Decodable, Sendable {
    let ok: Bool?
    let updated: Int?
    let skippedAfIds: [String]?
}

enum SurfaceMapper {
    private static func date(millis: Double?) -> Date? {
        millis.map { Date(timeIntervalSince1970: $0 / 1000) }
    }

    static func projectName(path: String?, id: String) -> String {
        guard let path, let last = path.split(separator: "/").last else { return id }
        return String(last)
    }

    static func board(
        state: AfStateDTO,
        approvals: [ApprovalRequest]
    ) -> BoardSnapshot {
        var cards: [BoardCard] = []
        var titles: [String: String] = [:]
        var seenRuns = Set<String>()
        var pullRequests: [RunPullRequest] = []

        func remember(_ items: [AfStateDTO.Card]?) {
            for card in items ?? [] {
                if let run = card.run, let title = card.title, !title.isEmpty { titles[run] = title }
            }
        }
        remember(state.cards)
        for project in state.projects ?? [] { remember(project.cards) }

        func appendRuns(_ runs: [AfStateDTO.Run]?, project: String?, name: String?) {
            for run in runs ?? [] where !seenRuns.contains(run.run) {
                let known = CardState(rawValue: run.cardState.uppercased())
                let cardState = known ?? .idle
                // A state this app does not know is kept, with the server's raw word, not dropped.
                if known != nil, [.merged, .cancelled, .idle].contains(cardState) { continue }
                seenRuns.insert(run.run)
                let projectId = run.project ?? project ?? ""
                let kind = WaitingKind(serverValue: run.waiting?.kind)
                let short = run.run.count > 12 ? String(run.run.prefix(12)) : run.run
                cards.append(
                    BoardCard(
                        id: "run:\(run.run)",
                        title: titles[run.run] ?? "run \(short)",
                        cardState: cardState,
                        rawState: known == nil ? run.cardState : nil,
                        waitingKind: kind,
                        kindTag: cardState == .readyToMerge ? "pr_review" : (cardState == .blocked ? "run_failed" : nil),
                        origin: .afRun(project: projectId, run: run.run),
                        characterSeed: run.run,
                        projectName: name,
                        waitingSince: date(millis: run.waiting?.since),
                        retryAt: date(millis: run.waiting?.retryAt),
                        retries: run.waiting?.retries
                    )
                )
            }
        }
        for project in state.projects ?? [] {
            appendRuns(project.runs, project: project.id, name: projectName(path: project.path, id: project.id))
            for pr in project.prs ?? [] {
                pullRequests.append(RunPullRequest(run: pr.run, sha: pr.sha, url: pr.url, merged: pr.merged))
            }
        }
        appendRuns(state.runs, project: nil, name: nil)

        for approval in approvals {
            let normalizedInboxKind = approval.inboxKind?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            let isPrReview = normalizedInboxKind == "pr_review"
            let kindTag: String? = approval.source == .stoppedRun
                ? nil
                : ((normalizedInboxKind?.isEmpty == false) ? normalizedInboxKind : "approval")
            cards.append(
                BoardCard(
                    id: "approval:\(approval.id)",
                    title: approval.skillScript != nil || approval.source != .botApproval ? approval.title : "\(approval.authorityTool) → \(approval.authorityTarget)",
                    cardState: isPrReview ? .readyToMerge : .needsYou,
                    waitingKind: .human,
                    kindTag: kindTag,
                    origin: .approval(approvalId: approval.id),
                    characterSeed: approval.botId,
                    waitingSince: approval.createdAt,
                    expiresAt: approval.source != .decisionInbox && approval.source != .stoppedRun ? approval.expiresAt : nil,
                    requiresBiometric: approval.requiresBiometric,
                    summary: approval.summary,
                    securityWarning: approval.securityWarning
                )
            )
        }
        let holdActive = state.hold != nil || (state.projects ?? []).contains { $0.hold != nil }
        return BoardSnapshot(cards: cards, pullRequests: pullRequests, holdActive: holdActive)
    }

    static func notification(_ dto: InboxItemDTO) -> NotificationItem {
        let kind: NotificationKind
        var isError = false
        switch dto.kind {
        case "pr_review": kind = .ready
        case "run_failed", "attach_failed":
            kind = .blocked
            isError = true
        case "cleanup_failed":
            kind = .cleanup
            isError = true
        case "approval", "question", "spec_approval", "setup_change", "conflict", "triage", "attach_stalled", "handover", "escalated":
            kind = .needsYou
        case "info": kind = .info
        default:
            kind = .info
        }
        return NotificationItem(
            id: dto.id,
            title: dto.title,
            kind: kind,
            isError: isError,
            createdAt: dto.createdAt?.date,
            rawKind: dto.kind,
            isApproval: dto.kind == "approval",
            sessionId: dto.sessionId.flatMap { $0.isEmpty ? nil : $0 },
            projectId: dto.projectId,
            requestId: dto.requestId.flatMap { $0.isEmpty ? nil : $0 },
            status: dto.status.isEmpty ? nil : dto.status,
            isOpen: dto.status.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() == "open"
        )
    }

    static func usage(
        report: UsageReportDTO,
        limits: UsageLimitsDTO,
        budgets: UsageBudgetsDTO,
        projectNames: [String: String]
    ) -> UsageOverview {
        let dayCount = report.days.count
        var daily = [Double](repeating: 0, count: dayCount)
        var dailyTokens = [Int](repeating: 0, count: dayCount)
        for series in report.series?["provider"] ?? [] {
            for (index, value) in series.dailyCostUsd.enumerated() where index < dayCount {
                daily[index] += value
            }
            for (index, value) in (series.dailyTokens ?? []).enumerated() where index < dayCount {
                dailyTokens[index] += value
            }
        }
        let last = Array(daily.suffix(14))
        let labels = Array(report.days.suffix(14))
        var mergedBilling = report.billing ?? [:]
        for (provider, mode) in limits.billing ?? [:] where mergedBilling[provider] == nil {
            mergedBilling[provider] = mode
        }
        let billingValues = mergedBilling.values
        let subscription = !billingValues.isEmpty && billingValues.allSatisfy { $0 == "subscription" }
        func normalizedAccountId(_ raw: String?) -> String {
            let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines)
            return (trimmed?.isEmpty == false ? trimmed : nil) ?? "default"
        }
        var summaryDisplayNames: [String: String] = [:]
        var billingInactiveKeys = Set<String>()
        let entries = limits.summary?.entries ?? []
        let summaries = entries.map { entry -> UsageProviderAccountSummary in
            let accountId = normalizedAccountId(entry.accountId)
            let displayName = entry.displayName?.trimmingCharacters(in: .whitespacesAndNewlines)
            let resolvedDisplay = (displayName?.isEmpty == false ? displayName : nil) ?? entry.provider.capitalized
            if summaryDisplayNames[entry.provider] == nil {
                summaryDisplayNames[entry.provider] = resolvedDisplay
            }
            let normalizedReason = entry.unavailableReason?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            let normalizedState = entry.state?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            if normalizedReason == "billing_inactive" || normalizedState == "billing_inactive" {
                billingInactiveKeys.insert("\(entry.provider):\(accountId)")
            }
            return UsageProviderAccountSummary(
                id: "\(entry.provider):\(accountId)",
                provider: entry.provider,
                accountId: accountId,
                displayName: resolvedDisplay,
                accountLabel: entry.accountLabel?.trimmingCharacters(in: .whitespacesAndNewlines),
                state: entry.state ?? "unknown",
                validity: entry.validity ?? "unavailable",
                unavailableReason: entry.unavailableReason,
                nextFetchAllowedAt: entry.nextFetchAllowedAt?.date,
                manualRefreshAllowed: entry.manualRefreshAllowed ?? false,
                minIntervalSeconds: entry.minIntervalSeconds ?? 60
            )
        }
        var accountIdsByProvider: [String: Set<String>] = [:]
        for window in limits.windows {
            accountIdsByProvider[window.provider, default: []].insert(normalizedAccountId(window.accountId))
        }
        var hasStaleWindows = false
        let windows = limits.windows.map { window -> UsageLimitWindow in
            let resolvedAccountId = normalizedAccountId(window.accountId)
            let providerTitle = summaryDisplayNames[window.provider] ?? window.provider.capitalized
            let trimmedAccountLabel = window.accountLabel?.trimmingCharacters(in: .whitespacesAndNewlines)
            let multiAccount = (accountIdsByProvider[window.provider]?.count ?? 0) > 1
            let lowerAccountId = resolvedAccountId.lowercased()
            let isExplicitAccountId = lowerAccountId != "default"
                && !lowerAccountId.hasPrefix("default:")
                && !lowerAccountId.hasPrefix("host:")
            let headerPrefix: String
            if let accountLabel = trimmedAccountLabel, !accountLabel.isEmpty {
                headerPrefix = accountLabel.hasPrefix(providerTitle)
                    ? accountLabel
                    : "\(providerTitle) · \(accountLabel)"
            } else if multiAccount && !isExplicitAccountId {
                headerPrefix = "\(providerTitle) · 내 계정"
            } else if multiAccount || isExplicitAccountId {
                headerPrefix = "\(providerTitle) · \(resolvedAccountId)"
            } else {
                headerPrefix = providerTitle
            }
            let isStale = window.stale ?? false
            if isStale {
                hasStaleWindows = true
            }
            return UsageLimitWindow(
                id: "\(window.provider):\(resolvedAccountId):\(window.windowId)",
                label: "\(headerPrefix) · \(window.label)",
                status: UsageLimitWindow.Status(rawValue: window.status) ?? .ok,
                usedPercent: window.usedPercent.map { Int($0.rounded()) },
                resetsAt: window.resetsAt?.date,
                measuredAt: window.usedPercentAt?.date ?? window.observedAt?.date,
                windowMinutes: window.windowMinutes,
                provider: window.provider,
                providerDisplayName: providerTitle,
                accountId: resolvedAccountId,
                accountLabel: (trimmedAccountLabel?.isEmpty == false ? trimmedAccountLabel : nil),
                rawLabel: window.label,
                stale: isStale,
                billingInactive: billingInactiveKeys.contains("\(window.provider):\(resolvedAccountId)")
            )
        }
        let providerSeries = (report.series?["provider"] ?? []).enumerated().map { index, item -> UsageSeriesBreakdown in
            let key = item.key ?? "provider-\(index)"
            let label = item.label ?? summaryDisplayNames[key] ?? key
            let sumCost = item.costUsd ?? item.dailyCostUsd.reduce(0, +)
            let sumTokens = item.tokens ?? (item.dailyTokens ?? []).reduce(0, +)
            return UsageSeriesBreakdown(
                id: "provider:\(key)",
                key: key,
                label: label,
                provider: key,
                costUsd: sumCost,
                resolvedCostUsd: item.resolvedCostUsd,
                costStatus: item.costStatus,
                unpricedTurns: item.unpricedTurns ?? 0,
                tokens: sumTokens,
                dailyCostUsd: item.dailyCostUsd,
                dailyResolvedCostUsd: item.dailyResolvedCostUsd ?? [],
                dailyTokens: item.dailyTokens ?? []
            )
        }
        let modelSeries = (report.series?["model"] ?? []).enumerated().map { index, item -> UsageSeriesBreakdown in
            let key = item.key ?? "model-\(index)"
            let label = item.label ?? key
            let sumCost = item.costUsd ?? item.dailyCostUsd.reduce(0, +)
            let sumTokens = item.tokens ?? (item.dailyTokens ?? []).reduce(0, +)
            return UsageSeriesBreakdown(
                id: "model:\(key)",
                key: key,
                label: label,
                provider: nil,
                costUsd: sumCost,
                resolvedCostUsd: item.resolvedCostUsd,
                costStatus: item.costStatus,
                unpricedTurns: item.unpricedTurns ?? 0,
                tokens: sumTokens,
                dailyCostUsd: item.dailyCostUsd,
                dailyResolvedCostUsd: item.dailyResolvedCostUsd ?? [],
                dailyTokens: item.dailyTokens ?? []
            )
        }
        let rows = budgets.budgets.map { status -> UsageBudgetRow in
            UsageBudgetRow(
                id: status.budget.id,
                scopeName: status.budget.projectId.map { projectNames[$0] ?? $0 } ?? "전체 프로젝트",
                isDaily: status.budget.period == "daily",
                warnAtPercent: status.budget.warnAtPercent ?? 80,
                state: UsageBudgetRow.State(rawValue: status.state) ?? .ok,
                spentUsd: status.spentUsd,
                limitUsd: status.budget.limitUsd
            )
        }
        func mapAccountTotals(_ totals: UsageReportDTO.AccountTotals) -> UsageTokenTotalsSummary {
            UsageTokenTotalsSummary(
                inputTokens: totals.inputTokens ?? 0,
                outputTokens: totals.outputTokens ?? 0,
                cacheReadTokens: totals.cacheReadTokens ?? 0,
                cacheWriteTokens: totals.cacheWriteTokens ?? 0,
                reasoningTokens: totals.reasoningTokens ?? 0,
                totalTokens: totals.totalTokens ?? 0,
                costUsd: totals.costUsd.flatMap { $0.isFinite ? $0 : nil },
                resolvedCostUsd: totals.resolvedCostUsd.flatMap { $0.isFinite ? $0 : nil },
                costStatus: totals.costStatus ?? "",
                unpricedTurns: totals.unpricedTurns ?? 0,
                turns: totals.turns ?? 0
            )
        }
        let byAccount = report.byAccount?.map { bucket in
            UsageAccountBucket(
                key: bucket.key ?? "\(bucket.provider):\(bucket.accountId)",
                hostId: bucket.hostId,
                provider: bucket.provider,
                accountId: bucket.accountId,
                label: bucket.label ?? bucket.accountId,
                accountSource: bucket.accountSource,
                totals: mapAccountTotals(bucket.totals)
            )
        }
        let dailyByAccount = report.dailyByAccount?.map { row in
            UsageDailyAccountRow(
                date: row.date,
                hostId: row.hostId,
                provider: row.provider,
                accountId: row.accountId,
                label: row.label ?? row.accountId,
                accountSource: row.accountSource,
                totals: mapAccountTotals(row.totals)
            )
        }
        var overview = UsageOverview(
            rangeFrom: report.days.first ?? "",
            rangeTo: report.days.last ?? "",
            timezone: report.timezone ?? "UTC",
            totalCostUsd: report.totals.costUsd,
            averagePerDayUsd: dayCount > 0 ? report.totals.costUsd / Double(dayCount) : 0,
            dailyUsd: last,
            dailyLabels: labels,
            billedBySubscription: subscription,
            limits: windows,
            budgets: rows,
            warnPercent: limits.warnPercent ?? 85,
            totalTokens: report.totals.totalTokens,
            inputTokens: report.totals.inputTokens,
            outputTokens: report.totals.outputTokens,
            cacheReadTokens: report.totals.cacheReadTokens,
            cacheWriteTokens: report.totals.cacheWriteTokens,
            costStatus: report.totals.costStatus,
            resolvedCostUsd: report.totals.resolvedCostUsd,
            fullDailyUsd: daily,
            fullDailyTokens: dailyTokens,
            fullDailyLabels: report.days,
            providerSeries: providerSeries,
            modelSeries: modelSeries,
            providerSummaries: summaries,
            billingByProvider: mergedBilling,
            hasStaleWindows: hasStaleWindows,
            byAccount: byAccount,
            dailyByAccount: dailyByAccount
        )
        if overview.providerSeries.isEmpty {
            for bucket in report.byDay ?? [] where !bucket.key.isEmpty {
                overview.dailyTotals[bucket.key] = mapAccountTotals(bucket.totals)
            }
        }
        overview.unpricedTurns = report.totals.unpricedTurns ?? 0
        return overview
    }

    static func incidents(_ dto: IncidentsOverviewDTO) -> IncidentOverview {
        func row(_ draft: IncidentsOverviewDTO.Draft, isPrivate: Bool) -> IncidentDraftRow {
            IncidentDraftRow(
                id: draft.draftId,
                contractId: draft.contractId,
                reasonCode: draft.reasonCode,
                status: draft.status,
                ownerRepo: draft.ownerRepo,
                ownerRepoLabel: IncidentDraftRow.formatOwnerRepo(draft.ownerRepo),
                occurrenceCount: draft.uniqueOccurrenceCount,
                linkedIssue: draft.linkedIssue,
                isPrivate: isPrivate
            )
        }
        return IncidentOverview(
            sharedDrafts: dto.drafts.map { row($0, isPrivate: false) },
            privateDrafts: dto.privateDrafts.map { row($0, isPrivate: true) },
            unobservedCount: dto.unobserved.count,
            envOnlyCount: dto.envOnly.count,
            publishSupported: dto.publishSupported
        )
    }

    static func roomMemberDetail(_ dto: RoomMemberDetailDTO, fallbackOrdinal: Int) -> RoomMemberDetail {
        RoomMemberDetail(
            botId: dto.botId,
            ordinal: dto.ordinal ?? fallbackOrdinal,
            displayName: dto.displayName,
            slug: dto.slug,
            role: dto.role,
            provider: dto.provider,
            model: dto.model,
            state: dto.state,
            avatarSeed: dto.avatarSeed
        )
    }

    static func roomMessage(_ dto: RoomMessageDTO, fallbackRoomId: String) -> RoomMessage {
        RoomMessage(
            messageId: dto.messageId,
            roomId: dto.roomId ?? fallbackRoomId,
            senderRole: RoomSenderRole(rawValue: dto.senderRole),
            senderBotId: dto.senderBotId,
            content: dto.content,
            hop: dto.hop ?? 0,
            turnSeq: dto.turnSeq ?? 0,
            handoffTo: dto.handoffTo,
            handoffSummary: dto.handoffSummary,
            inRoomHandoff: dto.inRoomHandoff ?? false,
            qaRequestId: dto.qaRequestId,
            provider: dto.provider,
            model: dto.model,
            status: dto.status ?? "done",
            toolEvents: DtoMapper.mapToolActivities(toolEvents: dto.toolEvents, toolCalls: dto.toolCalls),
            createdAt: dto.createdAt?.date,
            contentRevision: dto.contentRevision,
            durationMs: dto.durationMs,
            heldClientMessageId: dto.heldClientMessageId
        )
    }

    static func roomOwnerCardOption(_ value: JsonValue, index: Int) -> RoomOwnerCardOption? {
        guard case .object(let map) = value else { return nil }
        let actionRaw = jsonString(map["actionKind"])
            ?? jsonString(map["action_kind"])
            ?? jsonString(map["action"])
        guard let actionKind = RoomCardActionKind(wireValue: actionRaw) else { return nil }
        let optionId = jsonString(map["optionId"])
            ?? jsonString(map["option_id"])
            ?? jsonString(map["id"])
            ?? "\(actionKind.rawValue)-\(index)"
        let rawLabel = jsonString(map["label"]) ?? jsonString(map["title"])
        let label = rawLabel?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false
            ? rawLabel!.trimmingCharacters(in: .whitespacesAndNewlines)
            : actionKind.labelKo
        let description = jsonString(map["description"])?.trimmingCharacters(in: .whitespacesAndNewlines)
        let botId = (jsonString(map["botId"]) ?? jsonString(map["bot_id"]))?.trimmingCharacters(in: .whitespacesAndNewlines)
        var params: [String: String] = [:]
        if case .object(let rawParams)? = map["params"] {
            for (k, v) in rawParams {
                if let str = jsonScalarString(v) {
                    params[k] = str
                }
            }
        }
        return RoomOwnerCardOption(
            optionId: optionId,
            actionKind: actionKind,
            label: label,
            description: description?.isEmpty == false ? description : nil,
            botId: botId?.isEmpty == false ? botId : nil,
            params: params,
            claims: DecisionEvidenceJsonParser.parseOptionClaims(from: map)
        )
    }

    static func parseRoomOwnerCardOptions(
        optionsJson: String?,
        directArray: [JsonValue]?
    ) -> [RoomOwnerCardOption] {
        let items: [JsonValue]
        if let directArray {
            items = directArray
        } else if let raw = optionsJson?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !raw.isEmpty,
                  let data = raw.data(using: .utf8),
                  let decoded = try? JSONDecoder().decode(JsonValue.self, from: data)
        {
            switch decoded {
            case .array(let arr):
                items = arr
            case .object(let obj):
                if case .array(let arr)? = obj["options"] {
                    items = arr
                } else {
                    items = []
                }
            default:
                items = []
            }
        } else {
            items = []
        }
        return items.enumerated().compactMap { idx, item in
            roomOwnerCardOption(item, index: idx)
        }
    }

    private static func jsonString(_ value: JsonValue?) -> String? {
        guard case .string(let str)? = value else { return nil }
        return str
    }

    private static func jsonScalarString(_ value: JsonValue) -> String? {
        switch value {
        case .string(let str): return str
        case .int(let num): return String(num)
        case .double(let num): return String(num)
        case .bool(let flag): return flag ? "true" : "false"
        case .null, .array, .object: return nil
        }
    }

    static func roomOwnerCard(_ dto: RoomOwnerCardDTO, fallbackRoomId: String) -> RoomOwnerCard? {
        let trimmedId = dto.cardId.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedId.isEmpty else { return nil }
        let rawOptions = parseRoomOwnerCardOptions(optionsJson: dto.optionsJson, directArray: dto.options)
        let parsedEnvelope = DecisionEvidenceJsonParser.parseRoomEvidenceEnvelope(from: dto.evidenceJson)
        let normalized = DecisionEvidenceValidator.normalizeStoredDecision(
            optionEntries: rawOptions.map { ($0.optionId, $0.claims) },
            blockClaims: DecisionOptionClaims(),
            rawEvidence: parsedEnvelope.evidence
        )
        let options = zip(rawOptions, normalized.options).map { option, norm in
            RoomOwnerCardOption(
                optionId: option.optionId,
                actionKind: option.actionKind,
                label: option.label,
                description: option.description,
                botId: option.botId,
                params: option.params,
                claims: norm.claims
            )
        }
        let hasOptionClaims = options.contains { !$0.claims.isEmpty }
        let evidenceState: RoomCardEvidenceState
        if hasOptionClaims || !normalized.evidence.isEmpty {
            evidenceState = .present
        } else if parsedEnvelope.isEmptyEnvelope {
            evidenceState = .missingEvidence
        } else {
            evidenceState = .legacy
        }
        return RoomOwnerCard(
            cardId: trimmedId,
            kind: RoomOwnerCardKind(wireValue: dto.kind),
            roomId: dto.roomId?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false
                ? dto.roomId!.trimmingCharacters(in: .whitespacesAndNewlines)
                : fallbackRoomId,
            chainId: dto.chainId ?? "",
            reason: dto.reason ?? "",
            botId: dto.botId?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false ? dto.botId : nil,
            prompt: dto.prompt?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false ? dto.prompt : nil,
            status: RoomOwnerCardStatus(wireValue: dto.status),
            optionsJson: dto.optionsJson,
            options: options,
            evidenceJson: parsedEnvelope.rawJson,
            decisionEvidence: normalized.evidence,
            evidenceState: evidenceState,
            expiresAt: dto.expiresAt?.date,
            committedAction: dto.committedAction?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false ? dto.committedAction : nil,
            committedRef: dto.committedRef?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false ? dto.committedRef : nil,
            createdAt: dto.createdAt?.date,
            seqOrder: dto.seqOrder ?? 0
        )
    }

    static func roomCardCommitExecution(_ dto: CommitRoomCardResponseDTO) -> RoomCardCommitExecution? {
        let exec = dto.execution
        let card = dto.card
        let resolvedDelegated = exec?.delegated ?? dto.delegated
        let resolvedAfRunId = nonEmpty(exec?.afRunId) ?? nonEmpty(dto.afRunId)
        guard exec != nil || card != nil || resolvedDelegated != nil || resolvedAfRunId != nil else { return nil }
        let prefill = exec?.prefill.map { item in
            RoomCardCommitPrefill(
                botId: nonEmpty(item.botId),
                displayName: nonEmpty(item.displayName),
                prompt: nonEmpty(item.prompt),
                projectId: nonEmpty(item.projectId),
                projectName: nonEmpty(item.projectName),
                branchName: nonEmpty(item.branchName),
                task: nonEmpty(item.task),
                name: nonEmpty(item.name),
                slug: nonEmpty(item.slug),
                summary: nonEmpty(item.summary),
                starterPrompt: nonEmpty(item.starterPrompt)
            )
        }
        return RoomCardCommitExecution(
            actionKind: RoomCardActionKind(wireValue: exec?.actionKind ?? card?.committedAction),
            targetSurface: nonEmpty(exec?.targetSurface),
            requiresHumanConfirmation: exec?.requiresHumanConfirmation ?? false,
            artifactPath: nonEmpty(exec?.artifactPath),
            previewPath: nonEmpty(exec?.previewPath),
            title: nonEmpty(exec?.title),
            prefill: prefill,
            committedRef: nonEmpty(card?.committedRef),
            delegated: resolvedDelegated,
            afRunId: resolvedAfRunId
        )
    }

    private static func nonEmpty(_ raw: String?) -> String? {
        let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        return trimmed.isEmpty ? nil : trimmed
    }

    static func roomMessagesPage(_ dto: RoomMessagesPageDTO, fallbackRoomId: String) -> RoomMessagesPage {
        let resolvedRoomId = nonEmpty(dto.roomId) ?? fallbackRoomId
        let messages = dto.messages.map { roomMessage($0, fallbackRoomId: resolvedRoomId) }
        let resolvedCursor = dto.hasMore ? nonEmpty(dto.nextBeforeSeq) : nil
        return RoomMessagesPage(
            roomId: resolvedRoomId,
            messages: messages,
            hasMore: dto.hasMore && resolvedCursor != nil,
            nextBeforeSeq: resolvedCursor,
            totalCount: dto.totalCount
        )
    }

    static func room(_ dto: RoomsResponseDTO.Room) -> RoomSummary {
        let memberIds = dto.members ?? (dto.memberDetails ?? []).map(\.botId)
        let details: [RoomMemberDetail]
        if let rawDetails = dto.memberDetails {
            details = rawDetails.enumerated().map { idx, item in
                roomMemberDetail(item, fallbackOrdinal: idx)
            }
        } else {
            details = memberIds.enumerated().map { idx, botId in
                RoomMemberDetail(botId: botId, ordinal: idx)
            }
        }
        let messages = (dto.messages ?? []).map { roomMessage($0, fallbackRoomId: dto.roomId) }
        let cards = (dto.ownerCards ?? [])
            .compactMap { roomOwnerCard($0, fallbackRoomId: dto.roomId) }
            .sorted { lhs, rhs in
                if lhs.seqOrder != rhs.seqOrder { return lhs.seqOrder < rhs.seqOrder }
                return lhs.cardId < rhs.cardId
            }
        let resolvedCount = dto.memberCount ?? max(memberIds.count, details.count)
        let resolvedHops = dto.hopCount ?? dto.hops ?? 0
        let resolvedHaltReason = dto.haltReason ?? dto.haltedReason
        let resolvedTokenBudget = dto.activeChainTokenBudget ?? dto.chainTokenBudget ?? 0
        return RoomSummary(
            id: dto.roomId,
            name: dto.name,
            mode: dto.mode,
            state: dto.state,
            memberCount: resolvedCount,
            maxHops: dto.maxHops,
            coordinatorBotId: dto.coordinatorBotId,
            turnOwner: dto.turnOwner,
            turnSeq: dto.turnSeq ?? 0,
            hopCount: resolvedHops,
            standupNextIndex: dto.standupNextIndex ?? 0,
            policyEpoch: dto.policyEpoch ?? 1,
            taint: dto.taint ?? 0,
            starterPrompt: dto.starterPrompt,
            haltReason: resolvedHaltReason,
            activeChainId: dto.activeChainId,
            interruptRequested: dto.interruptRequested ?? false,
            inRoomHandoff: dto.inRoomHandoff ?? false,
            members: memberIds,
            memberDetails: details,
            messages: messages,
            activeChainTokensUsed: dto.activeChainTokensUsed ?? 0,
            activeChainTokenBudget: resolvedTokenBudget,
            ownerCards: cards,
            workspacePath: nonEmpty(dto.workspacePath),
            workspaceLabel: nonEmpty(dto.workspaceLabel)
        )
    }
}
