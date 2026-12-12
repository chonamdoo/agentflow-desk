package com.agentflow.mobile.domain.repository

import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.RoomReplyTarget
import com.agentflow.mobile.core.model.RoomSendMode
import com.agentflow.mobile.core.model.RoomSummary

data class RoomDeliveryContext(val roomId: String, val scope: String, val slot: String)

data class PendingRoomDelivery(val id: String, val damaged: Boolean = false)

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

class RoomDeliveryDeferred(val pending: PendingRoomDelivery, cause: Throwable) :
    Exception("전송 결과를 확인하지 못했습니다. 대화 내역을 확인한 뒤 같은 요청을 다시 보낼 수 있습니다.", cause)
