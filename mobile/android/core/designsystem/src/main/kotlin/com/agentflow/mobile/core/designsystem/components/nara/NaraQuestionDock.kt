package com.agentflow.mobile.core.designsystem.components.nara

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowOpacity
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.designsystem.theme.NaraQuestionDockMetrics
import com.agentflow.mobile.core.model.NaraQuestionItem
import com.agentflow.mobile.core.model.NaraQuestionOption
import com.agentflow.mobile.core.model.NaraQuestionSource
import com.agentflow.mobile.core.model.NaraQuestionVia

object NaraQuestionDockCopy {
    const val SINGLE_HEADER = "질문"
    const val RECOMMENDED_BADGE = "추천"
    const val NEXT_ACTION = "다음"
    const val SUBMIT_ACTION = "보내기"
    const val RETRY_ACTION = "답변 다시 보내기"
    const val TYPED_BLOCKS_SELECT = "적은 글을 지우면 고를 수 있어요"
    const val PLACEHOLDER_FREE_TEXT_WITH_OPTIONS = "직접 답을 적거나, 비워 두고 고른 항목을 보내세요"
    const val PLACEHOLDER_FREE_TEXT_ONLY = "답을 적어 주세요"
    const val PLACEHOLDER_SELECT_ONLY = "위에서 골라 주세요"
    const val CLOSED_NOTICE = "질문이 닫혔어요. 이어서 하려면 대화로 답해 주세요."
    const val SENT_NOTICE = "답변을 보냈습니다. 에이전트가 이어서 진행합니다."

    fun stepHeader(index: Int, total: Int): String =
        if (total <= 1) SINGLE_HEADER else "질문 ${index + 1} / $total"

    fun collapsedLabel(unansweredCount: Int, totalCount: Int): String =
        if (unansweredCount > 0) "질문 ${unansweredCount}개 남음" else "답 ${totalCount}개 고름"

    fun missingQuestionNotice(index: Int): String = "${index + 1}번 질문에 아직 답하지 않았어요"
}

@Immutable
data class NaraQuestionSubmitOutcome(
    val source: NaraQuestionSource,
    val answersByQuestionId: Map<String, List<String>>,
    val formattedText: String,
    val displayAnswers: List<Pair<String, String>>,
)

