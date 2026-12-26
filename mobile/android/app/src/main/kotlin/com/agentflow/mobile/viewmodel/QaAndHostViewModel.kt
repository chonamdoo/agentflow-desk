package com.agentflow.mobile.viewmodel

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import androidx.compose.runtime.Immutable
import androidx.compose.ui.graphics.asImageBitmap
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.model.BoundedPaging
import com.agentflow.mobile.core.model.HostStatus
import com.agentflow.mobile.core.model.QaArtifact
import com.agentflow.mobile.core.model.QaAttempt
import com.agentflow.mobile.core.model.QaJobState
import com.agentflow.mobile.core.model.QaNode
import com.agentflow.mobile.core.model.QaPlatform
import com.agentflow.mobile.core.model.QaRequest
import com.agentflow.mobile.core.model.QaRequestState
import com.agentflow.mobile.core.model.QaResumeAnchor
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.HostModeRepository
import com.agentflow.mobile.domain.repository.QaRepository
import com.agentflow.mobile.domain.repository.QaResumeStore
import dagger.hilt.android.lifecycle.HiltViewModel
import javax.inject.Inject
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.withContext

enum class QaListFilter(val labelKo: String) {
    ALL("전체"),
    NEEDS_APPROVAL("내 승인 대기"),
    UNFINISHED("안 끝남"),
}

@Immutable
data class QaAndHostUiState(
    val activeScope: String = "mobile:readonly",
    val hostStatus: HostStatus? = null,
    val isResumingHost: Boolean = false,
    val requests: Loadable<List<QaRequest>> = Loadable.Idle,
    val filter: QaListFilter = QaListFilter.ALL,
    val detail: Loadable<QaRequest> = Loadable.Idle,
    val selectedAttempt: Int? = null,
    val isMutating: Boolean = false,
    val resumeAnchor: QaResumeAnchor? = null,
    val artifactImages: Map<String, EvidenceViewModel.ImageState> = emptyMap(),
    val nodes: List<QaNode> = emptyList(),
) {
    val pendingApprovalCount: Int
        get() = (requests as? Loadable.Loaded)?.value?.count {
            it.state == QaRequestState.DRAFT && !it.isDiscarded
        } ?: 0

    val qaNodeOnline: Boolean?
        get() {
            if (nodes.isNotEmpty()) {
                return nodes.any { it.online }
            }
            val list = (requests as? Loadable.Loaded)?.value.orEmpty()
            return when {
                list.any { it.nodeOnline == false } -> false
                list.any { it.nodeOnline == true } -> true
                else -> null
            }
        }

    val isQaNodeOffline: Boolean
        get() {
            val explicit = qaNodeOnline
            if (explicit != null) return !explicit
            val list = (requests as? Loadable.Loaded)?.value.orEmpty()
            return list.any { req ->
                req.attempts.any { it.state == QaJobState.QUEUED || it.isCancelInFlight }
            }
        }
}

