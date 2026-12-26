package com.agentflow.mobile.core.designsystem.components.nara

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowColors
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.core.model.NaraInlineReport
import com.agentflow.mobile.core.model.NaraInlineReportComparisonItem
import com.agentflow.mobile.core.model.NaraInlineReportKpiItem
import com.agentflow.mobile.core.model.NaraInlineReportParser
import com.agentflow.mobile.core.model.NaraInlineReportProgressItem
import com.agentflow.mobile.core.model.NaraInlineReportRole
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.toImmutableList

private const val REPORT_MESSAGE_ID_PREFIX = "genui:"
private const val KPI_GRID_COLUMNS = 2
private const val REPORT_GROUP_MAX_SECTIONS = 4

private fun monochromeSegmentColor(tokens: AgentFlowColors, index: Int): Color = when (index % 6) {
    0 -> tokens.fg
    1 -> tokens.fg2
    2 -> tokens.fg3
    3 -> tokens.line2
    4 -> tokens.fg4
    else -> tokens.s3
}

fun partitionInlineReportBlocks(
    blocks: List<GenUiGateResult>,
): Pair<ImmutableList<GenUiGateResult>, ImmutableList<GenUiGateResult>> {
    val seenReportIds = LinkedHashSet<String>()
    val reportBlocks = mutableListOf<GenUiGateResult>()
    val otherBlocks = mutableListOf<GenUiGateResult>()
    for (block in blocks) {
        val presentation = when (block) {
            is GenUiGateResult.Allowed -> block.presentation
            is GenUiGateResult.DegradedToProse -> block.presentation
        }
        if (NaraInlineReportParser.isReportPresentation(presentation)) {
            val dedupeKey = when (block) {
                is GenUiGateResult.Allowed -> block.blockId
                is GenUiGateResult.DegradedToProse -> block.id.removePrefix(REPORT_MESSAGE_ID_PREFIX)
            }
            if (seenReportIds.add(dedupeKey)) {
                reportBlocks.add(block)
            }
        } else {
            otherBlocks.add(block)
        }
    }
    return reportBlocks.toImmutableList() to otherBlocks.toImmutableList()
}

private fun hasRenderableContent(block: GenUiGateResult): Boolean = when (block) {
    is GenUiGateResult.DegradedToProse -> block.plainText.isNotBlank()
    is GenUiGateResult.Allowed -> {
        val isV1 = block.presentation == NaraInlineReportParser.PRESENTATION_V1
        if (isV1 && block.inlineReport != null) {
            true
        } else {
            block.payload.tableHeaders.isNotEmpty() ||
                block.payload.tableRows.isNotEmpty() ||
                block.payload.fallbackText.isNotBlank()
        }
    }
}

@Composable
fun NaraInlineReportGroup(
    blocks: ImmutableList<GenUiGateResult>,
    modifier: Modifier = Modifier,
) {
    val visibleBlocks = blocks.filter(::hasRenderableContent).take(REPORT_GROUP_MAX_SECTIONS)
    if (visibleBlocks.isEmpty()) return
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.lg)
    Column(
        modifier = modifier
            .fillMaxWidth()
            .clip(shape)
            .background(tokens.s1, shape)
            .border(AgentFlowBorder.hairline, tokens.line, shape)
            .padding(AgentFlowSpacing.s3_5u)
            .testTag("nara-inline-report-group"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3_5u),
    ) {
        visibleBlocks.forEachIndexed { index, block ->
            if (index > 0) {
                HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
            }
            NaraInlineReportSection(block = block)
        }
    }
}

