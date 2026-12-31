package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.DsCheckbox
import com.agentflow.mobile.core.designsystem.components.FilterPill
import com.agentflow.mobile.core.designsystem.components.KeyValueRow
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlert
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlertSpec
import com.agentflow.mobile.core.designsystem.components.nara.NaraNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheet
import com.agentflow.mobile.core.designsystem.components.nara.NaraTouchMetrics
import com.agentflow.mobile.core.designsystem.components.nara.clampScrollContentWidthDp
import com.agentflow.mobile.core.designsystem.components.nara.computeTableColumnLayout
import com.agentflow.mobile.core.designsystem.components.nara.computeTotalTableWidth
import com.agentflow.mobile.core.designsystem.components.nara.resolveTableColumnCount
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BotDashboardDecisionItem
import com.agentflow.mobile.core.model.BotDashboardMetric
import com.agentflow.mobile.core.model.BotDashboardSnapshot
import com.agentflow.mobile.core.model.BotDashboardStateKind
import com.agentflow.mobile.core.model.BotMemoryDraft
import com.agentflow.mobile.core.model.BotMemoryNote
import com.agentflow.mobile.core.model.BotPageBlock
import com.agentflow.mobile.core.model.HtmlPreviewNode
import com.agentflow.mobile.core.model.HtmlResultPreview
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.viewmodel.BotParityUiState
import java.math.BigDecimal

private enum class BotParityTab(val label: String) {
    DASHBOARD("대시보드"),
    MEMORY("기억"),
    PAGES("자료"),
    TONE("말투"),
    CHECKLIST("체크리스트"),
}

@Composable
fun BotParitySection(
    state: BotParityUiState,
    onRefresh: () -> Unit,
    onOpenPage: (String) -> Unit,
    onClosePage: () -> Unit,
    onRevokePage: (String) -> Unit,
    onConfirmDashboard: (String) -> Unit,
    onPreviewDashboard: (goal: String, milestoneTitle: String) -> Unit = { _, _ -> },
    onRecordMetric: (metricId: String, label: String, rawValue: String, unit: String) -> Unit = { _, _, _, _ -> },
    onDeleteDashboard: () -> Unit = {},
    onRestoreDashboard: () -> Unit = {},
    onPageExpired: (String) -> Unit = {},
    onRecheckPage: () -> Unit = {},
    onPageVisible: (Boolean) -> Unit = {},
    onEditMemoryDraft: (BotMemoryDraft?) -> Unit,
    onSaveMemoryDraft: () -> Unit,
    onApproveMemory: (BotMemoryNote) -> Unit,
    onForgetMemory: (BotMemoryNote) -> Unit,
    onToggleChecklistItem: (String, Boolean, String?) -> Unit,
    onSelectChecklistBlock: (String) -> Unit = {},
    onConfirmDecision: (BotDashboardDecisionItem) -> Unit = {},
    onRefreshMemory: () -> Unit = {},
    onAdoptLatestMemoryRev: (String) -> Unit = {},
    modifier: Modifier = Modifier,
) {
    var selectedTab by rememberSaveable(state.botId) { mutableStateOf(BotParityTab.DASHBOARD) }
    OpenBotPageVisibility(onPageVisible)
    val tokens = AgentFlowTokens.colors
    Column(
        modifier = modifier.fillMaxWidth().testTag("bot-parity-section"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            SectionLabel("봇 상세")
            TextButton(onClick = onRefresh, enabled = !state.loading) {
                Text(if (state.loading) "불러오는 중" else "새로고침")
            }
        }
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
        ) {
            BotParityTab.entries.forEach { tab ->
                FilterPill(
                    label = tab.label,
                    selected = selectedTab == tab,
                    onClick = { selectedTab = tab },
                )
            }
        }
        state.noticeMessage?.let { msg ->
            NoticeBox("알림", msg)
        }
        when (selectedTab) {
            BotParityTab.DASHBOARD -> BotDashboardCard(
                state = state,
                onPreviewDashboard = onPreviewDashboard,
                onConfirmDashboard = onConfirmDashboard,
                onRecordMetric = onRecordMetric,
                onDeleteDashboard = onDeleteDashboard,
                onRestoreDashboard = onRestoreDashboard,
                onConfirmDecision = onConfirmDecision,
            )
            BotParityTab.MEMORY -> BotMemoryCard(state, onEditMemoryDraft, onApproveMemory, onForgetMemory)
            BotParityTab.PAGES -> BotPagesCard(state, onOpenPage, onRevokePage)
            BotParityTab.TONE -> BotToneCard(state)
            BotParityTab.CHECKLIST -> BotChecklistCard(state, onSelectChecklistBlock, onToggleChecklistItem)
        }
        if (state.selectedPageBundle != null) {
            val bundle = state.selectedPageBundle
            OpenBotPageGuard(bundle.page, onPageExpired, onRecheckPage, bundle.deadline)
            NaraAlert(
                onDismissRequest = onClosePage,
                title = {
                    Text(
                        bundle.page.title.ifBlank { bundle.page.pageId },
                        modifier = Modifier.semantics { heading() },
                    )
                },
                text = {
                    Column(
                        modifier = Modifier.verticalScroll(rememberScrollState()),
                        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                    ) {
                        Text(
                            "형식: ${bundle.sourceKind} · v${bundle.page.currentVersion}",
                            style = MaterialTheme.typography.bodySmall,
                            color = tokens.fg3,
                        )
                        bundle.blocks.forEach { block ->
                            when (block) {
                                is BotPageBlock.Heading -> Text(block.text, style = MaterialTheme.typography.titleSmall)
                                is BotPageBlock.Text -> Text(block.text, style = MaterialTheme.typography.bodyMedium)
                                is BotPageBlock.Metric -> KeyValueRow(block.label, block.value)
                                is BotPageBlock.BulletList -> Column {
                                    block.items.forEach { item -> Text("· $item", style = MaterialTheme.typography.bodyMedium) }
                                }
                                is BotPageBlock.Code -> Text(
                                    block.content,
                                    style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                                )
                                is BotPageBlock.Unsupported -> Text(
                                    "지원하지 않는 블록: ${block.kind}",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = tokens.fg3,
                                )
                            }
                        }
                        val safePreview = bundle.safeTextPreview
                        if (bundle.sourceKind == "html_subset") {
                            HtmlResultCard(
                                pageId = bundle.page.pageId,
                                title = bundle.page.title.ifBlank { bundle.page.pageId },
                                rawSource = safePreview.orEmpty(),
                                htmlPreview = bundle.htmlPreview,
                            )
                        } else if (bundle.blocks.isEmpty() && !safePreview.isNullOrBlank()) {
                            Text(safePreview, style = MaterialTheme.typography.bodySmall)
                        }
                    }
                },
                confirmButton = {
                    TextButton(onClick = onClosePage) { Text("닫기") }
                },
            )
        }
        state.memoryDraft?.let { draft ->
            BotMemoryEditorDialog(
                draft = draft,
                latestNote = draft.noteId?.let { id -> state.memoryNotes.firstOrNull { it.noteId == id } },
                conflict = state.memoryConflict,
                error = state.memoryError,
                saving = state.mutatingMemory,
                writable = state.writable,
                onChange = onEditMemoryDraft,
                onRefreshLatest = onRefreshMemory,
                onAdoptLatestRev = onAdoptLatestMemoryRev,
                onSave = onSaveMemoryDraft,
                onDismiss = { onEditMemoryDraft(null) },
            )
        }
    }
}

