package com.agentflow.mobile.ui.components

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ArrowUpward
import androidx.compose.material.icons.rounded.AttachFile
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Image
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.LineHeightStyle
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.agentflow.mobile.core.designsystem.components.innerTopHighlight
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowMotion
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.ChatModelOption
import kotlin.math.abs

data class BorderRingCoverage(
    val matchedColumns: Int,
    val totalColumns: Int,
) {
    val ratio: Float
        get() = if (totalColumns <= 0) 0f else matchedColumns.toFloat() / totalColumns.toFloat()
}

fun measureTopBorderRingCoverage(
    pixels: IntArray,
    width: Int,
    height: Int,
    expectedRingArgb: Int,
    maxChannelDiff: Int = 32,
    maxManhattanDiff: Int = 72,
): BorderRingCoverage {
    if (width <= 0 || height <= 0 || pixels.size < width * height) {
        return BorderRingCoverage(matchedColumns = 0, totalColumns = 0)
    }
    val targetR = (expectedRingArgb shr 16) and 0xff
    val targetG = (expectedRingArgb shr 8) and 0xff
    val targetB = expectedRingArgb and 0xff
    var matchedColumns = 0
    for (x in 0 until width) {
        var columnMatched = false
        for (y in 0 until height) {
            val pixel = pixels[y * width + x]
            val dr = abs(((pixel shr 16) and 0xff) - targetR)
            val dg = abs(((pixel shr 8) and 0xff) - targetG)
            val db = abs((pixel and 0xff) - targetB)
            if (
                dr <= maxChannelDiff &&
                dg <= maxChannelDiff &&
                db <= maxChannelDiff &&
                dr + dg + db <= maxManhattanDiff
            ) {
                columnMatched = true
                break
            }
        }
        if (columnMatched) {
            matchedColumns += 1
        }
    }
    return BorderRingCoverage(matchedColumns = matchedColumns, totalColumns = width)
}

internal enum class ComposerPrimaryActionMode {
    SENDING,
    STOPPING,
    STOP,
    SEND_ENABLED,
    SEND_DISABLED,
}

internal fun resolveComposerPrimaryAction(
    value: String,
    attachmentsCount: Int,
    canSend: Boolean,
    isSending: Boolean,
    isRunning: Boolean,
    hasStopAction: Boolean,
    isStopping: Boolean = false,
): ComposerPrimaryActionMode = when {
    isSending -> ComposerPrimaryActionMode.SENDING
    isStopping && value.isBlank() && attachmentsCount == 0 -> ComposerPrimaryActionMode.STOPPING
    isRunning && value.isBlank() && attachmentsCount == 0 && hasStopAction -> ComposerPrimaryActionMode.STOP
    canSend -> ComposerPrimaryActionMode.SEND_ENABLED
    else -> ComposerPrimaryActionMode.SEND_DISABLED
}

