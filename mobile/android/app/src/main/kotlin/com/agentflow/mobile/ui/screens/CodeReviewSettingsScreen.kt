package com.agentflow.mobile.ui.screens

import androidx.activity.compose.LocalActivity
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.hilt.lifecycle.viewmodel.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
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
import com.agentflow.mobile.core.designsystem.components.nara.LocalNaraSheetController
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlert
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlertSpec
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheet
import com.agentflow.mobile.core.designsystem.components.nara.NaraTouchMetrics
import com.agentflow.mobile.core.designsystem.components.nara.naraFocusBorder
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ParityPermissionPolicy
import com.agentflow.mobile.core.model.ReviewCandidate
import com.agentflow.mobile.core.model.ReviewConfigStatus
import com.agentflow.mobile.core.model.ReviewDirection
import com.agentflow.mobile.core.model.ReviewFloorValue
import com.agentflow.mobile.core.model.ReviewPolicyDrafts
import com.agentflow.mobile.core.model.ReviewSubscriptionTier
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.viewmodel.AfParityViewModel
import com.agentflow.mobile.viewmodel.ReviewConfigUiState
import com.agentflow.mobile.viewmodel.ReviewConfigViewModel
import java.util.UUID

private data class ReviewPicker(
    val title: String,
    val options: List<Pair<String, String>>,
    val selected: String?,
    val pick: (String) -> Unit,
)

@Composable
internal fun CodeReviewSettingsRoute(
    host: HostProfile?,
    writable: Boolean,
    onBack: () -> Unit,
    onOpenPairing: () -> Unit,
    modifier: Modifier = Modifier,
    viewModel: ReviewConfigViewModel = hiltViewModel(),
    afParityViewModel: AfParityViewModel? = null,
    changingConfigurations: () -> Boolean = LocalActivity.current.let { activity -> { activity?.isChangingConfigurations == true } },
    onCloseSettings: (() -> Unit)? = null,
) {
    val entry = rememberSaveable { UUID.randomUUID().toString() }
    LaunchedEffect(host, writable, entry) {
        viewModel.bind(host, writable, entry)
        afParityViewModel?.bind(host)
    }
    val isChangingConfigurations by rememberUpdatedState(changingConfigurations)
    DisposableEffect(viewModel, entry) {
        onDispose { if (!isChangingConfigurations()) viewModel.leave(entry) }
    }
    val state by viewModel.state.collectAsStateWithLifecycle()
    val afParityState = afParityViewModel?.state?.collectAsStateWithLifecycle()?.value
    CodeReviewSettingsScreen(
        state = state,
        viewModel = viewModel,
        connected = host != null,
        onBack = onBack,
        onOpenPairing = onOpenPairing,
        modifier = modifier,
        onCloseSettings = onCloseSettings,
        settingFloor = afParityState?.settingFloor ?: false,
        floorError = afParityState?.floorError,
        floorSavedMessage = afParityState?.floorSavedMessage,
        onSetFloor = afParityViewModel?.let { vm ->
            { projectId: String, floor: ReviewFloorValue ->
                vm.setReviewFloor(projectId, floor, confirm = true) {
                    viewModel.reload()
                }
            }
        },
    )
}

