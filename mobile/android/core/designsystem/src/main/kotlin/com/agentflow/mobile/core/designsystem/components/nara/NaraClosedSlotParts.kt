package com.agentflow.mobile.core.designsystem.components.nara

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import com.agentflow.mobile.core.designsystem.components.DsSwitch
import com.agentflow.mobile.core.designsystem.components.KeyValueRow
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.HiddenCharScanner
import com.agentflow.mobile.core.model.SecurityWarningText
import com.agentflow.mobile.core.model.StatusTone

@Composable
fun NaraStraightDivider(
    modifier: Modifier = Modifier,
    testTag: String = "nara-straight-divider",
) {
    HorizontalDivider(
        modifier = modifier
            .fillMaxWidth()
            .testTag(testTag),
        thickness = AgentFlowBorder.hairline,
        color = AgentFlowTokens.colors.line,
    )
}

enum class NaraUsageFooterKind {
    NORMAL,
    NEAR,
    EXHAUSTED,
    MIXED,
}

@Immutable
data class NaraUsageFooterState(
    val kind: NaraUsageFooterKind,
    val label: String?,
) {
    val isVisible: Boolean
        get() = !label.isNullOrBlank()
}

fun resolveNaraUsageFooterState(
    remainingPercents: List<Int?>,
    warnThresholdPercent: Int = 20,
    alertsEnabled: Boolean = true,
): NaraUsageFooterState {
    if (!alertsEnabled || warnThresholdPercent <= 0) {
        return NaraUsageFooterState(NaraUsageFooterKind.NORMAL, null)
    }
    var exhausted = 0
    var near = 0
    remainingPercents.forEach { remaining ->
        if (remaining == null || remaining < 0 || remaining > 100) return@forEach
        when {
            remaining == 0 -> exhausted += 1
            remaining <= warnThresholdPercent -> near += 1
        }
    }
    val parts = buildList {
        if (exhausted > 0) add("${exhausted}개 소진")
        if (near > 0) add("${near}개 임박")
    }
    val kind = when {
        exhausted > 0 && near > 0 -> NaraUsageFooterKind.MIXED
        exhausted > 0 -> NaraUsageFooterKind.EXHAUSTED
        near > 0 -> NaraUsageFooterKind.NEAR
        else -> NaraUsageFooterKind.NORMAL
    }
    return NaraUsageFooterState(
        kind = kind,
        label = parts.takeIf { it.isNotEmpty() }?.joinToString(" · "),
    )
}

@Composable
fun NaraUsageFooterIndicator(
    state: NaraUsageFooterState,
    modifier: Modifier = Modifier,
    testTag: String = "nav-pane-usage-indicator",
) {
    val text = state.label ?: return
    val tokens = AgentFlowTokens.colors
    Text(
        text = text,
        style = MaterialTheme.typography.labelMedium.copy(fontWeight = FontWeight.SemiBold),
        color = tokens.amb,
        maxLines = 1,
        overflow = TextOverflow.Ellipsis,
        modifier = modifier
            .testTag(testTag)
            .semantics { stateDescription = text },
    )
}

enum class NaraApprovalWarningKind {
    SECURITY,
    HIDDEN_CHARS,
    POLICY,
}

@Immutable
data class NaraApprovalWarningCause(
    val kind: NaraApprovalWarningKind,
    val summary: String,
    val rawDetail: String? = null,
    val hiddenCharCount: Int = 0,
    val hiddenCharCodes: List<String> = emptyList(),
    val escapedPreview: String? = null,
)

@Immutable
data class NaraApprovalWarningModel(
    val requestId: String,
    val causes: List<NaraApprovalWarningCause>,
    val reviewLabel: String? = null,
    val expandRawLabel: String = "원문 보기",
    val collapseRawLabel: String = "원문 접기",
    val testTag: String = "tool-approval-security-warning",
)

