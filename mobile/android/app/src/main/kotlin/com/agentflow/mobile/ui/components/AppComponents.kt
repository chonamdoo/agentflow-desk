package com.agentflow.mobile.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.nestedscroll.NestedScrollConnection
import androidx.compose.ui.input.nestedscroll.NestedScrollSource
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.BotCharacter
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotIdentity

@Composable
fun ScreenList(
    modifier: Modifier = Modifier,
    spacing: Dp = 12.dp,
    bottomPadding: Dp = 48.dp,
    applyImePadding: Boolean = true,
    state: LazyListState = rememberLazyListState(),
    content: LazyListScope.() -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    LazyColumn(
        state = state,
        modifier = modifier
            .fillMaxSize()
            .background(tokens.bg)
            .let { if (applyImePadding) it.imePadding() else it },
        contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 12.dp, bottom = bottomPadding),
        verticalArrangement = Arrangement.spacedBy(spacing),
        content = content,
    )
}

internal class ChatFollowState {
    var followLatest by mutableStateOf(true)
        private set

    fun onUserScroll() { followLatest = false }

    fun onScrollTowardEnd(atEnd: Boolean) { followLatest = atEnd }

    fun shouldScroll(scrolling: Boolean) = followLatest && !scrolling
}

@Composable
fun ChatScreenList(
    conversationKey: String?,
    hasMessages: Boolean,
    modifier: Modifier = Modifier,
    spacing: Dp = 12.dp,
    bottomPadding: Dp = 24.dp,
    content: LazyListScope.() -> Unit,
) {
    val state = rememberLazyListState()
    val follow = remember(conversationKey) { ChatFollowState() }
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
    LaunchedEffect(conversationKey, hasMessages, follow.followLatest) {
        if (!hasMessages || !follow.followLatest) return@LaunchedEffect
        snapshotFlow { state.layoutInfo to state.isScrollInProgress }.collect { (layout, scrolling) ->
            if (layout.totalItemsCount > 0 && follow.shouldScroll(scrolling) && state.canScrollForward) {
                state.scrollToItem(layout.totalItemsCount - 1)
            }
        }
    }
    ScreenList(
        modifier = modifier.nestedScroll(gestures),
        state = state,
        spacing = spacing,
        bottomPadding = bottomPadding,
        applyImePadding = false,
    ) {
        content()
        item(key = "chat-end") { Spacer(Modifier.height(1.dp)) }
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
        groundColor = ground,
        size = size,
        modifier = modifier,
    )
}