@Composable
private fun BotToneCard(state: BotParityUiState) {
    val tokens = AgentFlowTokens.colors
    DsCard(Modifier.testTag("bot-tone-card")) {
        Text("말투 지침", style = MaterialTheme.typography.titleSmall, color = tokens.fg)
        state.toneError?.let { err ->
            NoticeBox("말투 조회 알림", err, tone = NoticeTone.DANGER)
        }
        val tone = state.tone?.tone
        if (tone == null) {
            Text("등록된 말투 파일이 없습니다.", style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
        } else {
            KeyValueRow("파일", tone.fileName)
            KeyValueRow("크기", "${tone.bytes} B")
            Text(
                tone.content,
                style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                color = tokens.fg2,
            )
        }
        NoticeBox(
            title = "모바일 변경 제한",
            body = state.tone?.mutationBlockedReason
                ?: "말투 파일 변경은 데스크톱 소유자 또는 SSH 연결에서만 가능합니다 (owner_approval_required).",
        )
    }
}

@Composable
internal fun HtmlResultCard(
    pageId: String,
    title: String,
    rawSource: String,
    htmlPreview: HtmlResultPreview?,
    modifier: Modifier = Modifier,
) {
    var showRaw by rememberSaveable(pageId) { mutableStateOf(false) }
    var expanded by rememberSaveable(pageId) { mutableStateOf(false) }

    HtmlResultCardBody(
        title = title,
        rawSource = rawSource,
        htmlPreview = htmlPreview,
        showRaw = showRaw,
        isExpanded = false,
        onSelectRaw = { showRaw = it },
        onToggleExpanded = { expanded = true },
        modifier = modifier,
    )

    if (expanded) {
        Dialog(
            onDismissRequest = { expanded = false },
            properties = DialogProperties(usePlatformDefaultWidth = false),
        ) {
            Surface(
                modifier = Modifier
                    .fillMaxSize()
                    .testTag("html-result-expanded-dialog"),
                color = AgentFlowTokens.colors.bg,
            ) {
                Column(
                    modifier = Modifier
                        .fillMaxSize()
                        .statusBarsPadding()
                        .navigationBarsPadding()
                        .verticalScroll(rememberScrollState())
                        .padding(AgentFlowSpacing.s3u),
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    HtmlResultCardBody(
                        title = title,
                        rawSource = rawSource,
                        htmlPreview = htmlPreview,
                        showRaw = showRaw,
                        isExpanded = true,
                        onSelectRaw = { showRaw = it },
                        onToggleExpanded = { expanded = false },
                        modifier = Modifier.widthIn(max = 960.dp),
                    )
                }
            }
        }
    }
}

@Composable
private fun HtmlResultCardBody(
    title: String,
    rawSource: String,
    htmlPreview: HtmlResultPreview?,
    showRaw: Boolean,
    isExpanded: Boolean,
    onSelectRaw: (Boolean) -> Unit,
    onToggleExpanded: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val stripped = htmlPreview?.strippedCount ?: 0
    val truncated = htmlPreview?.truncated == true
    val supported = htmlPreview?.supported == true && htmlPreview.nodes.isNotEmpty()
    val cardShape = RoundedCornerShape(AgentFlowRadius.lg)

    Column(
        modifier = modifier
            .fillMaxWidth()
            .background(tokens.s1, cardShape)
            .border(AgentFlowBorder.hairline, tokens.line, cardShape)
            .testTag(if (isExpanded) "html-result-card-expanded" else "html-result-card"),
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s1u),
        ) {
            Text(
                text = title.ifBlank { "HTML 결과" },
                style = MaterialTheme.typography.titleSmall,
                color = tokens.fg,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
            ) {
                TextButton(
                    onClick = { onSelectRaw(false) },
                    modifier = Modifier
                        .heightIn(min = NaraTouchMetrics.minTouchTarget)
                        .testTag(if (isExpanded) "html-result-expanded-preview" else "html-result-mode-preview"),
                ) {
                    Text(
                        "미리 보기",
                        color = if (!showRaw) tokens.fg else tokens.fg3,
                        fontWeight = if (!showRaw) FontWeight.SemiBold else FontWeight.Normal,
                    )
                }
                TextButton(
                    onClick = { onSelectRaw(true) },
                    modifier = Modifier
                        .heightIn(min = NaraTouchMetrics.minTouchTarget)
                        .testTag(if (isExpanded) "html-result-expanded-raw" else "html-result-mode-raw"),
                ) {
                    Text(
                        "원문",
                        color = if (showRaw) tokens.fg else tokens.fg3,
                        fontWeight = if (showRaw) FontWeight.SemiBold else FontWeight.Normal,
                    )
                }
                TextButton(
                    onClick = onToggleExpanded,
                    modifier = Modifier
                        .heightIn(min = NaraTouchMetrics.minTouchTarget)
                        .testTag(if (isExpanded) "html-result-expanded-close" else "html-result-expand-btn"),
                ) {
                    Text(if (isExpanded) "닫기" else "확대")
                }
            }
        }
        HorizontalDivider(color = tokens.line)
        if (showRaw) {
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .then(
                        if (isExpanded) {
                            Modifier
                        } else {
                            Modifier
                                .heightIn(max = 270.dp)
                                .verticalScroll(rememberScrollState())
                        },
                    )
                    .horizontalScroll(rememberScrollState())
                    .padding(AgentFlowSpacing.s3u)
                    .testTag(if (isExpanded) "html-result-raw-expanded" else "html-result-raw"),
            ) {
                Text(
                    text = rawSource,
                    style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                    color = tokens.fg,
                )
            }
        } else {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(AgentFlowSpacing.s3u)
                    .testTag(if (isExpanded) "html-result-preview-expanded" else "html-result-preview"),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                if (stripped > 0) {
                    NoticeBox(
                        title = "보안 안내",
                        body = "보안상 허용되지 않은 요소 ${stripped}개를 표시에서 제외했어요.",
                        modifier = Modifier.testTag("html-result-stripped-notice"),
                    )
                }
                if (truncated) {
                    NoticeBox(
                        title = "일부 표시",
                        body = "일부만 표시해요. 전체는 원문에서 확인하세요.",
                        modifier = Modifier.testTag("html-result-truncated-notice"),
                    )
                }
                if (supported) {
                    htmlPreview.nodes.forEach { node ->
                        HtmlPreviewNodeView(node)
                    }
                } else {
                    val detail = when (htmlPreview?.unsupportedReason) {
                        "html_too_large" -> "파일 크기가 커서 안전한 미리 보기를 만들지 못했습니다. 원문에서 텍스트로 확인해 주세요."
                        "no_renderable_content" -> "실행 요소나 지원되지 않는 태그를 제외하고 표시할 읽기 전용 내용이 없습니다."
                        else -> "서버가 허용한 읽기 전용 구조가 없어 미리 보기를 표시할 수 없습니다. 원문만 볼 수 있습니다."
                    }
                    NoticeBox(
                        title = "지원하지 않는 HTML 결과입니다",
                        body = detail,
                        tone = NoticeTone.WARN,
                        modifier = Modifier.testTag("html-result-unsupported"),
                    )
                }
            }
        }
    }
}