fun buildUnifiedApprovalWarningModel(
    requestId: String,
    securityWarning: String?,
    inspectedTexts: List<String?> = emptyList(),
    reviewLabel: String? = null,
    testTag: String = "tool-approval-security-warning",
): NaraApprovalWarningModel? {
    val causes = ArrayList<NaraApprovalWarningCause>()
    val cleanWarning = SecurityWarningText.normalizePlainText(securityWarning)
    val rawSecurity = securityWarning?.takeIf { it.isNotBlank() }
    val allInspected = buildList {
        if (rawSecurity != null) add(rawSecurity)
        addAll(inspectedTexts)
    }
    val hiddenScan = HiddenCharScanner.scanAll(*allInspected.toTypedArray())
    if (cleanWarning != null) {
        causes.add(
            NaraApprovalWarningCause(
                kind = NaraApprovalWarningKind.SECURITY,
                summary = cleanWarning,
                rawDetail = rawSecurity?.takeIf { it.length > 160 },
            ),
        )
    }
    if (hiddenScan.hasHiddenChars) {
        val codeSummary = hiddenScan.distinctCodes.joinToString(" ")
        causes.add(
            NaraApprovalWarningCause(
                kind = NaraApprovalWarningKind.HIDDEN_CHARS,
                summary = "숨은 문자 ${hiddenScan.count}개 감지 · $codeSummary",
                rawDetail = hiddenScan.escapedText.takeIf { it.isNotBlank() },
                hiddenCharCount = hiddenScan.count,
                hiddenCharCodes = hiddenScan.distinctCodes,
                escapedPreview = hiddenScan.escapedText,
            ),
        )
    }
    val deduped = causes.distinctBy { it.kind to it.summary }
    if (deduped.isEmpty()) return null
    return NaraApprovalWarningModel(
        requestId = requestId,
        causes = deduped,
        reviewLabel = reviewLabel,
        testTag = testTag,
    )
}

@Composable
fun NaraApprovalWarning(
    model: NaraApprovalWarningModel,
    modifier: Modifier = Modifier,
    onReview: (() -> Unit)? = null,
) {
    val deduped = remember(model.requestId, model.causes) {
        model.causes.filter { it.summary.isNotBlank() }.distinctBy { it.kind to it.summary }
    }
    if (deduped.isEmpty()) return
    val tokens = AgentFlowTokens.colors
    var expandedRaw by remember(model.requestId) { mutableStateOf(false) }
    val hasSecurity = deduped.any { it.kind == NaraApprovalWarningKind.SECURITY }
    val hasHidden = deduped.any { it.kind == NaraApprovalWarningKind.HIDDEN_CHARS }
    val headerTitle = when {
        hasSecurity && hasHidden -> "보안 · 숨은 문자 경고"
        hasHidden -> "숨은 문자 경고"
        else -> "보안 경고"
    }
    val expandableDetails = deduped.mapNotNull { it.rawDetail?.takeIf(String::isNotBlank) }.distinct()
    val shape = RoundedCornerShape(AgentFlowRadius.lg)
    val bgColor = if (tokens.isDark) tokens.ambs else tokens.s1
    val borderColor = if (hasSecurity || hasHidden) tokens.failed else tokens.amb

    Column(
        modifier = modifier
            .fillMaxWidth()
            .clip(shape)
            .background(bgColor, shape)
            .border(AgentFlowBorder.hairline, borderColor, shape)
            .padding(AgentFlowSpacing.s3u)
            .testTag(model.testTag),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
            Icon(
                imageVector = DsIcons.Warning,
                contentDescription = null,
                tint = tokens.failed,
                modifier = Modifier.size(AgentFlowComponentSize.iconMd),
            )
            Text(
                text = headerTitle,
                style = MaterialTheme.typography.titleSmall.copy(fontWeight = FontWeight.SemiBold),
                color = tokens.fg,
                modifier = Modifier.weight(1f),
            )
        }
        deduped.forEach { cause ->
            Text(
                text = cause.summary,
                style = MaterialTheme.typography.bodyMedium,
                color = tokens.fg,
                modifier = Modifier.testTag("nara-approval-warning-cause-${cause.kind.name.lowercase()}"),
            )
            val preview = cause.escapedPreview?.takeIf { it.isNotBlank() && cause.kind == NaraApprovalWarningKind.HIDDEN_CHARS }
            if (preview != null && !expandedRaw) {
                Text(
                    text = preview,
                    style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                    color = tokens.fg2,
                    maxLines = 3,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.testTag("nara-approval-warning-escaped-${model.requestId}"),
                )
            }
        }
        if (expandedRaw && expandableDetails.isNotEmpty()) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(max = AgentFlowComponentSize.composerPanel)
                    .verticalScroll(rememberScrollState())
                    .testTag("nara-approval-warning-raw-${model.requestId}"),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
            ) {
                expandableDetails.forEach { raw ->
                    Text(
                        text = raw,
                        style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                        color = tokens.fg2,
                    )
                }
            }
        }
        if (expandableDetails.isNotEmpty() || (model.reviewLabel != null && onReview != null)) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u, Alignment.End),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                if (expandableDetails.isNotEmpty()) {
                    SecondaryActionButton(
                        label = if (expandedRaw) model.collapseRawLabel else model.expandRawLabel,
                        onClick = { expandedRaw = !expandedRaw },
                        modifier = Modifier.testTag("nara-approval-warning-toggle-raw-${model.requestId}"),
                    )
                }
                if (model.reviewLabel != null && onReview != null) {
                    SecondaryActionButton(
                        label = model.reviewLabel,
                        onClick = onReview,
                        modifier = Modifier.testTag("nara-approval-warning-review-${model.requestId}"),
                    )
                }
            }
        }
    }
}