@Composable
internal fun CodeReviewSettingsScreen(
    state: ReviewConfigUiState,
    viewModel: ReviewConfigViewModel,
    connected: Boolean,
    onBack: () -> Unit,
    onOpenPairing: () -> Unit,
    modifier: Modifier = Modifier,
    onCloseSettings: (() -> Unit)? = null,
    settingFloor: Boolean = false,
    floorError: String? = null,
    floorSavedMessage: String? = null,
    onSetFloor: ((String, ReviewFloorValue) -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    var picker by remember { mutableStateOf<ReviewPicker?>(null) }
    val status = state.context?.status
    val draft = state.draft
    SettingsLayerList(onCloseSettings, modifier, onBack, listModifier = Modifier.testTag("code-review-settings")) {
        item { ScreenTitle("코드 리뷰", subtitle = "병렬 리뷰, 계정별 리뷰어와 최대 라운드") }
        if (!connected) {
            item { SettingsRow("기기 연결", subtitle = "연결한 뒤 프로젝트의 리뷰 설정을 확인하세요.", onClick = onOpenPairing) }
            return@SettingsLayerList
        }
        state.loadError?.let { message ->
            item {
                NoticeBox("리뷰 설정을 불러오지 못했습니다", message, Modifier.testTag("code-review-load-error"), tone = NoticeTone.DANGER)
            }
            item { SecondaryActionButton("다시 불러오기", viewModel::reload, Modifier.fillMaxWidth()) }
        }
        if (state.capabilityAvailable == false) {
            item {
                NoticeBox(
                    title = "이 서버에서는 병렬 리뷰 설정이 아직 열리지 않았습니다",
                    body = "서버 기능 표지 af.parallel_review: 사용 불가 (${state.capabilityReason ?: "unknown"}). 저장·재시작·실행 경로가 검증되기 전에는 조회와 저장을 하지 않습니다.",
                    modifier = Modifier.testTag("code-review-capability-locked"),
                    icon = DsIcons.Lock,
                    tone = NoticeTone.WARN,
                )
            }
            return@SettingsLayerList
        }
        if (state.capabilityAvailable == null && !state.loading) {
            item {
                NoticeBox(
                    title = "병렬 리뷰 설정 가능 여부를 확인하지 못했습니다",
                    body = "서버 기능 표지 af.parallel_review를 확인할 때까지 조회와 저장을 하지 않습니다.",
                    modifier = Modifier.testTag("code-review-capability-unknown"),
                    icon = DsIcons.Lock,
                    tone = NoticeTone.WARN,
                )
            }
            return@SettingsLayerList
        }
        if (state.loading && status == null) item { Text("리뷰 설정을 불러오는 중입니다.", color = tokens.fg3) }
        if (state.capabilityAvailable == true && state.projects.isEmpty() && !state.loading) {
            item { NoticeBox("등록된 프로젝트가 없습니다", "프로젝트를 등록하면 프로젝트별 리뷰 정책을 설정할 수 있습니다.", emphasized = false) }
        }
        if (state.projects.isNotEmpty()) {
            item {
                val selected = state.projects.firstOrNull { it.id == state.selectedProjectId }
                SettingsRow(
                    "프로젝트",
                    modifier = Modifier.testTag("code-review-project"),
                    subtitle = selected?.name ?: "선택 필요",
                    onClick = if (state.saving) null else ({
                        picker = ReviewPicker("프로젝트", state.projects.map { it.id to it.name }, state.selectedProjectId, viewModel::selectProject)
                    }),
                )
            }
        }
        if (status == null || draft == null) return@SettingsLayerList
        item { SummaryCard(status) }
        if (onSetFloor != null) {
            item {
                val floorSupported = ParityPermissionPolicy.hasSupportedReviewFloorKit(status.kitCapabilities)
                val sheetController = LocalNaraSheetController.current
                var pendingFloor by remember { mutableStateOf<ReviewFloorValue?>(null) }
                DsCard(Modifier.testTag("code-review-floor-card")) {
                    Text("검토 하한", style = MaterialTheme.typography.titleSmall, color = tokens.fg)
                    KeyValueRow("현재 하한", status.floor ?: "미확인")
                    if (!floorSupported) {
                        NoticeBox(
                            "kit 지원 필요",
                            "afdesk/6 또는 afdesk/9 kit 기능이 확인되지 않아 검토 하한 변경이 잠겨 있습니다.",
                            tone = NoticeTone.WARN,
                            emphasized = false,
                        )
                    } else if (state.writable) {
                        FlowRow(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                            ReviewFloorValue.entries.forEach { option ->
                                SecondaryActionButton(
                                    label = option.labelKo,
                                    onClick = {
                                        val spec = NaraAlertSpec(
                                            title = "검토 하한을 변경할까요?",
                                            body = "${status.projectId} 프로젝트의 검토 하한을 ${option.labelKo}(${option.wire})로 바꿉니다.",
                                            confirmLabel = "확인",
                                            cancelLabel = "취소",
                                            onConfirm = { onSetFloor(status.projectId, option) },
                                        )
                                        if (sheetController != null) {
                                            sheetController.openAlert(spec)
                                        } else {
                                            pendingFloor = option
                                        }
                                    },
                                    enabled = !settingFloor && status.floor != option.wire,
                                    modifier = Modifier.testTag("code-review-floor-${option.wire}"),
                                )
                            }
                        }
                    }
                    floorSavedMessage?.let { msg -> NoticeBox("변경 완료", msg, emphasized = false) }
                    floorError?.let { err -> NoticeBox("변경 실패", err, tone = NoticeTone.DANGER) }
                }
                pendingFloor?.let { chosen ->
                    val spec = NaraAlertSpec(
                        title = "검토 하한을 변경할까요?",
                        body = "${status.projectId} 프로젝트의 검토 하한을 ${chosen.labelKo}(${chosen.wire})로 바꿉니다.",
                        confirmLabel = "확인",
                        cancelLabel = "취소",
                        onConfirm = {
                            pendingFloor = null
                            onSetFloor(status.projectId, chosen)
                        },
                        onDismiss = { pendingFloor = null },
                    )
                    NaraAlert(
                        spec = spec,
                        onConfirm = spec.onConfirm,
                        onDismiss = spec.onDismiss,
                    )
                }
            }
        }
        val lockReasons = ReviewPolicyDrafts.lockReasons(status)
        if (lockReasons.isNotEmpty()) {
            item {
                NoticeBox("잠금·제약 사유", lockReasons.joinToString("\n") { "· $it" }, Modifier.testTag("code-review-lock-reasons"), icon = DsIcons.Lock, emphasized = false)
            }
        }
        if (!state.writable) {
            item { NoticeBox("읽기 전용", "이 기기의 권한으로는 리뷰 정책을 바꿀 수 없습니다. 현재 저장된 값만 표시합니다.", Modifier.testTag("code-review-read-only"), icon = DsIcons.Lock, emphasized = false) }
        }
        if (state.serverMayHaveChanged) {
            item {
                Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                    NoticeBox(
                        "서버 정책이 바뀌었을 수 있습니다",
                        "화면을 떠난 사이 다른 기기나 세션에서 정책이 바뀌었을 수 있습니다. 입력 중인 초안은 덮어쓰지 않았습니다. 저장하면 판이 다를 때 서버가 거절합니다.",
                        Modifier.testTag("code-review-server-may-have-changed"),
                        tone = NoticeTone.WARN,
                    )
                    if (!state.saving && state.saveError?.isConflict != true && !state.requiresReload) {
                        SecondaryActionButton("최신 정책 불러오기 (입력 중인 초안은 버립니다)", viewModel::reload, Modifier.fillMaxWidth().testTag("code-review-reload-after-return"))
                    }
                }
            }
        }
        state.saveError?.let { error ->
            item {
                Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                    NoticeBox(error.title, error.detail, Modifier.testTag("code-review-save-error"), tone = if (error.isConflict) NoticeTone.WARN else NoticeTone.DANGER)
                    if (error.isConflict || state.requiresReload) {
                        SecondaryActionButton("최신 정책 불러오기 (입력 중인 초안은 버립니다)", viewModel::reload, Modifier.fillMaxWidth().testTag("code-review-reload-latest"))
                    }
                }
            }
        }
        state.savedRevision?.let { revision ->
            item {
                NoticeBox("저장했습니다", "서버가 확인한 정책 판: ${revision.ifBlank { "미표시" }}", Modifier.testTag("code-review-saved"), emphasized = false)
            }
        }
        item { SectionLabel("실행 방식과 라운드") }
        item {
            DsCard {
                SettingsRow(
                    "병렬 리뷰",
                    subtitle = if (draft.parallel) "켜짐 · 같은 커밋을 슬롯별로 독립 검토" else "꺼짐 · 순차 검토",
                    trailing = {
                        DsSwitch(
                            draft.parallel,
                            viewModel::setParallel,
                            Modifier.testTag("code-review-parallel").semantics {
                                contentDescription = if (state.parallelSelectable || draft.parallel) "병렬 리뷰" else "병렬 리뷰 (사용 가능한 구독이 없어 선택할 수 없음)"
                            },
                            enabled = state.editable && (state.parallelSelectable || draft.parallel),
                        )
                    },
                )
                Text(ReviewPolicyDrafts.concurrencyNote(draft), style = MaterialTheme.typography.bodySmall, color = tokens.fg3, modifier = Modifier.testTag("code-review-concurrency-note"))
                SettingsRow(
                    "최대 라운드",
                    modifier = Modifier.testTag("code-review-max-rounds"),
                    subtitle = "${draft.maxRounds.takeIf { it > 0 }?.let { "${it}회" } ?: "미확인"} · 리뷰어 수와 별도 (${status.minRoundsCap ?: "?"}~${status.maxRoundsCap ?: "?"})",
                    onClick = if (state.editable && ReviewPolicyDrafts.roundOptions(status).isNotEmpty()) ({
                        picker = ReviewPicker(
                            "최대 라운드",
                            ReviewPolicyDrafts.roundOptions(status).map { it.toString() to "${it}회" },
                            draft.maxRounds.toString(),
                        ) { viewModel.setMaxRounds(it.toInt()) }
                    }) else null,
                )
            }
        }
        item { SectionLabel("리뷰어 슬롯 (${draft.slots.size})") }
        if (draft.slots.isEmpty()) {
            item {
                NoticeBox("저장된 리뷰 정책이 없습니다", "서버가 확인한 슬롯이 없습니다. 리뷰어를 직접 추가한 뒤 저장하세요.", Modifier.testTag("code-review-no-policy"), emphasized = false)
            }
        }
        draft.slots.forEachIndexed { slotIndex, slot ->
            item(key = "slot-${slot.id}-$slotIndex") {
                DsCard(Modifier.testTag("code-review-slot-$slotIndex")) {
                    Text(slot.id, style = MaterialTheme.typography.titleSmall, color = tokens.fg)
                    CandidateRows(
                        "주 후보", slot.primary, status, state.editable, "code-review-slot-$slotIndex-primary",
                        { title, options, selected, apply -> picker = ReviewPicker(title, options, selected, apply) },
                    ) { provider, account, model, effort -> viewModel.editCandidate(slotIndex, null, provider, account, model, effort) }
                    slot.backups.forEachIndexed { backupIndex, backup ->
                        CandidateRows(
                            "대체 #${backupIndex + 1}", backup, status, state.editable, "code-review-slot-$slotIndex-backup-$backupIndex",
                            { title, options, selected, apply -> picker = ReviewPicker(title, options, selected, apply) },
                        ) { provider, account, model, effort -> viewModel.editCandidate(slotIndex, backupIndex, provider, account, model, effort) }
                        FlowRow(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                            val target = "${slot.id} 대체 #${backupIndex + 1}"
                            TextButton(
                                { viewModel.moveBackup(slotIndex, backupIndex, ReviewDirection.UP) },
                                Modifier.testTag("code-review-slot-$slotIndex-backup-$backupIndex-up").semantics { contentDescription = "$target 위로" },
                                enabled = state.editable && backupIndex > 0,
                            ) { Text("위로") }
                            TextButton(
                                { viewModel.moveBackup(slotIndex, backupIndex, ReviewDirection.DOWN) },
                                Modifier.testTag("code-review-slot-$slotIndex-backup-$backupIndex-down").semantics { contentDescription = "$target 아래로" },
                                enabled = state.editable && backupIndex < slot.backups.lastIndex,
                            ) { Text("아래로") }
                            TextButton(
                                { viewModel.removeBackup(slotIndex, backupIndex) },
                                Modifier.testTag("code-review-slot-$slotIndex-backup-$backupIndex-remove").semantics { contentDescription = "$target 제거" },
                                enabled = state.editable,
                            ) { Text("대체 제거") }
                        }
                    }
                    if (slot.backups.isEmpty()) Text("대체 후보 없음 · 한도 소진 시 보류합니다.", style = MaterialTheme.typography.bodySmall, color = tokens.fg3)
                    Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                        TextButton(
                            { viewModel.addBackup(slotIndex) },
                            Modifier.testTag("code-review-slot-$slotIndex-add-backup").semantics { contentDescription = "${slot.id} 대체 후보 추가" },
                            enabled = state.editable,
                        ) { Text("대체 후보 추가") }
                        TextButton(
                            { viewModel.removeSlot(slotIndex) },
                            Modifier.testTag("code-review-slot-$slotIndex-remove").semantics { contentDescription = "${slot.id} 슬롯 제거" },
                            enabled = state.editable && draft.slots.size > 1,
                        ) { Text("슬롯 제거") }
                    }
                }
            }
        }
        item { SecondaryActionButton("리뷰어 추가", viewModel::addSlot, Modifier.fillMaxWidth().testTag("code-review-add-slot"), enabled = state.editable) }
        item { SectionLabel("리뷰어 상태") }
        status.units.forEach { unit ->
            item(key = "unit-${unit.provider}") {
                val badges = ReviewPolicyDrafts.lifecycleBadges(unit, state.context?.accounts.orEmpty(), state.context?.windows.orEmpty(), state.attempts, status.providers)
                DsCard(Modifier.testTag("code-review-unit-${status.providers.keyOf(unit.provider)}")) {
                    Text(status.providers.nameOf(unit.provider), style = MaterialTheme.typography.titleSmall, color = tokens.fg)
                    badges.forEach { badge ->
                        Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u)) {
                            StatusPill(badge.label, badge.tone)
                            Text(badge.detail, style = MaterialTheme.typography.bodySmall, color = tokens.fg3)
                        }
                    }
                }
            }
        }
        if (state.accountBlockers.isNotEmpty()) {
            item {
                NoticeBox("계정을 고를 수 없는 후보가 있습니다", state.accountBlockers.joinToString(", "), Modifier.testTag("code-review-account-blockers"), tone = NoticeTone.WARN)
            }
        }
        if (state.writable) {
            item {
                PrimaryActionButton(
                    if (state.saving) "저장 중" else "저장",
                    viewModel::save,
                    Modifier.fillMaxWidth().testTag("code-review-save"),
                    enabled = state.canSave,
                )
            }
        }
    }
    picker?.let { current ->
        NaraSheet(
            title = current.title,
            sheetId = "code-review-picker:${current.title}",
            onDismiss = { picker = null },
        ) {
            val rowShape = RoundedCornerShape(AgentFlowRadius.md)
            Column(Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u)) {
                current.options.forEach { (value, label) ->
                    val selected = value == current.selected
                    val interactionSource = remember(value) { MutableInteractionSource() }
                    val focused by interactionSource.collectIsFocusedAsState()
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = NaraTouchMetrics.touchTarget)
                            .clip(rowShape)
                            .background(if (selected) tokens.sel else tokens.bg.copy(alpha = 0f), rowShape)
                            .naraFocusBorder(focused, rowShape)
                            .clickable(
                                interactionSource = interactionSource,
                                indication = null,
                                role = Role.Button,
                            ) {
                                current.pick(value)
                                picker = null
                            }
                            .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s1_5u)
                            .testTag("code-review-option-$value"),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
                    ) {
                        Text(
                            text = label,
                            style = MaterialTheme.typography.bodyMedium.copy(
                                fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium,
                            ),
                            color = if (selected) tokens.fg else tokens.fg2,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f),
                        )
                        if (selected) {
                            Text(
                                text = "선택됨",
                                style = MaterialTheme.typography.labelMedium,
                                color = tokens.fg3,
                                maxLines = 1,
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun SummaryCard(status: ReviewConfigStatus) {
    val tokens = AgentFlowTokens.colors
    val subscription = ReviewPolicyDrafts.subscriptionSummary(ReviewPolicyDrafts.usableSubscriptionCount(status))
    DsCard(Modifier.testTag("code-review-summary")) {
        StatusPill(
            subscription.label,
            when (subscription.tier) {
                ReviewSubscriptionTier.ZERO -> StatusTone.FAILED
                ReviewSubscriptionTier.SINGLE -> StatusTone.NEEDS
                ReviewSubscriptionTier.MULTI -> StatusTone.DONE
            },
            Modifier.testTag("code-review-subscription-${subscription.tier.name.lowercase()}"),
        )
        Text(subscription.summary, style = MaterialTheme.typography.bodySmall, color = tokens.fg3)
        KeyValueRow("실제 동시성", "${status.effectiveMaxParallel ?: "미확인"} (실행기 상한 ${status.runnerMaxParallelCap ?: "미확인"})", Modifier.testTag("code-review-effective-parallel"))
        KeyValueRow("정족수", ReviewPolicyDrafts.quorumLabel(status), Modifier.testTag("code-review-quorum"))
        KeyValueRow("저장된 판", status.revision ?: "없음")
    }
}

private fun interface CandidateEdit {
    fun apply(provider: String?, accountId: String?, model: String?, effort: String?)
}

@Composable
private fun CandidateRows(
    label: String,
    candidate: ReviewCandidate,
    status: ReviewConfigStatus,
    editable: Boolean,
    tag: String,
    open: (String, List<Pair<String, String>>, String?, (String) -> Unit) -> Unit,
    edit: CandidateEdit,
) {
    val tokens = AgentFlowTokens.colors
    val providers = status.providers
    val accounts = ReviewPolicyDrafts.accountOptions(ReviewPolicyDrafts.unitFor(status, candidate.provider))
    val models = ReviewPolicyDrafts.modelsFor(status, candidate.provider)
    val efforts = ReviewPolicyDrafts.effortsFor(status, candidate.provider, candidate.model)
    Column(Modifier.testTag(tag)) {
        Text(label, style = MaterialTheme.typography.labelLarge, color = tokens.fg2)
        SettingsRow(
            "계정",
            modifier = Modifier.testTag("$tag-account"),
            subtitle = accounts.firstOrNull { it.id == candidate.accountId }?.label
                ?: candidate.accountId.takeIf { it.isNotBlank() }?.let { "$it · 허용 목록에 없음" }
                ?: if (accounts.isEmpty()) "허용된 계정 없음" else "선택 필요",
            onClick = if (editable && accounts.isNotEmpty()) ({ open("계정", accounts.map { it.id to it.label }, candidate.accountId) { edit.apply(null, it, null, null) } }) else null,
        )
        SettingsRow(
            "에이전트",
            modifier = Modifier.testTag("$tag-provider"),
            subtitle = providers.nameOf(candidate.provider),
            onClick = if (editable) ({
                open("에이전트", status.units.map { it.provider to providers.nameOf(it.provider) + if (it.usable) "" else " · 사용 불가" }, candidate.provider) { edit.apply(it, null, null, null) }
            }) else null,
        )
        SettingsRow(
            "모델",
            modifier = Modifier.testTag("$tag-model"),
            subtitle = models.firstOrNull { it.id == candidate.model }?.let { it.label ?: it.id } ?: candidate.model ?: "실행기 기본값",
            onClick = if (editable && models.isNotEmpty()) ({ open("모델", models.map { it.id to (it.label ?: it.id) }, candidate.model) { edit.apply(null, null, it, null) } }) else null,
        )
        SettingsRow(
            "추론 강도",
            modifier = Modifier.testTag("$tag-effort"),
            subtitle = candidate.effort ?: if (efforts.isEmpty()) "지원하지 않음" else "실행기 기본값",
            onClick = if (editable && efforts.isNotEmpty()) ({ open("추론 강도", efforts.map { it to it }, candidate.effort) { edit.apply(null, null, null, it) } }) else null,
        )
    }
}