@Composable
internal fun UnifiedChatComposer(
    value: String,
    placeholder: String,
    canSend: Boolean,
    isSending: Boolean,
    onEdit: (String) -> Unit,
    onSend: () -> Unit,
    modifier: Modifier = Modifier,
    isRunning: Boolean = false,
    isStopping: Boolean = false,
    onStop: (() -> Unit)? = null,
    onOpenPlus: (() -> Unit)? = null,
    modelTargetId: String = "",
    currentModel: String? = null,
    selectedModel: ChatModelOption? = null,
    showModelPicker: Boolean = true,
    modelEnabled: Boolean = !isSending && modelTargetId.isNotBlank(),
    onLoadModels: (suspend (String) -> Result<List<ChatModelOption>>)? = null,
    onSelectModel: ((ChatModelOption?) -> Unit)? = null,
    voiceController: VoiceInputController? = null,
    attachments: List<ChatAttachmentDraft> = emptyList(),
    onRemoveAttachment: ((String) -> Unit)? = null,
    errorBanner: (@Composable () -> Unit)? = null,
    focusRequester: FocusRequester? = null,
    cursorToEndRevision: Int = 0,
    headerContextSlot: (@Composable () -> Unit)? = null,
    leadingActionSlot: (@Composable RowScope.() -> Unit)? = null,
    footerSlot: (@Composable () -> Unit)? = null,
    showVoiceButton: Boolean = true,
) {
    val tokens = AgentFlowTokens.colors
    val activeVoice = voiceController ?: rememberVoiceInputController(
        currentText = value,
        onEdit = onEdit,
    )
    val cardShape = RoundedCornerShape(AgentFlowSpacing.s6u)
    val shadowColor = if (tokens.isDark) Color.Black.copy(alpha = 0.55f) else tokens.fg.copy(alpha = 0.14f)
    val interactionSource = remember { MutableInteractionSource() }
    val pressed by interactionSource.collectIsPressedAsState()
    val actionFocused by interactionSource.collectIsFocusedAsState()
    var isInputFocused by remember { mutableStateOf(false) }
    var textFieldValue by remember {
        mutableStateOf(TextFieldValue(text = value, selection = TextRange(value.length)))
    }
    var lastObservedValue by remember { mutableStateOf(value) }
    val pendingEmittedTexts = remember { ArrayDeque<String>() }
    var appliedCursorRevision by rememberSaveable { mutableIntStateOf(cursorToEndRevision) }
    if (cursorToEndRevision != appliedCursorRevision) {
        appliedCursorRevision = cursorToEndRevision
        if (cursorToEndRevision > 0) {
            pendingEmittedTexts.clear()
            textFieldValue = TextFieldValue(
                text = value,
                selection = TextRange(value.length),
            )
            lastObservedValue = value
        }
    }
    if (value != lastObservedValue) {
        lastObservedValue = value
        if (value == textFieldValue.text) {
            pendingEmittedTexts.clear()
        } else {
            val matchedIndex = pendingEmittedTexts.indexOfFirst { it == value }
            if (matchedIndex >= 0) {
                repeat(matchedIndex + 1) { pendingEmittedTexts.removeFirst() }
            } else if (textFieldValue.composition == null || value.isEmpty()) {
                pendingEmittedTexts.clear()
                textFieldValue = TextFieldValue(
                    text = value,
                    selection = TextRange(value.length),
                )
            }
        }
    }
    val hasModelPicker = showModelPicker && onLoadModels != null && onSelectModel != null
    val hasContextRow = leadingActionSlot != null || hasModelPicker
    val primaryAction = resolveComposerPrimaryAction(
        value = value,
        attachmentsCount = attachments.size,
        canSend = canSend,
        isSending = isSending,
        isRunning = isRunning,
        hasStopAction = onStop != null,
        isStopping = isStopping,
    )
    val isActionClickable = primaryAction == ComposerPrimaryActionMode.STOP ||
        primaryAction == ComposerPrimaryActionMode.SEND_ENABLED
    val actionScale by animateFloatAsState(
        targetValue = if (isActionClickable && pressed) AgentFlowMotion.CHIP_PRESS_SCALE else 1f,
        animationSpec = AgentFlowMotion.springSpec(),
        label = "unified-send-scale",
    )
    val handleSend = {
        activeVoice.stopListening()
        onSend()
    }
    val handleStop: () -> Unit = {
        activeVoice.stopListening()
        onStop?.invoke()
    }

    Column(
        modifier = modifier
            .fillMaxWidth()
            .navigationBarsPadding()
            .padding(horizontal = 14.dp, vertical = AgentFlowSpacing.s2u),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        errorBanner?.invoke()
        VoiceStatusBanner(
            state = activeVoice.state,
            onOpenSettings = activeVoice::openAppSettings,
            onDismiss = activeVoice::dismissBanner,
        )
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .testTag("composer-container")
                .semantics {
                    stateDescription = if (isInputFocused) "focused" else "unfocused"
                }
                .shadow(
                    elevation = AgentFlowSpacing.s2u,
                    shape = cardShape,
                    ambientColor = shadowColor,
                    spotColor = shadowColor,
                )
                .clip(cardShape)
                .background(tokens.s2, cardShape)
                .then(
                    if (isInputFocused) {
                        Modifier.border(
                            width = 1.5.dp,
                            color = tokens.merged,
                            shape = cardShape,
                        )
                    } else {
                        Modifier.innerTopHighlight(
                            highlightColor = tokens.hl2,
                            shape = cardShape,
                            borderColor = tokens.line2,
                        )
                    },
                ),
        ) {
            if (headerContextSlot != null) {
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(
                            start = AgentFlowSpacing.s3u,
                            end = AgentFlowSpacing.s3u,
                            top = AgentFlowSpacing.s1u,
                        ),
                ) {
                    headerContextSlot()
                }
            }
            if (hasContextRow) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 44.dp)
                        .testTag("composer-context-row")
                        .padding(start = 17.dp, end = AgentFlowSpacing.s3u, top = 6.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Row(
                        modifier = Modifier
                            .weight(1f, fill = true)
                            .padding(end = AgentFlowSpacing.s2u),
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        leadingActionSlot?.invoke(this)
                        if (showModelPicker && onLoadModels != null && onSelectModel != null) {
                            ChatModelPicker(
                                threadId = modelTargetId,
                                selected = selectedModel,
                                currentModel = currentModel,
                                enabled = modelEnabled,
                                onLoad = onLoadModels,
                                onSelect = onSelectModel,
                                modifier = Modifier.weight(1f, fill = false),
                            )
                        }
                    }
                    if (showVoiceButton) {
                        VoiceMicButton(
                            isListening = activeVoice.state.isListening,
                            enabled = !isSending,
                            onClick = activeVoice::toggleListening,
                        )
                    }
                }
            }
            VoiceListeningStrip(
                visible = activeVoice.state.isListening,
                onStop = activeVoice::stopListening,
                modifier = Modifier.padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s1u),
            )

            if (attachments.isNotEmpty()) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .horizontalScroll(rememberScrollState())
                        .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s1u),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    attachments.forEach { attachment ->
                        ComposerAttachmentChip(
                            attachment = attachment,
                            onRemove = onRemoveAttachment?.let { remove -> { remove(attachment.id) } },
                        )
                    }
                }
            }
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 62.dp)
                    .testTag("composer-ask-row")
                    .padding(AgentFlowSpacing.s2u),
                horizontalArrangement = Arrangement.spacedBy(10.dp),
                verticalAlignment = Alignment.Bottom,
            ) {
                if (onOpenPlus != null) {
                    PlusActionButton(onClick = onOpenPlus)
                }

                val fontScale = LocalDensity.current.fontScale.coerceAtLeast(1f)
                val minInputHeight = if (fontScale == 1f) AgentFlowSpacing.s6u else (24f * fontScale).dp
                val maxInputHeight = (96f * fontScale).dp

                Box(
                    modifier = Modifier
                        .weight(1f)
                        .heightIn(min = 44.dp)
                        .testTag("composer-input-viewport"),
                    contentAlignment = Alignment.CenterStart,
                ) {
                    if (value.isEmpty()) {
                        Text(
                            text = placeholder,
                            style = MaterialTheme.typography.bodyMedium.copy(
                                fontSize = 16.sp,
                                lineHeight = 24.sp,
                                lineHeightStyle = LineHeightStyle(
                                    alignment = LineHeightStyle.Alignment.Center,
                                    trim = LineHeightStyle.Trim.None,
                                ),
                            ),
                            color = tokens.fg3,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                    BasicTextField(
                        value = textFieldValue,
                        onValueChange = { updated ->
                            val previousText = textFieldValue.text
                            textFieldValue = updated
                            if (updated.text != previousText) {
                                if (pendingEmittedTexts.size >= 16) {
                                    pendingEmittedTexts.removeFirst()
                                }
                                pendingEmittedTexts.addLast(updated.text)
                                activeVoice.cancelForManualEdit()
                                onEdit(updated.text)
                            }
                        },
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = minInputHeight, max = maxInputHeight)
                            .testTag("composer-input")
                            .onFocusChanged { isInputFocused = it.isFocused }
                            .then(if (focusRequester != null) Modifier.focusRequester(focusRequester) else Modifier),
                        textStyle = MaterialTheme.typography.bodyMedium.copy(
                            fontSize = 16.sp,
                            lineHeight = 24.sp,
                            lineHeightStyle = LineHeightStyle(
                                alignment = LineHeightStyle.Alignment.Center,
                                trim = LineHeightStyle.Trim.None,
                            ),
                            color = tokens.fg,
                        ),
                        cursorBrush = SolidColor(tokens.merged),
                        maxLines = 4,
                        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Send),
                        keyboardActions = KeyboardActions(onSend = { if (canSend) handleSend() }),
                    )
                }

                Row(
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                    verticalAlignment = Alignment.Bottom,
                ) {
                    if (!hasContextRow && showVoiceButton) {
                        VoiceMicButton(
                            isListening = activeVoice.state.isListening,
                            enabled = !isSending,
                            onClick = activeVoice::toggleListening,
                        )
                    }
                    val actionBg = when (primaryAction) {
                        ComposerPrimaryActionMode.STOP -> if (tokens.isDark) tokens.s3 else tokens.action
                        ComposerPrimaryActionMode.SEND_ENABLED -> tokens.merged
                        ComposerPrimaryActionMode.SENDING,
                        ComposerPrimaryActionMode.STOPPING,
                        ComposerPrimaryActionMode.SEND_DISABLED,
                        -> tokens.s3
                    }
                    val actionFg = when (primaryAction) {
                        ComposerPrimaryActionMode.STOP -> if (tokens.isDark) tokens.fg else tokens.actionInk
                        ComposerPrimaryActionMode.SEND_ENABLED -> if (tokens.isDark) tokens.bg else tokens.s1
                        ComposerPrimaryActionMode.SENDING,
                        ComposerPrimaryActionMode.STOPPING,
                        ComposerPrimaryActionMode.SEND_DISABLED,
                        -> tokens.fg4
                    }
                    val actionBorderColor = when {
                        actionFocused -> tokens.merged
                        primaryAction == ComposerPrimaryActionMode.STOP && tokens.isDark -> tokens.line2
                        else -> null
                    }
                    Box(
                        modifier = Modifier
                            .size(44.dp)
                            .testTag("composer-primary-action")
                            .graphicsLayer {
                                scaleX = actionScale
                                scaleY = actionScale
                            }
                            .clip(CircleShape)
                            .background(actionBg, CircleShape)
                            .then(
                                if (actionBorderColor != null) {
                                    Modifier.border(
                                        width = if (actionFocused) 2.dp else AgentFlowBorder.hairline,
                                        color = actionBorderColor,
                                        shape = CircleShape,
                                    )
                                } else {
                                    Modifier
                                },
                            )
                            .then(
                                when (primaryAction) {
                                    ComposerPrimaryActionMode.STOP -> Modifier.clickable(
                                        interactionSource = interactionSource,
                                        indication = null,
                                        role = Role.Button,
                                        onClickLabel = "멈추기",
                                        onClick = handleStop,
                                    )
                                    ComposerPrimaryActionMode.SEND_ENABLED -> Modifier.clickable(
                                        interactionSource = interactionSource,
                                        indication = null,
                                        role = Role.Button,
                                        onClickLabel = "보내기",
                                        onClick = handleSend,
                                    )
                                    ComposerPrimaryActionMode.STOPPING -> Modifier.semantics(mergeDescendants = true) {
                                        contentDescription = "멈추는 중…"
                                        disabled()
                                    }
                                    ComposerPrimaryActionMode.SENDING -> Modifier.semantics(mergeDescendants = true) {
                                        contentDescription = "보내는 중…"
                                        disabled()
                                    }
                                    ComposerPrimaryActionMode.SEND_DISABLED -> Modifier.semantics(mergeDescendants = true) {
                                        contentDescription = "보내기, 입력 필요"
                                        disabled()
                                    }
                                },
                            ),
                        contentAlignment = Alignment.Center,
                    ) {
                        when (primaryAction) {
                            ComposerPrimaryActionMode.SENDING,
                            ComposerPrimaryActionMode.STOPPING,
                            -> {
                                CircularProgressIndicator(
                                    modifier = Modifier.size(AgentFlowSpacing.s4u),
                                    strokeWidth = 2.dp,
                                    color = actionFg,
                                )
                            }
                            ComposerPrimaryActionMode.STOP -> {
                                Icon(
                                    imageVector = DsIcons.Stop,
                                    contentDescription = "멈추기",
                                    tint = actionFg,
                                    modifier = Modifier.size(18.dp),
                                )
                            }
                            ComposerPrimaryActionMode.SEND_ENABLED,
                            ComposerPrimaryActionMode.SEND_DISABLED,
                            -> {
                                Icon(
                                    imageVector = Icons.Rounded.ArrowUpward,
                                    contentDescription = if (primaryAction == ComposerPrimaryActionMode.SEND_ENABLED) "보내기" else null,
                                    tint = actionFg,
                                    modifier = Modifier.size(AgentFlowSpacing.s5u),
                                )
                            }
                        }
                    }
                }
            }
        }
        footerSlot?.invoke()
    }
}

