package com.agentflow.mobile.ui.screens

import android.Manifest
import android.os.Build
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.AuthorityEntry
import com.agentflow.mobile.core.designsystem.components.BackHeader
import com.agentflow.mobile.core.designsystem.components.CollapsibleDiagnosticsCard
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.DsSwitch
import com.agentflow.mobile.core.designsystem.components.KeyValueRow
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.ScreenTitle
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.SettingsRow
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.AccountFailoverProvider
import com.agentflow.mobile.core.model.AccountFailoverUiState
import com.agentflow.mobile.core.model.BudgetLevel
import com.agentflow.mobile.core.model.ConnectorHealthSummary
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.IncidentDraftRow
import com.agentflow.mobile.core.model.IncidentOverview
import com.agentflow.mobile.core.model.LimitLevel
import com.agentflow.mobile.core.model.PrimaryUiLabels
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.core.model.UsageSnapshot
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.prefs.DevicePrefsState
import com.agentflow.mobile.ui.BiometricAuthGate
import com.agentflow.mobile.ui.UiFormat
import com.agentflow.mobile.ui.components.ScreenList
import com.agentflow.mobile.viewmodel.ConnectorsUiState

@Composable
fun SettingsScreen(
    host: HostProfile?,
    serverVersion: String?,
    reachable: Boolean,
    prefs: DevicePrefsState,
    onNotifications: (Boolean) -> Unit,
    onReadAloud: (Boolean) -> Unit,
    onQuietHours: (Boolean) -> Unit,
    onOpenScope: () -> Unit,
    onOpenUsage: () -> Unit,
    onOpenIncidents: () -> Unit,
    onOpenHealthStudio: () -> Unit = {},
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
    connectorsState: ConnectorsUiState = ConnectorsUiState(),
    accountFailoverState: () -> AccountFailoverUiState = { AccountFailoverUiState() },
    onLoadAccountFailover: () -> Unit = {},
    onToggleAccountFailover: (AccountFailoverProvider, Boolean) -> Unit = { _, _ -> },
    onMoveBackupAccount: (AccountFailoverProvider, String, Int) -> Unit = { _, _, _ -> },
    onAddBackupAccount: (AccountFailoverProvider, String) -> Unit = { _, _ -> },
    onRemoveBackupAccount: (AccountFailoverProvider, String) -> Unit = { _, _ -> },
) {
    val tokens = AgentFlowTokens.colors
    val context = LocalContext.current
    androidx.compose.runtime.LaunchedEffect(host?.id) { if (host != null) onLoadDevices() }
    val strongAvailable = remember(context) { BiometricAuthGate.isStrongAvailable(context) }
    // 등록됨 means the host holds this device's key; the phone cannot claim it on its own.
    val keyRegistered: Boolean? = (devices as? Loadable.Loaded)?.value?.devices?.firstOrNull { it.isCurrent }?.biometricKeyRegistered
    val permission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        onNotifications(granted)
    }
    var confirmSignOut by rememberSaveable { mutableStateOf(false) }

    ScreenList(modifier = modifier, spacing = 12.dp) {
        item { BackHeader(onBack = onBack, label = "뒤로") }
        item { ScreenTitle("설정") }
        item { SectionLabel("이 기기") }
        item {
            DsCard(contentPadding = 0) {
                Column(modifier = Modifier.padding(horizontal = 15.dp)) {
                    SettingsRow(
                        title = "알림",
                        subtitle = "승인이 필요할 때만 보냅니다",
                        trailing = {
                            DsSwitch(prefs.notificationsEnabled, { on ->
                                if (on && Build.VERSION.SDK_INT >= 33) permission.launch(Manifest.permission.POST_NOTIFICATIONS) else onNotifications(on)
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
                        subtitle = DevicePrefs.QUIET_RANGE_LABEL,
                        subtitleMono = true,
                        trailing = { DsSwitch(prefs.quietHours, onQuietHours) },
                    )
                }
            }
        }
        if (keyRegistered == false) {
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
                    Column(modifier = Modifier.padding(horizontal = 15.dp)) {
                        SettingsRow(
                            title = "호스트",
                            subtitle = host.baseUrl.substringAfter("://"),
                            subtitleMono = true,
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
                            subtitle = "이 기기와 데스크톱 연결을 끊습니다",
                            onClick = { confirmSignOut = true },
                        )
                    }
                }
            }
        }
        if (host != null) {
            item(key = "account-failover-panel", contentType = "account-failover-panel") {
                AccountFailoverSectionPanel(
                    stateProvider = accountFailoverState,
                    onRetryLoad = onLoadAccountFailover,
                    onToggleAutoSwitch = onToggleAccountFailover,
                    onMoveBackup = onMoveBackupAccount,
                    onAddBackup = onAddBackupAccount,
                    onRemoveBackup = onRemoveBackupAccount,
                )
            }
            item { DevicesSection(devices, nowMs, onLoadDevices, onRevokeCurrentDevice) }
            item { SectionLabel("연결 상태") }
            item {
                NoticeBox(
                    title = "연결 추가·수정은 데스크톱에서만",
                    body = "Slack · Telegram · Discord · Gmail · 소셜 계정 연결 및 토큰 입력은 데스크톱에서만 진행합니다.",
                    icon = DsIcons.Lock,
                    emphasized = false,
                )
            }
            if (connectorsState.isLoading && connectorsState.connectors.isEmpty()) {
                item {
                    Text(
                        "연결 상태를 불러오는 중입니다.",
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg3,
                    )
                }
            } else if (connectorsState.connectors.isEmpty()) {
                item {
                    NoticeBox(
                        title = "연결된 외부 채널이 없습니다",
                        body = connectorsState.errorMessage ?: "데스크톱에서 메신저·이메일·소셜 계정을 연결하면 상태가 여기에 표시됩니다.",
                        emphasized = false,
                    )
                }
            } else {
                items(connectorsState.connectors.size, key = { "conn-${connectorsState.connectors[it].id}" }) { idx ->
                    ConnectorHealthCard(connector = connectorsState.connectors[idx])
                }
            }
        }
        item { SectionLabel("읽기 전용 화면") }
        item {
            DsCard(contentPadding = 0) {
                Column(modifier = Modifier.padding(horizontal = 15.dp)) {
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
        item { SectionLabel("데스크톱에서만") }
        item {
            val desktopLocked = listOf(
                Triple("확인 기준", PrimaryUiLabels.APPROVAL_MODES_SUMMARY, DsIcons.Shield),
                Triple("프로바이더와 모델", null, DsIcons.TabBots),
                Triple("이미지 생성", null, DsIcons.Palette),
                Triple("네트워크 접근", null, DsIcons.QrGrid),
                Triple("에이전트 구성", null, DsIcons.Controller),
                Triple("단축키", null, DsIcons.Keyboard),
            )
            DsCard(contentPadding = 0) {
                Column(modifier = Modifier.padding(horizontal = 15.dp)) {
                    desktopLocked.forEachIndexed { idx, (label, subtitle, icon) ->
                        if (idx > 0) HorizontalDivider(color = tokens.line)
                        SettingsRow(title = label, subtitle = subtitle, leading = icon, locked = true)
                    }
                }
            }
        }
        item {
            Text(
                "이 여섯은 기기를 바꾸는 설정이라 모바일에서 잠급니다. 목록에서 아예 빼지 않는 이유는, 없으면 사용자가 앱이 고장 났다고 읽기 때문입니다.",
                style = MaterialTheme.typography.bodyMedium,
                color = tokens.fg3,
            )
        }
        item { SectionLabel("정보") }
        item {
            DsCard {
                KeyValueRow("앱", "AgentFlow Mobile")
                serverVersion?.let { KeyValueRow("서버", it) }
                Text(
                    "계정도 원격 수집도 없습니다. MIT 라이선스.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg3,
                )
            }
        }
        item {
            CollapsibleDiagnosticsCard(
                title = "문제 해결 정보",
                subtitle = "연결 메타·디자인 기준·상태 코드 보기",
                entries = buildList {
                    host?.let {
                        add(AuthorityEntry("hostUrl", it.baseUrl))
                        add(AuthorityEntry("scope", it.scope))
                        it.environmentId?.let { env -> add(AuthorityEntry("environmentId", env)) }
                    }
                    serverVersion?.let { add(AuthorityEntry("serverVersion", it)) }
                },
                footer = {
                    Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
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
fun ScopeScreen(host: HostProfile?, onBack: () -> Unit, modifier: Modifier = Modifier) {
    ScreenList(modifier = modifier) {
        item { BackHeader(onBack = onBack, label = "설정") }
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
) {
    val tokens = AgentFlowTokens.colors
    ScreenList(modifier = modifier) {
        item { BackHeader(onBack = onBack, label = "설정") }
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
                        Text(UiFormat.usd(u.totalCostUsd), style = MaterialTheme.typography.displaySmall, color = tokens.fg)
                        Text("${UiFormat.usd(u.perDayUsd)}/일 · ${u.billingLabel}", style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace), color = tokens.fg2)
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
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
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
                if (u.budgets.isEmpty()) {
                    item { NoticeBox("설정된 예산이 없습니다", "예산은 데스크톱에서 정합니다.", emphasized = false) }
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
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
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
            .border(1.dp, tokens.line, shape),
    ) {
        Box(Modifier.fillMaxWidth(fraction.coerceIn(0f, 1f)).height(8.dp).background(color, shape))
    }
}

@Composable
private fun DailyBars(values: List<Double>, labels: List<String>) {
    val tokens = AgentFlowTokens.colors
    val max = (values.maxOrNull() ?: 0.0).coerceAtLeast(0.0001)
    DsCard {
        Row(Modifier.fillMaxWidth().height(104.dp), horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.Bottom) {
            values.forEach { v ->
                Box(
                    Modifier
                        .weight(1f)
                        .fillMaxHeight((v / max).toFloat().coerceIn(0.04f, 1f))
                        .clip(RoundedCornerShape(topStart = 3.dp, topEnd = 3.dp))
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
) {
    val tokens = AgentFlowTokens.colors
    ScreenList(modifier = modifier) {
        item { BackHeader(onBack = onBack, label = "설정") }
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
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
            Text(row.draftId, style = MaterialTheme.typography.labelLarge.copy(fontFamily = FontFamily.Monospace), color = tokens.fg2)
            if (row.isPrivate) StatusPill(row.statusLabel, StatusTone.FAILED) else StatusPill(row.statusLabel, tokens.fg2)
        }
        Text("${row.contractId} · ${row.reasonCode}", style = MaterialTheme.typography.titleMedium.copy(fontFamily = FontFamily.Monospace), color = tokens.fg)
        Text("${row.ownerRepoLabel} · 발생 ${row.occurrenceCount}건", style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
        row.linkedIssue?.let { Text(it, style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace), color = tokens.fg3) }
    }
}

@Composable
private fun ConnectorHealthCard(connector: ConnectorHealthSummary) {
    val tokens = AgentFlowTokens.colors
    DsCard {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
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
