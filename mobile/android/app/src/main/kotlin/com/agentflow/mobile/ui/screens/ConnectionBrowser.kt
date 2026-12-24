package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.FlowRow
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.saveable.listSaver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import java.text.DateFormat
import java.time.Instant
import java.util.Date
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.components.ChoiceStrip
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.ScreenTitle
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.SettingsActionRow
import com.agentflow.mobile.core.designsystem.components.SettingsRow
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.ConnectorHealthSummary
import com.agentflow.mobile.core.model.ExternalConnectorKind
import com.agentflow.mobile.core.model.ExternalConnectorState
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.domain.repository.CatalogTool
import com.agentflow.mobile.domain.repository.ChannelTicket
import com.agentflow.mobile.domain.repository.InstalledTool
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

internal enum class ServiceGroup(val title: String) { ALL("전체"), MCP("MCP 도구"), MAIL("메일 · 메신저"), SOCIAL("소셜") }

internal data class ServiceEntry(
    val title: String,
    val group: ServiceGroup,
    val tool: CatalogTool? = null,
    val install: InstalledTool? = null,
    val account: ConnectorHealthSummary? = null,
    val kind: ExternalConnectorKind? = null,
) {
    val key = account?.let { "account:" + it.id } ?: install?.let { "install:" + it.id } ?: tool?.let { "tool:" + it.id } ?: "kind:" + kind?.name
    val attention = install?.tested == false || account?.state in listOf(ExternalConnectorState.ERROR, ExternalConnectorState.RECONNECTING, ExternalConnectorState.PAUSED)
    val active = (install?.enabled == true && install.tested == true) || account?.state == ExternalConnectorState.CONNECTED
    val status = when {
        account != null -> account.state.labelKo
        install == null -> if (tool == null) "미연결" else "미설치"
        !install.enabled -> "사용 중지"
        install.tested == false -> "검사 실패"
        install.tested == true -> "설치됨 · 검사 통과"
        else -> "설치됨 · 검사 전"
    }
    val detail = tool?.summary ?: account?.transportLabelKo ?: when (group) {
        ServiceGroup.SOCIAL -> "게시 전 소유자 승인"
        ServiceGroup.MAIL -> "발송 전 소유자 승인"
        else -> "설치한 도구"
    }
}

internal fun serviceEntries(
    tools: List<CatalogTool>,
    installs: List<InstalledTool>?,
    accounts: List<ConnectorHealthSummary>?,
): List<ServiceEntry> = buildList {
    if (accounts != null) ExternalConnectorKind.entries.forEach { kind ->
        val group = when (kind) {
            ExternalConnectorKind.X, ExternalConnectorKind.THREADS, ExternalConnectorKind.LINKEDIN -> ServiceGroup.SOCIAL
            else -> ServiceGroup.MAIL
        }
        val matches = accounts.filter { it.kind == kind }
        if (matches.isEmpty()) add(ServiceEntry(kind.labelKo, group, kind = kind))
        matches.forEach { add(ServiceEntry(kind.labelKo + " · " + it.label, group, account = it, kind = kind)) }
    }
    installs?.forEach { install ->
        add(ServiceEntry(install.title, ServiceGroup.MCP, tools.firstOrNull { it.id == install.catalogId }, install))
    }
    if (installs != null) tools.filterNot { tool -> installs.any { it.catalogId == tool.id } }.forEach {
        add(ServiceEntry(it.title, ServiceGroup.MCP, tool = it))
    }
}

internal val managementFilter = DirectoryFilter(state = "등록됨")

