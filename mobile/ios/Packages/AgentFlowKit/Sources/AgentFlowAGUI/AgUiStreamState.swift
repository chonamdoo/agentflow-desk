import AgentFlowDomain
import Foundation

public struct AgUiTranscriptMessage: Identifiable, Sendable, Equatable {
    public let id: String
    public let role: AgUiMessageRole
    public var text: String
    public var isFinished: Bool
    public let timestamp: Int64

    public init(id: String, role: AgUiMessageRole, text: String, isFinished: Bool, timestamp: Int64) {
        self.id = id
        self.role = role
        self.text = text
        self.isFinished = isFinished
        self.timestamp = timestamp
    }
}

public struct AgUiToolCall: Identifiable, Sendable, Equatable {
    public let id: String
    public let name: String
    public var argumentsBuffer: String
    public var resultContent: String?
    public var isFinished: Bool

    public init(
        id: String,
        name: String,
        argumentsBuffer: String = "",
        resultContent: String? = nil,
        isFinished: Bool = false
    ) {
        self.id = id
        self.name = name
        self.argumentsBuffer = argumentsBuffer
        self.resultContent = resultContent
        self.isFinished = isFinished
    }
}

public struct AgUiActivityItem: Identifiable, Sendable, Equatable {
    public let id: String
    public let activityType: String
    public var content: [String: JsonValue]
    public var timestamp: Int64
    private(set) var boundBlockId: String?
    private(set) var boundBotId: String?
    private(set) var isRejected = false
    private var contentBeforeInference: [String: JsonValue]?

    public init(id: String, activityType: String, content: [String: JsonValue], timestamp: Int64) {
        self.id = id
        self.activityType = activityType
        self.content = content
        self.timestamp = timestamp
    }

    public var exactId: [UInt8] { Array(id.utf8) }

    init(opening event: GenUiActivityEvent) {
        self.init(id: event.messageId, activityType: event.activityType, content: [:], timestamp: event.timestamp)
        boundBotId = event.claimedBotId
    }

    mutating func applyGenUi(_ event: GenUiActivityEvent) -> Bool {
        guard isTarget(of: event) else { return false }
        switch event.change {
        case .rejectedSnapshot, .rejectedUpdate:
            return rejectGenUi()
        case .snapshot(let incoming, let replace):
            let canRecover = replace && (boundBotId == nil || boundBotId == event.claimedBotId)
            guard !isRejected || canRecover else { return false }
            return commitGenUi(replace ? incoming : recordedContent.merging(incoming) { _, next in next }, from: event)
        case .patch(let operations):
            guard !isRejected else { return false }
            guard A2UiSurfaceReader.isSafePatch(operations),
                  let patched = try? JsonPatchReducer.apply(operations, to: recordedContent) else { return rejectGenUi() }
            return commitGenUi(patched, from: event)
        }
    }

    private func isTarget(of event: GenUiActivityEvent) -> Bool {
        GenUiActivityMapper.isGenUi(activityType) && id.utf8.elementsEqual(event.messageId.utf8)
            && event.isAddressed(to: boundBotId)
    }

    private mutating func commitGenUi(_ candidate: [String: JsonValue], from event: GenUiActivityEvent) -> Bool {
        let contentBotId = GenUiActivityMapper.exactBotId(candidate["botId"])
        let botId = boundBotId ?? event.claimedBotId ?? contentBotId
        guard let blockId = GenUiActivityMapper.verifiedBlockId(of: candidate, messageId: id),
              boundBlockId == nil || boundBlockId == blockId,
              contentBotId == nil || contentBotId == botId else { return rejectGenUi() }
        if let rejected = GenUiActivityMapper.rejectedSurfaceContent(of: candidate, blockId: blockId) {
            return rejectGenUi(keeping: rejected)
        }
        boundBlockId = blockId
        boundBotId = botId
        content = candidate
        contentBeforeInference = nil
        timestamp = event.timestamp
        isRejected = false
        return true
    }

    private mutating func rejectGenUi(
        keeping rejected: [String: JsonValue] = GenUiActivityMapper.rejectedContent
    ) -> Bool {
        content = rejected
        contentBeforeInference = nil
        isRejected = true
        return false
    }

    private var recordedContent: [String: JsonValue] { contentBeforeInference ?? content }

