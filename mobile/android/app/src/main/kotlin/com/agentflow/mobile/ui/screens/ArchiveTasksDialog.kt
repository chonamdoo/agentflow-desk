package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.SheetValue
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.semantics
import com.agentflow.mobile.core.designsystem.components.AgentFlowModalBottomSheet
import com.agentflow.mobile.core.designsystem.components.DangerActionButton
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.WorkTask
import com.agentflow.mobile.core.model.WorkTaskBoard
import com.agentflow.mobile.domain.repository.OpenTasksChoice
import com.agentflow.mobile.domain.repository.ParityFailureException
import com.agentflow.mobile.ui.components.SheetHeaderBar

internal sealed interface ArchiveStep {
    @Immutable
    data class Ask(
        val session: String,
        val tasks: List<WorkTask>,
        val notStopped: Int? = null,
        val loadError: String? = null,
        val refused: Boolean = false,
    ) : ArchiveStep {
        val unread: Boolean get() = notStopped == null && tasks.isEmpty()

        fun read(found: Result<List<WorkTask>>): Ask {
            val failure = found.exceptionOrNull()
            return copy(
                tasks = found.getOrNull().orEmpty(),
                loadError = failure?.message,
                refused = (failure as? ParityFailureException)?.httpStatus == 403,
            )
        }

        val title: String
            get() = when {
                notStopped != null -> "작업 ${notStopped}개를 멈추지 못했어요"
                unread -> "작업 목록을 읽지 못했어요"
                else -> "끝나지 않은 작업이 ${tasks.size}개 있어요"
            }

        val body: String
            get() = when {
                unread -> "끝나지 않은 작업이 있는지 알 수 없어요. 작업을 어떻게 할지 골라 주세요."
                notStopped == null -> "작업을 어떻게 할지 골라 주세요."
                tasks.isNotEmpty() && tasks.all { it.startIsUnknown } -> "시작됐는지 확인하지 못한 작업이에요. 그래서 대화를 아직 보관하지 않았어요."
                else -> "멈췄는지 확인하지 못한 작업이에요. 그래서 대화를 아직 보관하지 않았어요."
            }

        fun finished(choice: OpenTasksChoice) = Done(
            when {
                choice == OpenTasksChoice.STOP && unread -> "끝나지 않은 작업이 있었다면 멈췄어요. 바뀐 파일은 남아 있어요."
                choice == OpenTasksChoice.STOP -> "작업 ${tasks.size}개를 모두 멈췄어요. 바뀐 파일은 남아 있어요."
                notStopped != null -> "확인하지 못한 작업 ${notStopped}개는 그대로 뒀어요."
                unread -> "끝나지 않은 작업이 있었다면 계속해요. 확인할 일이 생기면 확인 화면에 나와요."
                else -> "작업 ${tasks.size}개는 계속하고 있어요. 확인할 일이 생기면 확인 화면에 나와요."
            },
        )
    }

    data class Done(val note: String) : ArchiveStep
}

internal suspend fun openTasksOf(
    available: Boolean,
    sessions: List<ProjectSessionSummary>,
    sessionId: String,
    load: suspend (String) -> Result<WorkTaskBoard?>,
): Result<List<WorkTask>> {
    if (!available) return Result.success(emptyList())
    val parent = sessions.find { it.sessionId == sessionId }?.takeIf { it.role != "pm" }?.parentSessionId
    return load(parent ?: sessionId).map { board ->
        board?.tasks.orEmpty().filter { it.isUnfinished && (parent == null || it.sessionId == sessionId) }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun ArchiveTasksSheet(
    step: ArchiveStep,
    blockedReason: String?,
    busy: Boolean,
    rereading: Boolean,
    error: String?,
    onChoose: (ArchiveStep.Ask, OpenTasksChoice) -> Unit,
    onReload: (ArchiveStep.Ask) -> Unit,
    onOpenArchive: () -> Unit,
    onClose: () -> Unit,
) {
    val working by rememberUpdatedState(busy)
    val sheetState = rememberModalBottomSheetState(
        skipPartiallyExpanded = true,
        confirmValueChange = { it != SheetValue.Hidden || !working },
    )
    val close = { if (!busy) onClose() }
    AgentFlowModalBottomSheet(onDismissRequest = close, modifier = Modifier.testTag("archive-tasks"), sheetState = sheetState) {
        Column(
            Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s2u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
            SheetHeaderBar(title = if (step is ArchiveStep.Ask) step.title else "대화를 보관했어요.", onClose = close)
            val wide = Modifier.fillMaxWidth()
            when (step) {
                is ArchiveStep.Ask -> {
                    Text(step.body)
                    WorkTasksUnavailable(step.refused, step.loadError, { onReload(step) }, enabled = !busy && !rereading)
                    step.tasks.forEach { OpenTaskRow(it) }
                    error?.let { NoticeBox("보관하지 못했어요", it, tone = NoticeTone.WARN) }
                    blockedReason?.let { NoticeBox("지금은 보관할 수 없어요", it, tone = NoticeTone.WARN) }
                    val enabled = blockedReason == null && !busy
                    val asked = step.notStopped == null
                    PrimaryActionButton(
                        label = if (asked) "작업은 계속하고 보관하기" else if (step.notStopped == 1) "이 작업은 두고 보관하기" else "이 작업들은 두고 보관하기",
                        onClick = { onChoose(step, OpenTasksChoice.KEEP) },
                        modifier = wide.testTag("archive-tasks-keep"),
                        enabled = enabled,
                    )
                    if (asked) {
                        DangerActionButton(
                            label = "모두 멈추고 보관하기",
                            onClick = { onChoose(step, OpenTasksChoice.STOP) },
                            modifier = wide.testTag("archive-tasks-stop"),
                            enabled = enabled,
                        )
                    }
                    SecondaryActionButton(if (busy) "처리 중" else "취소", onClose, wide.testTag("archive-tasks-cancel"), enabled = !busy)
                }
                is ArchiveStep.Done -> {
                    Text(step.note)
                    PrimaryActionButton("보관함 열기", onOpenArchive, wide.testTag("archive-tasks-open"))
                    SecondaryActionButton("닫기", onClose, wide)
                }
            }
        }
    }
}

@Composable
private fun OpenTaskRow(task: WorkTask) {
    val tokens = AgentFlowTokens.colors
    val nowMs = remember(task) { System.currentTimeMillis() }
    val note = listOfNotNull(task.detail, task.elapsedLabel(nowMs)).joinToString(" · ")
    Row(
        Modifier.fillMaxWidth().semantics(mergeDescendants = true) {}.testTag("archive-task-${task.id}"),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(task.title, style = MaterialTheme.typography.titleSmall, color = tokens.fg)
            if (note.isNotEmpty()) Text(note, style = MaterialTheme.typography.bodySmall, color = tokens.fg2)
        }
        StatusPill(task.status.label, task.status.tone)
    }
}