internal data class DirectoryFilter(
    val query: String = "",
    val group: ServiceGroup = ServiceGroup.ALL,
    val state: String = "모든 상태",
    val source: String = "모든 출처",
    val order: String = "추천순",
) {
    fun apply(all: List<ServiceEntry>): List<ServiceEntry> {
        val matches = all.filter { entry ->
            (group == ServiceGroup.ALL || group == entry.group) &&
                listOfNotNull(entry.title, entry.tool?.publisher, entry.tool?.id, entry.account?.accountLabel).any { it.contains(query.trim(), true) } &&
                when (state) {
                    "등록됨" -> entry.install != null || entry.account != null
                    "사용 중" -> entry.active
                    "조치 필요" -> entry.attention
                    "미연결" -> entry.install == null && (entry.account == null || entry.account.state == ExternalConnectorState.DISCONNECTED)
                    "설치됨" -> entry.install != null
                    else -> true
                } && when (source) {
                    "직접 추가" -> entry.install != null && entry.install.catalogId.isBlank()
                    "카탈로그" -> entry.tool != null
                    else -> true
                }
        }
        return when (order) {
            "이름순" -> matches.sortedBy { it.title.lowercase() }
            "상태순" -> matches.sortedBy { when {
                it.attention -> 0
                it.active -> 1
                it.install != null -> 2
                else -> 3
            } }
            else -> matches.sortedByDescending { it.active }
        }
    }
}

@Composable
internal fun <T> ChoiceMenu(values: List<T>, title: String, label: (T) -> String, category: String = "선택", modifier: Modifier = Modifier, field: Boolean = false, select: (T) -> Unit) {
    var open by remember { mutableStateOf(false) }
    Column {
        TextButton({ open = true }, modifier.semantics {
            contentDescription = "$category, $title"
            role = Role.DropdownList
        }) {
            Text(
                if (field) title else "$title ▾",
                (if (field) Modifier.weight(1f) else Modifier).clearAndSetSemantics { },
                style = if (field) MaterialTheme.typography.bodyMedium else MaterialTheme.typography.labelLarge,
                color = AgentFlowTokens.colors.fg,
            )
            if (field) Icon(DsIcons.ChevronDown, null, tint = AgentFlowTokens.colors.fg2)
        }
        DropdownMenu(open, { open = false }) {
            values.forEach { item ->
                DropdownMenuItem({ ConnectionLabel(label(item)) }, { open = false; select(item) })
            }
        }
    }
}

internal fun connectionFailure(error: Throwable?) = error?.message?.takeIf { it.isNotBlank() } ?: "불러오지 못했습니다."

private val filterSaver = listSaver<DirectoryFilter, String>(
    save = { listOf(it.query, it.group.name, it.state, it.source, it.order) },
    restore = { DirectoryFilter(it[0], ServiceGroup.valueOf(it[1]), it[2], it[3], it[4]) },
)

@Composable
private fun ConnectionLabel(value: String) {
    Text(value, color = AgentFlowTokens.colors.fg2, style = MaterialTheme.typography.bodyMedium)
}