    var recordedSubmissionBlockId: String? {
        let isSubmitted = !isRejected && recordedContent["status"] == .string("submitted")
        return isSubmitted ? boundBlockId : nil
    }

    mutating func inferSubmission() {
        guard !isRejected, contentBeforeInference == nil, recordedSubmissionBlockId == nil else { return }
        contentBeforeInference = content
        content["status"] = .string("submitted")
    }
}

public enum AgUiStreamConnectionStatus: Sendable, Equatable {
    case disconnected
    case connecting
    case connected
    case reconnecting(attempt: Int)
    case failed(String)
}

public struct AgUiSessionState: Sendable, Equatable {
    public var connectionStatus: AgUiStreamConnectionStatus
    public var activeRunId: String?
    public var isRunning: Bool
    public var activeSteps: [String]
    public var completedSteps: [String]
    public var messages: [AgUiTranscriptMessage]
    public var toolCalls: [AgUiToolCall]
    public var snapshot: [String: JsonValue]
    public var activities: [AgUiActivityItem]
    public var activeInterrupt: AgUiInterrupt?
    public var lastRunError: String?
    public var lastCustomEventName: String?
    public var reviewAlphaReceipt: [String: JsonValue]?
    public var patchFailureCount: Int
    public var browserActivity: BotBrowserActivityState
    public var liveProgressLabel: String?
    public var liveProgressPhase: String?
    public var lastProgressTimestampMs: Int64?
    public var lastHeartbeatSequence: Int
    public var roomProgressByRoomId: [String: RoomProgressEvent]
    public var progressGuard: ProgressLivenessGuard
    public var botChatRevision: Int
    public private(set) var botResyncRevision = 0
    private var submittedGenUiOwners: [String: Set<String?>] = [:]

    public mutating func requestBotResync() {
        botChatRevision += 1
        botResyncRevision += 1
    }

    fileprivate mutating func settleGenUiSubmissions(changedAt changedIndex: Int) {
        let changed = activities[changedIndex]
        if let blockId = changed.recordedSubmissionBlockId {
            submittedGenUiOwners[blockId, default: []].insert(changed.boundBotId)
        }
        for index in activities.indices where hasSubmission(for: activities[index]) {
            activities[index].inferSubmission()
        }
    }

    private func hasSubmission(for activity: AgUiActivityItem) -> Bool {
        guard let blockId = activity.boundBlockId, let owners = submittedGenUiOwners[blockId] else { return false }
        return activity.boundBotId == nil || owners.contains(nil) || owners.contains(activity.boundBotId)
    }

    public var activeConversationId: String?
    public var activeStreamMessageId: String?
    public var activeStreamConversationId: String?
    public var activeChatMessageIds: Set<String>
    public var lastTerminalBotChatMessage: BotChatMessageEvent?

    public init(
        connectionStatus: AgUiStreamConnectionStatus = .disconnected,
        activeRunId: String? = nil,
        isRunning: Bool = false,
        activeSteps: [String] = [],
        completedSteps: [String] = [],
        messages: [AgUiTranscriptMessage] = [],
        toolCalls: [AgUiToolCall] = [],
        snapshot: [String: JsonValue] = [:],
        activities: [AgUiActivityItem] = [],
        activeInterrupt: AgUiInterrupt? = nil,
        lastRunError: String? = nil,
        lastCustomEventName: String? = nil,
        reviewAlphaReceipt: [String: JsonValue]? = nil,
        patchFailureCount: Int = 0,
        browserActivity: BotBrowserActivityState = BotBrowserActivityState(),
        liveProgressLabel: String? = nil,
        liveProgressPhase: String? = nil,
        lastProgressTimestampMs: Int64? = nil,
        lastHeartbeatSequence: Int = 0,
        roomProgressByRoomId: [String: RoomProgressEvent] = [:],
        progressGuard: ProgressLivenessGuard = ProgressLivenessGuard(),
        botChatRevision: Int = 0,
        activeConversationId: String? = nil,
        activeStreamMessageId: String? = nil,
        activeStreamConversationId: String? = nil,
        activeChatMessageIds: Set<String> = [],
        lastTerminalBotChatMessage: BotChatMessageEvent? = nil
    ) {
        self.connectionStatus = connectionStatus
        self.activeRunId = activeRunId
        self.isRunning = isRunning
        self.activeSteps = activeSteps
        self.completedSteps = completedSteps
        self.messages = messages
        self.toolCalls = toolCalls
        self.snapshot = snapshot
        self.activities = activities
        self.activeInterrupt = activeInterrupt
        self.lastRunError = lastRunError
        self.lastCustomEventName = lastCustomEventName
        self.reviewAlphaReceipt = reviewAlphaReceipt
        self.patchFailureCount = patchFailureCount
        self.browserActivity = browserActivity
        self.liveProgressLabel = liveProgressLabel
        self.liveProgressPhase = liveProgressPhase
        self.lastProgressTimestampMs = lastProgressTimestampMs
        self.lastHeartbeatSequence = lastHeartbeatSequence
        self.roomProgressByRoomId = roomProgressByRoomId
        self.progressGuard = progressGuard
        self.botChatRevision = botChatRevision
        self.activeConversationId = activeConversationId
        self.activeStreamMessageId = activeStreamMessageId
        self.activeStreamConversationId = activeStreamConversationId
        self.activeChatMessageIds = activeChatMessageIds
        self.lastTerminalBotChatMessage = lastTerminalBotChatMessage
    }

