package com.agentflow.mobile.ui.screens

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.AgentFlowSegmentedTabs
import com.agentflow.mobile.core.designsystem.components.BackHeader
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.FilterPill
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.ProviderBrandBadge
import com.agentflow.mobile.core.designsystem.components.ScreenTitle
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.nara.NaraLoadState
import com.agentflow.mobile.core.designsystem.components.nara.NaraNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraPinnedSectionHeader
import com.agentflow.mobile.core.designsystem.components.nara.NaraRow
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheet
import com.agentflow.mobile.core.designsystem.components.nara.NaraTouchMetrics
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowProjectMetrics
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EmptyProjectOutcome
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.NotificationEntry
import com.agentflow.mobile.core.model.NotificationProjection
import com.agentflow.mobile.core.model.ProjectMode
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.domain.repository.QueuedSummary
import com.agentflow.mobile.domain.repository.TranscriptHit
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.domain.repository.WorkspacePage
import com.agentflow.mobile.navigation.ProjectStart
import com.agentflow.mobile.ui.UiFormat
import com.agentflow.mobile.ui.components.HostConnectionLine
import com.agentflow.mobile.ui.components.HostConnectionNotice
import com.agentflow.mobile.ui.components.LocalProviderDirectory
import com.agentflow.mobile.ui.components.NavigationGroupRow
import com.agentflow.mobile.ui.components.ScreenList
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import com.agentflow.mobile.viewmodel.isPinEligible
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

internal const val GENERAL_PROJECT_CHAT_REDIRECT_NOTICE = "일반 프로젝트에서는 대화에서 결과를 볼 수 있어요."

internal enum class ProjectTab(val label: String) {
    OVERVIEW("개요"), TASKS("이슈 · PR"), BOTS("담당 봇"),
    RECORDS("Git · 터미널"), ARCHIVE("보관함"), ENV("환경 설정"), GIT("연결"),
}
private val projectTabs = listOf(ProjectTab.OVERVIEW, ProjectTab.TASKS, ProjectTab.BOTS)
private val projectTools = ProjectTab.entries.filterNot { it in projectTabs }

internal fun resolveProjectTabAccess(
    projectMode: ProjectMode?,
    requestedTab: ProjectTab,
): Pair<ProjectTab, String?> {
    if (projectMode == ProjectMode.GENERAL &&
        (requestedTab == ProjectTab.TASKS || requestedTab == ProjectTab.RECORDS || requestedTab == ProjectTab.GIT)
    ) {
        return ProjectTab.OVERVIEW to GENERAL_PROJECT_CHAT_REDIRECT_NOTICE
    }
    return requestedTab to null
}
internal enum class ProjectForm(val label: String) {
    ADD("프로젝트 추가"), NAME("프로젝트 이름 변경"), START("새 작업"), RENAME("대화 이름 변경"),
    ARCHIVE("대화 보관"), ENV("프로젝트 환경"), DISCONNECT("GitHub 연결 해제"), VISION("프로젝트 비전"),
}

