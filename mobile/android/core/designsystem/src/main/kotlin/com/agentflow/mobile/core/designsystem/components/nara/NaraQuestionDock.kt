package com.agentflow.mobile.core.designsystem.components.nara

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.waitForUpOrCancellation
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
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
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacySpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowMotion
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
    const val PREVIOUS_ACTION = "이전"
    const val SUBMIT_ACTION = "답변 보내기"
    const val RETRY_ACTION = "답변 다시 보내기"
    const val CHECK_FIRST_ACTION = "먼저 확인하기"
    const val CHECKING_ACTION = "확인 중…"
    const val TYPED_BLOCKS_SELECT = "적은 글을 지우면 고를 수 있어요"
    const val OTHER_ANSWER_LABEL = "기타 답변"
    const val PLACEHOLDER_FREE_TEXT_WITH_OPTIONS = "기타 답변"
    const val PLACEHOLDER_FREE_TEXT_ONLY = "기타 답변"
    const val PLACEHOLDER_SELECT_ONLY = "위에서 골라 주세요"
    const val SINGLE_SELECT_MODE = "하나 선택"
    const val MULTI_SELECT_MODE = "여러 개 선택"
    const val SINGLE_OTHER_HINT = "입력한 답만 사용"
    const val MULTI_OTHER_HINT = "선택에 추가"
    const val CLOSED_NOTICE = "질문이 닫혔어요. 이어서 하려면 대화로 답해 주세요."
    const val SENT_NOTICE = "답변을 보냈습니다. 에이전트가 이어서 진행합니다."
    const val UNKNOWN_OUTCOME_NOTICE = "답이 전달됐는지 확인하지 못했어요. 다시 보내지 말고 먼저 확인해 주세요."
    const val CHECKING_NOTICE = "처리 결과를 확인하는 중이에요. 답을 다시 보내지 않아요."
    const val STILL_OPEN_NOTICE = "확인했어요. 아직 답이 반영되지 않았어요. 내용을 확인한 뒤 다시 보내 주세요."
    const val CHECK_FAILED_NOTICE = "처리 결과를 확인하지 못했어요. 다시 확인해 주세요."
    const val MISSING_OUTCOME_NOTICE = "이 질문을 다시 찾지 못했어요. 새로 고친 뒤 상태를 확인해 주세요."

    fun selectionMode(multiSelect: Boolean): String =
        if (multiSelect) MULTI_SELECT_MODE else SINGLE_SELECT_MODE

    fun otherAnswerHint(multiSelect: Boolean): String =
        if (multiSelect) MULTI_OTHER_HINT else SINGLE_OTHER_HINT

    fun stepHeader(index: Int, total: Int): String =
        if (total <= 1) SINGLE_HEADER else "질문 ${index + 1} / $total"

    fun collapsedLabel(unansweredCount: Int, totalCount: Int): String =
        if (unansweredCount > 0) "질문 ${unansweredCount}개 남음" else "답 ${totalCount}개 고름"

    fun missingQuestionNotice(index: Int): String = "${index + 1}번 질문에 아직 답하지 않았어요"
}

fun formatQuestionSideChatPrompt(state: NaraQuestionDockState, followUpText: String): String {
    val question = state.currentQuestion
    val lines = buildList {
        add("[원래 질문]")
        val title = state.source.title?.trim().orEmpty()
        if (title.isNotEmpty() && title != NaraQuestionDockCopy.SINGLE_HEADER) {
            add(title)
        }
        add(question.prompt)
        if (question.options.isNotEmpty()) {
            add("선택지: ${question.options.joinToString(" / ") { it.label }}")
        }
        add("")
        add("[추가 질문]")
        add(followUpText.trim())
    }
    return lines.joinToString("\n")
}

enum class NaraQuestionCheckFirstState {
    IDLE,
    CHECKING,
    ERROR,
}