@Composable
internal fun ConnectionBrowser(
    host: HostProfile,
    workspace: WorkspaceViewModel,
    projects: List<RegisteredProject>,
    bots: List<BotSummary>,
    pair: () -> Unit,
    devices: () -> Unit,
    close: () -> Unit,
    modifier: Modifier,
    onCloseSettings: (() -> Unit)? = null,
    initialTab: String = "목록",
    onReconnectExpired: (() -> Unit)? = null,
) {
    var tab by rememberSaveable(initialTab) { mutableStateOf(initialTab) }
    var filter by rememberSaveable(host.id, stateSaver = filterSaver) { mutableStateOf(DirectoryFilter()) }
    var selected by rememberSaveable(host.id) { mutableStateOf<String?>(null) }
    var manual by rememberSaveable(host.id) { mutableStateOf(false) }
    var refresh by remember(host, workspace) { mutableStateOf(0) }
    var pairingsRefresh by remember(host, workspace) { mutableStateOf(0) }
    var tools by remember(host, workspace, refresh) { mutableStateOf<Result<List<CatalogTool>>?>(null) }
    var installs by remember(host, workspace, refresh) { mutableStateOf<Result<List<InstalledTool>>?>(null) }
    var accounts by remember(host, workspace, refresh) { mutableStateOf<Result<List<ConnectorHealthSummary>>?>(null) }
    var tickets by remember(host, workspace, refresh) { mutableStateOf<Result<List<ChannelTicket>>?>(null) }
    var pairingsState by remember(host, workspace) {
        mutableStateOf<ChannelPairingsLoadState>(ChannelPairingsLoadState.Loading)
    }
    val latestHost by rememberUpdatedState(host)
    val latestWorkspace by rememberUpdatedState(workspace)
    val latestTab by rememberUpdatedState(tab)
    LaunchedEffect(host, workspace, refresh) {
        launch { accounts = workspace.connectors(host) }
        launch { tools = workspace.catalog(host) }
        launch { installs = workspace.installs(host) }
    }
    LaunchedEffect(host, workspace, refresh, tab) {
        if (tab == "승인 티켓") tickets = workspace.tickets(host)
    }
    LaunchedEffect(host, workspace, tab, refresh, pairingsRefresh) {
        if (tab != "페어링") {
            pairingsState = ChannelPairingsLoadState.Loading
            return@LaunchedEffect
        }
        pairingsState = ChannelPairingsLoadState.Loading
        val result = workspace.channelPairings(host)
        if (!isActive ||
            latestHost != host ||
            latestWorkspace !== workspace ||
            latestTab != "페어링"
        ) {
            return@LaunchedEffect
        }
        pairingsState = result.fold(
            onSuccess = { ChannelPairingsLoadState.Loaded(it) },
            onFailure = { ChannelPairingsLoadState.Error(classifyChannelPairingError(it)) },
        )
    }
    val entries = remember(accounts, tools, installs) {
        serviceEntries(tools?.getOrNull().orEmpty(), installs?.getOrNull(), accounts?.getOrNull())
    }
    val detail = entries.firstOrNull { it.key == selected }
    LaunchedEffect(entries, selected, tools, accounts, installs) {
        if (detail == null && tools != null && accounts != null && installs != null) selected = null
    }
    if (detail != null) {
        ConnectionDetail(detail, projects, bots, { selected = null }, modifier, onCloseSettings)
        return
    }
    if (manual) {
        BackHandler { manual = false }
        SettingsLayerList(onCloseSettings, modifier, { manual = false }, backLabel = if (tab == "목록") "연결 · 채널" else "연결 탐색") {
            item { ScreenTitle("MCP 직접 추가") }
            item { NoticeBox("데스크톱에서 추가하세요", "연결 · 채널에서 MCP 추가를 선택하세요. 이름, 실행 명령 또는 서버 주소를 입력한 뒤 권한과 사용할 봇을 확인하세요.") }
            item { SecondaryActionButton("설치 목록 새로 고침", { manual = false; tab = "탐색"; filter = DirectoryFilter(group = ServiceGroup.MCP); refresh++ }) }
        }
        return
    }
    if (tab == "목록") {
        fun explore(newFilter: DirectoryFilter) {
            filter = newFilter
            tab = "탐색"
        }
        SettingsLayerList(onCloseSettings, modifier, close, onReconnectExpired = onReconnectExpired) {
            item {
                Column(Modifier.padding(horizontal = AgentFlowSpacing.s1u)) {
                    ScreenTitle(
                        "MCP · 소셜 연결",
                        modifier = Modifier.padding(top = AgentFlowSpacing.s2_5u),
                        subtitle = "설치한 도구, 채널과 연결 권한",
                    )
                    SettingsActionRow("사용 중인 연결", "설치한 MCP 도구와 연결한 계정", "관리", { explore(managementFilter) })
                    SettingsActionRow("MCP 도구", "서버 설치와 봇별 권한", "도구 찾기", { explore(DirectoryFilter(group = ServiceGroup.MCP)) })
                    SettingsActionRow("메일 · 메신저", "수신과 답장 승인", "채널 찾기", { explore(DirectoryFilter(group = ServiceGroup.MAIL)) })
                    SettingsActionRow("소셜", "게시할 계정과 승인 범위", "계정 찾기", { explore(DirectoryFilter(group = ServiceGroup.SOCIAL)) })
                    SettingsActionRow("직접 추가", "주소로 MCP 서버 등록", "MCP 추가", { manual = true }, icon = DsIcons.Plus)
                    SettingsActionRow("조치 필요", "연결 오류와 만료된 계정", "다시 연결", { explore(DirectoryFilter(state = "조치 필요")) })
                    SettingsActionRow("채널 페어링", "승인 대기와 연결된 외부 채널 상태 확인", "상태 보기", { tab = "페어링" })
                    SettingsActionRow("이 기기 QR 연결", "QR 코드로 이 기기를 Mac에 연결", "QR 연결", pair, icon = DsIcons.QrGrid)
                }
            }
        }
        return
    }
    BackHandler { tab = "목록" }
    key(host, tab) {
        var example by remember { mutableStateOf(false) }
        var draft by remember { mutableStateOf(InboundDraft()) }
        SettingsLayerList(
            onCloseSettings,
            modifier,
            onBack = { tab = "목록" },
            backLabel = "연결 · 채널",
            onReconnectExpired = onReconnectExpired,
            action = {
                TextButton({ refresh++ }, Modifier.heightIn(min = AgentFlowComponentSize.controlMd)) {
                    ConnectionLabel("새로 고침")
                }
            },
            spacing = AgentFlowSpacing.s2u,
        ) {
            item {
                ChoiceStrip(listOf("탐색", "페어링", "승인 티켓", "외부 수신", "기기 상태"), tab, { it }, {
                    when (it) {
                        "기기 상태" -> devices()
                        else -> tab = it
                    }
                }, navigation = true)
            }
            if (tab == "페어링") {
                channelPairingsItems(
                    state = pairingsState,
                    onRetry = { pairingsRefresh++ },
                    onOpenDeviceQr = pair,
                    showFailure = onReconnectExpired == null,
                )
            } else if (tab == "승인 티켓") {
                item { TicketPreview(example) { example = !example } }
                item { SectionLabel("서버 티켓 · 발급과 폐기는 데스크톱에서만") }
                when {
                    tickets == null -> item { ConnectionLabel("불러오는 중") }
                    tickets?.isFailure == true -> item { ConnectionLabel(connectionFailure(tickets?.exceptionOrNull())) }
                    tickets?.getOrNull().isNullOrEmpty() -> item { ConnectionLabel("표시할 티켓이 없습니다.") }
                    else -> items(tickets?.getOrNull().orEmpty()) { ticket ->
                        SettingsRow(ticket.provider, subtitle = if (ticket.used) "사용 완료" else "만료 시각 · " + runCatching { DateFormat.getDateTimeInstance().format(Date.from(Instant.parse(ticket.expiresAt))) }.getOrDefault(ticket.expiresAt))
                    }
                }
            } else if (tab == "외부 수신") {
                item {
                    InboundPreview(accounts, draft, { draft = it }) {
                        filter = DirectoryFilter(query = draft.channel.labelKo, group = ServiceGroup.MAIL)
                        tab = "탐색"
                    }
                }
                item { SectionLabel("최근 수신 기록") }
                val received = accounts?.getOrNull()?.filter { it.lastInboundAtEpochMs != null }?.sortedByDescending { it.lastInboundAtEpochMs }
                if (received.isNullOrEmpty()) item {
                    ConnectionLabel(when {
                        accounts == null -> "불러오는 중"
                        accounts?.isFailure == true -> connectionFailure(accounts?.exceptionOrNull())
                        else -> "수신한 이벤트가 없습니다."
                    })
                }
                items(received.orEmpty()) { record ->
                    SettingsRow(record.label, subtitle = DateFormat.getDateTimeInstance().format(Date(requireNotNull(record.lastInboundAtEpochMs))))
                }
            } else {
                val results = filter.apply(entries)
                val sources = listOf("연결" to accounts, "MCP 목록" to tools, "설치 상태" to installs)
                item { ScreenTitle("연결 탐색") }
                item {
                    Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                        SecondaryActionButton("연결 관리", { filter = managementFilter }, Modifier.weight(1f))
                        SecondaryActionButton("＋ MCP 추가", { manual = true }, Modifier.weight(1f))
                    }
                }
                item { SearchInput("이름이나 제공사 찾기", filter.query, { filter = filter.copy(query = it) }) }
                item { ChoiceStrip(ServiceGroup.entries, filter.group, { it.title }, { filter = filter.copy(group = it) }) }
                item {
                    FlowRow {
                        ChoiceMenu(listOf("추천순", "이름순", "상태순"), filter.order, { it }, "정렬") { filter = filter.copy(order = it) }
                        ChoiceMenu(listOf("모든 상태", "등록됨", "사용 중", "설치됨", "조치 필요", "미연결"), filter.state, { it }, "상태") { filter = filter.copy(state = it) }
                        ChoiceMenu(listOf("모든 출처", "카탈로그", "직접 추가"), filter.source, { it }, "출처") { filter = filter.copy(source = it) }
                    }
                }
                if (onReconnectExpired == null) sources.forEach { (name, result) ->
                    if (result?.isFailure == true) item { NoticeBox(name, connectionFailure(result.exceptionOrNull())) }
                }
                item { SectionLabel(filter.group.title + " 연결 · " + results.size) }
                if (sources.any { it.second == null }) item { ConnectionLabel("불러오는 중") }
                else if (results.isEmpty() && sources.all { it.second?.isSuccess == true }) item {
                    ConnectionLabel("일치하는 연결이 없습니다")
                    TextButton({ filter = DirectoryFilter() }) { ConnectionLabel("검색과 필터 지우기") }
                }
                items(results) { entry ->
                    DsCard { SettingsRow(entry.title, subtitle = entry.group.title + " · " + entry.status + "\n" + entry.detail, onClick = { selected = entry.key }) }
                }
            }
        }
    }
}

