package com.agentflow.mobile.viewmodel

import androidx.compose.runtime.Immutable
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.model.ArtifactHtmlPreview
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.SessionArtifactPreview
import com.agentflow.mobile.core.model.SessionArtifactSummary
import com.agentflow.mobile.core.model.SessionHtmlArtifacts
import com.agentflow.mobile.core.model.SessionHtmlPreviewError
import com.agentflow.mobile.core.model.SessionOverviewData
import com.agentflow.mobile.core.model.SessionOverviewFormatter
import com.agentflow.mobile.domain.repository.SessionOverviewRepository
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import dagger.hilt.android.lifecycle.HiltViewModel
import javax.inject.Inject
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

@Immutable
sealed interface SessionHtmlPreviewState {
    data object Loading : SessionHtmlPreviewState

    @Immutable
    data class Loaded(val preview: ArtifactHtmlPreview) : SessionHtmlPreviewState

    @Immutable
    data class Error(
        val message: String,
        val httpStatus: Int? = null,
        val errorCode: String? = null,
    ) : SessionHtmlPreviewState
}

@Immutable
data class SessionOverviewUiState(
    val sessionId: String? = null,
    val hostKey: String? = null,
    val data: SessionOverviewData = SessionOverviewData(),
    val isLoading: Boolean = false,
    val isOffline: Boolean = false,
    val isRevoked: Boolean = false,
    val hostSwitcherOpen: Boolean = false,
    val flowSheetOpen: Boolean = false,
    val artifactsSheetOpen: Boolean = false,
    val githubSheetOpen: Boolean = false,
    val todoSheetOpen: Boolean = false,
    val artifactPreview: SessionArtifactPreview? = null,
    val artifactPreviewLoading: Boolean = false,
    val artifactPreviewError: String? = null,
    val htmlPreviewsByArtifactId: Map<String, SessionHtmlPreviewState> = emptyMap(),
    val htmlPreviewEpoch: Long = 0L,
)

