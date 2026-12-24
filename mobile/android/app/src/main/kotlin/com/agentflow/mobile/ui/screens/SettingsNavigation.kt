package com.agentflow.mobile.ui.screens

import android.app.TimePickerDialog
import android.text.format.DateFormat
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.Dp
import com.agentflow.mobile.core.designsystem.components.BackHeader
import com.agentflow.mobile.core.designsystem.components.LayerHeader
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.SettingsRow
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ProviderEntry
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.domain.repository.ImageEngine
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.prefs.DevicePrefsState
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.ui.components.ConnectionExpiredLine
import com.agentflow.mobile.ui.components.LocalProviderDirectory
import com.agentflow.mobile.ui.components.NavigationGroupRow
import com.agentflow.mobile.ui.components.ScreenList
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import java.time.LocalTime
import kotlinx.coroutines.launch
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing

internal enum class SettingsArea(val label: String) { PERSONAL("개인 설정"), WORKSPACE("작업 공간"), SYSTEM("시스템") }

internal enum class SettingsPage(val area: SettingsArea, val title: String, val detail: String) {
    GENERAL(SettingsArea.PERSONAL, "일반", "화면 테마, 표시 언어와 후속 제안"),
    ALERTS(SettingsArea.PERSONAL, "알림 · 음성", "승인 알림, 음성 읽기와 조용한 시간"),
    KEYS(SettingsArea.PERSONAL, "단축키", "외부 키보드로 화면 이동"),
    MODELS(SettingsArea.WORKSPACE, "모델 · 계정", "프로바이더, 연결 계정과 CLI 업데이트, 이미지와 보조 모델"),
    ACCESS(SettingsArea.WORKSPACE, "권한 · 프로젝트", "권한 범위, 확인 기준과 프로젝트 환경"),
    BOTS(SettingsArea.WORKSPACE, "봇 관리", "봇 프로필, 색상, 스킬과 자동화"),
    CHANNELS(SettingsArea.WORKSPACE, "연결 · 채널", "외부 채널과 소셜 계정 상태"),
    FLOW(SettingsArea.WORKSPACE, "작업 흐름 · 에이전트", "작업과 PR, 예약 작업, 운영 점검"),
    REVIEW(SettingsArea.WORKSPACE, "코드 리뷰", "병렬 리뷰, 계정별 리뷰어와 최대 라운드"),
    APPROVED_MEMORY(SettingsArea.WORKSPACE, "승인한 기억", "새 대화에서 재사용할 승인 기억 확인과 철회"),
    COST(SettingsArea.WORKSPACE, "사용량 · 예산", "비용, 구독 한도와 예산 알림"),
    DEVICES(SettingsArea.SYSTEM, "기기 · 업데이트", "기기 연결, 지문 인증과 문제 해결 정보"),
    INCIDENTS(SettingsArea.SYSTEM, "안전 · 장애 이력", "장애 기록과 대응"),
    ABOUT(SettingsArea.SYSTEM, "앱 정보", "앱과 서버 버전"),
}

private val SettingsPage.icon
    get() = when (this) {
        SettingsPage.GENERAL -> DsIcons.Settings
        SettingsPage.ALERTS -> DsIcons.Bell
        SettingsPage.KEYS -> DsIcons.Keyboard
        SettingsPage.MODELS -> DsIcons.Layers
        SettingsPage.ACCESS -> DsIcons.Shield
        SettingsPage.BOTS -> DsIcons.BotFace
        SettingsPage.CHANNELS -> DsIcons.Channels
        SettingsPage.FLOW -> DsIcons.Flow
        SettingsPage.REVIEW -> DsIcons.Changes
        SettingsPage.APPROVED_MEMORY -> DsIcons.CheckCircle
        SettingsPage.COST -> DsIcons.Gauge
        SettingsPage.DEVICES -> DsIcons.Device
        SettingsPage.INCIDENTS -> DsIcons.Warning
        SettingsPage.ABOUT -> DsIcons.Info
    }

