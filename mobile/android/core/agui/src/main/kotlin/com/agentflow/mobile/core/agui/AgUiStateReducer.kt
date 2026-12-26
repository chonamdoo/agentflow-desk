package com.agentflow.mobile.core.agui

import androidx.compose.runtime.Immutable
import com.agentflow.mobile.core.model.A2UiRawJson
import com.agentflow.mobile.core.model.A2UiSurfaceReader
import com.agentflow.mobile.core.model.A2UiValidationResult
import com.agentflow.mobile.core.model.BotBrowserActivityState
import com.agentflow.mobile.core.model.serverErrorMessageKo
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.ImmutableMap
import kotlinx.collections.immutable.ImmutableSet
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.persistentMapOf
import kotlinx.collections.immutable.persistentSetOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.collections.immutable.toImmutableMap
import kotlinx.collections.immutable.toImmutableSet
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive

enum class AgUiConnectionStatus {
    IDLE,
    CONNECTING,
    LIVE,
    RECONNECTING,
    FAILED,
}

@Immutable
data class AgUiTextMessage(
    val messageId: String,
    val role: AgUiRole,
    val content: String,
    val completed: Boolean,
    val updatedAt: Long,
)

@Immutable
data class AgUiToolCall(
    val toolCallId: String,
    val toolCallName: String,
    val parentMessageId: String? = null,
    val argsBuffer: String = "",
    val completed: Boolean = false,
    val resultContent: String? = null,
    val updatedAt: Long = 0L,
)

@Immutable
data class AgUiRejection(val lastValidBlockId: String?)

@Immutable
data class AgUiActivity(
    val messageId: String,
    val activityType: String,
    val content: JsonObject,
    val updatedAt: Long,
    val rejection: AgUiRejection? = null,
    val botId: String? = null,
    val rejectedSurface: A2UiValidationResult.Rejected? = null,
)

@Immutable
data class AgUiCustomRecord(
    val name: String,
    val value: JsonElement,
    val timestamp: Long,
)

@Immutable
data class AgUiStreamState(
    val connectionStatus: AgUiConnectionStatus = AgUiConnectionStatus.IDLE,
    val threadId: String? = null,
    val activeRunId: String? = null,
    val isRunning: Boolean = false,
    val lastOutcome: AgUiRunOutcome? = null,
    val activeInterrupt: AgUiInterrupt? = null,
    val lastError: String? = null,
    val activeSteps: ImmutableList<String> = persistentListOf(),
    val completedSteps: ImmutableList<String> = persistentListOf(),
    val messages: ImmutableList<AgUiTextMessage> = persistentListOf(),
    val toolCalls: ImmutableList<AgUiToolCall> = persistentListOf(),
    val sharedState: JsonObject = JsonObject(emptyMap()),
    val activities: ImmutableMap<String, AgUiActivity> = persistentMapOf(),
    val customEvents: ImmutableList<AgUiCustomRecord> = persistentListOf(),
    val browserActivity: BotBrowserActivityState = BotBrowserActivityState(),
    val lastEventTimestamp: Long = 0L,
    val liveProgressLabel: String? = null,
    val liveProgressPhase: String? = null,
    val terminalRunIds: ImmutableSet<String> = persistentSetOf(),
    val terminalMessageIds: ImmutableSet<String> = persistentSetOf(),
)

object AgUiStateReducer {
    private const val MAX_TERMINAL_IDS: Int = 256

