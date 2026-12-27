package com.agentflow.mobile.core.designsystem.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.layout.height
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.snapshots.SnapshotStateMap
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacyRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.BotIdentity
import com.agentflow.mobile.core.model.DecisionEvidenceSanitizer
import com.agentflow.mobile.core.model.GenUiAllowedKind
import com.agentflow.mobile.core.model.GenUiFormField
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.core.model.GenUiLayout
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.toImmutableMap

/** Values of a form block, hoisted so the keyboard-anchored 보내기 bar and a bottom sheet can share them. */
@Composable
fun rememberGenUiFormValues(blockId: String, fields: ImmutableList<GenUiFormField>): SnapshotStateMap<String, String> {
    val draft = remember(blockId) { GenUiFormDraft() }
    return remember(draft, fields) { draft.valuesFor(fields) }
}

private class GenUiFormDraft {
    private var defaults = emptyMap<String, String>()
    private var values = mutableStateMapOf<String, String>()

    fun valuesFor(fields: List<GenUiFormField>): SnapshotStateMap<String, String> {
        val next = mutableStateMapOf<String, String>()
        for (field in fields) {
            val typed = values[field.id]?.takeIf { it != defaults[field.id] }
            next[field.id] = typed ?: field.value
        }
        defaults = fields.associate { it.id to it.value }
        values = next
        return next
    }
}

@Composable
fun GenUiFrame(
    result: GenUiGateResult,
    formValues: SnapshotStateMap<String, String>? = null,
    onOptionSelected: (blockId: String, optionId: String) -> Unit = { _, _ -> },
    onToggleChanged: (blockId: String, toggleId: String, enabled: Boolean) -> Unit = { _, _, _ -> },
    onOpenFormSheet: ((blockId: String) -> Unit)? = null,
    modifier: Modifier = Modifier,
    onOpenUrl: ((String) -> Unit)? = null,
    selectedOptionId: String? = null,
    optionsEnabled: Boolean = true,
    formEnabled: Boolean = true,
    onComposedReply: ((String) -> Unit)? = null,
) {
    when (result) {
        is GenUiGateResult.DegradedToProse -> if (result.reasonKo.isEmpty()) {
            Text(
                text = result.plainText,
                style = MaterialTheme.typography.bodyMedium,
                color = AgentFlowTokens.colors.fg2,
                modifier = modifier.testTag("genui_plain_fallback"),
            )
        } else {
            BotProseCard(
                modifier = modifier,
                headerLabel = "표시할 수 없는 화면을 글로 바꿨습니다 (${result.reasonKo})",
                text = result.plainText,
            )
        }

        is GenUiGateResult.Allowed -> {
            BandedFrame(result.botDisplayName, modifier = modifier) {
                if (result.title.isNotBlank() && (result.kind != GenUiAllowedKind.FORM || result.payload.sessionInput)) {
                    Text(result.title, style = MaterialTheme.typography.titleMedium, color = AgentFlowTokens.colors.fg)
                }
                val composed = result.payload.composed
                if (result.kind == GenUiAllowedKind.COMPOSED && composed != null) {
                    ComposedCardView(result.id, composed, onComposedReply.takeIf { result.isOpen }, onOpenUrl)
                } else {
                    AllowedBody(result, formValues, onOptionSelected, onToggleChanged, onOpenFormSheet, onOpenUrl, selectedOptionId, optionsEnabled, formEnabled)
                }
            }
        }
    }
}

/** The band and the "…봇이 그린 화면" label mark everything a bot drew; app-drawn surfaces never carry them. */
@Composable
fun BandedFrame(
    botName: String,
    modifier: Modifier = Modifier,
    content: @Composable () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.lg)
    val bandColor = tokens.agentHue(BotIdentity.of(botName).hue)
    Row(
        modifier = modifier
            .fillMaxWidth()
            .height(IntrinsicSize.Min)
            .background(tokens.s1, shape)
            .innerTopHighlight(highlightColor = tokens.hl, shape = shape, borderColor = tokens.line),
    ) {
        Box(modifier = Modifier.width(3.dp).fillMaxHeight().background(bandColor))
        Column(
            modifier = Modifier.weight(1f).padding(AgentFlowSpacing.s3_5u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
        ) {
            Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u), verticalAlignment = Alignment.CenterVertically) {
                Icon(DsIcons.Layers, null, tint = tokens.fg3, modifier = Modifier.size(16.dp))
                Text("$botName 봇이 그린 화면", style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
            }
            content()
        }
    }
}