@Composable
internal fun SettingsLayerList(
    onClose: (() -> Unit)?,
    modifier: Modifier = Modifier,
    onBack: (() -> Unit)? = null,
    backLabel: String = "설정",
    standaloneLabel: String = backLabel,
    action: (@Composable () -> Unit)? = null,
    spacing: Dp = AgentFlowSpacing.s3u,
    listModifier: Modifier = Modifier,
    onReconnectExpired: (() -> Unit)? = null,
    content: LazyListScope.() -> Unit,
) {
    if (onClose == null) {
        ScreenList(modifier.then(listModifier), spacing) {
            item { BackHeader(requireNotNull(onBack), label = standaloneLabel, trailing = action) }
            connectionExpiredItem(onReconnectExpired)
            content()
        }
        return
    }
    Column(modifier.fillMaxSize().background(AgentFlowTokens.colors.bg)) {
        LayerHeader(
            title = backLabel,
            action = action,
            closeLabel = "설정 닫기",
            onClose = onClose,
            onBack = onBack,
            modifier = Modifier.padding(horizontal = AgentFlowSpacing.s4u),
        )
        ScreenList(modifier = Modifier.weight(1f).then(listModifier), spacing = spacing) {
            connectionExpiredItem(onReconnectExpired)
            content()
        }
    }
}

private fun LazyListScope.connectionExpiredItem(onReconnect: (() -> Unit)?) {
    if (onReconnect != null) item(key = "connection-expired") { ConnectionExpiredLine(onReconnect) }
}

@Composable
internal fun SettingsIndex(
    query: String,
    update: (String) -> Unit,
    onClose: () -> Unit,
    open: (SettingsPage) -> Unit,
    modifier: Modifier = Modifier,
    onReconnectExpired: (() -> Unit)? = null,
) {
    val groups = remember(query) {
        SettingsPage.entries.filter { page ->
            listOf(page.title, page.detail, page.area.label).any { it.contains(query.trim(), ignoreCase = true) }
        }.groupBy { it.area }
    }
    SettingsLayerList(onClose, modifier, spacing = Dp.Hairline, onReconnectExpired = onReconnectExpired) {
        item { SearchInput("설정 검색", query, update) }
        if (groups.isEmpty()) item { Text("검색 결과가 없습니다") }
        groups.forEach { (area, pages) ->
            item(key = area.name) { SectionLabel(area.label, Modifier.padding(vertical = AgentFlowSpacing.s3u)) }
            pages.forEachIndexed { index, page ->
                item(key = page.name) {
                    NavigationGroupRow(page.title, page.detail, page.icon, index, pages.size, onClick = { open(page) })
                }
            }
        }
    }
}

@Composable
internal fun QuietRangeDialog(prefs: DevicePrefsState, dismiss: () -> Unit, save: (LocalTime, LocalTime) -> Unit) {
    var start by rememberSaveable { mutableStateOf(prefs.quietStart) }
    var end by rememberSaveable { mutableStateOf(prefs.quietEnd) }
    val context = LocalContext.current
    fun choose(value: LocalTime, onSet: (LocalTime) -> Unit) {
        TimePickerDialog(context, { _, hour, minute -> onSet(LocalTime.of(hour, minute)) }, value.hour, value.minute, DateFormat.is24HourFormat(context)).show()
    }
    AlertDialog(
        onDismissRequest = dismiss,
        title = { Text("조용한 시간") },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState())) {
                SettingsRow("시작", subtitle = start.toString(), onClick = { choose(start) { start = it } })
                SettingsRow("종료", subtitle = end.toString(), onClick = { choose(end) { end = it } })
                Text(if (start == end) "시작과 종료는 달라야 합니다." else "이 시간에는 이 기기의 작업 알림을 보내지 않습니다.")
            }
        },
        confirmButton = { TextButton({ save(start, end); dismiss() }, enabled = start != end) { Text("저장") } },
        dismissButton = { TextButton(dismiss) { Text("취소") } },
    )
}

@Composable
private fun PreferenceDialog(
    title: String,
    enabled: Boolean,
    close: () -> Unit,
    save: suspend () -> Result<String>,
    content: @Composable (Boolean) -> Unit,
) {
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    AlertDialog(
        modifier = Modifier.imePadding(),
        onDismissRequest = { if (!busy) close() },
        title = { Text(title) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u)) {
                content(busy)
                error?.let { Text(it) }
            }
        },
        confirmButton = {
            TextButton(enabled = enabled && !busy, onClick = {
                if (busy) return@TextButton
                busy = true
                scope.launch {
                    try {
                        save().onSuccess { close() }.onFailure { error = it.message }
                    } finally { busy = false }
                }
            }) { Text(if (busy) "저장 중" else "저장") }
        },
        dismissButton = { TextButton(close, enabled = !busy) { Text("취소") } },
    )
}

