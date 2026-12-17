package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.FilterPill
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.SettingsRow
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.domain.repository.ProjectQuery
import com.agentflow.mobile.domain.repository.ProjectRecord
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import kotlinx.coroutines.launch

@Composable
internal fun <T> WorkspaceChoices(
    options: List<T>,
    current: T?,
    label: (T) -> String,
    choose: (T) -> Unit,
    modifier: Modifier = Modifier,
) {
    val scroll = rememberLazyListState()
    val selectedIndex = options.indexOf(current)
    LaunchedEffect(selectedIndex) {
        if (selectedIndex >= 0) scroll.scrollToItem(selectedIndex)
    }
    LazyRow(modifier.fillMaxWidth(), state = scroll, horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
        itemsIndexed(options) { index, value ->
            FilterPill(label(value), index == selectedIndex, { choose(value) }, Modifier.semantics { selected = index == selectedIndex })
        }
    }
}

internal class NoteDraft {
    var original by mutableStateOf<String?>(null)
    var text by mutableStateOf("")
    var saving by mutableStateOf(false)
    var message by mutableStateOf<String?>(null)
    var failure by mutableStateOf<String?>(null)
}

@Composable
internal fun WorkspaceNote(
    host: HostProfile,
    project: String,
    draft: NoteDraft,
    workspace: WorkspaceViewModel,
    writable: Boolean,
) {
    var retry by remember { mutableIntStateOf(0) }
    val coroutine = rememberCoroutineScope()
    LaunchedEffect(host, project, retry) {
        if (draft.original != null) return@LaunchedEffect
        draft.failure = null
        workspace.record(host, project, ProjectQuery.Note()).onSuccess {
            draft.text = (it as ProjectRecord.Note).text
            draft.original = it.text
        }.onFailure { draft.failure = it.message }
    }
    DsCard {
        SectionLabel("생각 정리")
        Text("이 기기에만 암호화해 저장합니다.")
        draft.failure?.let { NoticeBox("메모를 확인하세요", it) }
        when {
            draft.original == null && draft.failure != null -> TextButton({ retry++ }) { Text("다시 시도") }
            draft.original == null -> Text("메모를 불러오는 중")
            else -> {
                OutlinedTextField(
                    value = draft.text,
                    onValueChange = { draft.text = it; draft.message = null },
                    label = { Text("프로젝트 메모") },
                    modifier = Modifier.fillMaxWidth().testTag("project-note"),
                    readOnly = !writable || draft.saving,
                    minLines = 4,
                    maxLines = 8,
                )
                draft.message?.let { Text(it) }
                if (writable) TextButton(
                    enabled = !draft.saving && draft.text != draft.original,
                    onClick = {
                        val change = ProjectQuery.Note(draft.text, draft.original)
                        draft.saving = true
                        draft.failure = null
                        coroutine.launch {
                            try {
                                workspace.record(host, project, change).onSuccess {
                                    draft.original = (it as ProjectRecord.Note).text
                                    draft.message = "저장했습니다"
                                }.onFailure { draft.failure = it.message }
                            } finally {
                                draft.saving = false
                            }
                        }
                    },
                ) { Text(if (draft.saving) "저장 중" else "저장") }
            }
        }
    }
}

private enum class RecordPage(val label: String) { GIT("Git 상태"), HISTORY("터미널 기록") }

@Composable
internal fun SessionRecords(host: HostProfile, project: RegisteredProject, workspace: WorkspaceViewModel) {
    val sessions = project.sessions.filter { it.projectId == project.projectId && !it.isArchived && it.sessionId.isNotBlank() }
    var sessionId by remember { mutableStateOf(sessions.firstOrNull()?.sessionId) }
    var page by remember { mutableStateOf(RecordPage.GIT) }
    val session = sessions.firstOrNull { it.sessionId == sessionId }
    WorkspaceChoices(RecordPage.entries, page, { it.label }, { page = it })
    if (sessions.isEmpty()) {
        Text("활성 대화가 없습니다")
        return
    }
    WorkspaceChoices(sessions, session, { it.title.ifBlank { "제목 없는 대화" } }, { sessionId = it.sessionId })
    if (session == null) {
        Text("대화를 선택하세요")
        return
    }
    var retry by remember { mutableIntStateOf(0) }
    val query = ProjectQuery.Session(session.sessionId, page == RecordPage.GIT)
    key(host, project.projectId, query, retry) {
        var result by remember { mutableStateOf<Result<ProjectRecord>?>(null) }
        LaunchedEffect(Unit) { result = workspace.record(host, project.projectId, query) }
        Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
            Text(page.label)
            TextButton({ retry++ }, enabled = result != null) { Text("새로 고침") }
        }
        val response = result
        when {
            response == null -> Text("불러오는 중")
            response.isFailure -> NoticeBox("조회 실패", response.exceptionOrNull()?.message.orEmpty())
            else -> SessionRecordBody(response.getOrThrow())
        }
    }
}

@Composable
private fun SessionRecordBody(record: ProjectRecord) {
    var visible by remember { mutableIntStateOf(20) }
    val count = when (record) {
        is ProjectRecord.Git -> {
            SettingsRow(record.branch ?: "브랜치 미확인", subtitle = "앞섬 ${record.ahead} · 뒤처짐 ${record.behind}")
            if (record.files.isEmpty() && !record.truncated) Text("변경한 파일이 없습니다")
            if (record.truncated) Text("서버에서 일부 변경만 받았습니다.")
            record.files.take(visible).forEach { Text(it) }
            record.files.size
        }
        is ProjectRecord.Commands -> {
            Text("명령 원문과 출력은 표시하지 않습니다.")
            if (record.events.isEmpty()) Text("기록된 명령이 없습니다")
            record.events.take(visible).forEach { event ->
                SettingsRow(event.time ?: "시각 미확인", subtitle = event.exitCode?.let { "종료 코드 $it" } ?: "종료 코드 미확인")
            }
            record.events.size
        }
        is ProjectRecord.Note -> return
    }
    if (visible < count) TextButton({ visible += 20 }) { Text("더 보기 ($visible/$count)") }
}