    fun reduce(state: AgUiStreamState, event: AgUiEvent): AgUiStreamState {
        return when (event) {
            is AgUiEvent.RunStarted -> {
                if (event.runId.trim() in state.terminalRunIds) {
                    return state
                }
                state.copy(
                    threadId = event.threadId,
                    activeRunId = event.runId,
                    isRunning = true,
                    lastOutcome = null,
                    activeInterrupt = null,
                    lastError = null,
                    liveProgressLabel = null,
                    liveProgressPhase = null,
                    lastEventTimestamp = event.timestamp,
                )
            }

            is AgUiEvent.RunFinished -> {
                val cleanRunId = event.runId.trim()
                if (cleanRunId in state.terminalRunIds) {
                    return state
                }
                val isInterrupt = event.outcome == AgUiRunOutcome.INTERRUPT
                state.copy(
                    threadId = event.threadId,
                    activeRunId = event.runId,
                    isRunning = false,
                    lastOutcome = event.outcome,
                    activeInterrupt = if (isInterrupt) event.interrupt else null,
                    activeSteps = if (isInterrupt) state.activeSteps else persistentListOf(),
                    liveProgressLabel = null,
                    liveProgressPhase = null,
                    terminalRunIds = if (isInterrupt) state.terminalRunIds else appendBoundedId(state.terminalRunIds, cleanRunId),
                    lastEventTimestamp = event.timestamp,
                )
            }

            is AgUiEvent.RunError -> {
                val cleanRunId = event.runId.trim()
                if (cleanRunId in state.terminalRunIds) {
                    return state
                }
                state.copy(
                    threadId = event.threadId,
                    activeRunId = event.runId,
                    isRunning = false,
                    lastError = serverErrorMessageKo(event.code, event.message) ?: "명령 또는 도구 실행을 완료하지 못했습니다.",
                    activeSteps = if (state.activeInterrupt == null) persistentListOf() else state.activeSteps,
                    liveProgressLabel = null,
                    liveProgressPhase = null,
                    terminalRunIds = appendBoundedId(state.terminalRunIds, cleanRunId),
                    lastEventTimestamp = event.timestamp,
                )
            }

            is AgUiEvent.StepStarted -> {
                if (event.runId.trim() in state.terminalRunIds) {
                    return state
                }
                val updatedActive = if (event.stepName in state.activeSteps) {
                    state.activeSteps
                } else {
                    (state.activeSteps + event.stepName).toImmutableList()
                }
                state.copy(
                    threadId = event.threadId,
                    activeRunId = event.runId,
                    activeSteps = updatedActive,
                    lastEventTimestamp = event.timestamp,
                )
            }

            is AgUiEvent.StepFinished -> {
                if (event.runId.trim() in state.terminalRunIds) {
                    return state
                }
                state.copy(
                    threadId = event.threadId,
                    activeRunId = event.runId,
                    activeSteps = state.activeSteps.filterNot { it == event.stepName }.toImmutableList(),
                    completedSteps = (state.completedSteps + event.stepName).toImmutableList(),
                    lastEventTimestamp = event.timestamp,
                )
            }

            is AgUiEvent.TextMessageStart -> {
                val cleanMsgId = event.messageId.trim()
                if (cleanMsgId in state.terminalMessageIds) {
                    return state
                }
                val existing = state.messages.indexOfFirst { it.messageId.trim() == cleanMsgId }
                if (existing >= 0 && state.messages[existing].completed) {
                    return state
                }
                val message = AgUiTextMessage(
                    messageId = event.messageId,
                    role = event.role,
                    content = "",
                    completed = false,
                    updatedAt = event.timestamp,
                )
                val updated = if (existing >= 0) {
                    state.messages.toMutableList().apply { this[existing] = message }.toImmutableList()
                } else {
                    (state.messages + message).toImmutableList()
                }
                state.copy(messages = updated, lastEventTimestamp = event.timestamp)
            }

            is AgUiEvent.TextMessageContent -> {
                val cleanMsgId = event.messageId.trim()
                if (cleanMsgId in state.terminalMessageIds) {
                    return state
                }
                val existing = state.messages.indexOfFirst { it.messageId.trim() == cleanMsgId }
                if (existing >= 0 && state.messages[existing].completed) {
                    return state
                }
                val updated = if (existing >= 0) {
                    state.messages.toMutableList().apply {
                        val prev = this[existing]
                        this[existing] = prev.copy(
                            content = prev.content + event.delta,
                            updatedAt = event.timestamp,
                        )
                    }.toImmutableList()
                } else {
                    (state.messages + AgUiTextMessage(
                        messageId = event.messageId,
                        role = AgUiRole.ASSISTANT,
                        content = event.delta,
                        completed = false,
                        updatedAt = event.timestamp,
                    )).toImmutableList()
                }
                state.copy(messages = updated, lastEventTimestamp = event.timestamp)
            }

            is AgUiEvent.TextMessageEnd -> {
                val existing = state.messages.indexOfFirst { it.messageId == event.messageId }
                val updated = if (existing >= 0) {
                    state.messages.toMutableList().apply {
                        val prev = this[existing]
                        this[existing] = prev.copy(completed = true, updatedAt = event.timestamp)
                    }.toImmutableList()
                } else {
                    state.messages
                }
                state.copy(
                    messages = updated,
                    terminalMessageIds = appendBoundedId(state.terminalMessageIds, event.messageId),
                    lastEventTimestamp = event.timestamp,
                )
            }

            is AgUiEvent.ToolCallStart -> {
                val call = AgUiToolCall(
                    toolCallId = event.toolCallId,
                    toolCallName = event.toolCallName,
                    parentMessageId = event.parentMessageId,
                    updatedAt = event.timestamp,
                )
                val existing = state.toolCalls.indexOfFirst { it.toolCallId == event.toolCallId }
                val updated = if (existing >= 0) {
                    state.toolCalls.toMutableList().apply { this[existing] = call }.toImmutableList()
                } else {
                    (state.toolCalls + call).toImmutableList()
                }
                state.copy(toolCalls = updated, lastEventTimestamp = event.timestamp)
            }

            is AgUiEvent.ToolCallArgs -> {
                val existing = state.toolCalls.indexOfFirst { it.toolCallId == event.toolCallId }
                val updated = if (existing >= 0) {
                    state.toolCalls.toMutableList().apply {
                        val prev = this[existing]
                        this[existing] = prev.copy(
                            argsBuffer = prev.argsBuffer + event.delta,
                            updatedAt = event.timestamp,
                        )
                    }.toImmutableList()
                } else {
                    (state.toolCalls + AgUiToolCall(
                        toolCallId = event.toolCallId,
                        toolCallName = "unknown",
                        argsBuffer = event.delta,
                        updatedAt = event.timestamp,
                    )).toImmutableList()
                }
                state.copy(toolCalls = updated, lastEventTimestamp = event.timestamp)
            }

            is AgUiEvent.ToolCallEnd -> {
                val existing = state.toolCalls.indexOfFirst { it.toolCallId == event.toolCallId }
                val updated = if (existing >= 0) {
                    state.toolCalls.toMutableList().apply {
                        val prev = this[existing]
                        this[existing] = prev.copy(completed = true, updatedAt = event.timestamp)
                    }.toImmutableList()
                } else {
                    state.toolCalls
                }
                state.copy(toolCalls = updated, lastEventTimestamp = event.timestamp)
            }

            is AgUiEvent.ToolCallResult -> {
                val existing = state.toolCalls.indexOfFirst { it.toolCallId == event.toolCallId }
                val updated = if (existing >= 0) {
                    state.toolCalls.toMutableList().apply {
                        val prev = this[existing]
                        this[existing] = prev.copy(
                            completed = true,
                            resultContent = event.content,
                            updatedAt = event.timestamp,
                        )
                    }.toImmutableList()
                } else {
                    (state.toolCalls + AgUiToolCall(
                        toolCallId = event.toolCallId,
                        toolCallName = "tool",
                        completed = true,
                        resultContent = event.content,
                        updatedAt = event.timestamp,
                    )).toImmutableList()
                }
                state.copy(toolCalls = updated, lastEventTimestamp = event.timestamp)
            }

            is AgUiEvent.StateSnapshot -> state.copy(
                sharedState = event.snapshot,
                activities = persistentMapOf(),
                browserActivity = BotBrowserActivityState(),
                activeInterrupt = null,
                activeSteps = persistentListOf(),
                lastError = null,
                liveProgressLabel = null,
                liveProgressPhase = null,
                lastEventTimestamp = event.timestamp,
            )

            is AgUiEvent.StateDelta -> {
                val patched = runCatching {
                    JsonPatchApplier.apply(state.sharedState, event.delta)
                }.getOrElse { error ->
                    return state.copy(
                        lastError = error.message ?: "STATE_DELTA patch failed",
                        lastEventTimestamp = event.timestamp,
                    )
                }
                state.copy(
                    sharedState = patched,
                    lastEventTimestamp = event.timestamp,
                )
            }

            is AgUiEvent.ActivitySnapshot -> {
                val existing = state.activities[event.messageId]
                if (crossesGenUiBoundary(existing, event.activityType)) {
                    return state.copy(lastEventTimestamp = event.timestamp)
                }
                val nextContent = if (event.replace || existing == null) event.content else JsonObject(existing.content + event.content)
                if (A2UiRawJson.isGenUiActivity(event.activityType)) {
                    val hidesOwner = existing?.botId != null && event.botId == null && !A2UiRawJson.hasValidBotId(event.content)
                    if (hidesOwner) return state.copy(lastEventTimestamp = event.timestamp)
                    val claimedBotIds = setOfNotNull(event.botId, A2UiRawJson.botId(event.content))
                    return reduceGenUiActivity(state, event.messageId, event.activityType, claimedBotIds, event.timestamp, isFull = event.replace) { nextContent }
                }
                val updatedActivities = LinkedHashMap(state.activities)
                updatedActivities[event.messageId] = AgUiActivity(
                    messageId = event.messageId,
                    activityType = event.activityType,
                    content = nextContent,
                    updatedAt = event.timestamp,
                )
                val nextBrowser = reduceBrowserActivity(state.browserActivity, event.activityType, nextContent, event.timestamp)
                state.copy(
                    activities = updatedActivities.toImmutableMap(),
                    browserActivity = nextBrowser,
                    lastEventTimestamp = event.timestamp,
                )
            }

            is AgUiEvent.ActivityDelta -> {
                val existing = state.activities[event.messageId]
                if (crossesGenUiBoundary(existing, event.activityType)) {
                    return state.copy(lastEventTimestamp = event.timestamp)
                }
                val baseContent = existing?.content ?: JsonObject(emptyMap())
                if (A2UiRawJson.isGenUiActivity(event.activityType)) {
                    val claimedBotIds = setOfNotNull(event.botId)
                    return reduceGenUiActivity(state, event.messageId, event.activityType, claimedBotIds, event.timestamp, isFull = false) {
                        JsonPatchApplier.apply(baseContent, event.patch)
                    }
                }
                val patched = runCatching {
                    JsonPatchApplier.apply(baseContent, event.patch)
                }.getOrElse { error ->
                    return state.copy(
                        lastError = error.message ?: "ACTIVITY_DELTA patch failed",
                        lastEventTimestamp = event.timestamp,
                    )
                }
                val updatedActivities = LinkedHashMap(state.activities)
                updatedActivities[event.messageId] = AgUiActivity(
                    messageId = event.messageId,
                    activityType = event.activityType,
                    content = patched,
                    updatedAt = event.timestamp,
                )
                val nextBrowser = reduceBrowserActivity(state.browserActivity, event.activityType, patched, event.timestamp)
                state.copy(
                    activities = updatedActivities.toImmutableMap(),
                    browserActivity = nextBrowser,
                    lastEventTimestamp = event.timestamp,
                )
            }

            is AgUiEvent.GenUiRejected -> reduceGenUiRejected(state, event)

            is AgUiEvent.Custom -> {
                val customObj = event.value as? JsonObject
                val normalizedName = event.name.lowercase()
                if (customObj != null) {
                    when (normalizedName) {
                        AgUiEventParser.EVENT_AGENT_TURN_PROGRESS -> {
                            return reduceTurnProgress(
                                state = state,
                                event = AgUiEventParser.parseTurnProgress(customObj, timestamp = event.timestamp),
                            )
                        }
                        AgUiEventParser.EVENT_BOT_CHAT_PROGRESS -> {
                            return reduceBotChatProgress(
                                state = state,
                                event = AgUiEventParser.parseBotChatProgress(customObj, timestamp = event.timestamp),
                            )
                        }
                        AgUiEventParser.EVENT_ROOM_PROGRESS -> {
                            return reduceRoomProgress(
                                state = state,
                                event = AgUiEventParser.parseRoomProgress(customObj, timestamp = event.timestamp),
                            )
                        }
                    }
                }
                val nextBrowser = customObj?.let { obj ->
                    when (normalizedName) {
                        BotBrowserEventMapper.EVENT_STEP -> runCatching {
                            BotBrowserActivityReducer.reduceStep(
                                state.browserActivity,
                                BotBrowserEventMapper.parseStep(obj, event.timestamp),
                            )
                        }.getOrDefault(state.browserActivity)
                        BotBrowserEventMapper.EVENT_SCREENSHOT -> runCatching {
                            BotBrowserActivityReducer.reduceScreenshot(
                                state.browserActivity,
                                BotBrowserEventMapper.parseScreenshot(obj, event.timestamp),
                            )
                        }.getOrDefault(state.browserActivity)
                        BotBrowserEventMapper.EVENT_WALL -> runCatching {
                            BotBrowserActivityReducer.reduceWall(
                                state.browserActivity,
                                BotBrowserEventMapper.parseWall(obj, event.timestamp),
                            )
                        }.getOrDefault(state.browserActivity)
                        BotBrowserEventMapper.EVENT_WALL_RESOLVED -> runCatching {
                            if (obj.containsKey("botId")) {
                                val botId = (obj["botId"] as? JsonPrimitive)
                                    ?.takeIf { it.isString }
                                    ?.content
                                    ?.trim()
                                    ?.takeIf { it.isNotEmpty() }
                                    ?: return@runCatching state.browserActivity
                                BotBrowserActivityReducer.reduceWallResolved(
                                    state.browserActivity,
                                    BotBrowserEventMapper.parseWallResolved(obj, event.timestamp)
                                        .copy(botId = botId),
                                )
                            } else {
                                BotBrowserActivityReducer.reduceWallResolved(
                                    state.browserActivity,
                                    BotBrowserEventMapper.parseResolvedRunId(obj),
                                    event.timestamp,
                                )
                            }
                        }.getOrDefault(state.browserActivity)
                        else -> state.browserActivity
                    }
                } ?: state.browserActivity
                state.copy(
                    customEvents = (state.customEvents + AgUiCustomRecord(
                        name = event.name,
                        value = event.value,
                        timestamp = event.timestamp,
                    )).toImmutableList(),
                    browserActivity = nextBrowser,
                    lastEventTimestamp = event.timestamp,
                )
            }

            is AgUiEvent.BotBrowserStepEvent -> state.copy(
                browserActivity = BotBrowserActivityReducer.reduceStep(state.browserActivity, event),
                lastEventTimestamp = event.timestamp,
            )

            is AgUiEvent.BotBrowserScreenshotEvent -> state.copy(
                browserActivity = BotBrowserActivityReducer.reduceScreenshot(state.browserActivity, event),
                lastEventTimestamp = event.timestamp,
            )

            is AgUiEvent.BotBrowserWallEvent -> state.copy(
                browserActivity = BotBrowserActivityReducer.reduceWall(state.browserActivity, event),
                lastEventTimestamp = event.timestamp,
            )

            is AgUiEvent.BotBrowserWallResolvedEvent -> state.copy(
                browserActivity = BotBrowserActivityReducer.reduceWallResolved(state.browserActivity, event),
                lastEventTimestamp = event.timestamp,
            )

            is AgUiEvent.TurnProgress -> reduceTurnProgress(state, event)

            is AgUiEvent.BotChatProgress -> reduceBotChatProgress(state, event)

            is AgUiEvent.RoomProgress -> reduceRoomProgress(state, event)
        }
    }

