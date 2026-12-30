package com.agentflow.mobile.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyItemScope
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.nestedscroll.NestedScrollConnection
import androidx.compose.ui.input.nestedscroll.NestedScrollSource
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.launch
import com.agentflow.mobile.core.designsystem.components.BotCharacter
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacySpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotIdentity

@Composable
fun ScreenList(
    modifier: Modifier = Modifier,
    spacing: Dp = AgentFlowSpacing.s3u,
    bottomPadding: Dp = AgentFlowSpacing.s8u,
    applyImePadding: Boolean = true,
    state: LazyListState = rememberLazyListState(),
    horizontalPadding: Dp = AgentFlowSpacing.s4u,
    content: LazyListScope.() -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    LazyColumn(
        state = state,
        modifier = modifier
            .fillMaxSize()
            .background(tokens.bg)
            .let { if (applyImePadding) it.imePadding() else it },
        contentPadding = PaddingValues(
            start = horizontalPadding,
            end = horizontalPadding,
            top = AgentFlowSpacing.s1u,
            bottom = bottomPadding,
        ),
        verticalArrangement = Arrangement.spacedBy(spacing),
        content = content,
    )
}

internal class ChatFollowState {
    var followLatest by mutableStateOf(true)
        private set

    fun onUserScroll() { followLatest = false }

    fun onScrollTowardEnd(atEnd: Boolean) { followLatest = atEnd }

    fun requestFollow() { followLatest = true }

    fun shouldScroll(scrolling: Boolean) = followLatest && !scrolling
}

private class KeyIndexRegistry {
    var indices: Map<Any, Int> = emptyMap()

    fun indexOf(key: Any): Int? = indices[key]
}

private class KeyIndexedLazyListScope(
    private val delegate: LazyListScope,
    private val registry: KeyIndexRegistry,
) : LazyListScope {
    private val recorded = HashMap<Any, Int>()
    private var nextIndex = 0

    override fun item(
        key: Any?,
        contentType: Any?,
        content: @Composable LazyItemScope.() -> Unit,
    ) {
        if (key != null) {
            recorded[key] = nextIndex
        }
        nextIndex += 1
        delegate.item(key = key, contentType = contentType, content = content)
    }

    override fun items(
        count: Int,
        key: ((index: Int) -> Any)?,
        contentType: (index: Int) -> Any?,
        itemContent: @Composable LazyItemScope.(index: Int) -> Unit,
    ) {
        if (key != null) {
            for (i in 0 until count) {
                recorded[key(i)] = nextIndex + i
            }
        }
        nextIndex += count
        delegate.items(count = count, key = key, contentType = contentType, itemContent = itemContent)
    }

    fun finish() {
        registry.indices = recorded
    }
}

