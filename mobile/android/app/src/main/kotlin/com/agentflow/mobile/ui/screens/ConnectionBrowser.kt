package com.agentflow.mobile.ui.screens

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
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
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.listSaver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.SettingsRow
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlert
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlertSpec
import com.agentflow.mobile.core.designsystem.components.nara.NaraHead
import com.agentflow.mobile.core.designsystem.components.nara.NaraHeadAction
import com.agentflow.mobile.core.designsystem.components.nara.NaraNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraPillSegmentedTabs
import com.agentflow.mobile.core.designsystem.components.nara.NaraTouchMetrics
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.ChannelCapabilityDescriptor
import com.agentflow.mobile.core.model.ConnectionsCapabilities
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
import java.text.DateFormat
import java.time.Instant
import java.util.Date
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

internal enum class ServiceGroup(val title: String) {
    ALL("전체"),
    MCP("MCP 도구"),
    MAIL("메일 · 메신저"),
    SOCIAL("소셜"),
}

internal data class ServiceEntry(
    val title: String,
    val group: ServiceGroup,
    val tool: CatalogTool? = null,
    val install: InstalledTool? = null,
    val account: ConnectorHealthSummary? = null,
    val kind: ExternalConnectorKind? = null,
    val serverCapability: ChannelCapabilityDescriptor? = null,
) {
    val key = account?.let { "account:" + it.id }
        ?: install?.let { "install:" + it.id }
        ?: tool?.let { "tool:" + it.id }
        ?: "kind:" + kind?.name

    val resolvedKind: ExternalConnectorKind? = account?.kind ?: kind
    val capability: ChannelCapability? = resolvedKind?.let { channelCapabilityFor(it, account, serverCapability) }
    val authExpired: Boolean = isChannelAuthExpired(account)
    val preservedSettingsNote: String? = channelPreservedSettingsNote(account)
    val botScopeLabel: String? = install?.let { mcpBotScopeLabel(it.botCount) }
    val canApproveSend: Boolean = canApproveOutgoingSend(this)

    val attention = install?.tested == false ||
        authExpired ||
        account?.state in listOf(
            ExternalConnectorState.ERROR,
            ExternalConnectorState.RECONNECTING,
            ExternalConnectorState.PAUSED,
        )

    val active = (install?.enabled == true && install.tested == true) ||
        (account?.state == ExternalConnectorState.CONNECTED && !authExpired)

    val status = when {
        account != null -> channelStatusLabel(account)
        install == null -> if (tool == null) "미연결" else "미설치"
        !install.enabled -> "사용 중지"
        install.tested == false -> "검사 실패"
        install.tested == true -> "설치됨 · 검사 통과"
        else -> "설치됨 · 검사 전"
    }

    val detail = when {
        capability != null -> capability.summaryKo
        install != null -> listOfNotNull(
            botScopeLabel,
            tool?.let { if (it.risk == "read_only") "읽기 전용" else "변경 전 확인" },
        ).joinToString(" · ")
        tool != null -> tool.summary
        else -> "설치한 도구"
    }
}

internal fun serviceEntries(
    tools: List<CatalogTool>,
    installs: List<InstalledTool>?,
    accounts: List<ConnectorHealthSummary>?,
    capabilities: ConnectionsCapabilities? = null,
): List<ServiceEntry> = buildList {
    if (accounts != null) ExternalConnectorKind.entries.forEach { kind ->
        val group = when (kind) {
            ExternalConnectorKind.X, ExternalConnectorKind.THREADS, ExternalConnectorKind.LINKEDIN -> ServiceGroup.SOCIAL
            else -> ServiceGroup.MAIL
        }
        val descriptor = capabilities?.channelForKind(kind)
        val matches = accounts.filter { it.kind == kind }
        if (matches.isEmpty()) add(ServiceEntry(kind.labelKo, group, kind = kind, serverCapability = descriptor))
        matches.forEach {
            add(
                ServiceEntry(
                    title = kind.labelKo + " · " + it.label,
                    group = group,
                    account = it,
                    kind = kind,
                    serverCapability = descriptor,
                ),
            )
        }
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
                listOfNotNull(entry.title, entry.tool?.publisher, entry.tool?.id, entry.account?.accountLabel)
                    .any { it.contains(query.trim(), true) } &&
                when (state) {
                    "등록됨" -> entry.install != null || entry.account != null
                    "사용 중", "연결됨" -> entry.active
                    "조치 필요" -> entry.attention
                    "다시 로그인 필요" -> entry.authExpired
                    "미연결", "미설치" -> entry.install == null &&
                        (entry.account == null || (entry.account.state == ExternalConnectorState.DISCONNECTED && !entry.authExpired))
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
            "상태순" -> matches.sortedBy {
                when {
                    it.attention -> 0
                    it.active -> 1
                    it.install != null -> 2
                    else -> 3
                }
            }
            else -> matches.sortedByDescending { it.active }
        }
    }
}

