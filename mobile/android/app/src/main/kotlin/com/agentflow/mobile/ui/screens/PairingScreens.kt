package com.agentflow.mobile.ui.screens

import android.Manifest
import android.content.Intent
import android.os.Build
import android.provider.Settings
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLetterSpacing
import com.agentflow.mobile.push.approvalAlertWording
import kotlinx.coroutines.delay
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalLifecycleOwner
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import com.agentflow.mobile.core.designsystem.components.BackHeader
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.KeyValueRow
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.ScreenTitle
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.components.innerTopHighlight
import com.agentflow.mobile.core.designsystem.components.nara.NaraNote
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacyRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacySpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacyTypeScale
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.PrimaryUiLabels
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.mvi.ConnectionUiState
import com.agentflow.mobile.domain.mvi.PairingExpiryLabel
import com.agentflow.mobile.domain.mvi.PairingFailure
import com.agentflow.mobile.domain.mvi.PairingFailureCopy
import com.agentflow.mobile.domain.mvi.PairingStep
import com.agentflow.mobile.domain.repository.PairingFailureReason
import com.agentflow.mobile.ui.BiometricAuthGate
import com.agentflow.mobile.ui.UiFormat
import com.agentflow.mobile.ui.components.ScreenList
import com.google.zxing.BarcodeFormat
import com.journeyapps.barcodescanner.BarcodeCallback
import com.journeyapps.barcodescanner.DecoratedBarcodeView
import com.journeyapps.barcodescanner.DefaultDecoderFactory

/** Everything the pairing flow can do; each entry maps to a ConnectionViewModel function. */
data class PairingActions(
    val onUpdateInput: (String) -> Unit,
    val onStage: (String) -> Unit,
    val onConfirmQrSummary: () -> Unit,
    val onCodesMatch: () -> Unit,
    val onCodesDiffer: () -> Unit,
    val onConnect: () -> Unit,
    val onFinishPermissions: () -> Unit,
    val onRestart: () -> Unit,
    val onRetry: () -> Unit,
    val onUpdateManualName: (String) -> Unit,
    val onUpdateManualHost: (String) -> Unit,
    val onUpdateManualToken: (String) -> Unit,
    val onSubmitManual: () -> Unit,
    val onClose: () -> Unit,
    val onLoadDevices: () -> Unit,
    val onRevokeCurrentDevice: () -> Unit,
    val onRegisterBiometric: () -> Unit,
    val onClearError: () -> Unit = {},
)

private val ScopeBlocked = listOf(
    "작업 넘겨받기" to "데스크톱 로컬 전용",
    "시크릿 원문 보기" to "차단",
    "백업 원본 API" to "403",
    "확인 기준·안전 규칙 편집" to "금지",
)

@Composable
fun StepHeader(step: PairingStep, title: String, subtitle: String? = null) {
    val tokens = AgentFlowTokens.colors
    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u)) {
        ScreenTitle(title)
        val line = listOfNotNull(step.indexLabel, subtitle).joinToString(" · ")
        if (line.isNotBlank()) {
            Text(line, style = MaterialTheme.typography.labelLarge.copy(fontFamily = FontFamily.Monospace), color = tokens.fg3)
        }
    }
}

