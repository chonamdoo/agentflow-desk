package com.agentflow.mobile.ui.screens

import android.app.TimePickerDialog
import android.text.format.DateFormat
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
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
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.Dp
import androidx.compose.material3.MaterialTheme
import com.agentflow.mobile.core.designsystem.components.BackHeader
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.nara.NaraForm
import com.agentflow.mobile.core.designsystem.components.nara.NaraHead
import com.agentflow.mobile.core.designsystem.components.nara.NaraHeadAction
import com.agentflow.mobile.core.designsystem.components.nara.NaraLoadState
import com.agentflow.mobile.core.designsystem.components.nara.NaraNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraPick
import com.agentflow.mobile.core.designsystem.components.nara.NaraPickItem
import com.agentflow.mobile.core.designsystem.components.nara.NaraRow
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheet
import com.agentflow.mobile.core.designsystem.components.nara.NaraTouchMetrics
import com.agentflow.mobile.core.designsystem.components.nara.naraFocusBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ProviderEntry
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.domain.repository.ImageEngine
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.prefs.DevicePrefsState
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.ui.components.LocalProviderDirectory
import com.agentflow.mobile.ui.components.ScreenList
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import java.time.LocalTime
import kotlinx.coroutines.CoroutineScope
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
    content: LazyListScope.() -> Unit,
) {
    if (onClose == null) {
        ScreenList(modifier.then(listModifier), spacing) {
            item { BackHeader(requireNotNull(onBack), label = standaloneLabel, trailing = action) }
            content()
        }
        return
    }
    Column(modifier.fillMaxSize().background(AgentFlowTokens.colors.bg)) {
        NaraHead(
            title = backLabel,
            onBack = onBack,
            actions = buildList {
                add(NaraHeadAction(contentDescription = "설정 닫기", icon = DsIcons.Close, onClick = onClose))
            },
            modifier = Modifier.padding(horizontal = AgentFlowSpacing.s2u),
        )
        if (action != null) {
            Column(Modifier.padding(horizontal = AgentFlowSpacing.s4u)) {
                action()
            }
        }
        ScreenList(modifier = Modifier.weight(1f).then(listModifier), spacing = spacing, content = content)
    }
}

