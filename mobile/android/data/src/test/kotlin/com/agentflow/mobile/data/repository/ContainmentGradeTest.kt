package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.BotsStatusDto
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import retrofit2.Response

class ContainmentGradeTest {
    private val serverStatus = """"ok":true,"estop":false,"updatedAt":"2026-12-23T00:00:00Z","botCount":0"""

    private fun gradeFor(statusJson: String): String? = runBlocking {
        val status = NetworkModule.provideJson().decodeFromString(BotsStatusDto.serializer(), statusJson)
        val api = object : StubApiService() {
            override suspend fun getBotsStatus(): Response<BotsStatusDto> = Response.success(status)
        }
        DeskSnapshotRepositoryImpl(FakeHostRepository(), api).fetchSnapshot().getOrThrow().estop.containmentGrade
    }

    @Test
    fun theStatusARealServerSendsHasNoGradeSoNoneIsMadeUp() {
        assertNull(gradeFor("{$serverStatus}"))
    }

    @Test
    fun aGradeTheServerSendsIsKept() {
        assertEquals("B · microVM", gradeFor("""{$serverStatus,"guaranteeGrade":"B · microVM"}"""))
    }

    @Test
    fun anEmptyGradeCountsAsUnknown() {
        assertNull(gradeFor("""{$serverStatus,"guaranteeGrade":""}"""))
    }
}
