package com.agentflow.mobile.ui.components

import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.withFrameNanos
import kotlinx.coroutines.flow.first

data class ChatFocus(val key: String, val itemsBelow: Int)

@Composable
internal fun ChatFocusEffect(
    conversationKey: String?,
    focus: ChatFocus?,
    state: LazyListState,
    follow: ChatFollowState,
) {
    var shown by rememberSaveable(conversationKey, focus?.key) { mutableStateOf(false) }
    var followed by rememberSaveable(conversationKey, focus?.key) { mutableStateOf(false) }
    val latest by rememberUpdatedState(focus)
    LaunchedEffect(conversationKey, focus?.key) {
        if (latest == null) return@LaunchedEffect
        if (!followed) follow.onUserScroll()
        if (!shown) {
            withFrameNanos { }
            val index = snapshotFlow {
                latest?.let { state.layoutInfo.totalItemsCount - 1 - it.itemsBelow } ?: -1
            }.first { it >= 0 }
            state.scrollToItem(index)
            shown = true
        }
        snapshotFlow { follow.followLatest }.collect { followed = it }
    }
}
