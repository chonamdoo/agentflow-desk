package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.Arrangement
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
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.model.AccountFailoverProvider
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.ui.components.ChatModelPicker
import com.agentflow.mobile.viewmodel.EmptyProjectViewModel
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing

@Composable
internal fun ProjectEditor(
    form: ProjectForm,
    project: RegisteredProject?,
    session: ProjectSessionSummary?,
    writable: Boolean,
    busy: Boolean,
    error: String?,
    onModels: suspend (String) -> Result<List<ChatModelOption>>,
    loadVision: suspend (String) -> Result<String>,
    onClose: () -> Unit,
    submit: (WorkspaceEdit) -> Unit,
    selectedNewChatAccounts: Map<AccountFailoverProvider, String> = emptyMap(),
    emptyProject: EmptyProjectViewModel? = null,
    blockedReason: String? = null,
    onCheckList: (String) -> Unit = {},
) {
    val id = project?.projectId.orEmpty()
    var input by remember {
        mutableStateOf(when (form) {
            ProjectForm.NAME -> project?.name.orEmpty()
            ProjectForm.RENAME -> session?.title.orEmpty()
            ProjectForm.ENV -> project?.defaultBranch.orEmpty()
            else -> ""
        })
    }
    var path by remember { mutableStateOf("") }
    var model by remember { mutableStateOf<ChatModelOption?>(null) }
    var changed by remember { mutableStateOf(false) }
    var loaded by remember { mutableStateOf(form != ProjectForm.VISION) }
    var failure by remember { mutableStateOf<String?>(null) }
    var retry by remember { mutableStateOf(0) }
    LaunchedEffect(id, retry) {
        if (form == ProjectForm.VISION) {
            failure = null
            loadVision(id).onSuccess { input = it; loaded = true }.onFailure { failure = it.message }
        }
    }
    var method by remember {
        mutableStateOf(if (emptyProject?.state?.needsAttention == true) AddProjectMethod.BLANK else AddProjectMethod.FOLDER)
    }
    val adding = emptyProject.takeIf { form == ProjectForm.ADD }
    val blank = adding.takeIf { method == AddProjectMethod.BLANK }
    val waiting = busy || adding?.state?.busy == true
    val valid = when (form) {
        ProjectForm.ADD -> input.isNotBlank() && path.trim().startsWith('/')
        ProjectForm.NAME, ProjectForm.RENAME, ProjectForm.START -> input.isNotBlank()
        ProjectForm.VISION -> loaded && input.isNotBlank()
        ProjectForm.ENV -> changed || input.trim() != project?.defaultBranch.orEmpty()
        else -> true
    }
    AlertDialog(
        modifier = Modifier.imePadding(),
        onDismissRequest = { if (!waiting) onClose() },
        title = { Text(form.label) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u)) {
                if (form != ProjectForm.ADD) Text(project?.name.orEmpty())
                if (adding != null) AddProjectMethods(method, !waiting, blockedReason) { method = it }
                if (blank != null) EmptyProjectFields(blank.state, blank::edit, onCheckList) else when (form) {
                    ProjectForm.ARCHIVE -> Text("${session?.title} 대화를 보관하면 실행 중인 작업은 중지되고 작업 폴더가 정리될 수 있습니다.")
                    ProjectForm.RESTORE -> Text("${session?.title} 대화를 활성 목록으로 옮깁니다.")
                    ProjectForm.DISCONNECT -> Text("이 프로젝트의 GitHub 연결을 끊습니다.")
                    ProjectForm.VISION -> when {
                        loaded -> OutlinedTextField(input, { input = it }, readOnly = !writable || busy, label = { Text("비전") }, minLines = 4)
                        failure == null -> Text("비전을 불러오는 중")
                        else -> { Text(failure.orEmpty()); TextButton({ retry++ }) { Text("다시 시도") } }
                    }
                    ProjectForm.ENV -> {
                        Text("새 세션부터 적용됩니다. 실행 권한은 데스크톱에서 변경하세요.")
                        OutlinedTextField(input, { input = it }, singleLine = true, enabled = !busy, label = { Text("기본 브랜치") })
                        val source = project?.sessions?.firstOrNull()?.sessionId
                        if (source != null) {
                            ChatModelPicker(
                                threadId = source,
                                currentModel = if (changed) null else listOfNotNull(project?.defaultModel, project?.defaultEffort).joinToString(" · ").ifBlank { null },
                                selected = model,
                                enabled = writable && !busy,
                                onLoad = { sid -> onModels(sid).map { choices ->
                                    choices.distinctBy { it.provider to it.model }.map {
                                        it.copy(label = "${it.providerLabel ?: it.provider} · ${it.model}")
                                    }
                                } },
                                onSelect = { model = it; changed = true },
                            )
                            Text("모델과 추론 강도만 저장합니다. 계정은 새 대화에서 선택하세요.")
                        } else Text("첫 대화를 만든 뒤 모델을 선택할 수 있습니다.")
                    }
                    else -> {
                        OutlinedTextField(input, { input = it }, Modifier.fillMaxWidth(), enabled = !busy, singleLine = true,
                            label = { Text(if (form == ProjectForm.ADD || form == ProjectForm.NAME) "프로젝트 이름" else "대화 제목") })
                        if (form == ProjectForm.ADD) {
                            OutlinedTextField(path, { path = it }, Modifier.fillMaxWidth(), enabled = !busy, singleLine = true,
                                label = { Text("연결된 컴퓨터의 폴더 절대 경로") })
                            Text("기존 폴더를 등록합니다. 새 폴더를 만들거나 파일을 복사하지 않습니다.")
                        }
                    }
                }
                if (blank == null) error?.let { Text(it) }
            }
        },
        confirmButton = {
            if (blank != null) EmptyProjectSubmit(blank.state, writable, blank::create) else if (writable) TextButton(
                enabled = valid && !busy,
                onClick = {
                    submit(when (form) {
                        ProjectForm.ADD -> WorkspaceEdit.Add(input, path)
                        ProjectForm.NAME -> WorkspaceEdit.Name(id, input)
                        ProjectForm.START -> {
                            val targetProject = requireNotNull(project)
                            val matchedProvider = AccountFailoverProvider.fromWire(targetProject.defaultProvider)
                            val (overrideProvider, overrideAccountId) = when {
                                matchedProvider != null && selectedNewChatAccounts.containsKey(matchedProvider) ->
                                    targetProject.defaultProvider to selectedNewChatAccounts[matchedProvider]
                                targetProject.defaultProvider == null && selectedNewChatAccounts.size == 1 -> {
                                    val entry = selectedNewChatAccounts.entries.first()
                                    entry.key.wire to entry.value
                                }
                                else -> null to null
                            }
                            WorkspaceEdit.Start(
                                project = targetProject,
                                title = input,
                                provider = overrideProvider,
                                accountId = overrideAccountId,
                            )
                        }
                        ProjectForm.RENAME -> WorkspaceEdit.Rename(requireNotNull(session).sessionId, input)
                        ProjectForm.ARCHIVE, ProjectForm.RESTORE -> WorkspaceEdit.Archive(requireNotNull(session).sessionId, form == ProjectForm.RESTORE)
                        ProjectForm.DISCONNECT -> WorkspaceEdit.Git(id, true)
                        ProjectForm.VISION -> WorkspaceEdit.Vision(id, input)
                        ProjectForm.ENV -> WorkspaceEdit.Defaults(id, input, model, changed)
                    })
                },
            ) { Text(if (busy) "처리 중" else when (form) {
                ProjectForm.ARCHIVE -> "보관"
                ProjectForm.RESTORE -> "복원"
                ProjectForm.DISCONNECT -> "연결 해제"
                ProjectForm.ADD -> "추가"
                ProjectForm.START -> "대화 열기"
                else -> "저장"
            }) }
        },
        dismissButton = { TextButton(onClose, enabled = !waiting) { Text(if (writable) "취소" else "닫기") } },
    )
}
