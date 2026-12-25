package com.agentflow.mobile.ui.screens

import android.Manifest
import android.os.Build
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.hilt.lifecycle.viewmodel.compose.hiltViewModel
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.agentflow.mobile.BuildConfig
import com.agentflow.mobile.notification.hasNotificationPermission
import com.agentflow.mobile.core.designsystem.components.AuthorityEntry
import com.agentflow.mobile.core.designsystem.components.CollapsibleDiagnosticsCard
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.DsSwitch
import com.agentflow.mobile.core.designsystem.components.KeyValueRow
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.ScreenTitle
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.SettingsRow
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacyRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacySpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.AccountFailoverUiState
import com.agentflow.mobile.core.model.ProviderAccountItem
import com.agentflow.mobile.core.model.BudgetLevel
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.core.model.ConnectorHealthSummary
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.IncidentDraftRow
import com.agentflow.mobile.core.model.IncidentOverview
import com.agentflow.mobile.core.model.LimitLevel
import com.agentflow.mobile.core.model.PrimaryUiLabels
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.core.model.UpdateAccessPolicy
import com.agentflow.mobile.core.model.UpdatesUiState
import com.agentflow.mobile.core.model.UsageSnapshot
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.navigation.SettingsStart
import com.agentflow.mobile.prefs.DevicePrefsState
import com.agentflow.mobile.prefs.DisplayMode
import com.agentflow.mobile.push.approvalAlertWording
import com.agentflow.mobile.ui.BiometricAuthGate
import com.agentflow.mobile.ui.UiFormat
import com.agentflow.mobile.ui.components.LocalMobileMenu
import com.agentflow.mobile.ui.components.SubscriptionLinks
import com.agentflow.mobile.viewmodel.ConnectorsUiState
import com.agentflow.mobile.viewmodel.UpdatesViewModel
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import java.time.LocalTime
import com.agentflow.mobile.core.model.BotSummary
import kotlinx.coroutines.flow.Flow

