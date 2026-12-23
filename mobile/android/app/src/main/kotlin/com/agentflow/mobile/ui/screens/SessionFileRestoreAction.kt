package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.agentflow.mobile.core.designsystem.components.AgentFlowModalBottomSheet
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.domain.repository.RestoreBlock
import com.agentflow.mobile.domain.repository.RestorePoint
import com.agentflow.mobile.domain.repository.RestoreResult
import com.agentflow.mobile.ui.UiFormat
import com.agentflow.mobile.viewmodel.FileRestoreState
import com.agentflow.mobile.viewmodel.SessionFileRestore
import java.time.Instant
import java.time.ZoneId
import java.time.temporal.ChronoUnit

private const val ENTRY_LABEL = "앞 시점으로 파일 되돌리기"
private const val SHORT_TITLE_LENGTH = 40
private const val LABEL_MAX_LINES = 3

private data class BlockWords(val title: String, val body: String, val badge: String, val tone: StatusTone)

private fun RestoreBlock.words() = when (this) {
    RestoreBlock.NOT_AVAILABLE -> BlockWords(
        "이 대화에서는 되돌릴 수 없어요",
        "Git으로 관리하는 폴더에서 한 대화만 파일을 되돌릴 수 있어요.",
        "없음",
        StatusTone.IDLE,
    )
    RestoreBlock.BUSY -> BlockWords(
        "지금은 되돌릴 수 없어요",
        "답변이 진행 중이에요. 끝나거나 멈춘 뒤에 되돌릴 수 있어요.",
        "진행 중",
        StatusTone.RUNNING,
    )
    RestoreBlock.NO_ANSWER_YET -> BlockWords(
        "아직 되돌릴 답변이 없어요",
        "답변이 끝나면 그 앞 시점으로 되돌릴 수 있어요.",
        "없음",
        StatusTone.IDLE,
    )
    RestoreBlock.ARCHIVED -> BlockWords(
        "지금은 되돌릴 수 없어요",
        "보관한 대화예요. 보관을 푼 뒤에 되돌릴 수 있어요.",
        "보관함",
        StatusTone.IDLE,
    )
    RestoreBlock.FOLDER_REMOVED -> BlockWords(
        "이 대화에서는 되돌릴 수 없어요",
        "이 대화의 작업 폴더가 지워졌어요.",
        "없음",
        StatusTone.IDLE,
    )
}

private val RestorePoint.shownTitle: String
    get() = title.ifBlank { "글 없이 보낸 말" }

private val RestorePoint.shortTitle: String
    get() = shownTitle.let {
        if (it.length <= SHORT_TITLE_LENGTH) it else it.take(SHORT_TITLE_LENGTH).trimEnd { last -> last.isWhitespace() || last.isHighSurrogate() } + "…"
    }

internal fun restorePointTime(atEpochMs: Long?, nowMs: Long, zone: ZoneId = ZoneId.systemDefault()): String {
    if (atEpochMs == null) return "시각 모름"
    val day = Instant.ofEpochMilli(atEpochMs).atZone(zone).toLocalDate()
    val name = when (ChronoUnit.DAYS.between(day, Instant.ofEpochMilli(nowMs).atZone(zone).toLocalDate())) {
        0L -> "오늘"
        1L -> "어제"
        else -> "${day.monthValue}월 ${day.dayOfMonth}일"
    }
    return "$name ${UiFormat.clock(atEpochMs, zone)}"
}

internal fun restoredWords(point: RestorePoint, done: RestoreResult.Done): String {
    val counts = when {
        done.restored == 0 && done.deleted == 0 -> "그때와 같아서 바뀐 파일은 없어요."
        done.deleted == 0 -> "파일 ${done.restored}개를 되돌렸어요."
        done.restored == 0 -> "새로 만든 파일 ${done.deleted}개를 지웠어요."
        else -> "파일 ${done.restored}개를 되돌리고, 새로 만든 파일 ${done.deleted}개를 지웠어요."
    }
    return "‘${point.shortTitle}’ 앞으로 되돌렸어요. $counts 대화 내용은 그대로 남아 있어요."
}

@Composable
internal fun SessionFileRestoreAction(
    work: SessionFileRestore,
    nowMs: Long,
    onRestored: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    key(work) { FileRestoreEntry(work, nowMs, onRestored, modifier) }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun FileRestoreEntry(work: SessionFileRestore, nowMs: Long, onRestored: (String) -> Unit, modifier: Modifier) {
    val state by work.state.collectAsStateWithLifecycle()
    LaunchedEffect(state.outcome) {
        val outcome = state.outcome
        if (outcome?.result is RestoreResult.Done) {
            work.acknowledge()
            onRestored(restoredWords(outcome.point, outcome.result))
        }
    }
    Column(modifier, verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u)) {
        SecondaryActionButton(
            label = if (state.running) "파일을 되돌리는 중이에요" else ENTRY_LABEL,
            onClick = work::open,
            enabled = !state.running,
            labelMaxLines = LABEL_MAX_LINES,
            modifier = Modifier.testTag("file-restore-open"),
        )
        val noticeModifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite }.testTag("file-restore-notice")
        when (val result = state.outcome?.result) {
            is RestoreResult.Refused -> NoticeBox("되돌리지 못했어요", result.reason, noticeModifier, NoticeTone.DANGER)
            RestoreResult.Unknown -> NoticeBox(
                "되돌아갔는지 알 수 없어요",
                "컴퓨터의 응답을 받지 못했어요. 다시 보내지는 않았으니 컴퓨터에서 파일을 먼저 확인해 주세요.",
                noticeModifier,
                NoticeTone.WARN,
            )
            is RestoreResult.Done, null -> Unit
        }
    }
    if (state.open) {
        AgentFlowModalBottomSheet(onDismissRequest = work::close) {
            FileRestoreSheet(state, work.viewOnly, nowMs, onRetry = work::open, onChoose = work::choose, onAsk = work::ask)
        }
    }
    state.confirming?.let { point -> ConfirmRestore(point, onConfirm = work::confirm, onCancel = work::cancel) }
}

