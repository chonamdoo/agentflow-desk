package com.agentflow.mobile.core.designsystem.components.nara

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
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
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens

@Composable
fun NaraNum(
    label: String,
    value: String?,
    modifier: Modifier = Modifier,
    unit: String = "",
    comparison: String? = null,
    limitRatio: Float? = null,
    measuredAt: String? = null,
    state: NaraLoadState = NaraLoadState.READY,
    isCritical: Boolean = false,
) {
    val tokens = AgentFlowTokens.colors
    Column(
        modifier = modifier.fillMaxWidth().testTag("nara-part-num"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
    ) {
        Text(label, style = MaterialTheme.typography.labelMedium, color = tokens.fg3)
        val display = when (state) {
            NaraLoadState.FAILED -> "값을 받지 못했어요"
            NaraLoadState.EMPTY -> "아직 값이 없어요"
            NaraLoadState.LOADING -> "확인 중"
            else -> if (value.isNullOrBlank()) "값 없음" else if (unit.isBlank()) value else "$value $unit"
        }
        Text(
            text = display,
            style = MaterialTheme.typography.displaySmall,
            color = if (state == NaraLoadState.FAILED || isCritical) tokens.failed else tokens.fg,
        )
        if (limitRatio != null && state != NaraLoadState.FAILED) {
            val clampedRatio = limitRatio.coerceIn(0f, 1f)
            val emptyCritical = isCritical || clampedRatio <= 0f
            val trackColor = if (emptyCritical) tokens.failed.copy(alpha = 0.22f) else tokens.s3
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(AgentFlowSpacing.s1u)
                    .clip(RoundedCornerShape(AgentFlowRadius.xs))
                    .background(trackColor)
                    .testTag(if (emptyCritical) "nara-num-track-critical" else "nara-num-track"),
            ) {
                if (clampedRatio > 0f) {
                    Box(
                        modifier = Modifier
                            .fillMaxWidth(clampedRatio)
                            .height(AgentFlowSpacing.s1u)
                            .clip(RoundedCornerShape(AgentFlowRadius.xs))
                            .background(if (isCritical) tokens.failed else tokens.fg2),
                    )
                }
            }
        }
        val meta = listOfNotNull(comparison, measuredAt).joinToString(" · ")
        if (meta.isNotBlank()) {
            Text(meta, style = MaterialTheme.typography.labelMedium, color = tokens.fg3)
        }
    }
}

@Immutable
data class NaraCalDay(
    val dayNumber: Int,
    val isToday: Boolean = false,
    val hasWaiting: Boolean = false,
    val hasFailed: Boolean = false,
    val hasPastOnly: Boolean = false,
)

@Composable
fun NaraCal(
    days: List<NaraCalDay>,
    selectedDay: Int?,
    onSelectDay: (Int) -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    Column(
        modifier = modifier.fillMaxWidth().testTag("nara-part-cal"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
    ) {
        if (days.isEmpty()) {
            Text("예약이 없어요.", style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
            return@Column
        }
        days.chunked(7).forEach { week ->
            Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u)) {
                week.forEach { day ->
                    val isSelected = day.dayNumber == selectedDay
                    val cellBg = when {
                        day.isToday -> tokens.action
                        isSelected -> tokens.sel
                        else -> tokens.bg.copy(alpha = 0f)
                    }
                    val cellFg = when {
                        day.isToday -> tokens.actionInk
                        day.hasPastOnly -> tokens.fg4
                        else -> tokens.fg2
                    }
                    val shape = RoundedCornerShape(AgentFlowRadius.md)
                    val cellSource = remember { MutableInteractionSource() }
                    val cellFocused by cellSource.collectIsFocusedAsState()
                    Column(
                        modifier = Modifier
                            .weight(1f)
                            .heightIn(min = NaraTouchMetrics.minTouchTarget)
                            .clip(shape)
                            .background(cellBg, shape)
                            .naraFocusBorder(cellFocused, shape)
                            .clickable(interactionSource = cellSource, indication = null, role = Role.Button) {
                                onSelectDay(day.dayNumber)
                            },
                        horizontalAlignment = Alignment.CenterHorizontally,
                        verticalArrangement = Arrangement.Center,
                    ) {
                        Text(
                            text = day.dayNumber.toString(),
                            style = MaterialTheme.typography.labelMedium,
                            color = cellFg,
                            textAlign = TextAlign.Center,
                        )
                        if (day.hasFailed || day.hasWaiting) {
                            Box(
                                modifier = Modifier
                                    .size(AgentFlowSpacing.s1_5u)
                                    .clip(CircleShape)
                                    .background(if (day.hasFailed) tokens.failed else tokens.needs, CircleShape),
                            )
                        }
                    }
                }
            }
        }
    }
}

@Immutable
data class NaraPickItem(
    val id: String,
    val title: String,
    val subtitle: String? = null,
)