@Composable
fun SettingsScreen(
    host: HostProfile?,
    serverVersion: String?,
    reachable: Boolean,
    prefs: DevicePrefsState,
    onNotifications: (Boolean) -> Unit,
    onReadAloud: (Boolean) -> Unit,
    onQuietHours: (Boolean) -> Unit,
    onQuietRange: (LocalTime, LocalTime) -> Unit,
    onDisplayMode: (DisplayMode) -> Unit,
    onFollowUps: (Boolean) -> Unit,
    onProjects: () -> Unit,
    onSchedules: () -> Unit,
    onBots: () -> Unit,
    writable: Boolean,
    workspace: WorkspaceViewModel,
    onOpenScope: () -> Unit,
    onOpenUsage: () -> Unit,
    onOpenIncidents: () -> Unit,
    onOpenHealthStudio: () -> Unit = {},
    onOpenPersonalAssistant: () -> Unit = {},
    onOpenReference: (String) -> Unit,
    onOpenPairing: () -> Unit,
    onSignOut: () -> Unit,
    devices: Loadable<com.agentflow.mobile.core.model.DeviceOverview>,
    nowMs: Long,
    onLoadDevices: () -> Unit,
    onRevokeCurrentDevice: () -> Unit,
    onRegisterBiometric: () -> Unit,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
    bots: List<BotSummary> = emptyList(),
    accountFailoverState: () -> AccountFailoverUiState = { AccountFailoverUiState() },
    onLoadAccountFailover: () -> Unit = {},
    onSelectConversationAccount: ((ProviderAccountItem) -> Unit)? = null,
    updatesState: UpdatesUiState? = null,
    onRefreshUpdates: (() -> Unit)? = null,
    onRequestProviderCliUpdate: ((ProviderId) -> Unit)? = null,
    projects: List<RegisteredProject> = emptyList(),
    start: SettingsStart = SettingsStart.INDEX,
    afParityViewModel: com.agentflow.mobile.viewmodel.AfParityViewModel? = null,
    hosts: List<HostProfile> = emptyList(),
    hostsBusy: Boolean = false,
    onSwitchHost: (String) -> Unit = {},
    onRemoveHost: (String) -> Unit = {},
    realtimeEvents: Flow<DeskRealtimeEvent>? = null,
) {
    val tokens = AgentFlowTokens.colors
    val context = LocalContext.current
    val resolvedUpdates = if (updatesState == null) {
        rememberHiltUpdatesBinding(host)
    } else {
        Triple(
            updatesState,
            onRefreshUpdates ?: {},
            onRequestProviderCliUpdate ?: {},
        )
    }
    val effectiveUpdatesState = resolvedUpdates.first
    val effectiveOnRefreshUpdates = resolvedUpdates.second
    val effectiveOnRequestProviderCliUpdate = resolvedUpdates.third
    androidx.compose.runtime.LaunchedEffect(host?.id) { if (host != null) onLoadDevices() }
    val strongAvailable = remember(context) { BiometricAuthGate.isStrongAvailable(context) }
    // 등록됨 means the host holds this device's key; the phone cannot claim it on its own.
    val keyRegistered: Boolean? = (devices as? Loadable.Loaded)?.value?.devices?.firstOrNull { it.isCurrent }?.biometricKeyRegistered
    val lifecycleOwner = LocalLifecycleOwner.current
    var osNotificationsGranted by remember(context) { mutableStateOf(context.hasNotificationPermission()) }
    DisposableEffect(lifecycleOwner, context) {
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_RESUME) {
                osNotificationsGranted = context.hasNotificationPermission()
            }
        }
        lifecycleOwner.lifecycle.addObserver(observer)
        onDispose { lifecycleOwner.lifecycle.removeObserver(observer) }
    }
    val permission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        osNotificationsGranted = granted && context.hasNotificationPermission()
        onNotifications(granted)
    }
    var confirmSignOut by rememberSaveable(host?.id) { mutableStateOf(false) }
    var page by rememberSaveable(start) {
        mutableStateOf(
            when (start) {
                SettingsStart.INDEX -> null
                SettingsStart.FLOW -> SettingsPage.FLOW
                SettingsStart.CHANNELS -> SettingsPage.CHANNELS
            },
        )
    }
    var query by rememberSaveable { mutableStateOf("") }
    var quiet by rememberSaveable { mutableStateOf(false) }
    var account by remember(host?.id) { mutableStateOf(false) }
    var images by remember(host?.id) { mutableStateOf(false) }
    var accountCreated by remember(host?.id) { mutableStateOf(false) }
    var modelsTab by rememberSaveable(host?.id) { mutableStateOf("accounts") }
    var workspacePage by remember(host, page) { mutableStateOf<String?>(null) }
    val configuration = LocalConfiguration.current
    val current = page
    if (current == null) {
        SettingsIndex(query, { query = it }, onBack, { next ->
            when (next) {
                SettingsPage.BOTS -> onBots()
                SettingsPage.COST -> onOpenUsage()
                SettingsPage.INCIDENTS -> onOpenIncidents()
                else -> page = next
            }
        }, modifier)
        return
    }
    BackHandler { page = null }
    if (current == SettingsPage.CHANNELS && host != null) {
        androidx.compose.runtime.key(host) {
            ConnectionBrowser(host, workspace, projects, bots, onOpenPairing, { page = SettingsPage.DEVICES }, { page = null }, modifier, onCloseSettings = onBack)
        }
        return
    }
    if (host != null && current == SettingsPage.FLOW && workspacePage != null) {
        BackHandler { workspacePage = null }
        androidx.compose.runtime.key(host) {
            if (workspacePage == "구성") {
                AgentConfiguration(host, workspace, projects, { workspacePage = null }, { page = SettingsPage.CHANNELS }, onOpenHealthStudio, modifier, onCloseSettings = onBack)
            } else {
                FlowBrowser(
                    host,
                    workspace,
                    projects,
                    bots,
                    { workspacePage = null },
                    onBots,
                    onSchedules,
                    onProjects,
                    modifier,
                    onCloseSettings = onBack,
                    realtimeEvents = realtimeEvents,
                )
            }
        }
        return
    }
    if (current == SettingsPage.REVIEW) {
        CodeReviewSettingsRoute(
            host,
            writable,
            onBack = { page = null },
            onOpenPairing = onOpenPairing,
            modifier = modifier,
            afParityViewModel = afParityViewModel,
            onCloseSettings = onBack,
        )
        return
    }
    if (current == SettingsPage.APPROVED_MEMORY) {
        ApprovedMemoriesRoute(
            host = host,
            projects = projects,
            writable = writable,
            onBack = { page = null },
            onCloseSettings = onBack,
            onOpenPairing = onOpenPairing,
            modifier = modifier,
        )
        return
    }
    SettingsLayerList(onClose = onBack, modifier = modifier, onBack = { page = null }) {
        item { ScreenTitle(current.title, subtitle = current.detail) }
        if (current == SettingsPage.GENERAL) {
            item { SectionLabel("화면 테마") }
            item {
                DisplayMode.entries.forEach { mode ->
                    SettingsRow(mode.label, subtitle = if (prefs.displayMode == mode) "선택됨" else null, onClick = { onDisplayMode(mode) })
                }
                SettingsRow("표시 언어", subtitle = "한국어")
                SettingsRow("후속 제안 표시", subtitle = "홈에서 답변 아래에 다음 질문을 표시합니다.",
                    trailing = { DsSwitch(prefs.followUps, onFollowUps) })
                SettingsRow("앱 정보", onClick = { page = SettingsPage.ABOUT })
                if (host != null && writable && reachable) {
                    ReplyStyleSettings(host)
                }
            }
        }
        if (current == SettingsPage.KEYS) {
            item {
                listOf("프로젝트 대화" to "2", "홈" to "3", "확인" to "5", "봇 대화" to "6", "전체 대화 검색" to "K", "설정" to ",").forEach { (name, key) ->
                    SettingsRow(name, subtitle = "Ctrl / Command + $key")
                }
            }
        }
        if (current == SettingsPage.ACCESS) {
            item {
                SettingsRow("권한 범위", subtitle = host?.scope?.let { PrimaryUiLabels.mobileScopeLabelKo(it) }, onClick = onOpenScope)
                SettingsRow(
                    title = "기기 조회 · 외부 작업 확인",
                    subtitle = "일정 바쁨 구간·선택 연락처 공유, 외부 작업 승인 및 웹 인계 상태",
                    onClick = onOpenPersonalAssistant,
                )
                SettingsRow("프로젝트 관리", onClick = onProjects)
                SettingsRow("확인 기준", subtitle = PrimaryUiLabels.APPROVAL_MODES_SUMMARY, leading = DsIcons.Shield, locked = true)
                SettingsRow("네트워크 접근", leading = DsIcons.QrGrid, locked = true)
            }
        }
        if (current == SettingsPage.ALERTS) {
        item { SectionLabel("이 기기") }
        item {
            DsCard(contentPadding = 0) {
                Column(modifier = Modifier.padding(horizontal = AgentFlowLegacySpacing.dp15)) {
                    SettingsRow(
                        title = "알림",
                        subtitle = if (prefs.notificationsEnabled && !osNotificationsGranted) {
                            "기기 알림 권한이 꺼져 있어요. 스위치를 눌러 권한을 허용하세요."
                        } else {
                            approvalAlertWording()
                        },
                        trailing = {
                            DsSwitch(prefs.notificationsEnabled && osNotificationsGranted, { on ->
                                if (on && Build.VERSION.SDK_INT >= 33 && !osNotificationsGranted) {
                                    permission.launch(Manifest.permission.POST_NOTIFICATIONS)
                                } else {
                                    osNotificationsGranted = context.hasNotificationPermission()
                                    onNotifications(on)
                                }
                            })
                        },
                    )
                    HorizontalDivider(color = tokens.line)
                    SettingsRow(
                        title = "지문 인증",
                        subtitle = "결제·영구 삭제 승인과 전체 봇 멈춤 해제에 필수",
                        trailing = {
                            when (keyRegistered) {
                                true -> StatusPill("등록됨", StatusTone.DONE)
                                false -> StatusPill("미등록", StatusTone.NEEDS)
                                null -> StatusPill("확인 중", tokens.fg3)
                            }
                        },
                    )
                    HorizontalDivider(color = tokens.line)
                    SettingsRow(
                        title = "음성 읽기",
                        subtitle = "턴이 끝나면 마지막 메시지를 읽어 줍니다",
                        trailing = { DsSwitch(prefs.readAloud, onReadAloud) },
                    )
                    HorizontalDivider(color = tokens.line)
                    SettingsRow(
                        title = "조용한 시간",
                        subtitle = "${prefs.quietStart} ~ ${prefs.quietEnd}",
                        subtitleMono = true,
                        trailing = { DsSwitch(prefs.quietHours, onQuietHours) },
                    )
                    SettingsRow("시간 설정", onClick = { quiet = true })
                }
            }
        }
        }
        if (current == SettingsPage.DEVICES) {
        item { SettingsRow("지문 인증", subtitle = when (keyRegistered) {
            true -> "등록됨"
            false -> "미등록"
            null -> "미확인"
        }) }
        if (keyRegistered == false && writable) {
            item {
                if (strongAvailable) {
                    PrimaryActionButton("지문 인증 등록", onRegisterBiometric, Modifier.fillMaxWidth(), icon = DsIcons.Fingerprint)
                } else {
                    NoticeBox("이 기기에 지문이 등록돼 있지 않습니다", "설정 앱에서 지문을 등록한 뒤 다시 오세요.", tone = NoticeTone.WARN)
                }
            }
        }
        item { SectionLabel("연결") }
        if (host == null) {
            item { NoticeBox("연결된 호스트가 없습니다", "기기를 연결하면 승인과 검토를 할 수 있습니다.") }
            item { PrimaryActionButton("기기 연결", onOpenPairing, Modifier.fillMaxWidth()) }
        } else {
            item {
                DsCard(contentPadding = 0) {
                    Column(modifier = Modifier.padding(horizontal = AgentFlowLegacySpacing.dp15)) {
                        SettingsRow(
                            title = "호스트",
                            subtitle = "연결된 컴퓨터",
                            trailing = { StatusPill(if (reachable) "연결됨" else "응답 없음", if (reachable) StatusTone.DONE else StatusTone.NEEDS) },
                        )
                        HorizontalDivider(color = tokens.line)
                        SettingsRow(
                            title = "권한 범위",
                            subtitle = PrimaryUiLabels.mobileScopeLabelKo(host.scope),
                            onClick = onOpenScope,
                        )
                        HorizontalDivider(color = tokens.line)
                        SettingsRow(
                            title = "연결 해제",
                            subtitle = "이 모바일 기기의 연결만 끊습니다. 호스트 CLI 로그인과 계정은 유지됩니다.",
                            onClick = { confirmSignOut = true },
                        )
                    }
                }
            }
        }
        if (hosts.isNotEmpty()) {
            item { SectionLabel("등록한 컴퓨터") }
            item(key = "registered-hosts") {
                RegisteredHostsCard(
                    hosts = hosts,
                    activeHostId = host?.id,
                    busy = hostsBusy,
                    onSwitchHost = onSwitchHost,
                    onRemoveHost = onRemoveHost,
                )
            }
        }
        if (host != null) item { DevicesSection(devices, nowMs, onLoadDevices, onRevokeCurrentDevice) }
        item {
            SettingsRow(
                title = "CLI 업데이트 · 도구별 버전 보기",
                subtitle = "설정 → 모델 · 계정 → CLI 업데이트에서 도구별 버전을 확인합니다",
                onClick = {
                    modelsTab = "cli-updates"
                    page = SettingsPage.MODELS
                },
                modifier = Modifier.testTag("settings-devices-open-cli-updates"),
            )
        }
        item {
            UpdateStatusSection(
                host = host,
                fallbackServerVersion = serverVersion,
                updatesState = effectiveUpdatesState,
                onRefreshUpdates = effectiveOnRefreshUpdates,
                onRequestProviderCliUpdate = effectiveOnRequestProviderCliUpdate,
                onOpenCliUpdatesSettings = null,
            )
        }
        item {
            SettingsRow(
                title = "이 기기 QR 연결",
                subtitle = "채널 페어링과 별개 · QR 코드로 이 기기를 Mac에 연결합니다",
                leading = DsIcons.QrGrid,
                onClick = onOpenPairing,
                modifier = Modifier.testTag("settings-devices-qr-pairing"),
            )
        }
        item { SettingsRow("앱 정보", subtitle = BuildConfig.VERSION_NAME, onClick = { page = SettingsPage.ABOUT }) }
        }
        if (host == null && (current == SettingsPage.MODELS || current == SettingsPage.CHANNELS)) {
            item { SettingsRow("기기 연결", subtitle = "연결한 뒤 작업 공간 설정을 확인하세요.", onClick = onOpenPairing) }
        }
        if (host != null && current == SettingsPage.MODELS) {
            item {
                Row(
                    modifier = Modifier.fillMaxWidth().testTag("settings-models-tabs"),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                ) {
                    TextButton(
                        onClick = { modelsTab = "accounts" },
                        modifier = Modifier.testTag("settings-models-tab-accounts"),
                    ) { Text(if (modelsTab == "accounts") "✓ 연결 계정" else "연결 계정") }
                    TextButton(
                        onClick = { modelsTab = "cli-updates" },
                        modifier = Modifier.testTag("settings-models-tab-cli-updates"),
                    ) { Text(if (modelsTab == "cli-updates") "✓ CLI 업데이트" else "CLI 업데이트") }
                }
            }
            if (modelsTab == "cli-updates") {
                item(key = "models-cli-updates-slot") {
                    ProviderCliUpdatesReadOnlySection(
                        host = host,
                        updatesState = effectiveUpdatesState,
                        onRefreshUpdates = effectiveOnRefreshUpdates,
                    )
                }
            } else {
                item {
                    SectionLabel("역할별 기본 모델")
                    SettingsRow("총괄", subtitle = "홈에서 여러 프로젝트의 요청을 조율합니다.", locked = true)
                    SettingsRow("프로젝트 매니저", subtitle = "프로젝트별 새 세션 기본값", onClick = onProjects)
                    SettingsRow("이미지와 보조 모델", onClick = { images = true })
                }
                item {
                    SectionLabel("연결 계정")
                    val actions = LocalMobileMenu.current
                    if (reachable && actions?.host == host) SubscriptionLinks(actions) {}
                    else SettingsRow("연결을 확인하세요", onClick = onOpenPairing)
                }
                item(key = "account-failover-panel", contentType = "account-failover-panel") {
                    val allowSwitch = writable && accountFailoverState().allowConversationAccountSwitch
                    AccountFailoverSectionPanel(
                        stateProvider = accountFailoverState,
                        onRetryLoad = onLoadAccountFailover,
                        hostName = host.displayName,
                        canSwitchConversationAccount = allowSwitch,
                        onSelectConversationAccount = if (allowSwitch) onSelectConversationAccount else null,
                    )
                }
            }
        }
        if (current == SettingsPage.FLOW) {
        item {
            SectionLabel("프로젝트 작업")
            if (host == null) SettingsRow("기기 연결", onClick = onOpenPairing)
            else {
                SettingsRow("코딩 작업 흐름", subtitle = "작업 단계와 순서, 봇과 실행 기록", onClick = { workspacePage = "흐름" })
                SettingsRow("에이전트 구성", subtitle = "프로젝트 지침, MCP 서버, 권한, 훅, 스킬", onClick = { workspacePage = "구성" })
            }
            SettingsRow("연결 · 채널", subtitle = "외부 수신과 허용 범위", onClick = { page = SettingsPage.CHANNELS })
            SettingsRow("예약 작업", subtitle = "봇별 일정과 자동화", onClick = onSchedules)
            SettingsRow("프로젝트 작업과 PR", onClick = onProjects)
        }
        item { SectionLabel("읽기 전용 화면") }
        item {
            DsCard(contentPadding = 0) {
                Column(modifier = Modifier.padding(horizontal = AgentFlowLegacySpacing.dp15)) {
                    SettingsRow(title = "사용량", leading = DsIcons.Gauge, onClick = onOpenUsage)
                    HorizontalDivider(color = tokens.line)
                    SettingsRow(title = "안전·장애 이력", leading = DsIcons.Warning, onClick = onOpenIncidents)
                    HorizontalDivider(color = tokens.line)
                    SettingsRow(
                        title = "봇·스킬 운영 점검",
                        subtitle = "봇 실행 상태, 문제 재현, 스킬 자동 개선",
                        leading = DsIcons.Layers,
                        onClick = onOpenHealthStudio,
                        modifier = Modifier.testTag("settings-open-health-studio"),
                    )
                }
            }
        }
        }
        if (current == SettingsPage.ABOUT) {
        item { SectionLabel("정보") }
        item {
            DsCard {
                KeyValueRow("Android 앱", "AgentFlow Mobile ${effectiveUpdatesState.androidApp.installedVersion.ifBlank { BuildConfig.VERSION_NAME }}")
                KeyValueRow("앱 업데이트", effectiveUpdatesState.androidApp.channelLabel)
                KeyValueRow(
                    "원격 Desk 서버",
                    UpdateAccessPolicy.serverDiagnosticsSummary(
                        fallbackServerVersion = serverVersion,
                        status = effectiveUpdatesState.overview.serverUpdate,
                        healthyCache = effectiveUpdatesState.overview.serverHealthyCache,
                        error = effectiveUpdatesState.overview.serverUpdateError,
                    ),
                )
                KeyValueRow(
                    "원격 서버 CLI",
                    UpdateAccessPolicy.cliDiagnosticsSummary(
                        tools = effectiveUpdatesState.overview.providerCliTools,
                        setupError = effectiveUpdatesState.overview.setupError,
                    ),
                )
                Text(
                    "계정도 원격 수집도 없습니다. MIT 라이선스.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg3,
                )
            }
        }
        }
        if (current == SettingsPage.DEVICES) {
        item {
            CollapsibleDiagnosticsCard(
                title = "문제 해결 정보",
                subtitle = "앱·서버·CLI 버전, 화면 크기, 권한과 연결 상태",
                entries = buildList {
                    add(AuthorityEntry("Android 앱 (스토어)", effectiveUpdatesState.androidApp.installedVersion.ifBlank { BuildConfig.VERSION_NAME }))
                    add(AuthorityEntry("화면 크기", "${configuration.screenWidthDp} × ${configuration.screenHeightDp} dp"))
                    add(AuthorityEntry("연결", if (reachable) "연결됨" else "응답 없음"))
                    host?.let { add(AuthorityEntry("권한", PrimaryUiLabels.mobileScopeLabelKo(it.scope))) }
                    add(
                        AuthorityEntry(
                            "Desk 서버",
                            UpdateAccessPolicy.serverDiagnosticsSummary(
                                fallbackServerVersion = serverVersion?.takeIf { it.matches(Regex("""[0-9]+(?:\.[0-9]+){1,3}""")) },
                                status = effectiveUpdatesState.overview.serverUpdate,
                                healthyCache = effectiveUpdatesState.overview.serverHealthyCache,
                                error = effectiveUpdatesState.overview.serverUpdateError,
                            ),
                        ),
                    )
                    add(
                        AuthorityEntry(
                            "원격 CLI",
                            UpdateAccessPolicy.cliDiagnosticsSummary(
                                tools = effectiveUpdatesState.overview.providerCliTools,
                                setupError = effectiveUpdatesState.overview.setupError,
                            ),
                        ),
                    )
                    add(
                        AuthorityEntry(
                            "원격 설치 경계",
                            UpdateAccessPolicy.remoteInstallBoundarySummary(
                                scope = host?.scope ?: effectiveUpdatesState.activeScope,
                                overview = effectiveUpdatesState.overview,
                            ),
                        ),
                    )
                },
                footer = {
                    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u)) {
                        listOf(
                            "capabilities" to "모바일 능력 경계",
                            "tabs" to "탭 네비게이션",
                            "badges" to "상태 배지",
                            "buttons" to "버튼·결과 코드",
                            "characters" to "봇 캐릭터",
                            "tokens" to "토큰·탭 타깃",
                        ).forEach { (page, label) ->
                            SettingsRow(title = label, onClick = { onOpenReference(page) })
                        }
                    }
                },
            )
        }
        }
    }

    if (quiet) QuietRangeDialog(prefs, { quiet = false }, onQuietRange)
    if (account && host != null && writable) {
        AccountDialog({ account = false }) { edit ->
            workspace.apply(host, edit).onSuccess { accountCreated = true; onLoadAccountFailover() }
        }
    }
    if (images && host != null) ImageDialog(host, workspace, writable) { images = false }
    if (confirmSignOut) {
        AlertDialog(
            onDismissRequest = { confirmSignOut = false },
            title = { Text("연결을 끊을까요?") },
            text = { Text("이 기기에서 작업 상태와 확인 요청을 더 이상 볼 수 없습니다. 다시 연결하려면 새 QR이 필요합니다.") },
            confirmButton = { TextButton({ confirmSignOut = false; onSignOut() }) { Text("연결 해제") } },
            dismissButton = { TextButton({ confirmSignOut = false }) { Text("취소") } },
        )
    }
}