@Composable
private fun ConnectionDetail(entry: ServiceEntry, projects: List<RegisteredProject>, bots: List<BotSummary>, close: () -> Unit, modifier: Modifier, onCloseSettings: (() -> Unit)?) {
    var project by remember { mutableStateOf<String?>(null) }
    var bot by remember { mutableStateOf<String?>(null) }
    var step by remember { mutableStateOf<String?>(null) }
    val projectName = projects.firstOrNull { it.projectId == project }?.name ?: "홈"
    val botName = bots.firstOrNull { it.botId == bot }?.displayName ?: "연결 안 함"
    fun back() { if (step != null) step = null else close() }
    BackHandler { back() }
    key(step) {
        SettingsLayerList(onCloseSettings, modifier, ::back, backLabel = if (step == null) "연결 탐색" else entry.title) {
            item { ScreenTitle(step ?: entry.title, subtitle = entry.group.title + " · " + entry.status) }
            entry.account?.let { account -> item { ConnectorHealthCard(account) } }
            entry.tool?.let { tool -> item {
                DsCard {
                    ConnectionLabel(tool.publisher + " · " + tool.transport)
                    ConnectionLabel(tool.summary)
                    ConnectionLabel(if (tool.risk == "read_only") "읽기 전용" else "변경 전 권한 확인")
                }
            } }
            entry.install?.let { install -> item { ConnectionLabel("연결한 봇 · " + install.botCount) } }
            if (step == null) {
                if (entry.install == null && entry.account == null) {
                    item {
                        SectionLabel("사용할 프로젝트")
                        ChoiceMenu(listOf(null) + projects, projectName, { it?.name ?: "홈" }) { project = it?.projectId }
                        SectionLabel("사용할 봇")
                        ChoiceMenu(listOf(null) + bots, botName, { it?.displayName ?: "연결 안 함" }) { bot = it?.botId }
                        ConnectionLabel("선택은 이 화면에서만 미리 봅니다.")
                    }
                    item { SecondaryActionButton(if (entry.tool != null) "설치 권한 확인" else "로그인 안내", { step = if (entry.tool != null) "MCP 설치" else "연결 확인" }) }
                } else {
                    item { SettingsRow("다시 연결", onClick = { step = "다시 연결" }) }
                    item { SettingsRow("연결 해제", onClick = { step = "연결 해제" }) }
                }
            } else {
                if (entry.install == null && entry.account == null) item { ConnectionLabel("프로젝트 · " + projectName + "\n봇 · " + botName) }
                item {
                    NoticeBox("연결 추가·수정은 데스크톱에서만", when (step) {
                        "연결 해제" -> "연결 관리에서 대상과 연결된 봇을 확인하고 해제하세요. 이 기기에서는 해제되지 않습니다."
                        "다시 연결" -> "데스크톱에서 대상 계정의 인증을 확인한 뒤 다시 연결하세요."
                        "MCP 설치" -> "실행 명령, 대상과 권한을 데스크톱에서 검토하고 승인하세요. 설치 후 검사를 통과했는지 확인하세요."
                        else -> "데스크톱에서 계정을 선택하고 로그인하세요. " + if (entry.group == ServiceGroup.SOCIAL) "게시 전 소유자 승인이 필요합니다." else "발송 전 소유자 승인이 필요합니다."
                    })
                }
            }
        }
    }
}
