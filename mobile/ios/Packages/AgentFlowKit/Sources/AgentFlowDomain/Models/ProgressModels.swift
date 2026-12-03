import Foundation

/// Ephemeral progress heartbeat emitted for a running session turn (`agent.turn.progress`).
public struct AgentTurnProgressEvent: Codable, Sendable, Equatable, Hashable {
    public let sessionId: String
    public let turnId: String
    public let label: String
    public let phase: String?
    public let heartbeat: Bool
    public let hasOutput: Bool

    public init(
        sessionId: String,
        turnId: String,
        label: String,
        phase: String? = nil,
        heartbeat: Bool = true,
        hasOutput: Bool = false
    ) {
        self.sessionId = sessionId
        self.turnId = turnId
        self.label = label
        self.phase = phase
        self.heartbeat = heartbeat
        self.hasOutput = hasOutput
    }

    private enum CodingKeys: String, CodingKey {
        case sessionId
        case turnId
        case label
        case phase
        case heartbeat
        case hasOutput
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.sessionId = try container.decodeIfPresent(String.self, forKey: .sessionId) ?? ""
        self.turnId = try container.decode(String.self, forKey: .turnId)
        self.label = try container.decodeIfPresent(String.self, forKey: .label) ?? ""
        self.phase = try container.decodeIfPresent(String.self, forKey: .phase)
        self.heartbeat = try container.decodeIfPresent(Bool.self, forKey: .heartbeat) ?? true
        self.hasOutput = try container.decodeIfPresent(Bool.self, forKey: .hasOutput) ?? false
    }
}

/// Ephemeral progress heartbeat emitted for a running bot chat turn (`bot.chat.progress`).
public struct BotChatProgressEvent: Codable, Sendable, Equatable, Hashable {
    public let botId: String
    public let conversationId: String?
    public let messageId: String
    public let phase: String?
    public let label: String
    public let heartbeat: Bool
    public let hasOutput: Bool

    public init(
        botId: String,
        conversationId: String? = nil,
        messageId: String,
        phase: String? = nil,
        label: String,
        heartbeat: Bool = true,
        hasOutput: Bool = false
    ) {
        self.botId = botId
        self.conversationId = conversationId
        self.messageId = messageId
        self.phase = phase
        self.label = label
        self.heartbeat = heartbeat
        self.hasOutput = hasOutput
    }

    private enum CodingKeys: String, CodingKey {
        case botId
        case conversationId
        case messageId
        case phase
        case label
        case heartbeat
        case hasOutput
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.botId = try container.decodeIfPresent(String.self, forKey: .botId) ?? ""
        self.conversationId = try container.decodeIfPresent(String.self, forKey: .conversationId)
        self.messageId = try container.decode(String.self, forKey: .messageId)
        self.phase = try container.decodeIfPresent(String.self, forKey: .phase)
        self.label = try container.decodeIfPresent(String.self, forKey: .label) ?? ""
        self.heartbeat = try container.decodeIfPresent(Bool.self, forKey: .heartbeat) ?? true
        self.hasOutput = try container.decodeIfPresent(Bool.self, forKey: .hasOutput) ?? false
    }
}

public struct BotChatMessageEvent: Codable, Sendable, Equatable, Hashable {
    public let botId: String
    public let conversationId: String
    public let messageId: String
    public let phase: BotMessagePhase
    public let isFinal: Bool?
    public let contentRevision: Int?

    public init(
        botId: String = "",
        conversationId: String = "",
        messageId: String,
        phase: BotMessagePhase = .unknown,
        isFinal: Bool? = nil,
        contentRevision: Int? = nil
    ) {
        self.botId = botId
        self.conversationId = conversationId
        self.messageId = messageId
        self.phase = phase
        self.isFinal = isFinal
        self.contentRevision = contentRevision
    }

    private enum CodingKeys: String, CodingKey {
        case botId
        case conversationId
        case messageId
        case phase
        case isFinal
        case contentRevision
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.botId = (try? container.decodeIfPresent(String.self, forKey: .botId)) ?? ""
        self.conversationId = (try? container.decodeIfPresent(String.self, forKey: .conversationId)) ?? ""
        self.messageId = try container.decode(String.self, forKey: .messageId)
        let rawPhase = try? container.decodeIfPresent(String.self, forKey: .phase)
        self.phase = BotMessagePhase(rawOptional: rawPhase)
        self.isFinal = try? container.decodeIfPresent(Bool.self, forKey: .isFinal)
        self.contentRevision = try? container.decodeIfPresent(Int.self, forKey: .contentRevision)
    }

    public var isPhaseFinal: Bool {
        phase.isFinal
    }
}

/// Ephemeral progress heartbeat emitted for an active multi-bot room turn (`room.progress`).
public struct RoomProgressEvent: Codable, Sendable, Equatable, Hashable {
    public let roomId: String
    public let chainId: String?
    public let botId: String
    public let displayName: String?
    public let provider: String?
    public let model: String?
    public let hop: Int?
    public let maxHops: Int?
    public let phase: String?
    public let label: String
    public let heartbeat: Bool
    public let hasOutput: Bool

    public init(
        roomId: String,
        chainId: String? = nil,
        botId: String,
        displayName: String? = nil,
        provider: String? = nil,
        model: String? = nil,
        hop: Int? = nil,
        maxHops: Int? = nil,
        phase: String? = nil,
        label: String,
        heartbeat: Bool = true,
        hasOutput: Bool = false
    ) {
        self.roomId = roomId
        self.chainId = chainId
        self.botId = botId
        self.displayName = displayName
        self.provider = provider
        self.model = model
        self.hop = hop
        self.maxHops = maxHops
        self.phase = phase
        self.label = label
        self.heartbeat = heartbeat
        self.hasOutput = hasOutput
    }

