package com.agentflow.mobile.viewmodel

import android.os.SystemClock
import com.agentflow.mobile.core.model.BotPageBundle
import com.agentflow.mobile.core.model.BotPageDeadline
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.domain.repository.BotParityRepository
import com.agentflow.mobile.domain.repository.ParityFailureException
import kotlinx.collections.immutable.toImmutableList
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

internal class OpenBotPageWatch(
    private val scope: CoroutineScope,
    private val repository: BotParityRepository,
    private val events: () -> Flow<DeskRealtimeEvent>,
    private val state: MutableStateFlow<BotParityUiState>,
) {
    private class Watched(val host: HostProfile, val botId: String, val pageId: String)

    private var watched: Watched? = null
    private var listening: Job? = null
    private var shownOnScreen = true
    private var lastCheck = 0L

    fun watch(host: HostProfile, botId: String, pageId: String) {
        stop()
        watched = Watched(host, botId, pageId)
        listen()
    }

    fun stop() {
        watched = null
        silence()
    }

    fun visible(shown: Boolean) {
        shownOnScreen = shown
        if (shown) listen() else silence()
    }

    private fun listen() {
        val page = watched ?: return
        if (!shownOnScreen || listening != null) return
        listening = scope.launch {
            events().collect { event ->
                if (event is DeskRealtimeEvent.Reconnected ||
                    (event is DeskRealtimeEvent.BotPageUpdated && event.botId == page.botId && event.pageId == page.pageId)
                ) {
                    check(page)
                }
            }
        }
    }

    private fun silence() {
        listening?.cancel()
        listening = null
    }

    fun recheck() {
        val page = watched ?: return
        scope.launch { check(page) }
    }

    fun expire(pageId: String) {
        if (watched?.pageId == pageId) drop(pageId, "page_expired")
    }

    private suspend fun check(page: Watched) {
        val turn = ++lastCheck
        val asked = askedNow()
        val result = repository.loadPageBundle(page.host, page.botId, page.pageId)
        if (watched !== page || state.value.selectedPageBundle?.page?.pageId != page.pageId) return
        result.onSuccess { bundle ->
            if (turn != lastCheck) return
            val marked = bundle.markedFrom(asked)
            state.update { it.copy(selectedPageBundle = marked) }
        }.onFailure { error ->
            val failure = error as? ParityFailureException
            if (failure?.isGone == true) {
                drop(page.pageId, failure.code)
                reloadList(page)
            } else if (failure?.httpStatus == 401 || failure?.httpStatus == 403) {
                drop(page.pageId, if (failure.httpStatus == 401) "unauthorized" else "forbidden")
            }
        }
    }

    private fun drop(pageId: String, code: String) {
        stop()
        state.update {
            if (it.selectedPageBundle?.page?.pageId != pageId) {
                it
            } else {
                it.copy(selectedPageBundle = null, pagesError = closedPageReason(code))
            }
        }
    }

    private fun reloadList(page: Watched) {
        scope.launch {
            repository.loadPages(page.host, page.botId).onSuccess { pages ->
                state.update {
                    if (it.hostId == page.host.id && it.botId == page.botId) it.copy(pages = pages.toImmutableList()) else it
                }
            }
        }
    }
}

internal data class AskedAt(val wallMs: Long, val monotonicMs: Long)

internal fun askedNow() = AskedAt(System.currentTimeMillis(), SystemClock.elapsedRealtime())

internal fun BotPageBundle.markedFrom(asked: AskedAt): BotPageBundle {
    val expiresAt = page.expiresAt ?: return this
    val endsAtMs = serverLifetimeMs?.let { asked.wallMs + it } ?: expiresAt
    return copy(deadline = BotPageDeadline(endsAtMs, asked.wallMs, asked.monotonicMs))
}

internal fun closedPageReason(code: String) = when (code) {
    "page_revoked" -> "철회된 자료라 화면에서 지웠습니다."
    "page_expired" -> "만료된 자료라 화면에서 지웠습니다."
    "unauthorized" -> "인증이 만료되어 미리보기를 닫았습니다. 다시 연결해 주세요."
    "forbidden" -> "접근 권한이 없어 미리보기를 닫았습니다."
    else -> "더 이상 볼 수 없는 자료라 화면에서 지웠습니다."
}
