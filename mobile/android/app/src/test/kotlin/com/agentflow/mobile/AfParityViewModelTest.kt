package com.agentflow.mobile

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectAddReceipt
import com.agentflow.mobile.core.model.ReviewConfigStatus
import com.agentflow.mobile.core.model.ReviewFloorOutcome
import com.agentflow.mobile.core.model.ReviewFloorValue
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.repository.AfParityRepository
import com.agentflow.mobile.viewmodel.AfParityViewModel
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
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
            override suspend fun projectNames(host: HostProfile): Result<Map<String, String>> = error("unused")
            override suspend fun addProject(host: HostProfile, path: String): Result<ProjectAddReceipt> =
                Result.success(ProjectAddReceipt(0, "", "", false, "p1", path, "Repo", true))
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
            override suspend fun projectNames(host: HostProfile): Result<Map<String, String>> = error("unused")
            override suspend fun addProject(host: HostProfile, path: String): Result<ProjectAddReceipt> =
                Result.success(ProjectAddReceipt(0, "", "", false, "proj-42", path, "App", true))
        }
        val vm = AfParityViewModel(repo)
        vm.bind(host)
        val result = vm.addProjectAwait("/Users/dev/app")
        assertTrue(result.isSuccess)
        assertEquals("proj-42", result.getOrThrow())
        assertEquals("proj-42", vm.state.value.lastAddedProject?.projectId)
    }

    @Test
    fun projectNamesAwaitRequiresBoundHostAndDelegates() = runTest {
        var seenHost: HostProfile? = null
        val repo = object : AfParityRepository {
            override suspend fun setReviewFloor(host: HostProfile, projectId: String, floor: ReviewFloorValue, confirm: Boolean): Result<ReviewFloorOutcome> =
                error("unused")
            override suspend fun projectNames(host: HostProfile): Result<Map<String, String>> {
                seenHost = host
                return Result.success(mapOf("p1" to "책방"))
            }
            override suspend fun addProject(host: HostProfile, path: String): Result<ProjectAddReceipt> =
                error("unused")
        }
        val vm = AfParityViewModel(repo)
        val unbound = vm.projectNamesAwait()
        assertTrue(unbound.isFailure)
        assertEquals("연결된 호스트가 없습니다.", unbound.exceptionOrNull()?.message)

        vm.bind(host)
        val loaded = vm.projectNamesAwait()
        assertEquals(host, seenHost)
        assertEquals(mapOf("p1" to "책방"), loaded.getOrThrow())
    }
}
