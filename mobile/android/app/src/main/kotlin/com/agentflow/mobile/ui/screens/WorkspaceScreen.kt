package com.agentflow.mobile.ui.screens

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.platform.testTag
import com.agentflow.mobile.core.designsystem.components.AgentFlowSegmentedTabs
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.designsystem.components.BackHeader
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.FilterPill
import com.agentflow.mobile.core.designsystem.components.AgentFlowModalBottomSheet
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.ScreenTitle
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.SettingsRow
import com.agentflow.mobile.core.designsystem.theme.AgentFlowProjectMetrics
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.model.ProviderFailoverSlice
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.PermissionLevel
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.WorkTaskBoard
import com.agentflow.mobile.core.model.WorkTaskStatus
import com.agentflow.mobile.domain.repository.TasksNotStoppedException
import com.agentflow.mobile.domain.repository.TranscriptHit
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.domain.repository.WorkspacePage
import com.agentflow.mobile.navigation.ProjectStart
import com.agentflow.mobile.navigation.WAITS_FOR_SEND
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.ui.components.NavigationGroupRow
import com.agentflow.mobile.ui.components.ScreenList
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

private enum class ProjectList(val label: String) { ALL("전체"), RECENT("최근"), PINNED("고정") }
private enum class ProjectTab(val label: String) {
    OVERVIEW("개요"), TASKS("이슈 · PR"), BOTS("담당 봇"),
    RECORDS("Git · 터미널"), ARCHIVE("보관함"), ENV("환경 설정"), GIT("연결"),
}
private val projectTabs = listOf(ProjectTab.OVERVIEW, ProjectTab.TASKS, ProjectTab.BOTS)
private val projectTools = ProjectTab.entries.filterNot { it in projectTabs }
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
    onEvidence: (String) -> Unit,
    onModels: suspend (String) -> Result<List<ChatModelOption>>,
    modifier: Modifier = Modifier,
    start: ProjectStart = ProjectStart.LIST,
    onBack: () -> Unit,
    onOpenDrawer: (ProjectDrawer) -> Unit,
    onAllWork: () -> Unit,
    selectedNewChatAccounts: Map<ProviderId, String> = emptyMap(),
    accountSlices: List<ProviderFailoverSlice> = emptyList(),
    holdNewChatAccounts: () -> (String?) -> Unit = { {} },
    onAddProjectAf: (suspend (String) -> Result<String>)? = null,
    loadWorkTasks: suspend (HostProfile, String) -> Result<WorkTaskBoard?> = { _, _ -> Result.success(null) },
    waits: (String) -> Boolean = { false },
) {
    val writable = online && MobileScope.isMobileOwner(host.scope) && MobileScope.isMobileOwner(scope)
    var tab by rememberSaveable { mutableStateOf(ProjectTab.OVERVIEW) }
    var managing by rememberSaveable { mutableStateOf(false) }
    var showTools by rememberSaveable { mutableStateOf(false) }
    var filter by rememberSaveable { mutableStateOf(ProjectList.ALL) }
    var query by rememberSaveable { mutableStateOf("") }
    var pins by remember(host.id) { mutableStateOf(workspace.pins(host)) }
    var form by remember { mutableStateOf<ProjectForm?>(null) }
    var target by remember { mutableStateOf<ProjectSessionSummary?>(null) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var archiveStep by remember(host.id) { mutableStateOf<ArchiveStep?>(null) }
    var reading by remember(host.id) { mutableStateOf<Any?>(null) }
    var revision by remember { mutableStateOf(0) }
    var kept by remember(host.id, selected) { mutableStateOf<String?>(null) }
    var restored by remember(host.id) { mutableStateOf<ProjectSessionSummary?>(null) }
    val coroutine = rememberCoroutineScope()
    val project = snapshot.projects.find { it.projectId == selected }
    fun open(id: String?) {
        onSelectProject(id)
        tab = ProjectTab.OVERVIEW
        managing = false
        error = null
        restored = null
    }
    fun show(next: ProjectForm?, session: ProjectSessionSummary? = null) {
        target = session
        form = next
        archiveStep = null
        reading = null
        error = null
        restored = null
    }
    suspend fun openTasks(session: String) = openTasksOf(
        snapshot.workTasksAvailable, snapshot.projects.flatMap { it.allSessions }, session,
    ) { loadWorkTasks(host, it) }
    fun apply(change: WorkspaceEdit, restoring: ProjectSessionSummary? = null) {
        if (busy || !writable) return
        busy = true
        reading = null
        error = null
        kept = null
        restored = null
        val accountUsed = holdNewChatAccounts()
        coroutine.launch {
            try {
                if (change is WorkspaceEdit.Archive && !change.restore && change.openTasks == null) {
                    val found = openTasks(change.session)
                    if (found.getOrNull()?.isEmpty() != true) {
                        show(null)
                        archiveStep = ArchiveStep.Ask(change.session, emptyList()).read(found)
                        return@launch
                    }
                }
                val result = if (change is WorkspaceEdit.Add && onAddProjectAf != null) {
                    onAddProjectAf(change.path)
                } else {
                    workspace.apply(host, change) { kept = it.folder?.let(::keptFolderNotice) }
                }
                result.onSuccess { id ->
                    val asked = archiveStep as? ArchiveStep.Ask
                    show(null)
                    restored = restoring
                    revision++
                    onRefresh()
                    when (change) {
                        is WorkspaceEdit.Add -> { query = ""; filter = ProjectList.ALL; open(id) }
                        is WorkspaceEdit.Start -> {
                            accountUsed(change.provider)
                            onSession(id, project?.name.orEmpty())
                        }
                        is WorkspaceEdit.Archive -> archiveStep = change.openTasks?.let { asked?.finished(it) }
                        else -> Unit
                    }
                }.onFailure {
                    if (it is TasksNotStoppedException && change is WorkspaceEdit.Archive) {
                        val left = openTasks(change.session).map { tasks -> tasks.filter { task -> task.status != WorkTaskStatus.PAUSED } }
                        archiveStep = ArchiveStep.Ask(change.session, emptyList(), notStopped = it.openCount).read(left)
                    } else {
                        error = it.message
                    }
                }
            } finally {
                busy = false
            }
        }
    }
    fun rereadTasks(ask: ArchiveStep.Ask) {
        if (busy || reading != null) return
        val token = Any()
        reading = token
        error = null
        coroutine.launch {
            val found = openTasks(ask.session)
            if (reading !== token) return@launch
            reading = null
            if (found.getOrNull()?.isEmpty() == true) {
                val session = snapshot.projects.flatMap { it.allSessions }.find { it.sessionId == ask.session }
                show(session?.let { ProjectForm.ARCHIVE }, session)
            } else {
                archiveStep = ask.read(
                    if (ask.notStopped == null) found else found.map { tasks -> tasks.filter { it.status != WorkTaskStatus.PAUSED } },
                )
            }
        }
    }
    fun back() {
        if (selected == null) onBack() else open(null)
    }
    BackHandler(selected != null, onBack = ::back)
    val projects = remember(snapshot.projects, query, filter, pins) {
        val term = query.trim()
        val matched = snapshot.projects.map { p -> p to p.activeProjectSessions() }.filter { (p, sessions) ->
            p.name.contains(term, true) || sessions.any { it.title.contains(term, true) }
        }
        when (filter) {
            ProjectList.ALL -> matched.sortedByDescending { it.first.pinned }
            ProjectList.RECENT -> matched.filter { it.second.isNotEmpty() }.sortedByDescending { it.second.maxOf { session -> session.updatedAtEpochMs } }
            ProjectList.PINNED -> matched.filter { (p, sessions) -> p.pinned || sessions.any { it.sessionId in pins } }
        }
    }
    val groups = remember(snapshot.projects, snapshot.notifications, snapshot.toolApprovalWaits, query, start) {
        if (start == ProjectStart.LIST) {
            conversationGroups(snapshot.projects, snapshot.notifications, query, snapshot.toolApprovalWaits)
        } else {
            emptyMap()
        }
    }
    Box(modifier.fillMaxSize()) {
        Row(Modifier.fillMaxSize()) {
            if (splitProjects || selected == null) {
                ScreenList(
                    if (splitProjects) Modifier.width(AgentFlowProjectMetrics.listWidth) else Modifier.weight(1f),
                    spacing = androidx.compose.ui.unit.Dp.Hairline,
                ) {
                    item {
                        if (start == ProjectStart.LIST) ProjectListHeader(onOpenDrawer)
                        else BackHeader(onBack = ::back, title = start.title, subtitle = "${snapshot.projects.size}개")
                        SearchInput("프로젝트 · 대화 이름 검색", query, { query = it })
                        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                            TextButton(onSearch) { Text("전체 대화 검색") }
                            TextButton(
                                onClick = { showTools = !showTools },
                                modifier = Modifier.semantics { stateDescription = if (showTools) "펼쳐짐" else "접힘" },
                            ) {
                                Text(if (filter == ProjectList.ALL) "필터 및 작업" else "필터 · ${filter.label}")
                            }
                        }
                        if (showTools) {
                            WorkspaceChoices(ProjectList.entries, filter, { it.label }, { filter = it })
                            Row(Modifier.horizontalScroll(rememberScrollState())) {
                                TextButton({ show(ProjectForm.ADD) }, enabled = writable && !busy) { Text("프로젝트 추가") }
                                TextButton(onAllWork) { Text("전체 작업 · PR") }
                            }
                        }
                        if (!online) TextButton(onRefresh) { Text("연결 오류 · 다시 시도") }
                    }
                    conversationGroupItems(groups) { onSession(it.session.sessionId, it.project.name) }
                    item { SectionLabel("프로젝트 ${projects.size}개", Modifier.padding(vertical = AgentFlowSpacing.s2u)) }
                    if (projects.isEmpty()) item { Text(if (snapshot.projects.isEmpty()) "등록된 프로젝트가 없습니다" else "검색 결과가 없습니다") }
                    itemsIndexed(projects, key = { _, entry -> entry.first.projectId }) { index, (p, sessions) ->
                        NavigationGroupRow(
                            title = p.name,
                            subtitle = "${if (p.pinned) "고정 · " else ""}대화 ${sessions.size}개 · ${p.defaultModel ?: "기본 모델"}",
                            icon = DsIcons.Folder,
                            index = index,
                            count = projects.size,
                            isCurrent = selected == p.projectId,
                            modifier = Modifier.testTag("project-${p.projectId}"),
                            onClick = {
                                open(p.projectId)
                                if ((start == ProjectStart.NEW_CHAT || start == ProjectStart.TASK) && writable && !busy) show(ProjectForm.START)
                            },
                        )
                    }
                }
            }
            if (selected != null) {
                key(host, scope, selected, online) {
                    var showNote by remember { mutableStateOf(false) }
                    if (showNote && project != null) {
                        @OptIn(ExperimentalMaterial3Api::class)
                        AgentFlowModalBottomSheet(onDismissRequest = { showNote = false }) {
                            TextButton({ showNote = false }, Modifier.testTag("project-note-close")) { Text("닫기") }
                            Column(Modifier.verticalScroll(rememberScrollState())) {
                                when {
                                    !online -> Text("연결한 뒤 다시 확인하세요.")
                                    MobileScope.fromWire(scope) != MobileScope.fromWire(host.scope) -> Text("연결 권한을 확인하세요.")
                                    else -> WorkspaceNote(workspace.noteEditor(host, project.projectId), writable)
                                }
                            }
                        }
                    }
                    val detailState = rememberLazyListState()
                    LaunchedEffect(kept) { if (kept != null) detailState.animateScrollToItem(0) }
                    LaunchedEffect(error) { if (error != null && form == null) detailState.animateScrollToItem(0) }
                    ScreenList(Modifier.weight(1f).testTag("project-detail-list"), state = detailState) {
                        item {
                            ProjectDetailHeader(
                                onBack = if (splitProjects && start != ProjectStart.LIST) null else ::back,
                                onSearch = onSearch,
                                onAllWork = onAllWork,
                            )
                        }
                        if (project == null) {
                            item { SettingsRow("프로젝트를 확인할 수 없습니다", subtitle = "목록 새로 고침", onClick = onRefresh) }
                            return@ScreenList
                        }
                        val active = project.activeProjectSessions()
                        val selectedTab = if (tab in projectTools) ProjectTab.OVERVIEW else tab
                        item {
                            ScreenTitle(project.name)
                            AgentFlowSegmentedTabs(projectTabs, selectedTab, { it.label }, {
                                tab = it
                                managing = false
                            }, Modifier.testTag("project-detail-chip-row"))
                            if (!online) TextButton(onRefresh) { Text("연결 오류 · 다시 시도") }
                            else if (!writable) Text("읽기 전용")
                            if (form == null) error?.let { NoticeBox("요청 실패", it) }
                            if (form == null) kept?.let { NoticeBox("보관 결과", it, tone = NoticeTone.WARN, icon = DsIcons.Folder) }
                        }
                        if (tab == ProjectTab.OVERVIEW) {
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
                                SettingsRow(
                                    "프로젝트 관리",
                                    Modifier.testTag("project-manage-toggle").semantics { stateDescription = if (managing) "펼침" else "접힘" },
                                    onClick = {
                                        managing = !managing
                                        if (!managing) tab = ProjectTab.OVERVIEW
                                    },
                                    trailing = { Icon(if (managing) DsIcons.ChevronUp else DsIcons.ChevronDown, null) },
                                )
                                if (managing) {
                                    FlowRow(
                                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                                        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                                    ) {
                                        FilterPill("생각 정리", showNote, { showNote = true })
                                        projectTools.forEach { tool -> FilterPill(tool.label, tab == tool, { tab = tool }) }
                                        FilterPill("프로젝트 비전", form == ProjectForm.VISION, { show(ProjectForm.VISION) })
                                    }
                                    if (tab == ProjectTab.OVERVIEW && writable) {
                                        TextButton({ apply(WorkspaceEdit.Pin(project.projectId, !project.pinned)) }, enabled = !busy) {
                                            Text(if (project.pinned) "고정 해제" else "프로젝트 고정")
                                        }
                                        TextButton({ show(ProjectForm.NAME) }, enabled = !busy) { Text("이름 변경") }
                                    }
                                }
                            }
                        }
                        when (tab) {
                            ProjectTab.OVERVIEW -> item {
                                FlowRow {
                                    TextButton(
                                        { onRequest(project.projectId) },
                                        enabled = writable && !busy && !waits(project.projectId),
                                    ) { Text("담당 PM에게 요청") }
                                    TextButton({ show(ProjectForm.START) }, enabled = writable && !busy) { Text("새 작업") }
                                    if (waits(project.projectId)) {
                                        Text(
                                            WAITS_FOR_SEND,
                                            modifier = Modifier.fillMaxWidth(),
                                            style = MaterialTheme.typography.bodyMedium,
                                            color = AgentFlowTokens.colors.fg2,
                                        )
                                    }
                                }
                                SettingsRow("활성 대화 ${active.size}개", onClick = { tab = ProjectTab.TASKS })
                            }
                            ProjectTab.TASKS, ProjectTab.BOTS -> {
                                val sessions = active.filter { tab != ProjectTab.BOTS || it.role == "pm" }.sortedByDescending { it.sessionId in pins }
                                if (tab == ProjectTab.BOTS) {
                                    item {
                                        SettingsRow("담당 봇 목록", subtitle = "—", modifier = Modifier.semantics { stateDescription = "정보 미제공" })
                                        SectionLabel("담당 PM 대화")
                                    }
                                } else item { SectionLabel("활성 대화") }
                                if (sessions.isEmpty()) item { Text("활성 대화가 없습니다") }
                                items(sessions, key = { it.sessionId }) { session ->
                                    val pinned = session.sessionId in pins
                                    DsCard {
                                        SettingsRow(session.title, subtitle = listOfNotNull(session.provider, session.model, session.statusLabelKo).joinToString(" · "),
                                            onClick = { onSession(session.sessionId, project.name) })
                                        Row(Modifier.horizontalScroll(rememberScrollState())) {
                                            TextButton({ pins = workspace.pin(host, session.sessionId, !pinned) }) { Text(if (pinned) "고정 해제" else "이 기기에 고정") }
                                            if (writable) {
                                                TextButton({ show(ProjectForm.RENAME, session) }, enabled = !busy) { Text("이름 변경") }
                                                TextButton({ show(ProjectForm.ARCHIVE, session) }, enabled = !busy) { Text("보관") }
                                            }
                                        }
                                    }
                                }
                                if (tab == ProjectTab.TASKS) {
                                    item { SectionLabel("변경 사항 · PR") }
                                    val evidence = snapshot.evidence.filter { it.projectId == project.projectId }
                                    if (evidence.isEmpty()) item { Text("등록된 변경 증거가 없습니다") }
                                    items(evidence, key = { "run:${it.runId}" }) { run ->
                                        Column {
                                            SettingsRow(run.title, onClick = { onEvidence(run.runId) })
                                            run.stopReason?.let { AttachStopReasonText(it) }
                                        }
                                    }
                                }
                            }
                            ProjectTab.RECORDS -> item {
                                when {
                                    !online -> Text("연결한 뒤 다시 확인하세요.")
                                    MobileScope.fromWire(scope) != MobileScope.fromWire(host.scope) -> Text("연결 권한을 확인하세요.")
                                    else -> SessionRecords(host, project, workspace)
                                }
                            }
                            ProjectTab.ARCHIVE -> item {
                                restored?.takeIf { it.projectId == project.projectId }?.let {
                                    NoticeBox("보관을 해제했어요", "${it.title} 대화를 되돌렸어요. 대화 목록에서 열 수 있어요.")
                                }
                                key(revision) {
                                    ArchiveList(
                                        host = host,
                                        project = project.projectId,
                                        workspace = workspace,
                                        blockedReason = when {
                                            writable -> null
                                            !online -> "연결이 끊겨 보관을 해제할 수 없어요."
                                            else -> "이 기기는 보기만 할 수 있어요. 보관을 해제하려면 승인·검토 권한으로 다시 연결해 주세요."
                                        },
                                        busy = busy,
                                        open = { onSession(it.sessionId, project.name) },
                                        restore = { apply(WorkspaceEdit.Archive(it.sessionId, restore = true), restoring = it) },
                                    )
                                }
                            }
                            ProjectTab.ENV -> item {
                                SectionLabel("새 세션 기본값")
                                SettingsRow("기본 브랜치", subtitle = project.defaultBranch ?: "자동")
                                SettingsRow("기본 모델", subtitle = listOfNotNull(project.defaultProvider, project.defaultModel, project.defaultEffort).joinToString(" · ").ifBlank { "기본값" })
                                SettingsRow("실행 권한", subtitle = PermissionLevel.labelKo(project.autonomy) ?: "기본값", locked = true)
                                TextButton({ show(ProjectForm.ENV) }, enabled = writable && !busy) { Text("환경 편집") }
                            }
                            ProjectTab.GIT -> item {
                                SettingsRow("GitHub", subtitle = if (project.githubConnected) "연결됨" else "연결 안 됨")
                                TextButton({ apply(WorkspaceEdit.Git(project.projectId, false)) }, enabled = writable && !busy) { Text("원격 저장소 다시 확인") }
                                if (project.githubConnected) TextButton({ show(ProjectForm.DISCONNECT) }, enabled = writable && !busy) { Text("연결 해제") }
                            }
                        }
                    }
                }
            }
        }
    }
    val step = archiveStep
    if (step != null) {
        ArchiveTasksSheet(
            step = step,
            blockedReason = when {
                writable -> null
                !online -> "연결이 끊겨 보관할 수 없어요."
                else -> "이 기기는 보기만 할 수 있어요. 보관하려면 승인·검토 권한으로 다시 연결해 주세요."
            },
            busy = busy,
            rereading = reading != null,
            error = error,
            onChoose = { ask, choice -> apply(WorkspaceEdit.Archive(ask.session, restore = false, openTasks = choice)) },
            onReload = ::rereadTasks,
            onOpenArchive = {
                show(null)
                tab = ProjectTab.ARCHIVE
                managing = true
            },
            onClose = { show(null) },
        )
    } else form?.let { current ->
        if (current == ProjectForm.ADD || project != null) {
            ProjectEditor(
                current,
                project,
                target,
                writable,
                busy,
                error,
                onModels,
                loadVision = { workspace.vision(host, it) },
                onClose = { show(null) },
                submit = ::apply,
                selectedNewChatAccounts = if (writable) selectedNewChatAccounts else emptyMap(),
                accountSlices = accountSlices,
            )
        }
    }
}