@Composable
internal fun BudgetDialog(close: () -> Unit, save: suspend (Double) -> Result<String>) {
    var amount by rememberSaveable { mutableStateOf("") }
    val value = amount.trim().replace(',', '.').toDoubleOrNull()?.takeIf { it.isFinite() && it > 0.0 }
    PreferenceDialog("예산 알림", value != null, close, { save(requireNotNull(value)) }) { busy ->
        Text("전체 프로젝트의 일일 알림 한도입니다. 80%부터 경고합니다. 기존 모바일 알림은 이 값으로 변경됩니다.")
        OutlinedTextField(amount, { amount = it }, Modifier.fillMaxWidth(), singleLine = true, enabled = !busy,
            label = { Text("한도 (USD)") }, keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Decimal),
            isError = amount.isNotEmpty() && value == null)
    }
}

@Composable
internal fun AccountDialog(close: () -> Unit, save: suspend (WorkspaceEdit.Account) -> Result<String>) {
    val providers = LocalProviderDirectory.current.entries
    var provider by rememberSaveable { mutableStateOf<String?>(null) }
    var name by rememberSaveable { mutableStateOf("") }
    PreferenceDialog("계정 추가", provider != null && name.isNotBlank(), close, { save(WorkspaceEdit.Account(ProviderId(requireNotNull(provider)), name)) }) { busy ->
        AccountFields(providers, provider, name, busy, onProvider = { provider = it }, onName = { name = it })
    }
}

@Composable
internal fun AccountFields(
    providers: List<ProviderEntry>,
    provider: String?,
    name: String,
    busy: Boolean,
    onProvider: (String) -> Unit,
    onName: (String) -> Unit,
) {
    Text("새 프로필은 비활성 상태로 추가됩니다. 연결된 컴퓨터에서 로그인하고 사용을 허용하세요.")
    if (providers.isEmpty()) Text("연결된 컴퓨터에서 프로바이더 목록을 받지 못했습니다. 연결을 확인하세요.")
    providers.forEach { option ->
        val reason = if (option.usesLogin) null else "이 프로바이더는 로그인 계정을 쓰지 않습니다."
        SettingsRow(
            option.displayName,
            subtitle = reason ?: if (provider == option.id.wire) "선택됨" else null,
            onClick = if (busy || reason != null) null else ({ onProvider(option.id.wire) }),
        )
    }
    OutlinedTextField(name, onName, Modifier.fillMaxWidth(), label = { Text("계정 표시 이름") }, singleLine = true, enabled = !busy)
}

@Composable
internal fun ImageDialog(host: HostProfile, workspace: WorkspaceViewModel, writable: Boolean, close: () -> Unit) {
    var engines by remember { mutableStateOf<List<ImageEngine>?>(null) }
    var failure by remember { mutableStateOf<String?>(null) }
    var selected by remember { mutableStateOf<String?>(null) }
    var retry by remember { mutableStateOf(0) }
    LaunchedEffect(host, retry) {
        failure = null
        workspace.imageEngines(host).onSuccess { engines = it }.onFailure { failure = it.message }
    }
    PreferenceDialog("이미지와 보조 모델", writable && selected != null, close,
        { workspace.apply(host, WorkspaceEdit.Image(requireNotNull(selected))) }) { busy ->
        when {
            failure != null -> SettingsRow(failure.orEmpty(), subtitle = "다시 시도", onClick = { retry++ })
            engines == null -> Text("이미지 모델 확인 중")
            else -> {
                SettingsRow("자동 선택", subtitle = if (selected == "auto") "선택됨" else null,
                    onClick = if (writable && !busy) ({ selected = "auto" }) else null)
                engines.orEmpty().forEach { engine ->
                    SettingsRow(engine.label, subtitle = when {
                        !engine.available -> "사용할 수 없음"
                        selected == engine.id -> "선택됨"
                        engine.active -> "사용 중"
                        else -> null
                    }, onClick = if (writable && !busy && engine.available) ({ selected = engine.id }) else null)
                }
            }
        }
    }
}