@Immutable
data class NaraPmTaskRowModel(
    val taskId: String,
    val title: String,
    val statusLabel: String,
    val statusTone: StatusTone,
    val summary: String,
    val selected: Boolean = false,
    val testTag: String = "pm-work-task-row-$taskId",
    val statusTestTag: String = "pm-work-task-status-$taskId",
)

@Composable
fun NaraPmTaskRow(
    model: NaraPmTaskRowModel,
    onOpenDetail: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val statusColor = when (model.statusTone) {
        StatusTone.NEEDS -> tokens.needs
        StatusTone.RUNNING -> tokens.fg
        StatusTone.DONE -> tokens.done
        StatusTone.FAILED -> tokens.failed
        StatusTone.IDLE -> tokens.fg3
        else -> tokens.accessibleToneTextColor(model.statusTone)
    }
    Column(
        modifier = modifier
            .fillMaxWidth()
            .background(if (model.selected) tokens.sel else Color.Transparent)
            .clickable(role = Role.Button, onClick = onOpenDetail)
            .heightIn(min = NaraTouchMetrics.touchTarget)
            .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s2_5u)
            .testTag(model.testTag),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = model.title,
                style = MaterialTheme.typography.bodyMedium.copy(fontWeight = FontWeight.SemiBold),
                color = tokens.fg,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier
                    .weight(1f)
                    .padding(end = AgentFlowSpacing.s2u),
            )
            Text(
                text = model.statusLabel,
                style = MaterialTheme.typography.labelMedium.copy(fontWeight = FontWeight.Medium),
                color = statusColor,
                maxLines = 1,
                modifier = Modifier.testTag(model.statusTestTag),
            )
        }
        if (model.summary.isNotBlank()) {
            Text(
                text = model.summary,
                style = MaterialTheme.typography.labelSmall,
                color = tokens.fg3,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.testTag("pm-work-task-summary-${model.taskId}"),
            )
        }
    }
}

@Immutable
data class NaraConfirmDangerItem(
    val label: String,
    val value: String,
)

@Immutable
data class NaraConfirmDangerModel(
    val title: String,
    val summary: String? = null,
    val alertNotice: String? = null,
    val items: List<NaraConfirmDangerItem> = emptyList(),
    val warningModel: NaraApprovalWarningModel? = null,
    val codePreview: String? = null,
    val footnote: String? = null,
    val confirmLabel: String,
    val cancelLabel: String = "취소",
    val confirmEnabled: Boolean = true,
    val testTag: String = "nara-confirm-danger",
)

