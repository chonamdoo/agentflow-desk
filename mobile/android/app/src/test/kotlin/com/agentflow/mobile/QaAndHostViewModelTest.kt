package com.agentflow.mobile

import com.agentflow.mobile.core.model.EvidenceImage
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.HostResumeResult
import com.agentflow.mobile.core.model.HostStatus
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.QaArtifact
import com.agentflow.mobile.core.model.QaAttempt
import com.agentflow.mobile.core.model.QaJobState
import com.agentflow.mobile.core.model.QaNode
import com.agentflow.mobile.core.model.QaPlatform
import com.agentflow.mobile.core.model.QaRequest
import com.agentflow.mobile.core.model.QaRequestState
import com.agentflow.mobile.core.model.QaResumeAnchor
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.HostModeRepository
import com.agentflow.mobile.domain.repository.QaRepository
import com.agentflow.mobile.domain.repository.QaResumeStore
import com.agentflow.mobile.viewmodel.EvidenceViewModel
import com.agentflow.mobile.viewmodel.QaAndHostViewModel
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class QaAndHostViewModelTest {

    private val mainDispatcher = StandardTestDispatcher()

    @Before
    fun setUp() {
        Dispatchers.setMain(mainDispatcher)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private fun hostProfile(scope: String) = HostProfile(
        id = "pair-desk",
        displayName = "afdesk-seoul",
        baseUrl = "https://afdesk.tail.ts.net",
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        scope = scope,
        isActive = true,
    )

    private fun sampleRequest() = QaRequest(
        requestId = "req-42",
        projectId = "proj-1",
        afRun = "run_91c4",
        cardKey = "card:#142",
        commitSha = "7c1e4d9",
        suiteId = "af-mobile-smoke",
        suiteVersion = "v4",
        requiredPlatforms = listOf(QaPlatform.ANDROID, QaPlatform.IOS),
        payloadSha256 = "sha256-fixed",
        state = QaRequestState.APPROVED,
        attempts = listOf(
            QaAttempt("req-42", QaPlatform.ANDROID, 1, QaJobState.REPORTED),
            QaAttempt("req-42", QaPlatform.ANDROID, 2, QaJobState.RUNNING),
        ),
    )

    @Test
    fun reloadsExactAfRunRequestIdAndAttemptOnForegroundResume() = runTest(mainDispatcher) {
        val hostRepo = object : HostConnectionRepository {
            override val profiles = MutableStateFlow(listOf(hostProfile("mobile:standard")))
            override val activeProfile = MutableStateFlow<HostProfile?>(hostProfile("mobile:standard"))
            override val vpnState = MutableStateFlow(VpnTransportState())
            override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = Unit
            override suspend fun switchActiveHost(profileId: String): HostProfile? = activeProfile.value
            override suspend fun removeProfile(profileId: String) = Unit
            override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String) =
                Result.failure<HostProfile>(UnsupportedOperationException())
            override suspend fun probeHost(baseUrl: String, bearerToken: String?) = HostProbeResult(true)
            override suspend fun activeBearerToken(): String = "tok"
            override suspend fun signOutActiveDevice() = Result.success(Unit)
            override suspend fun previewHost(baseUrl: String) = HostPreview()
        }
        val hostModeRepo = object : HostModeRepository {
            override suspend fun fetchStatus(): Result<HostStatus> = Result.success(
                HostStatus(mode = HostMode.BOOT_HOLD, headlessHost = true, canResume = true, instanceId = "i1"),
            )
            override suspend fun resume(): Result<HostResumeResult> = Result.success(
                HostResumeResult(ok = true, mode = HostMode.NORMAL, restarting = true),
            )
        }
        val detailCalls = mutableListOf<String>()
        val qaRepo = object : QaRepository {
            override suspend fun listRequests(projectId: String?, afRun: String?) = Result.success(listOf(sampleRequest()))
            override suspend fun getRequest(requestId: String): Result<QaRequest> {
                detailCalls += requestId
                return Result.success(sampleRequest())
            }
            override suspend fun approveRequest(requestId: String, expectedPayloadSha256: String) =
                Result.success(sampleRequest())
            override suspend fun discardRequest(requestId: String) =
                Result.success(sampleRequest().copy(state = QaRequestState.CLOSED, discardedAt = "2026-11-29T01:00:00Z"))
            override suspend fun cancelAttempt(requestId: String, platform: QaPlatform, attempt: Int) =
                Result.success(QaAttempt(requestId, platform, attempt, QaJobState.CANCELLED))
            override suspend fun rerunPlatform(requestId: String, platform: QaPlatform) =
                Result.success(QaAttempt(requestId, platform, 3, QaJobState.QUEUED))
            override suspend fun downloadArtifact(
                requestId: String,
                platform: QaPlatform,
                attempt: Int,
                artifact: QaArtifact,
            ) = Result.failure<EvidenceImage>(UnsupportedOperationException())
        }
        val resumeStore = object : QaResumeStore {
            override val current = MutableStateFlow<QaResumeAnchor?>(null)
            override fun save(anchor: QaResumeAnchor) { current.value = anchor }
            override fun clear() { current.value = null }
        }

        val vm = QaAndHostViewModel(hostRepo, hostModeRepo, qaRepo, resumeStore)
        runCurrent()
        assertEquals(HostMode.BOOT_HOLD, vm.state.value.hostStatus?.mode)

        vm.openDetail(afRun = "run_91c4", requestId = "req-42", attempt = 1, platform = QaPlatform.ANDROID)
        runCurrent()
        assertEquals(1, vm.state.value.selectedAttempt)
        assertEquals(QaResumeAnchor("run_91c4", "req-42", 1, QaPlatform.ANDROID), resumeStore.current.value)

        vm.selectAttempt(2)
        assertEquals(QaResumeAnchor("run_91c4", "req-42", 2, QaPlatform.ANDROID), resumeStore.current.value)

        vm.reloadOnForegroundResume()
        runCurrent()
        assertEquals(listOf("req-42", "req-42"), detailCalls)
        assertEquals(2, vm.state.value.selectedAttempt)
        assertTrue(vm.state.value.detail is Loadable.Loaded)

        hostRepo.activeProfile.value = null
        runCurrent()
        assertTrue(vm.state.value.detail is Loadable.Idle)

        hostRepo.activeProfile.value = hostProfile("mobile:standard")
        runCurrent()
        assertEquals(listOf("req-42", "req-42", "req-42"), detailCalls)
        assertEquals(2, vm.state.value.selectedAttempt)
        assertEquals(QaResumeAnchor("run_91c4", "req-42", 2, QaPlatform.ANDROID), vm.state.value.resumeAnchor)
        assertTrue(vm.state.value.detail is Loadable.Loaded)
    }

    @Test
    fun discardUpdatesStateAndPendingApprovalCountAndTracksNodeOnline() = runTest(mainDispatcher) {
        val draft = sampleRequest().copy(
            state = QaRequestState.DRAFT,
            attempts = emptyList(),
            nodeOnline = false,
            participants = listOf("bot-coder"),
            requestedByBotId = "bot-coder",
        )
        val hostRepo = object : HostConnectionRepository {
            override val profiles = MutableStateFlow(listOf(hostProfile("mobile:standard")))
            override val activeProfile = MutableStateFlow<HostProfile?>(hostProfile("mobile:standard"))
            override val vpnState = MutableStateFlow(VpnTransportState())
            override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = Unit
            override suspend fun switchActiveHost(profileId: String): HostProfile? = activeProfile.value
            override suspend fun removeProfile(profileId: String) = Unit
            override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String) =
                Result.failure<HostProfile>(UnsupportedOperationException())
            override suspend fun probeHost(baseUrl: String, bearerToken: String?) = HostProbeResult(true)
            override suspend fun activeBearerToken(): String = "tok"
            override suspend fun signOutActiveDevice() = Result.success(Unit)
            override suspend fun previewHost(baseUrl: String) = HostPreview()
        }
        val hostModeRepo = object : HostModeRepository {
            override suspend fun fetchStatus(): Result<HostStatus> = Result.success(
                HostStatus(mode = HostMode.NORMAL, headlessHost = true, canResume = false, instanceId = "i1"),
            )
            override suspend fun resume(): Result<HostResumeResult> = Result.success(
                HostResumeResult(ok = true, mode = HostMode.NORMAL, restarting = false),
            )
        }
        val qaRepo = object : QaRepository {
            override suspend fun listRequests(projectId: String?, afRun: String?) = Result.success(listOf(draft))
            override suspend fun getRequest(requestId: String) = Result.success(draft)
            override suspend fun approveRequest(requestId: String, expectedPayloadSha256: String) =
                Result.success(draft.copy(state = QaRequestState.APPROVED))
            override suspend fun discardRequest(requestId: String) =
                Result.success(draft.copy(state = QaRequestState.CLOSED, discardedAt = "2026-11-29T01:30:00Z"))
            override suspend fun cancelAttempt(requestId: String, platform: QaPlatform, attempt: Int) =
                Result.success(QaAttempt(requestId, platform, attempt, QaJobState.CANCELLED))
            override suspend fun rerunPlatform(requestId: String, platform: QaPlatform) =
                Result.success(QaAttempt(requestId, platform, 2, QaJobState.QUEUED))
            override suspend fun downloadArtifact(
                requestId: String,
                platform: QaPlatform,
                attempt: Int,
                artifact: QaArtifact,
            ) = Result.failure<EvidenceImage>(UnsupportedOperationException())
        }
        val resumeStore = object : QaResumeStore {
            override val current = MutableStateFlow<QaResumeAnchor?>(null)
            override fun save(anchor: QaResumeAnchor) { current.value = anchor }
            override fun clear() { current.value = null }
        }

        val vm = QaAndHostViewModel(hostRepo, hostModeRepo, qaRepo, resumeStore)
        runCurrent()
        assertEquals(1, vm.state.value.pendingApprovalCount)
        assertEquals(false, vm.state.value.qaNodeOnline)
        assertTrue(vm.state.value.isQaNodeOffline)

        vm.discard("req-42")
        runCurrent()
        assertEquals(0, vm.state.value.pendingApprovalCount)
        val detail = (vm.state.value.detail as Loadable.Loaded).value
        assertEquals(QaRequestState.CLOSED, detail.state)
        assertTrue(detail.isDiscarded)
        assertFalse(vm.state.value.isMutating)
    }

    @Test
    fun failedArtifactImageCanBeRetriedAndClearsWhenProfileDisconnectsOrSwitches() = runTest(mainDispatcher) {
        val hostA = hostProfile("mobile:standard")
        val hostB = hostA.copy(id = "pair-desk-b", baseUrl = "https://other.tail.ts.net")
        val hostRepo = object : HostConnectionRepository {
            override val profiles = MutableStateFlow(listOf(hostA, hostB))
            override val activeProfile = MutableStateFlow<HostProfile?>(hostA)
            override val vpnState = MutableStateFlow(VpnTransportState())
            override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = Unit
            override suspend fun switchActiveHost(profileId: String): HostProfile? = activeProfile.value
            override suspend fun removeProfile(profileId: String) = Unit
            override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String) =
                Result.failure<HostProfile>(UnsupportedOperationException())
            override suspend fun probeHost(baseUrl: String, bearerToken: String?) = HostProbeResult(true)
            override suspend fun activeBearerToken(): String = "tok"
            override suspend fun signOutActiveDevice() = Result.success(Unit)
            override suspend fun previewHost(baseUrl: String) = HostPreview()
        }
        val hostModeRepo = object : HostModeRepository {
            override suspend fun fetchStatus(): Result<HostStatus> = Result.success(
                HostStatus(mode = HostMode.NORMAL, headlessHost = true, canResume = false, instanceId = "i1"),
            )
            override suspend fun resume(): Result<HostResumeResult> = Result.success(
                HostResumeResult(ok = true, mode = HostMode.NORMAL, restarting = false),
            )
        }
        var downloadCalls = 0
        val qaRepo = object : QaRepository {
            override suspend fun listRequests(projectId: String?, afRun: String?) = Result.success(emptyList<QaRequest>())
            override suspend fun getRequest(requestId: String) = Result.success(sampleRequest())
            override suspend fun approveRequest(requestId: String, expectedPayloadSha256: String) =
                Result.success(sampleRequest())
            override suspend fun discardRequest(requestId: String) = Result.success(sampleRequest())
            override suspend fun cancelAttempt(requestId: String, platform: QaPlatform, attempt: Int) =
                Result.success(QaAttempt(requestId, platform, attempt, QaJobState.CANCELLED))
            override suspend fun rerunPlatform(requestId: String, platform: QaPlatform) =
                Result.success(QaAttempt(requestId, platform, 2, QaJobState.QUEUED))
            override suspend fun downloadArtifact(
                requestId: String,
                platform: QaPlatform,
                attempt: Int,
                artifact: QaArtifact,
            ): Result<EvidenceImage> {
                downloadCalls += 1
                return if (downloadCalls == 1) {
                    Result.failure(IllegalStateException("offline"))
                } else {
                    Result.success(EvidenceImage(byteArrayOf(1), "image/png", "actual", matchesRecorded = false))
                }
            }
        }
        val resumeStore = object : QaResumeStore {
            override val current = MutableStateFlow<QaResumeAnchor?>(null)
            override fun save(anchor: QaResumeAnchor) { current.value = anchor }
            override fun clear() { current.value = null }
        }
        val artifact = QaArtifact(
            artifactId = "art-1",
            kind = "screenshot",
            relPath = "screen.png",
            sha256 = "expected",
            bytes = 10L,
        )
        val key = QaAndHostViewModel.artifactImageKey("req-42", QaPlatform.ANDROID, 1, "art-1")

        val vm = QaAndHostViewModel(hostRepo, hostModeRepo, qaRepo, resumeStore)
        runCurrent()

        vm.loadArtifactImage("req-42", QaPlatform.ANDROID, 1, artifact)
        runCurrent()
        assertEquals(1, downloadCalls)
        assertEquals("offline", (vm.state.value.artifactImages[key] as EvidenceViewModel.ImageState.Failed).message)

        vm.loadArtifactImage("req-42", QaPlatform.ANDROID, 1, artifact)
        runCurrent()
        assertEquals(2, downloadCalls)
        assertEquals(
            "받은 파일의 sha256이 기록된 값과 달라 표시하지 않습니다",
            (vm.state.value.artifactImages[key] as EvidenceViewModel.ImageState.Failed).message,
        )

        hostRepo.activeProfile.value = null
        runCurrent()
        assertTrue(vm.state.value.artifactImages.isEmpty())

        hostRepo.activeProfile.value = hostA
        runCurrent()
        vm.loadArtifactImage("req-42", QaPlatform.ANDROID, 1, artifact)
        runCurrent()
        assertEquals(3, downloadCalls)
        assertTrue(vm.state.value.artifactImages.containsKey(key))

        hostRepo.activeProfile.value = hostB
        runCurrent()
        assertTrue(vm.state.value.artifactImages.isEmpty())
    }

    @Test
    fun staleResponsesDoNotOverwriteNewerGenerationOrSwitchedHost() = runTest(mainDispatcher) {
        val hostA = hostProfile("mobile:standard")
        val hostB = hostA.copy(id = "pair-desk-b", baseUrl = "https://other.tail.ts.net")
        val hostRepo = object : HostConnectionRepository {
            override val profiles = MutableStateFlow(listOf(hostA, hostB))
            override val activeProfile = MutableStateFlow<HostProfile?>(hostA)
            override val vpnState = MutableStateFlow(VpnTransportState())
            override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = Unit
            override suspend fun switchActiveHost(profileId: String): HostProfile? = activeProfile.value
            override suspend fun removeProfile(profileId: String) = Unit
            override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String) =
                Result.failure<HostProfile>(UnsupportedOperationException())
            override suspend fun probeHost(baseUrl: String, bearerToken: String?) = HostProbeResult(true)
            override suspend fun activeBearerToken(): String = "tok"
            override suspend fun signOutActiveDevice() = Result.success(Unit)
            override suspend fun previewHost(baseUrl: String) = HostPreview()
        }

        val firstStatus = CompletableDeferred<Result<HostStatus>>()
        val secondStatus = CompletableDeferred<Result<HostStatus>>()
        var statusCall = 0
        val hostModeRepo = object : HostModeRepository {
            override suspend fun fetchStatus(): Result<HostStatus> {
                statusCall += 1
                return when (statusCall) {
                    1 -> firstStatus.await()
                    2 -> secondStatus.await()
                    else -> Result.success(HostStatus(HostMode.NORMAL, true, false, "b"))
                }
            }
            override suspend fun resume(): Result<HostResumeResult> = Result.success(
                HostResumeResult(ok = true, mode = HostMode.NORMAL, restarting = false),
            )
        }

        val firstRequests = CompletableDeferred<Result<List<QaRequest>>>()
        val secondRequests = CompletableDeferred<Result<List<QaRequest>>>()
        val thirdRequests = CompletableDeferred<Result<List<QaRequest>>>()
        var listCall = 0

        val firstNodes = CompletableDeferred<Result<List<QaNode>>>()
        val secondNodes = CompletableDeferred<Result<List<QaNode>>>()
        var nodesCall = 0

        val firstDetail = CompletableDeferred<Result<QaRequest>>()
        val secondDetail = CompletableDeferred<Result<QaRequest>>()
        var detailCall = 0

        val qaRepo = object : QaRepository {
            override suspend fun listRequests(projectId: String?, afRun: String?): Result<List<QaRequest>> {
                listCall += 1
                return when (listCall) {
                    1 -> firstRequests.await()
                    2 -> secondRequests.await()
                    else -> thirdRequests.await()
                }
            }
            override suspend fun listNodes(): Result<List<QaNode>> {
                nodesCall += 1
                return when (nodesCall) {
                    2 -> firstNodes.await()
                    3 -> secondNodes.await()
                    else -> Result.success(emptyList())
                }
            }
            override suspend fun getRequest(requestId: String): Result<QaRequest> {
                detailCall += 1
                return when (requestId) {
                    "req-old" -> firstDetail.await()
                    else -> secondDetail.await()
                }
            }
            override suspend fun approveRequest(requestId: String, expectedPayloadSha256: String) =
                Result.success(sampleRequest())
            override suspend fun discardRequest(requestId: String) = Result.success(sampleRequest())
            override suspend fun cancelAttempt(requestId: String, platform: QaPlatform, attempt: Int) =
                Result.success(QaAttempt(requestId, platform, attempt, QaJobState.CANCELLED))
            override suspend fun rerunPlatform(requestId: String, platform: QaPlatform) =
                Result.success(QaAttempt(requestId, platform, 2, QaJobState.QUEUED))
            override suspend fun downloadArtifact(
                requestId: String,
                platform: QaPlatform,
                attempt: Int,
                artifact: QaArtifact,
            ) = Result.failure<EvidenceImage>(UnsupportedOperationException())
        }
        val resumeStore = object : QaResumeStore {
            override val current = MutableStateFlow<QaResumeAnchor?>(null)
            override fun save(anchor: QaResumeAnchor) { current.value = anchor }
            override fun clear() { current.value = null }
        }

        val vm = QaAndHostViewModel(hostRepo, hostModeRepo, qaRepo, resumeStore)
        runCurrent()

        vm.refreshHostStatus()
        vm.loadRequests()
        vm.openDetail("run_old", "req-old", attempt = 1, platform = QaPlatform.ANDROID)
        runCurrent()
        vm.openDetail("run_new", "req-new", attempt = 2, platform = QaPlatform.IOS)
        runCurrent()

        secondStatus.complete(Result.success(HostStatus(HostMode.BOOT_HOLD, true, true, "new")))
        secondNodes.complete(Result.success(listOf(QaNode(nodeId = "n-new", label = "New", online = true))))
        secondRequests.complete(Result.success(listOf(sampleRequest().copy(requestId = "req-new"))))
        secondDetail.complete(Result.success(sampleRequest().copy(requestId = "req-new", afRun = "run_new")))
        runCurrent()

        firstStatus.complete(Result.success(HostStatus(HostMode.QUARANTINE, true, false, "old")))
        firstNodes.complete(Result.success(listOf(QaNode(nodeId = "n-old", label = "Old", online = false))))
        firstRequests.complete(Result.success(listOf(sampleRequest().copy(requestId = "req-old"))))
        firstDetail.complete(Result.success(sampleRequest().copy(requestId = "req-old", afRun = "run_old")))
        runCurrent()

        assertEquals(HostMode.BOOT_HOLD, vm.state.value.hostStatus?.mode)
        assertEquals(listOf("n-new"), vm.state.value.nodes.map { it.nodeId })
        assertEquals(listOf("req-new"), (vm.state.value.requests as Loadable.Loaded).value.map { it.requestId })
        assertEquals("req-new", (vm.state.value.detail as Loadable.Loaded).value.requestId)

        hostRepo.activeProfile.value = hostB
        runCurrent()
        thirdRequests.complete(Result.success(listOf(sampleRequest().copy(requestId = "req-host-b"))))
        runCurrent()
        assertEquals(listOf("req-host-b"), (vm.state.value.requests as Loadable.Loaded).value.map { it.requestId })
    }
}
