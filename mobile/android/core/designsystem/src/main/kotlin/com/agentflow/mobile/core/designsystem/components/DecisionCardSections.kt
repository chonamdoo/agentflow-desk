package com.agentflow.mobile.core.designsystem.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.Dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.*
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.ImmutableMap
import kotlinx.collections.immutable.persistentMapOf
import kotlinx.collections.immutable.toImmutableList

object DecisionCardDefaults {
    const val TINT_BG_ALPHA = 0.12f
    const val TINT_BORDER_ALPHA = 0.36f
    const val DASH_BORDER_ALPHA = 0.45f

    @Composable
    fun RecommendationBadge(modifier: Modifier = Modifier) {
        val tokens = AgentFlowTokens.colors
        val pillShape = RoundedCornerShape(AgentFlowRadius.pill)
        Text(
            DecisionCardCopy.RECOMMENDATION_BADGE,
            style = MaterialTheme.typography.labelMedium,
            color = tokens.fg,
            modifier = modifier
                .background(tokens.ember.copy(alpha = TINT_BG_ALPHA), pillShape)
                .border(AgentFlowBorder.hairline, tokens.ember.copy(alpha = TINT_BORDER_ALPHA), pillShape)
                .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s1u),
            maxLines = 1,
        )
    }

    @Composable
    fun SplitChoiceBadge(modifier: Modifier = Modifier) {
        StatusPill(DecisionCardCopy.SPLIT_CHOICE_BADGE, StatusTone.NEEDS, modifier)
    }

    @Composable
    fun OptionBadges(isRecommended: Boolean, isSplitChoice: Boolean, modifier: Modifier = Modifier) {
        if (!isRecommended && !isSplitChoice) return
        Row(modifier = modifier, horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u), verticalAlignment = Alignment.CenterVertically) {
            if (isRecommended) RecommendationBadge()
            if (isSplitChoice) SplitChoiceBadge()
        }
    }

    @Composable
    fun DashedPill(text: String, toneColor: Color, modifier: Modifier = Modifier) {
        val pillShape = RoundedCornerShape(AgentFlowRadius.pill)
        Text(
            DecisionEvidenceSanitizer.cleanText(text),
            style = MaterialTheme.typography.labelMedium,
            color = toneColor,
            modifier = modifier
                .clip(pillShape)
                .drawBehind {
                    val dash = AgentFlowSpacing.s1u.toPx()
                    val r = size.height / 2f
                    drawRoundRect(
                        toneColor.copy(alpha = DASH_BORDER_ALPHA),
                        cornerRadius = CornerRadius(r, r),
                        style = Stroke(AgentFlowBorder.hairline.toPx(), pathEffect = PathEffect.dashPathEffect(floatArrayOf(dash, dash), 0f)),
                    )
                }
                .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s1u),
            maxLines = 1,
        )
    }
}

@Composable
private fun BorderedSurfaceColumn(
    bgColor: Color, borderColor: Color, radius: Dp,
    horizontalPadding: Dp, verticalPadding: Dp, spacing: Dp,
    modifier: Modifier = Modifier, onClick: (() -> Unit)? = null,
    content: @Composable ColumnScope.() -> Unit,
) {
    val shape = RoundedCornerShape(radius)
    Column(
        modifier = modifier
            .clip(shape)
            .background(bgColor, shape)
            .border(AgentFlowBorder.hairline, borderColor, shape)
            .then(if (onClick != null) Modifier.clickable(role = Role.Button, onClick = onClick) else Modifier)
            .padding(horizontal = horizontalPadding, vertical = verticalPadding),
        verticalArrangement = Arrangement.spacedBy(spacing),
        content = content,
    )
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun TagFlowRow(modifier: Modifier = Modifier, horizontalSpacing: Dp = AgentFlowSpacing.s2u, content: @Composable FlowRowScope.() -> Unit) {
    FlowRow(
        modifier = modifier,
        horizontalArrangement = Arrangement.spacedBy(horizontalSpacing),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
        itemVerticalAlignment = Alignment.CenterVertically,
        content = content,
    )
}

@Composable
fun DecisionCardEvidenceHeader(modifier: Modifier = Modifier) {
    Text(DecisionCardCopy.EVIDENCE_HEADER_NOTICE, style = MaterialTheme.typography.labelMedium, color = AgentFlowTokens.colors.fg3, modifier = modifier)
}

@Composable
fun DecisionMissingEvidenceRow(modifier: Modifier = Modifier) {
    val tokens = AgentFlowTokens.colors
    BorderedSurfaceColumn(tokens.sunk, tokens.line, AgentFlowRadius.sm, AgentFlowSpacing.s2u, AgentFlowSpacing.s1u, AgentFlowSpacing.s1u, modifier) {
        Text(DecisionCardCopy.MISSING_EVIDENCE_LABEL, style = MaterialTheme.typography.labelMedium, color = tokens.fg3)
    }
}

@Composable
fun DecisionRecommendationBanner(
    recommendation: DecisionRecommendation, optionLabel: String?,
    modifier: Modifier = Modifier, onOpenUrl: ((String) -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    val resolved = remember(optionLabel, recommendation.optionId) {
        DecisionEvidenceSanitizer.cleanText(optionLabel).ifEmpty { DecisionEvidenceSanitizer.cleanText(recommendation.optionId) }.ifEmpty { null }
    }
    val reasonText = remember(recommendation.reason) { DecisionEvidenceSanitizer.cleanText(recommendation.reason) }
    BorderedSurfaceColumn(
        tokens.ember.copy(alpha = DecisionCardDefaults.TINT_BG_ALPHA), tokens.ember.copy(alpha = DecisionCardDefaults.TINT_BORDER_ALPHA),
        AgentFlowRadius.md, AgentFlowSpacing.s3u, AgentFlowSpacing.s3u, AgentFlowSpacing.s2u, modifier,
    ) {
        TagFlowRow {
            DecisionCardDefaults.RecommendationBadge()
            if (resolved != null) Text(resolved, style = MaterialTheme.typography.titleMedium, color = tokens.fg)
        }
        if (reasonText.isNotEmpty()) Text(reasonText, style = MaterialTheme.typography.bodyMedium, color = tokens.fg)
        if (recommendation.evidence.isNotEmpty()) {
            Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u)) {
                recommendation.evidence.forEach { DecisionEvidenceChip(it, Modifier.fillMaxWidth(), onOpenUrl) }
            }
        }
    }
}

