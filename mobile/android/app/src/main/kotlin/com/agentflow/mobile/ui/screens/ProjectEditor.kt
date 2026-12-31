package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlert
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlertSpec
import com.agentflow.mobile.core.designsystem.components.nara.NaraNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraReconnectionNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheet
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowModelPickerMetrics
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.EmptyProjectOutcome
import com.agentflow.mobile.core.model.ProjectMode
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.ProviderDirectory
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.StarterIssueItem
import com.agentflow.mobile.core.model.StarterIssueRevalidationResult
import com.agentflow.mobile.core.model.StarterIssueRevalidationStatus
import com.agentflow.mobile.core.model.StarterIssuesListResult
import com.agentflow.mobile.core.model.StarterIssuesStatus
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.domain.starter.StarterIssuesDraftPolicy
import com.agentflow.mobile.ui.components.ChatModelPickerChips
import com.agentflow.mobile.ui.components.ChatModelPickerContent
import com.agentflow.mobile.ui.components.EffortPickerList
import com.agentflow.mobile.ui.components.LocalProviderDirectory
import com.agentflow.mobile.ui.components.SpeedTierChoices
import com.agentflow.mobile.ui.components.activeServiceTiers
import com.agentflow.mobile.ui.components.chatModelPickerCacheKey
import com.agentflow.mobile.ui.components.rememberChatModelPickerSession
import com.agentflow.mobile.ui.components.resolveModelSelectionWithEffort
import com.agentflow.mobile.ui.components.resolveScopedModelOption
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch

private enum class ProjectEnvSubView {
    MODEL,
    EFFORT,
}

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
    onLoadStarterIssues: (suspend (String) -> StarterIssuesListResult)? = null,
    onRevalidateStarterIssue: (suspend (String, Long, String) -> StarterIssueRevalidationResult)? = null,
    onRefreshModels: (suspend (List<String>, Map<String, String>) -> List<Pair<String, String?>>)? = null,
    onCreateEmptyProject: ((name: String) -> Unit)? = null,
    projectModesAvailable: Boolean = false,
    onCreateEmptyProjectWithMode: ((name: String, projectMode: ProjectMode) -> Unit)? = null,
    emptyProjectConflict: EmptyProjectOutcome.AlreadyExists? = null,
    onOpenExistingProject: ((String) -> Unit)? = null,
    onEmptyNameChange: (() -> Unit)? = null,
    busyEmptyProject: Boolean = false,
) {
    val tokens = AgentFlowTokens.colors
    val providers = LocalProviderDirectory.current
    val coroutineScope = rememberCoroutineScope()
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
    var starterResult by remember(id, form) { mutableStateOf<StarterIssuesListResult?>(null) }
    var loadingIssues by remember(id, form) { mutableStateOf(false) }
    var issueRetry by remember(id, form) { mutableStateOf(0) }
    var selectedIssue by remember(id, form) { mutableStateOf<StarterIssueItem?>(null) }
    var revalidating by remember(id, form) { mutableStateOf(false) }
    var issueError by remember(id, form) { mutableStateOf<String?>(null) }
    val modelSource = project?.sessions?.firstOrNull()?.sessionId.orEmpty()
    val modelCacheKey = chatModelPickerCacheKey(modelSource)
    var envSubView by remember(id, form, modelCacheKey) { mutableStateOf<ProjectEnvSubView?>(null) }
    var modelCatalogResult by remember(id, form, modelCacheKey) { mutableStateOf<Result<List<ChatModelOption>>?>(null) }
    val modelPickerSnackbar = remember(id, form, modelCacheKey) { SnackbarHostState() }
    val showStarterIssues = project?.projectMode != ProjectMode.GENERAL && onLoadStarterIssues != null
    var startModels by remember(id, form, modelSource) { mutableStateOf<List<ChatModelOption>>(emptyList()) }
    var startServiceTier by remember(id, form) { mutableStateOf<String?>(null) }
    val (startOverrideProvider, startOverrideAccountId) = remember(project?.defaultProvider, selectedNewChatAccounts, providers) {
        newChatAccount(providers, project?.defaultProvider, selectedNewChatAccounts)
    }
    val resolvedStartModel = remember(startModels, project?.defaultModel, project?.defaultProvider, startOverrideProvider, startOverrideAccountId) {
        val targetModel = project?.defaultModel?.trim()?.takeIf { it.isNotEmpty() }
        val targetProvider = startOverrideProvider?.trim()?.takeIf { it.isNotEmpty() }
            ?: project?.defaultProvider?.trim()?.takeIf { it.isNotEmpty() }
        val targetAccount = startOverrideAccountId?.trim()?.takeIf { it.isNotEmpty() }
        resolveScopedModelOption(
            choices = startModels,
            targetModel = targetModel,
            targetProvider = targetProvider,
            targetAccountId = targetAccount,
        )
    }
    val startServiceTiers = remember(resolvedStartModel) { activeServiceTiers(resolvedStartModel) }
    LaunchedEffect(startServiceTiers) {
        if (startServiceTier != null && startServiceTiers.none { it.id.trim().equals(startServiceTier, ignoreCase = true) }) {
            startServiceTier = null
        }
    }
    LaunchedEffect(id, form, writable, modelSource) {
        if (form == ProjectForm.START && writable && modelSource.isNotEmpty()) {
            startModels = try {
                onModels(modelSource).getOrNull().orEmpty()
            } catch (cancel: CancellationException) {
                throw cancel
            } catch (_: Throwable) {
                emptyList()
            }
        } else {
            startModels = emptyList()
        }
    }
    val envCurrentModel = if (changed) {
        null
    } else {
        listOfNotNull(project?.defaultModel, project?.defaultEffort).joinToString(" · ").ifBlank { null }
    }
    val envModelLoad: suspend (String) -> Result<List<ChatModelOption>> = { sid ->
        onModels(sid).map { choices ->
            choices.distinctBy { it.provider to it.model }.map {
                it.copy(label = "${it.providerLabel ?: it.provider} · ${it.model}")
            }
        }
    }
    LaunchedEffect(id, retry) {
        if (form == ProjectForm.VISION) {
            failure = null
            loadVision(id).onSuccess { input = it; loaded = true }.onFailure { failure = it.message }
        }
    }
    LaunchedEffect(id, form, writable, issueRetry, showStarterIssues) {
        if (form == ProjectForm.START && writable && id.isNotBlank() && showStarterIssues) {
            loadingIssues = true
            starterResult = try {
                onLoadStarterIssues!!(id)
            } catch (cancel: CancellationException) {
                throw cancel
            } catch (_: Throwable) {
                StarterIssuesListResult(
                    status = StarterIssuesStatus.SYNC_FAILED,
                    items = emptyList(),
                    errorCode = "load_failed",
                )
            }
            loadingIssues = false
        } else {
            loadingIssues = false
        }
    }
    val valid = when (form) {
        ProjectForm.ADD -> path.trim().startsWith('/')
        ProjectForm.NAME, ProjectForm.RENAME, ProjectForm.START -> input.isNotBlank()
        ProjectForm.VISION -> loaded && input.isNotBlank()
        ProjectForm.ENV -> changed || input.trim() != project?.defaultBranch.orEmpty()
        else -> true
    }
    val inFlight = busy || revalidating
    val confirmAction: () -> Unit = {
        if (!inFlight) {
            if (form == ProjectForm.START) {
                val targetProject = requireNotNull(project)
                val (overrideProvider, overrideAccountId) =
                    newChatAccount(providers, targetProject.defaultProvider, selectedNewChatAccounts)
                fun buildStartEdit(issue: StarterIssueItem?): WorkspaceEdit.Start {
                    val validIssue = if (showStarterIssues) {
                        issue?.takeIf { it.number > 0L && it.repo.isNotBlank() }
                    } else {
                        null
                    }
                    return WorkspaceEdit.Start(
                        project = targetProject,
                        title = input,
                        provider = overrideProvider,
                        accountId = overrideAccountId,
                        issue = validIssue,
                        workKey = validIssue?.let { "issue:${it.repo.trim()}#${it.number}" },
                        serviceTier = startServiceTier,
                    )
                }
                val chosenIssue = if (showStarterIssues) selectedIssue else null
                if (chosenIssue != null && onRevalidateStarterIssue != null) {
                    revalidating = true
                    issueError = null
                    coroutineScope.launch {
                        try {
                            val revalidation = try {
                                onRevalidateStarterIssue(id, chosenIssue.number, chosenIssue.repo)
                            } catch (cancel: CancellationException) {
                                throw cancel
                            } catch (_: Throwable) {
                                StarterIssueRevalidationResult(
                                    valid = false,
                                    status = StarterIssueRevalidationStatus.SYNC_FAILED,
                                    number = chosenIssue.number,
                                    errorCode = "revalidation_failed",
                                )
                            }
                            if (revalidation.valid && revalidation.status == StarterIssueRevalidationStatus.OK) {
                                submit(buildStartEdit(revalidation.item ?: chosenIssue))
                            } else {
                                issueError = ProjectSessionStarterCopy.startSheetBlockedMessage(
                                    status = revalidation.status,
                                    conflictKind = revalidation.conflictKind,
                                    forbiddenKind = revalidation.forbiddenKind,
                                )
                            }
                        } finally {
                            revalidating = false
                        }
                    }
                } else {
                    submit(buildStartEdit(chosenIssue))
                }
            } else {
                submit(
                    when (form) {
                        ProjectForm.ADD -> WorkspaceEdit.Add(input, path)
                        ProjectForm.NAME -> WorkspaceEdit.Name(id, input)
                        ProjectForm.RENAME -> WorkspaceEdit.Rename(requireNotNull(session).sessionId, input)
                        ProjectForm.ARCHIVE -> WorkspaceEdit.Archive(requireNotNull(session).sessionId, restore = false)
                        ProjectForm.DISCONNECT -> WorkspaceEdit.Git(id, true)
                        ProjectForm.VISION -> WorkspaceEdit.Vision(id, input)
                        ProjectForm.ENV -> WorkspaceEdit.Defaults(id, input, model, changed)
                        ProjectForm.START -> error("unreachable")
                    },
                )
            }
        }
    }
    val confirmLabel = if (inFlight) {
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
                onConfirm = { if (writable) confirmAction() else onClose() },
                onDismiss = { if (!inFlight) onClose() },
            ),
            onConfirm = { if (writable && valid && !inFlight) confirmAction() else if (!writable) onClose() },
            onDismiss = { if (!inFlight) onClose() },
        )
        return
    }
    NaraSheet(
        title = form.label,
        sheetId = "project-editor:${form.name}",
        onDismiss = { if (!inFlight) onClose() },
        primaryLabel = if (writable && form != ProjectForm.ADD && envSubView == null) confirmLabel else null,
        primaryEnabled = valid && !inFlight,
        onPrimary = if (writable && form != ProjectForm.ADD && envSubView == null) confirmAction else null,
        modifier = Modifier.imePadding(),
    ) {
        if (form == ProjectForm.ENV && envSubView == ProjectEnvSubView.MODEL) {
            val session = rememberChatModelPickerSession(
                threadId = modelSource,
                selected = model,
                enabled = writable && !busy,
                cachedResult = modelCatalogResult,
                onResultChange = { modelCatalogResult = it },
                snackbar = modelPickerSnackbar,
                onLoad = envModelLoad,
                onSelect = { model = it; changed = true },
                onRefreshModels = onRefreshModels,
            )
            ChatModelPickerContent(
                result = session.result,
                selected = model,
                currentModel = project?.defaultModel?.takeIf { !changed && it.isNotBlank() },
                currentProvider = project?.defaultProvider?.takeIf { !changed && it.isNotBlank() },
                currentEffort = project?.defaultEffort?.takeIf { !changed && it.isNotBlank() },
                permission = null,
                refresh = session.refresh,
                retryEnabled = session.retryEnabled,
                snackbar = modelPickerSnackbar,
                onRetry = session.onRetry,
                onSelectModel = { option ->
                    model = option?.let { resolveModelSelectionWithEffort(it, model) }
                    changed = true
                    envSubView = null
                },
                onSelectEffort = { next ->
                    model = next
                    changed = true
                },
                onBack = { envSubView = null },
                backContentDescription = "뒤로",
                showServiceTier = false,
                showAccountContext = false,
                modifier = Modifier.fillMaxWidth().weight(1f, fill = false),
            )
            return@NaraSheet
        }
        val activeEffortModel = model
        if (form == ProjectForm.ENV && envSubView == ProjectEnvSubView.EFFORT && activeEffortModel != null && activeEffortModel.efforts.isNotEmpty()) {
            ProjectEnvEffortSubView(
                selected = activeEffortModel,
                onSelect = { next ->
                    model = next
                    changed = true
                    envSubView = null
                },
                onBack = { envSubView = null },
            )
            return@NaraSheet
        }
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
                    loaded -> OutlinedTextField(input, { input = it }, Modifier.fillMaxWidth(), readOnly = !writable || inFlight, label = { Text("비전") }, minLines = 4)
                    failure == null -> Text("비전을 불러오는 중")
                    else -> {
                        NaraNote(title = failure.orEmpty(), actionLabel = "다시 시도", onAction = { retry++ }, isError = true)
                    }
                }
                ProjectForm.ENV -> {
                    Text("새 세션부터 적용됩니다. 실행 권한은 데스크톱에서 변경하세요.")
                    OutlinedTextField(input, { input = it }, Modifier.fillMaxWidth(), singleLine = true, enabled = !busy, label = { Text("기본 브랜치") })
                    if (modelSource.isNotEmpty()) {
                        ChatModelPickerChips(
                            selected = model,
                            currentModel = envCurrentModel,
                            enabled = writable && !busy && modelSource.isNotBlank(),
                            showEffortChip = true,
                            permission = null,
                            onOpenModel = { envSubView = ProjectEnvSubView.MODEL },
                            onOpenEffort = { envSubView = ProjectEnvSubView.EFFORT },
                            showAccountContext = false,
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
                    projectModesAvailable = projectModesAvailable,
                    onCreateEmptyProjectWithMode = onCreateEmptyProjectWithMode,
                    onOpenExistingProject = onOpenExistingProject,
                    onAddLocalProject = { submit(WorkspaceEdit.Add(input, path)) },
                )
                else -> {
                    OutlinedTextField(
                        input,
                        { input = it },
                        Modifier.fillMaxWidth(),
                        enabled = !inFlight,
                        singleLine = true,
                        label = { Text(if (form == ProjectForm.NAME) "프로젝트 이름" else "대화 제목") },
                    )
                    if (form == ProjectForm.START) {
                        if (!writable) {
                            Text(
                                "보기 전용 연결이거나 오프라인 상태에서는 새 대화를 열거나 이슈를 연결할 수 없어요.",
                                style = MaterialTheme.typography.bodySmall,
                                color = tokens.fg3,
                            )
                        } else {
                            if (startServiceTiers.isNotEmpty()) {
                                Text(
                                    "속도",
                                    style = MaterialTheme.typography.labelLarge,
                                    color = tokens.fg2,
                                    modifier = Modifier.testTag("start-service-tier-heading"),
                                )
                                SpeedTierChoices(
                                    selectedTier = startServiceTier,
                                    tiers = startServiceTiers,
                                    onSelect = { startServiceTier = it },
                                )
                            }
                            if (showStarterIssues) {
                            Text(
                                ProjectSessionStarterCopy.START_SHEET_ISSUES_HEADING,
                                style = MaterialTheme.typography.labelLarge,
                                color = tokens.fg2,
                            )
                            val chosen = selectedIssue
                            if (chosen != null) {
                                Row(
                                    modifier = Modifier.fillMaxWidth().testTag("start-issue-selected"),
                                    horizontalArrangement = Arrangement.SpaceBetween,
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    StatusPill(text = "#${chosen.number} 이슈 연결됨", tone = StatusTone.RUNNING)
                                    TextButton(
                                        onClick = {
                                            selectedIssue = null
                                            issueError = null
                                        },
                                        enabled = !inFlight,
                                        modifier = Modifier
                                            .heightIn(min = AgentFlowComponentSize.controlMd)
                                            .testTag("start-issue-clear"),
                                    ) { Text("연결 해제") }
                                }
                            }
                            if (loadingIssues) {
                                Text(
                                    "추천 이슈를 불러오는 중이에요.",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = tokens.fg3,
                                )
                            } else {
                                val result = starterResult
                                when {
                                    result == null -> Unit
                                    result.status == StarterIssuesStatus.OK && result.items.isNotEmpty() -> {
                                        result.items.forEach { item ->
                                            val safeTitle = StarterIssuesDraftPolicy.sanitizePlainTitle(item.title)
                                            val isSelected = chosen?.number == item.number &&
                                                chosen.repo.equals(item.repo, ignoreCase = true)
                                            DsCard(
                                                selected = isSelected,
                                                onClick = if (!inFlight) {
                                                    {
                                                        if (isSelected) {
                                                            selectedIssue = null
                                                        } else {
                                                            selectedIssue = item
                                                            if (input.isBlank() && safeTitle.isNotEmpty()) {
                                                                input = safeTitle
                                                            }
                                                        }
                                                        issueError = null
                                                    }
                                                } else {
                                                    null
                                                },
                                                modifier = Modifier
                                                    .fillMaxWidth()
                                                    .heightIn(min = AgentFlowComponentSize.controlMd)
                                                    .testTag("start-issue-option-${item.number}"),
                                            ) {
                                                Row(
                                                    modifier = Modifier.fillMaxWidth(),
                                                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                                                    verticalAlignment = Alignment.CenterVertically,
                                                ) {
                                                    StatusPill(
                                                        text = "#${item.number}",
                                                        tone = if (isSelected) StatusTone.RUNNING else ProjectSessionStarterCopy.reasonTone(item.reasonKind),
                                                    )
                                                    Text(
                                                        text = safeTitle.ifEmpty { "이슈 #${item.number}" },
                                                        style = MaterialTheme.typography.bodyMedium,
                                                        color = tokens.fg,
                                                        maxLines = 2,
                                                        overflow = TextOverflow.Ellipsis,
                                                        modifier = Modifier.weight(1f),
                                                    )
                                                }
                                            }
                                        }
                                    }
                                    result.status == StarterIssuesStatus.OK -> {
                                        Text(
                                            "연결할 추천 이슈가 없어요.",
                                            style = MaterialTheme.typography.bodySmall,
                                            color = tokens.fg3,
                                        )
                                    }
                                    else -> {
                                        val (message, tone) = ProjectSessionStarterCopy.startSheetListStatusNotice(
                                            status = result.status,
                                            forbiddenKind = result.forbiddenKind,
                                            conflictKind = result.conflictKind,
                                        )
                                        NoticeBox(
                                            title = ProjectSessionStarterCopy.START_SHEET_ISSUES_HEADING,
                                            body = message,
                                            tone = tone,
                                            modifier = Modifier.testTag("start-issue-status"),
                                        )
                                        if (result.status in setOf(
                                                StarterIssuesStatus.SYNC_FAILED,
                                                StarterIssuesStatus.STALE,
                                                StarterIssuesStatus.OFFLINE,
                                            )
                                        ) {
                                            TextButton(
                                                onClick = { issueRetry++ },
                                                enabled = !inFlight,
                                                modifier = Modifier
                                                    .heightIn(min = AgentFlowComponentSize.controlMd)
                                                    .testTag("start-issue-retry"),
                                            ) { Text("다시 확인") }
                                        }
                                    }
                                }
                            }
                            issueError?.let { msg ->
                                NoticeBox(
                                    title = "이슈 연결을 확인해 주세요",
                                    body = msg,
                                    tone = NoticeTone.WARN,
                                    modifier = Modifier.testTag("start-issue-error"),
                                )
                            }
                            }
                        }
                    }
                }
            }
            if (form != ProjectForm.ADD && !error.isNullOrBlank()) {
                NaraNote(title = "요청 실패", reason = error, isError = true)
            }
            TextButton(onClose, enabled = !inFlight, modifier = Modifier.fillMaxWidth()) {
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
    projectModesAvailable: Boolean = false,
    onCreateEmptyProjectWithMode: ((name: String, projectMode: ProjectMode) -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    var selectedMode by remember { mutableStateOf(ProjectMode.CODING) }
    val canCreateGeneral = projectModesAvailable && onCreateEmptyProjectWithMode != null
    val hasEmptyCreate = onCreateEmptyProject != null || canCreateGeneral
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
    if (hasEmptyCreate) {
        if (canCreateGeneral) {
            Column(
                modifier = Modifier.fillMaxWidth().testTag("empty-project-mode-section"),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
            ) {
                SectionLabel("프로젝트 용도")
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                ) {
                    listOf(
                        ProjectMode.CODING to "코딩",
                        ProjectMode.GENERAL to "일반",
                    ).forEach { (mode, label) ->
                        val active = selectedMode == mode
                        if (active) {
                            PrimaryActionButton(
                                label = label,
                                onClick = { selectedMode = mode },
                                enabled = !busy,
                                modifier = Modifier.weight(1f).testTag("empty-project-mode-${mode.wire}"),
                            )
                        } else {
                            SecondaryActionButton(
                                label = label,
                                onClick = { selectedMode = mode },
                                enabled = !busy,
                                modifier = Modifier.weight(1f).testTag("empty-project-mode-${mode.wire}"),
                            )
                        }
                    }
                }
            }
        }
        PrimaryActionButton(
            label = if (busy && busyEmptyProject) "만드는 중" else "빈 프로젝트 만들기",
            onClick = {
                if (canCreateGeneral) {
                    onCreateEmptyProjectWithMode?.invoke(input, selectedMode)
                } else {
                    onCreateEmptyProject?.invoke(input)
                }
            },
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

@Composable
private fun ProjectEnvEffortSubView(
    selected: ChatModelOption,
    onSelect: (ChatModelOption) -> Unit,
    onBack: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        IconButton(
            onClick = onBack,
            modifier = Modifier.size(AgentFlowComponentSize.controlMd),
        ) {
            Icon(
                imageVector = DsIcons.Back,
                contentDescription = "뒤로",
                tint = tokens.fg,
                modifier = Modifier.size(AgentFlowComponentSize.iconLg),
            )
        }
        Text(
            text = "생각하는 정도",
            style = MaterialTheme.typography.titleMedium.copy(fontWeight = FontWeight.SemiBold),
            color = tokens.fg,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
    HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
    EffortPickerList(
        selected = selected,
        onSelect = onSelect,
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(max = AgentFlowModelPickerMetrics.effortListMaxHeight),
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
