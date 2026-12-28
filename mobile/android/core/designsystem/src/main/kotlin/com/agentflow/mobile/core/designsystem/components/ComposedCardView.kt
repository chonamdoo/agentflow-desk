package com.agentflow.mobile.core.designsystem.components

import android.app.DatePickerDialog
import android.app.TimePickerDialog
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
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.listSaver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshots.SnapshotStateMap
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.A2UiComposer
import com.agentflow.mobile.core.model.ComposedCard
import com.agentflow.mobile.core.model.ComposedNode
import com.agentflow.mobile.core.model.ComposedType
import com.agentflow.mobile.core.model.ComposedVerdict
import com.agentflow.mobile.core.model.GenUiFormField
import com.agentflow.mobile.core.model.parseQuestionRecommendedLabel
import java.util.Calendar
import java.util.Locale
import kotlin.math.roundToInt
import kotlinx.collections.immutable.persistentListOf

private val TOUCH = 48.dp
private const val FOLD_LINES = 3
private const val CHARS_PER_LINE = 22
private const val BAR_LINES = 2

@Composable
fun ComposedCardView(
    cardId: String,
    card: ComposedCard,
    onReply: ((String) -> Unit)?,
    onOpenUrl: ((String) -> Unit)?,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val values = rememberSaveable(
        cardId,
        saver = listSaver<SnapshotStateMap<String, String>, String>(
            save = { map -> map.entries.flatMap { listOf(it.key, it.value) } },
            restore = { flat -> mutableStateMapOf<String, String>().apply { flat.chunked(2).forEach { put(it[0], it[1]) } } },
        ),
    ) { mutableStateMapOf<String, String>() }
    val typed = values.toMap()
    val verdict = remember(card, typed) { A2UiComposer.live(card, typed) }
    val shown = (verdict as? ComposedVerdict.Rendered)?.card ?: card
    val pages = shown.pages()
    var page by rememberSaveable(cardId) { mutableIntStateOf(0) }
    var unfolded by rememberSaveable(cardId) { mutableStateOf(false) }
    val current = page.coerceIn(0, pages.lastIndex)
    val lastPage = current == pages.lastIndex
    val blocks = pages[current]
    val folded = if (current == 0) foldedBlocks(blocks) else emptyList()
    val scope = NodeScope(shown, values, onReply, onOpenUrl, lastPage, verdict !is ComposedVerdict.Rendered)

    Column(
        modifier = modifier.fillMaxWidth().testTag("composed_card_$cardId"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
    ) {
        if (pages.size > 1) {
            Text(
                "${current + 1}/${pages.size}",
                style = MaterialTheme.typography.labelMedium,
                color = tokens.fg3,
                modifier = Modifier.testTag("composed_page_label"),
            )
        }
        var foldLabelShown = false
        blocks.forEach { block ->
            if (!unfolded && block in folded) {
                if (!foldLabelShown) {
                    foldLabelShown = true
                    TapLine(foldLabel(folded), Modifier.testTag("composed_unfold")) { unfolded = true }
                }
            } else {
                Node(block, scope)
            }
        }
        if (scope.blocked) {
            Text(
                A2UiComposer.REFUSAL_MESSAGE,
                style = MaterialTheme.typography.bodyMedium,
                color = tokens.fg3,
                modifier = Modifier.testTag("composed_blocked"),
            )
        }
        if (pages.size > 1) {
            Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                if (current > 0) {
                    SecondaryActionButton("이전", { page = current - 1 }, Modifier.weight(1f).testTag("composed_prev"))
                }
                if (!lastPage) {
                    SecondaryActionButton("다음", { page = current + 1 }, Modifier.weight(1f).testTag("composed_next"))
                }
            }
        }
    }
}

private class NodeScope(
    val card: ComposedCard,
    val values: SnapshotStateMap<String, String>,
    val onReply: ((String) -> Unit)?,
    val onOpenUrl: ((String) -> Unit)?,
    val lastPage: Boolean,
    val blocked: Boolean,
) {
    val enabled: Boolean get() = onReply != null

    fun value(node: ComposedNode): String = values[node.key] ?: node.value
}

private fun foldedBlocks(blocks: List<ComposedNode>): List<ComposedNode> {
    val firstInput = blocks.indexOfFirst { block -> block.flatten().any { it.type.isInput || it.type == ComposedType.BUTTON } }
    if (firstInput <= 0) return emptyList()
    val description = blocks.subList(0, firstInput).dropWhile { it.isTitleBlock() }
    val lines = description.flatMap { it.flatten() }.sumOf { node ->
        when {
            node.type == ComposedType.TEXT -> node.text.split('\n').sumOf { (it.length + CHARS_PER_LINE - 1) / CHARS_PER_LINE }
            node.type.isMedia || node.type == ComposedType.PROGRESS -> BAR_LINES
            else -> 0
        }
    }
    return if (lines > FOLD_LINES) description else emptyList()
}