@Immutable
data class NaraQuestionDockState(
    val source: NaraQuestionSource,
    val currentIndex: Int = 0,
    val collapsed: Boolean = false,
    val selectedByIndex: Map<Int, List<String>> = emptyMap(),
    val typedByIndex: Map<Int, String> = emptyMap(),
    val noticeMessage: String? = null,
) {
    val total: Int
        get() = source.questions.size

    val safeIndex: Int
        get() = currentIndex.coerceIn(0, (total - 1).coerceAtLeast(0))

    val currentQuestion: NaraQuestionItem
        get() = source.questions[safeIndex]

    val isMultiQuestion: Boolean
        get() = total > 1

    val isLastQuestion: Boolean
        get() = safeIndex >= total - 1

    val currentTypedText: String
        get() = typedByIndex[safeIndex].orEmpty()

    val currentTypedOverridesOptions: Boolean
        get() = !currentQuestion.multiSelect && currentQuestion.allowFreeText && currentTypedText.trim().isNotEmpty()

    val unansweredCount: Int
        get() = source.questions.indices.count { effectiveAnswers(it).isEmpty() }

    val canAdvanceOrSubmit: Boolean
        get() = effectiveAnswers(safeIndex).isNotEmpty()

    val primaryActionLabel: String
        get() = if (isLastQuestion) NaraQuestionDockCopy.SUBMIT_ACTION else NaraQuestionDockCopy.NEXT_ACTION

    fun selectedIds(index: Int = safeIndex): List<String> =
        selectedByIndex[index] ?: source.questions[index].initialSelectedIds

    fun effectiveAnswers(index: Int = safeIndex): List<String> {
        val question = source.questions[index]
        val baseSelected = selectedIds(index)
        val trimmed = if (question.allowFreeText) typedByIndex[index].orEmpty().trim() else ""
        if (trimmed.isEmpty()) return baseSelected
        val matchedId = question.options.firstOrNull { it.label == trimmed }?.id ?: trimmed
        return if (question.multiSelect) {
            (baseSelected + matchedId).distinct()
        } else {
            listOf(matchedId)
        }
    }

    fun formatAnswerText(index: Int): String {
        val question = source.questions[index]
        return effectiveAnswers(index).joinToString(", ") { value ->
            question.options.firstOrNull { it.id == value }?.label ?: value
        }
    }

    fun toggleOption(optionId: String): NaraQuestionDockState {
        val question = currentQuestion
        if (!question.multiSelect && currentTypedText.trim().isNotEmpty() && question.allowFreeText) {
            return copy(noticeMessage = NaraQuestionDockCopy.TYPED_BLOCKS_SELECT)
        }
        val current = selectedIds(safeIndex)
        val updated = if (question.multiSelect) {
            if (optionId in current) current - optionId else current + optionId
        } else {
            listOf(optionId)
        }
        return copy(
            selectedByIndex = selectedByIndex + (safeIndex to updated),
            noticeMessage = null,
        )
    }

    fun updateTypedText(text: String): NaraQuestionDockState {
        if (!currentQuestion.allowFreeText) return this
        return copy(
            typedByIndex = typedByIndex + (safeIndex to text),
            noticeMessage = null,
        )
    }

    fun stepBy(delta: Int): NaraQuestionDockState = copy(
        currentIndex = (safeIndex + delta).coerceIn(0, (total - 1).coerceAtLeast(0)),
        noticeMessage = null,
    )

    fun toggleCollapsed(): NaraQuestionDockState = copy(
        collapsed = !collapsed,
        noticeMessage = null,
    )

    fun firstUnansweredIndex(): Int =
        source.questions.indices.firstOrNull { effectiveAnswers(it).isEmpty() } ?: -1

    fun buildSubmitOutcome(): NaraQuestionSubmitOutcome {
        val answersMap = LinkedHashMap<String, List<String>>()
        val pairs = ArrayList<Pair<String, String>>(total)
        val lines = ArrayList<String>(total + 1)
        source.title?.takeIf { it.isNotBlank() }?.let { lines.add(it) }
        source.questions.forEachIndexed { index, question ->
            val values = effectiveAnswers(index)
            answersMap[question.id] = values
            val display = formatAnswerText(index)
            pairs.add(question.prompt to display)
            lines.add("${question.prompt}: $display")
        }
        return NaraQuestionSubmitOutcome(
            source = source,
            answersByQuestionId = answersMap,
            formattedText = lines.joinToString("\n"),
            displayAnswers = pairs,
        )
    }

    fun advanceOrSubmit(): Pair<NaraQuestionDockState, NaraQuestionSubmitOutcome?> {
        if (!canAdvanceOrSubmit) return this to null
        if (!isLastQuestion) {
            return copy(currentIndex = safeIndex + 1, noticeMessage = null) to null
        }
        val missing = firstUnansweredIndex()
        if (missing >= 0) {
            return copy(
                currentIndex = missing,
                collapsed = false,
                noticeMessage = NaraQuestionDockCopy.missingQuestionNotice(missing),
            ) to null
        }
        return copy(noticeMessage = null) to buildSubmitOutcome()
    }
}

