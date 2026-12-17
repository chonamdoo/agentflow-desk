package com.agentflow.mobile.ui.screens

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.rememberScrollState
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
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.BackHeader
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.FilterPill
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.ScreenTitle
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.SettingsRow
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.domain.repository.TranscriptHit
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.domain.repository.WorkspacePage
import com.agentflow.mobile.navigation.MobileShortcut
import com.agentflow.mobile.ui.components.AgentFlowTopBar
import com.agentflow.mobile.ui.components.ScreenList
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

private enum class ProjectList(val label: String) { ALL("전체"), RECENT("최근"), PINNED("고정") }
private enum class ProjectTab(val label: String) { OVERVIEW("개요"), TASKS("작업 · PR"), ARCHIVE("보관함"), ENV("환경 설정"), GIT("Git · 터미널"), PM("담당 PM") }
internal enum class ProjectForm(val label: String) {
    ADD("프로젝트 추가"), NAME("프로젝트 이름 변경"), START("새 작업"), RENAME("대화 이름 변경"),
    ARCHIVE("대화 보관"), RESTORE("대화 복원"), ENV("프로젝트 환경"), DISCONNECT("GitHub 연결 해제"), VISION("프로젝트 비전"),
}

@Composable
internal fun WorkspaceScreen(
    host: HostProfile,
    snapshot: DeskSnapshot,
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
    shortcut: MobileShortcut? = null,
    onBackToHome: () -> Unit = {},
    allWork: @Composable () -> Unit,
) {
    val writable = online && MobileScope.isMobileOwner(host.scope) && MobileScope.isMobileOwner(scope)
    var all by rememberSaveable { mutableStateOf(false) }
    var selected by rememberSaveable { mutableStateOf<String?>(null) }
    var tab by rememberSaveable { mutableStateOf(ProjectTab.OVERVIEW) }
    var filter by rememberSaveable { mutableStateOf(ProjectList.ALL) }
    var query by rememberSaveable { mutableStateOf("") }
    var pins by remember(host.id) { mutableStateOf(workspace.pins(host)) }
    var form by remember { mutableStateOf<ProjectForm?>(null) }
    var target by remember { mutableStateOf<ProjectSessionSummary?>(null) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var revision by remember { mutableStateOf(0) }
    val coroutine = rememberCoroutineScope()
    val project = snapshot.projects.find { it.projectId == selected }
    fun open(id: String?) {
        selected = id
        tab = if (shortcut == MobileShortcut.DIFF) ProjectTab.GIT else ProjectTab.OVERVIEW
        if (id != null && writable && !busy && (shortcut == MobileShortcut.CHAT || shortcut == MobileShortcut.TASK)) {
            form = ProjectForm.START
        }
        error = null
    }
    fun show(next: ProjectForm?, session: ProjectSessionSummary? = null) {
        target = session
        form = next
        error = null
    }
    fun apply(change: WorkspaceEdit) {
        if (busy || !writable) return
        busy = true
        error = null
        coroutine.launch {
            try {
                workspace.apply(host, change).onSuccess { id ->
                    show(null)
                    revision++
                    onRefresh()
                    when (change) {
                        is WorkspaceEdit.Add -> { query = ""; filter = ProjectList.ALL; open(id) }
                        is WorkspaceEdit.Start -> onSession(id, project?.name.orEmpty())
                        else -> Unit
                    }
                }.onFailure { error = it.message }
            } finally {
                busy = false
            }
        }
    }
    BackHandler(all || selected != null) { if (all) all = false else open(null) }
    if (all) {
        Column(modifier.fillMaxSize()) {
            BackHeader({ all = false }, label = "프로젝트")
            Box(Modifier.weight(1f)) { allWork() }
        }
        return
    }
    if (shortcut == MobileShortcut.RECENT) {
        val recent = remember(snapshot.projects) {
            snapshot.projects.flatMap { project ->
                project.sessions.filter { it.projectId == project.projectId && !it.isArchived }
                    .map { session -> project to session }
            }.sortedByDescending { it.second.updatedAtEpochMs }
        }
        ScreenList(modifier) {
            item { BackHeader(onBack = onBackToHome, label = "홈") }
            item { ScreenTitle(shortcut.label) }
            if (recent.isEmpty()) item { Text("최근 대화가 없습니다.") }
            items(recent, key = { it.second.sessionId }) { (project, session) ->
                SettingsRow(session.title, subtitle = project.name, onClick = { onSession(session.sessionId, project.name) })
            }
        }
        return
    }
    val projects = remember(snapshot.projects, query, filter, pins) {
        val term = query.trim()
        val matched = snapshot.projects.filter { p ->
            p.name.contains(term, true) || p.sessions.any { it.title.contains(term, true) }
        }
        when (filter) {
            ProjectList.ALL -> matched.sortedByDescending { it.pinned }
            ProjectList.RECENT -> matched.filter { it.sessions.isNotEmpty() }.sortedByDescending { it.sessions.first().updatedAtEpochMs }
            ProjectList.PINNED -> matched.filter { p -> p.pinned || p.sessions.any { it.sessionId in pins } }
        }
    }
    BoxWithConstraints(modifier.fillMaxSize()) {
        val wide = maxWidth >= 720.dp
        Row(Modifier.fillMaxSize()) {
            if (wide || selected == null) {
                ScreenList(if (wide) Modifier.width(320.dp) else Modifier.weight(1f)) {
                    item {
                        if (shortcut == null) AgentFlowTopBar(title = "프로젝트", subtitle = "${snapshot.projects.size}개")
                        else {
                            BackHeader(onBack = onBackToHome, label = "홈")
                            ScreenTitle(shortcut.label, subtitle = "프로젝트를 선택하세요.")
                            if (!writable && shortcut != MobileShortcut.DIFF) Text("읽기 전용입니다. 시작하려면 쓰기 권한이 필요합니다.")
                        }
                        SearchInput("프로젝트 · 대화 이름 검색", query, { query = it })
                        Row(Modifier.horizontalScroll(rememberScrollState())) {
                            TextButton(onSearch) { Text("전체 대화 검색") }
                            TextButton({ show(ProjectForm.ADD) }, enabled = writable && !busy) { Text("프로젝트 추가") }
                        }
                        SettingsRow("전체 작업 · PR", subtitle = "변경 증거와 세션 복구", onClick = { all = true })
                        Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                            ProjectList.entries.forEach { mode -> FilterPill(mode.label, filter == mode, { filter = mode }) }
                        }
                    }
                    if (!online) item { TextButton(onRefresh) { Text("연결 오류 · 다시 시도") } }
                    if (projects.isEmpty()) item { Text(if (snapshot.projects.isEmpty()) "등록된 프로젝트가 없습니다" else "검색 결과가 없습니다") }
                    items(projects, key = { it.projectId }) { p ->
                        DsCard(onClick = { open(p.projectId) }, modifier = Modifier.testTag("project-${p.projectId}")) {
                            Text(p.name)
                            Text("${if (p.pinned) "고정 · " else ""}대화 ${p.sessions.size}개 · ${p.defaultModel ?: "기본 모델"}")
                        }
                    }
                }
            }
            if (selected != null) {
                key(selected) {
                    ScreenList(Modifier.weight(1f)) {
                        item { BackHeader(onBack = { open(null) }, label = "프로젝트 목록") }
                        if (project == null) {
                            item { SettingsRow("프로젝트를 확인할 수 없습니다", subtitle = "목록 새로 고침", onClick = onRefresh) }
                            return@ScreenList
                        }
                        item {
                            ScreenTitle(project.name)
                            if (!online) TextButton(onRefresh) { Text("연결 오류 · 다시 시도") }
                            else if (!writable) Text("읽기 전용")
                            Row(Modifier.horizontalScroll(rememberScrollState())) {
                                TextButton({ onRequest(project.projectId) }, enabled = writable && !busy) { Text("담당 PM에게 요청") }
                                TextButton({ show(ProjectForm.START) }, enabled = writable && !busy) { Text("새 작업") }
                            }
                            val chipScroll = rememberScrollState()
                            val tokens = AgentFlowTokens.colors
                            Box(modifier = Modifier.fillMaxWidth().height(IntrinsicSize.Min)) {
                                Row(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .horizontalScroll(chipScroll)
                                        .padding(end = AgentFlowSpacing.s6u)
                                        .testTag("project-detail-chip-row"),
                                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                                ) {
                                    val margin = with(LocalDensity.current) { AgentFlowSpacing.s6u.toPx() }
                                    ProjectTab.entries.forEach { page ->
                                        val requester = remember { BringIntoViewRequester() }
                                        var size by remember { mutableStateOf(IntSize.Zero) }
                                        val active = tab == page
                                        FilterPill(
                                            page.label, active, { tab = page },
                                            Modifier.bringIntoViewRequester(requester).onSizeChanged { size = it },
                                        )
                                        if (active) {
                                            LaunchedEffect(size, margin, chipScroll.viewportSize) {
                                                if (size.width > 0 && chipScroll.viewportSize > 0) {
                                                    requester.bringIntoView(Rect(-margin, 0f, size.width + margin, size.height.toFloat()))
                                                }
                                            }
                                        }
                                    }
                                }
                                if (chipScroll.canScrollForward) {
                                    Box(
                                        modifier = Modifier
                                            .align(Alignment.CenterEnd)
                                            .width(AgentFlowSpacing.s6u)
                                            .fillMaxHeight()
                                            .background(Brush.horizontalGradient(listOf(Color.Transparent, tokens.bg)))
                                            .testTag("project-detail-chip-fade"),
                                    )
                                }
                            }
                            if (form == null) error?.let { NoticeBox("요청 실패", it) }
                        }
                        when (tab) {
                            ProjectTab.OVERVIEW -> {
                                item {
                                    SettingsRow("활성 대화 ${project.sessions.size}개", onClick = { tab = ProjectTab.TASKS })
                                    SettingsRow("보관함", onClick = { tab = ProjectTab.ARCHIVE })
                                    SettingsRow("프로젝트 비전", onClick = { show(ProjectForm.VISION) })
                                    ProjectNote(host, project)
                                    SettingsRow("Git · 터미널", subtitle = "Git 상태와 터미널 기록", onClick = { tab = ProjectTab.GIT })
                                    if (writable) {
                                        TextButton({ apply(WorkspaceEdit.Pin(project.projectId, !project.pinned)) }, enabled = !busy) {
                                            Text(if (project.pinned) "고정 해제" else "프로젝트 고정")
                                        }
                                        TextButton({ show(ProjectForm.NAME) }, enabled = !busy) { Text("이름 변경") }
                                    }
                                }
                            }
                            ProjectTab.TASKS, ProjectTab.PM -> {
                                val sessions = project.sessions.filter { tab != ProjectTab.PM || it.role == "pm" }.sortedByDescending { it.sessionId in pins }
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
                                    items(evidence, key = { "run:${it.runId}" }) { run -> SettingsRow(run.title, onClick = { onEvidence(run.runId) }) }
                                }
                            }
                            ProjectTab.ARCHIVE -> item {
                                key(revision) {
                                    ArchiveList(host, project.projectId, workspace, writable && !busy) { show(ProjectForm.RESTORE, it) }
                                }
                            }
                            ProjectTab.ENV -> item {
                                SectionLabel("새 세션 기본값")
                                SettingsRow("기본 브랜치", subtitle = project.defaultBranch ?: "자동")
                                SettingsRow("기본 모델", subtitle = listOfNotNull(project.defaultProvider, project.defaultModel, project.defaultEffort).joinToString(" · ").ifBlank { "기본값" })
                                SettingsRow("실행 권한", subtitle = project.autonomy ?: "기본값", locked = true)
                                TextButton({ show(ProjectForm.ENV) }, enabled = writable && !busy) { Text("환경 편집") }
                            }
                            ProjectTab.GIT -> item {
                                key(host, project.projectId) { GitTerminal(host, project, workspace) }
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
    form?.let { current ->
        if (current == ProjectForm.ADD || project != null) {
            ProjectEditor(current, project, target, writable, busy, error, onModels,
                loadVision = { workspace.vision(host, it) }, onClose = { show(null) }, submit = ::apply,
                title = if (current == ProjectForm.START && shortcut == MobileShortcut.CHAT) shortcut.label else current.label,
            )
        }
    }
}

@Composable
private fun ArchiveList(host: HostProfile, project: String, workspace: WorkspaceViewModel, writable: Boolean, restore: (ProjectSessionSummary) -> Unit) {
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
    Column {
        rows.forEach { session ->
            SettingsRow(session.title, subtitle = "보관됨", trailing = {
                TextButton({ restore(session) }, enabled = writable) { Text("복원") }
            })
        }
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
        ProjectTargetList(projects, projectId, { projectId = it; picking = false }, { picking = false }, modifier.fillMaxSize())
        return
    }
    val term = query.trim()
    val sessions = remember(projects, projectId) {
        buildMap {
            projects.forEach { p ->
                if (projectId == null || p.projectId == projectId) p.sessions.forEach { put(it.sessionId, p.name to it) }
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
