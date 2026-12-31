package com.agentflow.mobile.core.designsystem.components

import android.content.ClipData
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
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.ClipEntry
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacySpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BotToolActivity
import com.agentflow.mobile.core.model.BotToolActivityKind
import com.agentflow.mobile.core.model.StatusTone
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

data class AuthorityEntry(
    val label: String,
    val value: String,
)

/** App-drawn verification summary: no band, drawn from the ledger descriptor only. */
@Composable
fun AuthoritySummaryCard(
    entries: List<AuthorityEntry>,
    modifier: Modifier = Modifier,
    headerTitle: String = "Nara 검증 요약",
    labelWidth: Int = 72,
    footer: (@Composable () -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.lg)
    Column(
        modifier = modifier
            .fillMaxWidth()
            .background(tokens.s2, shape)
            .innerTopHighlight(
                highlightColor = tokens.hl,
                shape = shape,
                borderColor = tokens.fg.copy(alpha = 0.20f),
            )
            .padding(AgentFlowSpacing.s3_5u),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        Row(
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(DsIcons.Shield, contentDescription = null, tint = tokens.fg2, modifier = Modifier.size(AgentFlowComponentSize.iconMd))
            Text(
                text = headerTitle.uppercase(),
                style = MaterialTheme.typography.labelLarge.copy(letterSpacing = 1.sp),
                color = tokens.fg2,
            )
        }
        entries.forEach { entry ->
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
                verticalAlignment = Alignment.Top,
            ) {
                Text(
                    text = entry.label,
                    style = MaterialTheme.typography.labelLarge,
                    color = tokens.fg3,
                    modifier = Modifier.widthIn(min = labelWidth.dp),
                )
                Text(
                    text = entry.value,
                    style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                    color = tokens.fg,
                    modifier = Modifier.weight(1f),
                )
            }
        }
        if (footer != null) {
            footer()
        }
    }
}



/** Bot-written text, dashed and dimmed: reference only, never a basis for the decision. */
@Composable
fun BotProseCard(
    text: String,
    modifier: Modifier = Modifier,
    headerLabel: String = "봇이 쓴 글 (참고용, 판단 근거 아님)",
    showCopyButton: Boolean = true,
    wrapSelection: Boolean = true,
    footer: (@Composable () -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    val dashColor = tokens.fg.copy(alpha = 0.22f)
    val bgTint = tokens.fg.copy(alpha = 0.04f)
    val shape = RoundedCornerShape(AgentFlowRadius.lg)
    Column(
        modifier = modifier
            .fillMaxWidth()
            .background(bgTint, shape)
            .drawBehind {
                drawRoundRect(
                    color = dashColor,
                    cornerRadius = CornerRadius(AgentFlowRadius.lg.toPx(), AgentFlowRadius.lg.toPx()),
                    style = Stroke(
                        width = 1.dp.toPx(),
                        pathEffect = PathEffect.dashPathEffect(floatArrayOf(12f, 8f), 0f),
                    ),
                )
            }
            .padding(AgentFlowSpacing.s3_5u),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = headerLabel.uppercase(),
                style = MaterialTheme.typography.labelSmall.copy(letterSpacing = 0.8.sp),
                color = tokens.fg4,
                modifier = Modifier.weight(1f),
            )
            if (showCopyButton && text.isNotBlank()) {
                CopyTextButton(text = text)
            }
        }
        if (text.isNotBlank() || footer == null) {
            if (wrapSelection) {
                SelectionContainer {
                    MarkdownBlocks(
                        blocks = remember(text) { botProseBlocks(text) },
                        style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                        color = tokens.fg3,
                    )
                }
            } else {
                MarkdownBlocks(
                    blocks = remember(text) { botProseBlocks(text) },
                    style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                    color = tokens.fg3,
                )
            }
        }
        footer?.invoke()
    }
}