@Composable
private fun rememberHiltUpdatesBinding(
    host: HostProfile?,
): Triple<UpdatesUiState, () -> Unit, (ProviderId) -> Unit> {
    val viewModel: UpdatesViewModel = hiltViewModel()
    val state by viewModel.state.collectAsStateWithLifecycle()
    androidx.compose.runtime.LaunchedEffect(host?.id, host?.baseUrl, host?.scope, host?.pairedAtEpochMs) {
        viewModel.syncConnectionAndLoad(host)
    }
    return Triple(state, viewModel::refreshCheck, viewModel::requestProviderCliUpdate)
}

@Composable
fun ScopeScreen(host: HostProfile?, onBack: () -> Unit, modifier: Modifier = Modifier, onCloseSettings: (() -> Unit)? = null) {
    SettingsLayerList(onCloseSettings, modifier, onBack) {
        item { ScreenTitle("권한 범위") }
        item { PermissionSummaryCard(host?.scope) }
        item { ScopeBlockedList() }
    }
}

@Composable
fun UsageScreen(
    state: Loadable<UsageSnapshot>,
    nowMs: Long,
    onRetry: () -> Unit,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
    onBudget: (suspend (Double) -> Result<String>)? = null,
    onCloseSettings: (() -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    var editing by rememberSaveable { mutableStateOf(false) }
    if (editing && onBudget != null) {
        BudgetDialog({ editing = false }) { amount -> onBudget(amount).onSuccess { onRetry() } }
    }
    SettingsLayerList(onCloseSettings, modifier, onBack) {
        item { ScreenTitle("사용량") }
        when (state) {
            Loadable.Idle, Loadable.Loading -> item { Text("불러오는 중", style = MaterialTheme.typography.bodyMedium, color = tokens.fg3) }
            is Loadable.Failed -> {
                item { NoticeBox("사용량을 불러오지 못했습니다", state.message, tone = NoticeTone.DANGER) }
                item { PrimaryActionButton("다시 시도", onRetry, Modifier.fillMaxWidth()) }
            }
            is Loadable.Loaded -> {
                val u = state.value
                item { Text(u.rangeLabel, style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace), color = tokens.fg3) }
                item {
                    DsCard {
                        Text(if (u.isApiEquivalent) "API 환산 비용" else "비용", style = MaterialTheme.typography.labelLarge, color = tokens.fg3)
                        Text(u.totalCostUsd?.let { UiFormat.usd(it) } ?: "미확인", style = MaterialTheme.typography.displaySmall, color = tokens.fg)
                        Text("${u.perDayUsd?.let { UiFormat.usd(it) } ?: "미확인"}/일 · ${u.billingLabel}", style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace), color = tokens.fg2)
                        if (u.isApiEquivalent) {
                            Text(
                                "구독 로그인이라 이 금액은 같은 작업을 API로 돌렸을 때의 추정치이고, 실제 청구액이 아닙니다.",
                                style = MaterialTheme.typography.bodyMedium,
                                color = tokens.fg3,
                            )
                        }
                    }
                }
                if (u.dailyCostUsd.isNotEmpty()) {
                    item { SectionLabel("지난 ${u.dailyCostUsd.size}일") }
                    item { DailyBars(u.dailyCostUsd, u.dailyLabels) }
                }
                item { SectionLabel("구독 한도") }
                if (u.windows.isEmpty()) {
                    item { NoticeBox("관측된 구독 한도가 없습니다", "프로바이더가 한도를 알려 주면 표시합니다.", emphasized = false) }
                }
                items(
                    count = u.windows.size,
                    key = { index ->
                        val w = u.windows[index]
                        "${w.key.ifBlank { w.label }}:$index"
                    },
                ) { index ->
                    val w = u.windows[index]
                    DsCard {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                text = w.label,
                                modifier = Modifier.weight(1f),
                                style = MaterialTheme.typography.titleMedium,
                                color = tokens.fg,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            val (text, textColor) = when {
                                w.level == LimitLevel.LIMITED -> "한도 도달" to tokens.accessibleToneTextColor(StatusTone.FAILED)
                                w.usedPercent != null -> "${w.usedPercent}% 사용" to if (w.level == LimitLevel.WARNING) tokens.accessibleToneTextColor(StatusTone.NEEDS) else tokens.fg3
                                else -> "미확인" to tokens.fg3
                            }
                            Text(
                                text = text,
                                style = MaterialTheme.typography.titleMedium.copy(fontFamily = FontFamily.Monospace),
                                color = textColor,
                                maxLines = 1,
                                softWrap = false,
                            )
                        }
                        val usedPercent = w.usedPercent
                        if (usedPercent != null) {
                            ProgressBar(
                                fraction = usedPercent / 100f,
                                color = when (w.level) {
                                    LimitLevel.OK -> tokens.done
                                    LimitLevel.WARNING -> tokens.needs
                                    LimitLevel.LIMITED -> tokens.failed
                                },
                            )
                        }
                        Text(
                            UiFormat.resetsLabel(nowMs, w.resetsAtEpochMs) + if (w.stale) " · 오래된 값" else "",
                            style = MaterialTheme.typography.bodyMedium,
                            color = tokens.fg3,
                        )
                    }
                }
                item { SectionLabel("예산") }
                if (onBudget != null) item { SettingsRow("예산 알림", subtitle = "일일 한도 설정", onClick = { editing = true }) }
                if (u.budgets.isEmpty()) {
                    item { NoticeBox("표시할 예산이 없습니다", "설정과 연결 상태를 확인하세요.", emphasized = false) }
                }
                items(u.budgets.size) { index ->
                    val b = u.budgets[index]
                    val budgetFraction = if (b.limitUsd > 0.0) (b.spentUsd / b.limitUsd).toFloat() else 0f
                    val budgetColor = when (b.level) {
                        BudgetLevel.OK -> tokens.done
                        BudgetLevel.WARNING -> tokens.needs
                        BudgetLevel.EXCEEDED -> tokens.failed
                    }
                    DsCard {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                text = b.label,
                                modifier = Modifier.weight(1f),
                                style = MaterialTheme.typography.titleMedium,
                                color = tokens.fg,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            StatusPill(
                                b.level.labelKo,
                                when (b.level) {
                                    BudgetLevel.OK -> StatusTone.DONE
                                    BudgetLevel.WARNING -> StatusTone.NEEDS
                                    BudgetLevel.EXCEEDED -> StatusTone.FAILED
                                },
                            )
                        }
                        Text(b.periodLabel, style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
                        ProgressBar(fraction = budgetFraction, color = budgetColor)
                        Text(
                            "${UiFormat.usd(b.spentUsd)} / ${UiFormat.usd(b.limitUsd)}",
                            style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                            color = tokens.fg2,
                        )
                    }
                }
                item {
                    NoticeBox(
                        title = "모바일에서는 읽기만 합니다",
                        body = "예산을 더하거나 고치는 것, 가격표를 바꾸는 것, CSV를 받는 것은 데스크톱에서만 됩니다.",
                        icon = DsIcons.Lock,
                        tone = NoticeTone.DANGER,
                    )
                }
            }
        }
    }
}