@HiltViewModel
class QaAndHostViewModel @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val hostModeRepository: HostModeRepository,
    private val qaRepository: QaRepository,
    private val resumeStore: QaResumeStore,
) : ViewModel() {

    private val mutableState = MutableStateFlow(
        QaAndHostUiState(
            activeScope = hostRepository.activeProfile.value?.scope ?: "mobile:readonly",
            resumeAnchor = resumeStore.current.value,
        ),
    )
    val state: StateFlow<QaAndHostUiState> = mutableState.asStateFlow()

    private val effectChannel = Channel<String>(Channel.BUFFERED)
    val messages: Flow<String> = effectChannel.receiveAsFlow()
    private val artifactLoadSemaphore = Semaphore(BoundedPaging.MAX_CONCURRENT_MEDIA_LOADS)
    private var lastProfileKey: Triple<String, String, Long>? =
        hostRepository.activeProfile.value?.let { Triple(it.id, it.baseUrl, it.pairedAtEpochMs) }
    private var profileGeneration = 0L
    private var hostStatusGeneration = 0L
    private var nodesGeneration = 0L
    private var requestsGeneration = 0L
    private var detailJob: Job? = null
    private var detailGeneration: Long = 0L

    init {
        viewModelScope.launch {
            hostRepository.activeProfile.collect { profile ->
                val scope = profile?.scope ?: "mobile:readonly"
                val nextKey = profile?.let { Triple(it.id, it.baseUrl, it.pairedAtEpochMs) }
                val profileSwitched = lastProfileKey != null && lastProfileKey != nextKey
                val resetTransient = profile == null || profileSwitched
                lastProfileKey = nextKey
                profileGeneration += 1
                hostStatusGeneration += 1
                nodesGeneration += 1
                requestsGeneration += 1
                detailGeneration += 1
                if (resetTransient) {
                    detailJob?.cancel()
                    detailJob = null
                }
                mutableState.value = mutableState.value.copy(
                    activeScope = scope,
                    artifactImages = if (resetTransient) emptyMap() else mutableState.value.artifactImages,
                    isMutating = if (resetTransient) false else mutableState.value.isMutating,
                    isResumingHost = if (resetTransient) false else mutableState.value.isResumingHost,
                )
                if (profile != null) {
                    refreshHostStatus()
                    loadNodes()
                    loadRequests()
                    val anchor = resumeStore.current.value ?: mutableState.value.resumeAnchor
                    if (anchor != null) {
                        fetchDetail(requestId = anchor.requestId, preferredAttempt = anchor.attempt)
                    }
                } else {
                    detailGeneration += 1L
                    detailJob?.cancel()
                    detailJob = null
                    mutableState.value = mutableState.value.copy(
                        hostStatus = null,
                        requests = Loadable.Idle,
                        detail = Loadable.Idle,
                        nodes = emptyList(),
                        artifactImages = emptyMap(),
                    )
                }
            }
        }
    }

    fun refreshHostStatus() {
        if (hostRepository.activeProfile.value == null) return
        val pGen = profileGeneration
        val gen = ++hostStatusGeneration
        viewModelScope.launch {
            hostModeRepository.fetchStatus()
                .onSuccess { status ->
                    if (pGen != profileGeneration || gen != hostStatusGeneration) return@onSuccess
                    mutableState.value = mutableState.value.copy(hostStatus = status)
                }
        }
    }

    fun resumeHost() {
        if (mutableState.value.isResumingHost) return
        val pGen = profileGeneration
        mutableState.value = mutableState.value.copy(isResumingHost = true)
        viewModelScope.launch {
            hostModeRepository.resume()
                .onSuccess { result ->
                    if (pGen != profileGeneration) return@onSuccess
                    val updated = mutableState.value.hostStatus?.copy(mode = result.mode, canResume = false)
                    mutableState.value = mutableState.value.copy(isResumingHost = false, hostStatus = updated)
                    effectChannel.trySend("호스트를 재개했습니다 · 서버가 다시 시작됩니다")
                }
                .onFailure { error ->
                    if (pGen != profileGeneration) return@onFailure
                    mutableState.value = mutableState.value.copy(isResumingHost = false)
                    effectChannel.trySend(error.message ?: "호스트 재개에 실패했습니다")
                }
        }
    }

    fun selectFilter(filter: QaListFilter) {
        mutableState.value = mutableState.value.copy(filter = filter)
    }

    fun loadNodes() {
        if (hostRepository.activeProfile.value == null) return
        val pGen = profileGeneration
        val gen = ++nodesGeneration
        viewModelScope.launch {
            qaRepository.listNodes()
                .onSuccess { list ->
                    if (pGen != profileGeneration || gen != nodesGeneration) return@onSuccess
                    mutableState.value = mutableState.value.copy(nodes = list)
                }
        }
    }

    fun loadRequests(projectId: String? = null, afRun: String? = null) {
        if (hostRepository.activeProfile.value == null) return
        loadNodes()
        val pGen = profileGeneration
        val gen = ++requestsGeneration
        mutableState.value = mutableState.value.copy(requests = Loadable.Loading)
        viewModelScope.launch {
            qaRepository.listRequests(projectId = projectId, afRun = afRun)
                .onSuccess { list ->
                    if (pGen != profileGeneration || gen != requestsGeneration) return@onSuccess
                    mutableState.value = mutableState.value.copy(requests = Loadable.Loaded(list))
                }
                .onFailure { error ->
                    if (pGen != profileGeneration || gen != requestsGeneration) return@onFailure
                    mutableState.value = mutableState.value.copy(
                        requests = Loadable.Failed(error.message ?: "QA 요청 목록을 불러오지 못했습니다"),
                    )
                }
        }
    }

    fun openDetail(
        afRun: String,
        requestId: String,
        attempt: Int? = null,
        platform: QaPlatform? = null,
    ) {
        val anchor = QaResumeAnchor(
            afRun = afRun,
            requestId = requestId,
            attempt = attempt,
            platform = platform,
        )
        resumeStore.save(anchor)
        mutableState.value = mutableState.value.copy(
            resumeAnchor = anchor,
            selectedAttempt = attempt,
            detail = Loadable.Loading,
        )
        fetchDetail(requestId = requestId, preferredAttempt = attempt)
    }

    fun selectAttempt(attemptNumber: Int) {
        val currentDetail = (mutableState.value.detail as? Loadable.Loaded)?.value
        val existingAnchor = mutableState.value.resumeAnchor
        val nextAnchor = when {
            currentDetail != null -> QaResumeAnchor(
                afRun = currentDetail.afRun,
                requestId = currentDetail.requestId,
                attempt = attemptNumber,
                platform = existingAnchor?.platform,
            )
            existingAnchor != null -> existingAnchor.copy(attempt = attemptNumber)
            else -> null
        }
        if (nextAnchor != null) resumeStore.save(nextAnchor)
        mutableState.value = mutableState.value.copy(
            selectedAttempt = attemptNumber,
            resumeAnchor = nextAnchor,
        )
    }

    fun reloadOnForegroundResume() {
        refreshHostStatus()
        loadRequests()
        val anchor = resumeStore.current.value ?: mutableState.value.resumeAnchor ?: return
        fetchDetail(requestId = anchor.requestId, preferredAttempt = anchor.attempt)
    }

    fun approve(request: QaRequest) {
        if (mutableState.value.isMutating) return
        val pGen = profileGeneration
        mutableState.value = mutableState.value.copy(isMutating = true)
        viewModelScope.launch {
            qaRepository.approveRequest(request.requestId, request.payloadSha256)
                .onSuccess { updated ->
                    if (pGen != profileGeneration) return@onSuccess
                    applyUpdatedRequest(updated)
                    effectChannel.trySend("QA 요청을 승인했습니다")
                }
                .onFailure { error ->
                    if (pGen != profileGeneration) return@onFailure
                    mutableState.value = mutableState.value.copy(isMutating = false)
                    effectChannel.trySend(error.message ?: "QA 승인에 실패했습니다")
                }
        }
    }

    fun discard(requestId: String) {
        if (mutableState.value.isMutating) return
        val pGen = profileGeneration
        mutableState.value = mutableState.value.copy(isMutating = true)
        viewModelScope.launch {
            qaRepository.discardRequest(requestId)
                .onSuccess { updated ->
                    if (pGen != profileGeneration) return@onSuccess
                    applyUpdatedRequest(updated)
                    effectChannel.trySend("QA 초안을 버렸습니다")
                }
                .onFailure { error ->
                    if (pGen != profileGeneration) return@onFailure
                    mutableState.value = mutableState.value.copy(isMutating = false)
                    effectChannel.trySend(error.message ?: "QA 초안 버리기에 실패했습니다")
                }
        }
    }

    fun cancel(requestId: String, platform: QaPlatform, attempt: Int) {
        if (mutableState.value.isMutating) return
        val pGen = profileGeneration
        mutableState.value = mutableState.value.copy(isMutating = true)
        viewModelScope.launch {
            qaRepository.cancelAttempt(requestId, platform, attempt)
                .onSuccess { updatedAttempt ->
                    if (pGen != profileGeneration) return@onSuccess
                    val nodeOnline = applyAttemptUpdate(requestId, updatedAttempt)
                    effectChannel.trySend(updatedAttempt.cancelStatusLabel(nodeOnline = nodeOnline) ?: "취소를 요청했습니다")
                }
                .onFailure { error ->
                    if (pGen != profileGeneration) return@onFailure
                    mutableState.value = mutableState.value.copy(isMutating = false)
                    effectChannel.trySend(error.message ?: "QA 취소에 실패했습니다")
                }
        }
    }

    fun rerun(requestId: String, platform: QaPlatform) {
        if (mutableState.value.isMutating) return
        val pGen = profileGeneration
        mutableState.value = mutableState.value.copy(isMutating = true)
        viewModelScope.launch {
            qaRepository.rerunPlatform(requestId, platform)
                .onSuccess { newAttempt ->
                    if (pGen != profileGeneration) return@onSuccess
                    applyAttemptUpdate(requestId, newAttempt, preferredAttempt = newAttempt.attempt)
                    effectChannel.trySend("${platform.label} attempt ${newAttempt.attempt} 다시 실행을 요청했습니다")
                }
                .onFailure { error ->
                    if (pGen != profileGeneration) return@onFailure
                    mutableState.value = mutableState.value.copy(isMutating = false)
                    effectChannel.trySend(error.message ?: "QA 다시 실행에 실패했습니다")
                }
        }
    }

    fun loadArtifactImage(
        requestId: String,
        platform: QaPlatform,
        attempt: Int,
        artifact: QaArtifact,
    ) {
        val key = artifactImageKey(requestId, platform, attempt, artifact.artifactId)
        val existing = mutableState.value.artifactImages[key]
        if (existing is EvidenceViewModel.ImageState.Loading || existing is EvidenceViewModel.ImageState.Loaded) return
        val pGen = profileGeneration
        val startProfileKey = hostRepository.activeProfile.value?.let { Triple(it.id, it.baseUrl, it.pairedAtEpochMs) }
        setArtifactImage(key, EvidenceViewModel.ImageState.Loading)
        viewModelScope.launch {
            val next = artifactLoadSemaphore.withPermit {
                qaRepository.downloadArtifact(requestId, platform, attempt, artifact)
            }.fold(
                onSuccess = { image ->
                    if (!image.matchesRecorded) {
                        EvidenceViewModel.ImageState.Failed("받은 파일의 sha256이 기록된 값과 달라 표시하지 않습니다")
                    } else {
                        val bitmap = withContext(Dispatchers.Default) { decodeBounded(image.bytes) }
                        if (bitmap == null) {
                            EvidenceViewModel.ImageState.Failed("이미지를 해석하지 못했습니다")
                        } else {
                            EvidenceViewModel.ImageState.Loaded(bitmap.asImageBitmap(), image.sha256)
                        }
                    }
                },
                onFailure = { EvidenceViewModel.ImageState.Failed(it.message ?: "증거 이미지를 불러오지 못했습니다") },
            )
            val currentProfileKey = hostRepository.activeProfile.value?.let { Triple(it.id, it.baseUrl, it.pairedAtEpochMs) }
            if (pGen == profileGeneration && currentProfileKey == startProfileKey) {
                setArtifactImage(key, next)
            }
        }
    }

    private fun fetchDetail(requestId: String, preferredAttempt: Int?) {
        val pGen = profileGeneration
        val expectedHost = hostRepository.activeProfile.value
        val gen = ++detailGeneration
        detailJob?.cancel()
        detailJob = viewModelScope.launch {
            qaRepository.getRequest(requestId)
                .onSuccess { req ->
                    if (pGen != profileGeneration || gen != detailGeneration || hostRepository.activeProfile.value != expectedHost) {
                        return@onSuccess
                    }
                    val resolvedAttempt = preferredAttempt
                        ?.takeIf { n -> req.attemptNumbers().contains(n) }
                        ?: req.attemptNumbers().maxOrNull()
                    val anchor = QaResumeAnchor(
                        afRun = req.afRun,
                        requestId = req.requestId,
                        attempt = resolvedAttempt,
                        platform = mutableState.value.resumeAnchor?.platform,
                    )
                    resumeStore.save(anchor)
                    mutableState.value = mutableState.value.copy(
                        detail = Loadable.Loaded(req),
                        selectedAttempt = resolvedAttempt,
                        resumeAnchor = anchor,
                    )
                }
                .onFailure { error ->
                    if (error is CancellationException) throw error
                    if (pGen != profileGeneration || gen != detailGeneration || hostRepository.activeProfile.value != expectedHost) {
                        return@onFailure
                    }
                    mutableState.value = mutableState.value.copy(
                        detail = Loadable.Failed(error.message ?: "QA 요청 상세를 불러오지 못했습니다"),
                    )
                }
        }
    }

    private fun applyAttemptUpdate(
        requestId: String,
        updatedAttempt: QaAttempt,
        preferredAttempt: Int? = null,
    ): Boolean {
        val currentDetail = (mutableState.value.detail as? Loadable.Loaded)?.value
        val currentInList = (mutableState.value.requests as? Loadable.Loaded)?.value
            ?.firstOrNull { it.requestId == requestId }
        val target = currentDetail?.takeIf { it.requestId == requestId } ?: currentInList
        if (target != null) {
            val mergedAttempts = target.attempts
                .filterNot { it.platform == updatedAttempt.platform && it.attempt == updatedAttempt.attempt } + updatedAttempt
            applyUpdatedRequest(target.copy(attempts = mergedAttempts), preferredAttempt = preferredAttempt)
            return target.nodeOnline ?: (mutableState.value.qaNodeOnline ?: false)
        }
        mutableState.value = mutableState.value.copy(isMutating = false)
        return mutableState.value.qaNodeOnline ?: false
    }

    private fun applyUpdatedRequest(updated: QaRequest, preferredAttempt: Int? = null) {
        detailGeneration += 1
        requestsGeneration += 1
        val list = (mutableState.value.requests as? Loadable.Loaded)?.value.orEmpty()
        val updatedList = if (list.any { it.requestId == updated.requestId }) {
            list.map { if (it.requestId == updated.requestId) updated else it }
        } else {
            listOf(updated) + list
        }
        val nextAttempt = preferredAttempt ?: mutableState.value.selectedAttempt ?: updated.attemptNumbers().maxOrNull()
        val anchor = QaResumeAnchor(
            afRun = updated.afRun,
            requestId = updated.requestId,
            attempt = nextAttempt,
            platform = mutableState.value.resumeAnchor?.platform,
        )
        resumeStore.save(anchor)
        mutableState.value = mutableState.value.copy(
            isMutating = false,
            requests = Loadable.Loaded(updatedList),
            detail = Loadable.Loaded(updated),
            selectedAttempt = nextAttempt,
            resumeAnchor = anchor,
        )
    }

    private fun setArtifactImage(key: String, value: EvidenceViewModel.ImageState) {
        mutableState.value = mutableState.value.copy(
            artifactImages = mutableState.value.artifactImages + (key to value),
        )
    }

    private fun decodeBounded(bytes: ByteArray): Bitmap? {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
        var sample = 1
        while (bounds.outWidth / sample > MAX_IMAGE_EDGE || bounds.outHeight / sample > MAX_IMAGE_EDGE) sample *= 2
        return BitmapFactory.decodeByteArray(bytes, 0, bytes.size, BitmapFactory.Options().apply { inSampleSize = sample })
    }

    companion object {
        private const val MAX_IMAGE_EDGE = 1600

        fun artifactImageKey(
            requestId: String,
            platform: QaPlatform,
            attempt: Int,
            artifactId: String,
        ): String = "$requestId:${platform.wire}:$attempt:$artifactId"
    }
}