@Composable
fun PairingScreen(
    state: ConnectionUiState,
    actions: PairingActions,
    devices: com.agentflow.mobile.domain.mvi.Loadable<com.agentflow.mobile.core.model.DeviceOverview>,
    nowMs: Long,
    modifier: Modifier = Modifier,
    installedAppVersion: String? = null,
    availableAppVersion: String? = null,
    onOpenAppUpdates: (() -> Unit)? = null,
    showSkipAction: Boolean = false,
    onSkip: (() -> Unit)? = null,
) {
    val pending = state.pendingPairingConfirmation
    val clockMs by rememberPairingClock(state.pairingStep, nowMs)
    androidx.compose.runtime.LaunchedEffect(state.pairingStep) {
        if (state.pairingStep == PairingStep.DONE || state.pairingStep == PairingStep.PERMISSIONS) actions.onLoadDevices()
    }
    val camera = rememberPairingCamera()
    if (state.pairingStep == PairingStep.ENTRY) {
        PairingEntryScreen(
            state = state,
            actions = actions,
            camera = camera,
            modifier = modifier,
            installedAppVersion = installedAppVersion,
            availableAppVersion = availableAppVersion,
            onOpenAppUpdates = onOpenAppUpdates,
            showSkipAction = showSkipAction,
            onSkip = onSkip,
        )
        return
    }
    if (state.pairingStep == PairingStep.HOST_CONFIRM) {
        val tokens = AgentFlowTokens.colors
        val payload = pending?.payload
        val code = pending?.comparisonCode
        Column(
            modifier = modifier
                .fillMaxSize()
                .background(tokens.bg),
        ) {
            ScreenList(
                modifier = Modifier.weight(1f),
                spacing = AgentFlowSpacing.s2_5u,
                bottomPadding = AgentFlowSpacing.s4u,
            ) {
                item { BackHeader(onBack = actions.onClose, label = "뒤로") }
                item { StepHeader(state.pairingStep, "호스트 확인") }
                item { HostConfirmContent(payload, state, clockMs) }
            }
            if (payload != null) {
                HostConfirmActionFooter(
                    hasComparisonCode = code != null,
                    actions = actions,
                )
            }
        }
        return
    }
    ScreenList(modifier = modifier) {
        item { BackHeader(onBack = actions.onClose, label = if (state.pairingStep == PairingStep.DONE) "닫기" else "뒤로") }
        when (state.pairingStep) {
            PairingStep.ENTRY -> Unit

            PairingStep.QR_SUMMARY -> {
                item { StepHeader(state.pairingStep, "QR 읽기") }
                pending?.let { item { QrSummary(it.payload, state, actions, clockMs) } }
            }

            PairingStep.HOST_CONFIRM -> Unit

            PairingStep.SCOPE -> {
                item { StepHeader(state.pairingStep, "이 기기의 권한", "나중에 데스크톱에서만 바꿀 수 있습니다") }
                item { PermissionSummaryCard(pending?.payload?.scope) }
                item { PrimaryActionButton("이 권한으로 연결", actions.onConnect, Modifier.fillMaxWidth()) }
                item { SecondaryActionButton("취소", actions.onRestart, Modifier.fillMaxWidth()) }
            }

            PairingStep.REGISTERING -> {
                item { StepHeader(state.pairingStep, "연결하는 중") }
                item {
                    NaraNote(
                        title = "호스트에 기기를 등록합니다",
                        reason = PairingExpiryLabel.of(state.inFlightPayload?.expiresAtEpochMs, clockMs),
                    )
                }
            }

            PairingStep.PERMISSIONS -> {
                item { StepHeader(state.pairingStep, "권한 등록") }
                item { PermissionsStep(actions, devices, state.activeProfile?.scope) }
            }

            PairingStep.DONE -> {
                item { PairedHeader(state.activeProfile, devices) }
                item { DevicesSection(devices, nowMs, actions.onLoadDevices, actions.onRevokeCurrentDevice) }
                if (onOpenAppUpdates != null && !installedAppVersion.isNullOrBlank()) {
                    item {
                        AppDeviceConnectionUpdateEntryRow(
                            installedVersion = installedAppVersion,
                            availableVersion = availableAppVersion,
                            onOpenUpdates = onOpenAppUpdates,
                        )
                    }
                }
                item { PrimaryActionButton("대화로", actions.onClose, Modifier.fillMaxWidth()) }
            }

            PairingStep.FAILED -> {
                item { ScreenTitle("연결하지 못했습니다") }
                val failure = state.pairingFailure ?: PairingFailure(PairingFailureReason.OTHER, "")
                item { PairingFailureCard(failure) }
                val canRetrySameQr = failure.retryPayload?.isExpiredAt(clockMs) == false
                if (canRetrySameQr) {
                    item { PrimaryActionButton("다시 연결", actions.onRetry, Modifier.fillMaxWidth()) }
                    item { SecondaryActionButton("새 QR 읽기", actions.onRestart, Modifier.fillMaxWidth()) }
                } else {
                    item { PrimaryActionButton("새 QR 읽기", actions.onRestart, Modifier.fillMaxWidth()) }
                }
                item {
                    SecondaryActionButton(
                        label = "주소 수정",
                        onClick = actions.onRestart,
                        modifier = Modifier
                            .fillMaxWidth()
                            .testTag("pairing-failed-edit-address"),
                    )
                }
            }
        }
    }
}

@Composable
private fun MacPairingGuideCard() {
    val tokens = AgentFlowTokens.colors
    DsCard {
        Text("Mac에서 QR 코드를 여세요", style = MaterialTheme.typography.titleMedium, color = tokens.fg)
        Text("1. Nara에서 설정을 여세요.", style = MaterialTheme.typography.bodyMedium, color = tokens.fg2)
        Text("2. 휴대폰과 기기를 선택하세요.", style = MaterialTheme.typography.bodyMedium, color = tokens.fg2)
        Text("3. 휴대폰 연결을 누르세요.", style = MaterialTheme.typography.bodyMedium, color = tokens.fg2)
    }
}