    public var estopActive: Bool {
        snapshot["estop"]?.objectValue?["active"]?.boolValue ?? false
    }

    public var pendingApprovalCount: Int {
        snapshot["pendingApprovalCount"]?.intValue ?? 0
    }
}

public enum AgUiStateReducer {
    public static func apply(_ event: AgUiEvent, to state: AgUiSessionState) -> AgUiSessionState {
        var next = state
        switch event {
        case .runStarted(_, let runId, let timestamp):
            guard !state.progressGuard.isRunTerminal(runId) else { return state }
            next.activeRunId = runId
            next.isRunning = true
            next.lastRunError = nil
            next.activeInterrupt = nil
            next.liveProgressLabel = nil
            next.liveProgressPhase = nil
            next.activeStreamMessageId = nil
            next.activeStreamConversationId = nil
            next.lastTerminalBotChatMessage = nil
            next.lastProgressTimestampMs = timestamp
            next.lastHeartbeatSequence += 1

        case .runFinished(_, let runId, _, let outcome, let interrupt, _):
            guard !state.progressGuard.isRunTerminal(runId) else { return state }
            next.activeRunId = runId
            next.isRunning = false
            next.liveProgressLabel = nil
            next.liveProgressPhase = nil
            next.activeStreamMessageId = nil
            next.activeStreamConversationId = nil
            next.progressGuard.markRunTerminal(runId)
            if outcome == .interrupt {
                next.activeInterrupt = interrupt
            } else {
                next.activeInterrupt = nil
            }

        case .runError(_, let runId, _, let message, let code):
            guard !state.progressGuard.isRunTerminal(runId)
                || (state.activeRunId == runId && state.activeInterrupt != nil && state.lastRunError == nil)
            else { return state }
            next.activeRunId = runId
            next.isRunning = false
            next.liveProgressLabel = nil
            next.liveProgressPhase = nil
            next.activeStreamMessageId = nil
            next.activeStreamConversationId = nil
            next.progressGuard.markRunTerminal(runId)
            next.lastRunError = code.map { "[\($0)] \(message)" } ?? message

        case .stepStarted(_, let runId, let stepName, _):
            guard !state.progressGuard.isRunTerminal(runId) else { return state }
            next.activeRunId = runId
            if !next.activeSteps.contains(stepName) {
                next.activeSteps.append(stepName)
            }

        case .stepFinished(_, let runId, let stepName, _):
            guard !state.progressGuard.isRunTerminal(runId) else { return state }
            next.activeRunId = runId
            next.activeSteps.removeAll { $0 == stepName }
            if !next.completedSteps.contains(stepName) {
                next.completedSteps.append(stepName)
            }

        case .textMessageStart(let messageId, let role, let timestamp):
            guard !state.progressGuard.isMessageTerminal(messageId) else { return state }
            if role == .assistant, let normalizedId = BotMessageMergePolicy.normalizedId(messageId) {
                next.activeStreamMessageId = normalizedId
                next.activeStreamConversationId = BotMessageMergePolicy.normalizedId(next.activeConversationId)
            }
            if let index = next.messages.firstIndex(where: { $0.id == messageId }) {
                guard !next.messages[index].isFinished else { return state }
                next.messages[index].text = ""
            } else {
                next.messages.append(
                    AgUiTranscriptMessage(
                        id: messageId,
                        role: role,
                        text: "",
                        isFinished: false,
                        timestamp: timestamp
                    )
                )
            }

        case .textMessageContent(let messageId, let delta, let timestamp):
            guard !state.progressGuard.isMessageTerminal(messageId) else { return state }
            if let index = next.messages.firstIndex(where: { $0.id == messageId }) {
                guard !next.messages[index].isFinished else { return state }
                next.messages[index].text += delta
            } else {
                next.messages.append(
                    AgUiTranscriptMessage(
                        id: messageId,
                        role: .assistant,
                        text: delta,
                        isFinished: false,
                        timestamp: timestamp
                    )
                )
            }

        case .textMessageEnd(let messageId, _):
            if let index = next.messages.firstIndex(where: { $0.id == messageId }) {
                next.messages[index].isFinished = true
            }
            if next.activeStreamMessageId == messageId {
                next.activeStreamMessageId = nil
                next.activeStreamConversationId = nil
            }
            next.progressGuard.markMessageTerminal(messageId)

        case .toolCallStart(let toolCallId, let toolCallName, _, _):
            if !next.toolCalls.contains(where: { $0.id == toolCallId }) {
                next.toolCalls.append(AgUiToolCall(id: toolCallId, name: toolCallName))
            }

        case .toolCallArgs(let toolCallId, let delta, _):
            if let index = next.toolCalls.firstIndex(where: { $0.id == toolCallId }) {
                next.toolCalls[index].argumentsBuffer += delta
            }

        case .toolCallEnd(let toolCallId, _):
            if let index = next.toolCalls.firstIndex(where: { $0.id == toolCallId }) {
                next.toolCalls[index].isFinished = true
            }

        case .toolCallResult(_, let toolCallId, let content, _, _):
            if let index = next.toolCalls.firstIndex(where: { $0.id == toolCallId }) {
                next.toolCalls[index].resultContent = content
                next.toolCalls[index].isFinished = true
            }

        case .stateSnapshot(let snapshot, _):
            next.snapshot = snapshot
            next.activities = []
            next.activeInterrupt = nil
            next.activeSteps = []
            next.lastRunError = nil
            next.browserActivity = BotBrowserActivityState(
                capabilities: state.browserActivity.capabilities
            )

        case .stateDelta(let delta, _):
            do {
                next.snapshot = try JsonPatchReducer.apply(delta, to: next.snapshot)
            } catch {
                next.patchFailureCount += 1
            }

        case .genUiActivity(let event):
            applyGenUi(event, to: &next)

        case .activitySnapshot(let messageId, let activityType, let content, let replace, let timestamp)
            where GenUiActivityMapper.isGenUi(activityType):
            let change = GenUiActivityEvent.Change.snapshot(content: content, replace: replace)
            applyGenUi(
                GenUiActivityEvent(messageId: messageId, activityType: activityType, change: change, timestamp: timestamp),
                to: &next
            )

        case .activityDelta(let messageId, let activityType, let patch, let timestamp)
            where GenUiActivityMapper.isGenUi(activityType):
            applyGenUi(
                GenUiActivityEvent(messageId: messageId, activityType: activityType, change: .patch(patch), timestamp: timestamp),
                to: &next
            )

        case .activitySnapshot(let messageId, let activityType, let content, let replace, let timestamp):
            switch activityType {
            case "BOT_BROWSER_STEP":
                if let step = decodeFromContent(BotBrowserStep.self, content: content) {
                    applyBrowserStep(step, to: &next.browserActivity)
                    return next
                }
            case "BOT_BROWSER_SCREENSHOT":
                if let shot = decodeFromContent(BotBrowserScreenshot.self, content: content) {
                    applyBrowserScreenshot(shot, to: &next.browserActivity)
                    return next
                }
            case "BOT_BROWSER_WALL":
                if let wall = decodeFromContent(BotBrowserWallAlert.self, content: content) {
                    applyBrowserWall(wall, to: &next.browserActivity)
                    return next
                }
            default:
                break
            }
            if let index = ordinaryIndex(of: messageId, in: next.activities) {
                guard !GenUiActivityMapper.isGenUi(next.activities[index].activityType) else {
                    next.patchFailureCount += 1
                    return next
                }
                next.activities[index].content = replace
                    ? content
                    : next.activities[index].content.merging(content) { _, incoming in incoming }
                next.activities[index].timestamp = timestamp
            } else {
                next.activities.append(
                    AgUiActivityItem(
                        id: messageId,
                        activityType: activityType,
                        content: content,
                        timestamp: timestamp
                    )
                )
            }

        case .activityDelta(let messageId, let activityType, let patch, let timestamp):
            if let index = ordinaryIndex(of: messageId, in: next.activities) {
                guard !GenUiActivityMapper.isGenUi(next.activities[index].activityType) else {
                    next.patchFailureCount += 1
                    return next
                }
                do {
                    next.activities[index].content = try JsonPatchReducer.apply(patch, to: next.activities[index].content)
                    next.activities[index].timestamp = timestamp
                } catch {
                    next.patchFailureCount += 1
                }
            } else {
                do {
                    let applied = try JsonPatchReducer.apply(patch, to: [:])
                    next.activities.append(
                        AgUiActivityItem(
                            id: messageId,
                            activityType: activityType,
                            content: applied,
                            timestamp: timestamp
                        )
                    )
                } catch {
                    next.patchFailureCount += 1
                }
            }

        case .custom(let name, let value, let timestamp):
            next.lastCustomEventName = name
            if name == "agentflow.review_alpha", let obj = value.objectValue {
                next.reviewAlphaReceipt = obj
            } else if name == "bot.browser.step", let obj = value.objectValue,
                      let step = decodeFromContent(BotBrowserStep.self, content: obj) {
                applyBrowserStep(step, to: &next.browserActivity)
            } else if name == "bot.browser.screenshot", let obj = value.objectValue,
                      let shot = decodeFromContent(BotBrowserScreenshot.self, content: obj) {
                applyBrowserScreenshot(shot, to: &next.browserActivity)
            } else if name == "bot.browser.wall", let obj = value.objectValue,
                      let wall = decodeFromContent(BotBrowserWallAlert.self, content: obj) {
                applyBrowserWall(wall, to: &next.browserActivity)
            } else if name == "agent.turn.progress", let obj = value.objectValue,
                      let progress = decodeFromContent(AgentTurnProgressEvent.self, content: obj) {
                applyTurnProgress(progress, timestamp: timestamp, to: &next)
            } else if name == "bot.chat.progress", let obj = value.objectValue,
                      let progress = decodeFromContent(BotChatProgressEvent.self, content: obj) {
                applyBotChatProgress(progress, timestamp: timestamp, to: &next)
            } else if name == "room.progress", let obj = value.objectValue,
                      let progress = decodeFromContent(RoomProgressEvent.self, content: obj) {
                applyRoomProgress(progress, timestamp: timestamp, to: &next)
            } else if name == "agent.turn.completed" || name == "agent.turn.failed" || name == "agent.turn.cancelled",
                      let obj = value.objectValue,
                      let turnId = obj["turnId"]?.stringValue,
                      !turnId.isEmpty {
                next.progressGuard.markTurnTerminal(turnId)
                next.liveProgressLabel = nil
                next.liveProgressPhase = nil
            } else if name == "bot.chat.message", let obj = value.objectValue,
                      let event = decodeFromContent(BotChatMessageEvent.self, content: obj) {
                applyBotChatMessage(event, timestamp: timestamp, to: &next)
            } else if name == "resync_required" || name == "desk.realtime.resync" {
                next.requestBotResync()
            }

        case .botBrowserStep(let step, _):
            applyBrowserStep(step, to: &next.browserActivity)

        case .botBrowserScreenshot(let shot, _):
            applyBrowserScreenshot(shot, to: &next.browserActivity)

        case .botBrowserWall(let wall, _):
            applyBrowserWall(wall, to: &next.browserActivity)

        case .agentTurnProgress(let progress, let timestamp):
            applyTurnProgress(progress, timestamp: timestamp, to: &next)

        case .botChatProgress(let progress, let timestamp):
            applyBotChatProgress(progress, timestamp: timestamp, to: &next)

        case .botChatMessage(let message, let timestamp):
            applyBotChatMessage(message, timestamp: timestamp, to: &next)

        case .roomProgress(let progress, let timestamp):
            applyRoomProgress(progress, timestamp: timestamp, to: &next)
        }
        return next
    }