@Composable
private fun HtmlPreviewNodeView(node: HtmlPreviewNode) {
    val tokens = AgentFlowTokens.colors
    when (node) {
        is HtmlPreviewNode.Heading -> Text(
            text = node.text,
            style = if (node.level <= 2) {
                MaterialTheme.typography.titleMedium
            } else {
                MaterialTheme.typography.titleSmall
            },
            color = tokens.fg,
        )
        is HtmlPreviewNode.Paragraph -> Text(
            text = node.text,
            style = MaterialTheme.typography.bodyMedium,
            color = tokens.fg2,
        )
        is HtmlPreviewNode.Quote -> Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
            Box(
                modifier = Modifier
                    .width(2.dp)
                    .height(20.dp)
                    .background(tokens.line),
            )
            Text(
                text = node.text,
                style = MaterialTheme.typography.bodyMedium,
                color = tokens.fg2,
            )
        }
        is HtmlPreviewNode.Code -> Box(
            modifier = Modifier
                .fillMaxWidth()
                .background(tokens.s2, RoundedCornerShape(AgentFlowRadius.sm))
                .horizontalScroll(rememberScrollState())
                .padding(AgentFlowSpacing.s2u),
        ) {
            Text(
                text = node.text,
                style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                color = tokens.fg,
            )
        }
        is HtmlPreviewNode.ListBlock -> Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u)) {
            node.items.forEachIndexed { idx, item ->
                val marker = if (node.ordered) "${idx + 1}." else "•"
                Text(
                    text = "$marker $item",
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg2,
                )
            }
        }
        is HtmlPreviewNode.Table -> HtmlPreviewTable(node = node)
        HtmlPreviewNode.Divider -> {
            Spacer(modifier = Modifier.height(AgentFlowSpacing.s1u))
            HorizontalDivider(color = tokens.line)
        }
    }
}

