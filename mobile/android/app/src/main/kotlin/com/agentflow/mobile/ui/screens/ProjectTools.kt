package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.hilt.lifecycle.viewmodel.compose.hiltViewModel
import com.agentflow.mobile.core.designsystem.components.ChoiceStrip
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.SettingsRow
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.domain.repository.ProjectGit
import com.agentflow.mobile.domain.repository.TerminalEntry
import com.agentflow.mobile.viewmodel.ProjectNoteStore
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import com.agentflow.mobile.viewmodel.noteKey
import kotlinx.coroutines.launch

@Composable
internal fun ProjectNote(host: HostProfile, project: RegisteredProject) {
    var opened by remember(host, project.projectId) { mutableStateOf(false) }
    SettingsRow("생각 정리", subtitle = "이 기기에 저장한 아이디어와 다음 할 일", onClick = { opened = true })
    if (opened) key(host, project.projectId) {
        NoteDialog(noteKey(host, project.projectId), project.name, { opened = false })
    }
}

@Composable
private fun NoteDialog(id: String, project: String, close: () -> Unit, store: ProjectNoteStore = hiltViewModel()) {
    val scope = rememberCoroutineScope()
    var text by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(id) {
        store.read(id).onSuccess { text = it }.onFailure { error = "메모를 열지 못했습니다. 잠금을 해제한 뒤 다시 시도하세요." }
    }
    AlertDialog(
        modifier = Modifier.imePadding(),
        onDismissRequest = { if (!busy) close() },
        title = { Text("생각 정리") },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState())) {
                Text(project + " · 이 기기에만 저장합니다.")
                OutlinedTextField(text.orEmpty(), { text = it }, Modifier.fillMaxWidth(), enabled = text != null && !busy,
                    minLines = 3, label = { Text("다음에 살펴볼 내용") })
                error?.let { Text(it) }
            }
        },
        dismissButton = { TextButton(close, enabled = !busy) { Text("취소") } },
        confirmButton = {
            TextButton({
                val value = text ?: return@TextButton
                if (busy) return@TextButton
                busy = true
                scope.launch {
                    store.save(id, value).onSuccess { close() }.onFailure {
                        error = "저장하지 못했습니다. 기기 저장 공간을 확인하고 다시 시도하세요."
                        busy = false
                    }
                }
            }, enabled = text != null && !busy) { Text("저장") }
        },
    )
}

@Composable
internal fun GitTerminal(host: HostProfile, project: RegisteredProject, workspace: WorkspaceViewModel) {
    val sessions = project.sessions.filter { it.projectId == project.projectId }
    var chosen by remember { mutableStateOf<String?>(null) }
    val session = if (chosen == null) sessions.firstOrNull() else sessions.firstOrNull { it.sessionId == chosen }
    var tab by remember { mutableStateOf("Git 상태") }
    var refresh by remember { mutableStateOf(0) }
    var status by remember(session?.sessionId, tab, refresh) { mutableStateOf<Result<ProjectGit>?>(null) }
    var history by remember(session?.sessionId, tab, refresh) { mutableStateOf<Result<List<TerminalEntry>>?>(null) }
    LaunchedEffect(session?.sessionId, tab, refresh) {
        if (session != null) {
            if (tab == "Git 상태") status = workspace.gitStatus(host, session.sessionId)
            else history = workspace.terminalHistory(host, project.projectId, session.sessionId)
        }
    }
    ChoiceStrip(listOf("Git 상태", "터미널 기록"), tab, { it }, { tab = it })
    if (sessions.isEmpty()) {
        Text("이 프로젝트에 대화가 생기면 대화별 Git 상태와 터미널 기록을 확인할 수 있습니다.")
        return
    }
    ChoiceMenu(sessions, session?.title ?: "대화 선택", { it.title }) { chosen = it.sessionId }
    if (session == null) return
    DsCard {
        val result = if (tab == "Git 상태") status else history
        if (result == null) Text("불러오는 중")
        result?.exceptionOrNull()?.let { Text(it.message ?: "다시 시도하세요.") }
        status?.getOrNull()?.let { git ->
            Text(git.branch ?: "브랜치 미지정")
            Text("앞선 커밋 " + git.ahead + " · 뒤처진 커밋 " + git.behind)
            if (git.changes.isEmpty() && !git.truncated) Text("변경한 파일이 없습니다.")
            git.changes.forEach { Text(it) }
            if (git.truncated) Text("변경 목록의 일부만 표시합니다.")
        }
        history?.getOrNull()?.let { rows ->
            Text("명령 내용과 출력은 표시하지 않습니다.")
            if (rows.isEmpty()) Text("표시할 명령 실행 기록이 없습니다.")
            rows.forEach { Text((it.time ?: "명령 실행") + " · 종료 코드 " + (it.exitCode ?: "미확인")) }
        }
        TextButton({ refresh++ }) { Text("새로 고침") }
    }
}