@Composable
fun DecisionTriangulationSection(
    triangulation: DecisionTriangulation?,
    modifier: Modifier = Modifier,
    optionLabels: ImmutableMap<String, String> = persistentMapOf(),
) {
    val active = triangulation?.takeIf { it.isRenderable } ?: return
    val outcome = active.parsedOutcome ?: return
    val tokens = AgentFlowTokens.colors
    val borderColor = when (outcome) {
        TriangulationOutcome.AGREE -> tokens.human.copy(alpha = DecisionCardDefaults.TINT_BORDER_ALPHA)
        TriangulationOutcome.SPLIT -> tokens.needs.copy(alpha = DecisionCardDefaults.TINT_BORDER_ALPHA)
        TriangulationOutcome.ABSTAIN -> tokens.line2
    }
    val differingRefs = remember(active) { active.splitDifferingEvidenceRefs }
    val verifiedRefs = remember(active.evidenceCheck) {
        active.evidenceCheck.verified.mapNotNull { DecisionEvidenceSanitizer.cleanText(it).takeIf(String::isNotEmpty) }.toImmutableList()
    }
    val failedRefs = remember(active.evidenceCheck) {
        active.evidenceCheck.failed.mapNotNull { DecisionEvidenceSanitizer.cleanText(it).takeIf(String::isNotEmpty) }.toImmutableList()
    }

    BorderedSurfaceColumn(tokens.s2, borderColor, AgentFlowRadius.md, AgentFlowSpacing.s3u, AgentFlowSpacing.s3u, AgentFlowSpacing.s2u, modifier) {
        TagFlowRow {
            when (outcome) {
                TriangulationOutcome.AGREE -> StatusPill(outcome.labelKo, StatusTone.HUMAN)
                TriangulationOutcome.SPLIT -> StatusPill(outcome.labelKo, StatusTone.NEEDS)
                TriangulationOutcome.ABSTAIN -> DecisionCardDefaults.DashedPill(outcome.labelKo, tokens.fg3)
            }
            active.parsedIndependence?.let { MonoTag(it.labelKo) }
        }
        if (active.votes.isNotEmpty()) {
            Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u)) {
                active.votes.forEach { vote ->
                    val cleanOptId = DecisionEvidenceSanitizer.cleanText(vote.optionId)
                    val chosen = DecisionEvidenceSanitizer.cleanText(optionLabels[cleanOptId]).ifEmpty { cleanOptId }.ifEmpty { null }
                    val voteReason = DecisionEvidenceSanitizer.cleanText(vote.reason)
                    val cleanRefs = vote.evidenceRefs.mapNotNull { DecisionEvidenceSanitizer.cleanText(it).takeIf(String::isNotEmpty) }
                    BorderedSurfaceColumn(tokens.sunk, tokens.line, AgentFlowRadius.sm, AgentFlowSpacing.s2u, AgentFlowSpacing.s1u, AgentFlowSpacing.s1u, Modifier.fillMaxWidth()) {
                        TagFlowRow {
                            MonoTag(vote.sourceLabelKo)
                            if (chosen != null) {
                                Text(chosen, style = MaterialTheme.typography.labelLarge, color = if (outcome == TriangulationOutcome.SPLIT) tokens.accessibleToneTextColor(StatusTone.NEEDS) else tokens.fg)
                            }
                        }
                        if (voteReason.isNotEmpty()) Text(voteReason, style = MaterialTheme.typography.bodyMedium, color = tokens.fg2)
                        if (cleanRefs.isNotEmpty()) {
                            TagFlowRow(horizontalSpacing = AgentFlowSpacing.s1u) {
                                cleanRefs.forEach { ref ->
                                    if (outcome == TriangulationOutcome.SPLIT && ref in differingRefs) StatusPill(ref, StatusTone.NEEDS) else MonoTag(ref)
                                }
                            }
                        }
                    }
                }
            }
        }
        if (verifiedRefs.isNotEmpty() || failedRefs.isNotEmpty()) {
            val summary = DecisionCardCopy.evidenceCheckSummary(verifiedRefs.size, failedRefs.size)
            Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u)) {
                if (summary.isNotEmpty()) Text(summary, style = MaterialTheme.typography.labelMedium, color = tokens.fg3)
                TagFlowRow(horizontalSpacing = AgentFlowSpacing.s1u) {
                    verifiedRefs.forEach { MonoTag(it) }
                    failedRefs.forEach { StatusPill(it, StatusTone.FAILED) }
                }
            }
        }
    }
}