@Composable
private fun ArchiveList(
    host: HostProfile,
    project: String,
    workspace: WorkspaceViewModel,
    blockedReason: String?,
    busy: Boolean,
    open: (ProjectSessionSummary) -> Unit,
    restore: (ProjectSessionSummary) -> Unit,
) {
    var rows by remember { mutableStateOf(emptyList<ProjectSessionSummary>()) }
    var cursor by remember { mutableStateOf<String?>(null) }
    var next by remember { mutableStateOf<String?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var retry by remember { mutableStateOf(0) }
    var loading by remember { mutableStateOf(true) }
    LaunchedEffect(cursor, retry) {
        loading = true
        error = null
        workspace.archive(host, project, cursor).onSuccess {
            rows = (rows + it.records).distinctBy { row -> row.sessionId }
            next = it.cursor
        }.onFailure { error = it.message }
        loading = false
    }
    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
        rows.forEach { session ->
            DsCard {
                SettingsRow(session.title, subtitle = "보관됨")
                Row {
                    TextButton({ open(session) }, Modifier.testTag("archived-open-${session.sessionId}")) { Text("열기") }
                    TextButton(
                        { restore(session) },
                        Modifier.testTag("archived-restore-${session.sessionId}"),
                        enabled = blockedReason == null && !busy,
                    ) { Text("보관 해제") }
                }
            }
        }
        if (rows.isNotEmpty()) blockedReason?.let { Text(it) }
        when {
            loading -> Text("보관함을 불러오는 중")
            error != null -> SettingsRow(error.orEmpty(), subtitle = "다시 시도", onClick = { retry++ })
            next != null -> TextButton({ cursor = next }) { Text("더 보기") }
            rows.isEmpty() -> Text("보관된 대화가 없습니다")
        }
    }
}

