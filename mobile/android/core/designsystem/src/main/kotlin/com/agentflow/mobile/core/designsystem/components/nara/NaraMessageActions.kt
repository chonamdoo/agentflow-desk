package com.agentflow.mobile.core.designsystem.components.nara

import android.content.ClipData
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.focusable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.contextmenu.data.TextContextMenuItem
import androidx.compose.foundation.text.contextmenu.data.TextContextMenuKeys
import androidx.compose.foundation.text.contextmenu.data.TextContextMenuSession
import androidx.compose.foundation.text.contextmenu.provider.LocalTextContextMenuDropdownProvider
import androidx.compose.foundation.text.contextmenu.provider.LocalTextContextMenuToolbarProvider
import androidx.compose.foundation.text.contextmenu.provider.TextContextMenuDataProvider
import androidx.compose.foundation.text.contextmenu.provider.TextContextMenuProvider
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isShiftPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.ClipEntry
import androidx.compose.ui.platform.Clipboard
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalTextToolbar
import androidx.compose.ui.platform.NativeClipboard
import androidx.compose.ui.platform.TextToolbar
import androidx.compose.ui.platform.TextToolbarStatus
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.onLongClick
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntRect
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.Popup
import androidx.compose.ui.window.PopupPositionProvider
import androidx.compose.ui.window.PopupProperties
import com.agentflow.mobile.core.designsystem.components.AgentFlowSnackbar
import com.agentflow.mobile.core.designsystem.components.AgentFlowSnackbarVisuals
import com.agentflow.mobile.core.designsystem.components.SnackbarTone
import com.agentflow.mobile.core.designsystem.components.showAgentFlowSnackbar
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import kotlin.math.roundToInt
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

object NaraMessageActionCopy {
    const val COPY_SUCCESS: String = "복사했어요."
    const val COPY_FAILURE: String = "복사하지 못했어요. 권한을 확인해 주세요."
    const val COPY_UNAVAILABLE: String = "이 화면에서는 복사할 수 없어요."
    const val QUOTE_SELECTED_TOAST: String = "선택한 구절을 인용했어요."
    const val QUOTE_FULL_TOAST: String = "답변을 인용했어요."
    const val SIDE_CHAT_SELECTED_TOAST: String = "사이드 채팅에 선택한 구절을 넣었어요."
    const val OPEN_MENU_ACTION_LABEL: String = "답변 메뉴 열기"
    const val SENT_COPY_DESCRIPTION: String = "보낸 메시지 복사"
    const val SENT_COPIED_DESCRIPTION: String = "복사됨"
}

@Immutable
data class NaraTranscriptEntry(
    val role: String,
    val speaker: String,
    val time: String = "",
    val text: String,
)

@Immutable
data class NaraAnswerMenuItem(
    val id: String,
    val label: String,
    val subtitle: String? = null,
    val enabled: Boolean = true,
    val onClick: () -> Unit,
)

@Immutable
data class NaraAnswerMenuGroup(
    val title: String,
    val items: List<NaraAnswerMenuItem>,
)

fun formatTranscriptMarkdown(entries: List<NaraTranscriptEntry>): String =
    entries
        .filter { it.text.isNotBlank() }
        .joinToString("\n\n") { entry ->
            val heading = if (entry.time.isNotBlank()) {
                "## ${entry.speaker} (${entry.time})"
            } else {
                "## ${entry.speaker}"
            }
            "$heading\n${entry.text.trim()}"
        }

fun formatTranscriptJson(entries: List<NaraTranscriptEntry>): String {
    val valid = entries.filter { it.text.isNotBlank() }
    val sb = StringBuilder()
    sb.append("{\n  \"messages\": [")
    valid.forEachIndexed { index, entry ->
        if (index > 0) sb.append(',')
        sb.append("\n    {\n")
        sb.append("      \"role\": \"").append(escapeJsonString(entry.role)).append("\",\n")
        sb.append("      \"speaker\": \"").append(escapeJsonString(entry.speaker)).append("\",\n")
        sb.append("      \"time\": \"").append(escapeJsonString(entry.time)).append("\",\n")
        sb.append("      \"text\": \"").append(escapeJsonString(entry.text.trim())).append("\"\n")
        sb.append("    }")
    }
    if (valid.isNotEmpty()) sb.append("\n  ")
    sb.append("]\n}")
    return sb.toString()
}

private fun escapeJsonString(value: String): String {
    val out = StringBuilder(value.length + 8)
    for (ch in value) {
        when (ch) {
            '"' -> out.append("\\\"")
            '\\' -> out.append("\\\\")
            '\b' -> out.append("\\b")
            '\u000C' -> out.append("\\f")
            '\n' -> out.append("\\n")
            '\r' -> out.append("\\r")
            '\t' -> out.append("\\t")
            else -> if (ch.code < 0x20) {
                out.append("\\u").append(ch.code.toString(16).padStart(4, '0'))
            } else {
                out.append(ch)
            }
        }
    }
    return out.toString()
}

