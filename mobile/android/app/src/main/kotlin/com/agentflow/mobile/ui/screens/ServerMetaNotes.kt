package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import com.agentflow.mobile.core.designsystem.components.nara.NaraNote
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.DiffRiskBriefing
import com.agentflow.mobile.core.model.ProviderEntry
import com.agentflow.mobile.core.model.SessionLimitParser
import com.agentflow.mobile.core.model.SessionLimitState
import com.agentflow.mobile.core.model.TurnTiming
import com.agentflow.mobile.core.model.TurnTimingHarness
import com.agentflow.mobile.core.model.WorktreeConflictNotice
import com.agentflow.mobile.ui.UiFormat
import com.agentflow.mobile.ui.components.hidesScrollToEnd
import kotlinx.coroutines.delay

private const val SHOWN_PATHS = 3
private const val SHOWN_CONFLICTS = 3
private const val CLOCK_TICK_MS = 30_000L

internal fun liveStreamNoteKo(provider: ProviderEntry?): String? {
    val todoMissing = provider?.liveTodoStream == false
    val subagentsMissing = provider?.liveSubagentStream == false
    val subject = when {
        todoMissing && subagentsMissing -> "할 일 목록과 하위 작업을"
        todoMissing -> "할 일 목록을"
        subagentsMissing -> "하위 작업을"
        else -> return null
    }
    return "이 AI는 $subject 실시간으로 알려 주지 않아요."
}

internal fun liveTodoNoteKo(provider: ProviderEntry?): String? =
    liveStreamNoteKo(provider?.copy(liveSubagentStream = null))

@Composable
internal fun SessionMetaHeader(autonomyLine: String?, streamNote: String?) {
    if (autonomyLine == null && streamNote == null) return
    Column(
        modifier = Modifier.hidesScrollToEnd(true),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
    ) {
        autonomyLine?.let { MetaLine(it, "session-autonomy") }
        streamNote?.let { MetaLine(it, "session-stream-unsupported") }
    }
}

@Composable
private fun MetaLine(text: String, tag: String) {
    Text(
        text = text,
        style = MaterialTheme.typography.labelMedium,
        color = AgentFlowTokens.colors.fg3,
        modifier = Modifier.fillMaxWidth().testTag(tag),
    )
}

@Composable
internal fun SessionLiveNotes(
    limit: SessionLimitState?,
    limitCheckedAtEpochMs: Long?,
    turnTiming: TurnTiming?,
    conflicts: List<WorktreeConflictNotice>,
    clock: () -> Long = System::currentTimeMillis,
) {
    val ticking = turnTiming != null || limit != null
    val now by produceState(clock(), ticking) {
        value = clock()
        while (ticking) {
            delay(CLOCK_TICK_MS)
            value = clock()
        }
    }
    Column(
        modifier = Modifier.hidesScrollToEnd(true),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        TurnTimingHarness.labelKo(turnTiming, now)?.let { MetaLine(it, "session-turn-timing") }
        limit?.let {
            NaraNote(
                title = if (it.scheduled) "한도 대기 중" else "한도에 닿아 멈췄어요",
                reason = limitReasonKo(it, now, limitCheckedAtEpochMs),
                modifier = Modifier.testTag("session-limit-note"),
            )
        }
        if (conflicts.isNotEmpty()) {
            NaraNote(
                title = "다른 대화와 파일이 겹쳐요",
                reason = conflictReasonKo(conflicts),
                modifier = Modifier.testTag("session-conflict-note"),
            )
        }
    }
}

internal fun limitReasonKo(limit: SessionLimitState, nowMs: Long, checkedAtMs: Long?): String = buildList {
    val resetsAt = limit.resetsAtEpochMs
    when {
        resetsAt != null && resetsAt > nowMs -> add("초기화까지 ${remainingSpanKo(resetsAt - nowMs)} 남음")
        resetsAt != null -> add("초기화 시각 지남")
        !limit.scheduled -> add("초기화 시각 미확인")
    }
    if (limit.scheduled) {
        limit.resumeAtEpochMs?.let { add("${UiFormat.lastSeenLabel(nowMs, it)}에 저절로 이어서 해요.") }
    } else {
        limit.reason?.let { add("${SessionLimitParser.notScheduledReasonKo(it)} 직접 다시 보내 주세요.") }
    }
    checkedAtMs?.let { add("${UiFormat.lastSeenLabel(nowMs, it)}에 확인한 값") }
}.joinToString("\n")

internal fun remainingSpanKo(ms: Long): String {
    val totalMinutes = (ms / 60_000L).coerceAtLeast(1L)
    val days = totalMinutes / (24 * 60)
    val hours = totalMinutes % (24 * 60) / 60
    val minutes = totalMinutes % 60
    return when {
        days > 0 -> if (hours > 0) "${days}일 ${hours}시간" else "${days}일"
        hours > 0 -> "${hours}시간 ${minutes}분"
        else -> "${minutes}분"
    }
}

internal fun conflictReasonKo(conflicts: List<WorktreeConflictNotice>): String = buildList {
    conflicts.take(SHOWN_CONFLICTS).forEach { conflict ->
        val scope = if (conflict.sameWorktree) "같은 작업 폴더" else "파일 ${conflict.totalPaths}개"
        add("‘${conflict.otherTitle}’ · $scope")
        addAll(conflict.paths.take(SHOWN_PATHS))
        val hidden = conflict.totalPaths - minOf(conflict.paths.size, SHOWN_PATHS)
        if (hidden > 0 && conflict.paths.isNotEmpty()) add("외 ${hidden}개")
    }
    val hiddenConflicts = conflicts.size - SHOWN_CONFLICTS
    if (hiddenConflicts > 0) add("다른 대화 ${hiddenConflicts}개 더 있어요.")
}.joinToString("\n")

@Composable
internal fun DiffRiskNote(briefing: DiffRiskBriefing) {
    NaraNote(
        title = "머지 전에 볼 것 · ${briefing.riskLabelKo}",
        reason = riskReasonKo(briefing),
        modifier = Modifier.testTag("diff-risk-briefing"),
    )
}

internal fun riskReasonKo(briefing: DiffRiskBriefing): String = buildList {
    if (briefing.hardestToUndoTotal > 0) {
        add("되돌리기 어려운 파일 ${briefing.hardestToUndoTotal}개")
        addAll(briefing.hardestToUndoPaths.take(SHOWN_PATHS))
        val hidden = briefing.hardestToUndoTotal - minOf(briefing.hardestToUndoPaths.size, SHOWN_PATHS)
        if (hidden > 0) add("외 ${hidden}개")
    }
    val verified = "${briefing.verifiedCount}건${if (briefing.verifiedTruncated) " 이상" else ""}"
    val unverified = "${briefing.unverifiedCount}건${if (briefing.unverifiedTruncated) " 이상" else ""}"
    if (briefing.failedCount > 0) add("실패한 검사 ${briefing.failedCount}건")
    add("통과한 검사 $verified · 확인 안 된 검사 $unverified")
    if (briefing.diffIncomplete) add("일부 변경은 다 확인하지 못했어요.")
}.joinToString("\n")
