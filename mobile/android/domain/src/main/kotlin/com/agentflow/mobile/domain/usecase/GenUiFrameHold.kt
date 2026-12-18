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
    val blockId = GenUiActivityMapper.boundBlockId(messageId, activity)
    if (activity.rejection != null) {
        val claimedId = (event as? AgUiEvent.ActivitySnapshot)?.let { A2UiRawJson.submissionId(messageId, it.content) }
        if (blockId == null || (claimedId != null && claimedId != blockId)) return holdThread(thread)
        return holdBlock(thread, blockId)
    }
    if (blockId == null) return
    val hold = currentHold(thread)
    val isRepeat = hold.needsRead && hold.covers(blockId) && activity.content == before[messageId]?.content
    val isReplayed = blockId in hold.recoveredBlockIds &&
        GenUiActivityMapper.evaluate("", listOf(activity)).any { it is GenUiGateResult.Allowed && it.isOpen }
    if (!isRepeat && (isReplayed || hold.covers(blockId))) holdBlock(thread, blockId)
}

fun GenUiHold.withoutDamagedReplacements(
    shown: List<GenUiGateResult>,
    incoming: List<GenUiGateResult>,
): List<GenUiGateResult> {
    val lockedIds = shown.filterIsInstance<GenUiGateResult.Allowed>().map { it.blockId }.filter { covers(it) }
    val damagedIds = incoming.filterIsInstance<GenUiGateResult.DegradedToProse>().map(GenUiActivityMapper::cardKey)
    val keptIds = lockedIds intersect damagedIds.toSet()
    return incoming.filter { card ->
        val isFinished = card is GenUiGateResult.Allowed && !card.isOpen
        isFinished || GenUiActivityMapper.cardKey(card) !in keptIds
    }
}