@Immutable
data class NaraQuestionOutcomeState(
    val state: NaraQuestionCheckFirstState = NaraQuestionCheckFirstState.IDLE,
    val message: String? = null,
)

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
    outcomeState: NaraQuestionOutcomeState? = null,
    outcomeNoticeMessage: String? = null,
    onCheckOutcome: (() -> Unit)? = null,
    onStop: (() -> Unit)? = null,
    applyNavigationBarsPadding: Boolean = true,
) {
    val tokens = AgentFlowTokens.colors
    val source = state.source
    val question = state.currentQuestion
    val horizontalPad = if (isPhone) NaraQuestionDockMetrics.phoneHorizontalPadding else NaraQuestionDockMetrics.desktopHorizontalPadding

    val unknownOutcome = outcomeState != null
    val isCheckingOutcome = outcomeState?.state == NaraQuestionCheckFirstState.CHECKING
    val controlsEnabled = enabled && !isSending && disabledReason == null
    val editEnabled = controlsEnabled && !unknownOutcome
    val canAdvanceOrSubmit = controlsEnabled && !unknownOutcome && state.canAdvanceOrSubmit && (!offline || !state.isLastQuestion)
    val cardShape = RoundedCornerShape(AgentFlowRadius.xl)
    val keyPrefix = source.requestId ?: source.blockId ?: source.key

    BoxWithConstraints(
        modifier = modifier
            .fillMaxWidth()
            .then(if (applyNavigationBarsPadding) Modifier.navigationBarsPadding() else Modifier)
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
        val resolvedPad = if (isWideFrame) NaraQuestionDockMetrics.desktopHorizontalPadding else horizontalPad
        val inputWellBg = if (tokens.isDark) tokens.sunk else tokens.bg
        val inputShape = RoundedCornerShape(AgentFlowRadius.md)
        var isInputFocused by remember { mutableStateOf(false) }
        val inputFocusRequester = remember { FocusRequester() }
        DisposableEffect(state.safeIndex) {
            onDispose { isInputFocused = false }
        }
        val notice = state.noticeMessage
        val hasOtherText = question.allowFreeText && state.currentTypedText.trim().isNotEmpty()
        val triggerAdvanceOrSubmit = {
            if (!unknownOutcome && canAdvanceOrSubmit) {
                val (nextState, outcome) = state.advanceOrSubmit()
                onStateChange(nextState)
                if (outcome != null && !offline) onSubmit(outcome)
            }
        }

        Column(
            modifier = Modifier
                .widthIn(max = NaraQuestionDockMetrics.composerMaxWidth)
                .fillMaxWidth()
                .heightIn(max = resolvedHeight)
                .clip(cardShape)
                .background(tokens.lift, cardShape)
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
                        .heightIn(min = NaraQuestionDockMetrics.collapsedBarMinHeight)
                        .clickable(role = Role.Button) {
                            onStateChange(state.toggleCollapsed())
                        }
                        .padding(
                            horizontal = resolvedPad,
                            vertical = if (isCompactNow) AgentFlowSpacing.s1u else AgentFlowSpacing.s1_5u,
                        )
                        .semantics {
                            contentDescription = "${NaraQuestionDockCopy.stepHeader(state.safeIndex, state.total)}, ${NaraQuestionDockCopy.selectionMode(question.multiSelect)}, 질문 접기"
                        }
                        .testTag("nara-question-collapse-$keyPrefix"),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
                ) {
                    Text(
                        text = NaraQuestionDockCopy.stepHeader(state.safeIndex, state.total),
                        style = MaterialTheme.typography.labelLarge.copy(fontWeight = FontWeight.SemiBold),
                        color = tokens.fg2,
                        maxLines = 1,
                        modifier = Modifier.testTag("nara-question-header-$keyPrefix"),
                    )
                    Text(
                        text = NaraQuestionDockCopy.selectionMode(question.multiSelect),
                        style = MaterialTheme.typography.labelMedium,
                        color = tokens.fg3,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier
                            .weight(1f)
                            .testTag("nara-question-mode-$keyPrefix"),
                    )
                    Icon(
                        imageVector = DsIcons.ChevronDown,
                        contentDescription = null,
                        tint = tokens.fg3,
                        modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                    )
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
                            bottom = if (isCompactNow) AgentFlowSpacing.s1_5u else AgentFlowSpacing.s2u,
                        )
                        .testTag("nara-question-options-$keyPrefix"),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                ) {
                    val cardTitle = source.title
                    if (!isCompactNow && !cardTitle.isNullOrBlank() && state.safeIndex == 0) {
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
                            enabled = editEnabled,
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

                if (!notice.isNullOrBlank() ||
                    !disabledReason.isNullOrBlank() ||
                    outcomeState != null ||
                    !outcomeNoticeMessage.isNullOrBlank() ||
                    !errorMessage.isNullOrBlank()
                ) {
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(
                                start = resolvedPad,
                                end = resolvedPad,
                                bottom = AgentFlowSpacing.s1_5u,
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
                        if (disabledReason.isNullOrBlank() && outcomeState != null) {
                            val outcomeText = when (outcomeState.state) {
                                NaraQuestionCheckFirstState.CHECKING -> NaraQuestionDockCopy.CHECKING_NOTICE
                                NaraQuestionCheckFirstState.ERROR ->
                                    outcomeState.message?.takeIf { it.isNotBlank() } ?: NaraQuestionDockCopy.CHECK_FAILED_NOTICE
                                NaraQuestionCheckFirstState.IDLE ->
                                    outcomeState.message?.takeIf { it.isNotBlank() } ?: NaraQuestionDockCopy.UNKNOWN_OUTCOME_NOTICE
                            }
                            Text(
                                text = outcomeText,
                                style = MaterialTheme.typography.labelMedium,
                                color = if (outcomeState.state == NaraQuestionCheckFirstState.ERROR) tokens.failed else tokens.fg2,
                                maxLines = if (isCompactNow) 2 else Int.MAX_VALUE,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.testTag("nara-question-outcome-notice-$keyPrefix"),
                            )
                        } else if (disabledReason.isNullOrBlank() && !errorMessage.isNullOrBlank()) {
                            Text(
                                text = errorMessage,
                                style = MaterialTheme.typography.labelMedium,
                                color = tokens.failed,
                                maxLines = if (isCompactNow) 2 else Int.MAX_VALUE,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.testTag("nara-question-error-$keyPrefix"),
                            )
                        } else if (disabledReason.isNullOrBlank() && !outcomeNoticeMessage.isNullOrBlank()) {
                            Text(
                                text = outcomeNoticeMessage,
                                style = MaterialTheme.typography.labelMedium,
                                color = tokens.fg2,
                                maxLines = if (isCompactNow) 2 else Int.MAX_VALUE,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.testTag("nara-question-outcome-notice-$keyPrefix"),
                            )
                        }
                    }
                }

                val isTightLandscape =
                    resolvedHeight <= NaraQuestionDockMetrics.compactLandscapeMaxHeight * 0.6f
                val actionLabel = when {
                    isSending -> "답변 보내는 중"
                    errorMessage != null && state.isLastQuestion -> NaraQuestionDockCopy.RETRY_ACTION
                    else -> state.primaryActionLabel
                }
                val renderInputBox: @Composable (Modifier) -> Unit = { boxModifier ->
                    val inputBorder = when {
                        isInputFocused && editEnabled -> Modifier.border(AgentFlowBorder.focus, tokens.ring, inputShape)
                        !tokens.isDark -> Modifier.border(AgentFlowBorder.hairline, tokens.line2, inputShape)
                        else -> Modifier
                    }
                    Box(
                        modifier = boxModifier
                            .heightIn(min = NaraTouchMetrics.touchTarget)
                            .testTag("nara-question-composer-$keyPrefix")
                            .clip(inputShape)
                            .background(inputWellBg, inputShape)
                            .then(inputBorder)
                            .pointerInput(editEnabled, inputFocusRequester) {
                                if (editEnabled) {
                                    awaitEachGesture {
                                        val down = awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
                                        val up = waitForUpOrCancellation(pass = PointerEventPass.Initial)
                                        if (up != null && (up.position - down.position).getDistance() <= viewConfiguration.touchSlop) {
                                            runCatching { inputFocusRequester.requestFocus() }
                                        }
                                    }
                                }
                            },
                        contentAlignment = Alignment.CenterStart,
                    ) {
                        key(state.safeIndex) {
                            BasicTextField(
                                value = state.currentTypedText,
                                onValueChange = { onStateChange(state.updateTypedText(it)) },
                                enabled = editEnabled,
                                singleLine = false,
                                maxLines = if (isTightLandscape) 1 else if (isCompactNow) 2 else 4,
                                textStyle = MaterialTheme.typography.bodyMedium.copy(
                                    color = if (editEnabled) tokens.fg else tokens.fg4,
                                ),
                                cursorBrush = SolidColor(tokens.fg),
                                keyboardOptions = KeyboardOptions(
                                    imeAction = ImeAction.Default,
                                ),
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .heightIn(min = NaraTouchMetrics.touchTarget)
                                    .focusRequester(inputFocusRequester)
                                    .onFocusChanged { isInputFocused = it.isFocused }
                                    .semantics {
                                        contentDescription = NaraQuestionDockCopy.OTHER_ANSWER_LABEL
                                    }
                                    .testTag(
                                        if (source.via == NaraQuestionVia.RESPOND) {
                                            "session-question-text-$keyPrefix-${question.id}"
                                        } else {
                                            "nara-question-text-$keyPrefix-${question.id}"
                                        },
                                    ),
                                decorationBox = { innerTextField ->
                                    Box(
                                        modifier = Modifier
                                            .fillMaxWidth()
                                            .heightIn(min = NaraTouchMetrics.touchTarget)
                                            .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s2u),
                                        contentAlignment = Alignment.CenterStart,
                                    ) {
                                        if (state.currentTypedText.isEmpty()) {
                                            Text(
                                                text = NaraQuestionDockCopy.PLACEHOLDER_FREE_TEXT_WITH_OPTIONS,
                                                style = MaterialTheme.typography.bodyMedium,
                                                color = tokens.fg4,
                                                maxLines = 1,
                                                overflow = TextOverflow.Ellipsis,
                                            )
                                        }
                                        innerTextField()
                                    }
                                },
                            )
                        }
                    }
                }
                val renderPrevButton: @Composable () -> Unit = {
                    val prevEnabled = controlsEnabled && !unknownOutcome
                    val prevColor = if (prevEnabled) tokens.fg2 else tokens.fg4
                    Row(
                        modifier = Modifier
                            .heightIn(min = NaraQuestionDockMetrics.collapsedBarMinHeight)
                            .clip(RoundedCornerShape(AgentFlowRadius.md))
                            .clickable(enabled = prevEnabled, role = Role.Button) {
                                onStateChange(state.stepBy(-1))
                            }
                            .padding(horizontal = if (isTightLandscape) AgentFlowSpacing.s1_5u else AgentFlowSpacing.s2u)
                            .testTag("nara-question-prev-$keyPrefix"),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                    ) {
                        Icon(
                            imageVector = DsIcons.Chevron,
                            contentDescription = null,
                            tint = prevColor,
                            modifier = Modifier
                                .size(AgentFlowComponentSize.iconSm)
                                .graphicsLayer { rotationZ = 180f },
                        )
                        Text(
                            text = NaraQuestionDockCopy.PREVIOUS_ACTION,
                            style = MaterialTheme.typography.bodyMedium.copy(fontWeight = FontWeight.Medium),
                            color = prevColor,
                            maxLines = 1,
                            softWrap = false,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
                val renderStopButton: @Composable () -> Unit = {
                    Box(
                        modifier = Modifier
                            .size(NaraQuestionDockMetrics.collapsedBarMinHeight)
                            .clip(CircleShape)
                            .background(tokens.s3, CircleShape)
                            .clickable(enabled = controlsEnabled, role = Role.Button, onClick = { onStop?.invoke() })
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
                val renderSubmitButton: @Composable () -> Unit = {
                    NaraQuestionDockActionButton(
                        label = actionLabel,
                        showNextArrow = actionLabel == NaraQuestionDockCopy.NEXT_ACTION,
                        enabled = canAdvanceOrSubmit,
                        onClick = triggerAdvanceOrSubmit,
                        modifier = Modifier.testTag(
                            if (source.via == NaraQuestionVia.RESPOND) {
                                "session-question-submit-$keyPrefix"
                            } else {
                                "nara-question-submit-$keyPrefix"
                            },
                        ),
                        backgroundTestTag = "nara-question-submit-bg-$keyPrefix",
                    )
                }

                val renderCheckFirstButton: @Composable () -> Unit = {
                    NaraQuestionDockActionButton(
                        label = if (isCheckingOutcome) NaraQuestionDockCopy.CHECKING_ACTION else NaraQuestionDockCopy.CHECK_FIRST_ACTION,
                        showNextArrow = false,
                        enabled = onCheckOutcome != null && !isCheckingOutcome,
                        onClick = { onCheckOutcome?.invoke() },
                        modifier = Modifier.testTag("nara-question-check-first-$keyPrefix"),
                        backgroundTestTag = "nara-question-check-first-bg-$keyPrefix",
                    )
                }

                val actionsRow: @Composable () -> Unit = {
                    Row(
                        modifier = if (isTightLandscape && question.allowFreeText) {
                            Modifier.testTag("nara-question-footer-$keyPrefix")
                        } else {
                            Modifier
                                .fillMaxWidth()
                                .testTag("nara-question-footer-$keyPrefix")
                        },
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                    ) {
                        if (state.safeIndex > 0) {
                            renderPrevButton()
                        }
                        if (!(isTightLandscape && question.allowFreeText)) {
                            when {
                                hasOtherText -> Text(
                                    text = NaraQuestionDockCopy.otherAnswerHint(question.multiSelect),
                                    style = MaterialTheme.typography.labelSmall,
                                    color = tokens.fg3,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                    modifier = Modifier.weight(1f),
                                )
                                controlsEnabled && !unknownOutcome && !isSending && !state.canAdvanceOrSubmit -> Text(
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
                                else -> Spacer(Modifier.weight(1f))
                            }
                        }
                        if (unknownOutcome) {
                            renderCheckFirstButton()
                        } else {
                            if (source.via == NaraQuestionVia.RESPOND && onStop != null && !offline) {
                                renderStopButton()
                            }
                            renderSubmitButton()
                        }
                    }
                }

                val sideBySide = isTightLandscape && question.allowFreeText
                val ultraCompact = resolvedHeight <= NaraQuestionDockMetrics.collapsedBarMinHeight * 3.5f
                val dockVerticalPad = when {
                    ultraCompact -> AgentFlowSpacing.zero
                    sideBySide -> AgentFlowSpacing.s0_5u
                    isCompactNow -> AgentFlowSpacing.s1_5u
                    else -> AgentFlowSpacing.s2_5u
                }
                Layout(
                    content = {
                        if (question.allowFreeText) {
                            renderInputBox(Modifier)
                        }
                        actionsRow()
                    },
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(
                            horizontal = resolvedPad,
                            vertical = if (sideBySide) dockVerticalPad else AgentFlowSpacing.zero,
                        ),
                ) { measurables, constraints ->
                    val maxW = constraints.maxWidth
                    if (sideBySide && measurables.size == 2) {
                        val gapPx = AgentFlowSpacing.s2u.roundToPx()
                        val minInputPx = NaraQuestionDockMetrics.minSideBySideInputWidth.roundToPx()
                        val actionsPlaceable = measurables[1].measure(
                            Constraints(minWidth = 0, maxWidth = maxW),
                        )
                        val inputMaxW = (maxW - actionsPlaceable.width - gapPx).coerceAtLeast(0)
                        if (inputMaxW >= minInputPx) {
                            val inputPlaceable = measurables[0].measure(
                                Constraints(minWidth = inputMaxW, maxWidth = inputMaxW),
                            )
                            val rowHeight = maxOf(inputPlaceable.height, actionsPlaceable.height)
                            layout(maxW, rowHeight) {
                                inputPlaceable.placeRelative(0, (rowHeight - inputPlaceable.height) / 2)
                                actionsPlaceable.placeRelative(
                                    maxW - actionsPlaceable.width,
                                    (rowHeight - actionsPlaceable.height) / 2,
                                )
                            }
                        } else {
                            val bottomPadPx = if (ultraCompact) 0 else AgentFlowSpacing.s0_5u.roundToPx()
                            val inputPlaceable = measurables[0].measure(
                                Constraints(minWidth = maxW, maxWidth = maxW),
                            )
                            val totalHeight = inputPlaceable.height + actionsPlaceable.height + bottomPadPx
                            layout(maxW, totalHeight) {
                                inputPlaceable.placeRelative(0, 0)
                                actionsPlaceable.placeRelative(
                                    maxW - actionsPlaceable.width,
                                    inputPlaceable.height + bottomPadPx,
                                )
                            }
                        }
                    } else if (measurables.size == 2) {
                        val bottomPadPx = dockVerticalPad.roundToPx()
                        val inputPlaceable = measurables[0].measure(
                            Constraints(minWidth = maxW, maxWidth = maxW),
                        )
                        val actionsPlaceable = measurables[1].measure(
                            Constraints(minWidth = maxW, maxWidth = maxW),
                        )
                        val totalHeight = inputPlaceable.height + actionsPlaceable.height + bottomPadPx * 2
                        layout(maxW, totalHeight) {
                            inputPlaceable.placeRelative(0, 0)
                            actionsPlaceable.placeRelative(0, inputPlaceable.height + bottomPadPx)
                        }
                    } else {
                        val bottomPadPx = dockVerticalPad.roundToPx()
                        val actionsPlaceable = measurables[0].measure(
                            Constraints(minWidth = maxW, maxWidth = maxW),
                        )
                        val totalHeight = actionsPlaceable.height + bottomPadPx * 2
                        layout(maxW, totalHeight) {
                            actionsPlaceable.placeRelative(0, bottomPadPx)
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun NaraQuestionDockActionButton(
    label: String,
    showNextArrow: Boolean,
    enabled: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    backgroundTestTag: String? = null,
) {
    val tokens = AgentFlowTokens.colors
    val interactionSource = remember { MutableInteractionSource() }
    val pressed by interactionSource.collectIsPressedAsState()
    val focused by interactionSource.collectIsFocusedAsState()
    val scale by animateFloatAsState(
        targetValue = if (enabled && pressed) AgentFlowMotion.PRESS_SCALE else 1f,
        animationSpec = AgentFlowMotion.springSpec(),
        label = "question-dock-action-scale",
    )
    val pillShape = RoundedCornerShape(AgentFlowRadius.xxl)
    val containerColor = if (enabled) tokens.action else tokens.s2
    val contentColor = if (enabled) tokens.actionInk else tokens.fg4
    val horizontalInnerPad = if (showNextArrow) AgentFlowSpacing.s3u else AgentFlowLegacySpacing.dp15
    Box(
        modifier = modifier
            .graphicsLayer {
                scaleX = scale
                scaleY = scale
            }
            .widthIn(min = NaraQuestionDockMetrics.actionTouchMinWidth)
            .heightIn(min = NaraTouchMetrics.touchTarget)
            .clip(pillShape)
            .clickable(
                enabled = enabled,
                interactionSource = interactionSource,
                indication = null,
                role = Role.Button,
                onClick = onClick,
            )
            .padding(
                horizontal = AgentFlowSpacing.s0_5u,
                vertical = AgentFlowSpacing.s1u,
            ),
        contentAlignment = Alignment.Center,
    ) {
        Row(
            modifier = Modifier
                .then(if (backgroundTestTag != null) Modifier.testTag(backgroundTestTag) else Modifier)
                .widthIn(min = NaraQuestionDockMetrics.actionVisualMinWidth)
                .heightIn(min = NaraQuestionDockMetrics.actionVisualMinHeight)
                .clip(pillShape)
                .background(containerColor, pillShape)
                .naraFocusBorder(focused, pillShape)
                .padding(horizontal = horizontalInnerPad, vertical = AgentFlowSpacing.s1_5u),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u, Alignment.CenterHorizontally),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = label,
                style = MaterialTheme.typography.titleMedium,
                color = contentColor,
                textAlign = TextAlign.Center,
                maxLines = 1,
                softWrap = false,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f, fill = false),
            )
            if (showNextArrow) {
                Icon(
                    imageVector = DsIcons.Chevron,
                    contentDescription = null,
                    tint = contentColor,
                    modifier = Modifier.size(AgentFlowSpacing.s3_5u),
                )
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
            .background(if (checked && !dimmed) tokens.s3 else tokens.liftControl.copy(alpha = 0f), rowShape)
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