@Composable
fun DecisionOptionCard(
    titleContent: @Composable () -> Unit, claims: DecisionOptionClaims, modifier: Modifier = Modifier,
    emphasized: Boolean = false, onClick: (() -> Unit)? = null,
    supportingContent: (@Composable () -> Unit)? = null, trailingBadgeContent: (@Composable () -> Unit)? = null,
    actionContent: (@Composable () -> Unit)? = null, onOpenUrl: ((String) -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    val borderColor = if (emphasized) tokens.ember.copy(alpha = DecisionCardDefaults.TINT_BORDER_ALPHA) else tokens.line
    BorderedSurfaceColumn(tokens.s2, borderColor, AgentFlowRadius.lg, AgentFlowSpacing.s3u, AgentFlowSpacing.s3u, AgentFlowSpacing.s2u, modifier, onClick) {
        TagFlowRow(Modifier.fillMaxWidth()) {
            titleContent()
            trailingBadgeContent?.invoke()
        }
        supportingContent?.invoke()
        if (!claims.isEmpty) DecisionOptionClaimsBlock(claims, Modifier.fillMaxWidth(), onOpenUrl)
        actionContent?.invoke()
    }
}

@Composable
fun DecisionOptionClaimsBlock(claims: DecisionOptionClaims, modifier: Modifier = Modifier, onOpenUrl: ((String) -> Unit)? = null) {
    if (claims.isEmpty) return
    val tokens = AgentFlowTokens.colors
    Column(modifier = modifier, verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
        if (claims.impact.isNotEmpty()) ClaimGroupSection(DecisionCardCopy.IMPACT_LABEL, "◇", tokens.fg3, claims.impact, onOpenUrl = onOpenUrl)
        if (claims.pros.isNotEmpty()) ClaimGroupSection(DecisionCardCopy.PROS_LABEL, "+", tokens.diffAdd, claims.pros, onOpenUrl = onOpenUrl)
        if (claims.cons.isNotEmpty()) ClaimGroupSection(DecisionCardCopy.CONS_LABEL, "−", tokens.diffDel, claims.cons, onOpenUrl = onOpenUrl)
    }
}

@Composable
private fun ClaimGroupSection(
    label: String, glyph: String, glyphColor: Color, claims: ImmutableList<DecisionEvidenceClaim>,
    modifier: Modifier = Modifier, onOpenUrl: ((String) -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    Column(modifier = modifier, verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u)) {
        Text(label, style = MaterialTheme.typography.labelMedium, color = tokens.fg3)
        claims.forEach { claim ->
            val claimText = DecisionEvidenceSanitizer.cleanText(claim.text)
            Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u)) {
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u), verticalAlignment = Alignment.Top) {
                    Text(glyph, style = MaterialTheme.typography.bodyMedium, color = glyphColor)
                    Text(claimText, style = MaterialTheme.typography.bodyMedium, color = tokens.fg2, modifier = Modifier.weight(1f))
                }
                if (claim.evidence.isNotEmpty()) {
                    Column(Modifier.fillMaxWidth().padding(start = AgentFlowSpacing.s3u), verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u)) {
                        claim.evidence.forEach { DecisionEvidenceChip(it, Modifier.fillMaxWidth(), onOpenUrl) }
                    }
                }
            }
        }
    }
}

