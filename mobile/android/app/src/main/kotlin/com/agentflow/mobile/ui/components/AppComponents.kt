package com.agentflow.mobile.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.scrollable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.KeyboardArrowDown
import androidx.compose.material3.Icon
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.nestedscroll.NestedScrollConnection
import androidx.compose.ui.input.nestedscroll.NestedScrollSource
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch
import com.agentflow.mobile.core.designsystem.components.BotCharacter
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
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

@Composable
fun ChatScreenList(
    conversationKey: String?,
    hasMessages: Boolean,
    modifier: Modifier = Modifier,
    spacing: Dp = AgentFlowSpacing.s3u,
    bottomPadding: Dp = AgentFlowSpacing.s6u,
    scrollToLatestSignal: Int = 0,
    focus: ChatFocus? = null,
    content: LazyListScope.() -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val state = rememberLazyListState()
    val follow = remember(conversationKey) { ChatFollowState() }
    val scope = rememberCoroutineScope()
    val awayFromEnd by remember(state, follow) {
        derivedStateOf {
            !follow.followLatest && state.canScrollForward &&
                state.layoutInfo.visibleItemsInfo.lastOrNull()?.key != "chat-end"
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
    LaunchedEffect(conversationKey, scrollToLatestSignal) {
        if (scrollToLatestSignal <= 0) return@LaunchedEffect
        follow.requestFollow()
        val last = state.layoutInfo.totalItemsCount - 1
        if (last >= 0) {
            state.scrollToItem(last)
        }
    }
    ChatFocusEffect(conversationKey, focus, state, follow)
    LaunchedEffect(conversationKey, hasMessages, follow.followLatest) {
        if (!hasMessages || !follow.followLatest) return@LaunchedEffect
        snapshotFlow { state.layoutInfo to state.isScrollInProgress }.collect { (layout, scrolling) ->
            if (layout.totalItemsCount > 0 && follow.shouldScroll(scrolling) && state.canScrollForward) {
                state.scrollToItem(layout.totalItemsCount - 1)
            }
        }
    }
    val jumpSize = AgentFlowSpacing.s8u
    val jumpBottomInset = AgentFlowSpacing.s3u
    val jumpArea = AgentFlowSpacing.s1u + jumpSize + jumpBottomInset
    BoxWithConstraints(modifier = modifier.fillMaxSize().background(tokens.bg).nestedScroll(gestures)) {
        val showJumpToBottom = awayFromEnd && maxHeight >= jumpArea * 2
        ScreenList(
            modifier = Modifier.padding(bottom = if (showJumpToBottom) jumpArea else 0.dp),
            state = state,
            spacing = spacing,
            bottomPadding = bottomPadding,
            applyImePadding = false,
        ) {
            content()
            item(key = "chat-end") { Spacer(Modifier.height(AgentFlowLegacySpacing.dp1)) }
        }
        if (showJumpToBottom) {
            Spacer(
                Modifier.align(Alignment.BottomCenter).fillMaxWidth().height(jumpArea)
                    .scrollable(state, Orientation.Vertical, reverseDirection = true),
            )
            Box(
                modifier = Modifier
                    .align(Alignment.BottomEnd)
                    .padding(end = AgentFlowSpacing.s4u, bottom = jumpBottomInset)
                    .size(jumpSize)
                    .clip(CircleShape)
                    .background(tokens.s2, CircleShape)
                    .border(AgentFlowBorder.hairline, tokens.line2, CircleShape)
                    .clickable(role = Role.Button, onClickLabel = "맨 아래로 이동") {
                        follow.requestFollow()
                        val last = state.layoutInfo.totalItemsCount - 1
                        if (last >= 0) {
                            scope.launch { state.animateScrollToItem(last) }
                        }
                    },
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = Icons.Rounded.KeyboardArrowDown,
                    contentDescription = "맨 아래로 이동",
                    tint = tokens.fg,
                    modifier = Modifier.size(22.dp),
                )
            }
        }
    }
}

@Composable
fun BotAvatar(
    seed: String,
    state: BotCharacterState,
    modifier: Modifier = Modifier,
    size: Dp = 44.dp,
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