private enum class EntryMode {
    GUIDE,
    SCAN,
    MANUAL,
}

@Composable
internal fun PairingEntryScreen(
    state: ConnectionUiState,
    actions: PairingActions,
    camera: PairingCamera,
    modifier: Modifier = Modifier,
    installedAppVersion: String? = null,
    availableAppVersion: String? = null,
    onOpenAppUpdates: (() -> Unit)? = null,
    showSkipAction: Boolean = false,
    onSkip: (() -> Unit)? = null,
) {
    var entryMode by rememberSaveable(showSkipAction) {
        mutableStateOf(if (showSkipAction) EntryMode.GUIDE else EntryMode.SCAN)
    }
    var manual by rememberSaveable { mutableStateOf(false) }
    val isManualMode = if (showSkipAction) entryMode == EntryMode.MANUAL else manual
    val denied = camera.access == PairingCameraAccess.RETRY || camera.access == PairingCameraAccess.SETTINGS
    val tokens = AgentFlowTokens.colors
    val skipAction = onSkip ?: actions.onClose
    fun LazyListScope.connectionInfo() {
        state.statusMessage?.let { item { NoticeBox("연결했습니다", it, icon = DsIcons.CheckCircle) } }
        state.errorMessage?.let { item { NoticeBox("연결할 수 없습니다", it, tone = NoticeTone.DANGER) } }
    }
    fun LazyListScope.updates() {
        if (onOpenAppUpdates != null && !installedAppVersion.isNullOrBlank()) {
            item {
                AppDeviceConnectionUpdateEntryRow(
                    installedVersion = installedAppVersion,
                    availableVersion = availableAppVersion,
                    onOpenUpdates = onOpenAppUpdates,
                )
            }
        }
    }
    BackHandler(enabled = isManualMode || (showSkipAction && entryMode == EntryMode.SCAN)) {
        actions.onClearError()
        if (showSkipAction) {
            entryMode = EntryMode.GUIDE
        } else {
            manual = false
        }
    }
    BackHandler(enabled = showSkipAction && entryMode == EntryMode.GUIDE) {
        skipAction()
    }
    if (showSkipAction && entryMode == EntryMode.GUIDE) {
        Column(modifier.fillMaxSize().background(tokens.bg)) {
            ScreenList(modifier = Modifier.weight(1f), bottomPadding = AgentFlowSpacing.s4u) {
                item { BackHeader(onBack = skipAction, title = "기기 연결") }
                connectionInfo()
                item { MacPairingGuideCard() }
                item {
                    PrimaryActionButton(
                        "QR 코드 스캔",
                        {
                            actions.onClearError()
                            entryMode = EntryMode.SCAN
                        },
                        Modifier.fillMaxWidth(),
                    )
                }
                item {
                    SecondaryActionButton(
                        "주소와 코드로 연결",
                        {
                            actions.onClearError()
                            entryMode = EntryMode.MANUAL
                        },
                        Modifier.fillMaxWidth(),
                    )
                }
                item { SecondaryActionButton("나중에 연결", skipAction, Modifier.fillMaxWidth()) }
                updates()
            }
        }
        return
    }
    if (denied && !isManualMode) {
        Column(modifier.fillMaxSize().background(tokens.bg)) {
            ScreenList(modifier = Modifier.weight(1f), bottomPadding = AgentFlowSpacing.s4u) {
                item {
                    BackHeader(
                        onBack = {
                            if (showSkipAction) {
                                actions.onClearError()
                                entryMode = EntryMode.GUIDE
                            } else {
                                actions.onClose()
                            }
                        },
                        title = "기기 연결",
                    )
                }
                connectionInfo()
                item { ScreenTitle(if (showSkipAction) "카메라 권한이 필요해요" else "주소로 연결할 수 있어요", Modifier.semantics { heading() }) }
                item {
                    Text(
                        if (showSkipAction) {
                            "권한을 거절했어요. 주소와 코드로 연결하거나 나중에 연결할 수 있어요."
                        } else {
                            "카메라 권한이 없어 QR 코드를 읽을 수 없습니다."
                        },
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg2,
                    )
                }
                if (!showSkipAction) {
                    item { MacPairingGuideCard() }
                }
                if (showSkipAction) {
                    item { SecondaryActionButton("나중에 연결", skipAction, Modifier.fillMaxWidth()) }
                }
                if (camera.access == PairingCameraAccess.SETTINGS) {
                    item { SecondaryActionButton("카메라 권한 확인", camera.check, Modifier.fillMaxWidth()) }
                }
                if (camera.settingsUnavailable) {
                    item { NoticeBox("앱 설정을 열 수 없습니다", "기기 설정에서 카메라 권한을 확인하세요.", tone = NoticeTone.WARN) }
                }
                updates()
            }
            Column(
                modifier = Modifier.fillMaxWidth().navigationBarsPadding().padding(AgentFlowSpacing.s4u),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
            ) {
                PrimaryActionButton(
                    if (showSkipAction) "주소와 코드로 연결" else "주소로 연결",
                    {
                        actions.onClearError()
                        if (showSkipAction) entryMode = EntryMode.MANUAL else manual = true
                    },
                    Modifier.fillMaxWidth(),
                )
                SecondaryActionButton(
                    if (camera.access == PairingCameraAccess.SETTINGS) "카메라 설정 열기" else "카메라 권한 확인",
                    if (camera.access == PairingCameraAccess.SETTINGS) camera.openSettings else camera.check,
                    Modifier.fillMaxWidth(),
                )
            }
        }
        return
    }
    ScreenList(modifier = modifier) {
        item {
            BackHeader(
                onBack = {
                    if (isManualMode) {
                        actions.onClearError()
                        if (showSkipAction) entryMode = EntryMode.GUIDE else manual = false
                    } else if (showSkipAction) {
                        actions.onClearError()
                        entryMode = EntryMode.GUIDE
                    } else {
                        actions.onClose()
                    }
                },
                title = "기기 연결",
            )
        }
        connectionInfo()
        if (!isManualMode && !showSkipAction) {
            item { MacPairingGuideCard() }
        }
        if (!isManualMode && camera.access == PairingCameraAccess.SCAN) {
            item { QrScanner(onScanned = actions.onStage) }
            item {
                Text(
                    "데스크톱 Nara의 모바일 연결 화면에 있는 QR을 사각형 안에 맞추세요.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg2,
                )
            }
        } else if (!isManualMode) {
            item { Text("QR을 읽으려면 카메라 권한이 필요합니다.", style = MaterialTheme.typography.bodyMedium, color = tokens.fg2) }
            item { SecondaryActionButton("카메라 허용", camera.check, Modifier.fillMaxWidth()) }
        }
        if (isManualMode) item { ManualConnect(state, actions) }
        item { LinkEntry(state, actions) }
        if (!isManualMode) {
            item {
                SecondaryActionButton(
                    if (showSkipAction) "주소와 코드로 연결" else "주소와 연결 코드로 직접 연결",
                    {
                        actions.onClearError()
                        if (showSkipAction) entryMode = EntryMode.MANUAL else manual = true
                    },
                    Modifier.fillMaxWidth(),
                )
            }
        }
        if (isManualMode && showSkipAction) {
            item {
                SecondaryActionButton(
                    "취소",
                    {
                        actions.onClearError()
                        entryMode = EntryMode.GUIDE
                    },
                    Modifier.fillMaxWidth(),
                )
            }
        }
        updates()
    }
}