@Composable
fun NaraConfirmDanger(
    model: NaraConfirmDangerModel,
    onConfirm: () -> Unit,
    onCancel: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    NaraAlert(
        onDismissRequest = onCancel,
        modifier = modifier.testTag(model.testTag),
        title = {
            Text(
                text = model.title,
                style = MaterialTheme.typography.titleMedium.copy(fontWeight = FontWeight.SemiBold),
                color = tokens.fg,
                modifier = Modifier.semantics { heading() },
            )
        },
        text = {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(max = AgentFlowComponentSize.composerPanel)
                    .verticalScroll(rememberScrollState())
                    .testTag("${model.testTag}-scroll"),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                if (!model.alertNotice.isNullOrBlank()) {
                    Text(
                        text = model.alertNotice,
                        style = MaterialTheme.typography.bodyMedium.copy(fontWeight = FontWeight.SemiBold),
                        color = tokens.failed,
                        modifier = Modifier.testTag("${model.testTag}-alert"),
                    )
                }
                if (!model.summary.isNullOrBlank()) {
                    Text(
                        text = model.summary,
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg,
                    )
                }
                model.items.forEach { item ->
                    KeyValueRow(label = item.label, value = item.value)
                }
                model.warningModel?.let { warn ->
                    NaraApprovalWarning(model = warn)
                }
                val duplicatedByWarningPreview = model.codePreview?.trim()?.let { code ->
                    model.warningModel?.causes?.any { cause ->
                        cause.kind == NaraApprovalWarningKind.HIDDEN_CHARS &&
                            cause.escapedPreview?.trim() == code
                    } == true
                } == true
                if (!model.codePreview.isNullOrBlank() && !duplicatedByWarningPreview) {
                    Text(
                        text = model.codePreview,
                        style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                        color = tokens.fg2,
                    )
                }
                if (!model.footnote.isNullOrBlank()) {
                    Text(
                        text = model.footnote,
                        style = MaterialTheme.typography.labelMedium,
                        color = tokens.fg3,
                    )
                }
            }
        },
        confirmButton = {
            PrimaryActionButton(
                label = model.confirmLabel,
                onClick = onConfirm,
                enabled = model.confirmEnabled,
                modifier = Modifier.testTag("${model.testTag}-confirm"),
            )
        },
        dismissButton = {
            SecondaryActionButton(
                label = model.cancelLabel,
                onClick = onCancel,
                modifier = Modifier.testTag("${model.testTag}-cancel"),
            )
        },
    )
}