@Composable
internal fun SettingsIndex(
    query: String,
    update: (String) -> Unit,
    onClose: () -> Unit,
    open: (SettingsPage) -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val focusManager = LocalFocusManager.current
    val groups = remember(query) {
        SettingsPage.entries.filter { page ->
            listOf(page.title, page.detail, page.area.label).any { it.contains(query.trim(), ignoreCase = true) }
        }.groupBy { it.area }
    }
    Column(modifier.fillMaxSize().background(tokens.bg)) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = NaraTouchMetrics.touchTarget + AgentFlowSpacing.s2u)
                .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s1_5u),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
        ) {
            IconButton(
                onClick = onClose,
                modifier = Modifier.size(AgentFlowComponentSize.controlMd),
            ) {
                Icon(
                    imageVector = DsIcons.Close,
                    contentDescription = "설정 닫기",
                    tint = tokens.fg,
                    modifier = Modifier.size(AgentFlowComponentSize.iconLg),
                )
            }
            val pillShape = RoundedCornerShape(AgentFlowRadius.pill)
            Row(
                modifier = Modifier
                    .weight(1f)
                    .heightIn(min = AgentFlowComponentSize.controlMd - AgentFlowSpacing.s1u)
                    .clip(pillShape)
                    .background(tokens.s2, pillShape)
                    .padding(horizontal = AgentFlowSpacing.s3u),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                Icon(
                    imageVector = DsIcons.Search,
                    contentDescription = null,
                    tint = tokens.fg3,
                    modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                )
                Box(modifier = Modifier.weight(1f), contentAlignment = Alignment.CenterStart) {
                    if (query.isEmpty()) {
                        Text(
                            text = "설정 검색",
                            style = MaterialTheme.typography.bodyMedium,
                            color = tokens.fg3,
                            maxLines = 1,
                        )
                    }
                    BasicTextField(
                        value = query,
                        onValueChange = update,
                        singleLine = true,
                        textStyle = MaterialTheme.typography.bodyMedium.copy(color = tokens.fg),
                        cursorBrush = SolidColor(tokens.fg),
                        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                        keyboardActions = KeyboardActions(onSearch = { focusManager.clearFocus() }),
                        modifier = Modifier
                            .fillMaxWidth()
                            .semantics { contentDescription = "설정 검색" },
                    )
                }
                if (query.isNotEmpty()) {
                    Box(
                        modifier = Modifier
                            .size(NaraTouchMetrics.touchTarget)
                            .clip(CircleShape)
                            .clickable(role = Role.Button, onClickLabel = "검색어 지우기") { update("") },
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(
                            imageVector = DsIcons.Close,
                            contentDescription = "검색어 지우기",
                            tint = tokens.fg3,
                            modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                        )
                    }
                }
            }
        }
        ScreenList(modifier = Modifier.weight(1f), spacing = Dp.Hairline) {
            if (groups.isEmpty()) item { NaraRow(title = "검색 결과가 없습니다", state = NaraLoadState.EMPTY) }
            groups.forEach { (area, pages) ->
                item(key = area.name) { SectionLabel(area.label, Modifier.padding(vertical = AgentFlowSpacing.s2u)) }
                pages.forEach { page ->
                    item(key = page.name) {
                        if (page == SettingsPage.MODELS) {
                            val shape = RoundedCornerShape(AgentFlowRadius.md)
                            val interactionSource = remember { MutableInteractionSource() }
                            val focused by interactionSource.collectIsFocusedAsState()
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .heightIn(min = NaraTouchMetrics.rowWithSubtitleMinHeight)
                                    .clip(shape)
                                    .naraFocusBorder(focused, shape)
                                    .clickable(
                                        interactionSource = interactionSource,
                                        indication = null,
                                        role = Role.Button,
                                        onClick = { open(page) },
                                    )
                                    .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s1_5u),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
                            ) {
                                Icon(
                                    imageVector = page.icon,
                                    contentDescription = null,
                                    tint = tokens.fg3,
                                    modifier = Modifier.size(AgentFlowComponentSize.iconLg),
                                )
                                Column(
                                    modifier = Modifier.weight(1f),
                                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
                                ) {
                                    Text(
                                        text = page.title,
                                        style = MaterialTheme.typography.bodyMedium.copy(fontWeight = FontWeight.Medium),
                                        color = tokens.fg2,
                                    )
                                    Text(
                                        text = page.detail,
                                        style = MaterialTheme.typography.labelMedium,
                                        color = tokens.fg3,
                                    )
                                }
                            }
                        } else {
                            NaraRow(
                                title = page.title,
                                subtitle = page.detail,
                                leading = {
                                    Icon(
                                        imageVector = page.icon,
                                        contentDescription = null,
                                        tint = tokens.fg3,
                                        modifier = Modifier.size(AgentFlowComponentSize.iconLg),
                                    )
                                },
                                onClick = { open(page) },
                            )
                        }
                    }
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
    NaraSheet(
        title = "조용한 시간",
        sheetId = "settings-quiet-range",
        onDismiss = dismiss,
        primaryLabel = "저장",
        primaryEnabled = start != end,
        onPrimary = {
            save(start, end)
            dismiss()
        },
    ) {
        NaraForm(modifier = Modifier.weight(1f, fill = false)) {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                NaraRow(title = "시작", subtitle = start.toString(), onClick = { choose(start) { start = it } })
                NaraRow(title = "종료", subtitle = end.toString(), onClick = { choose(end) { end = it } })
                Text(if (start == end) "시작과 종료는 달라야 합니다." else "이 시간에는 이 기기의 작업 알림을 보내지 않습니다.")
            }
        }
    }
}

@Composable
private fun PreferenceDialog(
    title: String,
    enabled: Boolean,
    close: () -> Unit,
    onSaveFailure: ((String) -> Unit)? = null,
    saveScope: CoroutineScope = rememberCoroutineScope(),
    save: suspend () -> Result<String>,
    content: @Composable (Boolean) -> Unit,
) {
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var active by remember { mutableStateOf(true) }
    DisposableEffect(Unit) {
        active = true
        onDispose { active = false }
    }
    val currentOnSaveFailure by rememberUpdatedState(onSaveFailure)
    val currentClose by rememberUpdatedState(close)
    NaraSheet(
        title = title,
        sheetId = "settings-pref:$title",
        onDismiss = { currentClose() },
        primaryLabel = if (busy) "저장 중" else "저장",
        primaryEnabled = enabled && !busy,
        onPrimary = {
            if (busy) return@NaraSheet
            busy = true
            error = null
            saveScope.launch {
                try {
                    save()
                        .onSuccess { if (active) currentClose() }
                        .onFailure { err ->
                            val msg = err.message ?: "저장하지 못했습니다."
                            if (active) {
                                error = msg
                            } else {
                                currentOnSaveFailure?.invoke(msg)
                            }
                        }
                } finally {
                    if (active) busy = false
                }
            }
        },
        modifier = Modifier.imePadding(),
    ) {
        NaraForm(modifier = Modifier.weight(1f, fill = false)) {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u)) {
                content(busy)
                error?.let { NaraNote(title = "저장하지 못했어요", reason = it, isError = true) }
            }
        }
    }
}