    fun recordTerminalTurn(state: AgUiStreamState, turnId: String): AgUiStreamState {
        if (turnId.isBlank()) return state
        val isActiveMatch = state.activeRunId == turnId
        return state.copy(
            terminalRunIds = appendBoundedId(state.terminalRunIds, turnId),
            liveProgressLabel = if (isActiveMatch) null else state.liveProgressLabel,
            liveProgressPhase = if (isActiveMatch) null else state.liveProgressPhase,
        )
    }

    fun recordTerminalMessage(state: AgUiStreamState, messageId: String): AgUiStreamState {
        val cleanId = messageId.trim()
        if (cleanId.isEmpty()) return state
        val updatedMessages = if (state.messages.any { it.messageId == cleanId && !it.completed }) {
            state.messages.map { message ->
                if (message.messageId == cleanId) message.copy(completed = true) else message
            }.toImmutableList()
        } else {
            state.messages
        }
        return state.copy(
            messages = updatedMessages,
            terminalMessageIds = appendBoundedId(state.terminalMessageIds, cleanId),
            liveProgressLabel = if (!state.isRunning) null else state.liveProgressLabel,
            liveProgressPhase = if (!state.isRunning) null else state.liveProgressPhase,
        )
    }

    private fun reduceTurnProgress(
        state: AgUiStreamState,
        event: AgUiEvent.TurnProgress,
    ): AgUiStreamState {
        if (!state.isRunning) return state
        val turnId = event.turnId.trim()
        if (turnId.isNotEmpty() && turnId in state.terminalRunIds) return state
        val cleanLabel = event.label.trim().takeIf { it.isNotEmpty() }
        val cleanPhase = event.phase.trim().takeIf { it.isNotEmpty() }
        return state.copy(
            lastEventTimestamp = maxOf(state.lastEventTimestamp, event.timestamp),
            liveProgressLabel = cleanLabel ?: state.liveProgressLabel,
            liveProgressPhase = cleanPhase ?: state.liveProgressPhase,
        )
    }

