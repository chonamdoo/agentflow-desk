import AgentFlowDomain
import Foundation

public enum JsonValue: Codable, Sendable, Equatable, Hashable {
    case null
    case bool(Bool)
    case int(Int64)
    case double(Double)
    case string(String)
    case array([JsonValue])
    case object([String: JsonValue])

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        if container.decodeNil() {
            self = .null
        } else if let bool = try? container.decode(Bool.self) {
            self = .bool(bool)
        } else if let int = try? container.decode(Int64.self) {
            self = .int(int)
        } else if let double = try? container.decode(Double.self) {
            self = .double(double)
        } else if let string = try? container.decode(String.self) {
            self = .string(string)
        } else if let array = try? container.decode([JsonValue].self) {
            self = .array(array)
        } else if let object = try? container.decode([String: JsonValue].self) {
            self = .object(object)
        } else {
            throw DecodingError.dataCorruptedError(
                in: container,
                debugDescription: "Unsupported JSON value"
            )
        }
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.singleValueContainer()
        switch self {
        case .null:
            try container.encodeNil()
        case .bool(let value):
            try container.encode(value)
        case .int(let value):
            try container.encode(value)
        case .double(let value):
            try container.encode(value)
        case .string(let value):
            try container.encode(value)
        case .array(let value):
            try container.encode(value)
        case .object(let value):
            try container.encode(value)
        }
    }

    public var stringValue: String? {
        if case .string(let value) = self { return value }
        return nil
    }

    public var boolValue: Bool? {
        if case .bool(let value) = self { return value }
        return nil
    }

    public var intValue: Int? {
        switch self {
        case .int(let value): return Int(value)
        case .double(let value): return Int(value)
        default: return nil
        }
    }

    public var objectValue: [String: JsonValue]? {
        if case .object(let value) = self { return value }
        return nil
    }

    public var arrayValue: [JsonValue]? {
        if case .array(let value) = self { return value }
        return nil
    }
}

public enum JsonPatchOp: Codable, Sendable, Equatable, Hashable {
    case add(path: String, value: JsonValue)
    case replace(path: String, value: JsonValue)
    case remove(path: String)

    private enum CodingKeys: String, CodingKey {
        case op
        case path
        case value
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        let op = try container.decode(String.self, forKey: .op)
        let path = try container.decode(String.self, forKey: .path)
        switch op {
        case "add":
            let value = try container.decode(JsonValue.self, forKey: .value)
            self = .add(path: path, value: value)
        case "replace":
            let value = try container.decode(JsonValue.self, forKey: .value)
            self = .replace(path: path, value: value)
        case "remove":
            self = .remove(path: path)
        default:
            throw DecodingError.dataCorruptedError(
                forKey: .op,
                in: container,
                debugDescription: "Unsupported JSON Patch op: \(op)"
            )
        }
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        switch self {
        case .add(let path, let value):
            try container.encode("add", forKey: .op)
            try container.encode(path, forKey: .path)
            try container.encode(value, forKey: .value)
        case .replace(let path, let value):
            try container.encode("replace", forKey: .op)
            try container.encode(path, forKey: .path)
            try container.encode(value, forKey: .value)
        case .remove(let path):
            try container.encode("remove", forKey: .op)
            try container.encode(path, forKey: .path)
        }
    }
}

public struct AgUiInterrupt: Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let reason: String
    public let payload: [String: JsonValue]?

    public init(id: String, reason: String, payload: [String: JsonValue]? = nil) {
        self.id = id
        self.reason = reason
        self.payload = payload
    }
}

public enum AgUiRunOutcome: String, Codable, Sendable, Equatable, Hashable {
    case success
    case interrupt
}

public enum AgUiMessageRole: String, Codable, Sendable, Equatable, Hashable {
    case developer
    case system
    case assistant
    case user
    case tool
}

