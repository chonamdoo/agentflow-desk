package com.agentflow.mobile.viewmodel

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.domain.repository.FileRestore
import com.agentflow.mobile.domain.repository.RestorePoint
import com.agentflow.mobile.domain.repository.RestoreResult
import com.agentflow.mobile.domain.repository.RestoreTimeline
import dagger.hilt.android.lifecycle.HiltViewModel
import javax.inject.Inject
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

internal data class RestoreOutcome(val point: RestorePoint, val result: RestoreResult)

internal data class FileRestoreState(
    val open: Boolean = false,
    val timeline: Loadable<RestoreTimeline> = Loadable.Idle,
    val chosen: RestorePoint? = null,
    val confirming: RestorePoint? = null,
    val running: Boolean = false,
    val outcome: RestoreOutcome? = null,
)

internal class SessionFileRestore(
    private val scope: CoroutineScope,
    private val files: FileRestore,
    private val host: HostProfile,
    private val session: String,
) {
    private val mutable = MutableStateFlow(FileRestoreState())
    val state = mutable.asStateFlow()
    val viewOnly = !MobileScope.isMobileOwner(host.scope)
    private var reading: Job? = null

    fun open() {
        if (mutable.value.running) return
        mutable.update { it.copy(open = true, timeline = Loadable.Loading, chosen = null, confirming = null) }
        reading?.cancel()
        reading = scope.launch {
            val timeline = files.timeline(host, session).fold(
                onSuccess = { Loadable.Loaded(it) },
                onFailure = { Loadable.Failed(it.message?.takeIf(String::isNotBlank) ?: "시점을 불러오지 못했어요.") },
            )
            mutable.update { it.copy(timeline = timeline) }
        }
    }

    fun close() {
        reading?.cancel()
        mutable.update { it.copy(open = false, chosen = null) }
    }

    fun choose(point: RestorePoint) = mutable.update { it.copy(chosen = point) }

    fun ask() {
        if (viewOnly) return
        mutable.update { if (it.chosen == null) it else it.copy(open = false, chosen = null, confirming = it.chosen) }
    }

    fun cancel() = mutable.update { it.copy(confirming = null) }

    fun confirm() {
        val point = mutable.value.confirming ?: return
        if (mutable.value.running) return
        mutable.update { it.copy(confirming = null, running = true, outcome = null) }
        scope.launch {
            val result = files.restore(host, session, point.turnId)
            mutable.update { it.copy(running = false, outcome = RestoreOutcome(point, result)) }
        }
    }

    fun acknowledge() = mutable.update { it.copy(outcome = null) }
}

@HiltViewModel
class FileRestoreViewModel @Inject constructor(private val files: FileRestore) : ViewModel() {
    private data class Target(val host: HostProfile, val session: String)

    private val works = mutableMapOf<Target, SessionFileRestore>()
    private val mutableMessages = MutableSharedFlow<String>(extraBufferCapacity = 4)
    val messages = mutableMessages.asSharedFlow()

    internal fun of(host: HostProfile, session: String): SessionFileRestore {
        works.entries.removeAll { (target, work) ->
            target.host != host && work.state.value.run { !running && outcome == null }
        }
        return works.getOrPut(Target(host, session)) { SessionFileRestore(viewModelScope, files, host, session) }
    }

    fun announce(message: String) {
        mutableMessages.tryEmit(message)
    }
}