private fun extractClipText(clipEntry: ClipEntry?): String? {
    val clipData = clipEntry?.clipData ?: return null
    if (clipData.itemCount <= 0) return null
    val parts = ArrayList<String>(clipData.itemCount)
    for (i in 0 until clipData.itemCount) {
        val text = clipData.getItemAt(i)?.text?.toString()
        if (!text.isNullOrEmpty()) parts.add(text)
    }
    return parts.joinToString("\n").trim().takeIf { it.isNotEmpty() }
}

suspend fun copyTextHonestly(
    clipboard: Clipboard,
    text: String,
    onResult: (ok: Boolean, message: String) -> Unit,
): Boolean {
    if (text.isEmpty()) {
        onResult(false, NaraMessageActionCopy.COPY_UNAVAILABLE)
        return false
    }
    return try {
        clipboard.setClipEntry(ClipEntry(ClipData.newPlainText("agentflow", text)))
        onResult(true, NaraMessageActionCopy.COPY_SUCCESS)
        true
    } catch (cancelled: CancellationException) {
        throw cancelled
    } catch (_: Throwable) {
        onResult(false, NaraMessageActionCopy.COPY_FAILURE)
        false
    }
}

suspend fun showNaraMessageToast(
    hostState: SnackbarHostState,
    message: String,
    isError: Boolean = false,
) {
    hostState.currentSnackbarData?.dismiss()
    val tone = if (isError) SnackbarTone.ERROR else SnackbarTone.SUCCESS
    hostState.showAgentFlowSnackbar(
        message = message,
        tone = tone,
        duration = SnackbarDuration.Short,
    )
}

@Composable
fun NaraMessageToastHost(
    hostState: SnackbarHostState,
    modifier: Modifier = Modifier,
) {
    SnackbarHost(
        hostState = hostState,
        modifier = modifier
            .fillMaxWidth()
            .testTag("nara-toast"),
    ) { data ->
        val tone = (data.visuals as? AgentFlowSnackbarVisuals)?.tone ?: SnackbarTone.SUCCESS
        Box(
            modifier = Modifier.semantics {
                liveRegion = if (tone == SnackbarTone.ERROR) {
                    LiveRegionMode.Assertive
                } else {
                    LiveRegionMode.Polite
                }
            },
        ) {
            AgentFlowSnackbar(data)
        }
    }
}

@Composable
fun SentMessageCopyButton(
    text: String,
    messageId: String,
    onCopyResult: (ok: Boolean, message: String) -> Unit,
    modifier: Modifier = Modifier,
) {
    if (text.isBlank()) return
    val tokens = AgentFlowTokens.colors
    val clipboard = LocalClipboard.current
    val scope = rememberCoroutineScope()
    val interactionSource = remember { MutableInteractionSource() }
    val focused by interactionSource.collectIsFocusedAsState()
    var copied by remember(messageId, text) { mutableStateOf(false) }
    var copySeq by remember(messageId, text) { mutableIntStateOf(0) }
    val focusShape = RoundedCornerShape(AgentFlowRadius.sm)

    LaunchedEffect(copySeq) {
        if (copySeq > 0) {
            delay(2000L)
            copied = false
        }
    }

    Box(
        modifier = modifier
            .size(NaraTouchMetrics.touchTarget)
            .naraFocusBorder(focused, focusShape)
            .clickable(
                interactionSource = interactionSource,
                indication = null,
                role = Role.Button,
                onClickLabel = if (copied) {
                    NaraMessageActionCopy.SENT_COPIED_DESCRIPTION
                } else {
                    NaraMessageActionCopy.SENT_COPY_DESCRIPTION
                },
                onClick = {
                    scope.launch {
                        val ok = copyTextHonestly(clipboard, text, onCopyResult)
                        if (ok) {
                            copied = true
                            copySeq += 1
                        }
                    }
                },
            )
            .semantics {
                contentDescription = if (copied) {
                    NaraMessageActionCopy.SENT_COPIED_DESCRIPTION
                } else {
                    NaraMessageActionCopy.SENT_COPY_DESCRIPTION
                }
            }
            .testTag("sent-msg-copy-btn-$messageId"),
        contentAlignment = Alignment.Center,
    ) {
        Icon(
            imageVector = if (copied) DsIcons.Check else DsIcons.Copy,
            contentDescription = null,
            tint = tokens.fg3,
            modifier = Modifier.size(14.dp),
        )
    }
}

private enum class LongPressWaitResult {
    CANCELLED,
    RELEASED,
    MOVED,
}

internal class NaraAnswerTouchCoordinator {
    private val controllers = mutableListOf<NaraSelectionController>()

    fun register(controller: NaraSelectionController) {
        if (controller !in controllers) controllers.add(controller)
    }

    fun unregister(controller: NaraSelectionController) {
        controllers.remove(controller)
    }

    fun hasActiveSelection(): Boolean = controllers.any { it.hasActiveSelection }

    fun clearSuppression() {
        controllers.forEach { it.clearWordSelectionSuppression() }
    }

    fun suppressWordSelection() {
        controllers.forEach { it.suppressNextWordSelection() }
    }
}

internal val LocalNaraAnswerTouchCoordinator =
    compositionLocalOf<NaraAnswerTouchCoordinator?> { null }