@Composable
private fun HtmlPreviewTable(node: HtmlPreviewNode.Table) {
    val tokens = AgentFlowTokens.colors
    val tableShape = RoundedCornerShape(AgentFlowRadius.md)
    val headerStyle = MaterialTheme.typography.labelMedium.copy(fontWeight = FontWeight.SemiBold)
    val firstColStyle = MaterialTheme.typography.bodySmall.copy(fontWeight = FontWeight.Medium)
    val cellStyle = MaterialTheme.typography.bodySmall
    val cellHorizontalPadding = AgentFlowSpacing.s2u
    val minColWidth = AgentFlowSpacing.s9u
    val maxColWidth = AgentFlowSpacing.s9u * 3
    val colCount = resolveTableColumnCount(node.headers.size, 0, node.rows)

    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u)) {
        val caption = node.caption
        if (!caption.isNullOrBlank()) {
            Text(
                text = caption,
                style = MaterialTheme.typography.bodySmall,
                color = tokens.fg3,
            )
        }
        if (colCount == 0) return@Column
        val density = LocalDensity.current
        val cellPaddingTotal = remember(density, cellHorizontalPadding) {
            with(density) { (cellHorizontalPadding.roundToPx() * 2).toDp() }
        }
        val textMeasurer = rememberTextMeasurer()
        val columnWidths = remember(
            node.headers,
            node.rows,
            colCount,
            density,
            textMeasurer,
            headerStyle,
            firstColStyle,
        ) {
            computeTableColumnLayout(
                headers = node.headers,
                rows = node.rows,
                columnCount = colCount,
                minColWidth = minColWidth,
                trailingPadding = cellPaddingTotal,
                maxColWidth = maxColWidth,
                measureHeaderWidth = { text ->
                    with(density) {
                        textMeasurer.measure(text, style = headerStyle, softWrap = false).size.width.toDp()
                    }
                },
                measureCellWidth = { text ->
                    with(density) {
                        textMeasurer.measure(text, style = firstColStyle, softWrap = false).size.width.toDp()
                    }
                },
            ).widths.map { width ->
                with(density) { width.roundToPx().toDp() }
            }
        }
        val naturalTableWidth = remember(columnWidths) {
            computeTotalTableWidth(
                columnWidths = columnWidths,
                columnGap = AgentFlowSpacing.zero,
                horizontalPadding = AgentFlowSpacing.zero,
            )
        }
        val scrollState = rememberScrollState()
        BoxWithConstraints(
            modifier = Modifier
                .fillMaxWidth()
                .clip(tableShape)
                .border(AgentFlowBorder.hairline, tokens.line, tableShape),
        ) {
            val tableWidth = clampScrollContentWidthDp(
                desiredWidth = naturalTableWidth,
                minWidth = maxWidth,
                density = density,
            )
            val displayColumnWidths = remember(columnWidths, tableWidth, density) {
                with(density) {
                    val naturalPx = columnWidths.map { it.roundToPx() }
                    val targetPx = tableWidth.roundToPx()
                    val extraPx = targetPx - naturalPx.sum()
                    if (extraPx <= 0 || naturalPx.isEmpty()) {
                        columnWidths
                    } else {
                        val baseShare = extraPx / naturalPx.size
                        val remainder = extraPx % naturalPx.size
                        naturalPx.mapIndexed { idx, basePx ->
                            (basePx + baseShare + if (idx < remainder) 1 else 0).toDp()
                        }
                    }
                }
            }
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .horizontalScroll(scrollState)
                    .testTag("html-result-table-scroll"),
            ) {
                Column(modifier = Modifier.width(tableWidth)) {
                    if (node.headers.isNotEmpty()) {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .background(tokens.s2)
                                .testTag("html-result-table-header"),
                        ) {
                            (0 until colCount).forEach { colIdx ->
                                Text(
                                    text = node.headers.getOrNull(colIdx).orEmpty(),
                                    style = headerStyle,
                                    color = tokens.fg3,
                                    modifier = Modifier
                                        .width(displayColumnWidths[colIdx])
                                        .padding(horizontal = cellHorizontalPadding, vertical = AgentFlowSpacing.s1u),
                                )
                            }
                        }
                        if (node.rows.isNotEmpty()) {
                            HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
                        }
                    }
                    node.rows.forEachIndexed { rowIdx, row ->
                        Row(modifier = Modifier.fillMaxWidth()) {
                            (0 until colCount).forEach { colIdx ->
                                val isRowHeader = colIdx == 0 && node.headers.isNotEmpty()
                                Text(
                                    text = row.getOrNull(colIdx).orEmpty(),
                                    style = if (isRowHeader) firstColStyle else cellStyle,
                                    color = if (isRowHeader) tokens.fg else tokens.fg2,
                                    modifier = Modifier
                                        .width(displayColumnWidths[colIdx])
                                        .padding(horizontal = cellHorizontalPadding, vertical = AgentFlowSpacing.s1u),
                                )
                            }
                        }
                        if (rowIdx < node.rows.lastIndex) {
                            HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun BotPagesCard(
    state: BotParityUiState,
    onOpenPage: (String) -> Unit,
    onRevokePage: (String) -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    DsCard(Modifier.testTag("bot-pages-card")) {
        Text("봇 자료", style = MaterialTheme.typography.titleSmall, color = tokens.fg)
        state.pagesError?.let { err ->
            NoticeBox("자료 알림", err, tone = NoticeTone.WARN)
        }
        if (state.pages.isEmpty()) {
            Text("등록된 자료가 없습니다.", style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
        } else {
            state.pages.forEach { page ->
                val busy = page.pageId in state.busyPageIds
                val revoked = page.isRevoked
                val expired = page.isExpired(System.currentTimeMillis())
                val statusLabel = when {
                    revoked -> "철회됨"
                    expired -> "만료됨"
                    else -> "v${page.currentVersion}"
                }
                Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u)) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(page.title.ifBlank { page.pageId }, style = MaterialTheme.typography.bodyMedium, color = tokens.fg)
                        StatusPill(
                            text = statusLabel,
                            tone = if (revoked || expired) StatusTone.FAILED else StatusTone.IDLE,
                        )
                    }
                    Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                        TextButton(
                            onClick = { onOpenPage(page.pageId) },
                            enabled = !busy && !revoked && !expired,
                        ) { Text("열기") }
                        if (state.writable && !revoked) {
                            TextButton(
                                onClick = { onRevokePage(page.pageId) },
                                enabled = !busy,
                            ) { Text("철회", color = tokens.fg) }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun BotDashboardCard(
    state: BotParityUiState,
    onPreviewDashboard: (goal: String, milestoneTitle: String) -> Unit,
    onConfirmDashboard: (String) -> Unit,
    onRecordMetric: (metricId: String, label: String, rawValue: String, unit: String) -> Unit,
    onDeleteDashboard: () -> Unit,
    onRestoreDashboard: () -> Unit,
    onConfirmDecision: (BotDashboardDecisionItem) -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    var previewSheetOpen by rememberSaveable(state.botId) { mutableStateOf(false) }
    var metricSheetOpen by rememberSaveable(state.botId) { mutableStateOf(false) }
    var deleteAlertOpen by rememberSaveable(state.botId) { mutableStateOf(false) }
    val blockedReason = state.dashboardMutationBlockedReason
    val canMutate = state.canMutateDashboard && !state.mutatingDashboard

    DsCard(Modifier.testTag("bot-dashboard-card")) {
        Text("봇 대시보드", style = MaterialTheme.typography.titleSmall, color = tokens.fg)
        if (state.dashboardRevoked) {
            NoticeBox("대시보드가 철회됐습니다", "이전 내용은 제거됐습니다.", tone = NoticeTone.DANGER)
            return@DsCard
        }
        blockedReason?.let { reason ->
            NaraNote(
                title = "대시보드 변경 제한",
                reason = reason,
                modifier = Modifier.testTag("bot-dashboard-blocked-note"),
            )
        }
        state.dashboardError?.let { err ->
            NoticeBox("대시보드 알림", err, tone = NoticeTone.WARN)
        }
        when (val dash = state.dashboard) {
            null -> Text("표시할 대시보드 정보가 없습니다.", style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
            is BotDashboardSnapshot.Deleted -> {
                NoticeBox(
                    "삭제된 대시보드",
                    if (dash.canRestore) "복구할 수 있는 상태입니다." else "삭제 상태입니다.",
                    tone = NoticeTone.WARN,
                )
                if (dash.canRestore) {
                    PrimaryActionButton(
                        label = if (state.mutatingDashboard) "복구 중" else "복구하기",
                        onClick = onRestoreDashboard,
                        enabled = canMutate,
                        modifier = Modifier.fillMaxWidth().testTag("bot-dashboard-restore"),
                    )
                }
            }
            is BotDashboardSnapshot.Active -> {
                val canDelete = dash.state != BotDashboardStateKind.EMPTY ||
                    dash.confirmedVersion > 0L ||
                    dash.metrics.isNotEmpty() ||
                    dash.decisionItems.isNotEmpty()
                StatusPill(dash.state.label, StatusTone.IDLE)
                if (dash.stale) {
                    Text("오래된 값이 있어요.", style = MaterialTheme.typography.bodySmall, color = tokens.fg3)
                }
                if (dash.goal.isNotBlank()) KeyValueRow("목표", dash.goal)
                KeyValueRow("기다리는 승인", "${dash.pendingApprovalsCount}건")
                dash.metrics.forEach { metric ->
                    KeyValueRow(metric.label, metric.displayValue)
                }
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                ) {
                    SecondaryActionButton(
                        label = "미리보기 만들기",
                        onClick = { previewSheetOpen = true },
                        enabled = canMutate,
                        modifier = Modifier.testTag("bot-dashboard-open-preview"),
                    )
                    SecondaryActionButton(
                        label = "지표 추가",
                        onClick = { metricSheetOpen = true },
                        enabled = canMutate,
                        modifier = Modifier.testTag("bot-dashboard-open-metric"),
                    )
                    if (canDelete) {
                        TextButton(
                            onClick = { deleteAlertOpen = true },
                            enabled = canMutate,
                            modifier = Modifier.testTag("bot-dashboard-open-delete"),
                        ) { Text("삭제", color = if (canMutate) tokens.fg else tokens.fg3) }
                    }
                }
                val preview = dash.preview
                if (preview != null && state.canMutateDashboard) {
                    PrimaryActionButton(
                        label = if (state.mutatingDashboard) "확정 중" else "대시보드 확정",
                        onClick = { onConfirmDashboard(preview.previewSha256) },
                        enabled = !state.mutatingDashboard,
                        modifier = Modifier.fillMaxWidth().testTag("bot-dashboard-confirm"),
                    )
                }
                if (dash.decisionItems.isNotEmpty()) {
                    Text("정한 일", style = MaterialTheme.typography.labelLarge, color = tokens.fg2)
                    dash.decisionItems.forEach { item ->
                        BotDecisionRow(
                            item = item,
                            canConfirm = state.canMutateDashboard,
                            busy = state.mutatingDashboard,
                            onConfirm = { onConfirmDecision(item) },
                        )
                    }
                }
            }
        }
    }

    val active = state.dashboard as? BotDashboardSnapshot.Active
    if (previewSheetOpen && active != null) {
        val initialGoal = active.preview?.layout?.goal?.ifBlank { active.goal } ?: active.goal
        val initialMilestone = active.preview?.layout?.milestones?.firstOrNull()?.title
            ?: active.milestones.firstOrNull()?.title.orEmpty()
        var goal by rememberSaveable(state.botId, previewSheetOpen) { mutableStateOf(initialGoal) }
        var milestoneTitle by rememberSaveable(state.botId, previewSheetOpen) { mutableStateOf(initialMilestone) }
        NaraSheet(
            title = "대시보드 미리보기",
            sheetId = "bot-dashboard-preview-sheet",
            onDismiss = { previewSheetOpen = false },
            primaryLabel = if (state.mutatingDashboard) "생성 중" else "미리보기 저장",
            primaryEnabled = canMutate && goal.isNotBlank() && milestoneTitle.isNotBlank(),
            onPrimary = {
                onPreviewDashboard(goal.trim(), milestoneTitle.trim())
                previewSheetOpen = false
            },
        ) {
            OutlinedTextField(
                value = goal,
                onValueChange = { goal = it },
                label = { Text("목표") },
                singleLine = true,
                enabled = canMutate,
                modifier = Modifier.fillMaxWidth().testTag("bot-dashboard-goal-input"),
            )
            OutlinedTextField(
                value = milestoneTitle,
                onValueChange = { milestoneTitle = it },
                label = { Text("첫 번째 단계") },
                singleLine = true,
                enabled = canMutate,
                modifier = Modifier.fillMaxWidth().testTag("bot-dashboard-milestone-input"),
            )
            Text(
                "미리보기는 확정하기 전까지 실행 승인으로 쓰이지 않습니다.",
                style = MaterialTheme.typography.bodySmall,
                color = tokens.fg3,
            )
        }
    }

    if (metricSheetOpen && active != null) {
        var metricId by rememberSaveable(state.botId, metricSheetOpen) { mutableStateOf("") }
        var label by rememberSaveable(state.botId, metricSheetOpen) { mutableStateOf("") }
        var rawValue by rememberSaveable(state.botId, metricSheetOpen) { mutableStateOf("") }
        var unit by rememberSaveable(state.botId, metricSheetOpen) { mutableStateOf("") }
        val trimmedValue = rawValue.trim()
        val parsedValue = trimmedValue.toDoubleOrNull()
        val valueValid = trimmedValue.isEmpty() || (parsedValue != null && parsedValue.isFinite())
        NaraSheet(
            title = "지표 추가",
            sheetId = "bot-dashboard-metric-sheet",
            onDismiss = { metricSheetOpen = false },
            primaryLabel = if (state.mutatingDashboard) "저장 중" else "지표 저장",
            primaryEnabled = canMutate && metricId.isNotBlank() && valueValid,
            onPrimary = {
                onRecordMetric(metricId.trim(), label.trim(), trimmedValue, unit.trim())
                metricSheetOpen = false
            },
        ) {
            OutlinedTextField(
                value = metricId,
                onValueChange = { metricId = it },
                label = { Text("지표 ID") },
                singleLine = true,
                enabled = canMutate,
                modifier = Modifier.fillMaxWidth().testTag("bot-dashboard-metric-id-input"),
            )
            OutlinedTextField(
                value = label,
                onValueChange = { label = it },
                label = { Text("표시 이름 (비워 두면 ID 사용)") },
                singleLine = true,
                enabled = canMutate,
                modifier = Modifier.fillMaxWidth().testTag("bot-dashboard-metric-label-input"),
            )
            OutlinedTextField(
                value = rawValue,
                onValueChange = { rawValue = it },
                label = { Text("값 (비워 두면 미확인)") },
                singleLine = true,
                isError = !valueValid,
                enabled = canMutate,
                modifier = Modifier.fillMaxWidth().testTag("bot-dashboard-metric-value-input"),
            )
            if (!valueValid) {
                Text(
                    "숫자로 입력하거나 비워 두세요.",
                    style = MaterialTheme.typography.bodySmall,
                    color = tokens.failed,
                )
            }
            OutlinedTextField(
                value = unit,
                onValueChange = { unit = it },
                label = { Text("단위 (선택)") },
                singleLine = true,
                enabled = canMutate,
                modifier = Modifier.fillMaxWidth().testTag("bot-dashboard-metric-unit-input"),
            )
        }
    }

    if (deleteAlertOpen && active != null) {
        val alertSpec = NaraAlertSpec(
            title = "대시보드를 삭제할까요?",
            body = "삭제한 뒤에도 복구할 수 있습니다.",
            confirmLabel = "삭제",
            cancelLabel = "취소",
            onConfirm = {
                deleteAlertOpen = false
                onDeleteDashboard()
            },
            onDismiss = { deleteAlertOpen = false },
        )
        NaraAlert(
            spec = alertSpec,
            onConfirm = alertSpec.onConfirm,
            onDismiss = alertSpec.onDismiss,
        )
    }
}

private val BotDashboardStateKind.label: String
    get() = when (this) {
        BotDashboardStateKind.EMPTY -> "아직 비어 있음"
        BotDashboardStateKind.PREVIEW -> "미리보기"
        BotDashboardStateKind.CONFIRMED -> "확정"
        BotDashboardStateKind.DELETED -> "삭제됨"
    }

private val BotDashboardMetric.displayValue: String
    get() {
        val known = value?.takeIf { valueState == "known" && it.isFinite() } ?: return "미확인"
        val number = if (known == 0.0) "0" else BigDecimal.valueOf(known).stripTrailingZeros().toPlainString()
        return "$number $unit".trim()
    }

@Composable
private fun BotDecisionRow(
    item: BotDashboardDecisionItem,
    canConfirm: Boolean,
    busy: Boolean,
    onConfirm: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    Row(
        modifier = Modifier.fillMaxWidth().testTag("bot-decision-${item.itemId}"),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(item.title, style = MaterialTheme.typography.bodyMedium, color = tokens.fg)
            if (item.reason.isNotBlank()) {
                Text(item.reason, style = MaterialTheme.typography.bodySmall, color = tokens.fg3)
            }
        }
        when {
            item.status == "resolved" -> StatusPill("확정", StatusTone.DONE)
            item.status == "dismissed" -> StatusPill("닫음", StatusTone.IDLE)
            item.status != "open" -> StatusPill("상태를 알 수 없음", StatusTone.IDLE)
            canConfirm -> SecondaryActionButton(
                label = "확정하기",
                onClick = onConfirm,
                enabled = !busy,
                modifier = Modifier.testTag("bot-decision-confirm-${item.itemId}"),
            )
            else -> StatusPill("정하기 전", StatusTone.NEEDS)
        }
    }
}

@Composable
private fun BotMemoryCard(
    state: BotParityUiState,
    onEditMemoryDraft: (BotMemoryDraft?) -> Unit,
    onApproveMemory: (BotMemoryNote) -> Unit,
    onForgetMemory: (BotMemoryNote) -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    DsCard(Modifier.testTag("bot-memory-card")) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text("봇 기억", style = MaterialTheme.typography.titleSmall, color = tokens.fg)
            if (state.writable) {
                TextButton(
                    onClick = { onEditMemoryDraft(BotMemoryDraft(title = "", body = "")) },
                    enabled = !state.mutatingMemory,
                ) { Text("기억 추가") }
            }
        }
        state.memoryError?.let { err ->
            NoticeBox(
                title = if (state.memoryConflict) "기억이 변경됐습니다" else "기억 알림",
                body = err,
                tone = if (state.memoryConflict) NoticeTone.WARN else NoticeTone.DANGER,
            )
        }
        if (state.memoryNotes.isEmpty()) {
            Text("저장된 기억이 없습니다.", style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
        } else {
            state.memoryNotes.forEach { note ->
                Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u)) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(note.title.ifBlank { note.noteId }, style = MaterialTheme.typography.bodyMedium, color = tokens.fg)
                        StatusPill("${note.status} · r${note.rev}", StatusTone.IDLE)
                    }
                    Text(note.body, style = MaterialTheme.typography.bodySmall, color = tokens.fg2)
                    if (state.writable) {
                        Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                            if (note.status == "active") {
                                TextButton(
                                    onClick = {
                                        onEditMemoryDraft(
                                            BotMemoryDraft(
                                                noteId = note.noteId,
                                                title = note.title,
                                                body = note.body,
                                                pinned = note.pinned,
                                                priority = note.priority,
                                                expiresAt = note.expiresAt,
                                                sourceRef = note.sourceRef,
                                                scopeRef = note.scopeRef,
                                                expectedRev = note.rev,
                                                expectedBodySha256 = note.bodySha256,
                                            ),
                                        )
                                    },
                                    enabled = !state.mutatingMemory,
                                ) { Text("수정") }
                            }
                            if (note.status == "pending" || note.status == "quarantined") {
                                TextButton(
                                    onClick = { onApproveMemory(note) },
                                    enabled = !state.mutatingMemory,
                                ) { Text("승인") }
                            }
                            TextButton(
                                onClick = { onForgetMemory(note) },
                                enabled = !state.mutatingMemory,
                            ) { Text("삭제", color = tokens.fg) }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun BotMemoryEditorDialog(
    draft: BotMemoryDraft,
    latestNote: BotMemoryNote?,
    conflict: Boolean,
    error: String?,
    saving: Boolean,
    writable: Boolean,
    onChange: (BotMemoryDraft) -> Unit,
    onRefreshLatest: () -> Unit,
    onAdoptLatestRev: (String) -> Unit,
    onSave: () -> Unit,
    onDismiss: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    NaraAlert(
        onDismissRequest = { if (!saving) onDismiss() },
        title = {
            Text(
                if (draft.noteId == null) "기억 추가" else "기억 수정",
                modifier = Modifier.semantics { heading() },
            )
        },
        text = {
            Column(
                modifier = Modifier.verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                OutlinedTextField(
                    value = draft.title,
                    onValueChange = { onChange(draft.copy(title = it)) },
                    label = { Text("제목") },
                    singleLine = true,
                    enabled = writable && !saving,
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = draft.body,
                    onValueChange = { onChange(draft.copy(body = it)) },
                    label = { Text("내용") },
                    minLines = 3,
                    enabled = writable && !saving,
                    modifier = Modifier.fillMaxWidth(),
                )
                if (conflict) {
                    NoticeBox(
                        "버전 충돌",
                        "초안을 유지했어요. 최신 내용을 확인한 뒤 다시 저장해 주세요.",
                        tone = NoticeTone.WARN,
                    )
                    if (latestNote != null) {
                        Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u)) {
                            Text(
                                "최신본 (${latestNote.status} · r${latestNote.rev}): ${latestNote.title.ifBlank { latestNote.noteId }}",
                                style = MaterialTheme.typography.labelLarge,
                                color = tokens.fg,
                            )
                            Text(
                                latestNote.body,
                                style = MaterialTheme.typography.bodySmall,
                                color = tokens.fg2,
                            )
                        }
                    } else if (draft.noteId != null) {
                        Text(
                            "최신 목록에서 이 기억을 찾지 못했어요.",
                            style = MaterialTheme.typography.bodySmall,
                            color = tokens.fg3,
                        )
                    }
                    Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                        TextButton(
                            onClick = onRefreshLatest,
                            enabled = !saving,
                            modifier = Modifier.testTag("bot-memory-refresh-latest"),
                        ) { Text("최신본 확인") }
                        if (writable && latestNote != null && latestNote.status == "active" && latestNote.rev != draft.expectedRev) {
                            TextButton(
                                onClick = { onAdoptLatestRev(latestNote.noteId) },
                                enabled = !saving,
                                modifier = Modifier.testTag("bot-memory-adopt-rev"),
                            ) { Text("최신 버전 반영") }
                        }
                    }
                }
                error?.takeIf { !conflict }?.let { err ->
                    NoticeBox("저장 실패", err, tone = NoticeTone.DANGER)
                }
            }
        },
        confirmButton = {
            TextButton(
                onClick = onSave,
                enabled = writable && !saving && draft.title.isNotBlank() && draft.body.isNotBlank(),
            ) { Text(if (saving) "저장 중" else "저장") }
        },
        dismissButton = {
            TextButton(onClick = onDismiss, enabled = !saving) { Text("닫기") }
        },
    )
}

@Composable
internal fun BotChecklistCard(
    state: BotParityUiState,
    onSelectBlock: (String) -> Unit,
    onToggleItem: (String, Boolean, String?) -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    var manualBlockId by rememberSaveable(state.botId) { mutableStateOf(state.checklistBlockId.orEmpty()) }
    DsCard(Modifier.testTag("bot-checklist-card")) {
        Text("결과 체크리스트", style = MaterialTheme.typography.titleSmall, color = tokens.fg)
        if (state.availableChecklistBlockIds.isNotEmpty()) {
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
            ) {
                state.availableChecklistBlockIds.forEach { blockId ->
                    FilterPill(
                        label = blockId,
                        selected = state.checklistBlockId == blockId,
                        onClick = {
                            manualBlockId = blockId
                            onSelectBlock(blockId)
                        },
                    )
                }
            }
        }
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
            OutlinedTextField(
                value = manualBlockId,
                onValueChange = { manualBlockId = it },
                label = { Text("블록 ID") },
                singleLine = true,
                modifier = Modifier.weight(1f).testTag("bot-checklist-block-input"),
            )
            SecondaryActionButton(
                label = "불러오기",
                onClick = { onSelectBlock(manualBlockId) },
                enabled = manualBlockId.isNotBlank(),
                modifier = Modifier.testTag("bot-checklist-load-button"),
            )
        }
        if (state.checklistUnavailable) {
            NoticeBox(
                "기능 비활성",
                "서버 기능 표지 bots.result_checklists가 사용 불가 상태입니다.",
                tone = NoticeTone.WARN,
            )
            return@DsCard
        }
        state.checklistError?.let { err ->
            NoticeBox("체크리스트 알림", err, tone = NoticeTone.WARN)
        }
        val checklist = state.checklist
        if (checklist == null) {
            Text("표시할 체크리스트 블록이 없습니다.", style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
            return@DsCard
        }
        checklist.items.forEach { item ->
            val busy = item.itemId in state.busyChecklistItemIds
            val enabled = state.writable && !busy
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .toggleable(item.checked, enabled = enabled, role = Role.Checkbox) { checked ->
                        onToggleItem(item.itemId, checked, checklist.conversationId)
                    }
                    .heightIn(min = NaraTouchMetrics.touchTarget),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                DsCheckbox(checked = item.checked, enabled = enabled)
                Text(item.itemId, style = MaterialTheme.typography.bodyMedium, color = tokens.fg)
            }
        }
    }
}