@Immutable
data class NaraThreadScheduleRowModel(
    val scheduleId: String,
    val name: String,
    val statusSummary: String,
    val enabled: Boolean,
    val promptDetail: String? = null,
    val autonomyLabel: String? = null,
    val timezoneLabel: String? = null,
    val nextRuns: List<String> = emptyList(),
    val runResultMessage: String? = null,
    val runResultIsError: Boolean = false,
    val canEdit: Boolean = false,
    val canRunNow: Boolean = false,
    val canToggle: Boolean = false,
    val canDelete: Boolean = false,
    val isBusy: Boolean = false,
    val testTag: String = "schedule-item-$scheduleId",
)

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun NaraThreadScheduleRow(
    model: NaraThreadScheduleRowModel,
    onEdit: (() -> Unit)? = null,
    onRunNow: (() -> Unit)? = null,
    onToggleEnabled: ((Boolean) -> Unit)? = null,
    onDelete: (() -> Unit)? = null,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    var expanded by remember(model.scheduleId) { mutableStateOf(false) }
    val hasDetail = !model.promptDetail.isNullOrBlank() ||
        !model.autonomyLabel.isNullOrBlank() ||
        !model.timezoneLabel.isNullOrBlank() ||
        model.nextRuns.isNotEmpty() ||
        (model.canDelete && onDelete != null)

    Column(
        modifier = modifier
            .fillMaxWidth()
            .padding(vertical = AgentFlowSpacing.s2u)
            .testTag(model.testTag),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = NaraTouchMetrics.touchTarget),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
        ) {
            Column(
                modifier = Modifier
                    .weight(1f)
                    .clip(RoundedCornerShape(AgentFlowRadius.sm))
                    .then(
                        if (hasDetail) {
                            Modifier.clickable(role = Role.Button) { expanded = !expanded }
                        } else {
                            Modifier
                        },
                    )
                    .padding(horizontal = AgentFlowSpacing.s1u, vertical = AgentFlowSpacing.s1u)
                    .testTag("schedule-summary-${model.scheduleId}"),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
            ) {
                Text(
                    text = model.name,
                    style = MaterialTheme.typography.bodyMedium.copy(fontWeight = FontWeight.SemiBold),
                    color = tokens.fg,
                    maxLines = if (expanded) 3 else 1,
                    overflow = TextOverflow.Ellipsis,
                )
                if (model.statusSummary.isNotBlank()) {
                    Text(
                        text = model.statusSummary,
                        style = MaterialTheme.typography.labelSmall,
                        color = if (model.enabled) tokens.fg3 else tokens.fg4,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            if (model.canEdit && onEdit != null) {
                IconButton(
                    onClick = onEdit,
                    enabled = !model.isBusy,
                    modifier = Modifier
                        .size(NaraTouchMetrics.touchTarget)
                        .testTag("schedule-edit-${model.scheduleId}"),
                ) {
                    Icon(
                        imageVector = DsIcons.EditNote,
                        contentDescription = "${model.name} 편집",
                        tint = if (!model.isBusy) tokens.fg2 else tokens.fg4,
                        modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                    )
                }
            }
            if (model.canRunNow && onRunNow != null) {
                IconButton(
                    onClick = onRunNow,
                    enabled = !model.isBusy,
                    modifier = Modifier
                        .size(NaraTouchMetrics.touchTarget)
                        .testTag("schedule-run-${model.scheduleId}"),
                ) {
                    Icon(
                        imageVector = DsIcons.ArrowUpRight,
                        contentDescription = "${model.name} 지금 실행",
                        tint = if (!model.isBusy) tokens.running else tokens.fg4,
                        modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                    )
                }
            }
            val showInlineDelete = model.canDelete && onDelete != null && !model.canEdit && !model.canRunNow
            if (showInlineDelete) {
                IconButton(
                    onClick = onDelete,
                    enabled = !model.isBusy,
                    modifier = Modifier
                        .size(NaraTouchMetrics.touchTarget)
                        .testTag("schedule-delete-${model.scheduleId}"),
                ) {
                    Icon(
                        imageVector = DsIcons.Close,
                        contentDescription = "${model.name} 삭제",
                        tint = if (!model.isBusy) tokens.failed else tokens.fg4,
                        modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                    )
                }
            }
            if (model.canToggle && onToggleEnabled != null) {
                DsSwitch(
                    checked = model.enabled,
                    onCheckedChange = onToggleEnabled,
                    enabled = !model.isBusy,
                    modifier = Modifier.testTag(
                        if (model.enabled) "schedule-pause-${model.scheduleId}" else "schedule-resume-${model.scheduleId}",
                    ),
                )
            }
        }
        if (!model.runResultMessage.isNullOrBlank()) {
            Text(
                text = model.runResultMessage,
                style = MaterialTheme.typography.labelSmall,
                color = if (model.runResultIsError) tokens.failed else tokens.fg2,
                modifier = Modifier
                    .padding(horizontal = AgentFlowSpacing.s1u)
                    .testTag("schedule-result-${model.scheduleId}"),
            )
        }
        if (expanded && hasDetail) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = AgentFlowSpacing.s1u)
                    .testTag("schedule-detail-${model.scheduleId}"),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
            ) {
                if (!model.promptDetail.isNullOrBlank()) {
                    Text(
                        text = model.promptDetail,
                        style = MaterialTheme.typography.bodySmall,
                        color = tokens.fg2,
                    )
                }
                val metaLine = listOfNotNull(
                    model.timezoneLabel?.takeIf { it.isNotBlank() },
                    model.autonomyLabel?.takeIf { it.isNotBlank() }?.let { "권한 · $it" },
                ).joinToString(" · ")
                if (metaLine.isNotEmpty()) {
                    Text(
                        text = metaLine,
                        style = MaterialTheme.typography.labelSmall,
                        color = tokens.fg3,
                    )
                }
                if (model.nextRuns.isNotEmpty()) {
                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                    ) {
                        model.nextRuns.take(3).forEach { run ->
                            Text(
                                text = run,
                                style = MaterialTheme.typography.labelSmall,
                                color = tokens.fg2,
                                modifier = Modifier
                                    .clip(RoundedCornerShape(AgentFlowRadius.sm))
                                    .background(tokens.s2)
                                    .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s0_5u),
                            )
                        }
                    }
                }
                if (model.canDelete && onDelete != null && (model.canEdit || model.canRunNow)) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.End,
                    ) {
                        SecondaryActionButton(
                            label = "삭제",
                            onClick = onDelete,
                            enabled = !model.isBusy,
                            modifier = Modifier.testTag("schedule-delete-${model.scheduleId}"),
                        )
                    }
                }
            }
        }
    }
}