    private fun reduceBotChatProgress(
        state: AgUiStreamState,
        event: AgUiEvent.BotChatProgress,
    ): AgUiStreamState {
        if (!state.isRunning) return state
        val messageId = event.messageId.trim()
        if (messageId.isNotEmpty() && messageId in state.terminalMessageIds) return state
        if (messageId.isNotEmpty() && state.messages.any { it.messageId == messageId && it.completed }) {
            return state
        }
        val cleanLabel = event.label.trim().takeIf { it.isNotEmpty() }
        val cleanPhase = event.phase.trim().takeIf { it.isNotEmpty() }
        return state.copy(
            lastEventTimestamp = maxOf(state.lastEventTimestamp, event.timestamp),
            liveProgressLabel = cleanLabel ?: state.liveProgressLabel,
            liveProgressPhase = cleanPhase ?: state.liveProgressPhase,
        )
    }

    private fun reduceRoomProgress(
        state: AgUiStreamState,
        event: AgUiEvent.RoomProgress,
    ): AgUiStreamState {
        if (!state.isRunning) return state
        val chainId = event.chainId?.trim().orEmpty()
        if (chainId.isNotEmpty() && chainId in state.terminalRunIds) return state
        val cleanLabel = event.label.trim().takeIf { it.isNotEmpty() }
        val cleanPhase = event.phase.trim().takeIf { it.isNotEmpty() }
        return state.copy(
            lastEventTimestamp = maxOf(state.lastEventTimestamp, event.timestamp),
            liveProgressLabel = cleanLabel ?: state.liveProgressLabel,
            liveProgressPhase = cleanPhase ?: state.liveProgressPhase,
        )
    }

