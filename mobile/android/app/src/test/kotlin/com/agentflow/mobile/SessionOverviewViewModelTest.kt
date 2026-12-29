package com.agentflow.mobile

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.SessionArtifactPreview
import com.agentflow.mobile.core.model.SessionArtifactSummary
import com.agentflow.mobile.core.model.SessionDiffSummary
import com.agentflow.mobile.core.model.SessionFlowSnapshot
import com.agentflow.mobile.core.model.SessionFlowStep
import com.agentflow.mobile.core.model.SessionFlowStepState
import com.agentflow.mobile.core.model.SessionOverviewData
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.repository.SessionOverviewRepository
import com.agentflow.mobile.viewmodel.SessionOverviewViewModel
import java.io.IOException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class SessionOverviewViewModelTest {
    private val dispatcher = StandardTestDispatcher()

    @Before
    fun setUp() {
        Dispatchers.setMain(dispatcher)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    @Test
    fun sessionSwitchCancelsInFlightLoadAndRejectsStaleResponse() = runTest {
        val firstResponse = CompletableDeferred<Result<SessionOverviewData>>()
        val secondResponse = CompletableDeferred<Result<SessionOverviewData>>()
        val calls = mutableListOf<String>()
        val repo = object : SessionOverviewRepository {
            override suspend fun loadOverview(
                host: HostProfile,
                sessionId: String,
                previous: SessionOverviewData?,
            ): Result<SessionOverviewData> {
                calls += sessionId
                return if (sessionId == "s-1") firstResponse.await() else secondResponse.await()
            }
        }
        val vm = SessionOverviewViewModel(repo)
        val host = HostProfile(
            id = "h1",
            displayName = "Mac",
            baseUrl = "https://h1.example",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            isActive = true,
        )

        vm.bindSession(host, "s-1")
        advanceUntilIdle()
        vm.bindSession(host, "s-2")
        advanceUntilIdle()

        secondResponse.complete(
            Result.success(
                SessionOverviewData(
                    sessionId = "s-2",
                    diff = SessionDiffSummary(additions = 10, deletions = 2, fileCount = 1),
                ),
            ),
        )
        advanceUntilIdle()

        firstResponse.complete(
            Result.success(
                SessionOverviewData(
                    sessionId = "s-1",
                    diff = SessionDiffSummary(additions = 999, deletions = 999, fileCount = 9),
                ),
            ),
        )
        advanceUntilIdle()

        assertEquals(listOf("s-1", "s-2"), calls)
        assertEquals("s-2", vm.state.value.sessionId)
        assertEquals(10, vm.state.value.data.diff?.additions)
        assertFalse(vm.state.value.isLoading)
    }

    @Test
    fun transientRefreshFailurePreservesPriorDataAndBindUpdatesActiveHost() = runTest {
        val seenHosts = mutableListOf<String>()
        var failNext = false
        val repo = object : SessionOverviewRepository {
            override suspend fun loadOverview(
                host: HostProfile,
                sessionId: String,
                previous: SessionOverviewData?,
            ): Result<SessionOverviewData> {
                seenHosts += host.displayName
                return if (failNext) {
                    Result.failure(IOException("offline"))
                } else {
                    Result.success(
                        SessionOverviewData(
                            sessionId = sessionId,
                            flow = SessionFlowSnapshot(
                                listOf(
                                    SessionFlowStep("계획", "봇", SessionFlowStepState.DONE),
                                    SessionFlowStep("구현", "봇", SessionFlowStepState.RUNNING),
                                ),
                            ),
                            diff = SessionDiffSummary(additions = 7, deletions = 3, fileCount = 1),
                        ),
                    )
                }
            }

            override suspend fun loadArtifactPreview(
                host: HostProfile,
                artifact: SessionArtifactSummary,
            ): Result<SessionArtifactPreview> =
                Result.success(SessionArtifactPreview(artifact.id, artifact.name, artifact.mediaType, textContent = "ok"))
        }
        val vm = SessionOverviewViewModel(repo)
        val host = HostProfile(
            id = "h1",
            displayName = "Mac-v1",
            baseUrl = "https://h1.example",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            isActive = true,
        )

        vm.bindSession(host, "s-1")
        advanceUntilIdle()
        assertEquals(7, vm.state.value.data.diff?.additions)

        vm.bindSession(host.copy(displayName = "Mac-v2"), "s-1")
        failNext = true
        vm.refresh()
        advanceUntilIdle()

        assertEquals(listOf("Mac-v1", "Mac-v2"), seenHosts)
        assertEquals(2, vm.state.value.data.flow.steps.size)
        assertEquals(7, vm.state.value.data.diff?.additions)
        assertFalse(vm.state.value.isLoading)

        vm.openArtifact(SessionArtifactSummary(id = "exec", name = "run.sh", kind = "file", isExecutable = false))
        advanceUntilIdle()
        assertNull(vm.state.value.artifactPreview)

        vm.openArtifact(SessionArtifactSummary(id = "doc", name = "note.md", kind = "file", mediaType = "text/markdown"))
        advanceUntilIdle()
        assertEquals("ok", vm.state.value.artifactPreview?.textContent)
        assertTrue(vm.state.value.artifactPreviewError == null)
    }
}