@Composable
internal fun TranscriptSearchScreen(
    host: HostProfile,
    projects: List<RegisteredProject>,
    workspace: WorkspaceViewModel,
    onBack: () -> Unit,
    onSession: (String, String) -> Unit,
    modifier: Modifier = Modifier,
) {
    var query by rememberSaveable { mutableStateOf("") }
    var projectId by rememberSaveable { mutableStateOf<String?>(null) }
    var provider by rememberSaveable { mutableStateOf<String?>(null) }
    var picking by rememberSaveable { mutableStateOf(false) }
    if (picking) {
        BackHandler { picking = false }
        ProjectTargetList(
            projects = projects,
            selectedId = projectId,
            onSelect = { projectId = it; picking = false },
            onDismiss = { picking = false },
            modifier = modifier.fillMaxSize(),
            title = "검색할 프로젝트",
            allProjectsLabel = "모든 프로젝트",
        )
        return
    }
    val term = query.trim()
    val sessions = remember(projects, projectId) {
        buildMap {
            projects.forEach { p ->
                if (projectId == null || p.projectId == projectId) p.allSessions.forEach { put(it.sessionId, p.name to it) }
            }
        }
    }
    val providers = remember(sessions) { sessions.values.mapNotNull { it.second.provider }.distinct() }
    var result by remember(term, projectId) { mutableStateOf<WorkspacePage<TranscriptHit>?>(null) }
    var cursor by remember(term, projectId) { mutableStateOf<String?>(null) }
    var error by remember(term, projectId) { mutableStateOf<String?>(null) }
    var retry by remember { mutableStateOf(0) }
    var loading by remember(term, projectId) { mutableStateOf(false) }
    LaunchedEffect(term, projectId, cursor, retry) {
        if (term.isEmpty()) return@LaunchedEffect
        error = null
        loading = true
        if (cursor == null) delay(250)
        workspace.search(host, term, projectId, cursor).onSuccess { page ->
            result = WorkspacePage((result?.records.orEmpty() + page.records).distinctBy { it.sessionId to it.itemId }, page.cursor)
        }.onFailure { error = it.message }
        loading = false
    }
    val titles = remember(sessions, term, provider) {
        if (term.isBlank()) emptyList() else sessions.values.filter { (_, s) -> (provider == null || s.provider == provider) && s.title.contains(term, true) }
    }
    val hits = remember(sessions, result, provider) {
        result?.records.orEmpty().filter { hit -> sessions[hit.sessionId]?.second?.let { provider == null || it.provider == provider } == true }
    }
    ScreenList(modifier) {
        item {
            BackHeader(onBack = onBack, label = "뒤로")
            ScreenTitle("전체 대화 검색")
            SearchInput("제목 또는 대화 내용", query, { query = it })
            TextButton({ picking = true }) { Text(projects.find { it.projectId == projectId }?.name ?: "모든 프로젝트") }
            Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u)) {
                FilterPill("전체", provider == null, { provider = null })
                providers.forEach { name -> FilterPill(name, provider == name, { provider = name }) }
            }
        }
        items(titles, key = { "title:${it.second.sessionId}" }) { (name, session) ->
            SettingsRow(session.title, subtitle = name, onClick = { onSession(session.sessionId, name) })
        }
        items(hits, key = { "hit:${it.sessionId}:${it.itemId}" }) { hit ->
            val (name, session) = sessions.getValue(hit.sessionId)
            SettingsRow("$name · ${session.title}", subtitle = hit.snippet, onClick = { onSession(session.sessionId, name) })
        }
        item {
            when {
                loading -> Text("검색 중")
                error != null -> SettingsRow(error.orEmpty(), subtitle = "다시 시도", onClick = { retry++ })
                result?.cursor != null -> TextButton({ cursor = result?.cursor }) { Text("더 보기") }
                result != null && titles.isEmpty() && hits.isEmpty() -> Text("검색 결과가 없습니다")
            }
        }
    }
}