@Composable
internal fun <T> ChoiceMenu(
    values: List<T>,
    title: String,
    label: (T) -> String,
    category: String = "선택",
    modifier: Modifier = Modifier,
    field: Boolean = false,
    select: (T) -> Unit,
) {
    var open by remember { mutableStateOf(false) }
    Column {
        TextButton(
            onClick = { open = true },
            modifier = modifier
                .heightIn(min = NaraTouchMetrics.touchTarget)
                .semantics {
                    contentDescription = "$category, $title"
                    role = Role.DropdownList
                },
        ) {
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

private fun initialConnectionTab(initialTab: String): ConnectionTab = when (initialTab) {
    "채널", "페어링", "승인 티켓", "외부 수신" -> ConnectionTab.CHANNELS
    "외부 봇" -> ConnectionTab.EXTERNAL_BOTS
    else -> ConnectionTab.TOOLS
}

private fun initialSubView(initialTab: String): String? = when (initialTab) {
    "페어링", "승인 티켓", "외부 수신" -> initialTab
    else -> null
}

@Composable
private fun ConnectionLabel(value: String, modifier: Modifier = Modifier) {
    Text(value, modifier = modifier, color = AgentFlowTokens.colors.fg3, style = MaterialTheme.typography.bodyMedium)
}

@Composable
private fun DesktopOnlyConnectionsNotice(modifier: Modifier = Modifier) {
    NaraNote(
        title = ConnectionsCopy.DESKTOP_ONLY_NOTICE,
        reason = ConnectionsCopy.DESKTOP_ONLY_ACTION_HINT,
        icon = DsIcons.Lock,
        modifier = modifier.testTag("connections-desktop-only-notice"),
    )
}

@Composable
private fun MonochromeFilterChip(
    label: String,
    isSelected: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.pill)
    Box(
        modifier = modifier
            .heightIn(min = NaraTouchMetrics.touchTarget)
            .clip(shape)
            .background(if (isSelected) tokens.s3 else tokens.s1, shape)
            .border(AgentFlowBorder.hairline, if (isSelected) tokens.line2 else tokens.line, shape)
            .clickable(role = Role.Tab, onClick = onClick)
            .semantics { selected = isSelected }
            .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s2u),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.labelLarge.copy(
                fontWeight = if (isSelected) FontWeight.SemiBold else FontWeight.Medium,
            ),
            color = if (isSelected) tokens.fg else tokens.fg3,
            maxLines = 1,
        )
    }
}

@Composable
private fun ConnectionRowCard(
    title: String,
    subtitle: String,
    statusText: String? = null,
    secondaryNote: String? = null,
    secondaryNoteMaxLines: Int = 2,
    actionLabel: String? = null,
    onActionClick: (() -> Unit)? = null,
    onClick: (() -> Unit)? = null,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.lg)
    Column(
        modifier = modifier
            .fillMaxWidth()
            .clip(shape)
            .background(tokens.s1, shape)
            .border(AgentFlowBorder.hairline, tokens.line, shape)
            .then(
                if (onClick != null) {
                    Modifier.clickable(role = Role.Button, onClick = onClick)
                } else {
                    Modifier
                },
            )
            .heightIn(min = NaraTouchMetrics.rowWithSubtitleMinHeight)
            .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s3u),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            verticalAlignment = Alignment.Top,
        ) {
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
            ) {
                Text(
                    text = title,
                    style = MaterialTheme.typography.bodyLarge.copy(fontWeight = FontWeight.Medium),
                    color = tokens.fg,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = subtitle,
                    style = MaterialTheme.typography.bodySmall,
                    color = tokens.fg3,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            if (!statusText.isNullOrBlank()) {
                Text(
                    text = statusText,
                    style = MaterialTheme.typography.labelMedium,
                    color = tokens.fg2,
                    maxLines = 1,
                )
            }
        }
        if (!secondaryNote.isNullOrBlank()) {
            Text(
                text = secondaryNote,
                style = MaterialTheme.typography.labelMedium,
                color = tokens.fg3,
                maxLines = secondaryNoteMaxLines,
                overflow = TextOverflow.Ellipsis,
            )
        }
        if (actionLabel != null && onActionClick != null) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.End,
            ) {
                TextButton(
                    onClick = onActionClick,
                    modifier = Modifier.heightIn(min = NaraTouchMetrics.touchTarget),
                ) {
                    Text(
                        text = actionLabel,
                        style = MaterialTheme.typography.labelLarge,
                        color = tokens.fg2,
                    )
                }
            }
        }
    }
}

@Composable
private fun ConnectionHeader(
    title: String,
    onBack: () -> Unit,
    onRefresh: (() -> Unit)? = null,
    onCloseSettings: (() -> Unit)? = null,
) {
    val actions = buildList {
        if (onRefresh != null) {
            add(NaraHeadAction(contentDescription = "새로 고침", icon = DsIcons.Retry, onClick = onRefresh))
        }
        if (onCloseSettings != null) {
            add(NaraHeadAction(contentDescription = "설정 닫기", icon = DsIcons.Close, onClick = onCloseSettings))
        }
    }
    Column(modifier = Modifier.fillMaxWidth().background(AgentFlowTokens.colors.bg)) {
        NaraHead(
            title = title,
            onBack = onBack,
            actions = actions,
        )
        HorizontalDivider(thickness = AgentFlowBorder.hairline, color = AgentFlowTokens.colors.line)
    }
}