@Composable
internal fun WorkspaceScreen(
    host: HostProfile,
    snapshot: DeskSnapshot,
    splitProjects: Boolean,
    selected: String?,
    onSelectProject: (String?) -> Unit,
    online: Boolean,
    scope: String,
    workspace: WorkspaceViewModel,
    onRefresh: () -> Unit,
    onSearch: () -> Unit,
    onRequest: (String) -> Unit,
    onSession: (String, String) -> Unit,
    onSessionWithMode: (String, String, ProjectMode?) -> Unit = { id, projectName, _ ->
        onSession(id, projectName)
    },
    onOpenArchivedSession: (ProjectSessionSummary, String) -> Unit = { session, projectName ->
        onSession(session.sessionId, projectName)
    },
    onEvidence: (String) -> Unit,
    onModels: suspend (String) -> Result<List<ChatModelOption>>,
    modifier: Modifier = Modifier,
    start: ProjectStart = ProjectStart.LIST,
    onBack: () -> Unit,
    onOpenDrawer: (ProjectDrawer) -> Unit,
    onAllWork: () -> Unit,
    selectedNewChatAccounts: Map<ProviderId, String> = emptyMap(),
    onAddProjectAf: (suspend (String) -> Result<String>)? = null,
    onCreateEmptyProject: (suspend (String, String?) -> Result<EmptyProjectOutcome>)? = null,
    onCreateEmptyProjectWithMode: (suspend (String, String?, ProjectMode?) -> Result<EmptyProjectOutcome>)? = null,
    initialTab: ProjectTab = ProjectTab.OVERVIEW,
    lastReadEpochMs: Long,
    authExpired: Boolean = false,
    onReconnect: (() -> Unit)? = null,
    isReconnecting: Boolean = false,
    onRetryConnection: () -> Unit = onRefresh,
    onFormVisibilityChange: (Boolean) -> Unit = {},
    onSearchWithQuery: (String) -> Unit = { onSearch() },
    onToggleSessionPin: ((ProjectSessionSummary, Boolean) -> Unit)? = null,
    pendingQaCount: Int = 0,
    onOpenQaList: (() -> Unit)? = null,
    openAddProjectPending: Boolean = false,
    onConsumeOpenAddProject: () -> Unit = {},
    onStartWithoutProject: (() -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    val canRefreshModels = MobileScope.isMobileOwner(host.scope) && MobileScope.isMobileOwner(scope)
    val writable = !authExpired && online && canRefreshModels
    var tab by rememberSaveable(initialTab) { mutableStateOf(initialTab) }
    var generalRedirectNotice by remember(selected) { mutableStateOf<String?>(null) }
    var managing by rememberSaveable(initialTab) { mutableStateOf(initialTab in projectTools) }
    var showTools by rememberSaveable { mutableStateOf(false) }
    var filter by rememberSaveable { mutableStateOf(ProjectListFilter.ALL) }
    var conversationFilter by rememberSaveable { mutableStateOf(ConversationFilter.ALL) }
    var expandNeedsYou by rememberSaveable { mutableStateOf(false) }
    var expandRunning by rememberSaveable { mutableStateOf(false) }
    var pinnedExpanded by rememberSaveable { mutableStateOf(true) }
    var overflowSession by remember { mutableStateOf<ProjectSessionSummary?>(null) }
    var query by rememberSaveable { mutableStateOf("") }
    var pins by remember(host.id) { mutableStateOf(workspace.pins(host)) }
    val pinnedIdSignature = remember(snapshot.projects, snapshot.projectlessSessions) {
        buildSet {
            snapshot.projects.forEach { p -> p.sessions.forEach { if (it.isPinned) add(it.sessionId) } }
            snapshot.projectlessSessions.forEach { if (it.isPinned) add(it.sessionId) }
        }
    }
    var previousPinnedIds by remember(host.id) { mutableStateOf(pinnedIdSignature) }
    LaunchedEffect(pinnedIdSignature) {
        if ((pinnedIdSignature - previousPinnedIds).isNotEmpty()) {
            pinnedExpanded = true
        }
        previousPinnedIds = pinnedIdSignature
    }
    val togglePin: (ProjectSessionSummary) -> Unit = { session ->
        val nextPinned = !session.isPinned
        if (nextPinned) pinnedExpanded = true
        if (onToggleSessionPin != null) {
            onToggleSessionPin(session, nextPinned)
        } else {
            pins = workspace.pin(host, session.sessionId, nextPinned)
        }
    }
    var form by remember { mutableStateOf<ProjectForm?>(null) }
    var target by remember { mutableStateOf<ProjectSessionSummary?>(null) }
    var busy by remember { mutableStateOf(false) }
    var busyEmptyProject by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var emptyConflict by remember { mutableStateOf<EmptyProjectOutcome.AlreadyExists?>(null) }
    var createdProject by remember(host.id) { mutableStateOf<Pair<String, String>?>(null) }
    var revision by remember { mutableStateOf(0) }
    var kept by remember(host.id, selected) { mutableStateOf<String?>(null) }
    val coroutine = rememberCoroutineScope()
    val project = snapshot.projects.find { it.projectId == selected }
    fun open(id: String?) {
        if (createdProject?.first != id) createdProject = null
        onSelectProject(id)
        tab = ProjectTab.OVERVIEW
        generalRedirectNotice = null
        managing = false
        error = null
    }
    fun show(next: ProjectForm?, session: ProjectSessionSummary? = null) {
        target = session
        form = next
        error = null
        emptyConflict = null
    }
    LaunchedEffect(openAddProjectPending) {
        if (openAddProjectPending) {
            onConsumeOpenAddProject()
            if (writable && !busy) {
                show(ProjectForm.ADD)
            }
        }
    }
    fun createEmptyProject(name: String, projectMode: ProjectMode? = null) {
        val createWithMode = onCreateEmptyProjectWithMode
        val create = onCreateEmptyProject
        if (createWithMode == null && create == null) return
        if (busy || !writable) return
        busy = true
        busyEmptyProject = true
        error = null
        emptyConflict = null
        kept = null
        coroutine.launch {
            try {
                val result = if (createWithMode != null) {
                    createWithMode(name, null, projectMode)
                } else {
                    create!!(name, null)
                }
                result.onSuccess { outcome ->
                    when (outcome) {
                        is EmptyProjectOutcome.Created -> {
                            val receipt = outcome.receipt
                            createdProject = receipt.projectId to receipt.projectPath
                            show(null)
                            revision++
                            onRefresh()
                            query = ""
                            filter = ProjectListFilter.ALL
                            conversationFilter = ConversationFilter.ALL
                            open(receipt.projectId)
                        }
                        is EmptyProjectOutcome.AlreadyExists -> {
                            emptyConflict = outcome
                            if (outcome.snapshotChecked) onRefresh()
                        }
                    }
                }.onFailure { error = it.message }
            } finally {
                busy = false
                busyEmptyProject = false
            }
        }
    }
    fun openExistingProject(id: String) {
        show(null)
        query = ""
        filter = ProjectListFilter.ALL
        conversationFilter = ConversationFilter.ALL
        open(id)
    }
    fun apply(change: WorkspaceEdit) {
        if (busy || !writable) return
        busy = true
        busyEmptyProject = false
        error = null
        emptyConflict = null
        kept = null
        coroutine.launch {
            try {
                val result = if (change is WorkspaceEdit.Add && onAddProjectAf != null) {
                    onAddProjectAf(change.path)
                } else {
                    workspace.apply(host, change) { kept = it.folder?.let(::keptFolderNotice) }
                }
                result.onSuccess { id ->
                    show(null)
                    revision++
                    onRefresh()
                    when (change) {
                        is WorkspaceEdit.Add -> {
                            createdProject = null
                            query = ""
                            filter = ProjectListFilter.ALL
                            conversationFilter = ConversationFilter.ALL
                            open(id)
                        }
                        is WorkspaceEdit.Start -> onSessionWithMode(
                            id,
                            change.project.name.ifBlank { project?.name.orEmpty() },
                            change.project.projectMode ?: project?.projectMode,
                        )
                        else -> Unit
                    }
                }.onFailure { error = it.message }
            } finally {
                busy = false
            }
        }
    }
    fun back() {
        if (selected == null) onBack() else open(null)
    }
    BackHandler(selected != null, onBack = ::back)
    val projection = remember(
        snapshot.projects,
        snapshot.projectlessSessions,
        snapshot.notifications,
        snapshot.approvals,
        query,
        conversationFilter,
        filter,
        pins,
        lastReadEpochMs,
    ) {
        projectWorkspaceSessions(
            projects = snapshot.projects,
            notifications = snapshot.notifications,
            approvals = snapshot.approvals,
            query = query,
            conversationFilter = conversationFilter,
            projectFilter = filter,
            pins = pins,
            lastReadEpochMs = lastReadEpochMs,
            projectlessSessions = snapshot.projectlessSessions,
        )
    }
    val projects = projection.filteredProjects
    val connectionLine: @Composable () -> Unit = {
        if (!online && !(authExpired && form != null)) {
            val notice = remember(host.displayName, authExpired, isReconnecting, snapshot.generatedAt) {
                if (authExpired) {
                    HostConnectionNotice("연결이 만료됐어요", lastSeen = null, canReconnect = onReconnect != null)
                } else {
                    HomeBriefingHelpers.resolveConnectionNotice(
                        hostName = host.displayName,
                        isReconnecting = isReconnecting,
                        lastSnapshotAt = snapshot.generatedAt,
                        nowMs = System.currentTimeMillis(),
                    )
                }
            }
            HostConnectionLine(notice, onReconnect = { if (authExpired) onReconnect?.invoke() else onRetryConnection() })
        }
    }
    Box(modifier.fillMaxSize()) {
        Row(Modifier.fillMaxSize()) {
            if (splitProjects || selected == null) {
                Column(
                    modifier = (if (splitProjects) Modifier.width(AgentFlowProjectMetrics.listWidth) else Modifier.weight(1f))
                        .fillMaxHeight()
                        .background(tokens.bg),
                ) {
                    if (start == ProjectStart.LIST) {
                        val trimmedHeaderQuery = query.trim()
                        ProjectListHeader(
                            onOpenDrawer = onOpenDrawer,
                            query = query,
                            onQueryChange = { query = it },
                            onSearch = if (trimmedHeaderQuery.isNotEmpty()) {
                                { onSearchWithQuery(trimmedHeaderQuery) }
                            } else {
                                null
                            },
                            onAdd = { show(ProjectForm.ADD) },
                            addEnabled = writable && !busy,
                        )
                    }
                    ScreenList(
                        Modifier.weight(1f),
                        spacing = Dp.Hairline,
                    ) {
                        item {
                            if (start != ProjectStart.LIST) {
                                BackHeader(onBack = ::back, title = start.title, subtitle = "${snapshot.projects.size}개")
                            }
                            connectionLine()
                            val trimmedQuery = query.trim()
                            if (trimmedQuery.isNotEmpty()) {
                                NaraRow(
                                    title = "전체 대화에서 '$trimmedQuery' 찾기",
                                    leading = {
                                        Icon(
                                            imageVector = DsIcons.Search,
                                            contentDescription = null,
                                            tint = tokens.fg2,
                                            modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                                        )
                                    },
                                    onClick = { onSearchWithQuery(trimmedQuery) },
                                    modifier = Modifier.testTag("project-global-search-action"),
                                )
                            }
                        }
                    val projectPinnedSessions = projection.pinnedSessions.filter { it.projectId.isNotBlank() }
                    if (projectPinnedSessions.isNotEmpty()) {
                        val pinnedCount = projectPinnedSessions.size
                        val collapsible = pinnedCount >= PINNED_COLLAPSE_THRESHOLD
                        val isFiltering = query.trim().isNotEmpty() || conversationFilter != ConversationFilter.ALL
                        val showPinnedItems = !collapsible || pinnedExpanded || isFiltering
                        item(key = "group-pinned-header") {
                            NaraPinnedSectionHeader(
                                count = pinnedCount,
                                expanded = showPinnedItems,
                                collapsible = collapsible && !isFiltering,
                                onToggle = { pinnedExpanded = !pinnedExpanded },
                                modifier = Modifier.testTag("projects-pinned-section-header"),
                            )
                        }
                        if (showPinnedItems) {
                            items(projectPinnedSessions, key = { "pin:${it.session.sessionId}" }) { entry ->
                                val subtitle = when {
                                    entry.needsYou -> listOfNotNull(entry.projectName, entry.requestTitle)
                                        .joinToString(" · ")
                                        .ifBlank { null }
                                    else -> entry.projectName
                                }
                                val trailing = if (entry.needsYou) "확인 필요" else null
                                val rowState = when {
                                    entry.needsYou -> NaraLoadState.WAITING
                                    entry.isRunning -> NaraLoadState.RUNNING
                                    else -> NaraLoadState.READY
                                }
                                PinnedSessionListRow(
                                    title = entry.session.displayTitle,
                                    subtitle = subtitle,
                                    pinned = true,
                                    pinEnabled = writable && !busy && isPinEligible(entry.session),
                                    showPinButton = isPinEligible(entry.session),
                                    trailing = trailing,
                                    trailingIsWaitingCount = entry.needsYou,
                                    state = rowState,
                                    onOpen = { onSession(entry.session.sessionId, entry.openProjectName) },
                                    onTogglePin = { togglePin(entry.session) },
                                    onOverflow = { overflowSession = entry.session },
                                    modifier = Modifier.testTag("projects-pinned-row-${entry.session.sessionId}"),
                                )
                            }
                        }
                    }
                    val projectNeedsYou = projection.needsYou.filter { it.project.projectId.isNotBlank() }
                    if (projectNeedsYou.isNotEmpty()) {
                        val shown = if (expandNeedsYou) projectNeedsYou else projectNeedsYou.take(PRIORITY_GROUP_LIMIT)
                        val hiddenCount = projectNeedsYou.size - shown.size
                        item(key = "group-needs-you-header") {
                            SectionLabel(
                                "확인 필요",
                                Modifier.padding(top = AgentFlowSpacing.s2u, bottom = AgentFlowSpacing.s1u)
                                    .testTag("project-group-needs-you"),
                            )
                        }
                        items(shown, key = { "need:${it.session.sessionId}" }) { item ->
                            val subtitle = listOfNotNull(item.project.name, item.requestTitle).joinToString(" · ")
                            PinnedSessionListRow(
                                title = item.session.displayTitle,
                                subtitle = subtitle,
                                pinned = item.session.isPinned,
                                pinEnabled = writable && !busy && isPinEligible(item.session),
                                showPinButton = isPinEligible(item.session),
                                trailing = "1",
                                trailingIsWaitingCount = true,
                                state = NaraLoadState.WAITING,
                                onOpen = { onSession(item.session.sessionId, item.project.name) },
                                onTogglePin = { togglePin(item.session) },
                                onOverflow = { overflowSession = item.session },
                                modifier = Modifier.testTag("priority-need-${item.session.sessionId}"),
                            )
                        }
                        if (projectNeedsYou.size > PRIORITY_GROUP_LIMIT) {
                            item(key = "group-needs-you-more") {
                                TextButton(
                                    onClick = { expandNeedsYou = !expandNeedsYou },
                                    modifier = Modifier.testTag("project-group-needs-you-toggle"),
                                ) {
                                    Text(if (expandNeedsYou) "접기" else "${hiddenCount}개 더 보기")
                                }
                            }
                        }
                    }
                    val projectRunning = projection.running.filter { it.project.projectId.isNotBlank() }
                    if (projectRunning.isNotEmpty()) {
                        val shown = if (expandRunning) projectRunning else projectRunning.take(PRIORITY_GROUP_LIMIT)
                        val hiddenCount = projectRunning.size - shown.size
                        item(key = "group-running-header") {
                            SectionLabel(
                                "진행 중",
                                Modifier.padding(top = AgentFlowSpacing.s2u, bottom = AgentFlowSpacing.s1u)
                                    .testTag("project-group-running"),
                            )
                        }
                        items(shown, key = { "run:${it.session.sessionId}" }) { item ->
                            PinnedSessionListRow(
                                title = item.session.displayTitle,
                                subtitle = item.project.name,
                                pinned = item.session.isPinned,
                                pinEnabled = writable && !busy && isPinEligible(item.session),
                                showPinButton = isPinEligible(item.session),
                                trailing = null,
                                state = NaraLoadState.RUNNING,
                                onOpen = { onSession(item.session.sessionId, item.project.name) },
                                onTogglePin = { togglePin(item.session) },
                                onOverflow = { overflowSession = item.session },
                                modifier = Modifier.testTag("priority-run-${item.session.sessionId}"),
                            )
                        }
                        if (projectRunning.size > PRIORITY_GROUP_LIMIT) {
                            item(key = "group-running-more") {
                                TextButton(
                                    onClick = { expandRunning = !expandRunning },
                                    modifier = Modifier.testTag("project-group-running-toggle"),
                                ) {
                                    Text(if (expandRunning) "접기" else "${hiddenCount}개 더 보기")
                                }
                            }
                        }
                    }
                    if (projects.isNotEmpty()) {
                        item {
                            SectionLabel("최근", Modifier.padding(top = AgentFlowSpacing.s3u, bottom = AgentFlowSpacing.s1u))
                        }
                    }
                    if (conversationFilter != ConversationFilter.ALL && projection.matchedSessionCount == 0) {
                        item(key = "empty-filtered-conversations") {
                            NaraNote(
                                title = "맞는 대화가 없어요.",
                                actionLabel = "전체 보기",
                                onAction = { conversationFilter = ConversationFilter.ALL },
                                modifier = Modifier.testTag("project-filter-empty"),
                            )
                        }
                    } else if (
                        projects.isEmpty() &&
                        projectPinnedSessions.isEmpty() &&
                        projectNeedsYou.isEmpty() &&
                        projectRunning.isEmpty()
                    ) {
                        item {
                            if (snapshot.projects.isEmpty()) {
                                if (!splitProjects) {
                                    FirstProjectEmptyGuide(
                                        writable = writable,
                                        busy = busy,
                                        online = online,
                                        authExpired = authExpired,
                                        onAddProject = { show(ProjectForm.ADD) },
                                        onStartWithoutProject = onStartWithoutProject,
                                        modifier = Modifier
                                            .fillMaxWidth()
                                            .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s6u),
                                    )
                                }
                            } else {
                                NaraNote(
                                    title = "검색 결과가 없습니다",
                                    actionLabel = if (conversationFilter != ConversationFilter.ALL) "전체 보기" else null,
                                    onAction = if (conversationFilter != ConversationFilter.ALL) {
                                        { conversationFilter = ConversationFilter.ALL }
                                    } else {
                                        null
                                    },
                                )
                            }
                        }
                    }
                    items(projects, key = { it.first.projectId }) { (p, sessions) ->
                        val runningCount = sessions.count { it.isActiveTurn }
                        val waitingCount = sessions.count { it.linkedCardState == CardState.NEEDS_YOU }
                        val summary = when {
                            waitingCount > 0 && runningCount > 0 -> "진행 중 $runningCount · 확인 대기 $waitingCount"
                            waitingCount > 0 -> "확인 대기 $waitingCount"
                            runningCount > 0 -> "진행 중 $runningCount"
                            sessions.isNotEmpty() -> "대화 ${sessions.size}개"
                            else -> "대기 중"
                        }
                        NaraRow(
                            title = p.name,
                            subtitle = summary,
                            trailing = waitingCount.takeIf { it > 0 }?.toString(),
                            trailingIsWaitingCount = waitingCount > 0,
                            selected = selected == p.projectId,
                            modifier = Modifier.testTag("project-${p.projectId}"),
                            onClick = {
                                open(p.projectId)
                                if ((start == ProjectStart.NEW_CHAT || start == ProjectStart.TASK) && writable && !busy) {
                                    show(ProjectForm.START)
                                }
                            },
                        )
                    }
                    }
                }
            }
            if (selected != null) {
                key(host, scope, selected, online) {
                    var showNote by remember { mutableStateOf(false) }
                    if (showNote && project != null) {
                        NaraSheet(
                            title = "생각 정리",
                            sheetId = "project-note:${project.projectId}",
                            onDismiss = { showNote = false },
                        ) {
                            TextButton({ showNote = false }, Modifier.testTag("project-note-close")) { Text("닫기") }
                            Column(
                                Modifier.verticalScroll(rememberScrollState()),
                                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
                            ) {
                                when {
                                    !online -> Text("연결한 뒤 다시 확인하세요.")
                                    MobileScope.fromWire(scope) != MobileScope.fromWire(host.scope) -> Text("연결 권한을 확인하세요.")
                                    else -> {
                                        WorkspaceNote(workspace.noteEditor(host, project.projectId), writable)
                                        WorkspacePromoteSection(
                                            host = host,
                                            workspace = workspace,
                                            scope = scope,
                                            online = online,
                                            promoteAvailable = snapshot.sessionsPromoteAvailable,
                                            everydaySessions = snapshot.everydaySessions,
                                        )
                                    }
                                }
                            }
                        }
                    }
                    val detailState = rememberLazyListState()
                    LaunchedEffect(kept) { if (kept != null) detailState.animateScrollToItem(0) }
                    LaunchedEffect(project?.projectId, project?.projectMode, tab) {
                        val activeProject = project ?: return@LaunchedEffect
                        val (_, pendingRedirectNotice) = resolveProjectTabAccess(activeProject.projectMode, tab)
                        if (pendingRedirectNotice != null) {
                            tab = ProjectTab.OVERVIEW
                            generalRedirectNotice = pendingRedirectNotice
                        } else if (activeProject.projectMode != ProjectMode.GENERAL) {
                            generalRedirectNotice = null
                        }
                    }
                    ScreenList(Modifier.weight(1f).testTag("project-detail-list"), state = detailState) {
                        item {
                            val backLabel = when {
                                splitProjects && start != ProjectStart.LIST -> null
                                start == ProjectStart.LIST -> "프로젝트 목록"
                                else -> "뒤로"
                            }
                            ProjectDetailHeader(
                                title = project?.name ?: "프로젝트",
                                backLabel = backLabel,
                                onBack = if (splitProjects && start != ProjectStart.LIST) null else ::back,
                                onSearch = onSearch,
                                onAllWork = onAllWork,
                                showAllWork = project?.projectMode != ProjectMode.GENERAL,
                            )
                            if (!splitProjects) connectionLine()
                        }
                        val createdPath = createdProject?.takeIf { it.first == selected }?.second
                        if (createdPath != null) {
                            item {
                                NaraNote(
                                    title = "빈 프로젝트를 만들었어요",
                                    reason = createdPath,
                                    modifier = Modifier.testTag("project-created-path-notice"),
                                )
                            }
                        }
                        if (project == null) {
                            item {
                                NaraRow(
                                    title = "프로젝트를 확인할 수 없습니다",
                                    subtitle = "목록 새로 고침",
                                    onClick = onRefresh,
                                )
                            }
                            return@ScreenList
                        }
                        val isGeneral = project.projectMode == ProjectMode.GENERAL
                        val (effectiveTab, _) = resolveProjectTabAccess(project.projectMode, tab)
                        val visibleTabs = if (isGeneral) listOf(ProjectTab.OVERVIEW, ProjectTab.BOTS) else projectTabs
                        val visibleTools = if (isGeneral) {
                            projectTools.filterNot { it == ProjectTab.RECORDS || it == ProjectTab.GIT }
                        } else {
                            projectTools
                        }
                        val active = project.activeProjectSessions()
                        val selectedTab = if (effectiveTab in projectTools) ProjectTab.OVERVIEW else effectiveTab
                        item {
                            AgentFlowSegmentedTabs(
                                visibleTabs,
                                selectedTab,
                                { it.label },
                                {
                                    tab = it
                                    managing = false
                                    generalRedirectNotice = null
                                },
                                Modifier.testTag("project-detail-chip-row"),
                            )
                            if (online && !writable) {
                                Text("읽기 전용", color = tokens.fg3)
                            }
                            if (isGeneral) {
                                generalRedirectNotice?.let { notice ->
                                    NaraNote(
                                        title = notice,
                                        modifier = Modifier.testTag("general-project-redirect-notice"),
                                    )
                                }
                            }
                            if (form == null) error?.let { NaraNote("요청 실패", reason = it, isError = true) }
                            if (form == null) kept?.let { NaraNote("보관 결과", reason = it) }
                        }
                        if (effectiveTab == ProjectTab.OVERVIEW && !isGeneral) {
                            item {
                                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u)) {
                                    listOf("열린 이슈", "열린 PR").forEach { label ->
                                        DsCard(Modifier.weight(1f).semantics { stateDescription = "정보 미제공" }) {
                                            Text(label, style = MaterialTheme.typography.labelMedium)
                                            Text("—", style = MaterialTheme.typography.titleLarge)
                                        }
                                    }
                                }
                            }
                        }
                        if (selectedTab == ProjectTab.OVERVIEW) {
                            item {
                                NaraRow(
                                    title = "프로젝트 관리",
                                    trailing = if (managing) "접기" else "펼치기",
                                    onClick = {
                                        managing = !managing
                                        if (!managing) tab = ProjectTab.OVERVIEW
                                    },
                                    modifier = Modifier.testTag("project-manage-toggle").semantics {
                                        stateDescription = if (managing) "펼침" else "접힘"
                                    },
                                    leading = {
                                        Icon(if (managing) DsIcons.ChevronUp else DsIcons.ChevronDown, null, tint = tokens.fg3)
                                    },
                                )
                                if (managing) {
                                    FlowRow(
                                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                                        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                                    ) {
                                        FilterPill("생각 정리", showNote, { showNote = true })
                                        visibleTools.forEach { tool -> FilterPill(tool.label, effectiveTab == tool, { tab = tool }) }
                                        FilterPill("프로젝트 비전", form == ProjectForm.VISION, { show(ProjectForm.VISION) })
                                    }
                                    if (effectiveTab == ProjectTab.OVERVIEW && writable) {
                                        TextButton({ apply(WorkspaceEdit.Pin(project.projectId, !project.pinned)) }, enabled = !busy) {
                                            Text(if (project.pinned) "고정 해제" else "프로젝트 고정")
                                        }
                                        TextButton({ show(ProjectForm.NAME) }, enabled = !busy) { Text("이름 변경") }
                                    }
                                }
                            }
                        }
                        when (effectiveTab) {
                            ProjectTab.OVERVIEW -> {
                                item {
                                    FlowRow {
                                        TextButton({ onRequest(project.projectId) }, enabled = writable && !busy) { Text("담당 PM에게 요청") }
                                        TextButton({ show(ProjectForm.START) }, enabled = writable && !busy) {
                                            Text(if (isGeneral) "새 대화" else "새 작업")
                                        }
                                    }
                                    if (isGeneral) {
                                        SectionLabel("활성 대화")
                                    } else {
                                        NaraRow(title = "활성 대화 ${active.size}개", onClick = { tab = ProjectTab.TASKS })
                                    }
                                }
                                if (isGeneral) {
                                    val sessions = sortProjectDetailSessions(active)
                                    if (sessions.isEmpty()) {
                                        item { Text("활성 대화가 없습니다", color = tokens.fg3) }
                                    }
                                    items(sessions, key = { it.sessionId }) { session ->
                                        DsCard {
                                            PinnedSessionListRow(
                                                title = session.displayTitle,
                                                subtitle = listOfNotNull(session.provider, session.model).joinToString(" · ").ifBlank { null },
                                                pinned = session.isPinned,
                                                pinEnabled = writable && !busy && isPinEligible(session),
                                                showPinButton = isPinEligible(session),
                                                onOpen = { onSession(session.sessionId, project.name) },
                                                onTogglePin = { togglePin(session) },
                                                onOverflow = { overflowSession = session },
                                                modifier = Modifier.testTag("project-detail-session-${session.sessionId}"),
                                            )
                                        }
                                    }
                                }
                            }
                            ProjectTab.TASKS, ProjectTab.BOTS -> {
                                val sessions = sortProjectDetailSessions(
                                    active.filter { tab != ProjectTab.BOTS || it.role == "pm" },
                                )
                                if (tab == ProjectTab.BOTS) {
                                    item {
                                        NaraRow(
                                            title = "담당 봇 목록",
                                            subtitle = "—",
                                            modifier = Modifier.semantics { stateDescription = "정보 미제공" },
                                        )
                                        SectionLabel("담당 PM 대화")
                                    }
                                } else {
                                    item { SectionLabel("활성 대화") }
                                }
                                if (sessions.isEmpty()) item { Text("활성 대화가 없습니다", color = tokens.fg3) }
                                items(sessions, key = { it.sessionId }) { session ->
                                    DsCard {
                                        PinnedSessionListRow(
                                            title = session.displayTitle,
                                            subtitle = listOfNotNull(session.provider, session.model).joinToString(" · ").ifBlank { null },
                                            pinned = session.isPinned,
                                            pinEnabled = writable && !busy && isPinEligible(session),
                                            showPinButton = isPinEligible(session),
                                            onOpen = { onSession(session.sessionId, project.name) },
                                            onTogglePin = { togglePin(session) },
                                            onOverflow = { overflowSession = session },
                                            modifier = Modifier.testTag("project-detail-session-${session.sessionId}"),
                                        )
                                    }
                                }
                                if (tab == ProjectTab.TASKS) {
                                    item { SectionLabel("변경 사항 · PR") }
                                    val evidence = snapshot.evidence.filter { it.projectId == project.projectId }
                                    if (evidence.isEmpty()) item { Text("등록된 변경 증거가 없습니다", color = tokens.fg3) }
                                    items(evidence, key = { "run:${it.runId}" }) { run ->
                                        Column {
                                            NaraRow(title = run.title, onClick = { onEvidence(run.runId) })
                                            run.stopReason?.let { AttachStopReasonText(it) }
                                        }
                                    }
                                }
                            }
                            ProjectTab.RECORDS -> item {
                                when {
                                    !online -> Text("연결한 뒤 다시 확인하세요.")
                                    MobileScope.fromWire(scope) != MobileScope.fromWire(host.scope) -> Text("연결 권한을 확인하세요.")
                                    else -> SessionRecords(
                                        host = host,
                                        project = project,
                                        workspace = workspace,
                                        checkpointsAvailable = snapshot.sessionsCheckpointsAvailable,
                                    )
                                }
                            }
                            ProjectTab.ARCHIVE -> item {
                                key(revision) {
                                    ArchiveList(
                                        host = host,
                                        project = project.projectId,
                                        workspace = workspace,
                                        writable = writable && !busy,
                                        onOpen = { onOpenArchivedSession(it, project.name) },
                                        onUnarchived = onRefresh,
                                    )
                                }
                            }
                            ProjectTab.ENV -> item {
                                SectionLabel("새 세션 기본값")
                                NaraRow(title = "기본 브랜치", subtitle = project.defaultBranch ?: "자동")
                                NaraRow(
                                    title = "기본 모델",
                                    subtitle = listOfNotNull(project.defaultProvider, project.defaultModel, project.defaultEffort)
                                        .joinToString(" · ")
                                        .ifBlank { "기본값" },
                                )
                                NaraRow(
                                    title = "실행 권한",
                                    subtitle = project.autonomy ?: "기본값",
                                    trailing = "잠김",
                                    leading = {
                                        Icon(
                                            imageVector = DsIcons.Lock,
                                            contentDescription = "잠김",
                                            tint = tokens.fg3,
                                        )
                                    },
                                    modifier = Modifier.semantics { stateDescription = "데스크톱에서만 변경" },
                                )
                                TextButton({ show(ProjectForm.ENV) }, enabled = writable && !busy) { Text("환경 편집") }
                            }
                            ProjectTab.GIT -> item {
                                NaraRow(title = "GitHub", subtitle = if (project.githubConnected) "연결됨" else "연결 안 됨")
                                TextButton({ apply(WorkspaceEdit.Git(project.projectId, false)) }, enabled = writable && !busy) {
                                    Text("원격 저장소 다시 확인")
                                }
                                if (project.githubConnected) {
                                    TextButton({ show(ProjectForm.DISCONNECT) }, enabled = writable && !busy) { Text("연결 해제") }
                                }
                            }
                        }
                    }
                }
            } else if (splitProjects && snapshot.projects.isEmpty()) {
                Box(
                    modifier = Modifier
                        .weight(1f)
                        .fillMaxHeight()
                        .background(tokens.bg)
                        .padding(horizontal = AgentFlowSpacing.s6u),
                    contentAlignment = Alignment.Center,
                ) {
                    FirstProjectEmptyGuide(
                        writable = writable,
                        busy = busy,
                        online = online,
                        authExpired = authExpired,
                        onAddProject = { show(ProjectForm.ADD) },
                        onStartWithoutProject = onStartWithoutProject,
                    )
                }
            }
        }
    }
    overflowSession?.let { targetSession ->
        val belongsToCurrentProject = project != null && targetSession.projectId == project.projectId
        SessionOverflowSheet(
            session = targetSession,
            onDismiss = { overflowSession = null },
            pinEnabled = writable && !busy,
            onTogglePin = { togglePin(targetSession) },
            onRename = if (writable && belongsToCurrentProject) {
                { show(ProjectForm.RENAME, targetSession) }
            } else {
                null
            },
            onArchive = if (writable && belongsToCurrentProject) {
                { show(ProjectForm.ARCHIVE, targetSession) }
            } else {
                null
            },
        )
    }
    val editorVisible = form?.let { it == ProjectForm.ADD || project != null } == true
    LaunchedEffect(editorVisible) {
        onFormVisibilityChange(editorVisible)
    }
    DisposableEffect(Unit) {
        onDispose { onFormVisibilityChange(false) }
    }
    form?.let { current ->
        if (current == ProjectForm.ADD || project != null) {
            val allowStarterIssues = project?.projectMode != ProjectMode.GENERAL
            ProjectEditor(
                form = current,
                project = project,
                session = target,
                writable = writable,
                busy = busy,
                error = error,
                onModels = onModels,
                loadVision = { workspace.vision(host, it) },
                onClose = { show(null) },
                submit = ::apply,
                selectedNewChatAccounts = if (writable) selectedNewChatAccounts else emptyMap(),
                authExpired = authExpired,
                onReconnect = onReconnect?.let { reconnect -> { show(null); reconnect() } },
                onLoadStarterIssues = if (allowStarterIssues) workspace::starterIssues else null,
                onRevalidateStarterIssue = if (allowStarterIssues) workspace::revalidateStarterIssue else null,
                onRefreshModels = if (canRefreshModels && !authExpired) {
                    { ids, names -> workspace.refreshProviderModels(host, ids, names) }
                } else {
                    null
                },
                onCreateEmptyProject = if (onCreateEmptyProject != null) { name -> createEmptyProject(name, null) } else null,
                projectModesAvailable = snapshot.projectModesAvailable,
                onCreateEmptyProjectWithMode = if (onCreateEmptyProjectWithMode != null) { name, mode -> createEmptyProject(name, mode) } else null,
                emptyProjectConflict = emptyConflict,
                onOpenExistingProject = ::openExistingProject,
                onEmptyNameChange = {
                    emptyConflict = null
                    error = null
                },
                busyEmptyProject = busyEmptyProject,
            )
        }
    }
}