@Composable
private fun ConfirmRestore(point: RestorePoint, onConfirm: () -> Unit, onCancel: () -> Unit) {
    AlertDialog(
        onDismissRequest = onCancel,
        title = { Text("파일을 되돌릴까요?") },
        text = {
            Text(
                "‘${point.shortTitle}’ 앞의 상태로 돌아가요. 그 뒤에 직접 고친 파일도 함께 되돌아가요. 새로 만든 파일은 지워져요.",
                Modifier.verticalScroll(rememberScrollState()),
            )
        },
        confirmButton = {
            TextButton(onClick = onConfirm, modifier = Modifier.testTag("file-restore-confirm")) {
                Text("되돌리기", color = AgentFlowTokens.colors.failed)
            }
        },
        dismissButton = { TextButton(onClick = onCancel) { Text("취소") } },
    )
}

@Composable
internal fun FileRestoreSheet(
    state: FileRestoreState,
    viewOnly: Boolean,
    nowMs: Long,
    onRetry: () -> Unit,
    onChoose: (RestorePoint) -> Unit,
    onAsk: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val timeline = (state.timeline as? Loadable.Loaded)?.value
    val points = timeline?.takeIf { it.block == null }?.points.orEmpty()
    Column(
        Modifier.fillMaxWidth().padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s3u).testTag("file-restore-sheet"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
    ) {
        LazyColumn(
            Modifier.weight(1f, fill = false).testTag("file-restore-points"),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
            item(key = "title") {
                Text(
                    ENTRY_LABEL,
                    style = MaterialTheme.typography.titleLarge,
                    color = tokens.fg,
                    modifier = Modifier.semantics { heading() },
                )
            }
            when (val loaded = state.timeline) {
                Loadable.Idle, Loadable.Loading -> item(key = "loading") {
                    Text("시점을 불러오는 중이에요.", style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
                }
                is Loadable.Failed -> item(key = "failed") {
                    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                        NoticeBox("시점을 불러오지 못했어요", loaded.message, tone = NoticeTone.DANGER)
                        SecondaryActionButton("다시 불러오기", onRetry)
                    }
                }
                is Loadable.Loaded -> item(key = "summary") {
                    val block = loaded.value.block
                    if (block == null) RestoreQuestion() else RestoreBlockCard(block)
                }
            }
            items(points, key = { "point-${it.turnId}" }) { point ->
                RestorePointRow(point, point == state.chosen, nowMs) { onChoose(point) }
            }
        }
        if (points.isNotEmpty()) {
            if (viewOnly) {
                Text(
                    "보기만 할 수 있는 연결이라 되돌릴 수 없어요. 컴퓨터에서 이 휴대폰의 권한을 확인해 주세요.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg2,
                )
            }
            PrimaryActionButton(
                "이 답변 앞으로 되돌리기",
                onAsk,
                Modifier.fillMaxWidth().testTag("file-restore-ask"),
                enabled = state.chosen != null && !viewOnly,
                labelMaxLines = LABEL_MAX_LINES,
            )
        }
    }
}

@Composable
private fun RestoreQuestion() {
    val tokens = AgentFlowTokens.colors
    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u)) {
        Text("어느 답변 앞으로 되돌릴까요?", style = MaterialTheme.typography.titleMedium, color = tokens.fg)
        Text("파일만 되돌려요. 대화 내용은 그대로 남아요.", style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
    }
}

@Composable
private fun RestoreBlockCard(block: RestoreBlock) {
    val tokens = AgentFlowTokens.colors
    val words = block.words()
    DsCard(Modifier.testTag("file-restore-block")) {
        Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u)) {
            StatusPill(words.badge, words.tone)
            Text(words.title, style = MaterialTheme.typography.titleMedium, color = tokens.fg)
            Text(words.body, style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
        }
    }
}

@Composable
private fun RestorePointRow(point: RestorePoint, selected: Boolean, nowMs: Long, onClick: () -> Unit) {
    val tokens = AgentFlowTokens.colors
    Row(
        Modifier.fillMaxWidth()
            .selectable(selected, role = Role.RadioButton, onClick = onClick)
            .heightIn(min = AgentFlowComponentSize.controlMd)
            .padding(vertical = AgentFlowSpacing.s1_5u)
            .testTag("file-restore-point-${point.turnId}"),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        RadioButton(selected = selected, onClick = null)
        Column(Modifier.weight(1f)) {
            Text(
                point.shownTitle,
                style = MaterialTheme.typography.bodyMedium,
                color = tokens.fg,
                maxLines = 3,
                overflow = TextOverflow.Ellipsis,
            )
            Text(restorePointTime(point.atEpochMs, nowMs), style = MaterialTheme.typography.bodySmall, color = tokens.fg3)
        }
    }
}