private fun computeWindowRect(
    dataProvider: TextContextMenuDataProvider,
    coords: LayoutCoordinates?,
): Rect? {
    val attached = coords?.takeIf { it.isAttached } ?: return null
    val localBounds = dataProvider.contentBounds(attached)
    val topLeft = attached.localToWindow(localBounds.topLeft)
    val bottomRight = attached.localToWindow(localBounds.bottomRight)
    return Rect(topLeft, bottomRight)
}

@Stable
class NaraSelectionController internal constructor() {
    var isShown by mutableStateOf(false)
        internal set
    var capturedSelection by mutableStateOf<String?>(null)
        internal set
    var snapshotInFlight by mutableStateOf(false)
        internal set
    internal var anchorRect by mutableStateOf(Rect.Zero)
    internal var onCopyRequested by mutableStateOf<(() -> Unit)?>(null)
    internal var onSelectAllRequested by mutableStateOf<(() -> Unit)?>(null)
    internal var onCloseSession: (() -> Unit)? = null
    internal var activeDataProvider by mutableStateOf<TextContextMenuDataProvider?>(null)
    internal var activeSessionId by mutableLongStateOf(0L)
    internal var suppressWordSelection by mutableStateOf(false)
    private var nextSessionId: Long = 0L
    internal var pendingCapture: ((String) -> Unit)? = null
    internal var pendingCaptureIsSnapshot: Boolean = false
    internal var pendingCaptureSeq: Int = 0
    internal var captureTimeoutJob: Job? = null
    internal var scheduleCaptureTimeout: ((seq: Int) -> Job)? = null
    internal var copyToClipboard: ((String) -> Unit)? = null

    val hasActiveSelection: Boolean
        get() = !suppressWordSelection && (
            (isShown && onCopyRequested != null) ||
                capturedSelection != null ||
                snapshotInFlight
            )

    internal fun showContextMenu(
        rect: Rect,
        onCopyRequested: (() -> Unit)?,
        onSelectAllRequested: (() -> Unit)?,
        onCloseSession: (() -> Unit)?,
        dataProvider: TextContextMenuDataProvider? = null,
    ): Long {
        if (suppressWordSelection) {
            return 0L
        }
        val previousClose = this.onCloseSession
        val sessionId = ++nextSessionId
        activeSessionId = sessionId
        activeDataProvider = dataProvider
        anchorRect = rect
        this.onCopyRequested = onCopyRequested
        this.onSelectAllRequested = onSelectAllRequested
        this.onCloseSession = onCloseSession
        isShown = onCopyRequested != null || onSelectAllRequested != null
        if (previousClose !== onCloseSession) {
            previousClose?.invoke()
        }
        return sessionId
    }

    internal fun updateAnchorRect(sessionId: Long, rect: Rect) {
        if (activeSessionId == sessionId && isShown && anchorRect != rect) {
            anchorRect = rect
        }
    }

    internal fun hideForSession(sessionId: Long) {
        if (activeSessionId == sessionId) {
            hide(closeSession = false)
        }
    }

    internal fun suppressNextWordSelection() {
        suppressWordSelection = true
        clearMenuSnapshot()
        if (isShown) {
            hide(closeSession = true)
        }
    }

    internal fun clearWordSelectionSuppression() {
        suppressWordSelection = false
    }

    internal fun consumeCapturedClip(extracted: String?) {
        val capture = pendingCapture ?: return
        val wasSnapshot = pendingCaptureIsSnapshot
        clearPendingCapture()
        if (!extracted.isNullOrBlank()) {
            capture(extracted)
        } else if (wasSnapshot) {
            capturedSelection = null
        }
    }

    internal fun clearPendingCapture() {
        pendingCapture = null
        pendingCaptureIsSnapshot = false
        snapshotInFlight = false
        captureTimeoutJob?.cancel()
        captureTimeoutJob = null
    }

    internal fun expirePendingCapture(seq: Int) {
        if (pendingCaptureSeq == seq) {
            clearPendingCapture()
        }
    }

    private fun startCapture(
        copy: () -> Unit,
        isSnapshot: Boolean,
        onCaptured: (String) -> Unit,
    ) {
        val nextSeq = pendingCaptureSeq + 1
        pendingCaptureSeq = nextSeq
        captureTimeoutJob?.cancel()
        pendingCapture = onCaptured
        pendingCaptureIsSnapshot = isSnapshot
        snapshotInFlight = isSnapshot
        captureTimeoutJob = scheduleCaptureTimeout?.invoke(nextSeq)
        try {
            copy()
        } catch (err: Throwable) {
            clearPendingCapture()
            throw err
        }
    }

    fun snapshotSelection() {
        if (suppressWordSelection) return
        if (capturedSelection != null || snapshotInFlight) return
        val copy = onCopyRequested ?: return
        startCapture(copy = copy, isSnapshot = true) { selected ->
            capturedSelection = selected
        }
    }

    fun clearMenuSnapshot() {
        capturedSelection = null
        if (pendingCaptureIsSnapshot) {
            clearPendingCapture()
        }
    }