private fun ComposedNode.isTitleBlock(): Boolean = flatten().all { node ->
    when (node.type) {
        ComposedType.TEXT -> node.heading
        ComposedType.ROW, ComposedType.COLUMN, ComposedType.ICON, ComposedType.DIVIDER -> true
        else -> false
    }
}

private fun foldLabel(folded: List<ComposedNode>): String {
    val nodes = folded.flatMap { it.flatten() }
    val media = listOf(
        ComposedType.VIDEO to "영상",
        ComposedType.IMAGE to "이미지",
        ComposedType.AUDIO to "음성",
    ).mapNotNull { (type, label) ->
        nodes.count { it.type == type }.takeIf { it > 0 }?.let { "$label ${it}개" }
    }
    return if (media.isEmpty()) "설명 보기" else "${media.joinToString(", ")}와 설명 보기"
}

@Composable
private fun TapLine(label: String, modifier: Modifier = Modifier, onClick: (() -> Unit)?) {
    val tokens = AgentFlowTokens.colors
    Box(
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = TOUCH)
            .background(tokens.s2, RoundedCornerShape(AgentFlowRadius.md))
            .clickable(enabled = onClick != null, role = Role.Button) { onClick?.invoke() }
            .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s2u),
        contentAlignment = Alignment.CenterStart,
    ) {
        Text(label, style = MaterialTheme.typography.bodyMedium, color = tokens.fg)
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Node(node: ComposedNode, scope: NodeScope) {
    val tokens = AgentFlowTokens.colors
    when (node.type) {
        ComposedType.CARD, ComposedType.COLUMN, ComposedType.LIST -> Column(
            modifier = Modifier.fillMaxWidth(),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
            node.children.forEach { Node(it, scope) }
        }
        ComposedType.ROW -> FlowRow(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
            node.children.forEach { child ->
                Box(Modifier.widthIn(max = 260.dp).align(Alignment.CenterVertically)) { Node(child, scope) }
            }
        }
        ComposedType.DIVIDER -> HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line2)
        ComposedType.TEXT -> Text(
            node.text,
            style = if (node.heading) MaterialTheme.typography.titleMedium else MaterialTheme.typography.bodyMedium,
            color = tokens.fg,
        )
        ComposedType.ICON -> Icon(iconFor(node.text), null, tint = tokens.fg3, modifier = Modifier.size(20.dp))
        ComposedType.IMAGE, ComposedType.VIDEO, ComposedType.AUDIO -> {
            val kind = when (node.type) {
                ComposedType.VIDEO -> "영상"
                ComposedType.AUDIO -> "음성"
                else -> "이미지"
            }
            val open = scope.onOpenUrl?.takeIf { node.url.startsWith("https://") }
            TapLine(
                listOf(kind, node.text).filter { it.isNotBlank() }.joinToString(" · ") + if (open != null) " 열기" else "",
                Modifier.testTag("composed_media_${node.id}"),
                open?.let { { it(node.url) } },
            )
        }
        ComposedType.PROGRESS -> Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u)) {
            val fraction = node.value.toFloatOrNull()?.takeIf { it.isFinite() } ?: 0f
            Text("${node.text} ${(fraction * 100).roundToInt()}%".trim(), style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
            LinearProgressIndicator(
                progress = { fraction },
                modifier = Modifier.fillMaxWidth(),
                color = tokens.action,
                trackColor = tokens.s2,
                drawStopIndicator = {},
            )
        }
        ComposedType.CHOICE -> Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u)) {
            if (node.text.isNotBlank()) Text(node.text, style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
            node.options.forEach { option ->
                val selected = option.id in node.picked(scope.value(node))
                val interaction = if (node.multiple) {
                    Modifier.toggleable(selected, enabled = scope.enabled, role = Role.Checkbox) {
                        scope.values[node.key] = node.toggled(scope.value(node), option.id)
                    }
                } else {
                    Modifier.clickable(enabled = scope.enabled, role = Role.RadioButton) { scope.values[node.key] = option.id }
                }
                val parsedLabel = parseQuestionRecommendedLabel(option.displayName)
                val isRecommended = option.recommended || parsedLabel.recommended
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = TOUCH)
                        .background(if (selected) tokens.s3 else tokens.s2, RoundedCornerShape(AgentFlowRadius.md))
                        .border(
                            AgentFlowBorder.hairline,
                            if (selected) tokens.fg else tokens.line2,
                            RoundedCornerShape(AgentFlowRadius.md),
                        )
                        .then(interaction)
                        .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s2u)
                        .testTag("composed_option_${option.id}"),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    if (node.multiple) DsCheckbox(checked = selected, enabled = scope.enabled)
                    Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u)) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                        ) {
                            Text(parsedLabel.displayText, style = MaterialTheme.typography.bodyMedium, color = tokens.fg, modifier = Modifier.weight(1f, fill = false))
                            if (isRecommended) {
                                Text(
                                    text = "추천",
                                    style = MaterialTheme.typography.labelSmall,
                                    color = tokens.fg2,
                                    modifier = Modifier
                                        .background(tokens.sel, RoundedCornerShape(AgentFlowRadius.xs))
                                        .padding(horizontal = AgentFlowSpacing.s1_5u, vertical = AgentFlowSpacing.s0_5u),
                                )
                            }
                        }
                        if (option.subtitle.isNotBlank()) {
                            Text(
                                text = option.subtitle,
                                style = MaterialTheme.typography.labelMedium,
                                color = tokens.fg3,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                    if (selected && !node.multiple) Icon(DsIcons.Check, "선택됨", tint = tokens.fg, modifier = Modifier.size(16.dp))
                }
            }
        }
        ComposedType.TEXT_FIELD -> {
            LaunchedEffect(node.key) {
                if (node.key !in scope.values) scope.values[node.key] = node.value
            }
            GenUiFormFields(
                fields = persistentListOf(GenUiFormField(node.key, node.text, node.value, node.placeholder)),
                values = scope.values,
                enabled = scope.enabled,
            )
        }
        ComposedType.CHECKBOX -> Row(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = TOUCH)
                .clickable(enabled = scope.enabled, role = Role.Checkbox) {
                    scope.values[node.key] = (scope.value(node) != "true").toString()
                }
                .testTag("composed_check_${node.id}"),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            DsCheckbox(checked = scope.value(node) == "true", enabled = scope.enabled)
            Text(node.text, style = MaterialTheme.typography.bodyMedium, color = tokens.fg, modifier = Modifier.weight(1f))
        }
        ComposedType.SLIDER -> Column {
            val number = scope.value(node).toFloatOrNull() ?: node.min
            Text("${node.text} ${scope.value(node)}".trim(), style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
            val steps = if (node.step > 0f) (((node.max - node.min) / node.step).roundToInt() - 1).coerceIn(0, 200) else 0
            Slider(
                value = number,
                onValueChange = { raw ->
                    val snapped = if (node.step > 0f) node.min + ((raw - node.min) / node.step).roundToInt() * node.step else raw
                    scope.values[node.key] = if (snapped % 1f == 0f) snapped.toInt().toString() else snapped.toString()
                },
                valueRange = node.min..node.max,
                steps = steps,
                enabled = scope.enabled,
                colors = SliderDefaults.colors(
                    thumbColor = tokens.action,
                    activeTrackColor = tokens.action,
                    inactiveTrackColor = tokens.s3,
                ),
                modifier = Modifier.testTag("composed_slider_${node.id}"),
            )
        }
        ComposedType.DATE_TIME -> DateTimeLine(node, scope)
        ComposedType.BUTTON -> if (scope.lastPage) {
            val active = scope.enabled && !scope.blocked && node.value != "false"
            val send = { scope.onReply?.invoke(scope.card.reply(node, scope.values)); Unit }
            val tag = Modifier.fillMaxWidth().testTag("composed_button_${node.id}")
            if (node == scope.card.buttons.firstOrNull()) {
                PrimaryActionButton(node.text, send, tag, enabled = active)
            } else {
                SecondaryActionButton(node.text, send, tag, enabled = active)
            }
        }
    }
}