@Composable
private fun FirstProjectEmptyGuide(
    writable: Boolean,
    busy: Boolean,
    online: Boolean,
    authExpired: Boolean,
    onAddProject: () -> Unit,
    onStartWithoutProject: (() -> Unit)? = null,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    Column(
        modifier = modifier.testTag("first-project-empty-guide"),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
    ) {
        Text(
            text = "첫 프로젝트를 추가하세요",
            style = MaterialTheme.typography.titleMedium,
            color = tokens.fg,
            textAlign = TextAlign.Center,
        )
        Text(
            text = when {
                authExpired -> "연결을 다시 확인하면 첫 프로젝트를 추가할 수 있어요."
                !online -> "컴퓨터가 연결되면 첫 프로젝트를 추가할 수 있어요."
                !writable -> "보기만 권한에서는 프로젝트를 추가할 수 없어요."
                else -> "프로젝트마다 대화와 작업이 따로 모여요."
            },
            style = MaterialTheme.typography.bodyMedium,
            color = tokens.fg3,
            textAlign = TextAlign.Center,
        )
        if (writable && !busy) {
            PrimaryActionButton(
                label = "프로젝트 추가",
                onClick = onAddProject,
                modifier = Modifier.testTag("first-project-add-btn"),
            )
            if (onStartWithoutProject != null) {
                SecondaryActionButton(
                    label = "프로젝트 없이 시작",
                    onClick = onStartWithoutProject,
                    modifier = Modifier.testTag("first-project-new-chat-btn"),
                )
            }
        }
    }
}