@Composable
fun NaraQuestionDock(
    state: NaraQuestionDockState,
    onStateChange: (NaraQuestionDockState) -> Unit,
    onSubmit: (NaraQuestionSubmitOutcome) -> Unit,
    modifier: Modifier = Modifier,
    availableHeight: Dp = NaraQuestionDockMetrics.defaultAvailableHeight,
    isPhone: Boolean = true,
    enabled: Boolean = true,
    offline: Boolean = false,
    isSending: Boolean = false,
    disabledReason: String? = null,
    errorMessage: String? = null,
    onStop: (() -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    val source = state.source
    val question = state.currentQuestion
    val compactLandscape = availableHeight <= NaraQuestionDockMetrics.compactLandscapeMaxHeight
    val sideMargin = if (isPhone) NaraQuestionDockMetrics.phoneSideMargin else NaraQuestionDockMetrics.desktopSideMargin
    val horizontalPad = if (isPhone) NaraQuestionDockMetrics.phoneHorizontalPadding else NaraQuestionDockMetrics.desktopHorizontalPadding
    val maxOptionsHeight = when {
        compactLandscape -> NaraQuestionDockMetrics.compactLandscapeOptionsMaxHeight
        isPhone -> minOf(
            NaraQuestionDockMetrics.portraitOptionsMaxHeight,
            availableHeight * NaraQuestionDockMetrics.PORTRAIT_HEIGHT_FRACTION,
        )
        else -> minOf(
            NaraQuestionDockMetrics.desktopOptionsMaxHeight,
            availableHeight * NaraQuestionDockMetrics.DESKTOP_HEIGHT_FRACTION,
        )
    }.coerceAtLeast(NaraQuestionDockMetrics.optionMinHeight * 2)

    val controlsEnabled = enabled && !isSending && disabledReason == null
    val canSend = controlsEnabled && !offline && state.canAdvanceOrSubmit
    val cardShape = RoundedCornerShape(
        topStart = AgentFlowRadius.xl,
        topEnd = AgentFlowRadius.xl,
        bottomStart = 0.dp,
        bottomEnd = 0.dp,
    )
    val composerShape = RoundedCornerShape(AgentFlowComponentSize.composerRadius)
    val keyPrefix = source.requestId ?: source.blockId ?: source.key

    BoxWithConstraints(
        modifier = modifier
            .fillMaxWidth()
            .navigationBarsPadding()
            .padding(horizontal = AgentFlowSpacing.s2u)
            .testTag("nara-question-dock-$keyPrefix"),
        contentAlignment = Alignment.BottomCenter,
    ) {
        val boundedHeight = if (constraints.hasBoundedHeight) maxHeight else availableHeight
        val resolvedHeight = minOf(availableHeight, boundedHeight)
        val isCompactNow = resolvedHeight <= NaraQuestionDockMetrics.compactLandscapeMaxHeight
        val maxOptionsHeight = when {
            isCompactNow -> (resolvedHeight * NaraQuestionDockMetrics.PORTRAIT_HEIGHT_FRACTION)
                .coerceAtMost(NaraQuestionDockMetrics.compactLandscapeOptionsMaxHeight)
            isPhone -> minOf(
                NaraQuestionDockMetrics.portraitOptionsMaxHeight,
                resolvedHeight * NaraQuestionDockMetrics.PORTRAIT_HEIGHT_FRACTION,
            )
            else -> minOf(
                NaraQuestionDockMetrics.desktopOptionsMaxHeight,
                resolvedHeight * NaraQuestionDockMetrics.DESKTOP_HEIGHT_FRACTION,
            )
        }.coerceAtLeast(NaraQuestionDockMetrics.optionMinHeight)
        val isWideFrame = maxWidth >= AgentFlowComponentSize.composerMaxWidth
        val resolvedSideMargin = if (isWideFrame) NaraQuestionDockMetrics.desktopSideMargin else sideMargin
        val resolvedPad = if (isWideFrame) NaraQuestionDockMetrics.desktopHorizontalPadding else horizontalPad
        val inputWellBg = if (tokens.isDark) tokens.sunk else tokens.bg
        val overlap = NaraQuestionDockMetrics.composerOverlap
        val notice = state.noticeMessage

        Box(
            modifier = Modifier
                .widthIn(max = NaraQuestionDockMetrics.composerMaxWidth)
                .fillMaxWidth()
                .heightIn(max = resolvedHeight),
        ) {
            Layout(
                content = {
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = resolvedSideMargin)
                            .background(tokens.lift, cardShape)
                            .padding(bottom = overlap)
                            .testTag("nara-question-card-$keyPrefix"),
                    ) {
                        if (state.collapsed) {
                            val label = NaraQuestionDockCopy.collapsedLabel(state.unansweredCount, state.total)
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .heightIn(min = NaraQuestionDockMetrics.collapsedBarMinHeight)
                                    .clickable(role = Role.Button) {
                                        onStateChange(state.toggleCollapsed())
                                    }
                                    .padding(horizontal = resolvedPad, vertical = AgentFlowSpacing.s2u)
                                    .semantics {
                                        contentDescription = "$label, 펼치기"
                                    }
                                    .testTag("nara-question-collapsed-$keyPrefix"),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                            ) {
                                Text(
                                    text = label,
                                    style = MaterialTheme.typography.labelLarge.copy(fontWeight = FontWeight.SemiBold),
                                    color = tokens.fg,
                                    maxLines = 1,
                                )
                                Text(
                                    text = question.prompt,
                                    style = MaterialTheme.typography.bodyMedium,
                                    color = tokens.fg3,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                    modifier = Modifier.weight(1f),
                                )
                                Icon(
                                    imageVector = DsIcons.ChevronUp,
                                    contentDescription = null,
                                    tint = tokens.fg3,
                                    modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                                )
                            }
                        } else {
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(
                                        start = resolvedPad,
                                        end = AgentFlowSpacing.s1_5u,
                                        top = if (isCompactNow) AgentFlowSpacing.s1u else AgentFlowSpacing.s2u,
                                        bottom = if (isCompactNow) AgentFlowSpacing.s0_5u else AgentFlowSpacing.s1u,
                                    ),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Text(
                                    text = NaraQuestionDockCopy.stepHeader(state.safeIndex, state.total),
                                    style = MaterialTheme.typography.labelLarge.copy(fontWeight = FontWeight.SemiBold),
                                    color = tokens.fg2,
                                    modifier = Modifier.testTag("nara-question-header-$keyPrefix"),
                                )
                                Spacer(Modifier.weight(1f))
                                if (state.isMultiQuestion) {
                                    IconButton(
                                        onClick = { onStateChange(state.stepBy(-1)) },
                                        enabled = state.safeIndex > 0,
                                        modifier = Modifier
                                            .size(NaraQuestionDockMetrics.collapsedBarMinHeight)
                                            .testTag("nara-question-prev-$keyPrefix"),
                                    ) {
                                        Icon(
                                            imageVector = DsIcons.Chevron,
                                            contentDescription = "앞 질문",
                                            tint = if (state.safeIndex > 0) tokens.fg2 else tokens.fg4,
                                            modifier = Modifier
                                                .size(AgentFlowComponentSize.iconMd)
                                                .graphicsLayer { rotationZ = 180f },
                                        )
                                    }
                                    IconButton(
                                        onClick = { onStateChange(state.stepBy(1)) },
                                        enabled = state.safeIndex < state.total - 1,
                                        modifier = Modifier
                                            .size(NaraQuestionDockMetrics.collapsedBarMinHeight)
                                            .testTag("nara-question-next-$keyPrefix"),
                                    ) {
                                        Icon(
                                            imageVector = DsIcons.Chevron,
                                            contentDescription = "다음 질문",
                                            tint = if (state.safeIndex < state.total - 1) tokens.fg2 else tokens.fg4,
                                            modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                                        )
                                    }
                                }
                                IconButton(
                                    onClick = { onStateChange(state.toggleCollapsed()) },
                                    modifier = Modifier
                                        .size(NaraQuestionDockMetrics.collapsedBarMinHeight)
                                        .testTag("nara-question-collapse-$keyPrefix"),
                                ) {
                                    Icon(
                                        imageVector = DsIcons.ChevronDown,
                                        contentDescription = "질문 접기",
                                        tint = tokens.fg2,
                                        modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                                    )
                                }
                            }

                            Column(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .weight(1f, fill = false)
                                    .heightIn(max = maxOptionsHeight)
                                    .verticalScroll(rememberScrollState())
                                    .padding(
                                        start = resolvedPad,
                                        end = resolvedPad,
                                        bottom = AgentFlowSpacing.s2u,
                                    )
                                    .testTag("nara-question-options-$keyPrefix"),
                                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                            ) {
                                val cardTitle = source.title
                                if (!isCompactNow && !compactLandscape && !cardTitle.isNullOrBlank() && state.safeIndex == 0) {
                                    Text(
                                        text = cardTitle,
                                        style = MaterialTheme.typography.labelMedium,
                                        color = tokens.fg3,
                                        modifier = Modifier.testTag("nara-question-title-$keyPrefix"),
                                    )
                                }
                                Text(
                                    text = question.prompt,
                                    style = MaterialTheme.typography.titleMedium.copy(fontWeight = FontWeight.SemiBold),
                                    color = tokens.fg,
                                    modifier = Modifier.testTag("nara-question-prompt-$keyPrefix"),
                                )
                                val effectiveSelected = state.effectiveAnswers(state.safeIndex)
                                val dimmedByText = state.currentTypedOverridesOptions
                                question.options.forEach { option ->
                                    NaraQuestionOptionRow(
                                        option = option,
                                        checked = option.id in effectiveSelected,
                                        multiSelect = question.multiSelect,
                                        enabled = controlsEnabled,
                                        dimmed = dimmedByText,
                                        onClick = {
                                            onStateChange(state.toggleOption(option.id))
                                        },
                                        modifier = Modifier.testTag(
                                            if (source.via == NaraQuestionVia.RESPOND) {
                                                "session-question-option-$keyPrefix-${option.id}"
                                            } else {
                                                "nara-question-option-$keyPrefix-${option.id}"
                                            },
                                        ),
                                    )
                                }
                            }
                            if (!notice.isNullOrBlank() || !disabledReason.isNullOrBlank() || !errorMessage.isNullOrBlank()) {
                                Column(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .padding(
                                            start = resolvedPad,
                                            end = resolvedPad,
                                            bottom = AgentFlowSpacing.s2u,
                                        ),
                                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                                ) {
                                    if (!notice.isNullOrBlank()) {
                                        Text(
                                            text = notice,
                                            style = MaterialTheme.typography.labelMedium,
                                            color = tokens.fg3,
                                            maxLines = if (isCompactNow) 2 else Int.MAX_VALUE,
                                            overflow = TextOverflow.Ellipsis,
                                            modifier = Modifier.testTag("nara-question-notice-$keyPrefix"),
                                        )
                                    }
                                    if (!disabledReason.isNullOrBlank()) {
                                        Text(
                                            text = disabledReason,
                                            style = MaterialTheme.typography.labelMedium,
                                            color = tokens.fg3,
                                            maxLines = if (isCompactNow) 2 else Int.MAX_VALUE,
                                            overflow = TextOverflow.Ellipsis,
                                            modifier = Modifier.testTag("nara-question-disabled-$keyPrefix"),
                                        )
                                    }
                                    if (!errorMessage.isNullOrBlank()) {
                                        Text(
                                            text = errorMessage,
                                            style = MaterialTheme.typography.labelMedium,
                                            color = tokens.failed,
                                            maxLines = if (isCompactNow) 2 else Int.MAX_VALUE,
                                            overflow = TextOverflow.Ellipsis,
                                            modifier = Modifier.testTag("nara-question-error-$keyPrefix"),
                                        )
                                    }
                                }
                            }
                        }
                    }

                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clip(composerShape)
                            .background(tokens.lift, composerShape)
                            .padding(
                                horizontal = resolvedPad,
                                vertical = if (isCompactNow) AgentFlowSpacing.s2u else AgentFlowSpacing.s2_5u,
                            )
                            .testTag("nara-question-composer-$keyPrefix"),
                        verticalArrangement = Arrangement.spacedBy(if (isCompactNow) AgentFlowSpacing.s1_5u else AgentFlowSpacing.s2u),
                    ) {
                        val placeholder = when {
                            !question.allowFreeText -> NaraQuestionDockCopy.PLACEHOLDER_SELECT_ONLY
                            question.options.isNotEmpty() -> NaraQuestionDockCopy.PLACEHOLDER_FREE_TEXT_WITH_OPTIONS
                            else -> NaraQuestionDockCopy.PLACEHOLDER_FREE_TEXT_ONLY
                        }
                        val textEnabled = controlsEnabled && question.allowFreeText
                        val triggerAdvanceOrSubmit = {
                            if (canSend) {
                                val (nextState, outcome) = state.advanceOrSubmit()
                                onStateChange(nextState)
                                if (outcome != null) onSubmit(outcome)
                            }
                        }
                        Box(
                            modifier = Modifier
                                .fillMaxWidth()
                                .heightIn(min = NaraQuestionDockMetrics.collapsedBarMinHeight)
                                .clip(RoundedCornerShape(AgentFlowRadius.md))
                                .background(inputWellBg)
                                .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s2u),
                            contentAlignment = Alignment.CenterStart,
                        ) {
                            if (state.currentTypedText.isEmpty()) {
                                Text(
                                    text = placeholder,
                                    style = MaterialTheme.typography.bodyMedium,
                                    color = tokens.fg4,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                            BasicTextField(
                                value = state.currentTypedText,
                                onValueChange = { onStateChange(state.updateTypedText(it)) },
                                enabled = textEnabled,
                                singleLine = true,
                                textStyle = MaterialTheme.typography.bodyMedium.copy(
                                    color = if (textEnabled) tokens.fg else tokens.fg4,
                                ),
                                cursorBrush = SolidColor(tokens.fg),
                                keyboardOptions = KeyboardOptions(
                                    imeAction = if (state.isLastQuestion) ImeAction.Send else ImeAction.Next,
                                ),
                                keyboardActions = KeyboardActions(
                                    onSend = { triggerAdvanceOrSubmit() },
                                    onNext = { triggerAdvanceOrSubmit() },
                                ),
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .testTag(
                                        if (source.via == NaraQuestionVia.RESPOND) {
                                            "session-question-text-$keyPrefix-${question.id}"
                                        } else {
                                            "nara-question-text-$keyPrefix-${question.id}"
                                        },
                                    ),
                            )
                        }
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u, Alignment.End),
                        ) {
                            if (controlsEnabled && !isSending && !state.canAdvanceOrSubmit) {
                                Text(
                                    text = if (state.isMultiQuestion) {
                                        "모든 질문에 답하면 보낼 수 있습니다."
                                    } else {
                                        "답을 고르거나 입력하면 보낼 수 있습니다."
                                    },
                                    style = MaterialTheme.typography.labelSmall,
                                    color = tokens.fg3,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                    modifier = Modifier
                                        .weight(1f)
                                        .testTag("session-question-incomplete-$keyPrefix"),
                                )
                            } else {
                                Spacer(Modifier.weight(1f))
                            }
                            if (source.via == NaraQuestionVia.RESPOND && onStop != null && !offline) {
                                Box(
                                    modifier = Modifier
                                        .size(NaraQuestionDockMetrics.collapsedBarMinHeight)
                                        .clip(CircleShape)
                                        .background(tokens.s3, CircleShape)
                                        .clickable(enabled = controlsEnabled, role = Role.Button, onClick = onStop)
                                        .semantics { contentDescription = "멈추기" }
                                        .testTag("nara-question-stop-$keyPrefix"),
                                    contentAlignment = Alignment.Center,
                                ) {
                                    Icon(
                                        imageVector = DsIcons.Stop,
                                        contentDescription = null,
                                        tint = tokens.fg,
                                        modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                                    )
                                }
                            }
                            val actionLabel = when {
                                isSending -> "답변 보내는 중"
                                errorMessage != null && state.isLastQuestion -> NaraQuestionDockCopy.RETRY_ACTION
                                else -> state.primaryActionLabel
                            }
                            PrimaryActionButton(
                                label = actionLabel,
                                onClick = triggerAdvanceOrSubmit,
                                enabled = canSend,
                                modifier = Modifier.testTag(
                                    if (source.via == NaraQuestionVia.RESPOND) {
                                        "session-question-submit-$keyPrefix"
                                    } else {
                                        "nara-question-submit-$keyPrefix"
                                    },
                                ),
                            )
                        }
                    }
                },
                modifier = Modifier.fillMaxWidth(),
            ) { measurables, constraints ->
                val overlapPx = overlap.roundToPx()
                val composerPlaceable = measurables[1].measure(
                    constraints.copy(minWidth = 0, minHeight = 0),
                )
                val cardMaxHeight = if (constraints.hasBoundedHeight) {
                    (constraints.maxHeight - composerPlaceable.height + overlapPx).coerceAtLeast(0)
                } else {
                    constraints.maxHeight
                }
                val cardPlaceable = measurables[0].measure(
                    constraints.copy(minWidth = 0, minHeight = 0, maxHeight = cardMaxHeight),
                )
                val effectiveOverlap = overlapPx.coerceAtMost(cardPlaceable.height)
                val totalHeight = (cardPlaceable.height + composerPlaceable.height - effectiveOverlap)
                    .coerceAtLeast(composerPlaceable.height)
                val width = maxOf(cardPlaceable.width, composerPlaceable.width)
                    .coerceIn(constraints.minWidth, constraints.maxWidth)
                layout(width, totalHeight) {
                    cardPlaceable.placeRelative(
                        x = (width - cardPlaceable.width) / 2,
                        y = 0,
                    )
                    composerPlaceable.placeRelative(
                        x = (width - composerPlaceable.width) / 2,
                        y = totalHeight - composerPlaceable.height,
                    )
                }
            }
        }
    }
}

