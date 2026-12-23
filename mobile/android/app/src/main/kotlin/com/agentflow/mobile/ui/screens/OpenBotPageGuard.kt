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
import com.agentflow.mobile.core.model.BotPageSummary
import kotlinx.coroutines.delay

private const val EXPIRY_CHECK_MS = 15_000L

internal data class PageClock(val wallMs: Long, val monotonicMs: Long)

internal fun pageTimeLeftMs(expiresAt: Long, opened: PageClock, now: PageClock): Long =
    expiresAt - opened.wallMs - maxOf(now.wallMs - opened.wallMs, now.monotonicMs - opened.monotonicMs)

private fun deviceClock() = PageClock(System.currentTimeMillis(), SystemClock.elapsedRealtime())

@Composable
internal fun OpenBotPageGuard(
    page: BotPageSummary,
    onExpired: (String) -> Unit,
    onShownAgain: () -> Unit,
    clock: () -> PageClock = ::deviceClock,
) {
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    val opened = remember(page.pageId, page.expiresAt) { clock() }
    val expired by rememberUpdatedState(onExpired)
    val shownAgain by rememberUpdatedState(onShownAgain)
    LaunchedEffect(lifecycle, page.pageId, page.expiresAt) {
        var shownBefore = false
        lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) {
            if (shownBefore) shownAgain()
            shownBefore = true
            val expiresAt = page.expiresAt ?: return@repeatOnLifecycle
            var left = pageTimeLeftMs(expiresAt, opened, clock())
            while (left > 0) {
                delay(minOf(left, EXPIRY_CHECK_MS))
                left = pageTimeLeftMs(expiresAt, opened, clock())
            }
            expired(page.pageId)
        }
    }
}
