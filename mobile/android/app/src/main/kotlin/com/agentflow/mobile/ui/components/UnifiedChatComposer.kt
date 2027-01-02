package com.agentflow.mobile.ui.components

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.LocalIndication
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ArrowUpward
import androidx.compose.material.icons.automirrored.outlined.InsertDriveFile
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.PlainTooltip
import androidx.compose.material3.Text
import androidx.compose.material3.TooltipAnchorPosition
import androidx.compose.material3.TooltipBox
import androidx.compose.material3.TooltipDefaults
import androidx.compose.material3.rememberTooltipState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusDirection
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isAltPressed
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.isMetaPressed
import androidx.compose.ui.input.key.isShiftPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import com.agentflow.mobile.core.model.FollowupSuggestion
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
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
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.nara.NaraComposerContainer
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComposerMetrics
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacySpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacyTypeScale
import com.agentflow.mobile.core.designsystem.theme.AgentFlowMotion
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.ComposerDirectoryTarget
import com.agentflow.mobile.ui.LocalSpeaker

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
    enabled: Boolean = true,
    isRunning: Boolean = false,
    isStopping: Boolean = false,
    onStop: (() -> Unit)? = null,
    onOpenPlus: (() -> Unit)? = null,
    onPickPhoto: (() -> Unit)? = null,
    modelTargetId: String = "",
    usageSessionId: String = modelTargetId,
    currentModel: String? = null,
    currentProvider: String? = null,
    currentAccountId: String? = null,
    currentHostLoginInUse: Boolean = false,
    selectedModel: ChatModelOption? = null,
    currentServiceTier: String? = null,
    showServiceTier: Boolean = true,
    showModelPicker: Boolean = true,
    modelEnabled: Boolean = !isSending && modelTargetId.isNotBlank(),
    onLoadModels: (suspend (String) -> Result<List<ChatModelOption>>)? = null,
    onSelectModel: ((ChatModelOption?) -> Unit)? = null,
    onRefreshModels: (suspend (List<String>, Map<String, String>) -> List<Pair<String, String?>>)? = null,
    permission: ChatRunPermission? = null,
    voiceController: VoiceInputController? = null,
    voiceContext: List<String?> = emptyList(),
    voiceReply: com.agentflow.mobile.core.model.RoomReplyTarget? = null,
    attachments: List<ChatAttachmentDraft> = emptyList(),
    onRemoveAttachment: ((String) -> Unit)? = null,
    errorBanner: (@Composable () -> Unit)? = null,
    focusRequester: FocusRequester? = null,
    cursorToEndRevision: Int = 0,
    headerContextSlot: (@Composable () -> Unit)? = null,
    recallContextSlot: (@Composable () -> Unit)? = null,
    leadingActionSlot: (@Composable RowScope.() -> Unit)? = null,
    inputToolsSlot: (@Composable (() -> Unit) -> Unit)? = null,
    footerSlot: (@Composable () -> Unit)? = null,
    showVoiceButton: Boolean = true,
    suggestionsSlot: (@Composable () -> Unit)? = null,
    onImeComposingChanged: ((Boolean) -> Unit)? = null,
    directoryTarget: ComposerDirectoryTarget? = null,
    directoryProvider: String? = null,
    followupSuggestions: List<FollowupSuggestion> = emptyList(),
    followupItemId: String = "",
    followupsSendOnClick: Boolean = false,
    onSendFollowup: ((String) -> Unit)? = null,
    compactVerticalPadding: Boolean = false,
) {
    val tokens = AgentFlowTokens.colors
    val host = LocalComposerUsage.current
    val destination = VoiceDestination(
        host?.hostId, host?.baseUrl, host?.pairedAt, usageSessionId, modelTargetId, voiceContext, voiceReply,
    )
    val activeVoice = voiceController ?: androidx.compose.runtime.key(destination) {
        rememberVoiceInputController(currentText = value, onEdit = onEdit, enabled = enabled && !isSending)
    }
    SideEffect {
        activeVoice.bindDestination(destination)
        activeVoice.setLocked(!enabled || isSending)
        if (isRunning || isStopping) activeVoice.discardSend()
    }
    val toggleVoice = voiceInputAction(
        controller = activeVoice,
        destination = destination,
        enabled = showVoiceButton && enabled && !isSending,
    )
    val speaker = LocalSpeaker.current
    DisposableEffect(speaker, activeVoice.state.isListening) {
        speaker?.listen(activeVoice.state.isListening)
        onDispose { speaker?.listen(false) }
    }
    val hasFiles = attachments.isNotEmpty()
    val voiceMode = activeVoice.state.isListening || activeVoice.pendingSend != null
    val interactionSource = remember { MutableInteractionSource() }
    val pressed by interactionSource.collectIsPressedAsState()
    val actionFocused by interactionSource.collectIsFocusedAsState()
    val inputFocusRequester = remember(focusRequester) { focusRequester ?: FocusRequester() }
    val focusManager = LocalFocusManager.current
    var isInputFocused by remember { mutableStateOf(false) }
    var textFieldValue by remember {
        mutableStateOf(TextFieldValue(text = value, selection = TextRange(value.length)))
    }
    var lastObservedValue by remember { mutableStateOf(value) }
    val pendingEmittedTexts = remember { ArrayDeque<String>() }
    val currentImeComposingChanged by rememberUpdatedState(onImeComposingChanged)
    DisposableEffect(Unit) {
        onDispose {
            currentImeComposingChanged?.invoke(false)
        }
    }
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
    val isComposingNow = textFieldValue.composition != null
    LaunchedEffect(isComposingNow) {
        currentImeComposingChanged?.invoke(isComposingNow)
    }
    val source = host?.takeIf { usageSessionId.isNotBlank() }
    val directorySource = LocalComposerDirectory.current?.takeIf { it.isValidSource() }
    val validDirectoryTarget = directoryTarget?.takeIf { it.isValidTarget() }
    val normalizedDirectoryProvider = ComposerDirectoryTarget.normalizeProviderId(directoryProvider)
    val canQueryDirectory = enabled && !isSending && !voiceMode && validDirectoryTarget != null && directorySource != null
    val rawDirectoryQuery = if (canQueryDirectory) {
        ComposerDirectoryQuery.active(value, allowFiles = validDirectoryTarget.hasFiles)
    } else {
        null
    }
    val baseDirectoryScope = if (canQueryDirectory && rawDirectoryQuery != null) {
        val scopedProvider = if (rawDirectoryQuery.isSkill) normalizedDirectoryProvider else null
        ComposerDirectoryScope(
            hostId = directorySource.hostId,
            baseUrl = directorySource.baseUrl,
            pairedAt = directorySource.pairedAt,
            target = validDirectoryTarget,
            skills = rawDirectoryQuery.isSkill,
            provider = scopedProvider,
        )
    } else {
        null
    }
    var directoryDismissed by remember(baseDirectoryScope) { mutableStateOf(false) }
    val activeDirectoryScope = if (directoryDismissed) null else baseDirectoryScope
    val activeDirectoryQuery = if (activeDirectoryScope != null) rawDirectoryQuery else null
    val directoryState = remember(activeDirectoryScope) {
        activeDirectoryScope?.let { scope ->
            ComposerDirectoryState(
                scope = scope,
                initialItems = directorySource?.cached?.invoke(scope.target, scope.skills, scope.provider).orEmpty(),
            )
        }
    }
    var directoryRetryToken by remember(activeDirectoryScope) { mutableIntStateOf(0) }
    val currentValue by rememberUpdatedState(value)
    val currentEnabled by rememberUpdatedState(enabled)
    val currentIsSending by rememberUpdatedState(isSending)
    val currentDirectoryScope by rememberUpdatedState(activeDirectoryScope)
    val currentDirectoryTarget by rememberUpdatedState(validDirectoryTarget)
    DisposableEffect(directoryState) {
        onDispose {
            directoryState?.clear()
        }
    }
    LaunchedEffect(directoryState, directoryRetryToken) {
        if (directoryState != null && directorySource != null) {
            directoryState.load(directorySource)
        }
    }
    val primaryAction = resolveComposerPrimaryAction(
        value = value,
        attachmentsCount = attachments.size,
        canSend = canSend && enabled,
        isSending = isSending,
        isRunning = isRunning,
        hasStopAction = onStop != null || !enabled,
        isStopping = isStopping,
    )
    val isActionClickable = enabled && (
        primaryAction == ComposerPrimaryActionMode.STOP ||
            primaryAction == ComposerPrimaryActionMode.SEND_ENABLED
        )
    val actionScale by animateFloatAsState(
        targetValue = if (isActionClickable && pressed) AgentFlowMotion.CHIP_PRESS_SCALE else 1f,
        animationSpec = AgentFlowMotion.springSpec(),
        label = "unified-send-scale",
    )
    LaunchedEffect(activeVoice, activeVoice.finishing) {
        if (activeVoice.finishing) {
            kotlinx.coroutines.delay(12_000)
            activeVoice.expireFinish()
        }
    }
    LaunchedEffect(activeVoice, destination, activeVoice.pendingSend, value) {
        val expected = activeVoice.pendingSend ?: return@LaunchedEffect
        if (expected != value) {
            kotlinx.coroutines.delay(2_000)
            if (activeVoice.pendingSend == expected) activeVoice.discardSend()
            return@LaunchedEffect
        }
        if (activeVoice.consumeSend(value, destination) &&
            enabled && canSend && !isRunning && !isStopping && !isSending && !isComposingNow
        ) {
            onSend()
        }
    }
    val handleSend: () -> Unit = send@{
        if (activeVoice.pendingSend != null) return@send
        if (activeVoice.state.isListening) {
            if (!isRunning && !isStopping) activeVoice.finishDictation(send = true)
        } else {
            activeVoice.stopListening()
            if (textFieldValue.composition != null) {
                textFieldValue = textFieldValue.copy(composition = null)
                currentImeComposingChanged?.invoke(false)
            }
            onSend()
        }
    }
    val handleStop: () -> Unit = {
        activeVoice.stopListening()
        onStop?.invoke()
    }

    val configuration = LocalConfiguration.current
    val imeOpen = WindowInsets.ime.getBottom(LocalDensity.current) > 0
    val horizontalInset = AgentFlowComposerMetrics.horizontalInset(configuration.screenWidthDp)
    val sideInset = AgentFlowComposerMetrics.sideInset
    val useCompactVerticalPad = imeOpen || compactVerticalPadding
    Column(
        modifier = modifier
            .fillMaxWidth()
            .navigationBarsPadding()
            .padding(
                start = horizontalInset,
                end = horizontalInset,
                top = if (useCompactVerticalPad) AgentFlowSpacing.s1u else AgentFlowComposerMetrics.topGap,
                bottom = if (useCompactVerticalPad) AgentFlowSpacing.s1u else AgentFlowComposerMetrics.bottomGap,
            ),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        errorBanner?.invoke()
        VoiceStatusBanner(
            state = activeVoice.state,
            onOpenSettings = activeVoice::openAppSettings,
            onDismiss = activeVoice::dismissBanner,
        )
        if (activeDirectoryQuery != null && directoryState != null) {
            ComposerDirectorySuggestionsPanel(
                query = activeDirectoryQuery,
                state = directoryState,
                enabled = enabled && !isSending,
                onSelect = { selected ->
                    val liveTarget = currentDirectoryTarget ?: return@ComposerDirectorySuggestionsPanel
                    if (!currentEnabled || currentIsSending || currentDirectoryScope != directoryState.scope) {
                        return@ComposerDirectorySuggestionsPanel
                    }
                    val liveValue = currentValue
                    val liveQuery = ComposerDirectoryQuery.active(liveValue, allowFiles = liveTarget.hasFiles)
                    if (liveQuery != activeDirectoryQuery) {
                        return@ComposerDirectorySuggestionsPanel
                    }
                    val updated = liveQuery.inserting(selected, liveValue) ?: return@ComposerDirectorySuggestionsPanel
                    activeVoice.cancelForManualEdit()
                    if (textFieldValue.composition != null) {
                        textFieldValue = textFieldValue.copy(composition = null)
                        currentImeComposingChanged?.invoke(false)
                    }
                    onEdit(updated)
                    focusRequester?.let { runCatching { it.requestFocus() } }
                },
                onRetry = {
                    if (currentEnabled && !currentIsSending && currentDirectoryScope == directoryState.scope) {
                        directoryRetryToken += 1
                    }
                },
                onDismiss = { directoryDismissed = true },
                modifier = Modifier.onPreviewKeyEvent { event ->
                    if (event.type == KeyEventType.KeyDown && event.key == Key.Escape) {
                        directoryDismissed = true
                        runCatching { inputFocusRequester.requestFocus() }
                        true
                    } else {
                        false
                    }
                },
            )
        } else {
            suggestionsSlot?.invoke()
        }
        var selectedFollowupIndex by remember(followupItemId, followupSuggestions) { mutableStateOf(0) }
        var dismissedFollowupItemId by remember { mutableStateOf<String?>(null) }
        val activeFollowup = if (
            followupSuggestions.isNotEmpty() &&
            dismissedFollowupItemId != followupItemId &&
            activeDirectoryQuery == null &&
            textFieldValue.composition == null &&
            value.isEmpty() &&
            attachments.isEmpty() &&
            enabled &&
            !isRunning &&
            !isSending &&
            !isStopping
        ) {
            followupSuggestions[selectedFollowupIndex.mod(followupSuggestions.size)]
        } else {
            null
        }
        val insertFollowupText: (String) -> Unit = { prompt ->
            activeVoice.cancelForManualEdit()
            if (pendingEmittedTexts.size >= 16) pendingEmittedTexts.removeFirst()
            pendingEmittedTexts.addLast(prompt)
            textFieldValue = TextFieldValue(text = prompt, selection = TextRange(prompt.length))
            onEdit(prompt)
        }
        if (activeFollowup != null) {
            val sendImmediately = followupsSendOnClick && onSendFollowup != null
            val followupShape = RoundedCornerShape(AgentFlowRadius.md)
            Box(
                modifier = Modifier
                    .widthIn(max = AgentFlowComponentSize.composerMaxWidth)
                    .fillMaxWidth()
                    .heightIn(min = AgentFlowComponentSize.controlMd)
                    .clip(followupShape)
                    .background(tokens.s2, followupShape)
                    .testTag("composer-followup-bar")
                    .clickable(role = Role.Button) {
                        if (sendImmediately) {
                            onSendFollowup(activeFollowup.prompt)
                        } else {
                            insertFollowupText(activeFollowup.prompt)
                            runCatching { inputFocusRequester.requestFocus() }
                        }
                    }
                    .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s2u),
                contentAlignment = Alignment.CenterStart,
            ) {
                Text(
                    text = activeFollowup.prompt,
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg3,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.semantics {
                        contentDescription = "${if (sendImmediately) "보내기" else "넣기"}: ${activeFollowup.prompt}"
                    },
                )
            }
        }
        NaraComposerContainer(
            minHeight = if (imeOpen) AgentFlowSpacing.s8u + AgentFlowSpacing.s6u + AgentFlowSpacing.s2u else AgentFlowComposerMetrics.compactMinHeight,
            modifier = Modifier
                .testTag("composer-container")
                .semantics {
                    stateDescription = if (isInputFocused) "focused" else "unfocused"
                },
        ) {
            if (headerContextSlot != null) {
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(
                            start = AgentFlowSpacing.s4u,
                            end = AgentFlowSpacing.s4u,
                            top = AgentFlowSpacing.s3u,
                        ),
                ) {
                    headerContextSlot()
                }
            }
            if (recallContextSlot != null) {
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(
                            start = AgentFlowSpacing.s4u,
                            end = AgentFlowSpacing.s4u,
                            top = AgentFlowSpacing.s2u,
                        ),
                ) {
                    recallContextSlot()
                }
            }
            if (hasFiles) {
                BoxWithConstraints(
                    Modifier
                        .fillMaxWidth()
                        .padding(top = AgentFlowSpacing.s3u),
                ) {
                    val rowWidth = maxWidth - AgentFlowComposerMetrics.textInset * 2
                    val chipWidth = if (attachments.size == 2) {
                        minOf(rowWidth * 0.47f, (rowWidth - AgentFlowSpacing.s3u) / 2)
                    } else {
                        rowWidth - AgentFlowSpacing.s1u
                    }.coerceAtLeast(AgentFlowComponentSize.controlMd)
                    Row(
                        modifier = Modifier
                            .testTag("composer-attachment-row")
                            .horizontalScroll(rememberScrollState())
                            .padding(horizontal = AgentFlowComposerMetrics.textInset),
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        attachments.forEach { attachment ->
                            ComposerAttachmentChip(
                                attachment = attachment,
                                maxWidth = chipWidth,
                                onRemove = onRemoveAttachment?.let { remove -> { if (enabled) remove(attachment.id) } },
                                enabled = enabled,
                            )
                        }
                    }
                }
            }
            BoxWithConstraints(Modifier.fillMaxWidth()) {
                val minNormalWidth = AgentFlowComponentSize.controlMd * 4 +
                    AgentFlowSpacing.s2u * 3 +
                    sideInset * 2
                val isTightWidth = !voiceMode && maxWidth < minNormalWidth
                val effectiveSideInset = if (isTightWidth) AgentFlowSpacing.s1u else sideInset
                val toolbarGap = when {
                    voiceMode -> AgentFlowSpacing.s1u
                    isTightWidth -> AgentFlowSpacing.s0_5u
                    else -> AgentFlowSpacing.zero
                }
                Box(
                    Modifier
                        .fillMaxWidth()
                        .testTag("composer-ask-row")
                        .padding(
                            start = effectiveSideInset,
                            end = effectiveSideInset,
                            top = when {
                                hasFiles -> AgentFlowComposerMetrics.attachmentGap
                                imeOpen -> AgentFlowComposerMetrics.imeTopInset
                                else -> AgentFlowComposerMetrics.compactTopInset
                            },
                            bottom = AgentFlowComposerMetrics.compactControlInset,
                        ),
                ) {
                val fontScale = LocalDensity.current.fontScale.coerceAtLeast(1f)
                val minInputHeight = AgentFlowSpacing.s6u * fontScale
                val maxInputHeight = minOf(
                    AgentFlowComposerMetrics.inputMaxHeight * fontScale,
                    configuration.screenHeightDp.dp * AgentFlowComposerMetrics.INPUT_MAX_SCREEN_FRACTION,
                ).coerceAtLeast(minInputHeight * 2)

                val draftStyle = MaterialTheme.typography.bodyLarge
                val viewportMinHeight = when {
                    hasFiles -> minInputHeight + AgentFlowComposerMetrics.inputVerticalInset * 2
                    imeOpen -> AgentFlowSpacing.s6u + AgentFlowSpacing.s1u
                    else -> AgentFlowSpacing.s6u + AgentFlowSpacing.s2u
                }
                Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u)) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Box(
                            modifier = Modifier
                                .weight(1f)
                                .padding(horizontal = AgentFlowComposerMetrics.textInset - effectiveSideInset)
                                .heightIn(min = viewportMinHeight)
                                .testTag("composer-input-viewport")
                                .padding(vertical = if (imeOpen) AgentFlowSpacing.s0_5u else AgentFlowSpacing.s1u),
                            contentAlignment = Alignment.CenterStart,
                        ) {
                            if (value.isEmpty()) {
                                Text(
                                    text = placeholder,
                                    style = draftStyle.copy(
                                        lineHeight = AgentFlowLegacyTypeScale.lh24,
                                        lineHeightStyle = LineHeightStyle(
                                            alignment = LineHeightStyle.Alignment.Center,
                                            trim = LineHeightStyle.Trim.None,
                                        ),
                                    ),
                                    color = tokens.fg2,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                            BasicTextField(
                                value = textFieldValue,
                                onValueChange = { updated ->
                                    val previousText = textFieldValue.text
                                    val previousComposing = textFieldValue.composition != null
                                    textFieldValue = updated
                                    val nextComposing = updated.composition != null
                                    if (nextComposing != previousComposing) {
                                        onImeComposingChanged?.invoke(nextComposing)
                                    }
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
                                    .onPreviewKeyEvent { event ->
                                        if (event.type != KeyEventType.KeyDown) {
                                            return@onPreviewKeyEvent false
                                        }
                                        if (event.key == Key.Escape && activeDirectoryQuery != null) {
                                            directoryDismissed = true
                                            true
                                        } else if (activeFollowup != null) {
                                            when {
                                                event.key == Key.Tab &&
                                                    !event.isShiftPressed &&
                                                    !event.isCtrlPressed &&
                                                    !event.isAltPressed &&
                                                    !event.isMetaPressed -> {
                                                    insertFollowupText(activeFollowup.prompt)
                                                    true
                                                }
                                                event.key == Key.DirectionDown && followupSuggestions.size > 1 -> {
                                                    selectedFollowupIndex = (selectedFollowupIndex + 1).mod(followupSuggestions.size)
                                                    true
                                                }
                                                event.key == Key.DirectionUp && followupSuggestions.size > 1 -> {
                                                    selectedFollowupIndex = (selectedFollowupIndex - 1).mod(followupSuggestions.size)
                                                    true
                                                }
                                                event.key == Key.Escape -> {
                                                    dismissedFollowupItemId = followupItemId
                                                    true
                                                }
                                                (event.key == Key.Enter || event.key == Key.NumPadEnter) &&
                                                    !event.isShiftPressed -> true
                                                else -> false
                                            }
                                        } else if (
                                            event.key == Key.Tab &&
                                            value.isNotEmpty() &&
                                            !event.isCtrlPressed &&
                                            !event.isAltPressed &&
                                            !event.isMetaPressed
                                        ) {
                                            focusManager.moveFocus(
                                                if (event.isShiftPressed) FocusDirection.Previous else FocusDirection.Next,
                                            )
                                            true
                                        } else {
                                            false
                                        }
                                    }
                                    .onFocusChanged { isInputFocused = it.isFocused }
                                    .focusRequester(inputFocusRequester),
                                enabled = enabled,
                                textStyle = draftStyle.copy(
                                    lineHeight = AgentFlowLegacyTypeScale.lh24,
                                    lineHeightStyle = LineHeightStyle(
                                        alignment = LineHeightStyle.Alignment.Center,
                                        trim = LineHeightStyle.Trim.None,
                                    ),
                                    color = if (enabled) tokens.fg else tokens.fg4,
                                ),
                                cursorBrush = SolidColor(tokens.fg),
                                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Send),
                                keyboardActions = KeyboardActions(
                                    onSend = {
                                        if (canSend && enabled && textFieldValue.composition == null) {
                                            handleSend()
                                        }
                                    },
                                ),
                            )
                        }
                    }
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = AgentFlowComponentSize.controlMd)
                            .testTag("composer-context-row"),
                        horizontalArrangement = Arrangement.spacedBy(toolbarGap),
                        verticalAlignment = Alignment.CenterVertically,
                    ) toolbar@{
                        if (voiceMode) {
                            VoiceToolbar(
                                finishing = activeVoice.finishing || activeVoice.pendingSend != null,
                                running = isRunning || isStopping,
                                stopping = isStopping,
                                onCancel = activeVoice::stopListening,
                                onFinish = activeVoice::finishDictation,
                                onStop = onStop,
                            )
                            return@toolbar
                        }
                        ComposerTools(
                            source = source,
                            sessionId = usageSessionId,
                            busy = isRunning || isSending,
                            sending = isSending,
                            attach = onOpenPlus,
                            voice = if (showVoiceButton) toggleVoice else null,
                            listening = activeVoice.state.isListening,
                            additionalActions = inputToolsSlot,
                            enabled = enabled,
                            onInsertMention = {
                                val base = currentValue
                                val next = if (base.isEmpty() || base.last().isWhitespace()) "$base@" else "$base @"
                                pendingEmittedTexts.addLast(next)
                                onEdit(next)
                                textFieldValue = TextFieldValue(text = next, selection = TextRange(next.length))
                                runCatching { inputFocusRequester.requestFocus() }
                            },
                            onInsertSlash = {
                                val base = currentValue
                                val next = if (base.isEmpty() || base.last().isWhitespace()) "$base/" else "$base /"
                                pendingEmittedTexts.addLast(next)
                                onEdit(next)
                                textFieldValue = TextFieldValue(text = next, selection = TextRange(next.length))
                                runCatching { inputFocusRequester.requestFocus() }
                            },
                            onPickPhoto = onPickPhoto,
                        )
                        val hasModelPicker = showModelPicker && onLoadModels != null && onSelectModel != null
                        val centerArrangement = when {
                            leadingActionSlot != null && hasModelPicker -> Arrangement.SpaceBetween
                            leadingActionSlot != null -> Arrangement.spacedBy(AgentFlowSpacing.s1u, Alignment.Start)
                            else -> Arrangement.spacedBy(AgentFlowSpacing.s1u, Alignment.End)
                        }
                        Row(
                            modifier = Modifier.weight(1f),
                            horizontalArrangement = centerArrangement,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            if (leadingActionSlot != null) {
                                Row(
                                    modifier = Modifier.weight(1f, fill = false),
                                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u, Alignment.Start),
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    leadingActionSlot.invoke(this)
                                }
                            }
                            if (hasModelPicker) {
                                ChatModelPicker(
                                    threadId = modelTargetId,
                                    selected = selectedModel,
                                    currentModel = currentModel,
                                    currentProvider = currentProvider,
                                    currentAccountId = currentAccountId,
                                    currentHostLoginInUse = currentHostLoginInUse,
                                    currentServiceTier = currentServiceTier,
                                    showServiceTier = showServiceTier,
                                    enabled = modelEnabled,
                                    onLoad = onLoadModels,
                                    onSelect = onSelectModel,
                                    onRefreshModels = onRefreshModels,
                                    permission = permission,
                                    modifier = Modifier
                                        .weight(1f, fill = false)
                                        .testTag("composer-model-picker"),
                                    showEffortChip = false,
                                )
                            }
                        }
                        if (showVoiceButton) {
                            VoiceMicButton(
                                isListening = activeVoice.state.isListening,
                                enabled = enabled && !isSending,
                                onClick = toggleVoice,
                                tag = "composer-voice-trigger",
                            )
                        }
                        val actionBg = when (primaryAction) {
                            ComposerPrimaryActionMode.STOP -> if (tokens.isDark || !enabled) tokens.s3 else tokens.action
                            ComposerPrimaryActionMode.SEND_ENABLED -> tokens.action
                            ComposerPrimaryActionMode.SENDING,
                            ComposerPrimaryActionMode.STOPPING,
                            ComposerPrimaryActionMode.SEND_DISABLED,
                            -> tokens.s3
                        }
                        val actionFg = when (primaryAction) {
                            ComposerPrimaryActionMode.STOP -> when {
                                !enabled -> tokens.fg4
                                tokens.isDark -> tokens.fg
                                else -> tokens.actionInk
                            }
                            ComposerPrimaryActionMode.SEND_ENABLED -> tokens.actionInk
                            ComposerPrimaryActionMode.SENDING,
                            ComposerPrimaryActionMode.STOPPING,
                            ComposerPrimaryActionMode.SEND_DISABLED,
                            -> tokens.fg3
                        }
                        Box(
                            modifier = Modifier
                                .size(AgentFlowComponentSize.controlMd)
                                .testTag("composer-primary-action")
                                .graphicsLayer {
                                    scaleX = actionScale
                                    scaleY = actionScale
                                }
                                .clip(CircleShape)
                                .then(
                                    if (actionFocused) {
                                        Modifier.border(AgentFlowBorder.thick, tokens.ring, CircleShape)
                                    } else {
                                        Modifier
                                    },
                                )
                                .then(
                                    when (primaryAction) {
                                        ComposerPrimaryActionMode.STOP -> Modifier.clickable(
                                            enabled = enabled,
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
                                            contentDescription = if (enabled && value.isBlank()) "보내기, 입력 필요" else "보내기"
                                            disabled()
                                        }
                                    },
                                ),
                            contentAlignment = Alignment.Center,
                        ) {
                            Box(
                                modifier = Modifier
                                    .size(AgentFlowComponentSize.composerButton)
                                    .clip(CircleShape)
                                    .background(actionBg, CircleShape),
                                contentAlignment = Alignment.Center,
                            ) {
                                when (primaryAction) {
                                    ComposerPrimaryActionMode.SENDING,
                                    ComposerPrimaryActionMode.STOPPING,
                                    -> {
                                        CircularProgressIndicator(
                                            modifier = Modifier.size(AgentFlowSpacing.s4u),
                                            strokeWidth = AgentFlowBorder.thick,
                                            color = actionFg,
                                        )
                                    }
                                    ComposerPrimaryActionMode.STOP -> {
                                        Icon(
                                            imageVector = DsIcons.Stop,
                                            contentDescription = "멈추기",
                                            tint = actionFg,
                                            modifier = Modifier.size(AgentFlowLegacySpacing.dp18),
                                        )
                                    }
                                    ComposerPrimaryActionMode.SEND_ENABLED,
                                    ComposerPrimaryActionMode.SEND_DISABLED,
                                    -> {
                                        Icon(
                                            imageVector = Icons.Rounded.ArrowUpward,
                                            contentDescription = if (primaryAction == ComposerPrimaryActionMode.SEND_ENABLED) "보내기" else null,
                                            tint = actionFg,
                                            modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
            }
            }
        }
        footerSlot?.invoke()
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun PlusActionButton(onClick: () -> Unit) {
    TooltipBox(
        positionProvider = TooltipDefaults.rememberTooltipPositionProvider(TooltipAnchorPosition.Above),
        tooltip = { PlainTooltip { Text("추가") } },
        state = rememberTooltipState(),
    ) {
        ComposerPlusIcon(onClick)
    }
}

@Composable
private fun ComposerPlusIcon(onClick: () -> Unit) {
    val tokens = AgentFlowTokens.colors
    val interactionSource = remember { MutableInteractionSource() }
    val focused by interactionSource.collectIsFocusedAsState()
    Box(
        modifier = Modifier
            .size(AgentFlowComponentSize.controlMd)
            .testTag("composer-plus-button")
            .clip(CircleShape)
            .then(
                if (focused) {
                    Modifier.border(AgentFlowBorder.thick, tokens.ring, CircleShape)
                } else {
                    Modifier
                },
            )
            .clickable(
                interactionSource = interactionSource,
                indication = LocalIndication.current,
                role = Role.Button,
                onClickLabel = "추가",
                onClick = onClick,
            ),
        contentAlignment = Alignment.Center,
    ) {
        Icon(
            imageVector = DsIcons.Plus,
            contentDescription = "입력 도구",
            tint = tokens.fg2,
            modifier = Modifier.size(AgentFlowComponentSize.iconMd),
        )
    }
}

@Composable
private fun ComposerAttachmentChip(
    attachment: ChatAttachmentDraft,
    maxWidth: Dp,
    onRemove: (() -> Unit)?,
    enabled: Boolean,
) {
    val tokens = AgentFlowTokens.colors
    val colors = tokens.voiceComposer
    val shape = RoundedCornerShape(AgentFlowRadius.md)
    Box(
        modifier = Modifier.heightIn(min = AgentFlowComponentSize.controlMd),
        contentAlignment = Alignment.CenterStart,
    ) {
        Row(
            modifier = Modifier
                .padding(end = AgentFlowSpacing.s1u)
                .widthIn(max = maxWidth)
                .testTag("composer-attachment-${attachment.id}")
                .heightIn(min = AgentFlowLegacySpacing.dp44)
                .clip(shape)
                .background(tokens.liftControl, shape)
                .padding(start = AgentFlowSpacing.s2u, end = if (onRemove == null) AgentFlowSpacing.s2u else 0.dp),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowLegacySpacing.dp3),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(
                imageVector = Icons.AutoMirrored.Outlined.InsertDriveFile,
                contentDescription = null,
                tint = colors.fg,
                modifier = Modifier.size(AgentFlowSpacing.s4u),
            )
            Text(
                text = attachment.name,
                style = MaterialTheme.typography.labelMedium.copy(
                    fontSize = AgentFlowLegacyTypeScale.size12_5,
                    letterSpacing = MaterialTheme.typography.labelSmall.letterSpacing,
                    lineHeight = MaterialTheme.typography.labelLarge.lineHeight,
                    lineHeightStyle = LineHeightStyle(LineHeightStyle.Alignment.Center, LineHeightStyle.Trim.None),
                ),
                color = colors.fg,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f, fill = false).widthIn(max = AgentFlowComposerMetrics.attachmentNameMaxWidth),
            )
            if (onRemove != null) {
                Spacer(Modifier.width(AgentFlowComponentSize.controlMd - AgentFlowSpacing.s2u))
            }
        }
        if (onRemove != null) {
            val removeInteraction = remember { MutableInteractionSource() }
            val removeFocused by removeInteraction.collectIsFocusedAsState()
            Box(
                modifier = Modifier
                    .align(Alignment.CenterEnd)
                    .size(AgentFlowComponentSize.controlMd)
                    .then(
                        if (removeFocused) {
                            Modifier.border(AgentFlowBorder.thick, tokens.ring, CircleShape)
                        } else {
                            Modifier
                        },
                    )
                    .clickable(
                        interactionSource = removeInteraction,
                        indication = null,
                        enabled = enabled,
                        role = Role.Button,
                        onClickLabel = "첨부 삭제",
                        onClick = onRemove,
                    ),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = Icons.Rounded.Close,
                    contentDescription = "첨부 삭제",
                    tint = if (enabled) colors.sub else tokens.fg4,
                    modifier = Modifier.size(AgentFlowSpacing.s4u),
                )
            }
        }
    }
}