@Composable
fun GenUiFormFields(
    fields: ImmutableList<GenUiFormField>,
    values: SnapshotStateMap<String, String>,
    modifier: Modifier = Modifier,
    lastImeDone: Boolean = true,
    enabled: Boolean = true,
) {
    val tokens = AgentFlowTokens.colors
    val fieldShape = RoundedCornerShape(AgentFlowRadius.md)
    Column(modifier = modifier, verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u)) {
        fields.forEachIndexed { index, field ->
            Text(field.label, style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
            BasicTextField(
                value = values[field.id].orEmpty(),
                onValueChange = { values[field.id] = it },
                enabled = enabled,
                singleLine = true,
                textStyle = MaterialTheme.typography.titleMedium.copy(color = tokens.fg),
                cursorBrush = SolidColor(tokens.fg),
                keyboardOptions = KeyboardOptions(
                    imeAction = if (index == fields.lastIndex && lastImeDone) ImeAction.Done else ImeAction.Next,
                ),
                modifier = Modifier.fillMaxWidth(),
                decorationBox = { inner ->
                    Box(
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = 52.dp)
                            .background(tokens.sunk, fieldShape)
                            .border(AgentFlowBorder.hairline, tokens.line2, fieldShape)
                            .padding(horizontal = AgentFlowSpacing.s4u),
                        contentAlignment = Alignment.CenterStart,
                    ) {
                        if ((values[field.id] ?: "").isEmpty() && field.placeholder.isNotEmpty()) {
                            Text(field.placeholder, style = MaterialTheme.typography.titleMedium, color = tokens.fg4)
                        }
                        inner()
                    }
                },
            )
        }
    }
}

