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
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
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
import com.agentflow.mobile.core.designsystem.components.nara.NaraUnsupportedCapabilityReason
import com.agentflow.mobile.core.designsystem.components.nara.NaraUnsupportedCapabilityStyle
import com.agentflow.mobile.core.designsystem.components.nara.naraFocusBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTypeScale
import com.agentflow.mobile.core.model.AccountBadgeInput
import com.agentflow.mobile.core.model.AccountNameRules
import com.agentflow.mobile.core.model.AccountNameValidation
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ProviderAccountItem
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

internal enum class SettingsArea(val label: String) { PERSONAL("나"), WORKSPACE("일하기"), CONNECT("연결"), SYSTEM("이 서버") }

internal enum class SettingsPage(
    val area: SettingsArea,
    val title: String,
    val detail: String,
    val keywords: List<String> = emptyList(),
) {
    GENERAL(SettingsArea.PERSONAL, "화면과 언어", "화면 테마, 표시 언어와 후속 제안", listOf("일반", "테마", "언어")),
    ALERTS(SettingsArea.PERSONAL, "알림 · 말하기", "승인 알림, 음성 읽기와 조용한 시간", listOf("알림 · 음성", "음성")),
    PRIVACY(SettingsArea.PERSONAL, "개인정보 · 기기 권한", "권한 상태, 진단 미리보기, 검색 범위와 사용 통계", listOf("개인정보", "진단", "권한", "검색 범위", "사용 통계")),
    KEYS(SettingsArea.PERSONAL, "단축키", "외부 키보드로 화면 이동"),
    MODELS(SettingsArea.WORKSPACE, "프로바이더와 계정", "프로바이더, 연결 계정과 CLI 업데이트, 이미지와 보조 모델", listOf("모델 · 계정", "모델", "계정", "프로바이더", "업데이트")),
    ACCESS(SettingsArea.WORKSPACE, "권한과 안전", "권한 범위, 확인 기준과 프로젝트 환경", listOf("권한 · 프로젝트", "권한")),
    BOTS(SettingsArea.WORKSPACE, "봇 관리", "봇 프로필, 색상, 스킬과 자동화"),
    FLOW(SettingsArea.WORKSPACE, "작업", "작업과 PR, 예약 작업, 운영 점검", listOf("작업 흐름 · 에이전트", "작업 흐름", "에이전트")),
    REVIEW(SettingsArea.WORKSPACE, "코드 리뷰", "병렬 리뷰, 계정별 리뷰어와 최대 라운드"),
    APPROVED_MEMORY(SettingsArea.WORKSPACE, "승인한 기억", "새 대화에서 재사용할 승인 기억 확인과 철회"),
    COST(SettingsArea.WORKSPACE, "사용량 · 예산", "비용, 구독 한도와 예산 알림"),
    CHANNELS(SettingsArea.CONNECT, "연결", "도구 · 채널 · 외부 봇 상태", listOf("연결 · 채널", "서비스 연결", "채널", "도구", "MCP", "외부 봇")),
    DEVICES(SettingsArea.CONNECT, "기기", "기기 연결, 지문 인증과 문제 해결 정보", listOf("기기 · 업데이트", "업데이트")),
    INCIDENTS(SettingsArea.SYSTEM, "안전 · 장애 이력", "장애 기록과 대응"),
    ABOUT(SettingsArea.SYSTEM, "앱 정보", "앱과 서버 버전"),
}

