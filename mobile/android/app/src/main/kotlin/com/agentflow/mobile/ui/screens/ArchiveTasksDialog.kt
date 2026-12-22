package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.semantics
import com.agentflow.mobile.core.designsystem.components.DangerActionButton
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.WorkTask
import com.agentflow.mobile.domain.repository.OpenTasksChoice

internal sealed interface ArchiveStep {
    @Immutable
    data class Ask(val session: String, val tasks: List<WorkTask>, val stopFailed: Boolean) : ArchiveStep {
        val title: String
            get() = if (stopFailed) "작업 ${tasks.size}개를 멈추지 못했어요" else "끝나지 않은 작업이 ${tasks.size}개 있어요"

        val body: String
            get() = when {
                !stopFailed -> "작업을 어떻게 할지 골라 주세요."
                tasks.all { it.startIsUnknown } -> "시작됐는지 확인하지 못한 작업이에요. 그래서 대화를 아직 보관하지 않았어요."
                else -> "멈췄는지 확인하지 못한 작업이에요. 그래서 대화를 아직 보관하지 않았어요."
            }

        fun finished(choice: OpenTasksChoice) = Done(
            when {
                choice == OpenTasksChoice.STOP -> "작업 ${tasks.size}개를 모두 멈췄어요. 바뀐 파일은 남아 있어요."
                stopFailed -> "확인하지 못한 작업 ${tasks.size}개는 그대로 뒀어요."
                else -> "작업 ${tasks.size}개는 계속하고 있어요. 확인할 일이 생기면 확인 화면에 나와요."
            },
        )
    }

    data class Done(val note: String) : ArchiveStep
}

@Composable
internal fun ArchiveTasksDialog(
    step: ArchiveStep,
    writable: Boolean,
    busy: Boolean,
    error: String?,
    onChoose: (ArchiveStep.Ask, OpenTasksChoice) -> Unit,
    onOpenArchive: () -> Unit,
    onClose: () -> Unit,
) {
    AlertDialog(
        modifier = Modifier.testTag("archive-tasks"),
        onDismissRequest = { if (!busy) onClose() },
        title = { Text(if (step is ArchiveStep.Ask) step.title else "대화를 보관했어요.") },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u)) {
                when (step) {
                    is ArchiveStep.Ask -> {
                        Text(step.body)
                        step.tasks.forEach { OpenTaskRow(it) }
                        error?.let { NoticeBox("보관하지 못했어요", it, tone = NoticeTone.WARN) }
                    }
                    is ArchiveStep.Done -> Text(step.note)
                }
            }
        },
        confirmButton = {
            Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                val wide = Modifier.fillMaxWidth()
                when (step) {
                    is ArchiveStep.Ask -> {
                        val enabled = writable && !busy
                        PrimaryActionButton(
                            label = if (!step.stopFailed) "작업은 계속하고 보관하기" else if (step.tasks.size == 1) "이 작업은 두고 보관하기" else "이 작업들은 두고 보관하기",
                            onClick = { onChoose(step, OpenTasksChoice.KEEP) },
                            modifier = wide.testTag("archive-tasks-keep"),
                            enabled = enabled,
                        )
                        if (!step.stopFailed) {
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
                        PrimaryActionButton("보관함 열기", onOpenArchive, wide.testTag("archive-tasks-open"))
                        SecondaryActionButton("닫기", onClose, wide)
                    }
                }
            }
        },
    )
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