@Composable
internal fun BudgetDialog(
    close: () -> Unit,
    onSaveFailure: ((String) -> Unit)? = null,
    saveScope: CoroutineScope = rememberCoroutineScope(),
    save: suspend (Double) -> Result<String>,
) {
    var amount by rememberSaveable { mutableStateOf("") }
    val value = amount.trim().replace(',', '.').toDoubleOrNull()?.takeIf { it.isFinite() && it > 0.0 }
    PreferenceDialog("예산 알림", value != null, close, onSaveFailure, saveScope, { save(requireNotNull(value)) }) { busy ->
        Text("전체 프로젝트의 일일 알림 한도입니다. 80%부터 경고합니다. 기존 모바일 알림은 이 값으로 변경됩니다.")
        OutlinedTextField(amount, { amount = it }, Modifier.fillMaxWidth(), singleLine = true, enabled = !busy,
            label = { Text("한도 (USD)") }, keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Decimal),
            isError = amount.isNotEmpty() && value == null)
    }
}

@Composable
internal fun AccountDialog(
    close: () -> Unit,
    onSaveFailure: ((String) -> Unit)? = null,
    saveScope: CoroutineScope = rememberCoroutineScope(),
    save: suspend (WorkspaceEdit.Account) -> Result<String>,
) {
    val providers = LocalProviderDirectory.current.entries
    var provider by rememberSaveable { mutableStateOf<String?>(null) }
    var name by rememberSaveable { mutableStateOf("") }
    PreferenceDialog("계정 추가", provider != null && name.isNotBlank(), close, onSaveFailure, saveScope, { save(WorkspaceEdit.Account(ProviderId(requireNotNull(provider)), name)) }) { busy ->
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
    if (providers.isEmpty()) {
        Text("연결된 컴퓨터에서 프로바이더 목록을 받지 못했습니다. 연결을 확인하세요.")
    } else {
        val selectable = providers.filter { it.usesLogin }
        selectable.forEach { option ->
            val selected = provider == option.id.wire
            NaraRow(
                title = option.displayName,
                selected = selected,
                trailing = if (selected) "선택됨" else null,
                onClick = if (busy) null else ({ onProvider(option.id.wire) }),
            )
        }
        providers.filterNot { it.usesLogin }.forEach { option ->
            NaraRow(title = option.displayName, subtitle = "이 프로바이더는 로그인 계정을 쓰지 않습니다.")
        }
    }
    OutlinedTextField(name, onName, Modifier.fillMaxWidth(), label = { Text("계정 표시 이름") }, singleLine = true, enabled = !busy)
}

@Composable
internal fun ImageDialog(
    host: HostProfile,
    workspace: WorkspaceViewModel,
    writable: Boolean,
    onSaveFailure: ((String) -> Unit)? = null,
    saveScope: CoroutineScope = rememberCoroutineScope(),
    close: () -> Unit,
) {
    var engines by remember { mutableStateOf<List<ImageEngine>?>(null) }
    var failure by remember { mutableStateOf<String?>(null) }
    var selected by remember { mutableStateOf<String?>(null) }
    var retry by remember { mutableStateOf(0) }
    LaunchedEffect(host, retry) {
        failure = null
        workspace.imageEngines(host).onSuccess { engines = it }.onFailure { failure = it.message }
    }
    PreferenceDialog("이미지와 보조 모델", writable && selected != null, close, onSaveFailure, saveScope,
        { workspace.apply(host, WorkspaceEdit.Image(requireNotNull(selected))) }) { busy ->
        when {
            failure != null -> NaraRow(failure.orEmpty(), subtitle = "다시 시도", onClick = { retry++ })
            engines == null -> Text("이미지 모델 확인 중")
            else -> {
                val options = buildList {
                    add(NaraPickItem(id = "auto", title = "자동 선택"))
                    engines.orEmpty().filter { it.available }.forEach { engine ->
                        add(NaraPickItem(id = engine.id, title = engine.label, subtitle = if (engine.active) "사용 중" else null))
                    }
                }
                NaraPick(
                    items = options,
                    selectedId = selected,
                    onSelect = { if (writable && !busy) selected = it.id },
                    searchPlaceholder = "이미지 모델 찾기",
                )
                engines.orEmpty().filterNot { it.available }.forEach { engine ->
                    NaraRow(title = engine.label, subtitle = "사용할 수 없음")
                }
            }
        }
    }
}