@Composable
private fun PlusActionButton(onClick: () -> Unit) {
    val tokens = AgentFlowTokens.colors
    val interactionSource = remember { MutableInteractionSource() }
    val focused by interactionSource.collectIsFocusedAsState()
    Box(
        modifier = Modifier
            .size(44.dp)
            .testTag("composer-plus-button")
            .clip(CircleShape)
            .then(
                if (focused) {
                    Modifier.border(2.dp, tokens.merged, CircleShape)
                } else {
                    Modifier
                },
            )
            .clickable(
                interactionSource = interactionSource,
                indication = null,
                role = Role.Button,
                onClickLabel = "빠른 동작",
                onClick = onClick,
            ),
        contentAlignment = Alignment.Center,
    ) {
        Icon(
            imageVector = DsIcons.Plus,
            contentDescription = "빠른 동작",
            tint = tokens.fg2,
            modifier = Modifier.size(22.dp),
        )
    }
}

@Composable
private fun ComposerAttachmentChip(
    attachment: ChatAttachmentDraft,
    onRemove: (() -> Unit)?,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.md)
    Row(
        modifier = Modifier
            .clip(shape)
            .background(tokens.s3, shape)
            .border(AgentFlowBorder.hairline, tokens.line, shape)
            .padding(
                start = 10.dp,
                end = if (onRemove != null) 0.dp else 10.dp,
                top = if (onRemove != null) 0.dp else 6.dp,
                bottom = if (onRemove != null) 0.dp else 6.dp,
            ),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(
            imageVector = if (attachment.isImage) Icons.Rounded.Image else Icons.Rounded.AttachFile,
            contentDescription = null,
            tint = tokens.fg2,
            modifier = Modifier.size(14.dp),
        )
        Text(
            text = attachment.name,
            style = MaterialTheme.typography.labelMedium,
            color = tokens.fg,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.widthIn(max = 160.dp),
        )
        if (onRemove != null) {
            val removeInteraction = remember { MutableInteractionSource() }
            val removeFocused by removeInteraction.collectIsFocusedAsState()
            Box(
                modifier = Modifier
                    .size(AgentFlowSpacing.s8u)
                    .clip(CircleShape)
                    .then(
                        if (removeFocused) {
                            Modifier.border(2.dp, tokens.merged, CircleShape)
                        } else {
                            Modifier
                        },
                    )
                    .clickable(
                        interactionSource = removeInteraction,
                        indication = null,
                        role = Role.Button,
                        onClickLabel = "첨부 삭제",
                        onClick = onRemove,
                    ),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = Icons.Rounded.Close,
                    contentDescription = "첨부 삭제",
                    tint = tokens.fg3,
                    modifier = Modifier.size(AgentFlowSpacing.s4u),
                )
            }
        }
    }
}