@Composable
private fun NaraInlineReportSection(block: GenUiGateResult) {
    when (block) {
        is GenUiGateResult.DegradedToProse -> {
            ReportFallbackTextSection(
                title = "보고서",
                plainText = block.plainText,
            )
        }
        is GenUiGateResult.Allowed -> {
            val report = block.inlineReport
            val isV1 = block.presentation == NaraInlineReportParser.PRESENTATION_V1
            if (isV1 && report != null) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("nara-inline-report-${report.role.wireValue}"),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
                ) {
                    ReportSectionHeader(
                        title = block.title,
                        roleLabel = report.role.labelKo,
                        asOf = report.asOf,
                    )
                    when (report) {
                        is NaraInlineReport.Kpi -> ReportKpiGrid(items = report.items)
                        is NaraInlineReport.Comparison -> ReportComparisonList(
                            unit = report.unit,
                            items = report.items,
                        )
                        is NaraInlineReport.Progress -> ReportProgressSection(items = report.items)
                        is NaraInlineReport.Table -> ReportScrollableTable(
                            headers = block.payload.tableHeaders,
                            rows = block.payload.tableRows,
                        )
                    }
                    ReportSourceFooter(source = report.source)
                }
            } else {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("nara-inline-report-fallback"),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
                ) {
                    ReportSectionHeader(
                        title = block.title.ifBlank { NaraInlineReportRole.TABLE.labelKo },
                        roleLabel = NaraInlineReportRole.TABLE.labelKo,
                        asOf = null,
                    )
                    if (block.payload.tableHeaders.isNotEmpty() || block.payload.tableRows.isNotEmpty()) {
                        ReportScrollableTable(
                            headers = block.payload.tableHeaders,
                            rows = block.payload.tableRows,
                        )
                    } else if (block.payload.fallbackText.isNotBlank()) {
                        Text(
                            text = block.payload.fallbackText,
                            style = MaterialTheme.typography.bodyMedium,
                            color = AgentFlowTokens.colors.fg2,
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun ReportFallbackTextSection(
    title: String,
    plainText: String,
) {
    val tokens = AgentFlowTokens.colors
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .testTag("nara-inline-report-fallback"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
    ) {
        ReportSectionHeader(
            title = title,
            roleLabel = NaraInlineReportRole.TABLE.labelKo,
            asOf = null,
        )
        Text(
            text = plainText,
            style = MaterialTheme.typography.bodyMedium,
            color = tokens.fg2,
        )
    }
}

@Composable
private fun ReportSectionHeader(
    title: String,
    roleLabel: String,
    asOf: String?,
) {
    val tokens = AgentFlowTokens.colors
    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u)) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (title.isNotBlank()) {
                Text(
                    text = title,
                    style = MaterialTheme.typography.titleMedium,
                    color = tokens.fg,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
            } else {
                Spacer(modifier = Modifier.weight(1f))
            }
            Text(
                text = roleLabel,
                style = MaterialTheme.typography.labelSmall,
                color = tokens.fg3,
                maxLines = 1,
                modifier = Modifier
                    .clip(RoundedCornerShape(AgentFlowRadius.sm))
                    .background(tokens.s2)
                    .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s0_5u),
            )
        }
        if (!asOf.isNullOrBlank()) {
            val formattedAsOf = remember(asOf) { NaraInlineReportParser.formatAsOf(asOf) }
            Text(
                text = "기준 시각: $formattedAsOf",
                style = MaterialTheme.typography.labelMedium.copy(fontFamily = FontFamily.Monospace),
                color = tokens.fg3,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.testTag("nara-inline-report-asof"),
            )
        }
    }
}

@Composable
private fun ReportSourceFooter(source: String) {
    val tokens = AgentFlowTokens.colors
    Text(
        text = "출처(에이전트 설명): $source",
        style = MaterialTheme.typography.labelMedium,
        color = tokens.fg3,
        maxLines = 2,
        overflow = TextOverflow.Ellipsis,
        modifier = Modifier.testTag("nara-inline-report-source"),
    )
}

@Composable
private fun ReportKpiGrid(items: ImmutableList<NaraInlineReportKpiItem>) {
    val tokens = AgentFlowTokens.colors
    val cardShape = RoundedCornerShape(AgentFlowRadius.md)
    BoxWithConstraints(modifier = Modifier.fillMaxWidth()) {
        val rows = items.chunked(KPI_GRID_COLUMNS)
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .testTag("nara-inline-report-kpi-grid"),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
            rows.forEach { rowItems ->
                Row(
                    modifier = Modifier.fillMaxWidth().height(IntrinsicSize.Max),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                ) {
                    rowItems.forEach { item ->
                        val comparison = formatKpiComparison(item)
                        val summary = buildString {
                            append(item.label)
                            append(' ')
                            append(NaraInlineReportParser.formatValueWithUnit(item.value, item.unit))
                            if (!comparison.isNullOrBlank()) {
                                append(", ")
                                append(comparison)
                            }
                        }
                        Box(
                            modifier = Modifier
                                .weight(1f)
                                .fillMaxHeight()
                                .clip(cardShape)
                                .background(tokens.s2, cardShape)
                                .border(AgentFlowBorder.hairline, tokens.line, cardShape)
                                .padding(AgentFlowSpacing.s3u)
                                .semantics(mergeDescendants = true) {
                                    contentDescription = summary
                                },
                        ) {
                            NaraNum(
                                label = item.label,
                                value = NaraInlineReportParser.formatNumber(item.value),
                                unit = item.unit,
                                comparison = comparison,
                            )
                        }
                    }
                    if (rowItems.size < KPI_GRID_COLUMNS) {
                        Spacer(modifier = Modifier.weight(1f))
                    }
                }
            }
        }
    }
}

