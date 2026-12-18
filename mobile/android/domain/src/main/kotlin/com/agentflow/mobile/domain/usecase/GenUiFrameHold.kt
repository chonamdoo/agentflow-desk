package com.agentflow.mobile.domain.usecase

import com.agentflow.mobile.core.agui.AgUiActivity
import com.agentflow.mobile.core.agui.AgUiEvent
import com.agentflow.mobile.core.agui.AgUiStreamSignal
import com.agentflow.mobile.core.model.A2UiRawJson
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.domain.repository.GenUiRepository

fun GenUiRepository.holdUnverifiedCards(
    thread: GenUiThread,
    signal: AgUiStreamSignal,
    before: Map<String, AgUiActivity>,
    after: Map<String, AgUiActivity>,
) {
    if (signal == AgUiStreamSignal.GenUiAmbiguous) return holdThread(thread)
    val event = (signal as? AgUiStreamSignal.EventReceived)?.event
    val messageId = when (event) {
        is AgUiEvent.GenUiRejected -> event.messageId
        is AgUiEvent.ActivitySnapshot -> event.messageId
        is AgUiEvent.ActivityDelta -> event.messageId
        else -> return
    }
    val activity = after[messageId]?.takeIf { A2UiRawJson.isGenUiActivity(it.activityType) }
    if (event is AgUiEvent.GenUiRejected) {
        val blockId = GenUiActivityMapper.boundBlockId(messageId, activity)
            ?.takeIf { event.owner is A2UiRawJson.GenUiOwner.Valid }
        return if (blockId == null) holdThread(thread) else holdBlock(thread, blockId)
    }
    if (activity == null || activity === before[messageId]) return
    val blockId = GenUiActivityMapper.boundBlockId(messageId, activity) ?: return
    val isOpen = GenUiActivityMapper.evaluate("", listOf(activity)).any { it is GenUiGateResult.Allowed && it.isOpen }
    if (isOpen || activity.rejection != null || currentHold(thread).covers(blockId)) holdBlock(thread, blockId)
}