private const val PAIRING_CLOCK_TICK_MS = 1_000L

private val pairingStepsWithCountdown = setOf(
    PairingStep.HOST_CONFIRM,
    PairingStep.QR_SUMMARY,
    PairingStep.SCOPE,
    PairingStep.REGISTERING,
    PairingStep.FAILED,
)

@Composable
private fun rememberPairingClock(step: PairingStep, fallbackNowMs: Long) =
    produceState(maxOf(fallbackNowMs, System.currentTimeMillis()), step) {
        value = System.currentTimeMillis()
        while (step in pairingStepsWithCountdown) {
            delay(PAIRING_CLOCK_TICK_MS)
            value = System.currentTimeMillis()
        }
    }

internal class QrScanDebouncer(
    private val samePayloadCooldownMs: Long = 2_500L,
    private val clockMs: () -> Long = { System.currentTimeMillis() },
) {
    private var lastPayload: String? = null
    private var lastAcceptedAtMs: Long = 0L

    fun shouldAccept(rawPayload: String?): Boolean {
        val trimmed = rawPayload?.trim().orEmpty()
        if (trimmed.isEmpty()) return false
        val now = clockMs()
        if (trimmed == lastPayload && (now - lastAcceptedAtMs) < samePayloadCooldownMs) {
            return false
        }
        lastPayload = trimmed
        lastAcceptedAtMs = now
        return true
    }
}