@HiltViewModel
class SessionOverviewViewModel @Inject constructor(
    private val repository: SessionOverviewRepository,
) : ViewModel() {
    private val mutableState = MutableStateFlow(SessionOverviewUiState())
    val state: StateFlow<SessionOverviewUiState> = mutableState.asStateFlow()

    private var loadJob: Job? = null
    private var previewJob: Job? = null
    private val htmlPreviewJobs = mutableMapOf<String, Job>()
    private var activeHost: HostProfile? = null
    private var activeSessionId: String? = null
    private var activeAccountKey: String? = null
    private var generation: Long = 0L
    private var previewGeneration: Long = 0L
    private var htmlPreviewEpoch: Long = 0L

    private fun hostScopeKey(host: HostProfile?, accountKey: String?): String? =
        host?.let {
            listOf(
                it.id,
                it.baseUrl,
                it.environmentId.orEmpty(),
                it.scope,
                it.pairedAtEpochMs.toString(),
                accountKey.orEmpty(),
            ).joinToString("|")
        }

    private fun cancelHtmlPreviewJobs() {
        htmlPreviewJobs.values.forEach { it.cancel() }
        htmlPreviewJobs.clear()
    }

    private fun purgeSensitiveArtifacts(
        hostKey: String?,
        sessionId: String?,
        offline: Boolean,
        revoked: Boolean,
    ) {
        loadJob?.cancel()
        previewJob?.cancel()
        cancelHtmlPreviewJobs()
        generation += 1L
        previewGeneration += 1L
        htmlPreviewEpoch += 1L
        mutableState.value = SessionOverviewUiState(
            sessionId = sessionId,
            hostKey = hostKey,
            data = SessionOverviewData(sessionId = sessionId.orEmpty()),
            isLoading = false,
            isOffline = offline,
            isRevoked = revoked,
            htmlPreviewsByArtifactId = emptyMap(),
            htmlPreviewEpoch = htmlPreviewEpoch,
        )
    }

    fun bindSession(
        host: HostProfile?,
        sessionId: String?,
        offline: Boolean = false,
        revoked: Boolean = false,
        accountKey: String? = null,
    ) {
        val nextHostKey = hostScopeKey(host, accountKey)
        val nextSessionId = sessionId?.trim()?.takeIf { it.isNotEmpty() }
        val prevState = mutableState.value
        val identityChanged = nextHostKey != prevState.hostKey || nextSessionId != prevState.sessionId
        val availabilityChanged = offline != prevState.isOffline || revoked != prevState.isRevoked
        activeHost = host
        activeSessionId = nextSessionId
        activeAccountKey = accountKey
        if (!identityChanged && !availabilityChanged) {
            return
        }
        if (host == null || nextSessionId == null || offline || revoked) {
            purgeSensitiveArtifacts(
                hostKey = nextHostKey,
                sessionId = nextSessionId,
                offline = offline,
                revoked = revoked,
            )
            return
        }
        loadJob?.cancel()
        previewJob?.cancel()
        cancelHtmlPreviewJobs()
        generation += 1L
        previewGeneration += 1L
        htmlPreviewEpoch += 1L
        mutableState.value = SessionOverviewUiState(
            sessionId = nextSessionId,
            hostKey = nextHostKey,
            data = SessionOverviewData(sessionId = nextSessionId),
            isLoading = true,
            isOffline = false,
            isRevoked = false,
            htmlPreviewsByArtifactId = emptyMap(),
            htmlPreviewEpoch = htmlPreviewEpoch,
        )
        fetch(host, nextSessionId, generation, htmlPreviewEpoch, previous = null, expectedHostKey = nextHostKey)
    }

    fun onRealtimeEvent(event: DeskRealtimeEvent) {
        when (event) {
            is DeskRealtimeEvent.PersonalAccessRevoked -> {
                purgeSensitiveArtifacts(
                    hostKey = mutableState.value.hostKey,
                    sessionId = activeSessionId,
                    offline = mutableState.value.isOffline,
                    revoked = true,
                )
            }
            is DeskRealtimeEvent.Disconnected -> {
                cancelHtmlPreviewJobs()
                previewJob?.cancel()
                previewGeneration += 1L
                htmlPreviewEpoch += 1L
                mutableState.update { prev ->
                    prev.copy(
                        isOffline = true,
                        artifactPreview = null,
                        artifactPreviewLoading = false,
                        artifactPreviewError = null,
                        htmlPreviewsByArtifactId = emptyMap(),
                        htmlPreviewEpoch = htmlPreviewEpoch,
                    )
                }
            }
            is DeskRealtimeEvent.ArtifactCreated -> {
                val currentSessionId = activeSessionId ?: return
                if (mutableState.value.isOffline || mutableState.value.isRevoked) return
                if (event.sessionId == null || event.sessionId == currentSessionId) {
                    refresh()
                }
            }
            else -> Unit
        }
    }

    fun refresh() {
        val host = activeHost ?: return
        val sessionId = activeSessionId ?: return
        if (mutableState.value.isOffline || mutableState.value.isRevoked) return
        val expectedHostKey = hostScopeKey(host, activeAccountKey)
        loadJob?.cancel()
        generation += 1L
        val currentGen = generation
        val previous = mutableState.value.data.takeIf { it.sessionId == sessionId }
        mutableState.update { it.copy(isLoading = true) }
        fetch(host, sessionId, currentGen, htmlPreviewEpoch, previous = previous, expectedHostKey = expectedHostKey)
    }

    private fun fetch(
        host: HostProfile,
        sessionId: String,
        requestGen: Long,
        requestEpoch: Long,
        previous: SessionOverviewData?,
        expectedHostKey: String?,
    ) {
        loadJob = viewModelScope.launch {
            val result = repository.loadOverview(host, sessionId, previous)
            if (requestGen != generation || requestEpoch != htmlPreviewEpoch) return@launch
            val error = result.exceptionOrNull()
            if (error is UnauthorizedSessionException) {
                purgeSensitiveArtifacts(
                    hostKey = expectedHostKey,
                    sessionId = sessionId,
                    offline = false,
                    revoked = true,
                )
                return@launch
            }
            if (result.isFailure) {
                val prev = mutableState.value
                if (prev.sessionId != sessionId || prev.hostKey != expectedHostKey || prev.isOffline || prev.isRevoked) {
                    return@launch
                }
                cancelHtmlPreviewJobs()
                val nextEpoch = htmlPreviewEpoch + 1L
                htmlPreviewEpoch = nextEpoch
                mutableState.update { current ->
                    if (current.sessionId != sessionId || current.hostKey != expectedHostKey || current.isOffline || current.isRevoked) {
                        return@update current
                    }
                    current.copy(
                        data = current.data,
                        isLoading = false,
                        artifactPreview = null,
                        artifactPreviewLoading = false,
                        artifactPreviewError = null,
                        htmlPreviewsByArtifactId = emptyMap(),
                        htmlPreviewEpoch = nextEpoch,
                    )
                }
                return@launch
            }
            val nextData = result.getOrThrow()
            val attributed = nextData.artifacts.filter {
                SessionHtmlArtifacts.isAttributedHtmlTurnArtifact(it, sessionId, it.threadId)
            }
            val attributedIds = attributed.mapTo(mutableSetOf()) { it.id }
            val staleJobIds = htmlPreviewJobs.keys.filter { it !in attributedIds }
            staleJobIds.forEach { htmlPreviewJobs.remove(it)?.cancel() }
            val activeEpoch = htmlPreviewEpoch
            val prevCheck = mutableState.value
            if (prevCheck.sessionId != sessionId || prevCheck.hostKey != expectedHostKey || prevCheck.isOffline || prevCheck.isRevoked) {
                return@launch
            }
            mutableState.update { prev ->
                if (prev.sessionId != sessionId || prev.hostKey != expectedHostKey || prev.isOffline || prev.isRevoked) {
                    return@update prev
                }
                prev.copy(
                    data = nextData,
                    isLoading = false,
                    htmlPreviewsByArtifactId = prev.htmlPreviewsByArtifactId.filterKeys { it in attributedIds },
                )
            }
            if (attributed.isNotEmpty()) {
                for (artifact in attributed) {
                    val itemId = artifact.itemId ?: continue
                    fetchHtmlPreview(
                        host = host,
                        expectedHostKey = expectedHostKey,
                        sessionId = sessionId,
                        itemId = itemId,
                        artifact = artifact,
                        requestEpoch = activeEpoch,
                    )
                }
            }
        }
    }

    private fun fetchHtmlPreview(
        host: HostProfile,
        expectedHostKey: String?,
        sessionId: String,
        itemId: String,
        artifact: SessionArtifactSummary,
        requestEpoch: Long,
    ) {
        if (requestEpoch != htmlPreviewEpoch) return
        if (mutableState.value.isOffline || mutableState.value.isRevoked) return
        htmlPreviewJobs.remove(artifact.id)?.cancel()
        mutableState.update { prev ->
            if (prev.sessionId != sessionId ||
                prev.hostKey != expectedHostKey ||
                prev.htmlPreviewEpoch != requestEpoch ||
                prev.isOffline ||
                prev.isRevoked
            ) {
                return@update prev
            }
            prev.copy(
                htmlPreviewsByArtifactId = prev.htmlPreviewsByArtifactId + (artifact.id to SessionHtmlPreviewState.Loading),
            )
        }
        val job = viewModelScope.launch {
            val result = repository.loadArtifactHtmlPreview(host, artifact, sessionId, itemId)
            if (requestEpoch != htmlPreviewEpoch) return@launch
            val error = result.exceptionOrNull()
            if (error is UnauthorizedSessionException) {
                purgeSensitiveArtifacts(
                    hostKey = expectedHostKey,
                    sessionId = sessionId,
                    offline = false,
                    revoked = true,
                )
                return@launch
            }
            mutableState.update { prev ->
                if (prev.sessionId != sessionId ||
                    prev.hostKey != expectedHostKey ||
                    prev.htmlPreviewEpoch != requestEpoch ||
                    prev.isOffline ||
                    prev.isRevoked
                ) {
                    return@update prev
                }
                val nextEntry = result.fold(
                    onSuccess = { SessionHtmlPreviewState.Loaded(it) },
                    onFailure = { err ->
                        val previewErr = err as? SessionHtmlPreviewError
                        SessionHtmlPreviewState.Error(
                            message = previewErr?.message ?: "HTML 결과를 불러오지 못했어요.",
                            httpStatus = previewErr?.httpStatus,
                            errorCode = previewErr?.errorCode,
                        )
                    },
                )
                prev.copy(
                    htmlPreviewsByArtifactId = prev.htmlPreviewsByArtifactId + (artifact.id to nextEntry),
                )
            }
            htmlPreviewJobs.remove(artifact.id)
        }
        htmlPreviewJobs[artifact.id] = job
    }

    fun openArtifact(artifact: SessionArtifactSummary) {
        if (SessionOverviewFormatter.isExecutableArtifact(
                name = artifact.name,
                mediaType = artifact.mediaType,
                kind = artifact.kind,
                serverFlag = artifact.isExecutable,
            )
        ) {
            return
        }
        val host = activeHost ?: return
        val sessionId = activeSessionId ?: return
        if (mutableState.value.isOffline || mutableState.value.isRevoked) return
        val expectedHostKey = hostScopeKey(host, activeAccountKey)
        previewJob?.cancel()
        previewGeneration += 1L
        val reqGen = previewGeneration
        mutableState.update {
            it.copy(
                artifactPreview = SessionArtifactPreview(
                    artifactId = artifact.id,
                    name = artifact.name,
                    mediaType = artifact.mediaType,
                ),
                artifactPreviewLoading = true,
                artifactPreviewError = null,
            )
        }
        previewJob = viewModelScope.launch {
            val result = repository.loadArtifactPreview(host, artifact)
            if (reqGen != previewGeneration) return@launch
            if (result.exceptionOrNull() is UnauthorizedSessionException) {
                purgeSensitiveArtifacts(
                    hostKey = expectedHostKey,
                    sessionId = sessionId,
                    offline = false,
                    revoked = true,
                )
                return@launch
            }
            mutableState.update { prev ->
                if (prev.sessionId != sessionId || prev.hostKey != expectedHostKey || prev.isOffline || prev.isRevoked) {
                    return@update prev
                }
                result.fold(
                    onSuccess = { preview ->
                        prev.copy(
                            artifactPreview = preview,
                            artifactPreviewLoading = false,
                            artifactPreviewError = null,
                        )
                    },
                    onFailure = { error ->
                        prev.copy(
                            artifactPreviewLoading = false,
                            artifactPreviewError = error.message ?: "결과 파일을 미리 보지 못했어요.",
                        )
                    },
                )
            }
        }
    }

    fun closeArtifactPreview() {
        previewJob?.cancel()
        previewGeneration += 1L
        mutableState.update {
            it.copy(
                artifactPreview = null,
                artifactPreviewLoading = false,
                artifactPreviewError = null,
            )
        }
    }

    fun openHostSwitcher() {
        mutableState.update {
            it.copy(
                hostSwitcherOpen = true,
                flowSheetOpen = false,
                artifactsSheetOpen = false,
                githubSheetOpen = false,
                todoSheetOpen = false,
            )
        }
    }

    fun closeHostSwitcher() {
        mutableState.update { it.copy(hostSwitcherOpen = false) }
    }

    fun openFlowSheet() {
        mutableState.update {
            it.copy(
                hostSwitcherOpen = false,
                flowSheetOpen = true,
                artifactsSheetOpen = false,
                githubSheetOpen = false,
                todoSheetOpen = false,
            )
        }
    }

    fun closeFlowSheet() {
        mutableState.update { it.copy(flowSheetOpen = false) }
    }

    fun openArtifactsSheet() {
        mutableState.update {
            it.copy(
                hostSwitcherOpen = false,
                flowSheetOpen = false,
                artifactsSheetOpen = true,
                githubSheetOpen = false,
                todoSheetOpen = false,
            )
        }
    }

    fun closeArtifactsSheet() {
        previewJob?.cancel()
        previewGeneration += 1L
        mutableState.update {
            it.copy(
                artifactsSheetOpen = false,
                artifactPreview = null,
                artifactPreviewLoading = false,
                artifactPreviewError = null,
            )
        }
    }

    fun openGithubSheet() {
        mutableState.update {
            it.copy(
                hostSwitcherOpen = false,
                flowSheetOpen = false,
                artifactsSheetOpen = false,
                githubSheetOpen = true,
                todoSheetOpen = false,
            )
        }
    }

    fun closeGithubSheet() {
        mutableState.update { it.copy(githubSheetOpen = false) }
    }

    fun openTodoSheet() {
        mutableState.update {
            it.copy(
                hostSwitcherOpen = false,
                flowSheetOpen = false,
                artifactsSheetOpen = false,
                githubSheetOpen = false,
                todoSheetOpen = true,
            )
        }
    }

    fun closeTodoSheet() {
        mutableState.update { it.copy(todoSheetOpen = false) }
    }
}
