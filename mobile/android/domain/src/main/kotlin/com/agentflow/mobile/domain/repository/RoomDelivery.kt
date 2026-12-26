package com.agentflow.mobile.domain.repository

import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.RoomReplyTarget
import com.agentflow.mobile.core.model.RoomSendMode
import com.agentflow.mobile.core.model.RoomSummary

data class RoomDeliveryContext(val roomId: String, val scope: String, val slot: String)

sealed interface HeldExecutionState {
    class Checking : HeldExecutionState
    class Resumable(val token: String) : HeldExecutionState
    data object Waiting : HeldExecutionState
    data object Unknown : HeldExecutionState
    data object Accepted : HeldExecutionState
}

data class PendingRoomDelivery(val id: String, val refusal: String? = null) {
    val canRetry: Boolean get() = refusal == null
    val notice: String get() = refusal ?: "전송 결과를 확인하지 못했습니다"
}

data class RoomThreadSnapshot(
    val room: RoomSummary,
    val context: RoomDeliveryContext?,
    val pending: PendingRoomDelivery?,
)

data class RoomSubmission(
    val content: String,
    val turnSeq: Int?,
    val attachments: List<ChatAttachmentDraft> = emptyList(),
    val sendMode: RoomSendMode? = null,
    val resume: Boolean = false,
    val deepDrill: Boolean? = null,
    val replyTarget: RoomReplyTarget? = null,
)

class RoomDeliveryDeferred(
    val pending: PendingRoomDelivery,
    cause: Throwable,
    val resumableToken: String? = null,
    message: String = pending.notice,
) : Exception(message, cause)
