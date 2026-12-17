package com.agentflow.mobile.ui.screens

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import com.agentflow.mobile.core.designsystem.components.BackHeader
import com.agentflow.mobile.core.designsystem.components.ChoiceStrip
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.ScreenTitle
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.SettingsRow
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
import com.agentflow.mobile.ui.components.ScreenList
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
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
                    "사용 중" -> entry.active
                    "조치 필요" -> entry.attention
                    "미연결" -> !entry.active
                    else -> true
                } && when (source) {
                    "직접 추가" -> entry.install != null && entry.install.catalogId.isBlank()
                    "카탈로그" -> entry.tool != null
                    else -> true
                }
        }
        return when (order) {
            "이름순" -> matches.sortedBy { it.title.lowercase() }
            "상태순" -> matches.sortedBy { it.status }
            else -> matches.sortedByDescending { it.active }
        }
    }
}

@Composable
internal fun <T> ChoiceMenu(values: List<T>, title: String, label: (T) -> String, select: (T) -> Unit) {
    var open by remember { mutableStateOf(false) }
    Column {
        TextButton({ open = true }) { Text("$title ▾") }
        DropdownMenu(open, { open = false }) {
            values.forEach { item ->
                DropdownMenuItem({ Text(label(item)) }, { open = false; select(item) })
            }
        }
    }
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
) {
    var tab by remember { mutableStateOf("목록") }
    var filter by remember { mutableStateOf(DirectoryFilter()) }
    var selected by remember { mutableStateOf<ServiceEntry?>(null) }
    var manual by remember { mutableStateOf(false) }
    var refresh by remember { mutableStateOf(0) }
    var tools by remember(refresh) { mutableStateOf<Result<List<CatalogTool>>?>(null) }
    var installs by remember(refresh) { mutableStateOf<Result<List<InstalledTool>>?>(null) }
    var accounts by remember(refresh) { mutableStateOf<Result<List<ConnectorHealthSummary>>?>(null) }
    var tickets by remember(refresh) { mutableStateOf<Result<List<ChannelTicket>>?>(null) }
    LaunchedEffect(refresh) {
        launch { accounts = workspace.connectors(host) }
        launch { tools = workspace.catalog(host) }
        launch { installs = workspace.installs(host) }
    }
    LaunchedEffect(refresh, tab) {
        if (tab == "승인 티켓") tickets = workspace.tickets(host)
    }
    val detail = selected
    if (detail != null) {
        ConnectionDetail(detail, projects, bots, { selected = null }, modifier)
        return
    }
    if (manual) {
        BackHandler { manual = false }
        ScreenList(modifier) {
            item { BackHeader({ manual = false }, label = "연결 탐색") }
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
        ScreenList(modifier) {
            item { BackHeader(close, label = "설정") }
            item { ScreenTitle("MCP · 소셜 연결", subtitle = "설치한 도구, 채널과 연결 권한") }
            item {
                DsCard {
                    SettingsRow("연결 탐색", subtitle = "전체 목록과 승인 티켓, 외부 수신", onClick = { explore(DirectoryFilter()) })
                    SettingsRow("사용 중인 연결", subtitle = "설치한 MCP 도구와 연결한 계정", onClick = { explore(DirectoryFilter(state = "사용 중")) })
                    SettingsRow("MCP 도구", subtitle = "서버 설치와 봇별 권한", onClick = { explore(DirectoryFilter(group = ServiceGroup.MCP)) })
                    SettingsRow("메일 · 메신저", subtitle = "수신과 답장 승인", onClick = { explore(DirectoryFilter(group = ServiceGroup.MAIL)) })
                    SettingsRow("소셜", subtitle = "게시할 계정과 승인 범위", onClick = { explore(DirectoryFilter(group = ServiceGroup.SOCIAL)) })
                    SettingsRow("직접 추가", subtitle = "주소로 MCP 서버 등록", onClick = { manual = true })
                    SettingsRow("조치 필요", subtitle = "연결 오류와 만료된 계정", onClick = { explore(DirectoryFilter(state = "조치 필요")) })
                }
            }
        }
        return
    }
    BackHandler { tab = "목록" }
    val entries = remember(accounts, tools, installs) {
        serviceEntries(tools?.getOrNull().orEmpty(), installs?.getOrNull(), accounts?.getOrNull())
    }
    key(tab) {
        ScreenList(modifier, spacing = AgentFlowSpacing.s2u) {
            item { BackHeader({ tab = "목록" }, label = "연결 · 채널", trailing = { TextButton({ refresh++ }) { Text("새로 고침") } }) }
            item {
                ChoiceStrip(listOf("탐색", "페어링", "승인 티켓", "외부 수신", "기기 상태"), tab, { it }, {
                    when (it) {
                        "페어링" -> pair()
                        "기기 상태" -> devices()
                        else -> tab = it
                    }
                })
            }
            if (tab == "승인 티켓") {
                item { ScreenTitle("승인 티켓", subtitle = "지정한 발신자가 한 번 사용할 수 있습니다.") }
                item { NoticeBox("발급과 폐기는 데스크톱에서만", "발급하기 전에 발신자와 만료 시간을 확인하세요.") }
                when {
                    tickets == null -> item { Text("불러오는 중") }
                    tickets?.isFailure == true -> item { Text(tickets?.exceptionOrNull()?.message.orEmpty()) }
                    tickets?.getOrNull().isNullOrEmpty() -> item { Text("표시할 티켓이 없습니다.") }
                    else -> items(tickets?.getOrNull().orEmpty()) { ticket ->
                        SettingsRow(ticket.provider, subtitle = if (ticket.used) "사용 완료" else "만료 시각 · " + ticket.expiresAt)
                    }
                }
            } else if (tab == "외부 수신") {
                item { ScreenTitle("웹훅 및 테스트") }
                item { NoticeBox("웹훅 주소와 서명", "등록과 발신자 허용 여부 확인은 데스크톱에서 진행하세요.") }
                item { SecondaryActionButton("연결 찾기", { tab = "탐색" }) }
                item { SectionLabel("최근 수신 기록") }
                val received = accounts?.getOrNull()?.filter { it.lastInboundAtEpochMs != null }?.sortedByDescending { it.lastInboundAtEpochMs }
                if (received.isNullOrEmpty()) item {
                    Text(accounts?.exceptionOrNull()?.message ?: if (received == null) "불러오는 중" else "수신한 이벤트가 없습니다.")
                }
                items(received.orEmpty()) { record ->
                    SettingsRow(record.label, subtitle = java.text.DateFormat.getDateTimeInstance().format(java.util.Date(requireNotNull(record.lastInboundAtEpochMs))))
                }
            } else {
                val results = filter.apply(entries)
                val sources = listOf("연결" to accounts, "MCP 목록" to tools, "설치 상태" to installs)
                item { ScreenTitle("연결 탐색") }
                item {
                    Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                        SecondaryActionButton("연결 관리", { filter = DirectoryFilter(state = "사용 중") }, Modifier.weight(1f))
                        SecondaryActionButton("＋ MCP 추가", { manual = true }, Modifier.weight(1f))
                    }
                }
                item { SearchInput("이름이나 제공사 찾기", filter.query, { filter = filter.copy(query = it) }) }
                item { ChoiceStrip(ServiceGroup.entries, filter.group, { it.title }, { filter = filter.copy(group = it) }) }
                item {
                    androidx.compose.foundation.layout.FlowRow {
                        ChoiceMenu(listOf("추천순", "이름순", "상태순"), filter.order, { it }) { filter = filter.copy(order = it) }
                        ChoiceMenu(listOf("모든 상태", "사용 중", "조치 필요", "미연결"), filter.state, { it }) { filter = filter.copy(state = it) }
                        ChoiceMenu(listOf("모든 출처", "카탈로그", "직접 추가"), filter.source, { it }) { filter = filter.copy(source = it) }
                    }
                }
                sources.forEach { (name, result) ->
                    if (result?.isFailure == true) item { NoticeBox(name, result.exceptionOrNull()?.message.orEmpty()) }
                }
                item { SectionLabel(filter.group.title + " 연결 · " + results.size) }
                if (sources.any { it.second == null }) item { Text("불러오는 중") }
                else if (results.isEmpty() && sources.all { it.second?.isSuccess == true }) item {
                    Text("일치하는 연결이 없습니다")
                    TextButton({ filter = DirectoryFilter() }) { Text("검색과 필터 지우기") }
                }
                items(results) { entry ->
                    DsCard { SettingsRow(entry.title, subtitle = entry.group.title + " · " + entry.status + "\n" + entry.detail, onClick = { selected = entry }) }
                }
            }
        }
    }
}