@Composable
fun ChatScreenList(
    conversationKey: String?,
    hasMessages: Boolean,
    modifier: Modifier = Modifier,
    spacing: Dp = AgentFlowSpacing.s3u,
    bottomPadding: Dp = AgentFlowSpacing.s6u,
    scrollToLatestSignal: Int = 0,
    focus: ChatFocus? = null,
    showScrollToEndPill: Boolean = true,
    latestMessageKey: Any? = null,
    onScrollToEndStateChanged: ((visible: Boolean, scrollToEnd: () -> Unit) -> Unit)? = null,
    onHasNewResponseChanged: ((Boolean) -> Unit)? = null,
    initialScrollPosition: Pair<Int, Int>? = null,
    onScrollPositionChanged: ((Int, Int) -> Unit)? = null,
    overlayContent: (@Composable BoxScope.(LazyListState, (Any) -> Int?, () -> Unit) -> Unit)? = null,
    content: LazyListScope.() -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val state = rememberLazyListState()
    val follow = remember(conversationKey) { ChatFollowState() }
    val keyRegistry = remember(conversationKey) { KeyIndexRegistry() }
    val scope = rememberCoroutineScope()
    val density = LocalDensity.current
    val scrollToEnd = remember(conversationKey, density) {
        with(density) {
            ScrollToEndTracker(
                revealDistance = ScrollToEndMetrics.revealDistance.toPx(),
                hideDistance = ScrollToEndMetrics.hideDistance.toPx(),
                minimumViewport = ScrollToEndMetrics.minimumViewport.toPx(),
                coveredHeight = (ScrollToEndMetrics.touchHeight + ScrollToEndMetrics.bottomInset).toPx(),
            )
        }
    }
    val gestures = remember(conversationKey, state) {
        object : NestedScrollConnection {
            override fun onPreScroll(available: Offset, source: NestedScrollSource): Offset {
                if (source == NestedScrollSource.UserInput && available.y != 0f) follow.onUserScroll()
                return Offset.Zero
            }

            override fun onPostScroll(consumed: Offset, available: Offset, source: NestedScrollSource): Offset {
                if (consumed.y < 0f || available.y < 0f) follow.onScrollTowardEnd(!state.canScrollForward)
                return Offset.Zero
            }
        }
    }
    var restoredScrollKey by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(conversationKey, hasMessages, initialScrollPosition, scrollToLatestSignal, focus?.key) {
        if (conversationKey == null || restoredScrollKey == conversationKey) return@LaunchedEffect
        val target = initialScrollPosition
        if (target == null || scrollToLatestSignal > 0 || focus != null) {
            restoredScrollKey = conversationKey
            return@LaunchedEffect
        }
        if (hasMessages && state.layoutInfo.totalItemsCount > target.first) {
            follow.onUserScroll()
            state.scrollToItem(target.first, target.second)
            restoredScrollKey = conversationKey
        }
    }
    LaunchedEffect(conversationKey, state, onScrollPositionChanged, restoredScrollKey) {
        val callback = onScrollPositionChanged ?: return@LaunchedEffect
        if (conversationKey.isNullOrBlank() || restoredScrollKey != conversationKey) return@LaunchedEffect
        snapshotFlow { state.firstVisibleItemIndex to state.firstVisibleItemScrollOffset }
            .distinctUntilChanged()
            .collect { (index, offset) -> callback(index, offset) }
    }
    LaunchedEffect(conversationKey, scrollToLatestSignal) {
        if (scrollToLatestSignal <= 0) return@LaunchedEffect
        scrollToEnd.clearNewResponse()
        follow.requestFollow()
        val last = state.layoutInfo.totalItemsCount - 1
        if (last >= 0) {
            state.scrollToItem(last)
        }
    }
    var lastSeenMessageKey by remember(conversationKey) { mutableStateOf(latestMessageKey) }
    LaunchedEffect(conversationKey, latestMessageKey) {
        if (latestMessageKey != null && latestMessageKey != lastSeenMessageKey) {
            lastSeenMessageKey = latestMessageKey
            if (!follow.followLatest) {
                scrollToEnd.markNewResponse()
            }
        }
    }
    ChatFocusEffect(conversationKey, focus, state, follow)
    LaunchedEffect(conversationKey, hasMessages, follow.followLatest) {
        if (!hasMessages || !follow.followLatest) return@LaunchedEffect
        snapshotFlow { state.layoutInfo to state.isScrollInProgress }.collect { (layout, scrolling) ->
            val usableViewport = layout.viewportSize.height - layout.beforeContentPadding - layout.afterContentPadding
            if (usableViewport > 0 && layout.totalItemsCount > 0 && follow.shouldScroll(scrolling) && state.canScrollForward) {
                state.scrollToItem(layout.totalItemsCount - 1)
            }
        }
    }
    LaunchedEffect(scrollToEnd, state) {
        val fromEnd = DistanceFromEnd()
        snapshotFlow { state.layoutInfo }.collect { scrollToEnd.scrolled(fromEnd.measure(it)) }
    }
    LaunchedEffect(scrollToEnd, hasMessages, follow.followLatest) {
        scrollToEnd.setEnabled(hasMessages && !follow.followLatest)
    }
    val scrollToEndAction = remember(follow, scope, state, scrollToEnd) {
        {
            scrollToEnd.clearNewResponse()
            follow.requestFollow()
            scope.launch { state.moveToEnd() }
            Unit
        }
    }
    LaunchedEffect(scrollToEnd.isShown, onScrollToEndStateChanged, scrollToEndAction) {
        onScrollToEndStateChanged?.invoke(scrollToEnd.isShown, scrollToEndAction)
    }
    LaunchedEffect(scrollToEnd.hasNewResponse, onHasNewResponseChanged) {
        onHasNewResponseChanged?.invoke(scrollToEnd.hasNewResponse)
    }
    CompositionLocalProvider(LocalScrollToEndTracker provides scrollToEnd) {
        Box(
            modifier = modifier
                .fillMaxSize()
                .background(tokens.bg)
                .nestedScroll(gestures)
                .onGloballyPositioned { scrollToEnd.viewportMoved(it.boundsInWindow()) },
        ) {
            ScreenList(
                state = state,
                spacing = spacing,
                bottomPadding = bottomPadding,
                applyImePadding = false,
            ) {
                val indexedScope = KeyIndexedLazyListScope(this, keyRegistry)
                indexedScope.content()
                indexedScope.item(key = "chat-end") { Spacer(Modifier.height(AgentFlowLegacySpacing.dp1)) }
                indexedScope.finish()
            }
            if (state.canScrollBackward) {
                Box(
                    modifier = Modifier
                        .align(Alignment.TopCenter)
                        .fillMaxWidth()
                        .height(20.dp)
                        .background(
                            Brush.verticalGradient(
                                colors = listOf(tokens.bg, Color.Transparent),
                            ),
                        ),
                )
            }
            if (state.canScrollForward) {
                Box(
                    modifier = Modifier
                        .align(Alignment.BottomCenter)
                        .fillMaxWidth()
                        .height(28.dp)
                        .background(
                            Brush.verticalGradient(
                                colors = listOf(Color.Transparent, tokens.bg),
                            ),
                        ),
                )
            }
            if (showScrollToEndPill) {
                ScrollToEndPill(
                    visible = scrollToEnd.isShown,
                    hasNewResponse = scrollToEnd.hasNewResponse,
                    onClick = scrollToEndAction,
                    modifier = Modifier.align(Alignment.BottomCenter),
                )
            }
            overlayContent?.invoke(this, state, keyRegistry::indexOf, follow::onUserScroll)
        }
    }
}

@Composable
fun BotAvatar(
    seed: String,
    state: BotCharacterState,
    modifier: Modifier = Modifier,
    size: Dp = AgentFlowLegacySpacing.dp44,
    ground: Color = AgentFlowTokens.colors.s1,
) {
    val identity = BotIdentity.of(seed)
    BotCharacter(
        state = state,
        silhouette = identity.silhouette,
        hueSlot = identity.hue,
        preset = identity.preset,
        groundColor = ground,
        size = size,
        modifier = modifier,
    )
}