    fun captureSelectedText(onCaptured: (String) -> Unit) {
        val snapped = capturedSelection
        if (!snapped.isNullOrBlank()) {
            capturedSelection = null
            onCaptured(snapped)
            return
        }
        if (snapshotInFlight && pendingCapture != null) {
            pendingCapture = onCaptured
            pendingCaptureIsSnapshot = false
            snapshotInFlight = false
            return
        }
        val copy = onCopyRequested ?: return
        startCapture(copy = copy, isSnapshot = false, onCaptured = onCaptured)
    }

    fun copySelectedText() {
        val snapped = capturedSelection
        if (!snapped.isNullOrBlank()) {
            capturedSelection = null
            copyToClipboard?.invoke(snapped)
            return
        }
        if (snapshotInFlight && pendingCapture != null) {
            pendingCapture = { selected -> copyToClipboard?.invoke(selected) }
            pendingCaptureIsSnapshot = false
            snapshotInFlight = false
            return
        }
        val copy = onCopyRequested ?: return
        clearPendingCapture()
        copy()
    }

    fun hide(closeSession: Boolean = true) {
        val close = if (closeSession) onCloseSession else null
        onCloseSession = null
        activeSessionId = 0L
        activeDataProvider = null
        isShown = false
        anchorRect = Rect.Zero
        onCopyRequested = null
        onSelectAllRequested = null
        close?.invoke()
    }

    internal fun dispose() {
        hide(closeSession = true)
        clearPendingCapture()
        capturedSelection = null
        suppressWordSelection = false
        scheduleCaptureTimeout = null
        copyToClipboard = null
    }
}