    private fun appendBoundedId(existing: ImmutableSet<String>, id: String): ImmutableSet<String> {
        val clean = id.trim()
        if (clean.isEmpty() || clean in existing) return existing
        val list = existing.toMutableList()
        list.add(clean)
        while (list.size > MAX_TERMINAL_IDS) {
            list.removeAt(0)
        }
        return list.toImmutableSet()
    }

    private fun crossesGenUiBoundary(existing: AgUiActivity?, activityType: String): Boolean =
        existing != null &&
            A2UiRawJson.isGenUiActivity(existing.activityType) != A2UiRawJson.isGenUiActivity(activityType)

    private fun reduceGenUiRejected(state: AgUiStreamState, event: AgUiEvent.GenUiRejected): AgUiStreamState {
        val existing = state.activities[event.messageId]
        if (crossesGenUiBoundary(existing, event.activityType) || existing?.rejection != null) {
            return state.copy(lastEventTimestamp = event.timestamp)
        }
        val matchesOwner = when (val owner = event.owner) {
            A2UiRawJson.GenUiOwner.Conflict -> false
            A2UiRawJson.GenUiOwner.Unreadable -> existing?.botId == null
            A2UiRawJson.GenUiOwner.Missing -> true
            is A2UiRawJson.GenUiOwner.Valid -> existing?.botId == null || existing.botId == owner.botId
        }
        if (!matchesOwner || (existing == null && !event.isTrustedSnapshot)) {
            return state.copy(lastEventTimestamp = event.timestamp)
        }
        val closed = rejectedActivity(existing, event.messageId, event.activityType, event.owner.botIdOrNull(), event.timestamp, payload = null)
        return withGenUiActivity(state, closed)
    }