private fun formatKpiComparison(item: NaraInlineReportKpiItem): String? {
    val baseline = item.baseline ?: return null
    val baselineText = "기준 ${NaraInlineReportParser.formatValueWithUnit(baseline, item.unit)}"
    val delta = item.delta ?: return baselineText
    val deltaText = NaraInlineReportParser.formatSignedDelta(delta, item.unit)
    val pct = item.deltaPct
    return if (pct != null && baseline > 0.0) {
        "$baselineText · $deltaText (${NaraInlineReportParser.formatSignedPct(pct)})"
    } else {
        "$baselineText · $deltaText"
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ReportLabelValueRow(
    label: String,
    valueText: String,
    valueColor: Color,
) {
    val tokens = AgentFlowTokens.colors
    FlowRow(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.bodyMedium,
            color = tokens.fg,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
        )
        Text(
            text = valueText,
            style = MaterialTheme.typography.bodyMedium.copy(
                fontFamily = FontFamily.Monospace,
                fontWeight = FontWeight.Medium,
            ),
            color = valueColor,
            maxLines = 1,
            softWrap = false,
        )
    }
}

@Composable
private fun ReportComparisonList(
    unit: String,
    items: ImmutableList<NaraInlineReportComparisonItem>,
) {
    val tokens = AgentFlowTokens.colors
    val barShape = RoundedCornerShape(AgentFlowRadius.xs)
    Column(
        modifier = Modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
    ) {
        items.forEach { item ->
            val clampedBps = NaraInlineReportParser.clampBarBps(item.barBps)
            val fraction = NaraInlineReportParser.barFraction(clampedBps)
            val valueText = NaraInlineReportParser.formatValueWithUnit(item.value, unit)
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .semantics(mergeDescendants = true) {
                        contentDescription = "${item.label} $valueText, 비교 비율 ${clampedBps / 100}%"
                    },
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
            ) {
                ReportLabelValueRow(
                    label = item.label,
                    valueText = valueText,
                    valueColor = tokens.fg,
                )
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(AgentFlowSpacing.s2u)
                        .clip(barShape)
                        .background(tokens.s3),
                ) {
                    if (fraction > 0f) {
                        Box(
                            modifier = Modifier
                                .fillMaxWidth(fraction)
                                .fillMaxHeight()
                                .clip(barShape)
                                .background(tokens.fg2),
                        )
                    }
                    Box(
                        modifier = Modifier
                            .align(Alignment.CenterEnd)
                            .width(AgentFlowBorder.thick)
                            .fillMaxHeight()
                            .background(tokens.line2),
                    )
                }
            }
        }
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            LegendItem(color = tokens.line2, label = "기준선: 최대값 ($unit)")
            LegendItem(color = tokens.fg2, label = "상대 크기")
        }
    }
}