@Composable
fun CopyTextButton(
    text: String,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val clipboard = LocalClipboard.current
    val scope = rememberCoroutineScope()
    var copied by remember(text) { mutableStateOf(false) }
    LaunchedEffect(copied) {
        if (copied) {
            delay(1800L)
            copied = false
        }
    }
    val chipShape = RoundedCornerShape(AgentFlowRadius.sm)
    Box(
        modifier = modifier
            .sizeIn(minWidth = 44.dp, minHeight = 44.dp)
            .clip(chipShape)
            .clickable(
                role = Role.Button,
                onClickLabel = if (copied) "복사됨" else "복사",
                onClick = {
                    scope.launch {
                        clipboard.setClipEntry(ClipEntry(ClipData.newPlainText("agentflow", text)))
                        copied = true
                    }
                },
            ),
        contentAlignment = Alignment.Center,
    ) {
        Row(
            modifier = Modifier
                .background(tokens.s2, chipShape)
                .border(AgentFlowBorder.hairline, tokens.line, chipShape)
                .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s1u),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = if (copied) "복사됨" else "복사",
                style = MaterialTheme.typography.labelSmall,
                color = if (copied) tokens.done else tokens.fg2,
            )
        }
    }
}

internal data class SummarizedToolActivity(
    val activity: BotToolActivity,
    val count: Int,
) {
    val labelKo: String
        get() = if (count > 1) "${activity.badgeLabelKo} ×$count" else activity.badgeLabelKo
}

internal fun summarizeToolActivities(activities: List<BotToolActivity>): List<SummarizedToolActivity> {
    if (activities.isEmpty()) return emptyList()
    val keysWithDetail = HashSet<Pair<BotToolActivityKind, String>>()
    for (item in activities) {
        if (item.detail.isNotBlank()) {
            keysWithDetail.add(item.kind to item.name.trim().lowercase())
        }
    }
    val orderedKeys = LinkedHashMap<Pair<BotToolActivityKind, String>, Pair<BotToolActivity, Int>>()
    for (item in activities) {
        val key = item.kind to item.name.trim().lowercase()
        if (item.detail.isBlank() && key in keysWithDetail) {
            continue
        }
        val existing = orderedKeys[key]
        if (existing == null) {
            orderedKeys[key] = item to 1
        } else {
            orderedKeys[key] = existing.first to (existing.second + 1)
        }
    }
    return orderedKeys.values.map { (activity, count) ->
        SummarizedToolActivity(activity = activity, count = count)
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun BotToolActivityStrip(
    activities: List<BotToolActivity>,
    modifier: Modifier = Modifier,
) {
    val summarized = remember(activities) { summarizeToolActivities(activities) }
    if (summarized.isEmpty()) return
    FlowRow(
        modifier = modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
    ) {
        summarized.forEach { entry ->
            BotToolActivityPill(entry = entry)
        }
    }
}

@Composable
private fun BotToolActivityPill(
    entry: SummarizedToolActivity,
) {
    val tokens = AgentFlowTokens.colors
    val tone = when (entry.activity.kind) {
        BotToolActivityKind.SKILL -> StatusTone.DONE
        BotToolActivityKind.BOT -> StatusTone.RUNNING
        BotToolActivityKind.TOOL -> StatusTone.IDLE
    }
    val containerTone = tokens.toneColor(tone)
    val textColor = tokens.accessibleToneTextColor(tone)
    val pillShape = RoundedCornerShape(AgentFlowRadius.pill)
    Text(
        text = entry.labelKo,
        style = MaterialTheme.typography.labelMedium,
        color = textColor,
        maxLines = 1,
        overflow = TextOverflow.Ellipsis,
        modifier = Modifier
            .background(containerTone.copy(alpha = 0.14f), pillShape)
            .border(AgentFlowBorder.hairline, containerTone.copy(alpha = 0.28f), pillShape)
            .padding(horizontal = AgentFlowLegacySpacing.dp9, vertical = AgentFlowSpacing.s1u),
    )
}
