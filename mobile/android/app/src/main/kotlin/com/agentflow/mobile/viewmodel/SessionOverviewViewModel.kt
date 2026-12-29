package com.agentflow.mobile.viewmodel

import androidx.compose.runtime.Immutable
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.SessionArtifactPreview
import com.agentflow.mobile.core.model.SessionArtifactSummary
import com.agentflow.mobile.core.model.SessionOverviewData
import com.agentflow.mobile.core.model.SessionOverviewFormatter
import com.agentflow.mobile.domain.repository.SessionOverviewRepository
import dagger.hilt.android.lifecycle.HiltViewModel
import javax.inject.Inject
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

@Immutable
data class SessionOverviewUiState(
    val sessionId: String? = null,
    val hostKey: String? = null,
    val data: SessionOverviewData = SessionOverviewData(),
    val isLoading: Boolean = false,
    val hostSwitcherOpen: Boolean = false,
    val flowSheetOpen: Boolean = false,
    val artifactsSheetOpen: Boolean = false,
    val githubSheetOpen: Boolean = false,
    val todoSheetOpen: Boolean = false,
    val artifactPreview: SessionArtifactPreview? = null,
    val artifactPreviewLoading: Boolean = false,
    val artifactPreviewError: String? = null,
)

@HiltViewModel
class SessionOverviewViewModel @Inject constructor(
    private val repository: SessionOverviewRepository,
) : ViewModel() {
    private val mutableState = MutableStateFlow(SessionOverviewUiState())
    val state: StateFlow<SessionOverviewUiState> = mutableState.asStateFlow()

    private var loadJob: Job? = null
    private var previewJob: Job? = null
    private var activeHost: HostProfile? = null
    private var activeSessionId: String? = null
    private var generation: Long = 0L
    private var previewGeneration: Long = 0L

    fun bindSession(host: HostProfile?, sessionId: String?) {
        val nextHostKey = host?.let { "${it.id}|${it.baseUrl}|${it.pairedAtEpochMs}" }
        val nextSessionId = sessionId?.trim()?.takeIf { it.isNotEmpty() }
        activeHost = host
        activeSessionId = nextSessionId
        if (nextHostKey == mutableState.value.hostKey && nextSessionId == mutableState.value.sessionId) {
            return
        }
        loadJob?.cancel()
        previewJob?.cancel()
        generation += 1L
        previewGeneration += 1L
        if (host == null || nextSessionId == null) {
            mutableState.value = SessionOverviewUiState(hostKey = nextHostKey, sessionId = nextSessionId)
            return
        }
        mutableState.value = SessionOverviewUiState(
            sessionId = nextSessionId,
            hostKey = nextHostKey,
            data = SessionOverviewData(sessionId = nextSessionId),
            isLoading = true,
        )
        fetch(host, nextSessionId, generation, previous = null)
    }

    fun refresh() {
        val host = activeHost ?: return
        val sessionId = activeSessionId ?: return
        loadJob?.cancel()
        generation += 1L
        val currentGen = generation
        val previous = mutableState.value.data.takeIf { it.sessionId == sessionId }
        mutableState.update { it.copy(isLoading = true) }
        fetch(host, sessionId, currentGen, previous = previous)
    }

    private fun fetch(
        host: HostProfile,
        sessionId: String,
        requestGen: Long,
        previous: SessionOverviewData?,
    ) {
        val expectedHostKey = "${host.id}|${host.baseUrl}|${host.pairedAtEpochMs}"
        loadJob = viewModelScope.launch {
            val result = repository.loadOverview(host, sessionId, previous)
            if (requestGen != generation) return@launch
            mutableState.update { prev ->
                if (prev.sessionId != sessionId || prev.hostKey != expectedHostKey) return@update prev
                prev.copy(
                    data = result.getOrElse { prev.data },
                    isLoading = false,
                )
            }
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
        val expectedHostKey = "${host.id}|${host.baseUrl}|${host.pairedAtEpochMs}"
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
            mutableState.update { prev ->
                if (prev.sessionId != sessionId || prev.hostKey != expectedHostKey) return@update prev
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