@OptIn(ExperimentalLayoutApi::class)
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
    initialTab: String = ConnectionTab.TOOLS.label,
    externalBots: List<ExternalBotEntry> = emptyList(),
    onOpenApprovals: (() -> Unit)? = null,
    onRevokeExternalBot: ((String) -> Unit)? = null,
) {
    var activeTab by rememberSaveable(initialTab) { mutableStateOf(initialConnectionTab(initialTab)) }
    var subView by rememberSaveable(initialTab) { mutableStateOf(initialSubView(initialTab)) }
    var filter by rememberSaveable(host.id, stateSaver = filterSaver) { mutableStateOf(DirectoryFilter()) }
    var selected by rememberSaveable(host.id) { mutableStateOf<String?>(null) }
    var manual by rememberSaveable(host.id) { mutableStateOf(false) }
    var revokeTarget by remember(host.id) { mutableStateOf<ExternalBotEntry?>(null) }
    var revokeNotice by remember(host.id) { mutableStateOf<String?>(null) }
    var refresh by remember(host, workspace) { mutableStateOf(0) }
    var pairingsRefresh by remember(host, workspace) { mutableStateOf(0) }
    var tools by remember(host, workspace, refresh) { mutableStateOf<Result<List<CatalogTool>>?>(null) }
    var installs by remember(host, workspace, refresh) { mutableStateOf<Result<List<InstalledTool>>?>(null) }
    var accounts by remember(host, workspace, refresh) { mutableStateOf<Result<List<ConnectorHealthSummary>>?>(null) }
    var capabilities by remember(host, workspace, refresh) { mutableStateOf<Result<ConnectionsCapabilities>?>(null) }
    var tickets by remember(host, workspace, refresh) { mutableStateOf<Result<List<ChannelTicket>>?>(null) }
    var pairingsState by remember(host, workspace) {
        mutableStateOf<ChannelPairingsLoadState>(ChannelPairingsLoadState.Loading)
    }
    val latestHost by rememberUpdatedState(host)
    val latestWorkspace by rememberUpdatedState(workspace)
    val latestSubView by rememberUpdatedState(subView)

    LaunchedEffect(host, workspace, refresh) {
        launch { accounts = workspace.connectors(host) }
        launch { tools = workspace.catalog(host) }
        launch { installs = workspace.installs(host) }
        launch {
            val result = workspace.connectionsCapabilities(host)
            if (isActive && latestHost == host && latestWorkspace === workspace) {
                capabilities = result
            }
        }
    }
    LaunchedEffect(host, workspace, refresh, subView) {
        if (subView == "승인 티켓") tickets = workspace.tickets(host)
    }
    LaunchedEffect(host, workspace, subView, refresh, pairingsRefresh) {
        if (subView != "페어링") {
            pairingsState = ChannelPairingsLoadState.Loading
            return@LaunchedEffect
        }
        pairingsState = ChannelPairingsLoadState.Loading
        val result = workspace.channelPairings(host)
        if (!isActive ||
            latestHost != host ||
            latestWorkspace !== workspace ||
            latestSubView != "페어링"
        ) {
            return@LaunchedEffect
        }
        pairingsState = result.fold(
            onSuccess = { ChannelPairingsLoadState.Loaded(it) },
            onFailure = { ChannelPairingsLoadState.Error(classifyChannelPairingError(it)) },
        )
    }

    val loadedCapabilities = capabilities?.getOrNull()
    val entries = remember(accounts, tools, installs, loadedCapabilities) {
        serviceEntries(tools?.getOrNull().orEmpty(), installs?.getOrNull(), accounts?.getOrNull(), loadedCapabilities)
    }
    val detail = entries.firstOrNull { it.key == selected }
    LaunchedEffect(entries, selected, tools, accounts, installs) {
        if (detail == null && tools != null && accounts != null && installs != null) selected = null
    }

    if (detail != null) {
        ConnectionDetail(
            entry = detail,
            projects = projects,
            bots = bots,
            close = { selected = null },
            modifier = modifier,
            onCloseSettings = onCloseSettings,
            onOpenApprovals = onOpenApprovals,
            onRetryCapabilities = { refresh++ },
        )
        return
    }

    if (manual) {
        BackHandler { manual = false }
        Column(modifier.fillMaxSize().background(AgentFlowTokens.colors.bg)) {
            ConnectionHeader(
                title = "MCP 직접 추가",
                onBack = { manual = false },
                onCloseSettings = onCloseSettings,
            )
            ScreenList(Modifier.weight(1f), AgentFlowSpacing.s3u) {
                item { DesktopOnlyConnectionsNotice() }
                item {
                    ConnectionRowCard(
                        title = "직접 추가 절차",
                        subtitle = "Mac의 연결 화면에서 실행 명령 또는 서버 주소를 입력한 뒤 권한과 사용할 봇을 확인하세요.",
                    )
                }
                item {
                    SecondaryActionButton(
                        label = "설치 목록 새로 고침",
                        onClick = {
                            manual = false
                            activeTab = ConnectionTab.TOOLS
                            filter = DirectoryFilter(group = ServiceGroup.MCP)
                            refresh++
                        },
                        modifier = Modifier.fillMaxWidth().heightIn(min = NaraTouchMetrics.touchTarget),
                    )
                }
            }
        }
        return
    }

    if (subView != null) {
        val currentSubView = requireNotNull(subView)
        BackHandler {
            subView = null
            activeTab = ConnectionTab.CHANNELS
        }
        key(host, currentSubView) {
            var example by remember { mutableStateOf(false) }
            var draft by remember { mutableStateOf(InboundDraft()) }
            Column(modifier.fillMaxSize().background(AgentFlowTokens.colors.bg)) {
                ConnectionHeader(
                    title = currentSubView,
                    onBack = {
                        subView = null
                        activeTab = ConnectionTab.CHANNELS
                    },
                    onRefresh = { refresh++ },
                    onCloseSettings = onCloseSettings,
                )
                ScreenList(Modifier.weight(1f), AgentFlowSpacing.s2u) {
                    when (currentSubView) {
                        "페어링" -> {
                            channelPairingsItems(
                                state = pairingsState,
                                onRetry = { pairingsRefresh++ },
                                onOpenDeviceQr = pair,
                            )
                        }
                        "승인 티켓" -> {
                            item { DesktopOnlyConnectionsNotice() }
                            item { TicketPreview(example) { example = !example } }
                            item { SectionLabel("서버 티켓 · 발급과 폐기는 Mac에서") }
                            when {
                                tickets == null -> item { ConnectionLabel("불러오는 중") }
                                tickets?.isFailure == true -> item { ConnectionLabel(connectionFailure(tickets?.exceptionOrNull())) }
                                tickets?.getOrNull().isNullOrEmpty() -> item { ConnectionLabel("표시할 티켓이 없습니다.") }
                                else -> items(tickets?.getOrNull().orEmpty()) { ticket ->
                                    SettingsRow(
                                        ticket.provider,
                                        subtitle = if (ticket.used) "사용 완료" else "만료 시각 · " + runCatching {
                                            DateFormat.getDateTimeInstance().format(Date.from(Instant.parse(ticket.expiresAt)))
                                        }.getOrDefault(ticket.expiresAt),
                                    )
                                }
                            }
                        }
                        else -> {
                            item { DesktopOnlyConnectionsNotice() }
                            item {
                                InboundPreview(accounts, draft, { draft = it }) {
                                    subView = null
                                    activeTab = ConnectionTab.CHANNELS
                                    filter = DirectoryFilter(query = draft.channel.labelKo)
                                }
                            }
                            item { SectionLabel("최근 수신 기록") }
                            val received = accounts?.getOrNull()
                                ?.filter { it.lastInboundAtEpochMs != null }
                                ?.sortedByDescending { it.lastInboundAtEpochMs }
                            if (received.isNullOrEmpty()) item {
                                ConnectionLabel(
                                    when {
                                        accounts == null -> "불러오는 중"
                                        accounts?.isFailure == true -> connectionFailure(accounts?.exceptionOrNull())
                                        else -> "수신한 이벤트가 없습니다."
                                    },
                                )
                            }
                            items(received.orEmpty()) { record ->
                                SettingsRow(
                                    record.label,
                                    subtitle = DateFormat.getDateTimeInstance().format(Date(requireNotNull(record.lastInboundAtEpochMs))),
                                )
                            }
                        }
                    }
                }
            }
        }
        return
    }

    Column(modifier.fillMaxSize().background(AgentFlowTokens.colors.bg).testTag("connections-screen")) {
        ConnectionHeader(
            title = ConnectionsCopy.SCREEN_TITLE,
            onBack = close,
            onRefresh = { refresh++ },
            onCloseSettings = onCloseSettings,
        )
        ScreenList(Modifier.weight(1f), AgentFlowSpacing.s3u) {
            item(key = "connections-segmented-tabs") {
                NaraPillSegmentedTabs(
                    options = ConnectionTab.entries.map { it to it.label },
                    selectedOption = activeTab,
                    onSelect = { nextTab ->
                        activeTab = nextTab
                        filter = filter.copy(query = "", state = "모든 상태")
                    },
                    itemMinHeight = NaraTouchMetrics.touchTarget,
                    outerPadding = AgentFlowSpacing.s1u,
                    modifier = Modifier.fillMaxWidth().testTag("connections-tabs"),
                    optionTag = { tab, _ -> tab.testTag },
                )
            }
            if (hasDesktopOnlyNotice(activeTab)) {
                item(key = "connections-desktop-only") {
                    DesktopOnlyConnectionsNotice()
                }
            }
            when (activeTab) {
                ConnectionTab.TOOLS -> {
                    val toolEntries = filter.copy(group = ServiceGroup.MCP, order = "상태순").apply(entries)
                    val installedEntries = toolEntries.filter { it.install != null }
                    val catalogEntries = toolEntries.filter { it.install == null && it.tool != null }
                    item(key = "tools-search") {
                        SearchInput(
                            label = "도구 이름이나 제공사 찾기",
                            query = filter.query,
                            onChange = { filter = filter.copy(query = it) },
                            modifier = Modifier.heightIn(min = NaraTouchMetrics.touchTarget),
                        )
                    }
                    item(key = "tools-filters") {
                        FlowRow(
                            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                        ) {
                            listOf("모든 상태" to "전체", "설치됨" to "설치됨", "조치 필요" to "조치 필요", "미설치" to "미설치")
                                .forEach { (value, label) ->
                                    MonochromeFilterChip(
                                        label = label,
                                        isSelected = filter.state == value,
                                        onClick = { filter = filter.copy(state = value) },
                                    )
                                }
                        }
                    }
                    if (tools?.isFailure == true) {
                        item(key = "tools-error") {
                            ConnectionRowCard(
                                title = "도구 목록을 불러오지 못했어요",
                                subtitle = connectionFailure(tools?.exceptionOrNull()),
                                statusText = "오류",
                                actionLabel = "다시 시도",
                                onActionClick = { refresh++ },
                                modifier = Modifier.testTag("connections-tools-error"),
                            )
                        }
                    }
                    if (installs?.isFailure == true) {
                        item(key = "installs-error") {
                            ConnectionRowCard(
                                title = "설치 상태를 불러오지 못했어요",
                                subtitle = connectionFailure(installs?.exceptionOrNull()),
                                statusText = "오류",
                                actionLabel = "다시 시도",
                                onActionClick = { refresh++ },
                                modifier = Modifier.testTag("connections-installs-error"),
                            )
                        }
                    }
                    if (tools == null || installs == null) {
                        item(key = "tools-loading") { ConnectionLabel("도구 목록을 불러오는 중입니다.") }
                    } else if (toolEntries.isEmpty() && tools?.isSuccess == true && installs?.isSuccess == true) {
                        item(key = "tools-empty") {
                            ConnectionRowCard(
                                title = "일치하는 도구가 없어요",
                                subtitle = "검색어나 상태 필터를 바꾸거나 Mac에서 도구를 추가하세요.",
                                actionLabel = if (filter.query.isNotEmpty() || filter.state != "모든 상태") "필터 지우기" else null,
                                onActionClick = if (filter.query.isNotEmpty() || filter.state != "모든 상태") {
                                    { filter = DirectoryFilter() }
                                } else null,
                            )
                        }
                    } else {
                        if (installedEntries.isNotEmpty()) {
                            item(key = "tools-installed-label") { SectionLabel("설치된 도구 · ${installedEntries.size}") }
                            items(installedEntries, key = { it.key }) { entry ->
                                ConnectionRowCard(
                                    title = entry.title,
                                    subtitle = entry.detail,
                                    statusText = entry.status,
                                    onClick = { selected = entry.key },
                                    modifier = Modifier.testTag("connections-entry-${entry.key}"),
                                )
                            }
                        }
                        if (catalogEntries.isNotEmpty()) {
                            item(key = "tools-catalog-label") { SectionLabel("추가 가능한 도구 · ${catalogEntries.size}") }
                            items(catalogEntries, key = { it.key }) { entry ->
                                ConnectionRowCard(
                                    title = entry.title,
                                    subtitle = entry.detail,
                                    statusText = entry.status,
                                    onClick = { selected = entry.key },
                                    modifier = Modifier.testTag("connections-entry-${entry.key}"),
                                )
                            }
                        }
                    }
                    item(key = "tools-manual-add") {
                        ConnectionRowCard(
                            title = "MCP 직접 추가",
                            subtitle = mcpScopeModesSummaryKo(loadedCapabilities?.mcp),
                            statusText = "Mac 전용",
                            onClick = { manual = true },
                        )
                    }
                }
                ConnectionTab.CHANNELS -> {
                    val channelEntries = filter.copy(group = ServiceGroup.ALL, order = "상태순")
                        .apply(entries.filter { it.group == ServiceGroup.MAIL || it.group == ServiceGroup.SOCIAL })
                    item(key = "channels-search") {
                        SearchInput(
                            label = "채널이나 계정 찾기",
                            query = filter.query,
                            onChange = { filter = filter.copy(query = it) },
                            modifier = Modifier.heightIn(min = NaraTouchMetrics.touchTarget),
                        )
                    }
                    item(key = "channels-filters") {
                        FlowRow(
                            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                        ) {
                            listOf(
                                "모든 상태" to "전체",
                                "연결됨" to "연결됨",
                                "다시 로그인 필요" to "다시 로그인 필요",
                                "미연결" to "미연결",
                            ).forEach { (value, label) ->
                                MonochromeFilterChip(
                                    label = label,
                                    isSelected = filter.state == value,
                                    onClick = { filter = filter.copy(state = value) },
                                )
                            }
                        }
                    }
                    val hasMissingChannelCapability = loadedCapabilities != null &&
                        channelEntries.any { it.resolvedKind != null && it.serverCapability == null }
                    if (capabilities?.isFailure == true || hasMissingChannelCapability) {
                        item(key = "channels-capabilities-error") {
                            ConnectionRowCard(
                                title = ConnectionsCopy.CAPABILITIES_ERROR_TITLE,
                                subtitle = ConnectionsCopy.CAPABILITIES_ERROR_SUBTITLE,
                                statusText = "잠김",
                                secondaryNote = capabilities?.exceptionOrNull()?.let(::connectionFailure),
                                actionLabel = "다시 시도",
                                onActionClick = { refresh++ },
                                modifier = Modifier.testTag("connections-capabilities-error"),
                            )
                        }
                    }
                    if (accounts?.isFailure == true) {
                        item(key = "channels-error") {
                            ConnectionRowCard(
                                title = "채널 상태를 불러오지 못했어요",
                                subtitle = connectionFailure(accounts?.exceptionOrNull()),
                                statusText = "오류",
                                actionLabel = "다시 시도",
                                onActionClick = { refresh++ },
                                modifier = Modifier.testTag("connections-channels-error"),
                            )
                        }
                    }
                    if (accounts == null) {
                        item(key = "channels-loading") { ConnectionLabel("채널 상태를 불러오는 중입니다.") }
                    } else if (channelEntries.isEmpty() && accounts?.isSuccess == true) {
                        item(key = "channels-empty") {
                            ConnectionRowCard(
                                title = "일치하는 채널이 없어요",
                                subtitle = "검색어나 상태 필터를 조정해 주세요.",
                                actionLabel = if (filter.query.isNotEmpty() || filter.state != "모든 상태") "필터 지우기" else null,
                                onActionClick = if (filter.query.isNotEmpty() || filter.state != "모든 상태") {
                                    { filter = DirectoryFilter() }
                                } else null,
                            )
                        }
                    } else {
                        item(key = "channels-list-label") { SectionLabel("채널 · ${channelEntries.size}") }
                        items(channelEntries, key = { it.key }) { entry ->
                            ConnectionRowCard(
                                title = entry.title,
                                subtitle = entry.detail,
                                statusText = entry.status,
                                secondaryNote = entry.preservedSettingsNote,
                                actionLabel = if (entry.canApproveSend && onOpenApprovals != null) {
                                    ConnectionsCopy.SEND_APPROVAL_ACTION
                                } else null,
                                onActionClick = if (entry.canApproveSend) onOpenApprovals else null,
                                onClick = { selected = entry.key },
                                modifier = Modifier.testTag("connections-entry-${entry.key}"),
                            )
                        }
                    }
                    item(key = "channels-tools-label") { SectionLabel("채널 도구") }
                    item(key = "channels-tool-pairings") {
                        ConnectionRowCard(
                            title = "채널 페어링",
                            subtitle = "승인 대기와 연결된 외부 채널 상태 확인",
                            statusText = "상태 보기",
                            onClick = { subView = "페어링" },
                            modifier = Modifier.testTag("connections-open-pairings"),
                        )
                    }
                    item(key = "channels-tool-tickets") {
                        ConnectionRowCard(
                            title = "승인 티켓",
                            subtitle = "발급 미리보기와 서버 티켓 확인",
                            statusText = "확인",
                            onClick = { subView = "승인 티켓" },
                            modifier = Modifier.testTag("connections-open-tickets"),
                        )
                    }
                    item(key = "channels-tool-inbound") {
                        ConnectionRowCard(
                            title = "외부 수신",
                            subtitle = "웹훅 주소와 최근 수신 기록 확인",
                            statusText = "확인",
                            onClick = { subView = "외부 수신" },
                            modifier = Modifier.testTag("connections-open-inbound"),
                        )
                    }
                    item(key = "channels-tool-qr") {
                        ConnectionRowCard(
                            title = "이 기기 QR 연결",
                            subtitle = "QR 코드로 이 기기를 Mac에 연결",
                            statusText = "QR 연결",
                            onClick = pair,
                            modifier = Modifier.testTag("connections-open-device-qr"),
                        )
                    }
                    item(key = "channels-tool-devices") {
                        ConnectionRowCard(
                            title = "기기 상태",
                            subtitle = "연결된 기기와 지문 인증 관리",
                            statusText = "보기",
                            onClick = devices,
                            modifier = Modifier.testTag("connections-open-devices"),
                        )
                    }
                }
                ConnectionTab.EXTERNAL_BOTS -> {
                    val externalBotCapabilities = loadedCapabilities?.externalBots
                    if (capabilities?.isFailure == true) {
                        item(key = "external-bots-capabilities-error") {
                            ConnectionRowCard(
                                title = ConnectionsCopy.CAPABILITIES_ERROR_TITLE,
                                subtitle = connectionFailure(capabilities?.exceptionOrNull()),
                                statusText = "오류",
                                actionLabel = "다시 시도",
                                onActionClick = { refresh++ },
                                modifier = Modifier.testTag("connections-capabilities-error"),
                            )
                        }
                    }
                    item(key = "external-bots-policy") {
                        ConnectionRowCard(
                            title = ConnectionsCopy.EXTERNAL_BOT_CAPABILITY,
                            subtitle = ConnectionsCopy.EXTERNAL_BOT_POLICY_BODY,
                            secondaryNote = externalBotPolicyNoteKo(externalBotCapabilities),
                            secondaryNoteMaxLines = Int.MAX_VALUE,
                            modifier = Modifier.testTag("connections-external-bot-policy"),
                        )
                    }
                    if (!revokeNotice.isNullOrBlank()) {
                        item(key = "external-bots-revoke-notice") {
                            NaraNote(
                                title = revokeNotice.orEmpty(),
                                icon = DsIcons.Info,
                                modifier = Modifier.testTag("connections-external-bot-notice"),
                            )
                        }
                    }
                    if (externalBots.isEmpty()) {
                        item(key = "external-bots-empty") {
                            ConnectionRowCard(
                                title = ConnectionsCopy.EXTERNAL_BOT_EMPTY_TITLE,
                                subtitle = ConnectionsCopy.EXTERNAL_BOT_EMPTY_BODY,
                                modifier = Modifier.testTag("connections-external-bot-empty"),
                            )
                        }
                    } else {
                        item(key = "external-bots-list-label") { SectionLabel("외부 봇 · ${externalBots.size}") }
                        items(externalBots, key = { it.id }) { bot ->
                            ConnectionRowCard(
                                title = bot.name,
                                subtitle = "${bot.permissionLabel} · ${bot.roomSummaryLabel}",
                                statusText = bot.statusLabel,
                                secondaryNote = if (onRevokeExternalBot == null) {
                                    ConnectionsCopy.REVOKE_DESKTOP_ONLY_BODY
                                } else null,
                                actionLabel = if (onRevokeExternalBot != null) {
                                    ConnectionsCopy.REVOKE_ACTION
                                } else null,
                                onActionClick = if (onRevokeExternalBot != null) {
                                    { revokeTarget = bot }
                                } else null,
                                modifier = Modifier.testTag("connections-external-bot-${bot.id}"),
                            )
                        }
                    }
                    val catalog = externalBotCapabilities?.catalog.orEmpty()
                    if (catalog.isNotEmpty()) {
                        item(key = "external-bots-catalog-label") {
                            SectionLabel("${ConnectionsCopy.EXTERNAL_BOT_CATALOG_SECTION} · ${catalog.size}")
                        }
                        items(catalog, key = { "catalog:${it.id}" }) { entry ->
                            ConnectionRowCard(
                                title = externalBotCatalogNameKo(entry.id),
                                subtitle = ConnectionsCopy.EXTERNAL_BOT_DESKTOP_ONLY_BODY,
                                statusText = externalBotCatalogStatusKo(entry.status),
                                modifier = Modifier.testTag("connections-external-bot-catalog-${entry.id}"),
                            )
                        }
                    }
                }
            }
        }
    }

    if (onRevokeExternalBot != null) {
        revokeTarget?.let { target ->
            val confirmRevoke = {
                onRevokeExternalBot(target.id)
                revokeNotice = "${target.name} 연결 해제를 요청했어요."
                revokeTarget = null
            }
            val dismissRevoke = { revokeTarget = null }
            NaraAlert(
                spec = NaraAlertSpec(
                    title = ConnectionsCopy.REVOKE_CONFIRM_TITLE,
                    body = "${target.name}: ${ConnectionsCopy.REVOKE_CONFIRM_BODY}",
                    confirmLabel = ConnectionsCopy.REVOKE_ACTION,
                    cancelLabel = "취소",
                    onConfirm = confirmRevoke,
                    onDismiss = dismissRevoke,
                ),
                onConfirm = confirmRevoke,
                onDismiss = dismissRevoke,
            )
        }
    }
}