public enum AgUiEvent: Codable, Sendable, Equatable, Hashable {
    case runStarted(threadId: String, runId: String, timestamp: Int64)
    case runFinished(
        threadId: String,
        runId: String,
        timestamp: Int64,
        outcome: AgUiRunOutcome,
        interrupt: AgUiInterrupt?,
        result: JsonValue?
    )
    case runError(threadId: String, runId: String, timestamp: Int64, message: String, code: String?)
    case stepStarted(threadId: String, runId: String, stepName: String, timestamp: Int64)
    case stepFinished(threadId: String, runId: String, stepName: String, timestamp: Int64)
    case textMessageStart(messageId: String, role: AgUiMessageRole, timestamp: Int64)
    case textMessageContent(messageId: String, delta: String, timestamp: Int64)
    case textMessageEnd(messageId: String, timestamp: Int64)
    case toolCallStart(toolCallId: String, toolCallName: String, parentMessageId: String?, timestamp: Int64)
    case toolCallArgs(toolCallId: String, delta: String, timestamp: Int64)
    case toolCallEnd(toolCallId: String, timestamp: Int64)
    case toolCallResult(messageId: String, toolCallId: String, content: String, role: String?, timestamp: Int64)
    case stateSnapshot(snapshot: [String: JsonValue], timestamp: Int64)
    case stateDelta(delta: [JsonPatchOp], timestamp: Int64)
    case activitySnapshot(
        messageId: String,
        activityType: String,
        content: [String: JsonValue],
        replace: Bool,
        timestamp: Int64
    )
    case activityDelta(
        messageId: String,
        activityType: String,
        patch: [JsonPatchOp],
        timestamp: Int64
    )
    case genUiActivity(GenUiActivityEvent)
    case custom(name: String, value: JsonValue, timestamp: Int64)
    case botBrowserStep(BotBrowserStep, timestamp: Int64)
    case botBrowserScreenshot(BotBrowserScreenshot, timestamp: Int64)
    case botBrowserWall(BotBrowserWallAlert, timestamp: Int64)
    case agentTurnProgress(AgentTurnProgressEvent, timestamp: Int64)
    case botChatProgress(BotChatProgressEvent, timestamp: Int64)
    case botChatMessage(BotChatMessageEvent, timestamp: Int64)
    case roomProgress(RoomProgressEvent, timestamp: Int64)

    private enum CodingKeys: String, CodingKey {
        case type
        case threadId
        case runId
        case timestamp
        case outcome
        case interrupt
        case result
        case message
        case code
        case stepName
        case messageId
        case role
        case delta
        case toolCallId
        case toolCallName
        case parentMessageId
        case content
        case snapshot
        case activityType
        case botId
        case replace
        case patch
        case name
        case value
        case payload
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        let type = try container.decode(String.self, forKey: .type)
        let timestamp = try container.decodeIfPresent(Int64.self, forKey: .timestamp) ?? 0