@Composable
internal fun ArchiveList(
    host: HostProfile,
    project: String,
    workspace: WorkspaceViewModel,
    writable: Boolean,
    onOpen: (ProjectSessionSummary) -> Unit,
    onUnarchived: () -> Unit = {},
) {
    var rows by remember { mutableStateOf(emptyList<ProjectSessionSummary>()) }
    var cursor by remember { mutableStateOf<String?>(null) }
    var next by remember { mutableStateOf<String?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var retry by remember { mutableStateOf(0) }
    var loading by remember { mutableStateOf(true) }
    var restoringId by remember { mutableStateOf<String?>(null) }
    var unarchiveNotice by remember { mutableStateOf<String?>(null) }
    var unarchiveError by remember { mutableStateOf<Pair<String, String>?>(null) }
    val coroutine = rememberCoroutineScope()
    LaunchedEffect(cursor, retry) {
        loading = true
        error = null
        workspace.archive(host, project, cursor).onSuccess {
            rows = (rows + it.records).distinctBy { row -> row.sessionId }
            next = it.cursor
        }.onFailure { error = it.message }
        loading = false
    }
    fun unarchive(session: ProjectSessionSummary) {
        if (!writable || restoringId != null) return
        restoringId = session.sessionId
        unarchiveNotice = null
        unarchiveError = null
        coroutine.launch {
            try {
                workspace.apply(host, WorkspaceEdit.Archive(session.sessionId, restore = true))
                    .onSuccess {
                        rows = rows.filterNot { row -> row.sessionId == session.sessionId }
                        onUnarchived()
                        val queued = workspace.queuedSummary(host, session.sessionId)
                        unarchiveNotice = unarchiveNoticeText(session.title, queued)
                    }
                    .onFailure { failure ->
                        unarchiveError = session.sessionId to (failure.message ?: "보관을 해제하지 못했어요.")
                    }
            } finally {
                restoringId = null
            }
        }
    }
    ArchiveListContent(
        rows = rows,
        loading = loading,
        error = error,
        hasMore = next != null,
        writable = writable,
        restoringId = restoringId,
        unarchiveNotice = unarchiveNotice,
        unarchiveError = unarchiveError,
        onOpen = onOpen,
        onUnarchive = ::unarchive,
        onRetry = { retry++ },
        onLoadMore = { cursor = next },
    )
}

internal fun unarchiveNoticeText(title: String, queued: Result<QueuedSummary>): String =
    queued.fold(
        onSuccess = { summary ->
            when {
                summary.total <= 0 -> "$title 대화의 보관을 해제했어요."
                summary.held >= summary.total ->
                    "$title 대화의 보관을 해제했어요. 기다리는 말 ${summary.total}개는 휴대폰 권한이 바뀌어 멈춰 있어요. 컴퓨터에서 보내거나 지워 주세요."
                summary.held > 0 ->
                    "$title 대화의 보관을 해제했어요. 기다리는 말 ${summary.total}개는 자동으로 보내지 않아요. 이 중 ${summary.held}개는 휴대폰 권한이 바뀌어 멈춰 있어 컴퓨터에서 보내거나 지워 주세요."
                else ->
                    "$title 대화의 보관을 해제했어요. 기다리는 말 ${summary.total}개는 자동으로 보내지 않아요. 대화에서 하나씩 보내거나 취소할 수 있어요."
            }
        },
        onFailure = {
            "$title 대화의 보관을 해제했어요. 기다리는 말이 있는지 확인하지 못했어요."
        },
    )

@Composable
internal fun ArchiveListContent(
    rows: List<ProjectSessionSummary>,
    loading: Boolean,
    error: String?,
    hasMore: Boolean,
    writable: Boolean,
    restoringId: String?,
    unarchiveNotice: String?,
    unarchiveError: Pair<String, String>?,
    onOpen: (ProjectSessionSummary) -> Unit,
    onUnarchive: (ProjectSessionSummary) -> Unit,
    onRetry: () -> Unit,
    onLoadMore: () -> Unit,
) {
    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
        unarchiveNotice?.let { notice ->
            NaraNote(
                title = "보관을 해제했어요",
                reason = notice,
                modifier = Modifier.testTag("archive-unarchive-notice"),
            )
        }
        rows.forEach { session ->
            val isRestoring = restoringId == session.sessionId
            val rowError = unarchiveError?.takeIf { it.first == session.sessionId }?.second
            DsCard(Modifier.testTag("archive-row-${session.sessionId}")) {
                NaraRow(
                    title = session.displayTitle,
                    subtitle = "보관됨",
                    onClick = { onOpen(session) },
                )
                rowError?.let { reason ->
                    NaraNote(
                        title = "보관을 해제하지 못했어요",
                        reason = reason,
                        isError = true,
                        modifier = Modifier.testTag("archive-unarchive-error-${session.sessionId}"),
                    )
                }
                Row(Modifier.horizontalScroll(rememberScrollState())) {
                    TextButton(
                        onClick = { onOpen(session) },
                        modifier = Modifier.testTag("archive-open-${session.sessionId}"),
                    ) {
                        Text("열기")
                    }
                    if (writable) {
                        TextButton(
                            onClick = { onUnarchive(session) },
                            enabled = restoringId == null,
                            modifier = Modifier.testTag("archive-unarchive-${session.sessionId}"),
                        ) {
                            Text(if (isRestoring) "처리 중" else "보관 해제")
                        }
                    }
                }
            }
        }
        when {
            loading -> Text("보관함을 불러오는 중")
            error != null -> NaraRow(title = error.orEmpty(), subtitle = "다시 시도", onClick = onRetry, state = NaraLoadState.FAILED)
            hasMore -> TextButton(onLoadMore) { Text("더 보기") }
            rows.isEmpty() -> Text("보관된 대화가 없습니다")
        }
    }
}