@Composable
private fun ProgressBar(fraction: Float, color: androidx.compose.ui.graphics.Color) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.pill)
    Box(
        Modifier
            .fillMaxWidth()
            .height(8.dp)
            .clip(shape)
            .background(tokens.sunk, shape)
            .border(AgentFlowBorder.hairline, tokens.line, shape),
    ) {
        Box(Modifier.fillMaxWidth(fraction.coerceIn(0f, 1f)).height(8.dp).background(color, shape))
    }
}

@Composable
private fun DailyBars(values: List<Double>, labels: List<String>) {
    val tokens = AgentFlowTokens.colors
    val max = (values.maxOrNull() ?: 0.0).coerceAtLeast(0.0001)
    DsCard {
        Row(Modifier.fillMaxWidth().height(104.dp), horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u), verticalAlignment = Alignment.Bottom) {
            values.forEach { v ->
                Box(
                    Modifier
                        .weight(1f)
                        .fillMaxHeight((v / max).toFloat().coerceIn(0.04f, 1f))
                        .clip(RoundedCornerShape(topStart = AgentFlowLegacyRadius.dp3, topEnd = AgentFlowLegacyRadius.dp3))
                        .background(tokens.running),
                )
            }
        }
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
            Text(labels.firstOrNull().orEmpty(), style = MaterialTheme.typography.labelMedium.copy(fontFamily = FontFamily.Monospace), color = tokens.fg3)
            Text(labels.lastOrNull().orEmpty(), style = MaterialTheme.typography.labelMedium.copy(fontFamily = FontFamily.Monospace), color = tokens.fg3)
        }
    }
}