@Immutable
data class NaraAttentionToastModel(
    val targetId: String,
    val title: String,
    val shortWarning: String? = null,
    val openLabel: String = "열기",
    val dismissLabel: String = "닫기",
    val testTag: String = "nara-attention-toast",
)

@Composable
fun NaraAttentionToastSlot(
    model: NaraAttentionToastModel,
    onOpen: () -> Unit,
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.lg)
    Row(
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = NaraTouchMetrics.touchTarget)
            .clip(shape)
            .background(tokens.s2, shape)
            .border(AgentFlowBorder.hairline, tokens.line2, shape)
            .padding(start = AgentFlowSpacing.s3u, end = AgentFlowSpacing.s1u, top = AgentFlowSpacing.s1u, bottom = AgentFlowSpacing.s1u)
            .testTag(model.testTag),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
    ) {
        Icon(
            imageVector = DsIcons.Bell,
            contentDescription = null,
            tint = tokens.needs,
            modifier = Modifier.size(AgentFlowComponentSize.iconMd),
        )
        Column(
            modifier = Modifier.weight(1f),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
        ) {
            Text(
                text = model.title,
                style = MaterialTheme.typography.labelLarge.copy(fontWeight = FontWeight.SemiBold),
                color = tokens.fg,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            if (!model.shortWarning.isNullOrBlank()) {
                Text(
                    text = model.shortWarning,
                    style = MaterialTheme.typography.labelSmall,
                    color = tokens.fg3,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
        Box(
            modifier = Modifier
                .heightIn(min = NaraTouchMetrics.touchTarget)
                .clip(RoundedCornerShape(AgentFlowRadius.md))
                .clickable(role = Role.Button, onClick = onOpen)
                .padding(horizontal = AgentFlowSpacing.s2_5u)
                .testTag("${model.testTag}-open"),
            contentAlignment = Alignment.Center,
        ) {
            Text(
                text = model.openLabel,
                style = MaterialTheme.typography.labelLarge.copy(fontWeight = FontWeight.SemiBold),
                color = tokens.needs,
                maxLines = 1,
            )
        }
        IconButton(
            onClick = onDismiss,
            modifier = Modifier
                .size(NaraTouchMetrics.touchTarget)
                .testTag("${model.testTag}-dismiss"),
        ) {
            Icon(
                imageVector = DsIcons.Close,
                contentDescription = model.dismissLabel,
                tint = tokens.fg3,
                modifier = Modifier.size(AgentFlowComponentSize.iconMd),
            )
        }
    }
}