    private enum CodingKeys: String, CodingKey {
        case roomId
        case chainId
        case botId
        case displayName
        case provider
        case model
        case hop
        case maxHops
        case phase
        case label
        case heartbeat
        case hasOutput
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.roomId = try container.decode(String.self, forKey: .roomId)
        self.chainId = try container.decodeIfPresent(String.self, forKey: .chainId)
        self.botId = try container.decodeIfPresent(String.self, forKey: .botId) ?? ""
        self.displayName = try container.decodeIfPresent(String.self, forKey: .displayName)
        self.provider = try container.decodeIfPresent(String.self, forKey: .provider)
        self.model = try container.decodeIfPresent(String.self, forKey: .model)
        self.hop = try container.decodeIfPresent(Int.self, forKey: .hop)
        self.maxHops = try container.decodeIfPresent(Int.self, forKey: .maxHops)
        self.phase = try container.decodeIfPresent(String.self, forKey: .phase)
        self.label = try container.decodeIfPresent(String.self, forKey: .label) ?? ""
        self.heartbeat = try container.decodeIfPresent(Bool.self, forKey: .heartbeat) ?? true
        self.hasOutput = try container.decodeIfPresent(Bool.self, forKey: .hasOutput) ?? false
    }
}

/// Bounded FIFO tracker that rejects late progress heartbeats for already-completed or failed
/// turns, messages, runs, and room chains.
public struct ProgressLivenessGuard: Sendable, Equatable {
    public static let defaultCapacity: Int = 512

    private let capacity: Int
    private var terminalTurnIds: [String] = []
    private var terminalMessageIds: [String] = []
    private var terminalRunIds: [String] = []
    private var terminalRoomChainIds: [String] = []

    public init(capacity: Int = ProgressLivenessGuard.defaultCapacity) {
        self.capacity = max(1, capacity)
    }

    public mutating func markTurnTerminal(_ turnId: String) {
        Self.insert(turnId, into: &terminalTurnIds, capacity: capacity)
    }

    public mutating func markMessageTerminal(_ messageId: String) {
        Self.insert(messageId, into: &terminalMessageIds, capacity: capacity)
    }

    public mutating func markRunTerminal(_ runId: String) {
        Self.insert(runId, into: &terminalRunIds, capacity: capacity)
    }

    public mutating func markRoomChainTerminal(roomId: String, chainId: String?) {
        guard let chainId, !chainId.isEmpty else { return }
        Self.insert("\(roomId)::\(chainId)", into: &terminalRoomChainIds, capacity: capacity)
    }

    public mutating func clearRoomChainTerminal(roomId: String, chainId: String?) {
        guard let chainId, !chainId.isEmpty else { return }
        let key = "\(roomId)::\(chainId)"
        terminalRoomChainIds.removeAll { $0 == key }
    }

    public func isTurnTerminal(_ turnId: String) -> Bool {
        !turnId.isEmpty && terminalTurnIds.contains(turnId)
    }

    public func isMessageTerminal(_ messageId: String) -> Bool {
        !messageId.isEmpty && terminalMessageIds.contains(messageId)
    }

    public func isRunTerminal(_ runId: String) -> Bool {
        !runId.isEmpty && terminalRunIds.contains(runId)
    }

    public func isRoomChainTerminal(roomId: String, chainId: String?) -> Bool {
        guard let chainId, !chainId.isEmpty else { return false }
        return terminalRoomChainIds.contains("\(roomId)::\(chainId)")
    }

    public func canAccept(turnProgress: AgentTurnProgressEvent, isRunActive: Bool, activeRunId: String?) -> Bool {
        guard isRunActive else { return false }
        if isTurnTerminal(turnProgress.turnId) {
            return false
        }
        if let activeRunId, isRunTerminal(activeRunId) {
            return false
        }
        return true
    }

    public func canAccept(
        botChatProgress: BotChatProgressEvent,
        isRunActive: Bool,
        activeRunId: String?,
        finishedMessageIds: Set<String>,
        activeChatMessageIds: Set<String> = []
    ) -> Bool {
        if isMessageTerminal(botChatProgress.messageId) || finishedMessageIds.contains(botChatProgress.messageId) {
            return false
        }
        if isRunActive {
            if let activeRunId, isRunTerminal(activeRunId) {
                return false
            }
            return true
        }
        return activeChatMessageIds.contains(botChatProgress.messageId)
    }

    public func canAccept(roomProgress: RoomProgressEvent, roomState: String) -> Bool {
        if isRoomChainTerminal(roomId: roomProgress.roomId, chainId: roomProgress.chainId) {
            return false
        }
        let normalized = roomState.trimmingCharacters(in: .whitespacesAndNewlines).uppercased()
        let terminalStates: Set<String> = [
            "COMPLETED",
            "HALTED",
            "HALTED_LOOP",
            "HALTED_BUDGET",
            "STOPPED",
            "ESTOPPED",
            "ARCHIVED",
            "CLOSED"
        ]
        if terminalStates.contains(normalized) {
            return false
        }
        return true
    }

    private static func insert(_ rawId: String, into storage: inout [String], capacity: Int) {
        let trimmed = rawId.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, !storage.contains(trimmed) else { return }
        storage.append(trimmed)
        if storage.count > capacity {
            storage.removeFirst(storage.count - capacity)
        }
    }
}