private const val QR_REARM_DELAY_MS = 1_000L

/** Live camera view that only decodes QR codes; the decoded text goes through the same parser as a pasted link. */
@Composable
private fun QrScanner(onScanned: (String) -> Unit) {
    val tokens = AgentFlowTokens.colors
    val context = LocalContext.current
    val shape = RoundedCornerShape(AgentFlowLegacyRadius.dp18)
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .aspectRatio(1f)
            .clip(shape)
            .background(tokens.sunk)
            .border(AgentFlowBorder.hairline, tokens.line2, shape),
        contentAlignment = Alignment.Center,
    ) {
        val lifecycle = LocalLifecycleOwner.current.lifecycle
        val latestOnScanned by rememberUpdatedState(onScanned)
        val debouncer = remember { QrScanDebouncer() }
        var scanAttempt by remember { mutableIntStateOf(0) }
        var acceptingScans by remember { mutableStateOf(false) }
        val view = remember {
            DecoratedBarcodeView(context).apply {
                barcodeView.decoderFactory = DefaultDecoderFactory(listOf(BarcodeFormat.QR_CODE))
                setStatusText("")
            }
        }
        DisposableEffect(view, lifecycle) {
            val observer = LifecycleEventObserver { _, event ->
                when (event) {
                    Lifecycle.Event.ON_RESUME -> {
                        acceptingScans = context.canScanPairingQr()
                        if (acceptingScans) view.resume()
                    }
                    Lifecycle.Event.ON_PAUSE -> {
                        acceptingScans = false
                        view.pause()
                    }
                    else -> Unit
                }
            }
            lifecycle.addObserver(observer)
            onDispose {
                acceptingScans = false
                lifecycle.removeObserver(observer)
                view.pause()
            }
        }
        LaunchedEffect(view, scanAttempt) {
            if (scanAttempt > 0) {
                delay(QR_REARM_DELAY_MS)
            }
            view.decodeSingle(
                BarcodeCallback { result ->
                    val text = result.text
                    if (acceptingScans && text != null && context.canScanPairingQr() && debouncer.shouldAccept(text)) {
                        latestOnScanned(text)
                    }
                    scanAttempt += 1
                },
            )
        }
        AndroidView(factory = { view }, modifier = Modifier.fillMaxWidth().aspectRatio(1f))
    }
}

@Composable
private fun LinkEntry(state: ConnectionUiState, actions: PairingActions) {
    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
        OutlinedTextField(
            value = state.pairingInput,
            onValueChange = actions.onUpdateInput,
            label = { Text("연결 링크") },
            placeholder = { Text("agentflow://pair?…") },
            modifier = Modifier.fillMaxWidth(),
        )
        PrimaryActionButton(
            "다음",
            { actions.onStage(state.pairingInput) },
            Modifier.fillMaxWidth(),
            enabled = state.pairingInput.isNotBlank(),
        )
    }
}

private fun hostOf(payload: PairingPayload): String = payload.primaryBaseUrl.substringAfter("://").substringBefore("/")

private fun networkLabel(payload: PairingPayload): String {
    val host = hostOf(payload)
    return when (payload.transportKind) {
        TailscaleTransportKind.LAN_FALLBACK -> payload.transportKind.labelKo
        else -> UiFormat.tailnetName(host)?.let { "$it · 사설" } ?: "Tailnet · 사설"
    }
}

/** The scanned payload, read back to the user before anything is sent. */
@Composable
private fun QrSummary(payload: PairingPayload, state: ConnectionUiState, actions: PairingActions, nowMs: Long) {
    val tokens = AgentFlowTokens.colors
    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u)) {
        Text(
            payload.primaryBaseUrl,
            style = MaterialTheme.typography.labelLarge.copy(fontFamily = FontFamily.Monospace),
            color = tokens.fg2,
            modifier = Modifier
                .fillMaxWidth()
                .background(tokens.sunk, RoundedCornerShape(AgentFlowRadius.md))
                .padding(AgentFlowSpacing.s3_5u),
        )
        DsCard {
            KeyValueRow("호스트", hostOf(payload))
            (state.hostPreview?.environmentId ?: payload.environmentId)?.let { KeyValueRow("환경", it) }
            KeyValueRow("권한", PrimaryUiLabels.pairingPermissionKo(payload.scope))
            if (payload.isExchangeCode) KeyValueRow("QR", PairingExpiryLabel.of(payload.expiresAtEpochMs, nowMs))
        }
        NoticeBox(
            "내 Tailnet이 맞는지 확인하세요",
            "이름이 비슷한 다른 호스트에 연결하면 승인 권한이 그쪽으로 넘어갑니다.",
            tone = NoticeTone.WARN,
        )
        PrimaryActionButton("호스트 확인하고 연결", actions.onConfirmQrSummary, Modifier.fillMaxWidth())
        SecondaryActionButton("다시 읽기", actions.onRestart, Modifier.fillMaxWidth())
        Text(
            "기기 키는 기기 보안 저장소에 보관되고 서버로 나가지 않습니다.",
            style = MaterialTheme.typography.bodyMedium,
            color = tokens.fg3,
        )
    }
}

