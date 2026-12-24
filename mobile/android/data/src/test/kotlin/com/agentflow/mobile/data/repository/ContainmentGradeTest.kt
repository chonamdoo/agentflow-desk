package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.BotsStatusDto
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import retrofit2.Response

class ContainmentGradeTest {
    private fun estopFor(statusJson: String): EstopState = runBlocking {
        val status = NetworkModule.provideJson().decodeFromString(BotsStatusDto.serializer(), statusJson)
        val api = object : StubApiService() {
            override suspend fun getBotsStatus(): Response<BotsStatusDto> = Response.success(status)
        }
        DeskSnapshotRepositoryImpl(FakeHostRepository(), api).fetchSnapshot().getOrThrow().estop
    }

    @Test
    fun aGradeSentAsAnObjectDoesNotLoseTheRestOfTheStatus() {
        val estop = estopFor(
            """{"ok":true,"estop":true,"guaranteeGrade":{"grade":"B","containment":"sandbox","labelKo":"Grade B"}}""",
        )

        assertTrue(estop.active)
        assertNull(estop.containmentGrade)
    }
}