private val SettingsPage.icon
    get() = when (this) {
        SettingsPage.GENERAL -> DsIcons.Settings
        SettingsPage.ALERTS -> DsIcons.Bell
        SettingsPage.PRIVACY -> DsIcons.Shield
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
    summaries: Map<SettingsPage, String> = emptyMap(),
) {
    val tokens = AgentFlowTokens.colors
    val focusManager = LocalFocusManager.current
    var searchFocused by remember { mutableStateOf(false) }
    val groups = remember(query) {
        val needle = query.trim()
        SettingsPage.entries.filter { page ->
            (listOf(page.title, page.detail, page.area.label) + page.keywords)
                .any { it.contains(needle, ignoreCase = true) }
        }.groupBy { it.area }
    }
    Column(modifier.fillMaxSize().background(tokens.bg)) {
        NaraHead(
            title = "설정",
            onBack = onClose,
        )
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s1u),
        ) {
            val pillShape = RoundedCornerShape(AgentFlowRadius.pill)
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 44.dp)
                    .clip(pillShape)
                    .background(if (searchFocused) tokens.s2 else tokens.s1, pillShape)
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
                            .onFocusChanged { searchFocused = it.isFocused }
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
                item(key = area.name) {
                    Text(
                        text = area.label,
                        style = MaterialTheme.typography.bodyMedium.copy(
                            fontSize = AgentFlowTypeScale.uiSize,
                            fontWeight = FontWeight.Normal,
                        ),
                        color = tokens.fg3,
                        modifier = Modifier.padding(
                            start = AgentFlowSpacing.s2u,
                            top = AgentFlowSpacing.s4u,
                            bottom = AgentFlowSpacing.s1u,
                        ),
                    )
                }
                pages.forEach { page ->
                    item(key = page.name) {
                        val updateDotLabel = if (page == SettingsPage.DEVICES) {
                            com.agentflow.mobile.ui.components.LocalMobileMenu.current?.updateNoticeLabel
                        } else {
                            null
                        }
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            NaraRow(
                                title = page.title,
                                subtitle = summaries[page]?.takeIf { it.isNotBlank() } ?: page.detail,
                                modifier = Modifier.weight(1f),
                                leading = {
                                    Icon(
                                        imageVector = page.icon,
                                        contentDescription = null,
                                        tint = tokens.fg3,
                                        modifier = Modifier.size(20.dp),
                                    )
                                },
                                onClick = { open(page) },
                            )
                            if (updateDotLabel != null) {
                                com.agentflow.mobile.core.designsystem.components.nara.NaraUpdateNoticeDot(
                                    label = updateDotLabel,
                                    testTag = "settings-devices-update-dot",
                                    modifier = Modifier.padding(end = AgentFlowSpacing.s3u),
                                )
                            }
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
    existingAccounts: List<ProviderAccountItem> = emptyList(),
    save: suspend (WorkspaceEdit.Account) -> Result<String>,
) {
    val directory = LocalProviderDirectory.current
    val focusManager = LocalFocusManager.current
    val providers = directory.entries
    var provider by rememberSaveable { mutableStateOf<String?>(null) }
    var nameValue by rememberSaveable(stateSaver = TextFieldValue.Saver) { mutableStateOf(TextFieldValue("")) }
    val providerAccounts = remember(existingAccounts, provider, directory) {
        val selectedKey = directory.keyOf(provider)
        if (selectedKey.isEmpty()) emptyList()
        else existingAccounts.filter { directory.keyOf(it.provider.wire) == selectedKey }
    }
    val existingNames = remember(providerAccounts) {
        providerAccounts.mapNotNull(AccountNameRules::aliasForValidation)
    }
    val existingBadgeAccounts = remember(providerAccounts) {
        providerAccounts.map { AccountBadgeInput(it.id, AccountNameRules.badgeAlias(it)) }
    }
    val validation = remember(nameValue.text, existingNames) {
        AccountNameRules.validate(nameValue.text, existingNames)
    }
    val canSave = provider != null && validation is AccountNameValidation.Valid
    PreferenceDialog(
        title = "계정 추가",
        enabled = canSave,
        close = close,
        onSaveFailure = onSaveFailure,
        saveScope = saveScope,
        save = {
            if (nameValue.composition != null) {
                nameValue = nameValue.copy(composition = null)
            }
            focusManager.clearFocus()
            when (val checked = AccountNameRules.validate(nameValue.text, existingNames)) {
                is AccountNameValidation.Invalid -> Result.failure(IllegalArgumentException(checked.message))
                is AccountNameValidation.Valid -> save(WorkspaceEdit.Account(ProviderId(requireNotNull(provider)), checked.name))
            }
        },
    ) { busy ->
        AccountFields(
            providers = providers,
            provider = provider,
            name = nameValue.text,
            busy = busy,
            onProvider = { provider = it },
            onName = { nameValue = TextFieldValue(it) },
            nameValue = nameValue,
            onNameValueChange = { nameValue = it },
            existingNames = existingNames,
            existingBadgeAccounts = existingBadgeAccounts,
        )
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
    nameValue: TextFieldValue? = null,
    onNameValueChange: ((TextFieldValue) -> Unit)? = null,
    existingNames: List<String> = emptyList(),
    existingBadgeAccounts: List<AccountBadgeInput> = emptyList(),
) {
    val tokens = AgentFlowTokens.colors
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
            NaraUnsupportedCapabilityReason(
                label = option.displayName,
                reason = "로그인 계정을 쓰지 않아 계정을 추가할 수 없어요.",
                style = NaraUnsupportedCapabilityStyle.ROW,
                testTag = "account-dialog-unsupported-${option.id.wire}",
            )
        }
    }
    val rawText = nameValue?.text ?: name
    val (hintText, showError) = remember(rawText, existingNames, existingBadgeAccounts) {
        AccountNameRules.hintForInput(rawText, existingNames, existingBadgeAccounts)
    }
    val supporting: @Composable () -> Unit = {
        Text(
            text = hintText,
            color = if (showError) tokens.amb else tokens.fg3,
            modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite },
        )
    }
    if (nameValue != null && onNameValueChange != null) {
        OutlinedTextField(
            value = nameValue,
            onValueChange = onNameValueChange,
            modifier = Modifier.fillMaxWidth(),
            label = { Text(AccountNameRules.FIELD_LABEL) },
            placeholder = { Text(AccountNameRules.FIELD_PLACEHOLDER) },
            supportingText = supporting,
            isError = showError,
            singleLine = true,
            enabled = !busy,
        )
    } else {
        OutlinedTextField(
            value = name,
            onValueChange = onName,
            modifier = Modifier.fillMaxWidth(),
            label = { Text(AccountNameRules.FIELD_LABEL) },
            placeholder = { Text(AccountNameRules.FIELD_PLACEHOLDER) },
            supportingText = supporting,
            isError = showError,
            singleLine = true,
            enabled = !busy,
        )
    }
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
                ImageEnginePickerFields(
                    engines = engines.orEmpty(),
                    selected = selected,
                    writable = writable,
                    busy = busy,
                    onSelect = { selected = it },
                )
            }
        }
    }
}

@Composable
internal fun ImageEnginePickerFields(
    engines: List<ImageEngine>,
    selected: String?,
    writable: Boolean,
    busy: Boolean,
    onSelect: (String) -> Unit,
) {
    val options = buildList {
        add(NaraPickItem(id = "auto", title = "자동 선택"))
        engines.filter { it.available }.forEach { engine ->
            add(NaraPickItem(id = engine.id, title = engine.label, subtitle = if (engine.active) "사용 중" else null))
        }
    }
    NaraPick(
        items = options,
        selectedId = selected,
        onSelect = { if (writable && !busy) onSelect(it.id) },
        searchPlaceholder = "이미지 모델 찾기",
    )
    engines.filterNot { it.available }.forEach { engine ->
        NaraUnsupportedCapabilityReason(
            label = engine.label,
            reason = "이 컴퓨터에서 사용할 수 없는 이미지 모델이에요.",
            style = NaraUnsupportedCapabilityStyle.ROW,
            testTag = "image-dialog-unsupported-${engine.id}",
        )
    }
}