@Composable
private fun ConnectionDetail(entry: ServiceEntry, projects: List<RegisteredProject>, bots: List<BotSummary>, close: () -> Unit, modifier: Modifier) {
    var project by remember { mutableStateOf<String?>(null) }
    var bot by remember { mutableStateOf<String?>(null) }
    var step by remember { mutableStateOf<String?>(null) }
    val projectName = projects.firstOrNull { it.projectId == project }?.name ?: "홈"
    val botName = bots.firstOrNull { it.botId == bot }?.displayName ?: "연결 안 함"
    fun back() { if (step != null) step = null else close() }
    BackHandler { back() }
    key(step) {
        ScreenList(modifier) {
            item { BackHeader(::back, label = if (step == null) "연결 탐색" else entry.title) }
            item { ScreenTitle(step ?: entry.title, subtitle = entry.group.title + " · " + entry.status) }
            entry.account?.let { account -> item { ConnectorHealthCard(account) } }
            entry.tool?.let { tool -> item {
                DsCard {
                    Text(tool.publisher + " · " + tool.transport)
                    Text(tool.summary)
                    Text(if (tool.risk == "read_only") "읽기 전용" else "변경 전 권한 확인")
                }
            } }
            entry.install?.let { install -> item { Text("연결한 봇 · " + install.botCount) } }
            if (step == null) {
                if (entry.install == null && entry.account == null) {
                    item {
                        SectionLabel("사용할 프로젝트")
                        ChoiceMenu(listOf(null) + projects, projectName, { it?.name ?: "홈" }) { project = it?.projectId }
                        SectionLabel("사용할 봇")
                        ChoiceMenu(listOf(null) + bots, botName, { it?.displayName ?: "연결 안 함" }) { bot = it?.botId }
                        Text("선택은 이 화면에서만 미리 봅니다.")
                    }
                    item { SecondaryActionButton(if (entry.tool != null) "설치 권한 확인" else "로그인 안내", { step = if (entry.tool != null) "MCP 설치" else "연결 확인" }) }
                } else {
                    item { SettingsRow("다시 연결", onClick = { step = "다시 연결" }) }
                    item { SettingsRow("연결 해제", onClick = { step = "연결 해제" }) }
                }
            } else {
                if (entry.install == null && entry.account == null) item { Text("프로젝트 · " + projectName + "\n봇 · " + botName) }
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
