package com.agentflow.mobile

import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.domain.repository.BiometricChallenge
import com.agentflow.mobile.domain.repository.BiometricSignRequest
import com.agentflow.mobile.domain.repository.BiometricSigner
import com.agentflow.mobile.domain.repository.EstopRepository
import com.agentflow.mobile.domain.usecase.ToggleGlobalHaltUseCase
import com.agentflow.mobile.viewmodel.GlobalHaltViewModel
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class ContainmentGradeHaltTest {
    private object AnsweringHalts : EstopRepository {
        override suspend fun engage(reason: String): Result<EstopState> = Result.success(EstopState(active = true))

        override suspend fun requestReleaseChallenge(): Result<BiometricChallenge> =
            Result.success(BiometricChallenge("challenge", "payload"))

        override suspend fun release(challengeId: String, signature: String, reason: String): Result<EstopState> =
            Result.success(EstopState(active = false))
    }

    private object AcceptingSigner : BiometricSigner {
        override suspend fun sign(request: BiometricSignRequest): Result<String> = Result.success("c2ln")
    }

    @Before
    fun setUp() = Dispatchers.setMain(UnconfinedTestDispatcher())

    @After
    fun tearDown() = Dispatchers.resetMain()

    @Test
    fun haltingAndReleasingKeepTheGradeTheServerSentBefore() {
        val halt = GlobalHaltViewModel(ToggleGlobalHaltUseCase(AnsweringHalts, AcceptingSigner))
        halt.syncFromSnapshot(EstopState(active = false, containmentGrade = "B · microVM"))

        halt.engageGlobalHalt()

        assertTrue(halt.state.value.estop.active)
        assertEquals("B · microVM", halt.state.value.estop.containmentGrade)

        halt.confirmReleaseStepOne()
        halt.release()

        assertFalse(halt.state.value.estop.active)
        assertEquals("B · microVM", halt.state.value.estop.containmentGrade)
    }

    @Test
    fun aLaterStatusWithoutAGradeDoesNotKeepTheOldOne() {
        val halt = GlobalHaltViewModel(ToggleGlobalHaltUseCase(AnsweringHalts, AcceptingSigner))
        halt.syncFromSnapshot(EstopState(active = false, containmentGrade = "B · microVM"))

        halt.syncFromSnapshot(EstopState(active = false))

        assertNull(halt.state.value.estop.containmentGrade)
    }
}
