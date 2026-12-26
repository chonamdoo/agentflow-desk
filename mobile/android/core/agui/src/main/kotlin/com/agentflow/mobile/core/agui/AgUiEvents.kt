package com.agentflow.mobile.core.agui

import com.agentflow.mobile.core.model.A2UiRawJson
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.Stable
import com.agentflow.mobile.core.model.BotBrowserScreenshot
import com.agentflow.mobile.core.model.BotBrowserStep
import com.agentflow.mobile.core.model.BotBrowserWallAlert
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject

@Serializable
enum class AgUiRole {
    @SerialName("developer")
    DEVELOPER,
    @SerialName("system")
    SYSTEM,
    @SerialName("assistant")
    ASSISTANT,
    @SerialName("user")
    USER,
    @SerialName("tool")
    TOOL,
}

@Serializable
enum class AgUiRunOutcome {
    @SerialName("success")
    SUCCESS,
    @SerialName("interrupt")
    INTERRUPT,
}

@Immutable
@Serializable
data class AgUiInterrupt(
    val id: String,
    val reason: String,
    val payload: JsonObject? = null,
)

@Stable
@Serializable
sealed interface JsonPatchOp {
    val path: String

    @Immutable
    @Serializable
    @SerialName("add")
    data class Add(
        override val path: String,
        val value: JsonElement,
    ) : JsonPatchOp

    @Immutable
    @Serializable
    @SerialName("replace")
    data class Replace(
        override val path: String,
        val value: JsonElement,
    ) : JsonPatchOp

    @Immutable
    @Serializable
    @SerialName("remove")
    data class Remove(
        override val path: String,
    ) : JsonPatchOp
}

@Stable
sealed interface AgUiEvent {
    val timestamp: Long

    @Immutable
    data class RunStarted(
        val threadId: String,
        val runId: String,
        override val timestamp: Long,
    ) : AgUiEvent

    @Immutable
    data class RunFinished(
        val threadId: String,
        val runId: String,
        val outcome: AgUiRunOutcome,
        val interrupt: AgUiInterrupt? = null,
        val result: JsonElement? = null,
        override val timestamp: Long,
    ) : AgUiEvent

    @Immutable
    data class RunError(
        val threadId: String,
        val runId: String,
        val message: String,
        val code: String? = null,
        override val timestamp: Long,
    ) : AgUiEvent

    @Immutable
    data class StepStarted(
        val threadId: String,
        val runId: String,
        val stepName: String,
        override val timestamp: Long,
    ) : AgUiEvent

    @Immutable
    data class StepFinished(
        val threadId: String,
        val runId: String,
        val stepName: String,
        override val timestamp: Long,
    ) : AgUiEvent

    @Immutable
    data class TextMessageStart(
        val messageId: String,
        val role: AgUiRole = AgUiRole.ASSISTANT,
        override val timestamp: Long,
    ) : AgUiEvent

    @Immutable
    data class TextMessageContent(
        val messageId: String,
        val delta: String,
        override val timestamp: Long,
    ) : AgUiEvent

    @Immutable
    data class TextMessageEnd(
        val messageId: String,
        override val timestamp: Long,
    ) : AgUiEvent

    @Immutable
    data class ToolCallStart(
        val toolCallId: String,
        val toolCallName: String,
        val parentMessageId: String? = null,
        override val timestamp: Long,
    ) : AgUiEvent

    @Immutable
    data class ToolCallArgs(
        val toolCallId: String,
        val delta: String,
        override val timestamp: Long,
    ) : AgUiEvent

    @Immutable
    data class ToolCallEnd(
        val toolCallId: String,
        override val timestamp: Long,
    ) : AgUiEvent

    @Immutable
    data class ToolCallResult(
        val messageId: String,
        val toolCallId: String,
        val content: String,
        val role: AgUiRole? = AgUiRole.TOOL,
        override val timestamp: Long,
    ) : AgUiEvent

    @Immutable
    data class StateSnapshot(
        val snapshot: JsonObject,
        override val timestamp: Long,
    ) : AgUiEvent

    @Immutable
    data class StateDelta(
        val delta: List<JsonPatchOp>,
        override val timestamp: Long,
    ) : AgUiEvent

    @Immutable
    data class ActivitySnapshot(
        val messageId: String,
        val activityType: String,
        val content: JsonObject,
        val replace: Boolean = true,
        override val timestamp: Long,
        val botId: String? = null,
    ) : AgUiEvent

    @Immutable
    data class ActivityDelta(
        val messageId: String,
        val activityType: String,
        val patch: List<JsonPatchOp>,
        override val timestamp: Long,
        val botId: String? = null,
    ) : AgUiEvent

    @Immutable
    data class GenUiRejected(
        val messageId: String,
        val activityType: String,
        val owner: A2UiRawJson.GenUiOwner,
        val isTrustedSnapshot: Boolean,
        override val timestamp: Long,
    ) : AgUiEvent

    @Immutable
    data class Custom(
        val name: String,
        val value: JsonElement,
        override val timestamp: Long,
    ) : AgUiEvent {
        fun terminalChatMessage(): DeskRealtimeEvent.BotChatMessageTerminal? {
            if (name != "bot.chat.message") return null
            val payload = value as? JsonObject ?: return null
            return AgUiEventParser.parseChatTerminal(payload, timestamp)
        }
    }

    @Immutable
    data class BotBrowserStepEvent(
        val botId: String,
        val runId: String?,
        val step: BotBrowserStep,
        override val timestamp: Long,
    ) : AgUiEvent

    @Immutable
    data class BotBrowserScreenshotEvent(
        val botId: String,
        val runId: String?,
        val screenshot: BotBrowserScreenshot,
        override val timestamp: Long,
    ) : AgUiEvent

    @Immutable
    data class BotBrowserWallEvent(
        val wall: BotBrowserWallAlert,
        override val timestamp: Long,
    ) : AgUiEvent

    @Immutable
    data class BotBrowserWallResolvedEvent(
        val botId: String,
        val runId: String?,
        override val timestamp: Long,
    ) : AgUiEvent

    @Immutable
    data class TurnProgress(
        val sessionId: String,
        val turnId: String,
        val label: String,
        val phase: String = "",
        val heartbeat: Boolean = true,
        val hasOutput: Boolean = false,
        override val timestamp: Long,
    ) : AgUiEvent

    @Immutable
    data class BotChatProgress(
        val botId: String,
        val conversationId: String,
        val messageId: String,
        val phase: String = "",
        val label: String,
        val heartbeat: Boolean = true,
        val hasOutput: Boolean = false,
        override val timestamp: Long,
    ) : AgUiEvent

    @Immutable
    data class RoomProgress(
        val roomId: String,
        val chainId: String? = null,
        val botId: String,
        val displayName: String,
        val provider: String? = null,
        val model: String? = null,
        val hop: Int = 0,
        val maxHops: Int = 0,
        val phase: String = "",
        val label: String,
        val heartbeat: Boolean = true,
        val hasOutput: Boolean = false,
        override val timestamp: Long,
    ) : AgUiEvent
}