    public static func reconcileStream(
        with messages: [BotChatMessage],
        conversationId: String?,
        in state: AgUiSessionState
    ) -> AgUiSessionState {
        var next = state
        let targetConv = BotMessageMergePolicy.normalizedId(conversationId ?? state.activeConversationId)
        if let targetConv {
            next.activeConversationId = targetConv
        }
        let scopedMessages = targetConv.map { BotMessageMergePolicy.filterMessages(messages, conversationId: $0) } ?? messages
        var inProgressIds = Set<String>()
        for message in scopedMessages where message.role == .assistant {
            if BotMessageMergePolicy.isFinal(message.phase) {
                next.progressGuard.markMessageTerminal(message.messageId)
            } else if message.phase.isInProgress {
                inProgressIds.insert(message.messageId)
            }
        }
        next.activeChatMessageIds = inProgressIds
        if inProgressIds.isEmpty && !next.isRunning && next.activeStreamMessageId == nil {
            next.liveProgressLabel = nil
            next.liveProgressPhase = nil
        }
        guard let targetConv,
              let streamMessageId = BotMessageMergePolicy.normalizedId(next.activeStreamMessageId) else {
            return next
        }
        if BotMessageMergePolicy.shouldReleaseStream(
            streamMessageId: streamMessageId,
            streamConversationId: targetConv,
            mergedMessages: messages,
            terminalEvent: next.lastTerminalBotChatMessage
        ) {
            next.progressGuard.markMessageTerminal(streamMessageId)
            next.activeChatMessageIds.remove(streamMessageId)
            next.liveProgressLabel = nil
            next.liveProgressPhase = nil
            next.activeStreamMessageId = nil
            next.activeStreamConversationId = nil
            if let index = next.messages.firstIndex(where: { $0.id == streamMessageId }) {
                next.messages[index].isFinished = true
            }
        }
        return next
    }