@Composable
private fun HostConfirmContent(payload: PairingPayload?, state: ConnectionUiState, nowMs: Long) {
    val tokens = AgentFlowTokens.colors
    if (payload == null) return
    val preview = state.hostPreview
    val code = state.pendingPairingConfirmation?.comparisonCode
    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u)) {
        if (code != null) {
            DsCard(contentPadding = 12) {
                Column(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                ) {
                    Text("데스크톱에 표시된 코드", style = MaterialTheme.typography.labelMedium, color = tokens.fg4)
                    Text(
                        code,
                        style = MaterialTheme.typography.displaySmall.copy(
                            fontFamily = FontFamily.Monospace,
                            fontWeight = FontWeight.Bold,
                            fontSize = AgentFlowLegacyTypeScale.size28,
                            letterSpacing = AgentFlowLetterSpacing.code,
                        ),
                        color = tokens.fg,
                    )
                    Text("두 화면의 코드가 같아야 합니다", style = MaterialTheme.typography.labelMedium, color = tokens.fg4)
                }
            }
        } else {
            NoticeBox("이 QR에는 비교할 코드가 없습니다", "호스트 주소가 데스크톱 화면과 같은지 직접 확인하세요.", tone = NoticeTone.WARN)
        }
        DsCard(contentPadding = 12) {
            KeyValueRow("호스트", hostOf(payload), labelWidth = 64)
            KeyValueRow("네트워크", networkLabel(payload), labelWidth = 64)
            (preview?.environmentId ?: payload.environmentId)?.let { KeyValueRow("환경", it, labelWidth = 64) }
            preview?.afVersion?.trim()?.takeIf { it.isNotEmpty() }?.let {
                KeyValueRow("엔진", "v${it.removePrefix("v")}", labelWidth = 64)
            }
            preview?.serverVersion?.trim()?.takeIf { it.isNotEmpty() }?.let {
                KeyValueRow("서버", "v${it.removePrefix("v")}", labelWidth = 64)
            }
            KeyValueRow("권한", PrimaryUiLabels.pairingPermissionKo(payload.scope), labelWidth = 64)
            if (payload.isExchangeCode) KeyValueRow("QR", PairingExpiryLabel.of(payload.expiresAtEpochMs, nowMs), labelWidth = 64)
        }
        NoticeBox(
            "내 Tailnet이 맞는지 확인하세요",
            "이름이 비슷한 다른 호스트에 연결하면 승인 권한이 그쪽으로 넘어갑니다. Tailnet 이름과 기기 이름을 데스크톱 화면과 직접 대조해 주세요.",
            tone = NoticeTone.WARN,
            modifier = Modifier.padding(bottom = AgentFlowSpacing.s2u),
        )
    }
}

@Composable
private fun HostConfirmActionFooter(
    hasComparisonCode: Boolean,
    actions: PairingActions,
) {
    val tokens = AgentFlowTokens.colors
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(tokens.bg)
            .navigationBarsPadding(),
    ) {
        HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s2_5u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
            PrimaryActionButton(
                label = if (hasComparisonCode) "코드가 같습니다" else "주소가 같습니다",
                onClick = actions.onCodesMatch,
                modifier = Modifier.fillMaxWidth(),
            )
            SecondaryActionButton(
                label = "다릅니다, 중단",
                onClick = actions.onCodesDiffer,
                modifier = Modifier.fillMaxWidth(),
            )
        }
    }
}

