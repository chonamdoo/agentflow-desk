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

    public init(id: String, activityType: String, content: [String: JsonValue], timestamp: Int64) {
        self.id = id
        self.activityType = activityType
        self.content = content
        self.timestamp = timestamp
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
        browserActivity: BotBrowserActivityState = BotBrowserActivityState()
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
        case .runStarted(_, let runId, _):
            next.activeRunId = runId
            next.isRunning = true
            next.lastRunError = nil
            next.activeInterrupt = nil

        case .runFinished(_, let runId, _, let outcome, let interrupt, _):
            next.activeRunId = runId
            next.isRunning = false
            if outcome == .interrupt {
                next.activeInterrupt = interrupt
            } else {
                next.activeInterrupt = nil
            }

        case .runError(_, let runId, _, let message, let code):
            next.activeRunId = runId
            next.isRunning = false
            next.lastRunError = code.map { "[\($0)] \(message)" } ?? message

        case .stepStarted(_, let runId, let stepName, _):
            next.activeRunId = runId
            if !next.activeSteps.contains(stepName) {
                next.activeSteps.append(stepName)
            }

        case .stepFinished(_, let runId, let stepName, _):
            next.activeRunId = runId
            next.activeSteps.removeAll { $0 == stepName }
            if !next.completedSteps.contains(stepName) {
                next.completedSteps.append(stepName)
            }

        case .textMessageStart(let messageId, let role, let timestamp):
            if let index = next.messages.firstIndex(where: { $0.id == messageId }) {
                // A replayed start (reconnect) restarts the message instead of appending to it twice.
                next.messages[index].text = ""
                next.messages[index].isFinished = false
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
            if let index = next.messages.firstIndex(where: { $0.id == messageId }) {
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
            if let index = next.activities.firstIndex(where: { $0.id == messageId }) {
                if replace {
                    next.activities[index].content = content
                } else {
                    for (key, value) in content {
                        next.activities[index].content[key] = value
                    }
                }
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
            if let index = next.activities.firstIndex(where: { $0.id == messageId }) {
                do {
                    next.activities[index].content = try JsonPatchReducer.apply(
                        patch,
                        to: next.activities[index].content
                    )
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

        case .custom(let name, let value, _):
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
            }

        case .botBrowserStep(let step, _):
            applyBrowserStep(step, to: &next.browserActivity)

        case .botBrowserScreenshot(let shot, _):
            applyBrowserScreenshot(shot, to: &next.browserActivity)

        case .botBrowserWall(let wall, _):
            applyBrowserWall(wall, to: &next.browserActivity)
        }
        return next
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