    private static func applyTurnProgress(
        _ progress: AgentTurnProgressEvent,
        timestamp: Int64,
        to state: inout AgUiSessionState
    ) {
        guard state.lastRunError == nil,
              state.progressGuard.canAccept(
                turnProgress: progress,
                isRunActive: state.isRunning,
                activeRunId: state.activeRunId
              ) else {
            return
        }
        let cleaned = progress.label.trimmingCharacters(in: .whitespacesAndNewlines)
        if !cleaned.isEmpty {
            state.liveProgressLabel = cleaned
        }
        if let phase = progress.phase, !phase.isEmpty {
            state.liveProgressPhase = phase
        }
        state.lastProgressTimestampMs = timestamp
        state.lastHeartbeatSequence += 1
    }

    private static func applyBotChatProgress(
        _ progress: BotChatProgressEvent,
        timestamp: Int64,
        to state: inout AgUiSessionState
    ) {
        guard BotMessageMergePolicy.matchesConversation(
            eventConversationId: progress.conversationId,
            activeConversationId: state.activeConversationId
        ) else {
            return
        }
        let finishedMessageIds = Set(state.messages.filter(\.isFinished).map(\.id))
        guard state.lastRunError == nil,
              state.progressGuard.canAccept(
                botChatProgress: progress,
                isRunActive: state.isRunning,
                activeRunId: state.activeRunId,
                finishedMessageIds: finishedMessageIds,
                activeChatMessageIds: state.activeChatMessageIds
              ) else {
            return
        }
        if let messageId = BotMessageMergePolicy.normalizedId(progress.messageId) {
            state.activeStreamMessageId = messageId
            state.activeStreamConversationId = BotMessageMergePolicy.normalizedId(progress.conversationId)
                ?? BotMessageMergePolicy.normalizedId(state.activeConversationId)
        }
        let cleaned = progress.label.trimmingCharacters(in: .whitespacesAndNewlines)
        if !cleaned.isEmpty {
            state.liveProgressLabel = cleaned
        }
        if let phase = progress.phase, !phase.isEmpty {
            state.liveProgressPhase = phase
        }
        state.lastProgressTimestampMs = timestamp
        state.lastHeartbeatSequence += 1
    }

