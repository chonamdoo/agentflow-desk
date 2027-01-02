package com.agentflow.mobile.ui.screens

import android.Manifest
import android.os.Build
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.KeyboardType
import androidx.hilt.lifecycle.viewmodel.compose.hiltViewModel
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.agentflow.mobile.BuildConfig
import com.agentflow.mobile.R
import com.agentflow.mobile.notification.hasNotificationPermission
import com.agentflow.mobile.core.designsystem.components.AuthorityEntry
import com.agentflow.mobile.core.designsystem.components.CollapsibleDiagnosticsCard
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.KeyValueRow
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.ScreenTitle
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.SettingsRow
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.components.nara.LocalNaraSheetController
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlert
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlertSpec
import com.agentflow.mobile.core.designsystem.components.nara.NaraForm
import com.agentflow.mobile.core.designsystem.components.nara.NaraFormToggleRow
import com.agentflow.mobile.core.designsystem.components.nara.NaraGraphLine
import com.agentflow.mobile.core.designsystem.components.nara.NaraLoadState
import com.agentflow.mobile.core.designsystem.components.nara.NaraNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraNum
import com.agentflow.mobile.core.designsystem.components.nara.NaraPhoneLock
import com.agentflow.mobile.core.designsystem.components.nara.NaraPillSegmentedTabs
import com.agentflow.mobile.core.designsystem.components.nara.NaraReconnectionNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraRow
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheet
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacyRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacySpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.AccountFailoverUiState
import com.agentflow.mobile.core.model.ProviderAccountItem
import com.agentflow.mobile.core.model.BudgetLevel
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.core.model.ConnectorHealthSummary
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.IncidentDraftRow
import com.agentflow.mobile.core.model.IncidentOverview
import com.agentflow.mobile.core.model.LimitLevel
import com.agentflow.mobile.core.model.PrimaryUiLabels
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.core.model.U19HostAvailabilityKind
import com.agentflow.mobile.core.model.U19RemoteWriteGate
import com.agentflow.mobile.core.model.UpdateAccessPolicy
import com.agentflow.mobile.core.model.UpdatesUiState
import com.agentflow.mobile.core.model.UsageSnapshot
import com.agentflow.mobile.core.model.autonomyLabelKo
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.domain.repository.DeskGeneralSettings
import com.agentflow.mobile.domain.repository.ResponseStylePreset
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.navigation.SettingsStart
import com.agentflow.mobile.prefs.DevicePrefsState
import com.agentflow.mobile.prefs.DisplayMode
import com.agentflow.mobile.prefs.ReadAloudScope
import com.agentflow.mobile.push.approvalAlertWording
import com.agentflow.mobile.ui.BiometricAuthGate
import com.agentflow.mobile.ui.UiFormat
import com.agentflow.mobile.ui.components.AndroidSpeechBackend
import com.agentflow.mobile.ui.components.LocalMobileMenu
import com.agentflow.mobile.ui.components.LocalProviderDirectory
import com.agentflow.mobile.ui.components.SubscriptionLinks
import com.agentflow.mobile.ui.components.resolveDeviceSpeechBackend
import com.agentflow.mobile.viewmodel.UpdatesViewModel
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import java.time.LocalTime
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch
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
    onReadAloudScope: (ReadAloudScope) -> Unit = {},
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
    onOpenApprovals: (() -> Unit)? = null,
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
    accountManagement: AccountManagementBinding? = null,
    remoteEncryptedAvailable: Boolean = false,
    remoteEncryptedReason: String? = null,
    hostMode: HostMode = HostMode.NORMAL,
    authExpired: Boolean = false,
    connectionGeneration: Long = 0L,
) {
    val tokens = AgentFlowTokens.colors
    val sheetController = LocalNaraSheetController.current
    val settingsScope = workspace.mutationScope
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
                SettingsStart.ACCESS -> SettingsPage.ACCESS
            },
        )
    }
    var query by rememberSaveable { mutableStateOf("") }
    var quiet by rememberSaveable { mutableStateOf(false) }
    var account by remember(host?.id, connectionGeneration) { mutableStateOf(false) }
    var images by remember(host?.id, connectionGeneration) { mutableStateOf(false) }
    var accountCreated by remember(host?.id, connectionGeneration) { mutableStateOf(false) }
    var sheetSaveError by remember(host?.id, connectionGeneration) { mutableStateOf<String?>(null) }
    var modelsTab by rememberSaveable(host?.id) { mutableStateOf("accounts") }
    var workspacePage by remember(host, page, connectionGeneration) { mutableStateOf<String?>(null) }
    LaunchedEffect(connectionGeneration) {
        quiet = false
        confirmSignOut = false
    }
    val configuration = LocalConfiguration.current
    val current = page
    if (current == null) {
        val deviceCount = (devices as? Loadable.Loaded)?.value?.devices?.size
        val summaries = buildMap {
            put(
                SettingsPage.GENERAL,
                "${prefs.displayMode.label} · 후속 제안 ${if (prefs.followUps) "켜짐" else "꺼짐"}",
            )
            val alertsText = buildList {
                add(if (prefs.notificationsEnabled && osNotificationsGranted) "알림 켜짐" else "알림 꺼짐")
                if (prefs.readAloud) add("음성 읽기 켜짐")
                if (prefs.quietHours) add("조용한 시간 켜짐")
            }.joinToString(" · ")
            put(SettingsPage.ALERTS, alertsText)
            if (bots.isNotEmpty()) put(SettingsPage.BOTS, "봇 ${bots.size}개")
            if (projects.isNotEmpty()) put(SettingsPage.FLOW, "프로젝트 ${projects.size}개")
            if (deviceCount != null && deviceCount > 0) {
                put(SettingsPage.DEVICES, "연결된 기기 ${deviceCount}대")
            } else if (host != null) {
                put(SettingsPage.DEVICES, host.displayName)
            }
            if (!serverVersion.isNullOrBlank()) {
                put(SettingsPage.ABOUT, "서버 $serverVersion")
            }
        }
        SettingsIndex(query, { query = it }, onBack, { next ->
            when (next) {
                SettingsPage.BOTS -> onBots()
                SettingsPage.COST -> onOpenUsage()
                SettingsPage.INCIDENTS -> onOpenIncidents()
                else -> page = next
            }
        }, modifier, summaries = summaries)
        return
    }
    BackHandler { page = null }
    if (current == SettingsPage.CHANNELS && host != null) {
        androidx.compose.runtime.key(host) {
            ConnectionBrowser(
                host = host,
                workspace = workspace,
                projects = projects,
                bots = bots,
                pair = onOpenPairing,
                devices = { page = SettingsPage.DEVICES },
                close = { page = null },
                modifier = modifier,
                onCloseSettings = onBack,
                onOpenApprovals = onOpenApprovals,
            )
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
    val remoteEncryptedGate = U19RemoteWriteGate.evaluate(
        hasHost = host != null,
        isOnline = reachable,
        authExpired = authExpired,
        scope = host?.scope,
        hostMode = hostMode,
        remoteEncryptedAvailable = remoteEncryptedAvailable,
        requiresEncryptedCapability = true,
        remoteEncryptedReason = remoteEncryptedReason,
    )
    val remoteEncryptedTone = when (remoteEncryptedGate.availability) {
        U19HostAvailabilityKind.SUPPORTED_ONLINE -> StatusTone.DONE
        U19HostAvailabilityKind.UNSUPPORTED -> StatusTone.IDLE
        U19HostAvailabilityKind.OFFLINE -> StatusTone.NEEDS
        U19HostAvailabilityKind.UNAUTHENTICATED -> StatusTone.FAILED
    }
    SettingsLayerList(onClose = onBack, modifier = modifier, onBack = { page = null }) {
        item { ScreenTitle(current.title, subtitle = current.detail) }
        if (current == SettingsPage.GENERAL) {
            item { SectionLabel("화면 테마") }
            item {
                NaraForm {
                    DisplayMode.entries.forEach { mode ->
                        NaraRow(
                            title = mode.label,
                            selected = prefs.displayMode == mode,
                            trailing = if (prefs.displayMode == mode) "선택됨" else null,
                            onClick = { onDisplayMode(mode) },
                        )
                    }
                    HorizontalDivider(color = tokens.line)
                    NaraRow(title = "표시 언어", subtitle = "한국어")
                    NaraFormToggleRow(
                        label = "후속 제안 표시",
                        checked = prefs.followUps,
                        onCheckedChange = onFollowUps,
                    )
                    Text(
                        text = "답변 아래에 다음에 할 질문을 표시합니다.",
                        style = MaterialTheme.typography.labelMedium,
                        color = tokens.fg3,
                        modifier = Modifier.padding(horizontal = AgentFlowSpacing.s1u),
                    )
                    if (host != null) {
                        HorizontalDivider(color = tokens.line)
                        GeneralServerSettingsSection(
                            host = host,
                            workspace = workspace,
                            writable = writable,
                            reachable = reachable,
                        )
                    }
                    HorizontalDivider(color = tokens.line)
                    NaraRow(title = "앱 정보", onClick = { page = SettingsPage.ABOUT })
                    if (host != null && writable && reachable) {
                        ReplyStyleSettings(host)
                    }
                }
            }
        }
        if (current == SettingsPage.KEYS) {
            item {
                listOf("프로젝트 대화" to "2", "대화" to "3", "확인" to "5", "봇 대화" to "6", "전체 대화 검색" to "K", "설정" to ",").forEach { (name, key) ->
                    SettingsRow(name, subtitle = "Ctrl / Command + $key")
                }
            }
        }
        if (current == SettingsPage.PRIVACY) {
            privacySettingsSection(
                connected = host != null,
                scopeRawValue = host?.scope,
                serverVersion = serverVersion,
                onOpenUsage = onOpenUsage,
            )
        }
        if (current == SettingsPage.ACCESS) {
            item {
                PermissionLimitsSettingsSection(
                    host = host,
                    workspace = workspace,
                    onOpenUsage = onOpenUsage,
                )
            }
            item {
                SettingsRow("권한 범위", subtitle = host?.scope?.let { PrimaryUiLabels.mobileScopeLabelKo(it) }, onClick = onOpenScope)
                SettingsRow(
                    title = "기기 조회 · 외부 작업 확인",
                    subtitle = "일정 바쁨 구간·선택 연락처 공유, 외부 작업 승인 및 웹 인계 상태",
                    onClick = onOpenPersonalAssistant,
                )
                SettingsRow("프로젝트 관리", onClick = onProjects)
                SettingsRow("확인 기준", subtitle = PrimaryUiLabels.APPROVAL_MODES_SUMMARY, leading = DsIcons.Shield, locked = true)
                SettingsRow(
                    title = "네트워크 접근 · 암호화 원격",
                    subtitle = remoteEncryptedGate.lockReasonKo ?: "암호화 원격(remote.encrypted) 지원됨",
                    leading = DsIcons.QrGrid,
                    locked = !remoteEncryptedGate.allowed,
                    modifier = Modifier.testTag("settings-access-remote-encrypted"),
                )
            }
        }
        if (current == SettingsPage.ALERTS) {
        item { SectionLabel("이 기기") }
        item {
            NaraForm {
                NaraFormToggleRow(
                    label = "알림",
                    checked = prefs.notificationsEnabled && osNotificationsGranted,
                    onCheckedChange = { on ->
                        if (on && Build.VERSION.SDK_INT >= 33 && !osNotificationsGranted) {
                            permission.launch(Manifest.permission.POST_NOTIFICATIONS)
                        } else {
                            osNotificationsGranted = context.hasNotificationPermission()
                            onNotifications(on)
                        }
                    },
                )
                Text(
                    text = if (prefs.notificationsEnabled && !osNotificationsGranted) {
                        "기기 알림 권한이 꺼져 있어요. 스위치를 눌러 권한을 허용하세요."
                    } else {
                        approvalAlertWording()
                    },
                    style = MaterialTheme.typography.labelMedium,
                    color = tokens.fg3,
                    modifier = Modifier.padding(horizontal = AgentFlowSpacing.s1u),
                )
                HorizontalDivider(color = tokens.line)
                NaraRow(
                    title = "지문 인증",
                    trailing = when (keyRegistered) {
                        true -> "등록됨"
                        false -> "미등록"
                        null -> "확인 중"
                    },
                )
                Text(
                    text = "결제·영구 삭제 승인과 전체 봇 멈춤 해제에 필수",
                    style = MaterialTheme.typography.labelMedium,
                    color = tokens.fg3,
                    modifier = Modifier.padding(horizontal = AgentFlowSpacing.s1u),
                )
                HorizontalDivider(color = tokens.line)
                NaraFormToggleRow(
                    label = "음성 읽기",
                    checked = prefs.readAloud,
                    onCheckedChange = onReadAloud,
                )
                Text(
                    text = "턴이 끝나면 마지막 메시지를 읽어 줍니다",
                    style = MaterialTheme.typography.labelMedium,
                    color = tokens.fg3,
                    modifier = Modifier.padding(horizontal = AgentFlowSpacing.s1u),
                )
                ReadAloudScopeSetting(prefs, onReadAloudScope)
                HorizontalDivider(color = tokens.line)
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = AgentFlowSpacing.s1u, vertical = AgentFlowSpacing.s1_5u),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
                ) {
                    Text(
                        text = "음성 입력",
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg2,
                    )
                    Text(
                        text = "음성 입력은 대화 입력창의 마이크에서 시작합니다. 마이크 권한은 기기 설정에서 바꿀 수 있습니다.",
                        style = MaterialTheme.typography.labelMedium,
                        color = tokens.fg3,
                    )
                    val speechBackend = remember(context) {
                        resolveDeviceSpeechBackend(context)
                    }
                    val speechStatusKo = if (speechBackend == AndroidSpeechBackend.UNAVAILABLE) {
                        "이 기기에서 음성 인식 서비스를 찾지 못했어요 (기기 음성 설정에서 확인)"
                    } else {
                        "기기 음성 인식 서비스 확인됨 (한국어 지원 여부는 기기 음성 설정에서 확인)"
                    }
                    Text(
                        text = "처리 위치: Android 기기 또는 연결된 음성 서비스 (기기 밖 전송 여부 보장 안 됨)",
                        style = MaterialTheme.typography.labelMedium,
                        color = tokens.fg3,
                        modifier = Modifier.testTag("settings-voice-processing-location"),
                    )
                    Text(
                        text = speechStatusKo,
                        style = MaterialTheme.typography.labelMedium,
                        color = tokens.fg3,
                        modifier = Modifier.testTag("settings-voice-korean-support"),
                    )
                }
                HorizontalDivider(color = tokens.line)
                NaraFormToggleRow(
                    label = "조용한 시간",
                    checked = prefs.quietHours,
                    onCheckedChange = onQuietHours,
                )
                NaraRow(
                    title = "시간 설정",
                    subtitle = "${prefs.quietStart} ~ ${prefs.quietEnd}",
                    onClick = { quiet = true },
                )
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
                            title = "암호화 원격 (remote.encrypted)",
                            subtitle = remoteEncryptedGate.lockReasonKo ?: "이 서버에서 암호화 원격 연결을 지원합니다.",
                            trailing = {
                                StatusPill(remoteEncryptedGate.availability.labelKo, remoteEncryptedTone)
                            },
                            modifier = Modifier.testTag("settings-devices-remote-encrypted"),
                        )
                        HorizontalDivider(color = tokens.line)
                        SettingsRow(
                            title = "연결 해제",
                            subtitle = "이 모바일 기기의 연결만 끊습니다. 호스트 CLI 로그인과 계정은 유지됩니다.",
                            onClick = {
                                val spec = NaraAlertSpec(
                                    title = "연결을 끊을까요?",
                                    body = "이 기기에서 작업 상태와 확인 요청을 더 이상 볼 수 없습니다. 다시 연결하려면 새 QR이 필요합니다.",
                                    confirmLabel = "연결 해제",
                                    cancelLabel = "취소",
                                    onConfirm = onSignOut,
                                )
                                if (sheetController != null) {
                                    sheetController.openAlert(spec)
                                } else {
                                    confirmSignOut = true
                                }
                            },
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
                subtitle = "설정 → 프로바이더와 계정 → CLI 업데이트에서 도구별 버전을 확인합니다",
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
                isOnline = reachable && !effectiveUpdatesState.authExpired,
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
                NaraPillSegmentedTabs(
                    options = listOf("accounts" to "연결 계정", "cli-updates" to "CLI 업데이트"),
                    selectedOption = modelsTab,
                    onSelect = { modelsTab = it },
                    modifier = Modifier.fillMaxWidth().testTag("settings-models-tabs"),
                    optionTag = { value, _ -> "settings-models-tab-$value" },
                )
            }
            if (modelsTab == "cli-updates") {
                item(key = "models-cli-updates-slot") {
                    ProviderCliUpdatesReadOnlySection(
                        host = host,
                        updatesState = effectiveUpdatesState,
                        onRefreshUpdates = effectiveOnRefreshUpdates,
                        isOnline = reachable && !effectiveUpdatesState.authExpired,
                    )
                }
            } else {
                item {
                    SectionLabel("역할별 기본 모델")
                    SettingsRow("총괄", subtitle = "대화에서 여러 프로젝트의 요청을 조율합니다.", locked = true)
                    SettingsRow("프로젝트 매니저", subtitle = "프로젝트별 새 세션 기본값", onClick = onProjects)
                    SettingsRow("이미지와 보조 모델", onClick = { images = true })
                }
                item {
                    val actions = LocalMobileMenu.current
                    if (reachable && actions?.host == host) SubscriptionLinks(actions) {}
                    else SettingsRow("연결을 확인하세요", onClick = onOpenPairing)
                }
                item(key = "account-failover-panel", contentType = "account-failover-panel") {
                    val allowSwitch = writable && accountFailoverState().allowConversationAccountSwitch
                    ManagedAccountsSection(
                        stateProvider = accountFailoverState,
                        binding = accountManagement,
                        scope = host.scope.takeIf { writable },
                        onReload = onLoadAccountFailover,
                        hostName = host.displayName,
                        canSwitchConversationAccount = allowSwitch,
                        onSelectConversationAccount = if (allowSwitch) onSelectConversationAccount else null,
                        showSectionTitle = false,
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
                KeyValueRow("Android 앱", "Nara ${effectiveUpdatesState.androidApp.installedVersion.ifBlank { BuildConfig.VERSION_NAME }}")
                KeyValueRow("앱 업데이트", effectiveUpdatesState.androidApp.channelLabel)
                KeyValueRow(
                    "원격 Nara 서버",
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
                            "Nara 서버",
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
        sheetSaveError?.let { err ->
            item {
                NaraNote(
                    title = "저장하지 못했어요",
                    reason = err,
                    actionLabel = "닫기",
                    onAction = { sheetSaveError = null },
                    isError = true,
                )
            }
        }
    }

    if (quiet) QuietRangeDialog(prefs, { quiet = false }, onQuietRange)
    if (account && host != null && writable) {
        val failoverSnapshot = accountFailoverState()
        val existingAccounts = remember(failoverSnapshot) {
            failoverSnapshot.slices.flatMap { it.allAccounts }
        }
        AccountDialog(
            close = { account = false },
            onSaveFailure = { sheetSaveError = it },
            saveScope = settingsScope,
            existingAccounts = existingAccounts,
        ) { edit ->
            workspace.apply(host, edit).onSuccess { accountCreated = true; sheetSaveError = null; onLoadAccountFailover() }
        }
    }
    if (images && host != null) ImageDialog(host, workspace, writable, onSaveFailure = { sheetSaveError = it }, saveScope = settingsScope) { images = false }
    if (confirmSignOut) {
        val spec = NaraAlertSpec(
            title = "연결을 끊을까요?",
            body = "이 기기에서 작업 상태와 확인 요청을 더 이상 볼 수 없습니다. 다시 연결하려면 새 QR이 필요합니다.",
            confirmLabel = "연결 해제",
            cancelLabel = "취소",
            onConfirm = {
                confirmSignOut = false
                onSignOut()
            },
            onDismiss = { confirmSignOut = false },
        )
        NaraAlert(
            spec = spec,
            onConfirm = spec.onConfirm,
            onDismiss = spec.onDismiss,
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
    saveScope: CoroutineScope = rememberCoroutineScope(),
    onBudgetSaveFailure: ((String) -> Unit)? = null,
    isUnpaired: Boolean = false,
    authExpired: Boolean = false,
    isOffline: Boolean = false,
    onOpenPairing: (() -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    var editing by rememberSaveable { mutableStateOf(false) }
    var budgetSaveError by remember { mutableStateOf<String?>(null) }
    val isNetworkBlocked = isUnpaired || authExpired || isOffline
    val canEditBudget = onBudget != null && !isNetworkBlocked
    if (editing && canEditBudget) {
        BudgetDialog(
            close = { editing = false },
            onSaveFailure = { msg ->
                budgetSaveError = msg
                onBudgetSaveFailure?.invoke(msg)
            },
            saveScope = saveScope,
        ) { amount ->
            onBudget(amount).onSuccess {
                budgetSaveError = null
                onRetry()
            }
        }
    }
    SettingsLayerList(onCloseSettings, modifier, onBack, backLabel = "사용량") {
        when {
            isUnpaired -> item(key = "usage-unpaired") {
                NaraNote(
                    title = "연결된 Nara가 없어요",
                    reason = "기기를 연결하면 사용량과 한도를 확인할 수 있어요.",
                    actionLabel = if (onOpenPairing != null) "기기 연결" else null,
                    onAction = onOpenPairing,
                )
            }
            authExpired -> item(key = "usage-auth-expired") {
                NaraReconnectionNote(
                    draftCleared = false,
                    onReconnect = onOpenPairing ?: onRetry,
                )
            }
            isOffline -> item(key = "usage-offline") {
                NaraNote(
                    title = "연결이 끊겼어요",
                    reason = "다시 연결되면 최신 사용량을 보여 줘요.",
                    actionLabel = "다시 시도",
                    onAction = onRetry,
                )
            }
        }
        budgetSaveError?.let { err ->
            item {
                NaraNote(
                    title = "예산 알림을 저장하지 못했어요",
                    reason = err,
                    actionLabel = "닫기",
                    onAction = { budgetSaveError = null },
                    isError = true,
                )
            }
        }
        when {
            isNetworkBlocked && state !is Loadable.Loaded -> Unit
            state is Loadable.Idle || state is Loadable.Loading -> item {
                NaraNum(label = "사용량", value = null, state = NaraLoadState.LOADING)
            }
            state is Loadable.Failed -> {
                item {
                    NaraNum(label = "사용량", value = null, state = NaraLoadState.FAILED)
                }
                item {
                    NaraNote(
                        title = "사용량을 불러오지 못했습니다",
                        reason = state.message,
                        actionLabel = "다시 시도",
                        onAction = onRetry,
                        isError = true,
                    )
                }
            }
            state is Loadable.Loaded -> {
                val u = state.value
                item {
                    NaraNum(
                        label = if (u.isApiEquivalent) "API 환산 비용" else "비용",
                        value = u.totalCostUsd?.let { UiFormat.usd(it) },
                        comparison = "${u.perDayUsd?.let { UiFormat.usd(it) } ?: "미확인"}/일 · ${u.billingLabel}",
                        measuredAt = u.rangeLabel,
                        state = if (u.totalCostUsd == null) NaraLoadState.EMPTY else NaraLoadState.READY,
                    )
                    if (u.isApiEquivalent) {
                        Text(
                            "구독 로그인이라 이 금액은 같은 작업을 API로 돌렸을 때의 추정치이고, 실제 청구액이 아닙니다.",
                            style = MaterialTheme.typography.bodyMedium,
                            color = tokens.fg3,
                        )
                    }
                }
                if (u.dailyCostUsd.isNotEmpty()) {
                    item { SectionLabel("지난 ${u.dailyCostUsd.size}일") }
                    item { DailyBars(u.dailyCostUsd, u.dailyLabels) }
                }
                item { SectionLabel("구독 한도") }
                if (u.windows.isEmpty()) {
                    item { NaraNote(title = "관측된 구독 한도가 없습니다", reason = "프로바이더가 한도를 알려 주면 표시합니다.") }
                }
                items(
                    count = u.windows.size,
                    key = { index ->
                        val w = u.windows[index]
                        "${w.key.ifBlank { w.label }}:$index"
                    },
                ) { index ->
                    val w = u.windows[index]
                    val remainingPercent = w.remainingPercent
                    DsCard {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(w.label, style = MaterialTheme.typography.titleMedium, color = tokens.fg, modifier = Modifier.weight(1f))
                            when {
                                w.isReached -> StatusPill("한도 도달", StatusTone.FAILED)
                                w.level == LimitLevel.WARNING -> StatusPill("한도 근접", StatusTone.IDLE)
                            }
                        }
                        NaraNum(
                            label = UiFormat.resetsLabel(nowMs, w.resetsAtEpochMs),
                            value = when {
                                remainingPercent != null -> "$remainingPercent% 남음"
                                w.level == LimitLevel.LIMITED -> "한도 도달"
                                else -> null
                            },
                            limitRatio = remainingPercent?.let { it / 100f },
                            comparison = w.measuredAtEpochMs?.takeIf { it > 0L }?.let { "${UiFormat.relativeAgo(nowMs, it)} 확인" },
                            measuredAt = if (w.stale) "오래된 값" else null,
                            isCritical = w.isReached,
                            state = when {
                                remainingPercent == null && w.level != LimitLevel.LIMITED -> NaraLoadState.EMPTY
                                w.stale -> NaraLoadState.OFFLINE
                                else -> NaraLoadState.READY
                            },
                        )
                    }
                }
                item { SectionLabel("예산") }
                if (canEditBudget) item { NaraRow(title = "예산 알림", subtitle = "일일 한도 설정", onClick = { editing = true }) }
                if (u.budgets.isEmpty()) {
                    item { NaraNote(title = "표시할 예산이 없습니다", reason = "설정과 연결 상태를 확인하세요.") }
                }
                items(u.budgets.size) { index ->
                    val b = u.budgets[index]
                    val budgetRemainingRatio = if (b.limitUsd > 0.0) {
                        (1.0 - b.spentUsd / b.limitUsd).toFloat().coerceIn(0f, 1f)
                    } else {
                        null
                    }
                    val budgetRemainingUsd = (b.limitUsd - b.spentUsd).coerceAtLeast(0.0)
                    val budgetReached = budgetRemainingRatio == 0f || b.level == BudgetLevel.EXCEEDED
                    val budgetTone = when (b.level) {
                        BudgetLevel.OK -> StatusTone.DONE
                        BudgetLevel.WARNING -> StatusTone.NEEDS
                        BudgetLevel.EXCEEDED -> StatusTone.FAILED
                    }
                    DsCard {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                "${b.label} · ${b.periodLabel}",
                                style = MaterialTheme.typography.titleMedium,
                                color = tokens.fg,
                                modifier = Modifier.weight(1f),
                            )
                            StatusPill(b.level.labelKo, budgetTone)
                        }
                        NaraNum(
                            label = "누적 사용",
                            value = UiFormat.usd(b.spentUsd),
                            comparison = if (b.limitUsd > 0.0) {
                                "${UiFormat.usd(b.spentUsd)} / ${UiFormat.usd(b.limitUsd)} · ${UiFormat.usd(budgetRemainingUsd)} 남음"
                            } else {
                                "${UiFormat.usd(b.spentUsd)} / ${UiFormat.usd(b.limitUsd)}"
                            },
                            limitRatio = budgetRemainingRatio,
                            isCritical = budgetReached,
                            state = NaraLoadState.READY,
                        )
                    }
                }
                item {
                    NaraNote(
                        title = NaraPhoneLock.DESKTOP_ONLY_NOTICE,
                        reason = "예산을 더하거나 고치는 것, 가격표를 바꾸는 것, CSV를 받는 것은 데스크톱에서만 됩니다.",
                    )
                }
            }
        }
    }
}

@Composable
private fun DailyBars(values: List<Double>, labels: List<String>) {
    val tokens = AgentFlowTokens.colors
    val max = (values.maxOrNull() ?: 0.0).coerceAtLeast(0.0001)
    DsCard {
        if (values.size >= 2) {
            NaraGraphLine(points = values.map { it.toFloat() })
        }
        Row(
            Modifier.fillMaxWidth().height(AgentFlowSpacing.s9u + AgentFlowSpacing.s7u),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
            verticalAlignment = Alignment.Bottom,
        ) {
            values.forEach { v ->
                Box(
                    Modifier
                        .weight(1f)
                        .fillMaxHeight((v / max).toFloat().coerceIn(0.04f, 1f))
                        .clip(RoundedCornerShape(topStart = AgentFlowLegacyRadius.dp3, topEnd = AgentFlowLegacyRadius.dp3))
                        .background(tokens.fg3),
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
                if (o.shareable.isEmpty()) item { NoticeBox("공유할 초안이 없습니다", "") }
                items(o.shareable.size) { IncidentCard(o.shareable[it]) }
                item { SectionLabel("민감 · 비공개") }
                if (o.privateDrafts.isEmpty()) item { NoticeBox("비공개 초안이 없습니다", "") }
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
private fun PermissionLimitsSettingsSection(
    host: HostProfile?,
    workspace: WorkspaceViewModel,
    onOpenUsage: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    var retry by remember(host?.id) { mutableStateOf(0) }
    var loaded by remember(host?.id) { mutableStateOf<Loadable<DeskGeneralSettings>>(Loadable.Idle) }

    LaunchedEffect(host, retry) {
        if (host == null) {
            loaded = Loadable.Idle
            return@LaunchedEffect
        }
        loaded = Loadable.Loading
        workspace.generalSettings(host)
            .onSuccess { loaded = Loadable.Loaded(it) }
            .onFailure { loaded = Loadable.Failed(it.message ?: "권한 상한을 불러오지 못했습니다.") }
    }

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .testTag("settings-permission-limits-section"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
    ) {
        SectionLabel("권한 상한")
        when (val state = loaded) {
            Loadable.Idle -> {
                Text(
                    text = "호스트에 연결하면 권한 상한을 확인할 수 있어요.",
                    style = MaterialTheme.typography.bodySmall,
                    color = tokens.fg3,
                )
            }
            Loadable.Loading -> {
                NaraRow(title = "권한 상한", state = NaraLoadState.LOADING)
            }
            is Loadable.Failed -> {
                NaraNote(
                    title = "권한 상한을 불러오지 못했어요",
                    reason = state.message,
                    actionLabel = "다시 시도",
                    onAction = { retry++ },
                    isError = true,
                )
            }
            is Loadable.Loaded -> {
                val settings = state.value
                SettingsRow(
                    title = "직접 실행 상한",
                    modifier = Modifier.testTag("settings-permission-owner-cap"),
                    subtitle = autonomyLabelKo(settings.ownerAutonomyCap) ?: "확인할 수 없음",
                    leading = DsIcons.Shield,
                    locked = true,
                )
                SettingsRow(
                    title = "자동·위임 상한",
                    modifier = Modifier.testTag("settings-permission-unattended-cap"),
                    subtitle = autonomyLabelKo(settings.unattendedAutonomyCap) ?: "확인할 수 없음",
                    leading = DsIcons.Shield,
                    locked = true,
                )
                SettingsRow(
                    title = "새 대화 기본 권한",
                    modifier = Modifier.testTag("settings-permission-default-autonomy"),
                    subtitle = autonomyLabelKo(settings.defaultAutonomy) ?: "확인할 수 없음",
                    leading = DsIcons.Shield,
                    locked = true,
                )
                Text(
                    text = NaraPhoneLock.DESKTOP_ONLY_NOTICE,
                    style = MaterialTheme.typography.labelMedium,
                    color = tokens.fg3,
                )
            }
        }
        SettingsRow(
            title = "사용량 · 예산 한도",
            modifier = Modifier.testTag("settings-permission-usage-limits"),
            subtitle = "일일 알림 한도와 사용량 확인",
            onClick = onOpenUsage,
        )
    }
}

@Composable
internal fun GeneralServerSettingsSection(
    host: HostProfile,
    workspace: WorkspaceViewModel,
    writable: Boolean,
    reachable: Boolean,
) {
    val tokens = AgentFlowTokens.colors
    val sectionScope = workspace.mutationScope
    var sectionActive by remember(host.id) { mutableStateOf(true) }
    DisposableEffect(host.id) {
        sectionActive = true
        onDispose { sectionActive = false }
    }
    var retry by remember(host.id) { mutableStateOf(0) }
    var loaded by remember(host.id) { mutableStateOf<Loadable<DeskGeneralSettings>>(Loadable.Loading) }
    var saveNotice by remember(host.id) { mutableStateOf<String?>(null) }
    var saveError by remember(host.id) { mutableStateOf<String?>(null) }
    var editingStyle by remember(host.id) { mutableStateOf(false) }
    var editingCompact by remember(host.id) { mutableStateOf(false) }
    val canEdit = writable && reachable

    androidx.compose.runtime.LaunchedEffect(host, retry) {
        loaded = Loadable.Loading
        workspace.generalSettings(host)
            .onSuccess { loaded = Loadable.Loaded(it) }
            .onFailure { loaded = Loadable.Failed(it.message ?: "설정을 불러오지 못했습니다.") }
    }

    when (val state = loaded) {
        Loadable.Idle, Loadable.Loading -> {
            NaraRow(title = "답변 말투 · 대화 압축", state = NaraLoadState.LOADING)
        }
        is Loadable.Failed -> {
            NaraNote(
                title = "서버 설정을 불러오지 못했습니다",
                reason = state.message,
                actionLabel = "다시 시도",
                onAction = { retry++ },
                isError = true,
            )
        }
        is Loadable.Loaded -> {
            val current = state.value
            val preset = ResponseStylePreset.fromWire(current.responseStylePreset)
            if (preset != null) {
                NaraRow(
                    title = "답변 말투",
                    subtitle = preset.labelKo,
                    trailing = if (canEdit) "변경" else null,
                    onClick = if (canEdit) ({ editingStyle = true }) else null,
                )
            }
            val compactLabel = current.autoCompactThresholdPercent?.let { "${it}%" } ?: "모델에 맡기기"
            NaraRow(
                title = "대화 압축",
                subtitle = compactLabel,
                trailing = if (canEdit) "변경" else null,
                onClick = if (canEdit) ({ editingCompact = true }) else null,
            )
            if (!canEdit) {
                Text(
                    text = NaraPhoneLock.DESKTOP_ONLY_NOTICE,
                    style = MaterialTheme.typography.labelMedium,
                    color = tokens.fg3,
                    modifier = Modifier.padding(horizontal = AgentFlowSpacing.s1u),
                )
            }
            Text(
                text = "자동 압축 비율을 정합니다. 대화 입력창에는 세션 압축 버튼만 둡니다.",
                style = MaterialTheme.typography.labelMedium,
                color = tokens.fg3,
                modifier = Modifier.padding(horizontal = AgentFlowSpacing.s1u),
            )
            saveNotice?.let {
                NaraNote(title = it, actionLabel = "닫기", onAction = { saveNotice = null })
            }
            saveError?.let {
                NaraNote(title = "저장하지 못했어요", reason = it, isError = true, actionLabel = "닫기", onAction = { saveError = null })
            }

            if (editingStyle && preset != null && canEdit) {
                ResponseStyleSheet(
                    initialPreset = preset,
                    initialCustomText = current.responseStyleCustomText,
                    onDismiss = { editingStyle = false },
                    onSaveFailure = { if (sectionActive) saveError = it },
                    saveScope = sectionScope,
                    onSave = { nextPreset, nextCustom ->
                        workspace.apply(host, WorkspaceEdit.ResponseStyle(nextPreset.wire, nextCustom))
                            .onSuccess {
                                if (sectionActive) {
                                    saveError = null
                                    saveNotice = "답변 말투를 저장했습니다."
                                    retry++
                                }
                            }
                            .onFailure {
                                if (sectionActive) {
                                    saveError = it.message ?: "답변 말투를 저장하지 못했습니다."
                                }
                            }
                    },
                )
            }

            if (editingCompact && canEdit) {
                AutoCompactSheet(
                    initialPercent = current.autoCompactThresholdPercent,
                    onDismiss = { editingCompact = false },
                    onSaveFailure = { if (sectionActive) saveError = it },
                    saveScope = sectionScope,
                    onSave = { nextPct ->
                        workspace.apply(host, WorkspaceEdit.AutoCompact(nextPct))
                            .onSuccess {
                                if (sectionActive) {
                                    saveError = null
                                    saveNotice = "대화 압축 설정을 저장했습니다."
                                    retry++
                                }
                            }
                            .onFailure {
                                if (sectionActive) {
                                    saveError = it.message ?: "대화 압축 설정을 저장하지 못했습니다."
                                }
                            }
                    },
                )
            }
        }
    }
}

@Composable
private fun ResponseStyleSheet(
    initialPreset: ResponseStylePreset,
    initialCustomText: String,
    onDismiss: () -> Unit,
    onSaveFailure: (String) -> Unit,
    saveScope: CoroutineScope = rememberCoroutineScope(),
    onSave: suspend (ResponseStylePreset, String) -> Result<String>,
) {
    var selected by remember { mutableStateOf(initialPreset) }
    var customText by remember { mutableStateOf(initialCustomText) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var active by remember { mutableStateOf(true) }
    DisposableEffect(Unit) {
        active = true
        onDispose { active = false }
    }
    val currentOnDismiss by rememberUpdatedState(onDismiss)
    val currentOnSaveFailure by rememberUpdatedState(onSaveFailure)
    val customValid = selected != ResponseStylePreset.CUSTOM ||
        (customText.trim().isNotEmpty() && customText.length <= ResponseStylePreset.CUSTOM_MAX_CHARS)
    val tokens = AgentFlowTokens.colors
    NaraSheet(
        title = "답변 말투",
        sheetId = "settings-response-style",
        onDismiss = { currentOnDismiss() },
        primaryLabel = if (busy) "저장 중" else "말투 적용",
        primaryEnabled = customValid && !busy,
        onPrimary = {
            if (busy || !customValid) return@NaraSheet
            busy = true
            error = null
            saveScope.launch {
                try {
                    val textToSend = if (selected == ResponseStylePreset.CUSTOM) customText.trim() else initialCustomText
                    onSave(selected, textToSend)
                        .onSuccess { if (active) currentOnDismiss() }
                        .onFailure { err ->
                            val msg = err.message ?: "답변 말투를 저장하지 못했습니다."
                            if (active) {
                                error = msg
                            } else {
                                currentOnSaveFailure(msg)
                            }
                        }
                } finally {
                    if (active) busy = false
                }
            }
        },
    ) {
        NaraForm(modifier = Modifier.weight(1f, fill = false)) {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                ResponseStylePreset.entries.forEach { option ->
                    val isSelected = selected == option
                    NaraRow(
                        title = option.labelKo,
                        selected = isSelected,
                        trailing = if (isSelected) "선택됨" else null,
                        onClick = if (busy) null else ({ selected = option }),
                    )
                }
                if (selected == ResponseStylePreset.CUSTOM) {
                    OutlinedTextField(
                        value = customText,
                        onValueChange = { customText = it },
                        label = { Text("직접 입력 (최대 ${ResponseStylePreset.CUSTOM_MAX_CHARS}자)") },
                        enabled = !busy,
                        isError = !customValid,
                        modifier = Modifier.fillMaxWidth().testTag("settings-response-style-custom-input"),
                    )
                    Text(
                        text = "${customText.length} / ${ResponseStylePreset.CUSTOM_MAX_CHARS}",
                        style = MaterialTheme.typography.labelMedium,
                        color = if (customText.length > ResponseStylePreset.CUSTOM_MAX_CHARS) tokens.failed else tokens.fg3,
                    )
                }
                error?.let { NaraNote(title = "저장하지 못했어요", reason = it, isError = true) }
            }
        }
    }
}

@Composable
private fun AutoCompactSheet(
    initialPercent: Int?,
    onDismiss: () -> Unit,
    onSaveFailure: (String) -> Unit,
    saveScope: CoroutineScope = rememberCoroutineScope(),
    onSave: suspend (Int?) -> Result<String>,
) {
    var autoMode by remember { mutableStateOf(initialPercent == null) }
    var textValue by remember { mutableStateOf(initialPercent?.toString().orEmpty()) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var active by remember { mutableStateOf(true) }
    DisposableEffect(Unit) {
        active = true
        onDispose { active = false }
    }
    val currentOnDismiss by rememberUpdatedState(onDismiss)
    val currentOnSaveFailure by rememberUpdatedState(onSaveFailure)
    val parsedPct = textValue.trim().toIntOrNull()?.takeIf { it in 1..100 }
    val canSave = autoMode || parsedPct != null
    val presets = listOf(50, 60, 70, 80, 90)
    NaraSheet(
        title = "대화 압축",
        sheetId = "settings-auto-compact",
        onDismiss = { currentOnDismiss() },
        primaryLabel = if (busy) "저장 중" else "저장",
        primaryEnabled = canSave && !busy,
        onPrimary = {
            if (busy || !canSave) return@NaraSheet
            busy = true
            error = null
            saveScope.launch {
                try {
                    onSave(if (autoMode) null else parsedPct)
                        .onSuccess { if (active) currentOnDismiss() }
                        .onFailure { err ->
                            val msg = err.message ?: "대화 압축 설정을 저장하지 못했습니다."
                            if (active) {
                                error = msg
                            } else {
                                currentOnSaveFailure(msg)
                            }
                        }
                } finally {
                    if (active) busy = false
                }
            }
        },
    ) {
        NaraForm(modifier = Modifier.weight(1f, fill = false)) {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                NaraRow(
                    title = "모델에 맡기기",
                    selected = autoMode,
                    trailing = if (autoMode) "선택됨" else null,
                    onClick = if (busy) null else ({ autoMode = true }),
                )
                presets.forEach { pct ->
                    val isSelected = !autoMode && parsedPct == pct
                    NaraRow(
                        title = "${pct}%",
                        selected = isSelected,
                        trailing = if (isSelected) "선택됨" else null,
                        onClick = if (busy) null else ({
                            autoMode = false
                            textValue = pct.toString()
                        }),
                    )
                }
                OutlinedTextField(
                    value = textValue,
                    onValueChange = {
                        autoMode = false
                        textValue = it
                    },
                    label = { Text("직접 비율 입력 (1–100%)") },
                    singleLine = true,
                    enabled = !busy,
                    isError = !autoMode && parsedPct == null,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                    modifier = Modifier.fillMaxWidth().testTag("settings-auto-compact-input"),
                )
                error?.let { NaraNote(title = "저장하지 못했어요", reason = it, isError = true) }
            }
        }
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
            NoticeBox(title = err, body = "", tone = NoticeTone.DANGER)
        }
    }
}