private const val PROJECTLESS_FILTER_ID = "__projectless__"
private val SEARCH_WAITING_STATUSES = setOf("waiting", "needs_you", "waiting_approval")

@Composable
internal fun TranscriptSearchScreen(
    host: HostProfile,
    projects: List<RegisteredProject>,
    workspace: WorkspaceViewModel,
    onBack: () -> Unit,
    onSession: (String, String) -> Unit,
    modifier: Modifier = Modifier,
    initialQuery: String = "",
    projectlessSessions: List<ProjectSessionSummary> = emptyList(),
    notifications: List<NotificationEntry> = emptyList(),
    approvals: List<BotApprovalItem> = emptyList(),
    lastReadEpochMs: Long = 0L,
    nowMs: Long = System.currentTimeMillis(),
    onHit: (sessionId: String, projectName: String, itemId: String) -> Unit = { id, name, _ -> onSession(id, name) },
) {
    val tokens = AgentFlowTokens.colors
    val providerDirectory = LocalProviderDirectory.current
    val focusManager = LocalFocusManager.current
    var query by rememberSaveable(initialQuery) { mutableStateOf(initialQuery) }
    var projectId by rememberSaveable { mutableStateOf<String?>(null) }
    var provider by rememberSaveable { mutableStateOf<String?>(null) }
    var statusFilter by rememberSaveable { mutableStateOf(ConversationFilter.ALL) }
    var ownerOnly by rememberSaveable { mutableStateOf(false) }
    var includeArchived by rememberSaveable { mutableStateOf(true) }
    var filterSheetOpen by rememberSaveable { mutableStateOf(false) }
    val focusRequester = remember { FocusRequester() }
    LaunchedEffect(Unit) {
        runCatching { focusRequester.requestFocus() }
    }
    val term = query.trim()
    val projectLabels = remember(projects) { disambiguatedProjectLabels(projects) }
    val sessions = remember(projects, projectlessSessions, projectId, projectLabels) {
        buildMap {
            if (projectId != PROJECTLESS_FILTER_ID) {
                projects.forEach { p ->
                    if (projectId == null || p.projectId == projectId) {
                        val projectLabel = projectLabels[p.projectId] ?: p.name
                        p.sessions.forEach { s ->
                            val badge = if (s.projectId.isBlank()) {
                                if (s.role.equals("orchestrator", ignoreCase = true)) "총괄" else "일반"
                            } else {
                                projectLabel
                            }
                            put(s.sessionId, badge to s)
                        }
                    }
                }
            }
            if (projectId == null || projectId == PROJECTLESS_FILTER_ID) {
                projectlessSessions.forEach { s ->
                    if (s.sessionId !in this) {
                        val badge = if (s.role.equals("orchestrator", ignoreCase = true)) "총괄" else "일반"
                        put(s.sessionId, badge to s)
                    }
                }
            }
        }
    }
    val openNeedIds = remember(notifications) {
        notifications
            .filter { it.isOpen && it.cardState == CardState.NEEDS_YOU && !it.sessionId.isNullOrBlank() }
            .mapTo(mutableSetOf()) { it.sessionId.orEmpty() }
    }
    val approvalRuns = remember(approvals) {
        approvals
            .filter { it.runId.isNotBlank() && it.cardState == CardState.NEEDS_YOU }
            .mapTo(mutableSetOf()) { it.runId }
    }
    val unreadIds = remember(notifications, lastReadEpochMs) {
        notifications
            .filter { !it.sessionId.isNullOrBlank() && NotificationProjection.isUnread(it, lastReadEpochMs) }
            .mapTo(mutableSetOf()) { it.sessionId.orEmpty() }
    }
    fun matchesStatus(session: ProjectSessionSummary): Boolean = when (statusFilter) {
        ConversationFilter.ALL -> true
        ConversationFilter.RUNNING -> session.isActiveTurn
        ConversationFilter.WAITING -> session.sessionId in openNeedIds ||
            session.afRun?.let { it in approvalRuns } == true ||
            session.linkedCardState == CardState.NEEDS_YOU ||
            session.status.trim().lowercase() in SEARCH_WAITING_STATUSES
        ConversationFilter.UNREAD -> session.sessionId in unreadIds
    }
    val providers = remember(projects, projectlessSessions, provider) {
        buildList {
            projects.forEach { p -> p.sessions.forEach { s -> s.provider?.let(::add) } }
            projectlessSessions.forEach { s -> s.provider?.let(::add) }
            provider?.let(::add)
        }.distinct()
    }
    val remoteProjectId = projectId?.takeUnless { it == PROJECTLESS_FILTER_ID }
    val remoteSpeaker = if (ownerOnly) "owner" else null
    val remoteIncludeArchived = if (includeArchived) null else false
    var result by remember(term, remoteProjectId, remoteSpeaker, remoteIncludeArchived) { mutableStateOf<WorkspacePage<TranscriptHit>?>(null) }
    var cursor by remember(term, remoteProjectId, remoteSpeaker, remoteIncludeArchived) { mutableStateOf<String?>(null) }
    var error by remember(term, remoteProjectId, remoteSpeaker, remoteIncludeArchived) { mutableStateOf<String?>(null) }
    var retry by remember { mutableStateOf(0) }
    var loading by remember(term, remoteProjectId, remoteSpeaker, remoteIncludeArchived) { mutableStateOf(false) }
    LaunchedEffect(term, remoteProjectId, remoteSpeaker, remoteIncludeArchived, cursor, retry) {
        if (term.isEmpty()) return@LaunchedEffect
        error = null
        loading = true
        if (cursor == null) delay(250)
        workspace.search(
            host = host,
            query = term,
            project = remoteProjectId,
            cursor = cursor,
            speaker = remoteSpeaker,
            includeArchived = remoteIncludeArchived,
        ).onSuccess { page ->
            result = WorkspacePage((result?.records.orEmpty() + page.records).distinctBy { it.sessionId to it.itemId }, page.cursor)
        }.onFailure { error = it.message }
        loading = false
    }
    val titles = remember(sessions, term, provider, statusFilter, ownerOnly, includeArchived, openNeedIds, approvalRuns, unreadIds) {
        if (ownerOnly) {
            emptyList()
        } else {
            sessions.values
                .filter { (name, s) ->
                    !s.isEmptyInternalOrchestrator &&
                        (includeArchived || !s.isArchived) &&
                        (provider == null || s.provider == provider) &&
                        matchesStatus(s) &&
                        (term.isBlank() || s.displayTitle.contains(term, true) || name.contains(term, true))
                }
                .distinctBy { it.second.sessionId }
                .sortedByDescending { it.second.updatedAtEpochMs }
        }
    }
    val knownActiveSessionIds = remember(projects, projectlessSessions) {
        buildSet {
            projects.forEach { p -> p.sessions.forEach { s -> if (!s.isArchived) add(s.sessionId) } }
            projectlessSessions.forEach { s -> if (!s.isArchived) add(s.sessionId) }
        }
    }
    val hits = remember(sessions, knownActiveSessionIds, projectId, result, provider, statusFilter, includeArchived, openNeedIds, approvalRuns, unreadIds) {
        filterTranscriptSearchHits(
            hits = result?.records.orEmpty(),
            sessions = sessions,
            includeArchived = includeArchived,
            provider = provider,
            statusFilter = statusFilter,
            matchesStatus = ::matchesStatus,
            allowUnknownAsArchived = projectId != PROJECTLESS_FILTER_ID,
            knownActiveSessionIds = knownActiveSessionIds,
        )
    }
    val hasActiveFilter = statusFilter != ConversationFilter.ALL ||
        projectId != null ||
        provider != null ||
        ownerOnly ||
        !includeArchived
    val hasProjectless = remember(projectlessSessions, projects) {
        projectlessSessions.isNotEmpty() || projects.any { p -> p.sessions.any { it.projectId.isBlank() } }
    }

    Column(
        modifier = modifier
            .fillMaxSize()
            .background(tokens.bg)
            .statusBarsPadding()
            .imePadding()
            .navigationBarsPadding(),
    ) {
        var searchFocused by remember { mutableStateOf(false) }
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = NaraTouchMetrics.touchTarget)
                .padding(horizontal = AgentFlowSpacing.s2u)
                .testTag("mobile-search-bar"),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
        ) {
            IconButton(
                onClick = onBack,
                modifier = Modifier.size(AgentFlowComponentSize.controlMd).testTag("mobile-search-back"),
            ) {
                Icon(
                    imageVector = DsIcons.Back,
                    contentDescription = "뒤로",
                    tint = tokens.fg,
                    modifier = Modifier.size(AgentFlowComponentSize.iconLg),
                )
            }
            val pillShape = RoundedCornerShape(AgentFlowRadius.pill)
            Row(
                modifier = Modifier
                    .weight(1f)
                    .heightIn(min = 44.dp)
                    .clip(pillShape)
                    .background(if (searchFocused) tokens.s2 else tokens.s1, pillShape)
                    .padding(horizontal = AgentFlowSpacing.s3u),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                Icon(
                    imageVector = DsIcons.Search,
                    contentDescription = null,
                    tint = tokens.fg3,
                    modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                )
                Box(modifier = Modifier.weight(1f), contentAlignment = Alignment.CenterStart) {
                    if (query.isEmpty()) {
                        Text(
                            text = "검색",
                            style = MaterialTheme.typography.bodyMedium,
                            color = tokens.fg3,
                            maxLines = 1,
                        )
                    }
                    BasicTextField(
                        value = query,
                        onValueChange = { query = it },
                        singleLine = true,
                        textStyle = MaterialTheme.typography.bodyMedium.copy(color = tokens.fg),
                        cursorBrush = SolidColor(tokens.fg),
                        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                        keyboardActions = KeyboardActions(onSearch = { focusManager.clearFocus() }),
                        modifier = Modifier
                            .fillMaxWidth()
                            .focusRequester(focusRequester)
                            .onFocusChanged { searchFocused = it.isFocused }
                            .semantics { contentDescription = "검색" }
                            .testTag("mobile-search-input"),
                    )
                }
                if (query.isNotEmpty()) {
                    Box(
                        modifier = Modifier
                            .size(AgentFlowSpacing.s6u)
                            .clip(CircleShape)
                            .clickable(role = Role.Button, onClickLabel = "검색어 지우기") { query = "" },
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(
                            imageVector = DsIcons.Close,
                            contentDescription = "검색어 지우기",
                            tint = tokens.fg3,
                            modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                        )
                    }
                }
            }
            Box(
                modifier = Modifier
                    .size(AgentFlowComponentSize.controlMd)
                    .clip(CircleShape)
                    .background(if (filterSheetOpen) tokens.s2 else tokens.bg, CircleShape)
                    .clickable(role = Role.Button, onClickLabel = "필터") { filterSheetOpen = true }
                    .testTag("mobile-search-filter-button"),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = DsIcons.Filter,
                    contentDescription = "필터",
                    tint = if (hasActiveFilter) tokens.fg else tokens.fg2,
                    modifier = Modifier.size(AgentFlowComponentSize.iconLg),
                )
                if (hasActiveFilter) {
                    Box(
                        modifier = Modifier
                            .align(Alignment.TopEnd)
                            .padding(top = AgentFlowSpacing.s2_5u, end = AgentFlowSpacing.s2_5u)
                            .size(6.dp)
                            .clip(CircleShape)
                            .background(tokens.accent)
                            .testTag("mobile-search-filter-dot"),
                    )
                }
            }
        }
        LazyColumn(
            modifier = Modifier.weight(1f).fillMaxWidth().testTag("mobile-search-results"),
            contentPadding = PaddingValues(vertical = AgentFlowSpacing.s2u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
        ) {
            items(titles, key = { "title:${it.second.sessionId}" }) { (name, session) ->
                SearchSessionRow(
                    projectBadge = name,
                    title = session.displayTitle,
                    snippet = null,
                    session = session,
                    isWaiting = session.sessionId in openNeedIds ||
                        session.afRun?.let { it in approvalRuns } == true ||
                        session.linkedCardState == CardState.NEEDS_YOU ||
                        session.status.trim().lowercase() in SEARCH_WAITING_STATUSES,
                    providerDisplayName = session.provider?.let(providerDirectory::nameOf).orEmpty(),
                    nowMs = nowMs,
                    combineTitleForHit = false,
                    onClick = { onSession(session.sessionId, name) },
                )
            }
            items(hits, key = { "hit:${it.sessionId}:${it.itemId}" }) { hit ->
                val entry = sessions[hit.sessionId]
                val name = entry?.first ?: "보관됨"
                val session = entry?.second
                val rowSession = session ?: ProjectSessionSummary(
                    sessionId = hit.sessionId,
                    projectId = "",
                    title = "보관된 대화",
                    status = "archived",
                    archivedAt = "archived",
                )
                SearchSessionRow(
                    projectBadge = name,
                    title = rowSession.displayTitle,
                    snippet = hit.snippet,
                    session = rowSession,
                    isWaiting = session != null && (
                        session.sessionId in openNeedIds ||
                            session.afRun?.let { it in approvalRuns } == true ||
                            session.linkedCardState == CardState.NEEDS_YOU ||
                            session.status.trim().lowercase() in SEARCH_WAITING_STATUSES
                        ),
                    providerDisplayName = session?.provider?.let(providerDirectory::nameOf).orEmpty(),
                    nowMs = nowMs,
                    combineTitleForHit = true,
                    onClick = { onHit(hit.sessionId, name, hit.itemId) },
                )
            }
            item {
                when {
                    loading -> Text(
                        "검색 중",
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg3,
                        modifier = Modifier.padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s3u),
                    )
                    error != null -> NaraRow(
                        title = error.orEmpty(),
                        subtitle = "다시 시도",
                        onClick = { retry++ },
                        state = NaraLoadState.FAILED,
                        modifier = Modifier.padding(horizontal = AgentFlowSpacing.s4u),
                    )
                    result?.cursor != null -> TextButton(
                        onClick = { cursor = result?.cursor },
                        modifier = Modifier.padding(horizontal = AgentFlowSpacing.s3u),
                    ) { Text("더 보기") }
                    titles.isEmpty() && hits.isEmpty() && (term.isEmpty() || result != null) -> Text(
                        "검색 결과가 없습니다",
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg3,
                        modifier = Modifier.padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s4u),
                    )
                }
            }
        }
    }

    if (filterSheetOpen) {
        NaraSheet(
            title = "필터",
            sheetId = "mobile-search-filters",
            onDismiss = { filterSheetOpen = false },
            headerActions = {
                if (hasActiveFilter) {
                    TextButton(onClick = {
                        statusFilter = ConversationFilter.ALL
                        projectId = null
                        provider = null
                        ownerOnly = false
                        includeArchived = true
                    }) {
                        Text("초기화", color = tokens.fg2)
                    }
                }
            },
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .verticalScroll(rememberScrollState())
                    .padding(bottom = AgentFlowSpacing.s2u),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                SectionLabel("범위")
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                ) {
                    FilterPill(
                        label = "내 지시만",
                        selected = ownerOnly,
                        onClick = { ownerOnly = !ownerOnly },
                    )
                    FilterPill(
                        label = "보관됨 포함",
                        selected = includeArchived,
                        onClick = { includeArchived = !includeArchived },
                    )
                }
                SectionLabel("상태")
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                ) {
                    ConversationFilter.entries.forEach { entry ->
                        FilterPill(entry.label, statusFilter == entry, { statusFilter = entry })
                    }
                }
                SectionLabel("프로젝트")
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                ) {
                    FilterPill("모든 프로젝트", projectId == null, { projectId = null })
                    if (hasProjectless) {
                        FilterPill("일반 · 총괄", projectId == PROJECTLESS_FILTER_ID, { projectId = PROJECTLESS_FILTER_ID })
                    }
                    projects.forEach { p ->
                        FilterPill(projectLabels[p.projectId] ?: p.name, projectId == p.projectId, { projectId = p.projectId })
                    }
                }
                if (providers.isNotEmpty()) {
                    SectionLabel("프로바이더")
                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                    ) {
                        FilterPill("전체", provider == null, { provider = null })
                        providers.forEach { name ->
                            FilterPill(providerDirectory.nameOf(name), provider == name, { provider = name })
                        }
                    }
                }
            }
        }
    }
}