        switch type {
        case "RUN_STARTED":
            self = .runStarted(
                threadId: try container.decode(String.self, forKey: .threadId),
                runId: try container.decode(String.self, forKey: .runId),
                timestamp: timestamp
            )
        case "RUN_FINISHED":
            self = .runFinished(
                threadId: try container.decode(String.self, forKey: .threadId),
                runId: try container.decode(String.self, forKey: .runId),
                timestamp: timestamp,
                outcome: try container.decode(AgUiRunOutcome.self, forKey: .outcome),
                interrupt: try container.decodeIfPresent(AgUiInterrupt.self, forKey: .interrupt),
                result: try container.decodeIfPresent(JsonValue.self, forKey: .result)
            )
        case "RUN_ERROR":
            self = .runError(
                threadId: try container.decode(String.self, forKey: .threadId),
                runId: try container.decode(String.self, forKey: .runId),
                timestamp: timestamp,
                message: try container.decode(String.self, forKey: .message),
                code: try container.decodeIfPresent(String.self, forKey: .code)
            )
        case "STEP_STARTED":
            self = .stepStarted(
                threadId: try container.decode(String.self, forKey: .threadId),
                runId: try container.decode(String.self, forKey: .runId),
                stepName: try container.decode(String.self, forKey: .stepName),
                timestamp: timestamp
            )
        case "STEP_FINISHED":
            self = .stepFinished(
                threadId: try container.decode(String.self, forKey: .threadId),
                runId: try container.decode(String.self, forKey: .runId),
                stepName: try container.decode(String.self, forKey: .stepName),
                timestamp: timestamp
            )
        case "TEXT_MESSAGE_START":
            self = .textMessageStart(
                messageId: try container.decode(String.self, forKey: .messageId),
                role: try container.decodeIfPresent(AgUiMessageRole.self, forKey: .role) ?? .assistant,
                timestamp: timestamp
            )
        case "TEXT_MESSAGE_CONTENT":
            self = .textMessageContent(
                messageId: try container.decode(String.self, forKey: .messageId),
                delta: try container.decode(String.self, forKey: .delta),
                timestamp: timestamp
            )
        case "TEXT_MESSAGE_END":
            self = .textMessageEnd(
                messageId: try container.decode(String.self, forKey: .messageId),
                timestamp: timestamp
            )
        case "TOOL_CALL_START":
            self = .toolCallStart(
                toolCallId: try container.decode(String.self, forKey: .toolCallId),
                toolCallName: try container.decode(String.self, forKey: .toolCallName),
                parentMessageId: try container.decodeIfPresent(String.self, forKey: .parentMessageId),
                timestamp: timestamp
            )
        case "TOOL_CALL_ARGS":
            self = .toolCallArgs(
                toolCallId: try container.decode(String.self, forKey: .toolCallId),
                delta: try container.decode(String.self, forKey: .delta),
                timestamp: timestamp
            )
        case "TOOL_CALL_END":
            self = .toolCallEnd(
                toolCallId: try container.decode(String.self, forKey: .toolCallId),
                timestamp: timestamp
            )
        case "TOOL_CALL_RESULT":
            self = .toolCallResult(
                messageId: try container.decode(String.self, forKey: .messageId),
                toolCallId: try container.decode(String.self, forKey: .toolCallId),
                content: try container.decode(String.self, forKey: .content),
                role: try container.decodeIfPresent(String.self, forKey: .role),
                timestamp: timestamp
            )
        case "STATE_SNAPSHOT":
            self = .stateSnapshot(
                snapshot: try container.decode([String: JsonValue].self, forKey: .snapshot),
                timestamp: timestamp
            )
        case "STATE_DELTA":
            self = .stateDelta(
                delta: try container.decode([JsonPatchOp].self, forKey: .delta),
                timestamp: timestamp
            )
        case "ACTIVITY_SNAPSHOT":
            let messageId = try container.decode(String.self, forKey: .messageId)
            let activityType = try container.decode(String.self, forKey: .activityType)
            let content = try container.decode([String: JsonValue].self, forKey: .content)
            let replace = try container.decodeIfPresent(Bool.self, forKey: .replace) ?? true
            if GenUiActivityMapper.isGenUi(activityType) {
                self = .genUiActivity(GenUiActivityEvent(
                    messageId: messageId, activityType: activityType,
                    owner: try Self.genUiOwner(in: container, content: content),
                    change: .snapshot(content: content, replace: replace),
                    timestamp: timestamp
                ))
            } else {
                self = .activitySnapshot(
                    messageId: messageId, activityType: activityType, content: content,
                    replace: replace, timestamp: timestamp
                )
            }
        case "ACTIVITY_DELTA":
            let messageId = try container.decode(String.self, forKey: .messageId)
            let activityType = try container.decode(String.self, forKey: .activityType)
            let patch = try container.decode([JsonPatchOp].self, forKey: .patch)
            if GenUiActivityMapper.isGenUi(activityType) {
                self = .genUiActivity(GenUiActivityEvent(
                    messageId: messageId, activityType: activityType,
                    owner: try Self.genUiOwner(in: container, content: [:]),
                    change: .patch(patch),
                    timestamp: timestamp
                ))
            } else {
                self = .activityDelta(
                    messageId: messageId, activityType: activityType, patch: patch, timestamp: timestamp
                )
            }
        case "CUSTOM":
            self = .custom(
                name: try container.decode(String.self, forKey: .name),
                value: try container.decodeIfPresent(JsonValue.self, forKey: .value) ?? .null,
                timestamp: timestamp
            )
        case "bot.browser.step":
            if let wrapped = try container.decodeIfPresent(BotBrowserStep.self, forKey: .payload) {
                self = .botBrowserStep(wrapped, timestamp: timestamp)
            } else {
                self = .botBrowserStep(try BotBrowserStep(from: decoder), timestamp: timestamp)
            }
        case "bot.browser.screenshot":
            if let wrapped = try container.decodeIfPresent(BotBrowserScreenshot.self, forKey: .payload) {
                self = .botBrowserScreenshot(wrapped, timestamp: timestamp)
            } else {
                self = .botBrowserScreenshot(try BotBrowserScreenshot(from: decoder), timestamp: timestamp)
            }
        case "bot.browser.wall":
            if let wrapped = try container.decodeIfPresent(BotBrowserWallAlert.self, forKey: .payload) {
                self = .botBrowserWall(wrapped, timestamp: timestamp)
            } else {
                self = .botBrowserWall(try BotBrowserWallAlert(from: decoder), timestamp: timestamp)
            }
        case "agent.turn.progress":
            if let wrapped = try container.decodeIfPresent(AgentTurnProgressEvent.self, forKey: .payload) {
                self = .agentTurnProgress(wrapped, timestamp: timestamp)
            } else {
                self = .agentTurnProgress(try AgentTurnProgressEvent(from: decoder), timestamp: timestamp)
            }
        case "bot.chat.progress":
            if let wrapped = try container.decodeIfPresent(BotChatProgressEvent.self, forKey: .payload) {
                self = .botChatProgress(wrapped, timestamp: timestamp)
            } else {
                self = .botChatProgress(try BotChatProgressEvent(from: decoder), timestamp: timestamp)
            }
        case "room.progress":
            if let wrapped = try container.decodeIfPresent(RoomProgressEvent.self, forKey: .payload) {
                self = .roomProgress(wrapped, timestamp: timestamp)
            } else {
                self = .roomProgress(try RoomProgressEvent(from: decoder), timestamp: timestamp)
            }
        case "bot.chat.message":
            if let wrapped = try container.decodeIfPresent(BotChatMessageEvent.self, forKey: .payload) {
                self = .botChatMessage(wrapped, timestamp: timestamp)
            } else {
                self = .botChatMessage(try BotChatMessageEvent(from: decoder), timestamp: timestamp)
            }
        case "agent.turn.completed", "agent.turn.failed", "agent.turn.cancelled":
            let payloadValue = try container.decodeIfPresent(JsonValue.self, forKey: .payload)
                ?? (try? JsonValue(from: decoder))
                ?? .null
            self = .custom(name: type, value: payloadValue, timestamp: timestamp)
        case "RESYNC_REQUIRED":
            let payloadValue = (try? JsonValue(from: decoder)) ?? .null
            self = .custom(name: "resync_required", value: payloadValue, timestamp: timestamp)
        default:
            throw DecodingError.dataCorruptedError(
                forKey: .type,
                in: container,
                debugDescription: "Unknown AG-UI event type: \(type)"
            )
        }
    }