@Composable
fun NaraPick(
    items: List<NaraPickItem>,
    selectedId: String?,
    onSelect: (NaraPickItem) -> Unit,
    modifier: Modifier = Modifier,
    searchPlaceholder: String = "찾기",
) {
    val tokens = AgentFlowTokens.colors
    var query by remember { mutableStateOf("") }
    val filtered = items.filter {
        val q = query.trim()
        q.isEmpty() || it.title.contains(q, ignoreCase = true) || (it.subtitle?.contains(q, ignoreCase = true) == true)
    }
    Column(
        modifier = modifier.fillMaxWidth().testTag("nara-part-pick"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        val searchShape = RoundedCornerShape(AgentFlowRadius.md)
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = NaraTouchMetrics.minTouchTarget)
                .clip(searchShape)
                .background(tokens.sunk, searchShape)
                .padding(horizontal = AgentFlowSpacing.s3u),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
            Icon(DsIcons.Search, contentDescription = null, tint = tokens.fg3)
            Box(modifier = Modifier.weight(1f), contentAlignment = Alignment.CenterStart) {
                if (query.isEmpty()) {
                    Text(searchPlaceholder, style = MaterialTheme.typography.bodyMedium, color = tokens.fg4)
                }
                BasicTextField(
                    value = query,
                    onValueChange = { query = it },
                    textStyle = MaterialTheme.typography.bodyMedium.copy(color = tokens.fg),
                    cursorBrush = SolidColor(tokens.ring),
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        }
        if (filtered.isEmpty()) {
            Text("찾는 것이 없어요.", style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
        } else {
            filtered.forEach { item ->
                val isSelected = item.id == selectedId
                NaraRow(
                    title = item.title,
                    subtitle = item.subtitle,
                    selected = isSelected,
                    trailing = if (isSelected) "선택됨" else null,
                    onClick = { onSelect(item) },
                )
            }
        }
    }
}

@Composable
fun NaraForm(
    modifier: Modifier = Modifier,
    readOnlyOnPhone: Boolean = false,
    saveLabel: String? = null,
    saveEnabled: Boolean = true,
    onSave: (() -> Unit)? = null,
    content: @Composable ColumnScope.() -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    Column(
        modifier = modifier.fillMaxWidth().testTag("nara-part-form"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        content()
        if (readOnlyOnPhone) {
            Text(
                text = NaraPhoneLock.DESKTOP_ONLY_NOTICE,
                style = MaterialTheme.typography.labelMedium,
                color = tokens.fg3,
            )
        } else if (saveLabel != null && onSave != null) {
            PrimaryActionButton(
                label = saveLabel,
                onClick = onSave,
                enabled = saveEnabled,
                modifier = Modifier.fillMaxWidth(),
            )
        }
    }
}

@Composable
fun NaraFormToggleRow(
    label: String,
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit,
    modifier: Modifier = Modifier,
    lockedOnPhone: Boolean = false,
) {
    val tokens = AgentFlowTokens.colors
    Row(
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = NaraTouchMetrics.touchTarget)
            .padding(horizontal = AgentFlowSpacing.s1u),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.SpaceBetween,
    ) {
        Text(label, style = MaterialTheme.typography.bodyMedium, color = tokens.fg2, modifier = Modifier.weight(1f))
        if (lockedOnPhone) {
            Text(if (checked) "켜짐" else "꺼짐", style = MaterialTheme.typography.labelMedium, color = tokens.fg3)
        } else {
            Switch(
                checked = checked,
                onCheckedChange = onCheckedChange,
                colors = SwitchDefaults.colors(
                    checkedTrackColor = tokens.needs,
                    checkedThumbColor = tokens.actionInk,
                    uncheckedTrackColor = tokens.s3,
                    uncheckedThumbColor = tokens.fg,
                ),
            )
        }
    }
}

@Composable
fun NaraStop(
    label: String,
    isGlobalStop: Boolean,
    onStop: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    confirmBody: String = "진행 중인 작업을 모두 멈출까요?",
) {
    val sheetController = LocalNaraSheetController.current
    var showLocalConfirm by remember { mutableStateOf(false) }
    val trigger: () -> Unit = {
        if (!isGlobalStop) {
            onStop()
        } else if (sheetController != null) {
            sheetController.openAlert(
                NaraAlertSpec(
                    title = label,
                    body = confirmBody,
                    confirmLabel = "멈추기",
                    cancelLabel = "취소",
                    onConfirm = onStop,
                ),
            )
        } else {
            showLocalConfirm = true
        }
    }
    SecondaryActionButton(
        label = label,
        onClick = trigger,
        enabled = enabled,
        icon = DsIcons.Stop,
        modifier = modifier.testTag("nara-part-stop"),
    )
    if (showLocalConfirm) {
        NaraAlert(
            spec = NaraAlertSpec(
                title = label,
                body = confirmBody,
                confirmLabel = "멈추기",
                cancelLabel = "취소",
                onConfirm = {
                    showLocalConfirm = false
                    onStop()
                },
                onDismiss = { showLocalConfirm = false },
            ),
            onConfirm = {
                showLocalConfirm = false
                onStop()
            },
            onDismiss = { showLocalConfirm = false },
        )
    }
}