@Composable
private fun ConnectionDetail(
    entry: ServiceEntry,
    projects: List<RegisteredProject>,
    bots: List<BotSummary>,
    close: () -> Unit,
    modifier: Modifier,
    onCloseSettings: (() -> Unit)?,
    onOpenApprovals: (() -> Unit)?,
    onRetryCapabilities: () -> Unit,
) {
    var project by remember { mutableStateOf<String?>(null) }
    var bot by remember { mutableStateOf<String?>(null) }
    val projectName = projects.firstOrNull { it.projectId == project }?.name ?: "대화"
    val botName = bots.firstOrNull { it.botId == bot }?.displayName ?: "연결 안 함"
    BackHandler { close() }

    Column(modifier.fillMaxSize().background(AgentFlowTokens.colors.bg)) {
        ConnectionHeader(
            title = entry.title,
            onBack = close,
            onCloseSettings = onCloseSettings,
        )
        ScreenList(Modifier.weight(1f), AgentFlowSpacing.s3u) {
            item {
                ConnectionRowCard(
                    title = entry.status,
                    subtitle = entry.detail,
                    secondaryNote = entry.preservedSettingsNote,
                    modifier = Modifier.testTag("connections-detail-summary"),
                )
            }
            entry.tool?.let { tool ->
                item {
                    ConnectionRowCard(
                        title = "${tool.publisher} · ${tool.transport}",
                        subtitle = tool.summary,
                        statusText = if (tool.risk == "read_only") "읽기 전용" else "변경 전 확인",
                    )
                }
            }
            entry.install?.let { install ->
                item {
                    ConnectionRowCard(
                        title = "적용 범위",
                        subtitle = mcpBotScopeLabel(install.botCount),
                        modifier = Modifier.testTag("connections-detail-mcp-scope"),
                    )
                }
            }
            entry.account?.let { account ->
                item {
                    ConnectionRowCard(
                        title = account.transportLabelKo,
                        subtitle = listOfNotNull(
                            account.accountLabel,
                            if (account.boundBotCount > 0) "연결된 봇 ${account.boundBotCount}개" else null,
                        ).joinToString(" · ").ifBlank { "계정 상태 확인됨" },
                    )
                }
            }
            when {
                entry.canApproveSend -> {
                    item {
                        if (onOpenApprovals != null) {
                            SecondaryActionButton(
                                label = ConnectionsCopy.SEND_APPROVAL_ACTION,
                                onClick = onOpenApprovals,
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .heightIn(min = NaraTouchMetrics.touchTarget)
                                    .testTag("connections-detail-send-approval"),
                            )
                        } else {
                            ConnectionRowCard(
                                title = ConnectionsCopy.SEND_APPROVAL_ACTION,
                                subtitle = ConnectionsCopy.SEND_APPROVAL_HINT,
                                modifier = Modifier.testTag("connections-detail-send-approval"),
                            )
                        }
                    }
                }
                entry.resolvedKind != null && entry.serverCapability == null -> {
                    item {
                        ConnectionRowCard(
                            title = ConnectionsCopy.CAPABILITIES_ERROR_TITLE,
                            subtitle = ConnectionsCopy.CAPABILITIES_ERROR_SUBTITLE,
                            actionLabel = "다시 시도",
                            onActionClick = onRetryCapabilities,
                            modifier = Modifier.testTag("connections-detail-capabilities-unverified"),
                        )
                    }
                }
                entry.account == null &&
                    (entry.resolvedKind == ExternalConnectorKind.GMAIL || entry.resolvedKind == ExternalConnectorKind.THREADS) &&
                    entry.serverCapability?.canSendAfterApproval == true &&
                    entry.capability != null -> {
                    item {
                        ConnectionRowCard(
                            title = entry.capability.summaryKo,
                            subtitle = ConnectionsCopy.DESKTOP_ONLY_NOTICE,
                            modifier = Modifier.testTag("connections-detail-unconnected"),
                        )
                    }
                }
                entry.resolvedKind == ExternalConnectorKind.GMAIL && entry.account != null && !entry.canApproveSend -> {
                    item {
                        ConnectionRowCard(
                            title = ConnectionsCopy.GMAIL_READ_ONLY_CAPABILITY,
                            subtitle = ConnectionsCopy.READ_ONLY_CHANNEL_HINT,
                            modifier = Modifier.testTag("connections-detail-gmail-readonly"),
                        )
                    }
                }
                entry.resolvedKind == ExternalConnectorKind.THREADS && entry.account != null && !entry.canApproveSend -> {
                    item {
                        ConnectionRowCard(
                            title = ConnectionsCopy.THREADS_READ_ONLY_CAPABILITY,
                            subtitle = ConnectionsCopy.READ_ONLY_CHANNEL_HINT,
                            modifier = Modifier.testTag("connections-detail-threads-readonly"),
                        )
                    }
                }
                entry.capability?.readOnlyMode == true -> {
                    item {
                        ConnectionRowCard(
                            title = entry.capability.summaryKo,
                            subtitle = ConnectionsCopy.READ_ONLY_CHANNEL_HINT,
                        )
                    }
                }
                entry.capability?.canDraft == true && !entry.capability.supportsOutboundSend -> {
                    item {
                        ConnectionRowCard(
                            title = entry.capability.summaryKo,
                            subtitle = ConnectionsCopy.DRAFT_ONLY_CHANNEL_HINT,
                        )
                    }
                }
            }
            if (entry.install == null && entry.account == null) {
                item {
                    SectionLabel("사용할 프로젝트 미리 보기")
                    ChoiceMenu(listOf(null) + projects, projectName, { it?.name ?: "대화" }) { project = it?.projectId }
                    SectionLabel("사용할 봇 미리 보기")
                    ChoiceMenu(listOf(null) + bots, botName, { it?.displayName ?: "연결 안 함" }) { bot = it?.botId }
                    ConnectionLabel("선택은 이 화면에서만 미리 봅니다.")
                }
            } else {
                item {
                    ConnectionRowCard(
                        title = ConnectionsCopy.REVOKE_ACTION,
                        subtitle = ConnectionsCopy.REVOKE_DESKTOP_ONLY_BODY,
                        statusText = "Mac 전용",
                        modifier = Modifier.testTag("connections-detail-revoke-mac-only"),
                    )
                }
            }
            item { DesktopOnlyConnectionsNotice() }
        }
    }
}