@Composable
private fun DateTimeLine(node: ComposedNode, scope: NodeScope) {
    val tokens = AgentFlowTokens.colors
    val context = LocalContext.current
    val value = scope.value(node)
    fun pickTime(date: String) {
        val now = Calendar.getInstance()
        TimePickerDialog(
            context,
            { _, hour, minute ->
                val time = String.format(Locale.US, "%02d:%02d", hour, minute)
                scope.values[node.key] = listOf(date, time).filter { it.isNotEmpty() }.joinToString("T")
            },
            now.get(Calendar.HOUR_OF_DAY),
            now.get(Calendar.MINUTE),
            true,
        ).show()
    }
    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u)) {
        if (node.text.isNotBlank()) Text(node.text, style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
        TapLine(
            value.ifBlank { if (node.showsDate) "날짜 고르기" else "시간 고르기" },
            Modifier.testTag("composed_date_${node.id}"),
            if (!scope.enabled) {
                null
            } else {
                {
                    if (node.showsDate) {
                        val now = Calendar.getInstance()
                        DatePickerDialog(
                            context,
                            { _, year, month, day ->
                                val date = String.format(Locale.US, "%04d-%02d-%02d", year, month + 1, day)
                                scope.values[node.key] = date
                                if (node.showsTime) pickTime(date)
                            },
                            now.get(Calendar.YEAR),
                            now.get(Calendar.MONTH),
                            now.get(Calendar.DAY_OF_MONTH),
                        ).show()
                    } else {
                        pickTime("")
                    }
                }
            },
        )
    }
}

private fun iconFor(name: String) = when (name.lowercase()) {
    "check", "done" -> DsIcons.Check
    "clock", "schedule", "time" -> DsIcons.Recent
    "warning", "alert" -> DsIcons.Warning
    "folder" -> DsIcons.Folder
    "search" -> DsIcons.Search
    "person", "user" -> DsIcons.Person
    "settings" -> DsIcons.Settings
    "close" -> DsIcons.Close
    "add", "plus" -> DsIcons.Plus
    "lock" -> DsIcons.Lock
    else -> DsIcons.Info
}