@Composable
fun rememberNaraSelectionController(): NaraSelectionController =
    remember { NaraSelectionController() }

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun NaraSelectionQuoteScope(
    controller: NaraSelectionController,
    onQuoteSelected: ((String) -> Unit)?,
    onSideChatSelected: ((String) -> Unit)?,
    onCopyResult: (ok: Boolean, message: String) -> Unit,
    modifier: Modifier = Modifier,
    content: @Composable () -> Unit,
) {
    val realClipboard = LocalClipboard.current
    val focusManager = LocalFocusManager.current
    val scope = rememberCoroutineScope()
    var anchorCoordinates by remember { mutableStateOf<LayoutCoordinates?>(null) }
    val currentOnQuote by rememberUpdatedState(onQuoteSelected)
    val currentOnSideChat by rememberUpdatedState(onSideChatSelected)
    val currentOnCopyResult by rememberUpdatedState(onCopyResult)

    val interceptingClipboard = remember(realClipboard, controller) {
        object : Clipboard {
            override suspend fun getClipEntry(): ClipEntry? = realClipboard.getClipEntry()

            override suspend fun setClipEntry(clipEntry: ClipEntry?) {
                if (controller.pendingCapture != null) {
                    controller.consumeCapturedClip(extractClipText(clipEntry))
                    return
                }
                val text = extractClipText(clipEntry)
                try {
                    realClipboard.setClipEntry(clipEntry)
                    if (!text.isNullOrEmpty()) {
                        currentOnCopyResult(true, NaraMessageActionCopy.COPY_SUCCESS)
                    }
                } catch (cancelled: CancellationException) {
                    throw cancelled
                } catch (_: Throwable) {
                    currentOnCopyResult(false, NaraMessageActionCopy.COPY_FAILURE)
                }
            }

            override val nativeClipboard: NativeClipboard
                get() = realClipboard.nativeClipboard
        }
    }

    val quoteToolbar = remember(controller) {
        object : TextToolbar {
            override val status: TextToolbarStatus
                get() = if (controller.isShown) TextToolbarStatus.Shown else TextToolbarStatus.Hidden

            override fun showMenu(
                rect: Rect,
                onCopyRequested: (() -> Unit)?,
                onPasteRequested: (() -> Unit)?,
                onCutRequested: (() -> Unit)?,
                onSelectAllRequested: (() -> Unit)?,
            ) {
                controller.showContextMenu(
                    rect = rect,
                    onCopyRequested = onCopyRequested,
                    onSelectAllRequested = onSelectAllRequested,
                    onCloseSession = null,
                )
            }

            override fun showMenu(
                rect: Rect,
                onCopyRequested: (() -> Unit)?,
                onPasteRequested: (() -> Unit)?,
                onCutRequested: (() -> Unit)?,
                onSelectAllRequested: (() -> Unit)?,
                onAutofillRequested: (() -> Unit)?,
            ) {
                showMenu(rect, onCopyRequested, onPasteRequested, onCutRequested, onSelectAllRequested)
            }

            override fun hide() {
                controller.hide(closeSession = false)
            }
        }
    }

    val quoteContextMenuProvider = remember(controller) {
        object : TextContextMenuProvider {
            override suspend fun showTextContextMenu(dataProvider: TextContextMenuDataProvider) {
                if (controller.suppressWordSelection) {
                    return
                }
                val rect = computeWindowRect(dataProvider, anchorCoordinates) ?: Rect.Zero
                val components = dataProvider.data().components
                val copyItem = components
                    .filterIsInstance<TextContextMenuItem>()
                    .firstOrNull { it.key == TextContextMenuKeys.CopyKey }
                val selectAllItem = components
                    .filterIsInstance<TextContextMenuItem>()
                    .firstOrNull { it.key == TextContextMenuKeys.SelectAllKey }
                val session = object : TextContextMenuSession {
                    private val closed = CompletableDeferred<Unit>()
                    override fun close() {
                        closed.complete(Unit)
                    }

                    suspend fun awaitClose() {
                        closed.await()
                    }
                }
                val sessionId = controller.showContextMenu(
                    rect = rect,
                    onCopyRequested = copyItem?.let { item -> { item.onClick.invoke(session) } },
                    onSelectAllRequested = selectAllItem?.let { item -> { item.onClick.invoke(session) } },
                    onCloseSession = { session.close() },
                    dataProvider = dataProvider,
                )
                if (sessionId == 0L) {
                    return
                }
                try {
                    session.awaitClose()
                } finally {
                    controller.hideForSession(sessionId)
                }
            }
        }
    }

    val touchCoordinator = LocalNaraAnswerTouchCoordinator.current
    DisposableEffect(touchCoordinator, controller) {
        touchCoordinator?.register(controller)
        onDispose {
            touchCoordinator?.unregister(controller)
        }
    }

    val activeProvider = controller.activeDataProvider
    val activeSessionId = controller.activeSessionId
    val isMenuShown = controller.isShown
    LaunchedEffect(activeProvider, activeSessionId, isMenuShown) {
        if (!isMenuShown || activeProvider == null || activeSessionId == 0L) return@LaunchedEffect
        snapshotFlow {
            computeWindowRect(activeProvider, anchorCoordinates)
        }.collect { rect ->
            if (rect != null) {
                controller.updateAnchorRect(activeSessionId, rect)
            }
        }
    }

    DisposableEffect(controller, realClipboard, scope) {
        controller.scheduleCaptureTimeout = { seq ->
            scope.launch {
                delay(1500L)
                controller.expirePendingCapture(seq)
            }
        }
        controller.copyToClipboard = { text ->
            scope.launch {
                copyTextHonestly(realClipboard, text, currentOnCopyResult)
            }
        }
        onDispose {
            controller.scheduleCaptureTimeout = null
            controller.copyToClipboard = null
        }
    }

    DisposableEffect(controller) {
        onDispose {
            controller.dispose()
        }
    }

    LocalNaraBackHandler.current?.invoke(controller.isShown) {
        controller.hide()
        focusManager.clearFocus(force = true)
    }

    Box(
        modifier = modifier.onGloballyPositioned { coords ->
            anchorCoordinates = coords
            val provider = controller.activeDataProvider
            val sessionId = controller.activeSessionId
            if (provider != null && sessionId != 0L && controller.isShown) {
                computeWindowRect(provider, coords)?.let { rect ->
                    controller.updateAnchorRect(sessionId, rect)
                }
            }
        },
    ) {
        CompositionLocalProvider(
            LocalClipboard provides interceptingClipboard,
            LocalTextToolbar provides quoteToolbar,
            LocalTextContextMenuToolbarProvider provides quoteContextMenuProvider,
            LocalTextContextMenuDropdownProvider provides quoteContextMenuProvider,
        ) {
            SelectionContainer {
                content()
            }
        }

        if (controller.isShown) {
            val tokens = AgentFlowTokens.colors
            val density = LocalDensity.current
            val padPx = with(density) { AgentFlowSpacing.s2u.roundToPx() }
            val positionProvider = remember(controller.anchorRect, padPx) {
                object : PopupPositionProvider {
                    override fun calculatePosition(
                        anchorBounds: IntRect,
                        windowSize: IntSize,
                        layoutDirection: LayoutDirection,
                        popupContentSize: IntSize,
                    ): IntOffset {
                        val rect = controller.anchorRect
                        val desiredX = ((rect.left + rect.right) / 2f - popupContentSize.width / 2f).roundToInt()
                        val maxX = (windowSize.width - popupContentSize.width - padPx).coerceAtLeast(padPx)
                        val x = desiredX.coerceIn(padPx, maxX)
                        val aboveY = rect.top.roundToInt() - popupContentSize.height - padPx
                        val belowY = rect.bottom.roundToInt() + padPx
                        val maxY = (windowSize.height - popupContentSize.height - padPx).coerceAtLeast(padPx)
                        val y = if (aboveY >= padPx) aboveY else belowY.coerceIn(padPx, maxY)
                        return IntOffset(x, y)
                    }
                }
            }
            Popup(
                popupPositionProvider = positionProvider,
                onDismissRequest = { controller.hide() },
                properties = PopupProperties(
                    focusable = false,
                    dismissOnBackPress = true,
                    dismissOnClickOutside = false,
                ),
            ) {
                val shape = RoundedCornerShape(AgentFlowRadius.md)
                Surface(
                    shape = shape,
                    color = tokens.sheetBg,
                    border = BorderStroke(AgentFlowBorder.hairline, tokens.line2),
                    shadowElevation = AgentFlowSpacing.s2u,
                    modifier = Modifier
                        .padding(horizontal = AgentFlowSpacing.s2u)
                        .testTag("nara-selection-popover"),
                ) {
                    FlowRow(
                        modifier = Modifier.padding(AgentFlowSpacing.s1u),
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
                        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
                        itemVerticalAlignment = Alignment.CenterVertically,
                    ) {
                        val quoteAction = currentOnQuote
                        if (quoteAction != null && controller.onCopyRequested != null) {
                            SelectionPopoverButton(
                                label = "인용",
                                testTag = "nara-sel-quote",
                                onClick = {
                                    controller.captureSelectedText { selected ->
                                        controller.hide()
                                        focusManager.clearFocus(force = true)
                                        quoteAction(selected)
                                    }
                                },
                            )
                        }
                        val sideChatAction = currentOnSideChat
                        if (sideChatAction != null && controller.onCopyRequested != null) {
                            if (quoteAction != null) {
                                SelectionPopoverDivider()
                            }
                            SelectionPopoverButton(
                                label = "사이드 채팅에서 질문",
                                testTag = "nara-sel-side-chat",
                                onClick = {
                                    controller.captureSelectedText { selected ->
                                        controller.hide()
                                        focusManager.clearFocus(force = true)
                                        sideChatAction(selected)
                                    }
                                },
                            )
                        }
                        if (controller.onCopyRequested != null) {
                            if (quoteAction != null || sideChatAction != null) {
                                SelectionPopoverDivider()
                            }
                            SelectionPopoverButton(
                                label = "복사",
                                testTag = "nara-sel-copy",
                                onClick = {
                                    controller.copySelectedText()
                                    controller.hide()
                                    focusManager.clearFocus(force = true)
                                },
                            )
                        }
                        val selectAll = controller.onSelectAllRequested
                        if (selectAll != null) {
                            SelectionPopoverDivider()
                            SelectionPopoverButton(
                                label = "전체 선택",
                                testTag = "nara-sel-all",
                                onClick = selectAll,
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun SelectionPopoverDivider() {
    Box(
        modifier = Modifier
            .width(AgentFlowBorder.hairline)
            .height(AgentFlowSpacing.s4u)
            .background(AgentFlowTokens.colors.line),
    )
}

@Composable
private fun SelectionPopoverButton(
    label: String,
    testTag: String,
    onClick: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.sm)
    val interactionSource = remember { MutableInteractionSource() }
    val focused by interactionSource.collectIsFocusedAsState()
    Box(
        modifier = Modifier
            .heightIn(min = NaraTouchMetrics.touchTarget)
            .clip(shape)
            .naraFocusBorder(focused, shape)
            .clickable(
                interactionSource = interactionSource,
                indication = null,
                role = Role.Button,
                onClick = onClick,
            )
            .padding(horizontal = AgentFlowSpacing.s3u)
            .testTag(testTag),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.labelLarge,
            color = tokens.fg,
            maxLines = 1,
            softWrap = false,
        )
    }
}

@Composable
fun NaraAnswerActionSurface(
    messageId: String,
    groups: List<NaraAnswerMenuGroup>,
    modifier: Modifier = Modifier,
    menuTitle: String? = null,
    selectionActive: Boolean = false,
    onMenuOpened: (() -> Unit)? = null,
    onMenuClosed: (() -> Unit)? = null,
    content: @Composable () -> Unit,
) {
    val nonEmptyGroups = remember(groups) { groups.filter { it.items.isNotEmpty() } }
    if (nonEmptyGroups.isEmpty()) {
        Box(modifier = modifier) { content() }
        return
    }
    val tokens = AgentFlowTokens.colors
    val configuration = LocalConfiguration.current
    val tier = resolveNaraLayoutTier(configuration.screenWidthDp, configuration.screenHeightDp)
    val useSheet = tier == NaraLayoutTier.PHONE || configuration.smallestScreenWidthDp < 600
    val openerFocusRequester = remember(messageId) { FocusRequester() }
    val touchCoordinator = remember(messageId) { NaraAnswerTouchCoordinator() }
    val interactionSource = remember { MutableInteractionSource() }
    val focused by interactionSource.collectIsFocusedAsState()
    var menuOpen by remember(messageId) { mutableStateOf(false) }
    val currentSelectionActive by rememberUpdatedState(selectionActive)
    val currentMenuOpen by rememberUpdatedState(menuOpen)
    val shape = RoundedCornerShape(AgentFlowRadius.md)

    val openMenu: () -> Unit = {
        onMenuOpened?.invoke()
        menuOpen = true
    }
    val currentOpenMenu by rememberUpdatedState(openMenu)
    val closeMenu: (restoreFocus: Boolean) -> Unit = { restoreFocus ->
        menuOpen = false
        onMenuClosed?.invoke()
        touchCoordinator.clearSuppression()
        if (restoreFocus) {
            runCatching { openerFocusRequester.requestFocus() }
        }
    }

    Box(
        modifier = modifier
            .fillMaxWidth()
            .clip(shape)
            .background(if (menuOpen) tokens.hov else tokens.bg.copy(alpha = 0f), shape)
            .naraFocusBorder(focused, shape)
            .focusRequester(openerFocusRequester)
            .focusable(interactionSource = interactionSource)
            .onPreviewKeyEvent { event ->
                if (event.type != KeyEventType.KeyDown) return@onPreviewKeyEvent false
                when {
                    event.key == Key.Menu || (event.isShiftPressed && event.key == Key.F10) -> {
                        touchCoordinator.clearSuppression()
                        openMenu()
                        true
                    }
                    event.key == Key.Escape && menuOpen -> {
                        closeMenu(true)
                        true
                    }
                    else -> false
                }
            }
            .pointerInput(messageId) {
                awaitEachGesture {
                    val down = awaitFirstDown(requireUnconsumed = true, pass = PointerEventPass.Main)
                    touchCoordinator.clearSuppression()
                    val selectionActiveAtDown = currentSelectionActive || touchCoordinator.hasActiveSelection()
                    val waitResult = withTimeoutOrNull(viewConfiguration.longPressTimeoutMillis) {
                        while (true) {
                            val event = awaitPointerEvent(PointerEventPass.Initial)
                            val change = event.changes.firstOrNull { it.id == down.id }
                                ?: return@withTimeoutOrNull LongPressWaitResult.CANCELLED
                            if (event.changes.any { it.id != down.id && it.pressed }) {
                                return@withTimeoutOrNull LongPressWaitResult.CANCELLED
                            }
                            if (!change.pressed) {
                                return@withTimeoutOrNull LongPressWaitResult.RELEASED
                            }
                            if ((change.position - down.position).getDistance() > viewConfiguration.touchSlop) {
                                return@withTimeoutOrNull LongPressWaitResult.MOVED
                            }
                        }
                    }
                    if (waitResult != null) return@awaitEachGesture
                    var dragged = false
                    var cancelled = false
                    while (true) {
                        val event = awaitPointerEvent(PointerEventPass.Initial)
                        val change = event.changes.firstOrNull { it.id == down.id }
                        if (change == null) {
                            cancelled = true
                            break
                        }
                        if (event.changes.any { it.id != down.id && it.pressed }) {
                            cancelled = true
                        }
                        if ((change.position - down.position).getDistance() > viewConfiguration.touchSlop) {
                            dragged = true
                        }
                        if (!change.pressed) {
                            break
                        }
                    }
                    if (!dragged && !cancelled && !selectionActiveAtDown && !currentMenuOpen) {
                        touchCoordinator.suppressWordSelection()
                        runCatching { openerFocusRequester.requestFocus() }
                        currentOpenMenu()
                    }
                }
            }
            .semantics {
                onLongClick(label = NaraMessageActionCopy.OPEN_MENU_ACTION_LABEL) {
                    touchCoordinator.clearSuppression()
                    openMenu()
                    true
                }
                customActions = listOf(
                    CustomAccessibilityAction(NaraMessageActionCopy.OPEN_MENU_ACTION_LABEL) {
                        touchCoordinator.clearSuppression()
                        openMenu()
                        true
                    },
                )
            },
    ) {
        CompositionLocalProvider(LocalNaraAnswerTouchCoordinator provides touchCoordinator) {
            content()
        }

        if (menuOpen && !useSheet) {
            DropdownMenu(
                expanded = true,
                onDismissRequest = { closeMenu(true) },
                shape = RoundedCornerShape(AgentFlowRadius.md),
                containerColor = tokens.sheetBg,
                border = BorderStroke(AgentFlowBorder.hairline, tokens.line),
                modifier = Modifier.testTag("answer-context-menu"),
            ) {
                nonEmptyGroups.forEachIndexed { groupIndex, group ->
                    if (groupIndex > 0) {
                        HorizontalDivider(color = tokens.line)
                    }
                    Text(
                        text = group.title,
                        style = MaterialTheme.typography.labelSmall,
                        color = tokens.fg3,
                        modifier = Modifier.padding(
                            horizontal = AgentFlowSpacing.s3u,
                            vertical = AgentFlowSpacing.s1_5u,
                        ),
                    )
                    group.items.forEach { item ->
                        DropdownMenuItem(
                            text = {
                                Column {
                                    Text(
                                        text = item.label,
                                        color = if (item.enabled) tokens.fg else tokens.fg4,
                                        maxLines = 2,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                    if (!item.subtitle.isNullOrBlank()) {
                                        Text(
                                            text = item.subtitle,
                                            style = MaterialTheme.typography.labelSmall,
                                            color = tokens.fg3,
                                        )
                                    }
                                }
                            },
                            enabled = item.enabled,
                            onClick = {
                                item.onClick()
                                closeMenu(true)
                            },
                            modifier = Modifier
                                .heightIn(min = NaraTouchMetrics.touchTarget)
                                .testTag("answer-menu-item-${item.id}"),
                        )
                    }
                }
            }
        }
    }

    if (menuOpen && useSheet) {
        AnswerMenuBottomDialog(
            title = menuTitle,
            sheetId = "answer-menu:$messageId",
            groups = nonEmptyGroups,
            onDismiss = { closeMenu(true) },
            onSelectItem = { item ->
                item.onClick()
                closeMenu(true)
            },
        )
    }
}

@Composable
private fun AnswerMenuBottomDialog(
    title: String?,
    sheetId: String,
    groups: List<NaraAnswerMenuGroup>,
    onDismiss: () -> Unit,
    onSelectItem: (NaraAnswerMenuItem) -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val controller = LocalNaraSheetController.current
    val currentOnDismiss by rememberUpdatedState(onDismiss)
    var admitted by remember(controller, sheetId) { mutableStateOf(controller == null) }
    DisposableEffect(controller, sheetId) {
        if (controller != null) {
            admitted = controller.openSheet(sheetId) { currentOnDismiss() }
        }
        onDispose {
            if (controller != null && admitted) {
                controller.clearSheetSlot(sheetId)
            }
        }
    }
    if (!admitted) return

    val dismissAction: () -> Unit = {
        if (controller != null) controller.closeSheet(sheetId) else currentOnDismiss()
    }
    val configuration = LocalConfiguration.current
    val maxSheetHeight = (configuration.screenHeightDp * 0.76f).dp.coerceAtLeast(240.dp)
    val sheetShape = RoundedCornerShape(
        topStart = AgentFlowRadius.sheetTop,
        topEnd = AgentFlowRadius.sheetTop,
    )

    Dialog(
        onDismissRequest = dismissAction,
        properties = DialogProperties(
            dismissOnBackPress = true,
            dismissOnClickOutside = true,
            usePlatformDefaultWidth = false,
        ),
    ) {
        LocalNaraBackHandler.current?.invoke(true, dismissAction)
        Column(
            modifier = Modifier
                .fillMaxSize()
                .background(tokens.scrim)
                .onPreviewKeyEvent { event ->
                    if (event.key == Key.Escape && event.type == KeyEventType.KeyDown) {
                        dismissAction()
                        true
                    } else {
                        false
                    }
                },
        ) {
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .weight(1f)
                    .clickable(
                        interactionSource = remember { MutableInteractionSource() },
                        indication = null,
                        onClickLabel = "닫기",
                        onClick = dismissAction,
                    ),
            )
            Box(
                modifier = Modifier
                    .align(Alignment.CenterHorizontally)
                    .fillMaxWidth()
                    .widthIn(max = 640.dp)
                    .heightIn(max = maxSheetHeight)
                    .background(tokens.sheetBg, sheetShape)
                    .testTag("answer-context-menu"),
            ) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .navigationBarsPadding()
                        .imePadding()
                        .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s1u),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                ) {
                    Box(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(top = AgentFlowSpacing.s1u),
                        contentAlignment = Alignment.Center,
                    ) {
                        Box(
                            modifier = Modifier
                                .width(36.dp)
                                .height(4.dp)
                                .clip(RoundedCornerShape(AgentFlowRadius.pill))
                                .background(tokens.line2),
                        )
                    }
                    if (!title.isNullOrBlank()) {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .heightIn(min = NaraTouchMetrics.touchTarget),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                        ) {
                            Text(
                                text = title,
                                style = MaterialTheme.typography.headlineSmall,
                                color = tokens.fg,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier
                                    .weight(1f)
                                    .semantics { heading() },
                            )
                            IconButton(
                                onClick = dismissAction,
                                modifier = Modifier.size(NaraTouchMetrics.touchTarget),
                            ) {
                                Icon(
                                    imageVector = DsIcons.Close,
                                    contentDescription = "닫기",
                                    tint = tokens.fg2,
                                )
                            }
                        }
                    }
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .weight(1f, fill = false)
                            .verticalScroll(rememberScrollState())
                            .padding(bottom = AgentFlowSpacing.s2u),
                        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
                    ) {
                        groups.forEachIndexed { groupIndex, group ->
                            if (groupIndex > 0) {
                                HorizontalDivider(
                                    color = tokens.line,
                                    modifier = Modifier.padding(vertical = AgentFlowSpacing.s1_5u),
                                )
                            }
                            Text(
                                text = group.title,
                                style = MaterialTheme.typography.labelSmall,
                                color = tokens.fg3,
                                modifier = Modifier.padding(
                                    horizontal = AgentFlowSpacing.s2u,
                                    vertical = AgentFlowSpacing.s1u,
                                ),
                            )
                            group.items.forEach { item ->
                                val itemShape = RoundedCornerShape(AgentFlowRadius.md)
                                Column(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .heightIn(min = NaraTouchMetrics.touchTarget)
                                        .clip(itemShape)
                                        .clickable(
                                            enabled = item.enabled,
                                            role = Role.Button,
                                            onClick = { onSelectItem(item) },
                                        )
                                        .padding(
                                            horizontal = AgentFlowSpacing.s2u,
                                            vertical = AgentFlowSpacing.s2_5u,
                                        )
                                        .testTag("answer-menu-item-${item.id}"),
                                    verticalArrangement = Arrangement.Center,
                                ) {
                                    Text(
                                        text = item.label,
                                        style = MaterialTheme.typography.bodyMedium,
                                        color = if (item.enabled) tokens.fg else tokens.fg4,
                                    )
                                    if (!item.subtitle.isNullOrBlank()) {
                                        Text(
                                            text = item.subtitle,
                                            style = MaterialTheme.typography.labelSmall,
                                            color = tokens.fg3,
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
}