@Composable
private fun ReportProgressSection(items: ImmutableList<NaraInlineReportProgressItem>) {
    val tokens = AgentFlowTokens.colors
    val barShape = RoundedCornerShape(AgentFlowRadius.xs)
    Column(
        modifier = Modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
    ) {
        if (items.size > 1) {
            val totalSum = items.sumOf { it.total.coerceAtLeast(1L) }.coerceAtLeast(1L)
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(AgentFlowSpacing.s2u)
                    .clip(barShape)
                    .background(tokens.s3)
                    .testTag("nara-inline-report-progress-segments"),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowBorder.hairline),
            ) {
                items.forEachIndexed { index, item ->
                    val segWeight = (item.total.toFloat() / totalSum.toFloat()).coerceAtLeast(0.01f)
                    val segFraction = NaraInlineReportParser.barFraction(item.barBps)
                    val segColor = monochromeSegmentColor(tokens, index)
                    Box(
                        modifier = Modifier
                            .weight(segWeight)
                            .fillMaxHeight()
                            .background(tokens.s2),
                    ) {
                        if (segFraction > 0f) {
                            Box(
                                modifier = Modifier
                                    .fillMaxWidth(segFraction)
                                    .fillMaxHeight()
                                    .background(segColor),
                            )
                        }
                    }
                }
            }
            Row(
                modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                items.forEachIndexed { index, item ->
                    LegendItem(color = monochromeSegmentColor(tokens, index), label = item.label)
                }
            }
        }
        items.forEachIndexed { index, item ->
            val clampedBps = NaraInlineReportParser.clampBarBps(item.barBps)
            val fraction = NaraInlineReportParser.barFraction(clampedBps)
            val fillColor = if (items.size > 1) monochromeSegmentColor(tokens, index) else tokens.fg2
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .semantics(mergeDescendants = true) {
                        contentDescription = "${item.label} ${item.display}"
                    },
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
            ) {
                ReportLabelValueRow(
                    label = item.label,
                    valueText = item.display,
                    valueColor = tokens.fg2,
                )
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(AgentFlowSpacing.s1_5u)
                        .clip(barShape)
                        .background(tokens.s3),
                ) {
                    if (fraction > 0f) {
                        Box(
                            modifier = Modifier
                                .fillMaxWidth(fraction)
                                .fillMaxHeight()
                                .clip(barShape)
                                .background(fillColor),
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun LegendItem(color: Color, label: String) {
    val tokens = AgentFlowTokens.colors
    Row(
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            modifier = Modifier
                .size(AgentFlowSpacing.s2u)
                .clip(CircleShape)
                .background(color),
        )
        Text(
            text = label,
            style = MaterialTheme.typography.labelMedium,
            color = tokens.fg3,
            maxLines = 1,
        )
    }
}

@Composable
private fun ReportScrollableTable(
    headers: ImmutableList<String>,
    rows: ImmutableList<ImmutableList<String>>,
) {
    val tokens = AgentFlowTokens.colors
    val density = LocalDensity.current
    val textMeasurer = rememberTextMeasurer()
    val headerStyle = MaterialTheme.typography.labelMedium.copy(fontWeight = FontWeight.SemiBold)
    val textCellStyle = MaterialTheme.typography.bodyMedium
    val numericCellStyle = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace)
    val tableShape = RoundedCornerShape(AgentFlowRadius.md)
    val minColWidth = AgentFlowSpacing.s9u + AgentFlowSpacing.s5u
    val maxColWidth = AgentFlowSpacing.s9u * 3
    val colCount = maxOf(headers.size, rows.maxOfOrNull { it.size } ?: 0)
    val numericColumns = remember(headers, rows, colCount) {
        (0 until colCount).map { colIdx ->
            rows.isNotEmpty() && rows.all { row ->
                val cell = row.getOrNull(colIdx).orEmpty()
                cell.isBlank() || NaraInlineReportParser.isNumericCell(cell)
            }
        }
    }
    val columnWidths: List<Dp> = remember(
        headers,
        rows,
        colCount,
        numericColumns,
        density,
        headerStyle,
        textCellStyle,
        numericCellStyle,
    ) {
        (0 until colCount).map { colIdx ->
            var widestPx = 0
            headers.getOrNull(colIdx)?.let { header ->
                val w = textMeasurer.measure(text = header, style = headerStyle, softWrap = false).size.width
                if (w > widestPx) widestPx = w
            }
            val cellStyle = if (numericColumns.getOrNull(colIdx) == true) numericCellStyle else textCellStyle
            rows.forEach { row ->
                row.getOrNull(colIdx)?.let { cell ->
                    val w = textMeasurer.measure(text = cell, style = cellStyle, softWrap = false).size.width
                    if (w > widestPx) widestPx = w
                }
            }
            val measuredDp = with(density) { widestPx.toDp() } + AgentFlowSpacing.s2u
            measuredDp.coerceIn(minColWidth, maxColWidth)
        }
    }
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .clip(tableShape)
            .border(AgentFlowBorder.hairline, tokens.line, tableShape)
            .testTag("nara-inline-report-table-grid"),
    ) {
        Row(modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState())) {
            Column {
                if (headers.isNotEmpty()) {
                    Row(
                        modifier = Modifier
                            .background(tokens.s2)
                            .padding(horizontal = AgentFlowSpacing.s2_5u, vertical = AgentFlowSpacing.s2u),
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        (0 until colCount).forEach { colIdx ->
                            val header = headers.getOrNull(colIdx).orEmpty()
                            Text(
                                text = header,
                                style = headerStyle,
                                color = tokens.fg2,
                                textAlign = if (numericColumns.getOrNull(colIdx) == true) TextAlign.End else TextAlign.Start,
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier
                                    .width(columnWidths[colIdx])
                                    .testTag("nara-inline-report-col-header-$colIdx"),
                            )
                        }
                    }
                    HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
                }
                rows.forEachIndexed { rowIdx, row ->
                    if (rowIdx > 0) {
                        HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
                    }
                    val rowBg = if (rowIdx % 2 == 0) tokens.s1 else tokens.sunk
                    Row(
                        modifier = Modifier
                            .background(rowBg)
                            .padding(horizontal = AgentFlowSpacing.s2_5u, vertical = AgentFlowSpacing.s2u),
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
                        verticalAlignment = Alignment.Top,
                    ) {
                        (0 until colCount).forEach { colIdx ->
                            val cell = row.getOrNull(colIdx).orEmpty()
                            val isNumeric = numericColumns.getOrNull(colIdx) == true
                            Text(
                                text = cell,
                                style = if (isNumeric) numericCellStyle else textCellStyle,
                                color = tokens.fg,
                                textAlign = if (isNumeric) TextAlign.End else TextAlign.Start,
                                modifier = Modifier
                                    .width(columnWidths[colIdx])
                                    .testTag("nara-inline-report-cell-$rowIdx-$colIdx"),
                            )
                        }
                    }
                }
            }
        }
    }
}