    private static func applyBotChatMessage(
        _ message: BotChatMessageEvent,
        timestamp: Int64,
        to state: inout AgUiSessionState
    ) {
        guard BotMessageMergePolicy.matchesConversation(
            eventConversationId: message.conversationId,
            activeConversationId: state.activeConversationId
        ) else {
            return
        }
        state.botChatRevision += 1
        guard BotMessageMergePolicy.isTerminalEvent(message),
              let messageId = BotMessageMergePolicy.normalizedId(message.messageId) else {
            return
        }
        state.progressGuard.markMessageTerminal(messageId)
        state.activeChatMessageIds.remove(messageId)
        state.lastTerminalBotChatMessage = message
        if state.activeStreamMessageId == nil || state.activeStreamMessageId == messageId {
            state.liveProgressLabel = nil
            state.liveProgressPhase = nil
            state.activeStreamMessageId = nil
            state.activeStreamConversationId = nil
        }
        if let index = state.messages.firstIndex(where: { $0.id == messageId }) {
            state.messages[index].isFinished = true
        }
    }

    private static func applyRoomProgress(
        _ progress: RoomProgressEvent,
        timestamp: Int64,
        to state: inout AgUiSessionState
    ) {
        guard !state.progressGuard.isRoomChainTerminal(roomId: progress.roomId, chainId: progress.chainId) else {
            return
        }
        state.roomProgressByRoomId[progress.roomId] = progress
        state.lastProgressTimestampMs = timestamp
        state.lastHeartbeatSequence += 1
    }