@Composable
private fun ManualConnect(state: ConnectionUiState, actions: PairingActions) {
    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
        SectionLabel("직접 연결")
        OutlinedTextField(state.manualNameInput, actions.onUpdateManualName, label = { Text("이름") }, modifier = Modifier.fillMaxWidth())
        OutlinedTextField(state.manualHostInput, actions.onUpdateManualHost, label = { Text("호스트 주소") }, modifier = Modifier.fillMaxWidth())
        OutlinedTextField(
            state.manualTokenInput,
            actions.onUpdateManualToken,
            label = { Text("연결 코드 또는 토큰") },
            placeholder = { Text("afp_… 또는 cds_…") },
            modifier = Modifier.fillMaxWidth(),
        )
        PrimaryActionButton(
            "직접 연결",
            actions.onSubmitManual,
            Modifier.fillMaxWidth(),
            enabled = state.manualHostInput.isNotBlank() && !state.isBusy,
        )
    }
}

@Composable
fun PermissionSummaryCard(scope: String?) {
    val tokens = AgentFlowTokens.colors
    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
        DsCard {
            KeyValueRow("권한", PrimaryUiLabels.pairingPermissionKo(scope))
        }
        Text(
            "권한은 데스크톱 QR이 정합니다. 바꾸려면 데스크톱에서 새 QR을 만드세요.",
            style = MaterialTheme.typography.bodyMedium,
            color = tokens.fg3,
        )
    }
}

@Composable
fun ScopeBlockedList() {
    val tokens = AgentFlowTokens.colors
    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
        SectionLabel("어느 권한이든 막히는 것")
        DsCard {
            ScopeBlocked.forEachIndexed { idx, (item, status) ->
                if (idx > 0) HorizontalDivider(color = tokens.line)
                Row(
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
                    verticalAlignment = Alignment.CenterVertically,
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Icon(DsIcons.Lock, null, tint = tokens.fg3, modifier = Modifier.size(AgentFlowLegacySpacing.dp18))
                    Text(item, style = MaterialTheme.typography.bodyLarge, color = tokens.fg2, modifier = Modifier.weight(1f))
                    Text(status, style = MaterialTheme.typography.labelMedium.copy(fontFamily = FontFamily.Monospace), color = tokens.fg3)
                }
            }
        }
    }
}

@Composable
private fun PermissionsStep(
    actions: PairingActions,
    devices: com.agentflow.mobile.domain.mvi.Loadable<com.agentflow.mobile.core.model.DeviceOverview>,
    grantedScope: String?,
) {
    val tokens = AgentFlowTokens.colors
    val context = LocalContext.current
    var strongAvailable by remember { mutableStateOf(BiometricAuthGate.isStrongAvailable(context)) }
    val keyRegistered = (devices as? com.agentflow.mobile.domain.mvi.Loadable.Loaded)?.value?.devices?.firstOrNull { it.isCurrent }?.biometricKeyRegistered
    var notificationsAsked by rememberSaveable { mutableStateOf(false) }
    val notificationLauncher = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { notificationsAsked = true }
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    // Coming back from the system enrollment screen re-checks the biometric.
    DisposableEffect(lifecycle) {
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_RESUME) strongAvailable = BiometricAuthGate.isStrongAvailable(context)
        }
        lifecycle.addObserver(observer)
        onDispose { lifecycle.removeObserver(observer) }
    }

    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u)) {
        DsCard(contentPadding = 16) {
            Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3_5u), verticalAlignment = Alignment.CenterVertically) {
                Icon(DsIcons.Fingerprint, null, tint = tokens.fg, modifier = Modifier.size(AgentFlowSpacing.s7u - AgentFlowSpacing.s1u))
                Column {
                    Text("지문 인증", style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                    Text("필수", style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
                }
            }
            Text(
                "등록하지 않으면 결제와 영구 삭제 승인, 전체 봇 멈춤 해제, Diff·증거 열람을 이 기기에서 할 수 없습니다. 나머지 기능은 그대로 쓸 수 있습니다.",
                style = MaterialTheme.typography.bodyMedium,
                color = tokens.fg2,
            )
            if (keyRegistered == true) {
                StatusPill("등록됨", StatusTone.DONE)
            } else if (keyRegistered == null) {
                StatusPill("확인 중", tokens.fg3)
            } else if (strongAvailable) {
                PrimaryActionButton("지문 인증 등록", actions.onRegisterBiometric, icon = DsIcons.Fingerprint)
            } else {
                PrimaryActionButton(
                    "지문 인증 등록",
                    onClick = {
                        val intent = if (Build.VERSION.SDK_INT >= 30) {
                            Intent(Settings.ACTION_BIOMETRIC_ENROLL).putExtra(
                                Settings.EXTRA_BIOMETRIC_AUTHENTICATORS_ALLOWED,
                                androidx.biometric.BiometricManager.Authenticators.BIOMETRIC_STRONG,
                            )
                        } else {
                            Intent(Settings.ACTION_SECURITY_SETTINGS)
                        }
                        context.startActivity(intent)
                    },
                    icon = DsIcons.Fingerprint,
                )
            }
        }
        DsCard(contentPadding = 16) {
            Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3_5u), verticalAlignment = Alignment.CenterVertically) {
                Icon(DsIcons.Bell, null, tint = tokens.fg2, modifier = Modifier.size(AgentFlowSpacing.s7u - AgentFlowSpacing.s1u))
                Column {
                    Text("알림", style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                    Text("권장", style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
                }
            }
            Text(
                "${approvalAlertWording()}. 본문은 \"봇 이름: 종류 승인 필요\"로 고정이고 금액·수신자·해시는 들어가지 않습니다.",
                style = MaterialTheme.typography.bodyMedium,
                color = tokens.fg2,
            )
            if (Build.VERSION.SDK_INT >= 33 && !notificationsAsked) {
                SecondaryActionButton("알림 허용", { notificationLauncher.launch(Manifest.permission.POST_NOTIFICATIONS) }, icon = DsIcons.Bell)
            } else {
                StatusPill(if (notificationsAsked) "응답함" else "허용됨", tokens.fg2)
            }
        }
        DsCard(contentPadding = 16) {
            Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3_5u), verticalAlignment = Alignment.Top) {
                Icon(DsIcons.Lock, null, tint = tokens.fg3, modifier = Modifier.size(AgentFlowComponentSize.iconLg))
                Column {
                    Text("기기 키", style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                    Text(
                        "기기 보안 저장소에 보관 · 서버로 나가지 않음",
                        style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                        color = tokens.fg3,
                    )
                }
            }
            HorizontalDivider(color = tokens.line)
            Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3_5u), verticalAlignment = Alignment.Top) {
                Icon(DsIcons.CheckCircle, null, tint = tokens.fg3, modifier = Modifier.size(AgentFlowComponentSize.iconLg))
                Column {
                    Text("권한", style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                    Text(
                        PrimaryUiLabels.pairingPermissionKo(grantedScope),
                        style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                        color = tokens.fg3,
                    )
                }
            }
        }
        PrimaryActionButton("완료", actions.onFinishPermissions, Modifier.fillMaxWidth())
    }
}

