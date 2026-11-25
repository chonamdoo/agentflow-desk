package com.agentflow.mobile.core.agui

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

@Serializable
data class AgUiInterrupt(
    val id: String,
    val reason: String,
    val payload: JsonObject? = null,
)

@Serializable
sealed interface JsonPatchOp {
    val path: String

    @Serializable
    @SerialName("add")
    data class Add(
        override val path: String,
        val value: JsonElement,
    ) : JsonPatchOp

    @Serializable
    @SerialName("replace")
    data class Replace(
        override val path: String,
        val value: JsonElement,
    ) : JsonPatchOp

    @Serializable
    @SerialName("remove")
    data class Remove(
        override val path: String,
    ) : JsonPatchOp
}

sealed interface AgUiEvent {
    val timestamp: Long

    data class RunStarted(
        val threadId: String,
        val runId: String,
        override val timestamp: Long,
    ) : AgUiEvent

    data class RunFinished(
        val threadId: String,
        val runId: String,
        val outcome: AgUiRunOutcome,
        val interrupt: AgUiInterrupt? = null,
        val result: JsonElement? = null,
        override val timestamp: Long,
    ) : AgUiEvent

    data class RunError(
        val threadId: String,
        val runId: String,
        val message: String,
        val code: String? = null,
        override val timestamp: Long,
    ) : AgUiEvent

    data class StepStarted(
        val threadId: String,
        val runId: String,
        val stepName: String,
        override val timestamp: Long,
    ) : AgUiEvent

    data class StepFinished(
        val threadId: String,
        val runId: String,
        val stepName: String,
        override val timestamp: Long,
    ) : AgUiEvent

    data class TextMessageStart(
        val messageId: String,
        val role: AgUiRole = AgUiRole.ASSISTANT,
        override val timestamp: Long,
    ) : AgUiEvent

    data class TextMessageContent(
        val messageId: String,
        val delta: String,
        override val timestamp: Long,
    ) : AgUiEvent

    data class TextMessageEnd(
        val messageId: String,
        override val timestamp: Long,
    ) : AgUiEvent

    data class ToolCallStart(
        val toolCallId: String,
        val toolCallName: String,
        val parentMessageId: String? = null,
        override val timestamp: Long,
    ) : AgUiEvent

    data class ToolCallArgs(
        val toolCallId: String,
        val delta: String,
        override val timestamp: Long,
    ) : AgUiEvent

    data class ToolCallEnd(
        val toolCallId: String,
        override val timestamp: Long,
    ) : AgUiEvent

    data class ToolCallResult(
        val messageId: String,
        val toolCallId: String,
        val content: String,
        val role: AgUiRole? = AgUiRole.TOOL,
        override val timestamp: Long,
    ) : AgUiEvent

    data class StateSnapshot(
        val snapshot: JsonObject,
        override val timestamp: Long,
    ) : AgUiEvent

    data class StateDelta(
        val delta: List<JsonPatchOp>,
        override val timestamp: Long,
    ) : AgUiEvent

    data class ActivitySnapshot(
        val messageId: String,
        val activityType: String,
        val content: JsonObject,
        val replace: Boolean = true,
        override val timestamp: Long,
    ) : AgUiEvent

    data class ActivityDelta(
        val messageId: String,
        val activityType: String,
        val patch: List<JsonPatchOp>,
        override val timestamp: Long,
    ) : AgUiEvent

    data class Custom(
        val name: String,
        val value: JsonElement,
        override val timestamp: Long,
    ) : AgUiEvent
}