@Composable
private fun NaraQuestionOptionRow(
    option: NaraQuestionOption,
    checked: Boolean,
    multiSelect: Boolean,
    enabled: Boolean,
    dimmed: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val rowShape = RoundedCornerShape(AgentFlowRadius.md)
    val interactionSource = remember { MutableInteractionSource() }
    val interaction = if (multiSelect) {
        Modifier.toggleable(
            value = checked,
            enabled = enabled,
            role = Role.Checkbox,
            interactionSource = interactionSource,
            indication = null,
            onValueChange = { onClick() },
        )
    } else {
        Modifier.selectable(
            selected = checked,
            enabled = enabled,
            role = Role.RadioButton,
            interactionSource = interactionSource,
            indication = null,
            onClick = onClick,
        )
    }
    Row(
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = NaraQuestionDockMetrics.optionMinHeight)
            .background(if (checked) tokens.sel else tokens.liftControl.copy(alpha = 0f), rowShape)
            .then(interaction)
            .then(if (dimmed) Modifier.alpha(AgentFlowOpacity.DISABLED) else Modifier)
            .padding(horizontal = AgentFlowSpacing.s2_5u, vertical = AgentFlowSpacing.s2u),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
    ) {
        val indicatorShape = if (multiSelect) RoundedCornerShape(AgentFlowRadius.xs) else CircleShape
        Box(
            modifier = Modifier
                .size(NaraQuestionDockMetrics.indicatorSize)
                .clip(indicatorShape)
                .background(if (checked) tokens.fg else tokens.lift, indicatorShape)
                .border(
                    width = AgentFlowBorder.hairline,
                    color = if (checked) tokens.fg else tokens.fg3,
                    shape = indicatorShape,
                ),
            contentAlignment = Alignment.Center,
        ) {
            if (checked) {
                Icon(
                    imageVector = DsIcons.Check,
                    contentDescription = null,
                    tint = tokens.bg,
                    modifier = Modifier.size(AgentFlowSpacing.s3_5u),
                )
            }
        }
        Column(
            modifier = Modifier.weight(1f),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
            ) {
                Text(
                    text = option.label,
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg,
                    modifier = Modifier.weight(1f, fill = false),
                )
                if (option.recommended) {
                    Text(
                        text = NaraQuestionDockCopy.RECOMMENDED_BADGE,
                        style = MaterialTheme.typography.labelSmall.copy(fontWeight = FontWeight.Medium),
                        color = tokens.fg2,
                        modifier = Modifier
                            .clip(RoundedCornerShape(AgentFlowRadius.xs))
                            .background(tokens.sel)
                            .padding(horizontal = AgentFlowSpacing.s1_5u, vertical = AgentFlowSpacing.s0_5u),
                    )
                }
            }
            val optionDescription = option.description
            if (!optionDescription.isNullOrBlank()) {
                Text(
                    text = optionDescription,
                    style = MaterialTheme.typography.labelMedium,
                    color = tokens.fg3,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

@Composable
fun NaraQuestionAnsweredCard(
    entries: List<Pair<String, String>>,
    modifier: Modifier = Modifier,
    statusNote: String? = null,
    errorMessage: String? = null,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.lg)
    Row(
        modifier = modifier.fillMaxWidth().testTag("nara-question-answered"),
        horizontalArrangement = Arrangement.End,
    ) {
        Column(
            modifier = Modifier
                .widthIn(max = AgentFlowComponentSize.composerPanel)
                .clip(shape)
                .background(tokens.s2, shape)
                .padding(horizontal = AgentFlowSpacing.s3_5u, vertical = AgentFlowSpacing.s2_5u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
            entries.forEach { (prompt, answer) ->
                Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u)) {
                    Text(
                        text = prompt,
                        style = MaterialTheme.typography.labelSmall,
                        color = tokens.fg3,
                    )
                    Text(
                        text = answer,
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg,
                    )
                }
            }
            if (!statusNote.isNullOrBlank()) {
                Text(
                    text = statusNote,
                    style = MaterialTheme.typography.labelSmall,
                    color = tokens.fg3,
                )
            }
            if (!errorMessage.isNullOrBlank()) {
                Text(
                    text = errorMessage,
                    style = MaterialTheme.typography.labelSmall,
                    color = tokens.failed,
                )
            }
        }
    }
}

@Composable
fun NaraQuestionClosedNotice(
    modifier: Modifier = Modifier,
    detail: String? = null,
    errorMessage: String? = null,
) {
    val tokens = AgentFlowTokens.colors
    Column(
        modifier = modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(AgentFlowRadius.md))
            .background(tokens.s1)
            .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s2_5u)
            .testTag("nara-question-closed"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
    ) {
        Text(
            text = detail ?: NaraQuestionDockCopy.CLOSED_NOTICE,
            style = MaterialTheme.typography.bodySmall,
            color = tokens.fg3,
        )
        if (!errorMessage.isNullOrBlank()) {
            Text(
                text = errorMessage,
                style = MaterialTheme.typography.labelSmall,
                color = tokens.failed,
            )
        }
    }
}