@Composable
private fun PairedHeader(
    host: HostProfile?,
    devices: com.agentflow.mobile.domain.mvi.Loadable<com.agentflow.mobile.core.model.DeviceOverview>,
) {
    val tokens = AgentFlowTokens.colors
    val cardShape = RoundedCornerShape(AgentFlowRadius.lg)
    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u)) {
        ScreenTitle("연결됨")
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .clip(cardShape)
                .background(tokens.s1, cardShape)
                .innerTopHighlight(
                    highlightColor = tokens.hl,
                    shape = cardShape,
                    borderColor = tokens.line,
                )
                .padding(AgentFlowLegacySpacing.dp15),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(DsIcons.CheckCircle, contentDescription = null, tint = tokens.done, modifier = Modifier.size(AgentFlowComponentSize.avatarSm))
            Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(AgentFlowLegacySpacing.dp3)) {
                Text(
                    host?.let { "${hostLabel(it)}에 연결됐습니다" } ?: "연결됐습니다",
                    style = MaterialTheme.typography.titleMedium,
                    color = tokens.fg,
                )
                host?.let {
                    val registered = (devices as? com.agentflow.mobile.domain.mvi.Loadable.Loaded)?.value?.devices?.firstOrNull { d -> d.isCurrent }?.biometricKeyRegistered
                    val biometric = when (registered) {
                        true -> " · 지문 인증 등록됨"
                        false -> " · 지문 인증 미등록"
                        null -> ""
                    }
                    Text(
                        "권한 ${PrimaryUiLabels.mobileScopeLabelKo(it.scope)}$biometric",
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg2,
                    )
                }
            }
        }
    }
}

private fun hostLabel(host: HostProfile): String = UiFormat.hostLabel(host.baseUrl, host.displayName)

@Composable
private fun PairingFailureCard(failure: PairingFailure) {
    val copy = PairingFailureCopy.of(failure)
    if (failure.reason == PairingFailureReason.OTHER) {
        NaraNote(title = copy.body, isError = true)
    } else {
        NaraNote(title = copy.title, reason = copy.body, isError = true)
    }
}