    private fun reduceGenUiActivity(
        state: AgUiStreamState,
        messageId: String,
        activityType: String,
        claimedBotIds: Set<String>,
        timestamp: Long,
        isFull: Boolean,
        nextContent: () -> JsonObject,
    ): AgUiStreamState {
        val existing = state.activities[messageId]
        val ignored = state.copy(lastEventTimestamp = timestamp)
        val isClosed = existing?.rejection != null
        val routedBotIds = claimedBotIds + setOfNotNull(existing?.botId)
        if (routedBotIds.size > 1 || (!isFull && (existing == null || isClosed))) return ignored
        val result = runCatching(nextContent)
        val next = result.getOrNull()
        val botIds = routedBotIds + setOfNotNull(next?.let(A2UiRawJson::botId))
        val boundId = existing?.let(::boundBlockId)
        val nextId = next?.takeIf(A2UiRawJson::acceptsBlock)?.let { A2UiRawJson.submissionId(messageId, it) }
        val isSameBlock = nextId != null && (boundId == null || boundId == nextId)
        val surface = if (next == null || nextId == null) null else A2UiSurfaceReader.check(next, nextId)
        val rejectedSurface = surface?.result as? A2UiValidationResult.Rejected
        val canReopen = !isClosed || existing?.botId == null || existing.botId in claimedBotIds
        if (next != null && isSameBlock && rejectedSurface == null && botIds.size <= 1 && canReopen) {
            return withGenUiActivity(state, AgUiActivity(messageId, activityType, next, timestamp, botId = botIds.singleOrNull()))
        }
        if (isClosed) return ignored
        val payload = next?.let { if (nextId == null) JsonObject(it - "blockId") else it }
        val closed = rejectedActivity(existing, messageId, activityType, routedBotIds.singleOrNull(), timestamp, payload)
            .copy(rejectedSurface = rejectedSurface)
        val error = result.exceptionOrNull() ?: return withGenUiActivity(state, closed)
        return withGenUiActivity(state, closed).copy(lastError = error.message ?: "ACTIVITY_DELTA patch failed")
    }