@Composable
fun IncidentsScreen(
    state: Loadable<IncidentOverview>,
    onRetry: () -> Unit,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
    onCloseSettings: (() -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    SettingsLayerList(onCloseSettings, modifier, onBack) {
        item { ScreenTitle("장애 접수") }
        when (state) {
            Loadable.Idle, Loadable.Loading -> item { Text("불러오는 중", style = MaterialTheme.typography.bodyMedium, color = tokens.fg3) }
            is Loadable.Failed -> {
                item { NoticeBox("장애 초안을 불러오지 못했습니다", state.message, tone = NoticeTone.DANGER) }
                item { PrimaryActionButton("다시 시도", onRetry, Modifier.fillMaxWidth()) }
            }
            is Loadable.Loaded -> {
                val o = state.value
                item {
                    Text(
                        "공유 초안 ${o.shareable.size} · 민감 ${o.privateDrafts.size}",
                        style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                        color = tokens.fg3,
                    )
                }
                if (!o.publishSupported) {
                    item { NoticeBox("외부 전송이 꺼져 있습니다", "이 기기에서는 초안 확인과 저장소 지정만 할 수 있습니다. 승인과 외부 공개는 데스크톱에서 하세요.", tone = NoticeTone.WARN) }
                }
                item { SectionLabel("공유 가능 초안") }
                if (o.shareable.isEmpty()) item { NoticeBox("공유할 초안이 없습니다", "", emphasized = false) }
                items(o.shareable.size) { IncidentCard(o.shareable[it]) }
                item { SectionLabel("민감 · 비공개") }
                if (o.privateDrafts.isEmpty()) item { NoticeBox("비공개 초안이 없습니다", "", emphasized = false) }
                items(o.privateDrafts.size) { IncidentCard(o.privateDrafts[it]) }
                item { SectionLabel("미관측 / 환경 오류") }
                item {
                    DsCard {
                        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                            Text("미관측(unobserved)", style = MaterialTheme.typography.bodyMedium, color = tokens.fg2)
                            Text("${o.unobservedCount}건", style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace), color = tokens.fg)
                        }
                        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                            Text("환경 오류(env_only)", style = MaterialTheme.typography.bodyMedium, color = tokens.fg2)
                            Text("${o.envOnlyCount}건", style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace), color = tokens.fg)
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun IncidentCard(row: IncidentDraftRow) {
    val tokens = AgentFlowTokens.colors
    DsCard {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                row.draftId,
                modifier = Modifier.weight(1f),
                style = MaterialTheme.typography.labelLarge.copy(fontFamily = FontFamily.Monospace),
                color = tokens.fg2,
            )
            if (row.isPrivate) StatusPill(row.statusLabel, StatusTone.FAILED) else StatusPill(row.statusLabel, tokens.fg2)
        }
        val headline = row.formatHeadline()
        if (headline.isNotEmpty()) {
            Text(headline, style = MaterialTheme.typography.titleMedium.copy(fontFamily = FontFamily.Monospace), color = tokens.fg)
        }
        Text(row.formatMetaLabel(), style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
        row.linkedIssue?.let { Text(it, style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace), color = tokens.fg3) }
    }
}

@Composable
internal fun ConnectorHealthCard(connector: ConnectorHealthSummary) {
    val tokens = AgentFlowTokens.colors
    DsCard {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u)) {
                Text(
                    "${connector.kind.labelKo} · ${connector.label}",
                    style = MaterialTheme.typography.titleMedium,
                    color = tokens.fg,
                )
                Text(
                    buildString {
                        append(connector.transportLabelKo)
                        connector.accountLabel?.let { append(" · ").append(it) }
                        if (connector.boundBotCount > 0) append(" · 봇 ${connector.boundBotCount}개")
                    },
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg3,
                )
            }
            StatusPill(connector.state.labelKo, connector.state.tone)
        }
        connector.lastError?.let { err ->
            Text(
                text = err,
                style = MaterialTheme.typography.labelMedium,
                color = tokens.failed,
            )
        }
    }
}
