package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.persistentListOf
import kotlinx.serialization.Serializable

@Serializable
enum class BotExecutionMode(
    val wire: String,
    val labelKo: String,
) {
    SINGLE_PASS("single_pass", "단일 실행"),
    REWRITE_AND_EXECUTE("rewrite_and_execute", "2단계 심화 자동 실행");

    val isTwoStageDeepExecution: Boolean
        get() = this == REWRITE_AND_EXECUTE

    companion object {
        fun fromWire(raw: String?): BotExecutionMode {
            val normalized = raw?.trim()?.lowercase().orEmpty()
            return entries.firstOrNull { it.wire == normalized } ?: SINGLE_PASS
        }
    }
}

@Immutable
@Serializable
data class RoomMemberDetail(
    val botId: String,
    val ordinal: Int = 0,
    val displayName: String? = null,
    val role: String? = null,
    val provider: String? = null,
    val model: String? = null,
    val state: String? = null,
    val avatarSeed: String? = null,
) {
    val providerModelBadge: String?
        get() = formatProviderModelBadge(provider, model)
}

@Immutable
@Serializable
data class RoomMessage(
    val messageId: String,
    val roomId: String,
    val senderRole: String = "assistant",
    val senderBotId: String? = null,
    val content: String = "",
    val hop: Int = 0,
    val turnSeq: Int = 0,
    val handoffTo: String? = null,
    val handoffSummary: String? = null,
    val inRoomHandoff: Boolean = false,
    val qaRequestId: String? = null,
    val provider: String? = null,
    val model: String? = null,
    val status: String = "done",
    val createdAtEpochMs: Long = 0L,
    val toolEvents: ImmutableList<BotToolActivity> = persistentListOf(),
) {
    val isUser: Boolean
        get() = senderRole.equals("user", ignoreCase = true) || senderRole.equals("owner", ignoreCase = true)

    val isSystem: Boolean
        get() = senderRole.equals("system", ignoreCase = true)

    val isAssistant: Boolean
        get() = !isUser && !isSystem

    val isFailed: Boolean
        get() = status.equals("failed", ignoreCase = true)

    val providerModelBadge: String?
        get() = formatProviderModelBadge(provider, model)
}

@Immutable
data class RoomProgressState(
    val roomId: String,
    val chainId: String? = null,
    val botId: String,
    val displayName: String,
    val provider: String? = null,
    val model: String? = null,
    val hop: Int = 0,
    val maxHops: Int = 0,
    val phase: String = "",
    val label: String = "",
    val heartbeat: Boolean = false,
    val hasOutput: Boolean = false,
    val updatedAtEpochMs: Long = 0L,
) {
    val providerModelBadge: String?
        get() = formatProviderModelBadge(provider, model)
}

@Immutable
data class RoomSendResult(
    val room: RoomSummary? = null,
    val message: RoomMessage? = null,
)

sealed interface DeskRealtimeEvent {
    val timestampEpochMs: Long

    @Immutable
    data class AgentTurnProgress(
        val sessionId: String,
        val turnId: String,
        val label: String,
        val phase: String,
        val heartbeat: Boolean,
        val hasOutput: Boolean,
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent

    @Immutable
    data class AgentTurnTerminal(
        val sessionId: String,
        val turnId: String,
        val status: String,
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent

    @Immutable
    data class BotChatProgress(
        val botId: String,
        val conversationId: String,
        val messageId: String,
        val phase: String,
        val label: String,
        val heartbeat: Boolean,
        val hasOutput: Boolean,
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent

    @Immutable
    data class BotChatMessageTerminal(
        val botId: String,
        val conversationId: String,
        val messageId: String,
        val phase: String,
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent

    @Immutable
    data class RoomMessageReceived(
        val roomId: String,
        val chainId: String? = null,
        val state: String? = null,
        val turnSeq: Int? = null,
        val message: RoomMessage,
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent

    @Immutable
    data class RoomUpdated(
        val roomId: String,
        val name: String? = null,
        val mode: String? = null,
        val state: String? = null,
        val turnOwner: String? = null,
        val turnSeq: Int? = null,
        val hopCount: Int? = null,
        val maxHops: Int? = null,
        val activeChainId: String? = null,
        val haltReason: String? = null,
        val members: List<String>? = null,
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent

    @Immutable
    data class RoomCompleted(
        val roomId: String,
        val chainId: String? = null,
        val state: String = "COMPLETED",
        val turnSeq: Int? = null,
        val hopCount: Int? = null,
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent

    @Immutable
    data class RoomHalted(
        val roomId: String,
        val chainId: String? = null,
        val state: String? = null,
        val reason: String? = null,
        override val timestampEpochMs: Long,
    ) : DeskRealtimeEvent

    @Immutable
    data class RoomProgressReceived(
        val progress: RoomProgressState,
        override val timestampEpochMs: Long = progress.updatedAtEpochMs,
    ) : DeskRealtimeEvent
}

fun formatProviderModelBadge(provider: String?, model: String?): String? {
    val cleanProvider = provider?.trim()?.takeIf { it.isNotEmpty() }
    val cleanModel = model?.trim()?.takeIf { it.isNotEmpty() }
    return when {
        cleanProvider != null && cleanModel != null -> "$cleanProvider · $cleanModel"
        cleanModel != null -> cleanModel
        cleanProvider != null -> cleanProvider
        else -> null
    }
}