    private static func genUiOwner(
        in container: KeyedDecodingContainer<CodingKeys>, content: [String: JsonValue]
    ) throws -> GenUiOwner {
        let contentOwners: [String?] = content["botId"] == nil ? [] : [GenUiActivityMapper.exactBotId(content["botId"])]
        let outer: GenUiOwner
        if container.contains(.botId) {
            let botId = try container.decode(String.self, forKey: .botId)
            guard GenUiActivityMapper.exactBotId(.string(botId)) != nil else {
                throw DecodingError.dataCorruptedError(
                    forKey: .botId, in: container, debugDescription: "Untrusted bot identity"
                )
            }
            outer = .valid(botId)
        } else {
            outer = .missing
        }
        let resolved = GenUiOwner.resolve(outer: outer, content: contentOwners)
        guard resolved != .conflict else {
            throw DecodingError.dataCorruptedError(
                forKey: .botId, in: container, debugDescription: "Untrusted bot identity"
            )
        }
        return resolved
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        switch self {
        case .runStarted(let threadId, let runId, let timestamp):
            try container.encode("RUN_STARTED", forKey: .type)
            try container.encode(threadId, forKey: .threadId)
            try container.encode(runId, forKey: .runId)
            try container.encode(timestamp, forKey: .timestamp)
        case .runFinished(let threadId, let runId, let timestamp, let outcome, let interrupt, let result):
            try container.encode("RUN_FINISHED", forKey: .type)
            try container.encode(threadId, forKey: .threadId)
            try container.encode(runId, forKey: .runId)
            try container.encode(timestamp, forKey: .timestamp)
            try container.encode(outcome, forKey: .outcome)
            try container.encodeIfPresent(interrupt, forKey: .interrupt)
            try container.encodeIfPresent(result, forKey: .result)
        case .runError(let threadId, let runId, let timestamp, let message, let code):
            try container.encode("RUN_ERROR", forKey: .type)
            try container.encode(threadId, forKey: .threadId)
            try container.encode(runId, forKey: .runId)
            try container.encode(timestamp, forKey: .timestamp)
            try container.encode(message, forKey: .message)
            try container.encodeIfPresent(code, forKey: .code)
        case .stepStarted(let threadId, let runId, let stepName, let timestamp):
            try container.encode("STEP_STARTED", forKey: .type)
            try container.encode(threadId, forKey: .threadId)
            try container.encode(runId, forKey: .runId)
            try container.encode(stepName, forKey: .stepName)
            try container.encode(timestamp, forKey: .timestamp)
        case .stepFinished(let threadId, let runId, let stepName, let timestamp):
            try container.encode("STEP_FINISHED", forKey: .type)
            try container.encode(threadId, forKey: .threadId)
            try container.encode(runId, forKey: .runId)
            try container.encode(stepName, forKey: .stepName)
            try container.encode(timestamp, forKey: .timestamp)
        case .textMessageStart(let messageId, let role, let timestamp):
            try container.encode("TEXT_MESSAGE_START", forKey: .type)
            try container.encode(messageId, forKey: .messageId)
            try container.encode(role, forKey: .role)
            try container.encode(timestamp, forKey: .timestamp)
        case .textMessageContent(let messageId, let delta, let timestamp):
            try container.encode("TEXT_MESSAGE_CONTENT", forKey: .type)
            try container.encode(messageId, forKey: .messageId)
            try container.encode(delta, forKey: .delta)
            try container.encode(timestamp, forKey: .timestamp)
        case .textMessageEnd(let messageId, let timestamp):
            try container.encode("TEXT_MESSAGE_END", forKey: .type)
            try container.encode(messageId, forKey: .messageId)
            try container.encode(timestamp, forKey: .timestamp)
        case .toolCallStart(let toolCallId, let toolCallName, let parentMessageId, let timestamp):
            try container.encode("TOOL_CALL_START", forKey: .type)
            try container.encode(toolCallId, forKey: .toolCallId)
            try container.encode(toolCallName, forKey: .toolCallName)
            try container.encodeIfPresent(parentMessageId, forKey: .parentMessageId)
            try container.encode(timestamp, forKey: .timestamp)
        case .toolCallArgs(let toolCallId, let delta, let timestamp):
            try container.encode("TOOL_CALL_ARGS", forKey: .type)
            try container.encode(toolCallId, forKey: .toolCallId)
            try container.encode(delta, forKey: .delta)
            try container.encode(timestamp, forKey: .timestamp)
        case .toolCallEnd(let toolCallId, let timestamp):
            try container.encode("TOOL_CALL_END", forKey: .type)
            try container.encode(toolCallId, forKey: .toolCallId)
            try container.encode(timestamp, forKey: .timestamp)
        case .toolCallResult(let messageId, let toolCallId, let content, let role, let timestamp):
            try container.encode("TOOL_CALL_RESULT", forKey: .type)
            try container.encode(messageId, forKey: .messageId)
            try container.encode(toolCallId, forKey: .toolCallId)
            try container.encode(content, forKey: .content)
            try container.encodeIfPresent(role, forKey: .role)
            try container.encode(timestamp, forKey: .timestamp)
        case .stateSnapshot(let snapshot, let timestamp):
            try container.encode("STATE_SNAPSHOT", forKey: .type)
            try container.encode(snapshot, forKey: .snapshot)
            try container.encode(timestamp, forKey: .timestamp)
        case .stateDelta(let delta, let timestamp):
            try container.encode("STATE_DELTA", forKey: .type)
            try container.encode(delta, forKey: .delta)
            try container.encode(timestamp, forKey: .timestamp)
        case .activitySnapshot(let messageId, let activityType, let content, let replace, let timestamp):
            try container.encode("ACTIVITY_SNAPSHOT", forKey: .type)
            try container.encode(messageId, forKey: .messageId)
            try container.encode(activityType, forKey: .activityType)
            try container.encode(content, forKey: .content)
            try container.encode(replace, forKey: .replace)
            try container.encode(timestamp, forKey: .timestamp)
        case .activityDelta(let messageId, let activityType, let patch, let timestamp):
            try container.encode("ACTIVITY_DELTA", forKey: .type)
            try container.encode(messageId, forKey: .messageId)
            try container.encode(activityType, forKey: .activityType)
            try container.encode(patch, forKey: .patch)
            try container.encode(timestamp, forKey: .timestamp)
        case .genUiActivity(let event):
            try container.encodeIfPresent(event.owner.botId, forKey: .botId)
            try event.wireEvent.encode(to: encoder)
        case .custom(let name, let value, let timestamp):
            try container.encode("CUSTOM", forKey: .type)
            try container.encode(name, forKey: .name)
            try container.encode(value, forKey: .value)
            try container.encode(timestamp, forKey: .timestamp)
        case .botBrowserStep(let step, let timestamp):
            try container.encode("bot.browser.step", forKey: .type)
            try container.encode(step, forKey: .payload)
            try container.encode(timestamp, forKey: .timestamp)
        case .botBrowserScreenshot(let shot, let timestamp):
            try container.encode("bot.browser.screenshot", forKey: .type)
            try container.encode(shot, forKey: .payload)
            try container.encode(timestamp, forKey: .timestamp)
        case .botBrowserWall(let wall, let timestamp):
            try container.encode("bot.browser.wall", forKey: .type)
            try container.encode(wall, forKey: .payload)
            try container.encode(timestamp, forKey: .timestamp)
        case .agentTurnProgress(let progress, let timestamp):
            try container.encode("agent.turn.progress", forKey: .type)
            try container.encode(progress, forKey: .payload)
            try container.encode(timestamp, forKey: .timestamp)
        case .botChatProgress(let progress, let timestamp):
            try container.encode("bot.chat.progress", forKey: .type)
            try container.encode(progress, forKey: .payload)
            try container.encode(timestamp, forKey: .timestamp)
        case .botChatMessage(let message, let timestamp):
            try container.encode("bot.chat.message", forKey: .type)
            try container.encode(message, forKey: .payload)
            try container.encode(timestamp, forKey: .timestamp)
        case .roomProgress(let progress, let timestamp):
            try container.encode("room.progress", forKey: .type)
            try container.encode(progress, forKey: .payload)
            try container.encode(timestamp, forKey: .timestamp)
        }
    }
}