@Composable
fun DecisionEvidenceChip(item: DecisionEvidenceItem, modifier: Modifier = Modifier, onOpenUrl: ((String) -> Unit)? = null) {
    val tokens = AgentFlowTokens.colors
    val uriHandler = LocalUriHandler.current
    val safeUrl = remember(item.kind, item.url) { item.safeLinkUrl }
    val primaryLine = remember(item) { DecisionEvidenceSanitizer.formatEvidencePrimaryLine(item) }
    val commandOutput = remember(item.kind, item.output) {
        if (item.parsedKind == DecisionEvidenceKind.COMMAND_OUTPUT) item.output?.let(DecisionEvidenceSanitizer::formatCommandOutputLines).orEmpty() else ""
    }
    val secondaryLinkUrl = remember(item.kind, item.title, safeUrl) {
        if (item.parsedKind == DecisionEvidenceKind.LINK && DecisionEvidenceSanitizer.cleanText(item.title).isNotEmpty()) safeUrl else null
    }
    val clickAction = remember(safeUrl, onOpenUrl, uriHandler) {
        safeUrl?.let { target ->
            { DecisionEvidenceSanitizer.safeExternalUrl(target)?.let { v -> if (onOpenUrl != null) onOpenUrl(v) else runCatching { uriHandler.openUri(v) } }; Unit }
        }
    }
    BorderedSurfaceColumn(tokens.sunk, tokens.line, AgentFlowRadius.sm, AgentFlowSpacing.s2u, AgentFlowSpacing.s1u, AgentFlowSpacing.s1u, modifier, clickAction) {
        TagFlowRow {
            MonoTag(item.chipLabel)
            if (primaryLine.isNotBlank()) {
                val isLink = safeUrl != null
                Text(
                    primaryLine,
                    style = MaterialTheme.typography.labelSmall.copy(
                        fontFamily = if (item.parsedKind == DecisionEvidenceKind.LINK && DecisionEvidenceSanitizer.cleanText(item.title).isNotEmpty()) MaterialTheme.typography.labelMedium.fontFamily else FontFamily.Monospace,
                        textDecoration = if (isLink) TextDecoration.Underline else TextDecoration.None,
                    ),
                    color = if (isLink) tokens.running else tokens.fg2,
                )
            }
        }
        if (secondaryLinkUrl != null) Text(secondaryLinkUrl, style = MaterialTheme.typography.labelSmall.copy(fontFamily = FontFamily.Monospace), color = tokens.running)
        if (commandOutput.isNotEmpty()) Text(commandOutput, style = MaterialTheme.typography.labelSmall.copy(fontFamily = FontFamily.Monospace), color = tokens.fg3)
        val note = DecisionEvidenceSanitizer.cleanText(item.note)
        if (note.isNotEmpty() && item.parsedKind != null) Text(note, style = MaterialTheme.typography.labelMedium, color = tokens.fg3)
    }
}

@Composable
fun DecisionUnverifiedSection(
    unverified: ImmutableList<DecisionUnverifiedItem>,
    modifier: Modifier = Modifier,
    unverifiedOverflow: Int = 0,
    optionLabels: ImmutableMap<String, String> = persistentMapOf(),
    groundingSkipped: Int = 0,
) {
    if (unverified.isEmpty() && unverifiedOverflow <= 0 && groundingSkipped <= 0) return
    val tokens = AgentFlowTokens.colors
    Column(modifier = modifier, verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
        HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
        TagFlowRow(horizontalSpacing = AgentFlowSpacing.s1u) {
            if (unverified.isNotEmpty() || unverifiedOverflow > 0) DecisionCardDefaults.DashedPill(DecisionCardCopy.UNVERIFIED_HEADER, tokens.fg3)
            if (groundingSkipped > 0) Text(DecisionCardCopy.groundingSkippedLabel(groundingSkipped), style = MaterialTheme.typography.labelMedium, color = tokens.fg4)
        }
        unverified.forEach { item ->
            val sourceTag = listOfNotNull(
                item.optionId?.let { id ->
                    val cleanId = DecisionEvidenceSanitizer.cleanText(id)
                    DecisionEvidenceSanitizer.cleanText(optionLabels[cleanId]).ifEmpty { cleanId }.ifEmpty { null }
                },
                item.fieldLabelKo,
            ).joinToString(" · ")
            val lineText = listOfNotNull(DecisionEvidenceSanitizer.cleanText(item.text).takeIf(String::isNotEmpty), item.codeNoteKo).joinToString(" ")
            Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u)) {
                if (sourceTag.isNotEmpty()) TagFlowRow(horizontalSpacing = AgentFlowSpacing.s1u) { MonoTag(sourceTag) }
                if (lineText.isNotBlank()) Text(lineText, style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
            }
        }
        if (unverifiedOverflow > 0) Text(DecisionCardCopy.overflowLabel(unverifiedOverflow), style = MaterialTheme.typography.labelMedium, color = tokens.fg4)
    }
}
