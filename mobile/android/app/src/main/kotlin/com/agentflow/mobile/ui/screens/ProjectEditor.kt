package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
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
import androidx.compose.ui.platform.testTag
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlert
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlertSpec
import com.agentflow.mobile.core.designsystem.components.nara.NaraNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraReconnectionNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheet
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.EmptyProjectOutcome
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.ProviderDirectory
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.ui.components.ChatModelPicker
import com.agentflow.mobile.ui.components.LocalProviderDirectory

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
    selectedNewChatAccounts: Map<ProviderId, String> = emptyMap(),
    authExpired: Boolean = false,
    onReconnect: (() -> Unit)? = null,
    onCreateEmptyProject: ((name: String) -> Unit)? = null,
    emptyProjectConflict: EmptyProjectOutcome.AlreadyExists? = null,
    onOpenExistingProject: ((String) -> Unit)? = null,
    onEmptyNameChange: (() -> Unit)? = null,
    busyEmptyProject: Boolean = false,
) {
    val providers = LocalProviderDirectory.current
    val id = project?.projectId.orEmpty()
    var input by remember {
        mutableStateOf(
            when (form) {
                ProjectForm.NAME -> project?.name.orEmpty()
                ProjectForm.RENAME -> session?.title.orEmpty()
                ProjectForm.ENV -> project?.defaultBranch.orEmpty()
                else -> ""
            },
        )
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
    val valid = when (form) {
        ProjectForm.ADD -> path.trim().startsWith('/')
        ProjectForm.NAME, ProjectForm.RENAME, ProjectForm.START -> input.isNotBlank()
        ProjectForm.VISION -> loaded && input.isNotBlank()
        ProjectForm.ENV -> changed || input.trim() != project?.defaultBranch.orEmpty()
        else -> true
    }
    val confirmAction: () -> Unit = {
        submit(
            when (form) {
                ProjectForm.ADD -> WorkspaceEdit.Add(input, path)
                ProjectForm.NAME -> WorkspaceEdit.Name(id, input)
                ProjectForm.START -> {
                    val targetProject = requireNotNull(project)
                    val (overrideProvider, overrideAccountId) =
                        newChatAccount(providers, targetProject.defaultProvider, selectedNewChatAccounts)
                    WorkspaceEdit.Start(
                        project = targetProject,
                        title = input,
                        provider = overrideProvider,
                        accountId = overrideAccountId,
                    )
                }
                ProjectForm.RENAME -> WorkspaceEdit.Rename(requireNotNull(session).sessionId, input)
                ProjectForm.ARCHIVE -> WorkspaceEdit.Archive(requireNotNull(session).sessionId, restore = false)
                ProjectForm.DISCONNECT -> WorkspaceEdit.Git(id, true)
                ProjectForm.VISION -> WorkspaceEdit.Vision(id, input)
                ProjectForm.ENV -> WorkspaceEdit.Defaults(id, input, model, changed)
            },
        )
    }
    val confirmLabel = if (busy) {
        "처리 중"
    } else {
        when (form) {
            ProjectForm.ARCHIVE -> "보관"
            ProjectForm.DISCONNECT -> "연결 해제"
            ProjectForm.ADD -> "추가"
            ProjectForm.START -> "대화 열기"
            else -> "저장"
        }
    }
    val isAlertForm = form == ProjectForm.ARCHIVE || form == ProjectForm.DISCONNECT
    if (isAlertForm) {
        val bodyText = buildString {
            when (form) {
                ProjectForm.ARCHIVE -> append("${session?.title} 대화를 보관하면 실행 중인 작업은 중지되고 작업 폴더가 정리될 수 있습니다.")
                ProjectForm.DISCONNECT -> append("이 프로젝트의 GitHub 연결을 끊습니다.")
                else -> Unit
            }
            if (!error.isNullOrBlank()) {
                append("\n")
                append(error)
            }
        }
        NaraAlert(
            spec = NaraAlertSpec(
                title = form.label,
                body = bodyText,
                confirmLabel = if (writable) confirmLabel else "닫기",
                cancelLabel = if (writable) "취소" else null,
                destructive = form == ProjectForm.DISCONNECT,
                onConfirm = { if (writable) confirmAction() else onClose() },
                onDismiss = { if (!busy) onClose() },
            ),
            onConfirm = { if (writable && valid && !busy) confirmAction() else if (!writable) onClose() },
            onDismiss = { if (!busy) onClose() },
        )
        return
    }
    NaraSheet(
        title = form.label,
        sheetId = "project-editor:${form.name}",
        onDismiss = { if (!busy) onClose() },
        primaryLabel = if (writable && form != ProjectForm.ADD) confirmLabel else null,
        primaryEnabled = valid && !busy,
        onPrimary = if (writable && form != ProjectForm.ADD) confirmAction else null,
        modifier = Modifier.imePadding(),
    ) {
        Column(
            modifier = Modifier
                .weight(1f, fill = false)
                .verticalScroll(rememberScrollState()),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
        ) {
            if (authExpired) {
                NaraReconnectionNote(
                    draftCleared = false,
                    onReconnect = onReconnect ?: onClose,
                )
            }
            if (form != ProjectForm.ADD) Text(project?.name.orEmpty())
            when (form) {
                ProjectForm.VISION -> when {
                    loaded -> OutlinedTextField(input, { input = it }, Modifier.fillMaxWidth(), readOnly = !writable || busy, label = { Text("비전") }, minLines = 4)
                    failure == null -> Text("비전을 불러오는 중")
                    else -> {
                        NaraNote(title = failure.orEmpty(), actionLabel = "다시 시도", onAction = { retry++ }, isError = true)
                    }
                }
                ProjectForm.ENV -> {
                    Text("새 세션부터 적용됩니다. 실행 권한은 데스크톱에서 변경하세요.")
                    OutlinedTextField(input, { input = it }, Modifier.fillMaxWidth(), singleLine = true, enabled = !busy, label = { Text("기본 브랜치") })
                    val source = project?.sessions?.firstOrNull()?.sessionId
                    if (source != null) {
                        ChatModelPicker(
                            threadId = source,
                            currentModel = if (changed) null else listOfNotNull(project.defaultModel, project.defaultEffort).joinToString(" · ").ifBlank { null },
                            selected = model,
                            enabled = writable && !busy,
                            onLoad = { sid ->
                                onModels(sid).map { choices ->
                                    choices.distinctBy { it.provider to it.model }.map {
                                        it.copy(label = "${it.providerLabel ?: it.provider} · ${it.model}")
                                    }
                                }
                            },
                            onSelect = { model = it; changed = true },
                        )
                        Text("모델과 추론 강도만 저장합니다. 계정은 새 대화에서 선택하세요.")
                    } else {
                        Text("첫 대화를 만든 뒤 모델을 선택할 수 있습니다.")
                    }
                }
                ProjectForm.ADD -> ProjectAddFormContent(
                    input = input,
                    onInputChange = {
                        input = it
                        onEmptyNameChange?.invoke()
                    },
                    path = path,
                    onPathChange = { path = it },
                    writable = writable,
                    busy = busy,
                    busyEmptyProject = busyEmptyProject,
                    validLocalPath = valid,
                    error = error,
                    emptyProjectConflict = emptyProjectConflict,
                    onCreateEmptyProject = onCreateEmptyProject,
                    onOpenExistingProject = onOpenExistingProject,
                    onAddLocalProject = { submit(WorkspaceEdit.Add(input, path)) },
                )
                else -> {
                    OutlinedTextField(
                        input,
                        { input = it },
                        Modifier.fillMaxWidth(),
                        enabled = !busy,
                        singleLine = true,
                        label = { Text(if (form == ProjectForm.NAME) "프로젝트 이름" else "대화 제목") },
                    )
                }
            }
            if (form != ProjectForm.ADD && !error.isNullOrBlank()) {
                NaraNote(title = "요청 실패", reason = error, isError = true)
            }
            TextButton(onClose, enabled = !busy, modifier = Modifier.fillMaxWidth()) {
                Text(if (writable) "취소" else "닫기")
            }
        }
    }
}

@Composable
internal fun ProjectAddFormContent(
    input: String,
    onInputChange: (String) -> Unit,
    path: String,
    onPathChange: (String) -> Unit,
    writable: Boolean,
    busy: Boolean,
    busyEmptyProject: Boolean,
    validLocalPath: Boolean,
    error: String?,
    emptyProjectConflict: EmptyProjectOutcome.AlreadyExists?,
    onCreateEmptyProject: ((name: String) -> Unit)?,
    onOpenExistingProject: ((String) -> Unit)?,
    onAddLocalProject: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    OutlinedTextField(
        value = input,
        onValueChange = onInputChange,
        modifier = Modifier.fillMaxWidth().testTag("empty-project-name-input"),
        enabled = !busy,
        singleLine = true,
        label = { Text("이름") },
        placeholder = { Text("예: 우리 동네 지도") },
    )
    if (!writable) {
        NaraNote(
            title = "지금은 만들 수 없어요",
            reason = "연결이 끊겼거나 읽기 전용이라 프로젝트를 추가할 수 없어요.",
        )
    }
    if (emptyProjectConflict != null) {
        NaraNote(
            title = if (emptyProjectConflict.existingProjectId != null) {
                "이미 있는 프로젝트예요"
            } else {
                "같은 이름의 폴더가 있어요"
            },
            reason = emptyProjectConflict.message,
        )
        val existingId = emptyProjectConflict.existingProjectId
        if (existingId != null && onOpenExistingProject != null) {
            SecondaryActionButton(
                label = "이미 있는 프로젝트 열기",
                onClick = { onOpenExistingProject(existingId) },
                modifier = Modifier.fillMaxWidth().testTag("empty-project-open-existing"),
                enabled = !busy,
            )
        }
    } else if (error != null) {
        NaraNote(
            title = "프로젝트를 추가하지 못했어요",
            reason = error,
            isError = true,
        )
    }
    if (onCreateEmptyProject != null) {
        PrimaryActionButton(
            label = if (busy && busyEmptyProject) "만드는 중" else "빈 프로젝트 만들기",
            onClick = { onCreateEmptyProject(input) },
            modifier = Modifier.fillMaxWidth().testTag("empty-project-submit"),
            enabled = writable && input.isNotBlank() && !busy,
        )
    }
    HorizontalDivider(color = tokens.line)
    SectionLabel("가진 것에서 시작")
    Text("이 컴퓨터의 폴더", style = MaterialTheme.typography.titleSmall, color = tokens.fg)
    OutlinedTextField(
        value = path,
        onValueChange = onPathChange,
        modifier = Modifier.fillMaxWidth().testTag("local-project-path-input"),
        enabled = !busy,
        singleLine = true,
        label = { Text("연결된 컴퓨터의 폴더 절대 경로") },
        placeholder = { Text("예: /Users/name/Developer/map") },
    )
    Text(
        "기존 폴더를 등록합니다. 새 폴더를 만들거나 파일을 복사하지 않습니다.",
        style = MaterialTheme.typography.bodySmall,
        color = tokens.fg3,
    )
    SecondaryActionButton(
        label = if (busy && !busyEmptyProject) "추가하는 중" else "이 컴퓨터의 폴더 추가",
        onClick = onAddLocalProject,
        modifier = Modifier.fillMaxWidth().testTag("local-project-submit"),
        enabled = writable && validLocalPath && !busy,
    )
}

internal fun newChatAccount(
    providers: ProviderDirectory,
    defaultProvider: String?,
    selected: Map<ProviderId, String>,
): Pair<String?, String?> {
    val matched = providers.idOf(defaultProvider)
    val picked = matched?.let { selected[it] }
    return when {
        picked != null -> defaultProvider to picked
        defaultProvider == null && selected.size == 1 -> selected.entries.first().let { it.key.wire to it.value }
        else -> null to null
    }
}