    private static func applyGenUi(_ event: GenUiActivityEvent, to state: inout AgUiSessionState) {
        var isApplied = false
        if let index = state.activities.firstIndex(where: { $0.id.utf8.elementsEqual(event.messageId.utf8) }) {
            isApplied = state.activities[index].applyGenUi(event)
            state.settleGenUiSubmissions(changedAt: index)
        } else if event.createsActivity, !event.hasConflictingBotIds,
                  GenUiActivityMapper.namesABlock(event.messageId)
                    || !state.activities.contains(where: { $0.id == event.messageId }) {
            var activity = AgUiActivityItem(opening: event)
            isApplied = activity.applyGenUi(event)
            state.activities.append(activity)
            state.settleGenUiSubmissions(changedAt: state.activities.count - 1)
        }
        if !isApplied { state.patchFailureCount += 1 }
    }

    private static func ordinaryIndex(of messageId: String, in activities: [AgUiActivityItem]) -> Int? {
        activities.firstIndex { $0.id.utf8.elementsEqual(messageId.utf8) }
            ?? activities.firstIndex { $0.id == messageId && !GenUiActivityMapper.isGenUi($0.activityType) }
    }

    private static func decodeFromContent<T: Decodable>(_ type: T.Type, content: [String: JsonValue]) -> T? {
        guard let data = try? JSONEncoder().encode(content) else { return nil }
        return try? JSONDecoder().decode(T.self, from: data)
    }

    private static func applyBrowserStep(_ step: BotBrowserStep, to activity: inout BotBrowserActivityState) {
        if let idx = activity.steps.firstIndex(where: { $0.stepId == step.stepId }) {
            activity.steps[idx] = step
        } else {
            activity.steps.append(step)
            if activity.steps.count > 40 {
                activity.steps.removeFirst(activity.steps.count - 40)
            }
        }
        if step.kind == .extract, step.status == .succeeded, let summary = step.summary, !summary.isEmpty {
            if !activity.webExtracts.contains(where: { $0.id == step.stepId }) {
                activity.webExtracts.append(
                    BotBrowserWebExtract(
                        id: step.stepId,
                        origin: step.origin,
                        url: step.url,
                        text: summary,
                        at: step.at
                    )
                )
            }
        }
        if step.kind == .close, step.status == .succeeded {
            activity.wallAlert = nil
        }
    }

    private static func applyBrowserScreenshot(_ shot: BotBrowserScreenshot, to activity: inout BotBrowserActivityState) {
        activity.latestScreenshot = shot
    }

    private static func applyBrowserWall(_ wall: BotBrowserWallAlert, to activity: inout BotBrowserActivityState) {
        activity.wallAlert = wall
    }
}