internal fun filterTranscriptSearchHits(
    hits: List<TranscriptHit>,
    sessions: Map<String, Pair<String, ProjectSessionSummary>>,
    includeArchived: Boolean,
    provider: String?,
    statusFilter: ConversationFilter,
    matchesStatus: (ProjectSessionSummary) -> Boolean,
    allowUnknownAsArchived: Boolean = true,
    knownActiveSessionIds: Set<String> = emptySet(),
): List<TranscriptHit> = hits.filter { hit ->
    val session = sessions[hit.sessionId]?.second
    if (session != null) {
        (includeArchived || !session.isArchived) &&
            (provider == null || session.provider == provider) &&
            matchesStatus(session)
    } else {
        allowUnknownAsArchived &&
            hit.sessionId !in knownActiveSessionIds &&
            includeArchived &&
            provider == null &&
            statusFilter == ConversationFilter.ALL
    }
}

@Composable
private fun SearchSessionRow(
    projectBadge: String,
    title: String,
    snippet: String?,
    session: ProjectSessionSummary,
    isWaiting: Boolean,
    providerDisplayName: String,
    nowMs: Long,
    combineTitleForHit: Boolean,
    onClick: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val statusText = when {
        session.isArchived -> "보관됨"
        isWaiting -> "답 기다림"
        session.isActiveTurn -> "진행 중"
        session.updatedAtEpochMs > 0L -> UiFormat.relativeAgo(nowMs, session.updatedAtEpochMs)
        else -> ""
    }
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clickable(role = Role.Button, onClick = onClick),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = NaraTouchMetrics.touchTarget + AgentFlowSpacing.s2u)
                .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s3u),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
        ) {
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
            ) {
                if (combineTitleForHit) {
                    Text(
                        text = buildAnnotatedString {
                            withStyle(SpanStyle(color = tokens.fg3, fontWeight = FontWeight.Medium)) {
                                append(projectBadge)
                                append(" · ")
                            }
                            withStyle(SpanStyle(color = tokens.fg, fontWeight = FontWeight.SemiBold)) {
                                append(title)
                            }
                        },
                        style = MaterialTheme.typography.bodyMedium,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                } else {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                    ) {
                        Box(
                            modifier = Modifier
                                .clip(RoundedCornerShape(AgentFlowRadius.sm))
                                .background(tokens.s2)
                                .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s0_5u),
                        ) {
                            Text(
                                text = projectBadge,
                                style = MaterialTheme.typography.labelMedium,
                                color = tokens.fg2,
                                maxLines = 1,
                                softWrap = false,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                    Text(
                        text = title,
                        style = MaterialTheme.typography.bodyMedium.copy(fontWeight = FontWeight.Medium),
                        color = tokens.fg,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                if (!snippet.isNullOrBlank()) {
                    Text(
                        text = snippet,
                        style = MaterialTheme.typography.labelMedium,
                        color = tokens.fg3,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            if (statusText.isNotEmpty() || session.isPinned) {
                Column(
                    horizontalAlignment = Alignment.End,
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                ) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                    ) {
                        if (session.isPinned) {
                            Icon(
                                imageVector = DsIcons.PinFilled,
                                contentDescription = "고정됨",
                                tint = tokens.fg3,
                                modifier = Modifier.size(AgentFlowComponentSize.iconSm).testTag("search-pin-badge-${session.sessionId}"),
                            )
                        }
                        if (statusText.isNotEmpty()) {
                            Text(
                                text = statusText,
                                style = MaterialTheme.typography.labelMedium,
                                color = if (isWaiting) tokens.needs else if (session.isActiveTurn) tokens.running else tokens.fg3,
                                maxLines = 1,
                                softWrap = false,
                            )
                        }
                    }
                }
            }
            val rawProvider = session.provider.orEmpty()
            if (rawProvider.isNotBlank() || providerDisplayName.isNotBlank()) {
                ProviderBrandBadge(
                    providerId = rawProvider,
                    displayName = providerDisplayName.ifBlank { rawProvider },
                    size = 20.dp,
                    showTile = false,
                )
            }
        }
    }
}
