package com.agentflow.mobile.ui.screens

import android.os.SystemClock
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import com.agentflow.mobile.core.model.BotPageDeadline
import com.agentflow.mobile.core.model.BotPageSummary
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.delay

private const val EXPIRY_CHECK_MS = 15_000L

internal data class PageClock(val wallMs: Long, val monotonicMs: Long)

internal fun pageTimeLeftMs(expiresAt: Long, opened: PageClock, now: PageClock): Long =
    expiresAt - opened.wallMs - maxOf(now.wallMs - opened.wallMs, now.monotonicMs - opened.monotonicMs)

private fun deviceClock() = PageClock(System.currentTimeMillis(), SystemClock.elapsedRealtime())

@Composable
internal fun OpenBotPageVisibility(onVisible: (Boolean) -> Unit) {
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    val visible by rememberUpdatedState(onVisible)
    LaunchedEffect(lifecycle) {
        lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) {
            visible(true)
            try {
                awaitCancellation()
            } finally {
                visible(false)
            }
        }
    }
}

@Composable
internal fun OpenBotPageGuard(
    page: BotPageSummary,
    onExpired: (String) -> Unit,
    onShownAgain: () -> Unit,
    deadline: BotPageDeadline? = null,
    clock: () -> PageClock = ::deviceClock,
) {
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    val opened = remember(page.pageId, page.expiresAt) { clock() }
    val anchor = deadline?.let { PageClock(it.markedWallMs, it.markedMonotonicMs) } ?: opened
    val endsAt = deadline?.endsAtMs ?: page.expiresAt
    val expired by rememberUpdatedState(onExpired)
    val shownAgain by rememberUpdatedState(onShownAgain)
    LaunchedEffect(lifecycle, page.pageId, endsAt, anchor) {
        var shownBefore = false
        lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) {
            if (shownBefore) shownAgain()
            shownBefore = true
            val end = endsAt ?: return@repeatOnLifecycle
            var left = pageTimeLeftMs(end, anchor, clock())
            while (left > 0) {
                delay(minOf(left, EXPIRY_CHECK_MS))
                left = pageTimeLeftMs(end, anchor, clock())
            }
            expired(page.pageId)
        }
    }
}