    private fun boundBlockId(activity: AgUiActivity): String? =
        if (activity.rejection != null) {
            activity.rejection.lastValidBlockId
        } else {
            A2UiRawJson.submissionId(activity.messageId, activity.content)
        }

    private fun rejectedActivity(
        existing: AgUiActivity?,
        messageId: String,
        activityType: String,
        botId: String?,
        timestamp: Long,
        payload: JsonObject?,
    ): AgUiActivity = AgUiActivity(
        messageId = messageId,
        activityType = activityType,
        content = A2UiRawJson.rejectedContent(existing?.content ?: payload),
        updatedAt = timestamp,
        rejection = AgUiRejection(existing?.let(::boundBlockId)),
        botId = if (existing == null) botId else existing.botId,
    )

    private fun withGenUiActivity(state: AgUiStreamState, activity: AgUiActivity): AgUiStreamState = state.copy(
        activities = (state.activities + (activity.messageId to activity)).toImmutableMap(),
        lastEventTimestamp = activity.updatedAt,
    )

    private fun reduceBrowserActivity(
        current: BotBrowserActivityState,
        activityType: String,
        content: JsonObject,
        timestamp: Long,
    ): BotBrowserActivityState = when (activityType.uppercase()) {
        BotBrowserEventMapper.ACTIVITY_STEP -> runCatching {
            BotBrowserActivityReducer.reduceStep(current, BotBrowserEventMapper.parseStep(content, timestamp))
        }.getOrDefault(current)
        BotBrowserEventMapper.ACTIVITY_SCREENSHOT -> runCatching {
            BotBrowserActivityReducer.reduceScreenshot(current, BotBrowserEventMapper.parseScreenshot(content, timestamp))
        }.getOrDefault(current)
        BotBrowserEventMapper.ACTIVITY_WALL -> runCatching {
            BotBrowserActivityReducer.reduceWall(current, BotBrowserEventMapper.parseWall(content, timestamp))
        }.getOrDefault(current)
        else -> current
    }
}