@Composable
private fun AllowedBody(
    result: GenUiGateResult.Allowed,
    formValues: SnapshotStateMap<String, String>?,
    onOptionSelected: (String, String) -> Unit,
    onToggleChanged: (String, String, Boolean) -> Unit,
    onOpenFormSheet: ((String) -> Unit)?,
    onOpenUrl: ((String) -> Unit)?,
    selectedOptionId: String?,
    optionsEnabled: Boolean,
    formEnabled: Boolean,
) {
    val tokens = AgentFlowTokens.colors
    when (result.kind) {
        GenUiAllowedKind.COMPOSED -> Unit
        GenUiAllowedKind.FORM -> {
            val fields = result.payload.fields
            val values = formValues ?: rememberGenUiFormValues(result.id, fields)
            if (result.payload.hasDecisionEvidence) {
                DecisionCardEvidenceHeader(Modifier.fillMaxWidth())
                DecisionTriangulationSection(result.payload.triangulation, Modifier.fillMaxWidth())
                DecisionOptionClaimsBlock(result.payload.blockClaims, Modifier.fillMaxWidth(), onOpenUrl)
            }
            if (onOpenFormSheet != null && GenUiLayout.formPlacement(fields.size) == com.agentflow.mobile.core.model.GenUiFormPlacement.BOTTOM_SHEET) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 64.dp)
                        .background(tokens.s2, RoundedCornerShape(AgentFlowRadius.md))
                        .clickable(role = Role.Button) { onOpenFormSheet(result.id) }
                        .padding(AgentFlowSpacing.s3_5u),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
                ) {
                    Text(result.title.ifBlank { "정보 입력" }, style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                    Text(
                        "${fields.size}개 항목 · ${GenUiLayout.filledCount(fields, values)}개 채움",
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg3,
                    )
                }
            } else {
                GenUiFormFields(fields, values, enabled = formEnabled)
            }
            if (result.payload.unverified.isNotEmpty() || result.payload.unverifiedOverflow > 0 || result.payload.groundingSkipped > 0) {
                DecisionUnverifiedSection(result.payload.unverified, Modifier.fillMaxWidth(), result.payload.unverifiedOverflow, groundingSkipped = result.payload.groundingSkipped)
            }
        }

        GenUiAllowedKind.SELECT_LIST -> {
            val payload = result.payload
            if (payload.hasDecisionEvidence) {
                val optionLabels = remember(payload.options) {
                    payload.options.associate { DecisionEvidenceSanitizer.cleanText(it.id) to DecisionEvidenceSanitizer.cleanText(it.displayName) }.toImmutableMap()
                }
                val rec = payload.recommendation
                val recOptId = rec?.optionId?.let(DecisionEvidenceSanitizer::cleanText)
                val splitOptionIds = remember(payload.triangulation) { payload.triangulation?.splitOptionIds ?: kotlinx.collections.immutable.persistentSetOf() }
                DecisionCardEvidenceHeader(Modifier.fillMaxWidth())
                if (rec != null) DecisionRecommendationBanner(rec, optionLabels[recOptId], Modifier.fillMaxWidth(), onOpenUrl)
                DecisionTriangulationSection(payload.triangulation, Modifier.fillMaxWidth(), optionLabels)
                payload.options.forEach { option ->
                    val cleanOptId = DecisionEvidenceSanitizer.cleanText(option.id)
                    val cleanTitle = DecisionEvidenceSanitizer.cleanText(option.displayName).ifEmpty { cleanOptId }
                    val cleanSub = DecisionEvidenceSanitizer.cleanText(option.subtitle)
                    val isRec = recOptId == cleanOptId
                    val isSplit = cleanOptId in splitOptionIds
                    val onSelectOption = remember(result.id, option.id, onOptionSelected) { { onOptionSelected(result.id, option.id) } }
                    DecisionOptionCard(
                        titleContent = { Text(cleanTitle, style = MaterialTheme.typography.titleMedium, color = tokens.fg) },
                        claims = option.claims,
                        modifier = Modifier.fillMaxWidth().semantics { selected = option.id == selectedOptionId },
                        onClick = if (optionsEnabled) onSelectOption else null,
                        supportingContent = cleanSub.takeIf(String::isNotEmpty)?.let { sub -> { Text(sub, style = MaterialTheme.typography.bodyMedium, color = tokens.fg3) } },
                        trailingBadgeContent = if (isRec || isSplit) { { DecisionCardDefaults.OptionBadges(isRec, isSplit) } } else null,
                        onOpenUrl = onOpenUrl,
                    )
                }
                DecisionOptionClaimsBlock(payload.blockClaims, Modifier.fillMaxWidth(), onOpenUrl)
                DecisionUnverifiedSection(payload.unverified, Modifier.fillMaxWidth(), payload.unverifiedOverflow, optionLabels, payload.groundingSkipped)
                return
            }
            result.payload.options.forEach { option ->
                val isSelected = option.id == selectedOptionId
                val shape = RoundedCornerShape(AgentFlowRadius.md)
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 56.dp)
                        .clip(shape)
                        .background(tokens.s2)
                        .border(if (isSelected) AgentFlowBorder.thick else AgentFlowBorder.hairline, if (isSelected) tokens.edge else tokens.line, shape)
                        .semantics { selected = isSelected }
                        .clickable(enabled = optionsEnabled, role = Role.RadioButton) { onOptionSelected(result.id, option.id) }
                        .padding(AgentFlowSpacing.s3u),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u)) {
                        Text(option.displayName, style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                        if (option.subtitle.isNotBlank()) {
                            Text(option.subtitle, style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
                        }
                    }
                    if (isSelected) Icon(DsIcons.Check, null, tint = tokens.fg, modifier = Modifier.size(20.dp))
                }
            }
        }

        GenUiAllowedKind.PROGRESS_GROUP -> ProgressRows(result)

        GenUiAllowedKind.DATA_TABLE -> {
            if (result.payload.tableHeaders.isNotEmpty()) {
                Row(modifier = Modifier.fillMaxWidth()) {
                    result.payload.tableHeaders.forEach { header ->
                        Text(header, style = MaterialTheme.typography.labelMedium, color = tokens.fg3, modifier = Modifier.weight(1f))
                    }
                }
            }
            result.payload.tableRows.forEach { row ->
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(tokens.sunk, RoundedCornerShape(AgentFlowRadius.sm))
                        .padding(horizontal = AgentFlowSpacing.s2_5u, vertical = AgentFlowSpacing.s2u),
                ) {
                    row.forEach { cell ->
                        Text(cell, style = MaterialTheme.typography.bodyMedium, color = tokens.fg, modifier = Modifier.weight(1f))
                    }
                }
            }
        }

        GenUiAllowedKind.PREVIEW_CARD -> {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(tokens.s2, RoundedCornerShape(AgentFlowRadius.md))
                    .border(AgentFlowBorder.hairline, tokens.line, RoundedCornerShape(AgentFlowRadius.md))
                    .padding(AgentFlowSpacing.s3_5u),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
            ) {
                if (result.payload.previewLive) {
                    Text("실시간 미리보기", style = MaterialTheme.typography.labelMedium, color = tokens.done)
                }
                Text(result.payload.previewTitle.orEmpty(), style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                Text(result.payload.previewSubtitle.orEmpty(), style = MaterialTheme.typography.bodyMedium, color = tokens.fg2)
                result.payload.previewUrl?.let { url ->
                    Text(url, style = MaterialTheme.typography.labelMedium.copy(fontFamily = FontFamily.Monospace), color = tokens.running)
                }
            }
        }

        GenUiAllowedKind.TOGGLE_GROUP -> {
            result.payload.toggles.forEach { toggle ->
                Row(
                    modifier = Modifier.fillMaxWidth().heightIn(min = 56.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(modifier = Modifier.weight(1f)) {
                        Text(toggle.label, style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                        Text(toggle.schedule, style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
                    }
                    DsSwitch(checked = toggle.enabled, onCheckedChange = { onToggleChanged(result.id, toggle.id, it) })
                }
            }
        }
    }
}

/** Name and bar only: narrow screens drop the avatar, the bar still says what is how far along. */
@Composable
private fun ProgressRows(result: GenUiGateResult.Allowed) {
    val tokens = AgentFlowTokens.colors
    result.payload.progressItems.forEach { item ->
        val done = item.fraction >= 1f
        Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u)) {
            Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                Text(item.label, style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                Text(
                    item.detail,
                    style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                    color = tokens.fg3,
                )
            }
            Box(modifier = Modifier.fillMaxWidth().height(4.dp).clip(RoundedCornerShape(AgentFlowLegacyRadius.dp2)).background(tokens.s3)) {
                Box(
                    modifier = Modifier
                        .fillMaxWidth(item.fraction.coerceIn(0f, 1f))
                        .height(4.dp)
                        .background(if (done) tokens.done else tokens.agentHue(AgentHueSlot.SLOT_2)),
                )
            }
        }
    }
}
