package com.agentflow.mobile

import com.agentflow.mobile.core.model.EmptyProjectOutcome
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectAddReceipt
import com.agentflow.mobile.core.model.ProjectMode
import com.agentflow.mobile.core.model.ReviewConfigStatus
import com.agentflow.mobile.core.model.ReviewFloorOutcome
import com.agentflow.mobile.core.model.ReviewFloorValue
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.repository.AfParityRepository
import com.agentflow.mobile.viewmodel.AfParityViewModel
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.async
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class AfParityViewModelTest {
    private val dispatcher = StandardTestDispatcher()
    private val host = HostProfile(
        id = "h1",
        displayName = "Host",
        baseUrl = "https://host.ts.net",
        scope = MobileScope.MOBILE_STANDARD.wire,
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        pairedAtEpochMs = 1L,
    )

    @Before
    fun setUp() {
        Dispatchers.setMain(dispatcher)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    @Test
    fun setReviewFloorSurfacesSavedAndRejectedOutcomes() = runTest {
        var allow = true
        val repo = object : AfParityRepository {
            override suspend fun setReviewFloor(host: HostProfile, projectId: String, floor: ReviewFloorValue, confirm: Boolean): Result<ReviewFloorOutcome> =
                Result.success(
                    if (allow) {
                        ReviewFloorOutcome.Saved(ReviewConfigStatus(projectId = projectId, floor = floor.wire))
                    } else {
                        ReviewFloorOutcome.Rejected("kit_too_old", "upgrade kit")
                    },
                )
            override suspend fun addProject(host: HostProfile, path: String): Result<ProjectAddReceipt> =
                Result.success(ProjectAddReceipt(0, "", "", false, "p1", path, "Repo", true))
            override suspend fun createEmptyProject(host: HostProfile, name: String, parentDir: String?, projectMode: ProjectMode?): Result<EmptyProjectOutcome> =
                error("unused")
        }
        val vm = AfParityViewModel(repo)
        vm.bind(host)
        var callbackCount = 0
        vm.setReviewFloor("p1", ReviewFloorValue.CROSS_PROVIDER, true) { callbackCount++ }
        advanceUntilIdle()
        assertEquals(1, callbackCount)
        assertTrue(vm.state.value.floorSavedMessage != null)

        allow = false
        vm.setReviewFloor("p1", ReviewFloorValue.SINGLE, true)
        advanceUntilIdle()
        assertTrue(vm.state.value.floorError?.contains("kit_too_old") == true)
    }

    @Test
    fun addProjectAwaitReturnsVerifiedProjectId() = runTest {
        val repo = object : AfParityRepository {
            override suspend fun setReviewFloor(host: HostProfile, projectId: String, floor: ReviewFloorValue, confirm: Boolean): Result<ReviewFloorOutcome> =
                error("unused")
            override suspend fun addProject(host: HostProfile, path: String): Result<ProjectAddReceipt> =
                Result.success(ProjectAddReceipt(0, "", "", false, "proj-42", path, "App", true))
            override suspend fun createEmptyProject(host: HostProfile, name: String, parentDir: String?, projectMode: ProjectMode?): Result<EmptyProjectOutcome> =
                error("unused")
        }
        val vm = AfParityViewModel(repo)
        vm.bind(host)
        val result = vm.addProjectAwait("/Users/dev/app")
        assertTrue(result.isSuccess)
        assertEquals("proj-42", result.getOrThrow())
        assertEquals("proj-42", vm.state.value.lastAddedProject?.projectId)
    }

    @Test
    fun createEmptyProjectBlocksDuplicateAndReportsAlreadyExists() = runTest {
        val gate = CompletableDeferred<Result<EmptyProjectOutcome>>()
        var calls = 0
        var lastMode: ProjectMode? = null
        val repo = object : AfParityRepository {
            override suspend fun setReviewFloor(host: HostProfile, projectId: String, floor: ReviewFloorValue, confirm: Boolean): Result<ReviewFloorOutcome> =
                error("unused")
            override suspend fun addProject(host: HostProfile, path: String): Result<ProjectAddReceipt> =
                error("unused")
            override suspend fun createEmptyProject(host: HostProfile, name: String, parentDir: String?, projectMode: ProjectMode?): Result<EmptyProjectOutcome> {
                calls++
                lastMode = projectMode
                return gate.await()
            }
        }
        val vm = AfParityViewModel(repo)
        vm.bind(host)
        val first = async { vm.createEmptyProjectAwait("demo", projectMode = ProjectMode.GENERAL) }
        runCurrent()
        assertEquals(1, calls)
        assertEquals(ProjectMode.GENERAL, lastMode)
        assertTrue(vm.state.value.addingProject)

        val second = vm.createEmptyProjectAwait("demo")
        assertTrue(second.isFailure)
        assertEquals(1, calls)

        val exists = EmptyProjectOutcome.AlreadyExists(
            message = "이미 있는 프로젝트예요",
            existingProjectId = "p-dup",
            existingProjectName = "demo",
            existingProjectPath = "/Users/dev/AgentFlow/demo",
            snapshotChecked = true,
        )
        gate.complete(Result.success(exists))
        val firstResult = first.await()
        assertTrue(firstResult.isSuccess)
        assertEquals("p-dup", vm.state.value.lastEmptyProjectConflict?.existingProjectId)
        assertNull(vm.state.value.lastAddedProject)
        assertEquals(false, vm.state.value.addingProject)

        vm.bind(host.copy(id = "h2"))
        assertNull(vm.state.value.lastEmptyProjectConflict)
    }
}
