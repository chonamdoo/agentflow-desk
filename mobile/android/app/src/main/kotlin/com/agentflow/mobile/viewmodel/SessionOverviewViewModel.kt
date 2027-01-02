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
import com.agentflow.mobile.core.model.SessionScheduleDraft
import com.agentflow.mobile.core.model.SessionScheduleItem
import com.agentflow.mobile.core.model.SessionSchedulesSnapshot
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
    val schedulesSheetOpen: Boolean = false,
    val agentsSheetOpen: Boolean = false,
    val scheduleBusyId: String? = null,
    val scheduleError: String? = null,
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
    private val htmlPreviewJobSeqs = mutableMapOf<String, Long>()
    private val htmlPreviewFingerprints = mutableMapOf<String, String>()
    private val loadedArtifactFingerprints = mutableMapOf<String, String>()
    private var activeHost: HostProfile? = null
    private var activeSessionId: String? = null
    private var activeAccountKey: String? = null
    private var hostOffline: Boolean = false
    private var wsDisconnected: Boolean = false
    private var isForeground: Boolean = true
    private var isSessionAccessible: Boolean = true
    private var generation: Long = 0L
    private var previewGeneration: Long = 0L
    private var htmlPreviewEpoch: Long = 0L
    private var htmlPreviewSeq: Long = 0L

    private val canShowAndFetchHtml: Boolean
        get() = activeHost != null &&
            activeSessionId != null &&
            !hostOffline &&
            !wsDisconnected &&
            !mutableState.value.isRevoked &&
            isForeground &&
            isSessionAccessible

    private fun loadingEntriesFor(
        sessionId: String,
        artifacts: List<SessionArtifactSummary>,
    ): Map<String, SessionHtmlPreviewState> =
        artifacts
            .filter { SessionHtmlArtifacts.isAttributedHtmlTurnArtifact(it, sessionId, it.threadId) }
            .associate { it.id to SessionHtmlPreviewState.Loading }

    private fun artifactFingerprint(artifact: SessionArtifactSummary): String =
        listOf(
            artifact.id,
            artifact.sha256.orEmpty(),
            artifact.itemId.orEmpty(),
            artifact.threadId.orEmpty(),
            artifact.sizeBytes.toString(),
        ).joinToString("|")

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
        htmlPreviewJobSeqs.clear()
        htmlPreviewFingerprints.clear()
        loadedArtifactFingerprints.clear()
    }

    private fun purgeHtmlPreviews(
        offline: Boolean = mutableState.value.isOffline,
        revoked: Boolean = mutableState.value.isRevoked,
        cancelOverview: Boolean = false,
    ) {
        if (cancelOverview) {
            loadJob?.cancel()
            generation += 1L
        }
        previewJob?.cancel()
        cancelHtmlPreviewJobs()
        previewGeneration += 1L
        val nextEpoch = htmlPreviewEpoch + 1L
        htmlPreviewEpoch = nextEpoch
        mutableState.update { prev ->
            prev.copy(
                isLoading = if (cancelOverview) false else prev.isLoading,
                isOffline = offline,
                isRevoked = revoked,
                artifactPreview = null,
                artifactPreviewLoading = false,
                artifactPreviewError = null,
                htmlPreviewsByArtifactId = emptyMap(),
                htmlPreviewEpoch = nextEpoch,
            )
        }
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
        val nextEpoch = htmlPreviewEpoch + 1L
        htmlPreviewEpoch = nextEpoch
        mutableState.value = SessionOverviewUiState(
            sessionId = sessionId,
            hostKey = hostKey,
            data = SessionOverviewData(sessionId = sessionId.orEmpty()),
            isLoading = false,
            isOffline = offline,
            isRevoked = revoked,
            htmlPreviewsByArtifactId = emptyMap(),
            htmlPreviewEpoch = nextEpoch,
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
        val wasHostOffline = hostOffline
        hostOffline = offline
        if (identityChanged || (wasHostOffline && !offline)) {
            wsDisconnected = false
        }
        if (identityChanged) {
            isSessionAccessible = true
        }
        val effectiveOffline = hostOffline || wsDisconnected
        val availabilityChanged = effectiveOffline != prevState.isOffline || revoked != prevState.isRevoked
        activeHost = host
        activeSessionId = nextSessionId
        activeAccountKey = accountKey
        if (!identityChanged && !availabilityChanged) {
            return
        }
        if (host == null || nextSessionId == null || revoked) {
            purgeSensitiveArtifacts(
                hostKey = nextHostKey,
                sessionId = nextSessionId,
                offline = effectiveOffline,
                revoked = revoked,
            )
            return
        }
        if (effectiveOffline) {
            if (identityChanged) {
                purgeSensitiveArtifacts(
                    hostKey = nextHostKey,
                    sessionId = nextSessionId,
                    offline = true,
                    revoked = false,
                )
            } else {
                purgeHtmlPreviews(offline = true, revoked = false, cancelOverview = true)
            }
            return
        }
        if (identityChanged) {
            loadJob?.cancel()
            previewJob?.cancel()
            cancelHtmlPreviewJobs()
            generation += 1L
            previewGeneration += 1L
            val nextEpoch = htmlPreviewEpoch + 1L
            htmlPreviewEpoch = nextEpoch
            val canLoadNow = isForeground && isSessionAccessible
            mutableState.value = SessionOverviewUiState(
                sessionId = nextSessionId,
                hostKey = nextHostKey,
                data = SessionOverviewData(sessionId = nextSessionId),
                isLoading = canLoadNow,
                isOffline = false,
                isRevoked = false,
                htmlPreviewsByArtifactId = emptyMap(),
                htmlPreviewEpoch = nextEpoch,
            )
            if (canLoadNow) {
                fetch(host, nextSessionId, generation, nextEpoch, previous = null, expectedHostKey = nextHostKey)
            }
            return
        }
        mutableState.update { prev ->
            prev.copy(
                isOffline = false,
                isRevoked = false,
            )
        }
        seedLoadingAndRefresh()
    }

    fun setForeground(foreground: Boolean) {
        if (isForeground == foreground) return
        isForeground = foreground
        if (!foreground) {
            purgeHtmlPreviews(
                offline = hostOffline || wsDisconnected,
                revoked = mutableState.value.isRevoked,
                cancelOverview = true,
            )
            return
        }
        seedLoadingAndRefresh()
    }

    fun setSessionAccessible(accessible: Boolean) {
        if (isSessionAccessible == accessible) return
        isSessionAccessible = accessible
        if (!accessible) {
            purgeHtmlPreviews(
                offline = hostOffline || wsDisconnected,
                revoked = mutableState.value.isRevoked,
                cancelOverview = true,
            )
            return
        }
        seedLoadingAndRefresh()
    }

    private fun seedLoadingAndRefresh() {
        val sessionId = activeSessionId ?: return
        if (!canShowAndFetchHtml) return
        val loadingMap = loadingEntriesFor(sessionId, mutableState.value.data.artifacts)
        if (loadingMap.isNotEmpty()) {
            mutableState.update { prev ->
                if (prev.sessionId != sessionId || prev.isOffline || prev.isRevoked) return@update prev
                prev.copy(
                    htmlPreviewsByArtifactId = prev.htmlPreviewsByArtifactId.ifEmpty { loadingMap },
                )
            }
        }
        refresh()
    }

    fun onRealtimeEvent(event: DeskRealtimeEvent) {
        when (event) {
            is DeskRealtimeEvent.Disconnected -> {
                wsDisconnected = true
                purgeHtmlPreviews(
                    offline = true,
                    revoked = mutableState.value.isRevoked,
                    cancelOverview = true,
                )
            }
            is DeskRealtimeEvent.Reconnected -> {
                wsDisconnected = false
                if (hostOffline || mutableState.value.isRevoked) return
                val host = activeHost ?: return
                val sessionId = activeSessionId ?: return
                mutableState.update { prev ->
                    if (prev.sessionId != sessionId) return@update prev
                    prev.copy(isOffline = false)
                }
                if (host.id.isNotBlank() && canShowAndFetchHtml) {
                    seedLoadingAndRefresh()
                }
            }
            is DeskRealtimeEvent.ArtifactCreated -> {
                val currentSessionId = activeSessionId ?: return
                if (!canShowAndFetchHtml) return
                if (event.sessionId == null || event.sessionId == currentSessionId) {
                    refresh()
                }
            }
            is DeskRealtimeEvent.SessionSchedulesUpdated -> {
                val currentSessionId = activeSessionId ?: return
                if (!canShowAndFetchHtml) return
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
        if (!canShowAndFetchHtml) return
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
            if (requestGen != generation) return@launch
            if (requestEpoch != htmlPreviewEpoch) {
                mutableState.update { current ->
                    if (current.sessionId != sessionId || current.hostKey != expectedHostKey) return@update current
                    current.copy(isLoading = false)
                }
                return@launch
            }
            val error = result.exceptionOrNull()
            if (error is UnauthorizedSessionException) {
                purgeSensitiveArtifacts(
                    hostKey = expectedHostKey,
                    sessionId = sessionId,
                    offline = hostOffline || wsDisconnected,
                    revoked = true,
                )
                return@launch
            }
            if (!canShowAndFetchHtml) {
                mutableState.update { current ->
                    if (current.sessionId != sessionId || current.hostKey != expectedHostKey) return@update current
                    current.copy(isLoading = false)
                }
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
                val fallbackErrors = prev.data.artifacts
                    .filter { SessionHtmlArtifacts.isAttributedHtmlTurnArtifact(it, sessionId, it.threadId) }
                    .associate {
                        it.id to SessionHtmlPreviewState.Error(message = "HTML 결과를 불러오지 못했어요.")
                    }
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
                        htmlPreviewsByArtifactId = fallbackErrors,
                        htmlPreviewEpoch = nextEpoch,
                    )
                }
                return@launch
            }
            val nextData = result.getOrThrow()
            val attributed = nextData.artifacts.filter {
                SessionHtmlArtifacts.isAttributedHtmlTurnArtifact(it, sessionId, it.threadId)
            }
            val attributedById = attributed.associateBy { it.id }
            val attributedIds = attributedById.keys
            val staleJobIds = htmlPreviewJobs.keys.filter { it !in attributedIds }
            staleJobIds.forEach { id ->
                htmlPreviewJobs.remove(id)?.cancel()
                htmlPreviewJobSeqs.remove(id)
                htmlPreviewFingerprints.remove(id)
            }
            val activeEpoch = htmlPreviewEpoch
            val prevCheck = mutableState.value
            if (prevCheck.sessionId != sessionId || prevCheck.hostKey != expectedHostKey || prevCheck.isOffline || prevCheck.isRevoked) {
                return@launch
            }
            if (nextData.artifactsRefreshFailed) {
                mutableState.update { prev ->
                    if (prev.sessionId != sessionId || prev.hostKey != expectedHostKey || prev.isOffline || prev.isRevoked) {
                        return@update prev
                    }
                    val nextPreviews = attributed.associate { art ->
                        val fp = artifactFingerprint(art)
                        val existing = prev.htmlPreviewsByArtifactId[art.id]
                        val keepLoaded = existing is SessionHtmlPreviewState.Loaded &&
                            loadedArtifactFingerprints[art.id] == fp
                        art.id to if (keepLoaded) {
                            existing
                        } else {
                            SessionHtmlPreviewState.Error(message = "HTML 결과를 불러오지 못했어요.")
                        }
                    }
                    prev.copy(
                        data = nextData,
                        isLoading = false,
                        htmlPreviewsByArtifactId = nextPreviews,
                    )
                }
                return@launch
            }
            val toFetch = mutableListOf<SessionArtifactSummary>()
            val removedIds = loadedArtifactFingerprints.keys.filter { it !in attributedIds }
            removedIds.forEach { loadedArtifactFingerprints.remove(it) }
            for (artifact in attributed) {
                val fingerprint = artifactFingerprint(artifact)
                val existingState = prevCheck.htmlPreviewsByArtifactId[artifact.id]
                val alreadyLoadedSame = existingState is SessionHtmlPreviewState.Loaded &&
                    loadedArtifactFingerprints[artifact.id] == fingerprint &&
                    artifact.id !in htmlPreviewJobs
                val alreadyLoadingSame = artifact.id in htmlPreviewJobs &&
                    htmlPreviewFingerprints[artifact.id] == fingerprint
                if (!alreadyLoadedSame && !alreadyLoadingSame) {
                    loadedArtifactFingerprints.remove(artifact.id)
                    toFetch.add(artifact)
                }
            }
            mutableState.update { prev ->
                if (prev.sessionId != sessionId || prev.hostKey != expectedHostKey || prev.isOffline || prev.isRevoked) {
                    return@update prev
                }
                val retained = prev.htmlPreviewsByArtifactId.filterKeys { id ->
                    val art = attributedById[id] ?: return@filterKeys false
                    val fp = artifactFingerprint(art)
                    val isLoadedSame = prev.htmlPreviewsByArtifactId[id] is SessionHtmlPreviewState.Loaded &&
                        loadedArtifactFingerprints[id] == fp
                    val isLoadingSame = id in htmlPreviewJobs && htmlPreviewFingerprints[id] == fp
                    isLoadedSame || isLoadingSame
                }
                prev.copy(
                    data = nextData,
                    isLoading = false,
                    htmlPreviewsByArtifactId = retained,
                )
            }
            if (toFetch.isNotEmpty()) {
                for (artifact in toFetch) {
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
        if (requestEpoch != htmlPreviewEpoch || !canShowAndFetchHtml) return
        val fingerprint = artifactFingerprint(artifact)
        htmlPreviewJobs.remove(artifact.id)?.cancel()
        val reqSeq = htmlPreviewSeq + 1L
        htmlPreviewSeq = reqSeq
        htmlPreviewJobSeqs[artifact.id] = reqSeq
        htmlPreviewFingerprints[artifact.id] = fingerprint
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
            try {
                val result = repository.loadArtifactHtmlPreview(host, artifact, sessionId, itemId)
                if (requestEpoch != htmlPreviewEpoch) return@launch
                val error = result.exceptionOrNull()
                if (error is UnauthorizedSessionException) {
                    if (hostScopeKey(activeHost, activeAccountKey) == expectedHostKey && activeSessionId == sessionId) {
                        purgeSensitiveArtifacts(
                            hostKey = expectedHostKey,
                            sessionId = sessionId,
                            offline = hostOffline || wsDisconnected,
                            revoked = true,
                        )
                    }
                    return@launch
                }
                if (!canShowAndFetchHtml || htmlPreviewJobSeqs[artifact.id] != reqSeq) return@launch
                if (result.isSuccess) {
                    loadedArtifactFingerprints[artifact.id] = fingerprint
                } else {
                    loadedArtifactFingerprints.remove(artifact.id)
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
            } finally {
                if (htmlPreviewJobSeqs[artifact.id] == reqSeq) {
                    htmlPreviewJobs.remove(artifact.id)
                    htmlPreviewJobSeqs.remove(artifact.id)
                    htmlPreviewFingerprints.remove(artifact.id)
                }
            }
        }
        if (htmlPreviewJobSeqs[artifact.id] == reqSeq) {
            htmlPreviewJobs[artifact.id] = job
        }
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
                schedulesSheetOpen = false,
                agentsSheetOpen = false,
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
                schedulesSheetOpen = false,
                agentsSheetOpen = false,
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
                schedulesSheetOpen = false,
                agentsSheetOpen = false,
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
                schedulesSheetOpen = false,
                agentsSheetOpen = false,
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
                schedulesSheetOpen = false,
                agentsSheetOpen = false,
            )
        }
    }

    fun closeTodoSheet() {
        mutableState.update { it.copy(todoSheetOpen = false) }
    }

    fun openSchedulesSheet() {
        mutableState.update {
            it.copy(
                hostSwitcherOpen = false,
                flowSheetOpen = false,
                artifactsSheetOpen = false,
                githubSheetOpen = false,
                todoSheetOpen = false,
                schedulesSheetOpen = true,
                agentsSheetOpen = false,
                scheduleError = null,
            )
        }
    }

    fun closeSchedulesSheet() {
        mutableState.update { it.copy(schedulesSheetOpen = false, scheduleError = null) }
    }

    fun openAgentsSheet() {
        mutableState.update {
            it.copy(
                hostSwitcherOpen = false,
                flowSheetOpen = false,
                artifactsSheetOpen = false,
                githubSheetOpen = false,
                todoSheetOpen = false,
                schedulesSheetOpen = false,
                agentsSheetOpen = true,
            )
        }
    }

    fun closeAgentsSheet() {
        mutableState.update { it.copy(agentsSheetOpen = false) }
    }

    fun confirmScheduleDraft(draft: SessionScheduleDraft) {
        mutateSchedule(draft.id) { host, sid -> repository.confirmScheduleDraft(host, sid, draft) }
    }

    fun cancelScheduleDraft(draft: SessionScheduleDraft) {
        mutateSchedule(draft.id) { host, sid -> repository.cancelScheduleDraft(host, sid, draft) }
    }

    fun pauseSchedule(schedule: SessionScheduleItem) {
        mutateSchedule(schedule.id) { host, sid -> repository.pauseSchedule(host, sid, schedule) }
    }

    fun resumeSchedule(schedule: SessionScheduleItem) {
        mutateSchedule(schedule.id) { host, sid -> repository.resumeSchedule(host, sid, schedule) }
    }

    fun runScheduleNow(schedule: SessionScheduleItem) {
        mutateSchedule(schedule.id) { host, sid -> repository.runScheduleNow(host, sid, schedule) }
    }

    private fun mutateSchedule(
        itemId: String,
        action: suspend (HostProfile, String) -> Result<SessionSchedulesSnapshot>,
    ) {
        val host = activeHost ?: return
        val sessionId = activeSessionId ?: return
        if (mutableState.value.isOffline || mutableState.value.isRevoked || mutableState.value.scheduleBusyId != null) return
        val expectedHostKey = hostScopeKey(host, activeAccountKey)
        mutableState.update { it.copy(scheduleBusyId = itemId, scheduleError = null) }
        viewModelScope.launch {
            val result = action(host, sessionId)
            if (result.exceptionOrNull() is UnauthorizedSessionException) {
                purgeSensitiveArtifacts(
                    hostKey = expectedHostKey,
                    sessionId = sessionId,
                    offline = hostOffline || wsDisconnected,
                    revoked = true,
                )
                return@launch
            }
            mutableState.update { prev ->
                if (prev.sessionId != sessionId || prev.hostKey != expectedHostKey) return@update prev
                result.fold(
                    onSuccess = { nextSchedules ->
                        prev.copy(
                            data = prev.data.copy(schedules = nextSchedules),
                            scheduleBusyId = null,
                            scheduleError = null,
                        )
                    },
                    onFailure = { err ->
                        prev.copy(
                            scheduleBusyId = null,
                            scheduleError = err.message ?: "자동화 상태를 변경하지 못했어요.",
                        )
                    },
                )
            }
        }
    }
}
