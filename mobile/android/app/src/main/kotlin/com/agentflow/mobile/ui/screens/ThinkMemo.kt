package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.SettingsRow
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ThinkSessionRow
import com.agentflow.mobile.ui.UiFormat
import com.agentflow.mobile.viewmodel.NoteState
import com.agentflow.mobile.viewmodel.ProjectNoteEditor
import com.agentflow.mobile.viewmodel.ThinkMemoViewModel
import com.agentflow.mobile.viewmodel.ThinkSlot

@Composable
internal fun ThinkMemo(
    editor: ProjectNoteEditor,
    think: ThinkMemoViewModel,
    host: HostProfile,
    projectId: String,
    recent: List<ThinkSessionRow>,
    changed: () -> Unit,
    open: (String) -> Unit,
) {
    val state by think.state.collectAsStateWithLifecycle()
    val slot = ThinkSlot(host, projectId)
    val currentOpen by rememberUpdatedState(open)
    DisposableEffect(think, slot) {
        val opener: (String) -> Unit = { currentOpen(it) }
        think.memoShown(slot, opener)
        onDispose { think.memoHidden(slot, opener) }
    }
    val sending = slot in state.sending
    val forgetFailure = { think.forgetFailure(slot) }
    val blocked = if (MobileScope.isMobileOwner(host.scope)) null else "보기 전용 기기에서는 생각 정리를 시작할 수 없어요."
    WorkspaceNote(editor, locked = sending, memoWritten = forgetFailure) { note ->
        PrimaryActionButton(
            label = if (sending) "시작하는 중" else "생각 정리 시작",
            onClick = { think.start(slot, editor, changed) },
            modifier = Modifier.fillMaxWidth().testTag("project-note-think"),
            enabled = !sending && blocked == null && !note.busy && note.failure == null && note.text.isNotBlank(),
        )
        Text("프로젝트와 분리된 임시 작업 공간")
        blocked?.let { Text(it) }
        state.failures[slot]?.let { Text(it) }
    }
    if (recent.isNotEmpty()) {
        DsCard {
            SectionLabel("지난 생각 정리")
            val now = System.currentTimeMillis()
            recent.forEach { row ->
                SettingsRow(
                    row.title,
                    subtitle = UiFormat.relativeAgo(now, row.updatedAtEpochMs).ifEmpty { null },
                    onClick = { editor.leave(saving = forgetFailure) { open(row.sessionId) } },
                )
            }
        }
    }
}

@Composable
internal fun EraseMemoButton(editor: ProjectNoteEditor, note: NoteState, locked: Boolean, memoWritten: () -> Unit) {
    var asking by remember { mutableStateOf(false) }
    TextButton(
        onClick = { asking = true },
        enabled = !locked && !note.busy && note.failure == null &&
            (note.text.isNotEmpty() || !note.original.isNullOrEmpty()),
        modifier = Modifier.testTag("project-note-erase"),
    ) { Text("지우기") }
    if (asking) {
        AlertDialog(
            onDismissRequest = { asking = false },
            title = { Text("메모를 지울까요?") },
            text = { Text("이 휴대폰에 남긴 메모를 지워요. 이미 보낸 대화는 그대로예요.") },
            confirmButton = {
                TextButton(
                    onClick = {
                        asking = false
                        memoWritten()
                        editor.erase()
                    },
                    modifier = Modifier.testTag("project-note-erase-confirm"),
                ) { Text("지우기") }
            },
            dismissButton = { TextButton(onClick = { asking = false }) { Text("취소") } },
        )
    }
}
